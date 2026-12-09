//! The VS Code extension API surface, and what each part of it is for.
//!
//! The surface is generated from VS Code's own `vscode.d.ts`
//! (`vscode-api/`, pinned to [`VSCODE_API_COMMIT`]) into `vscode-api.txt`;
//! a test regenerates it to keep both in sync.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, Declaration, Statement, TSModuleDeclaration, TSModuleDeclarationBody,
    TSModuleDeclarationName,
};
use oxc_parser::Parser;
use oxc_span::SourceType;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

/// VS Code release whose `vscode.d.ts` the surface comes from.
pub const VSCODE_API_VERSION: &str = native_osscode_runtime::VSCODE_API_VERSION;
/// Commit of microsoft/vscode that `vscode-api/vscode.d.ts` was taken from.
pub const VSCODE_API_COMMIT: &str = "5be92d646bd52da623cdaaeab77c6972e7c6bc10";

const SURFACE_TEXT: &str = include_str!("../vscode-api/vscode-api.txt");

/// What an API name is at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKind {
    Namespace,
    Function,
    /// `let`/`const`, events included (`onDidX`).
    Variable,
    Class,
    Enum,
}

impl ApiKind {
    fn as_str(self) -> &'static str {
        match self {
            ApiKind::Namespace => "namespace",
            ApiKind::Function => "function",
            ApiKind::Variable => "variable",
            ApiKind::Class => "class",
            ApiKind::Enum => "enum",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "namespace" => ApiKind::Namespace,
            "function" => ApiKind::Function,
            "variable" => ApiKind::Variable,
            "class" => ApiKind::Class,
            "enum" => ApiKind::Enum,
            _ => return None,
        })
    }
}

/// Every runtime value of the `vscode` module: namespaces and their
/// members (`window.showInformationMessage`), top-level classes, enums and
/// variables (`Uri`, `StatusBarAlignment`, `version`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiSurface {
    entries: BTreeMap<String, ApiKind>,
}

impl ApiSurface {
    /// The surface of VS Code [`VSCODE_API_VERSION`].
    pub fn vscode() -> &'static ApiSurface {
        static SURFACE: OnceLock<ApiSurface> = OnceLock::new();
        SURFACE.get_or_init(|| ApiSurface::parse(SURFACE_TEXT))
    }

    /// Parses the `<path> <kind>` lines [`generate`] writes.
    pub fn parse(text: &str) -> Self {
        let entries = text
            .lines()
            .filter_map(|line| {
                let (path, kind) = line.split_once(' ')?;
                Some((path.to_string(), ApiKind::parse(kind)?))
            })
            .collect();
        Self { entries }
    }

    pub fn get(&self, path: &str) -> Option<ApiKind> {
        self.entries.get(path).copied()
    }

    pub fn is_namespace(&self, name: &str) -> bool {
        self.get(name) == Some(ApiKind::Namespace)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn binding_name<'a>(pattern: &'a BindingPattern<'_>) -> Option<&'a str> {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => Some(identifier.name.as_str()),
        _ => None,
    }
}

fn module_name<'a>(module: &'a TSModuleDeclaration<'_>) -> &'a str {
    match &module.id {
        TSModuleDeclarationName::Identifier(identifier) => identifier.name.as_str(),
        TSModuleDeclarationName::StringLiteral(literal) => literal.value.as_str(),
    }
}

/// Records the runtime values declared in `statements` under `prefix`.
fn collect(statements: &[Statement<'_>], prefix: &str, out: &mut BTreeMap<String, ApiKind>) {
    let path = |name: &str| {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}.{name}")
        }
    };
    for statement in statements {
        let Statement::ExportNamedDeclaration(export) = statement else {
            continue;
        };
        match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => {
                if let Some(id) = &function.id {
                    out.insert(path(id.name.as_str()), ApiKind::Function);
                }
            }
            Some(Declaration::VariableDeclaration(variables)) => {
                for declarator in &variables.declarations {
                    if let Some(name) = binding_name(&declarator.id) {
                        out.insert(path(name), ApiKind::Variable);
                    }
                }
            }
            Some(Declaration::ClassDeclaration(class)) => {
                if let Some(id) = &class.id {
                    out.insert(path(id.name.as_str()), ApiKind::Class);
                }
            }
            Some(Declaration::TSEnumDeclaration(enumeration)) => {
                out.insert(path(enumeration.id.name.as_str()), ApiKind::Enum);
            }
            Some(Declaration::TSModuleDeclaration(namespace)) => {
                let namespace_path = path(module_name(namespace));
                out.insert(namespace_path.clone(), ApiKind::Namespace);
                if let Some(TSModuleDeclarationBody::TSModuleBlock(block)) = &namespace.body {
                    collect(&block.body, &namespace_path, out);
                }
            }
            // Interfaces and type aliases have no runtime value.
            _ => {}
        }
    }
}

/// Extracts the surface from the text of `vscode.d.ts`: one sorted
/// `<path> <kind>` line per runtime value of `declare module 'vscode'`.
pub fn generate(d_ts: &str) -> Result<String, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, d_ts, SourceType::d_ts()).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("vscode.d.ts does not parse: {error}"));
    }
    let mut entries = BTreeMap::new();
    for statement in &parsed.program.body {
        let Statement::TSModuleDeclaration(module) = statement else {
            continue;
        };
        if module_name(module) != "vscode" {
            continue;
        }
        if let Some(TSModuleDeclarationBody::TSModuleBlock(block)) = &module.body {
            collect(&block.body, "", &mut entries);
        }
    }
    if entries.is_empty() {
        return Err("no `declare module 'vscode'` in vscode.d.ts".into());
    }
    Ok(entries
        .iter()
        .map(|(path, kind)| format!("{path} {}\n", kind.as_str()))
        .collect())
}

/// Host capabilities an extension may depend on (docs/PLAN.md §27), plus the
/// areas the API needs beyond that list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Commands,
    /// Messages, status bar, quick picks, output channels, progress, ...
    Window,
    Workspace,
    /// Text documents and editors.
    Documents,
    Languages,
    Diagnostics,
    Terminal,
    Debug,
    Scm,
    Tasks,
    Testing,
    Views,
    WebView,
    Notebook,
    Authentication,
    Environment,
    Extensions,
    Localization,
    Comments,
    /// Language models and chat.
    Ai,
    /// `Uri`, `Range`, `Position`, `EventEmitter`, `Disposable`, ...
    CoreTypes,
    Themes,
    Icons,
    ProductIcons,
    Grammars,
    Snippets,
    Configuration,
    Menus,
    Keybindings,
    Other,
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Capability::Commands => "Commands",
            Capability::Window => "Window",
            Capability::Workspace => "Workspace",
            Capability::Documents => "Documents",
            Capability::Languages => "Languages",
            Capability::Diagnostics => "Diagnostics",
            Capability::Terminal => "Terminal",
            Capability::Debug => "Debug",
            Capability::Scm => "SCM",
            Capability::Tasks => "Tasks",
            Capability::Testing => "Testing",
            Capability::Views => "Views",
            Capability::WebView => "WebView",
            Capability::Notebook => "Notebook",
            Capability::Authentication => "Authentication",
            Capability::Environment => "Environment",
            Capability::Extensions => "Extensions",
            Capability::Localization => "Localization",
            Capability::Comments => "Comments",
            Capability::Ai => "AI (language models, chat)",
            Capability::CoreTypes => "Core types",
            Capability::Themes => "Themes",
            Capability::Icons => "Icons",
            Capability::ProductIcons => "Product icons",
            Capability::Grammars => "Grammars",
            Capability::Snippets => "Snippets",
            Capability::Configuration => "Configuration",
            Capability::Menus => "Menus",
            Capability::Keybindings => "Keybindings",
            Capability::Other => "Other",
        };
        f.write_str(name)
    }
}

fn window_capability(member: &str) -> Capability {
    if member.contains("Webview") || member == "registerCustomEditorProvider" {
        Capability::WebView
    } else if member.contains("Terminal") {
        Capability::Terminal
    } else if member.contains("Notebook") {
        Capability::Notebook
    } else if member == "createTreeView" || member == "registerTreeDataProvider" {
        Capability::Views
    } else if member.contains("TextEditor") || member.contains("TextDocument") {
        Capability::Documents
    } else {
        Capability::Window
    }
}

fn workspace_capability(member: &str) -> Capability {
    if member.contains("Notebook") {
        Capability::Notebook
    } else if member.contains("TextDocument") || member == "applyEdit" {
        Capability::Documents
    } else if member == "registerTaskProvider" {
        Capability::Tasks
    } else {
        Capability::Workspace
    }
}

/// Top-level classes and enums, by the family their name belongs to.
fn type_capability(name: &str) -> Capability {
    let has = |part: &str| name.contains(part);
    let starts = |part: &str| name.starts_with(part);
    if has("Diagnostic") {
        Capability::Diagnostics
    } else if has("Terminal") {
        Capability::Terminal
    } else if has("Debug") || has("Breakpoint") {
        Capability::Debug
    } else if has("Notebook") {
        Capability::Notebook
    } else if starts("Task") || has("Execution") || starts("ShellQuoting") {
        Capability::Tasks
    } else if starts("Test") {
        Capability::Testing
    } else if starts("TreeItem") {
        Capability::Views
    } else if starts("Comment") {
        Capability::Comments
    } else if starts("LanguageModel") || starts("Chat") {
        Capability::Ai
    } else if has("Theme") {
        Capability::Window
    } else if starts("TextEdit") || starts("WorkspaceEdit") || starts("TextEditor") {
        Capability::Documents
    } else if starts("StatusBar")
        || starts("QuickPick")
        || starts("Theme")
        || starts("ViewColumn")
        || starts("Progress")
    {
        Capability::Window
    } else if [
        "Completion",
        "Hover",
        "CodeAction",
        "CodeLens",
        "Semantic",
        "Signature",
        "Inlay",
        "Symbol",
        "Folding",
        "SelectionRange",
        "CallHierarchy",
        "TypeHierarchy",
        "Snippet",
        "DocumentLink",
        "DocumentHighlight",
        "Color",
        "InlineCompletion",
        "Evaluatable",
        "InlineValue",
        "LinkedEditing",
        "IndentAction",
        "OnEnterRule",
        "LanguageStatus",
    ]
    .iter()
    .any(|family| starts(family))
    {
        Capability::Languages
    } else {
        Capability::CoreTypes
    }
}

/// The capability an API path needs, e.g. `window.createWebviewPanel` →
/// [`Capability::WebView`]. Decided by namespace, then by the naming
/// families VS Code uses (`*Terminal*`, `*TextEditor*`, `Debug*`, ...): a
/// heuristic, tested on representative names rather than exhaustive.
pub fn capability_of(path: &str) -> Capability {
    let (head, member) = path.split_once('.').unwrap_or((path, ""));
    match head {
        "commands" => Capability::Commands,
        "window" => window_capability(member),
        "workspace" => workspace_capability(member),
        "languages" if member.contains("Diagnostic") => Capability::Diagnostics,
        "languages" => Capability::Languages,
        "debug" => Capability::Debug,
        "scm" => Capability::Scm,
        "tasks" => Capability::Tasks,
        "tests" => Capability::Testing,
        "notebooks" => Capability::Notebook,
        "authentication" => Capability::Authentication,
        "env" => Capability::Environment,
        "extensions" => Capability::Extensions,
        "l10n" => Capability::Localization,
        "comments" => Capability::Comments,
        "lm" | "chat" => Capability::Ai,
        "version" => Capability::CoreTypes,
        _ => type_capability(head),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_api_the_shim_declares_is_in_vscode_d_ts() {
        let surface = ApiSurface::parse(&generate(D_TS).unwrap());
        for api in native_osscode_runtime::SHIM_APIS {
            assert!(surface.get(api).is_some(), "{api} is not in vscode.d.ts");
        }
    }

    #[test]
    fn every_accepted_but_unrouted_api_is_in_vscode_d_ts() {
        // runtimes/shared/accepted.cjs lists calls that do nothing; their
        // names must be real, and none may also be declared as supported.
        let surface = ApiSurface::parse(&generate(D_TS).unwrap());
        let source = include_str!("../../../runtimes/shared/accepted.cjs");
        let quoted: Vec<&str> = source
            .split('\'')
            .filter(|word| {
                word.starts_with("register")
                    || word.starts_with("onDid")
                    || word.starts_with("onWill")
            })
            .filter(|word| word.chars().all(|c| c.is_ascii_alphabetic()))
            .collect();
        assert!(quoted.len() > 5, "found {} names", quoted.len());
        for name in quoted {
            let found = ["languages", "workspace", "window", "tasks"]
                .iter()
                .map(|namespace| format!("{namespace}.{name}"))
                .find(|path| surface.get(path).is_some())
                .unwrap_or_else(|| panic!("{name} is not in vscode.d.ts"));
            assert!(
                !native_osscode_runtime::SHIM_APIS.contains(&found.as_str()),
                "{found} does nothing, so it must not be declared as supported"
            );
        }
    }

    const D_TS: &str = include_str!("../vscode-api/vscode.d.ts");

    #[test]
    fn generates_the_surface_from_vscode_d_ts() {
        let surface = ApiSurface::parse(&generate(D_TS).unwrap());
        for (path, kind) in [
            ("window", ApiKind::Namespace),
            ("window.showInformationMessage", ApiKind::Function),
            ("window.activeTextEditor", ApiKind::Variable),
            ("workspace.onDidOpenTextDocument", ApiKind::Variable),
            ("commands.registerCommand", ApiKind::Function),
            ("Uri", ApiKind::Class),
            ("StatusBarAlignment", ApiKind::Enum),
            ("version", ApiKind::Variable),
        ] {
            assert_eq!(surface.get(path), Some(kind), "{path}");
        }
        // Types only exist at compile time: nothing to call at runtime.
        assert_eq!(surface.get("TextDocument"), None, "interface");
        assert_eq!(surface.get("ProviderResult"), None, "type alias");
    }

    #[test]
    fn the_committed_surface_matches_vscode_d_ts() {
        let generated = generate(D_TS).unwrap();
        assert!(
            generated == SURFACE_TEXT,
            "vscode-api/vscode-api.txt is stale: regenerate it with \
             `cargo test -p native-osscode-compat -- --ignored write_api_surface`"
        );
    }

    /// Rewrites `vscode-api/vscode-api.txt` after `vscode.d.ts` changed.
    #[test]
    #[ignore]
    fn write_api_surface() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/vscode-api/vscode-api.txt");
        std::fs::write(path, generate(D_TS).unwrap()).unwrap();
    }

    #[test]
    fn the_embedded_surface_is_complete() {
        let surface = ApiSurface::vscode();
        assert!(surface.is_namespace("window"));
        assert!(!surface.is_namespace("Uri"));
        // Counted independently with a separate Oxc walk of vscode.d.ts.
        let count = |kind| surface.entries.values().filter(|k| **k == kind).count();
        assert_eq!(count(ApiKind::Namespace), 15);
        assert_eq!(count(ApiKind::Class), 122);
        assert_eq!(count(ApiKind::Enum), 64);
        assert_eq!(surface.len(), 419);
    }

    #[test]
    fn maps_apis_to_the_capability_they_need() {
        for (path, capability) in [
            ("commands.registerCommand", Capability::Commands),
            ("window.showInformationMessage", Capability::Window),
            ("window.createStatusBarItem", Capability::Window),
            ("window.createWebviewPanel", Capability::WebView),
            ("window.registerWebviewViewProvider", Capability::WebView),
            ("window.registerCustomEditorProvider", Capability::WebView),
            ("window.createTerminal", Capability::Terminal),
            ("window.onDidOpenTerminal", Capability::Terminal),
            ("window.createTreeView", Capability::Views),
            ("window.registerTreeDataProvider", Capability::Views),
            ("window.activeTextEditor", Capability::Documents),
            ("window.showTextDocument", Capability::Documents),
            ("workspace.getConfiguration", Capability::Workspace),
            ("workspace.openTextDocument", Capability::Documents),
            ("workspace.onDidSaveTextDocument", Capability::Documents),
            (
                "languages.registerDocumentFormattingEditProvider",
                Capability::Languages,
            ),
            (
                "languages.createDiagnosticCollection",
                Capability::Diagnostics,
            ),
            ("debug.startDebugging", Capability::Debug),
            ("scm.createSourceControl", Capability::Scm),
            ("tasks.registerTaskProvider", Capability::Tasks),
            ("tests.createTestController", Capability::Testing),
            ("notebooks.createNotebookController", Capability::Notebook),
            ("authentication.getSession", Capability::Authentication),
            ("env.clipboard", Capability::Environment),
            ("extensions.getExtension", Capability::Extensions),
            ("l10n.t", Capability::Localization),
            ("lm.selectChatModels", Capability::Ai),
            ("Uri", Capability::CoreTypes),
            ("EventEmitter", Capability::CoreTypes),
            ("Diagnostic", Capability::Diagnostics),
            ("TreeItem", Capability::Views),
            ("CompletionItem", Capability::Languages),
            ("StatusBarAlignment", Capability::Window),
            ("ColorThemeKind", Capability::Window),
            ("ShellExecution", Capability::Tasks),
            ("DebugAdapterExecutable", Capability::Debug),
        ] {
            assert_eq!(capability_of(path), capability, "{path}");
        }
    }
}
