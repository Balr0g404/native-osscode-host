//! Static analysis of an extension's code (docs/PLAN.md §12 B): starting from
//! its `main` entry point, every reachable local file and bundled package
//! is parsed with Oxc to find the `vscode` APIs it uses, the Node built-ins
//! and packages it needs, native modules, and the dynamic features that
//! make static analysis less certain.
//!
//! Bindings are resolved through scopes (`oxc_semantic`): minified bundles
//! reuse the same short names in every function, and a name that is the
//! `vscode` module in one of them says nothing about the others.

use crate::api::ApiSurface;
use native_osscode_manifest::Manifest;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, BindingIdentifier, BindingPattern,
    CallExpression, ComputedMemberExpression, ExportAllDeclaration, ExportNamedDeclaration,
    Expression, IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier,
    ImportExpression, ModuleExportName, NewExpression, ObjectProperty, PropertyKey, Statement,
    StaticMemberExpression, StringLiteral, TemplateLiteral, VariableDeclarator,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_semantic::{Scoping, SemanticBuilder, SymbolId};
use oxc_span::SourceType;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// `require('module').builtinModules` of Node 24, without the internal
/// `_`-prefixed ones. Names starting with `node:` exist only with it.
pub const NODE_BUILTINS: &[&str] = &[
    "assert",
    "assert/strict",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "dns/promises",
    "domain",
    "events",
    "fs",
    "fs/promises",
    "http",
    "http2",
    "https",
    "inspector",
    "inspector/promises",
    "module",
    "net",
    "node:sea",
    "node:sqlite",
    "node:test",
    "node:test/reporters",
    "os",
    "path",
    "path/posix",
    "path/win32",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "readline/promises",
    "repl",
    "stream",
    "stream/consumers",
    "stream/promises",
    "stream/web",
    "string_decoder",
    "sys",
    "timers",
    "timers/promises",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "util/types",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

/// Packages whose only purpose is loading a compiled Node-API addon.
const NATIVE_LOADERS: &[&str] = &[
    "bindings",
    "node-gyp-build",
    "node-pre-gyp",
    "@mapbox/node-pre-gyp",
    "prebuild-install",
];

/// File names only code patching VS Code's own UI refers to (docs/PLAN.md §17).
const WORKBENCH_FILES: &[&str] = &[
    "workbench.html",
    "workbench.desktop.main.css",
    "workbench.desktop.main.js",
    "workbench.web.main.css",
    "workbench.web.main.js",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleSystem {
    CommonJs,
    Esm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    pub max_files: usize,
    pub max_file_bytes: u64,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_files: 5_000,
            max_file_bytes: 64 << 20,
        }
    }
}

/// How an API use was found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ApiUse {
    /// Recognised only by its shape (`<anything>.window.showInformationMessage`)
    /// in a bundle that hides how it reaches the `vscode` module.
    pub inferred: bool,
}

/// Everything static analysis found. Paths are relative to the extension
/// folder.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanResult {
    /// The resolved `main` entry point.
    pub entry: Option<PathBuf>,
    /// `main` is declared but resolves to no file.
    pub entry_missing: bool,
    pub module_system: Option<ModuleSystem>,
    pub files_parsed: usize,
    pub parse_failures: Vec<(PathBuf, String)>,
    /// Local or package specifiers that resolve to nothing.
    pub unresolved: BTreeSet<String>,
    /// `vscode` API paths (`window.showInformationMessage`, `Uri`) in use.
    pub api_uses: BTreeMap<String, ApiUse>,
    /// `vscode` members that are not in `vscode.d.ts` (proposed or newer
    /// APIs, or typos).
    pub unknown_apis: BTreeSet<String>,
    /// The module or one of its namespaces used as a value (passed around,
    /// indexed dynamically): what is done with it cannot be seen.
    pub opaque_vscode_uses: usize,
    pub node_builtins: BTreeSet<String>,
    pub packages: BTreeSet<String>,
    /// Evidence of compiled Node-API addons.
    pub native_modules: BTreeSet<String>,
    /// `require`/`import()` of a computed specifier.
    pub dynamic_requires: usize,
    /// `eval` and `Function` constructors.
    pub dynamic_code: usize,
    /// Assignments to module-loading internals (`require.extensions`,
    /// `Module._load`, ...).
    pub module_hooks: bool,
    pub workbench_markers: BTreeSet<String>,
    pub file_limit_reached: bool,
    pub references_vscode: bool,
    /// `import ... from 'vscode'`, `export ... from 'vscode'` or
    /// `import('vscode')`: the module must be resolvable as an ES module.
    pub imports_vscode_as_esm: bool,
    /// `new Worker(...)`: worker scripts are loaded by path and not analyzed.
    pub starts_workers: bool,
    /// Files the code requires that are not JavaScript (`.ts`, `.wasm`, ...)
    /// and were therefore not analyzed. JSON and `.node` files are expected.
    pub skipped_files: BTreeSet<String>,
}

/// Deepest bracket nesting analyzed; deeper files are refused rather than
/// risk exhausting the stack or quadratic parse times on crafted input.
/// Real bundles stay far below (Prettier's own bundle: 131).
const MAX_NESTING: usize = 1_000;

/// Stack of the thread the scan runs on: generous, since both the parser
/// and the visitor recurse into long member chains.
const SCAN_STACK_BYTES: usize = 512 << 20;

fn builtin_name(specifier: &str) -> Option<String> {
    let name = specifier.strip_prefix("node:").unwrap_or(specifier);
    if NODE_BUILTINS.contains(&name) {
        Some(name.to_string())
    } else {
        let prefixed = format!("node:{name}");
        NODE_BUILTINS
            .contains(&prefixed.as_str())
            .then_some(prefixed)
    }
}

fn is_relative(specifier: &str) -> bool {
    specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../")
}

/// `dir` (relative to the extension root) joined with `path` the way Node
/// and VS Code join, or `None` if it leaves the extension folder.
fn join_inside(dir: &Path, path: &str) -> Option<PathBuf> {
    let mut parts: Vec<String> = dir
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    for segment in path.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other.to_string()),
        }
    }
    Some(parts.iter().collect())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut text = path.as_os_str().to_owned();
    text.push(suffix);
    PathBuf::from(text)
}

/// Node's file resolution for `relative` (inside `root`): the file itself,
/// then `.js`, `.json`, `.node`, then a folder's `package.json` `main` or
/// `index.js`.
fn resolve_file(root: &Path, relative: &Path, depth: usize) -> Option<PathBuf> {
    let absolute = root.join(relative);
    if absolute.is_file() {
        return Some(relative.to_path_buf());
    }
    for suffix in [".js", ".json", ".node"] {
        let candidate = with_suffix(relative, suffix);
        if root.join(&candidate).is_file() {
            return Some(candidate);
        }
    }
    if absolute.is_dir() && depth < 8 {
        if let Some(main) = read_package(&absolute).and_then(|package| {
            package
                .get("main")
                .and_then(|main| main.as_str())
                .map(str::to_string)
        }) {
            if let Some(found) =
                join_inside(relative, &main).and_then(|main| resolve_file(root, &main, depth + 1))
            {
                return Some(found);
            }
        }
        for index in ["index.js", "index.json", "index.node"] {
            let candidate = relative.join(index);
            if root.join(&candidate).is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn read_package(dir: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(dir.join("package.json")).ok()?).ok()
}

/// A package's entry for `require`: `exports` (a string, or the first of the
/// `require`/`node`/`default`/`import` conditions, under `.` or at the top),
/// then `main`, then `index.js`.
fn package_entry(root: &Path, package: &Path) -> Option<PathBuf> {
    let manifest = read_package(&root.join(package));
    let exported = manifest
        .as_ref()
        .and_then(|manifest| export_target(manifest.get("exports")?, "."));
    if let Some(found) = exported
        .and_then(|target| join_inside(package, &target))
        .and_then(|target| resolve_file(root, &target, 0))
    {
        return Some(found);
    }
    resolve_file(root, package, 0)
}

/// The file `exports` maps `subpath` (`.` or `./sub`) to for `require`,
/// following nested conditions (`require`, `node`, `default`, `import`).
fn export_target(exports: &serde_json::Value, subpath: &str) -> Option<String> {
    fn conditions(value: &serde_json::Value, depth: usize) -> Option<String> {
        match value {
            serde_json::Value::String(target) => Some(target.clone()),
            serde_json::Value::Object(map) if depth < 8 => ["require", "node", "default", "import"]
                .iter()
                .find_map(|condition| conditions(map.get(*condition)?, depth + 1)),
            _ => None,
        }
    }
    match exports {
        serde_json::Value::String(_) if subpath == "." => conditions(exports, 0),
        serde_json::Value::Object(map) if map.keys().any(|key| key.starts_with('.')) => {
            conditions(map.get(subpath)?, 0)
        }
        serde_json::Value::Object(_) if subpath == "." => conditions(exports, 0),
        _ => None,
    }
}

/// `package` and its subpath in a bare specifier (`@scope/name/sub`).
fn split_package(specifier: &str) -> (&str, &str) {
    let mut end = specifier.find('/').unwrap_or(specifier.len());
    if specifier.starts_with('@') {
        end = specifier[end + 1..]
            .find('/')
            .map_or(specifier.len(), |next| end + 1 + next);
    }
    let (name, rest) = specifier.split_at(end.min(specifier.len()));
    (name, rest.trim_start_matches('/'))
}

/// Resolves a bare specifier through the `node_modules` folders from `dir`
/// up to the extension root.
fn resolve_package(root: &Path, dir: &Path, name: &str, subpath: &str) -> Option<PathBuf> {
    let mut current = Some(dir.to_path_buf());
    while let Some(dir) = current {
        let package = dir.join("node_modules").join(name);
        if root.join(&package).is_dir() {
            if subpath.is_empty() {
                return package_entry(root, &package);
            }
            let exported = read_package(&root.join(&package)).and_then(|manifest| {
                export_target(manifest.get("exports")?, &format!("./{subpath}"))
            });
            let target = exported.unwrap_or_else(|| subpath.to_string());
            return join_inside(&package, &target).and_then(|path| resolve_file(root, &path, 0));
        }
        current = dir.parent().map(Path::to_path_buf);
        if dir.as_os_str().is_empty() {
            break;
        }
    }
    None
}

fn is_script(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("js" | "cjs" | "mjs") | None
    )
}

fn module_system(root: &Path, entry: &Path) -> ModuleSystem {
    match entry.extension().and_then(|extension| extension.to_str()) {
        Some("mjs") => return ModuleSystem::Esm,
        Some("cjs") => return ModuleSystem::CommonJs,
        _ => {}
    }
    let mut dir = entry.parent();
    while let Some(current) = dir {
        if let Some(package) = read_package(&root.join(current)) {
            let esm = package.get("type").and_then(|kind| kind.as_str()) == Some("module");
            return if esm {
                ModuleSystem::Esm
            } else {
                ModuleSystem::CommonJs
            };
        }
        dir = current.parent();
    }
    ModuleSystem::CommonJs
}

/// A literal string argument (`'x'` or `` `x` `` without substitutions).
fn literal_argument<'b>(argument: Option<&'b Argument<'_>>) -> Option<&'b str> {
    match argument? {
        Argument::StringLiteral(literal) => Some(literal.value.as_str()),
        Argument::TemplateLiteral(template) if template.expressions.is_empty() => template
            .quasis
            .first()?
            .value
            .cooked
            .as_ref()
            .map(|cooked| cooked.as_str()),
        _ => None,
    }
}

/// `require`, `module.require`, `require.main.require` or a function made
/// by `createRequire(...)`.
fn is_require_callee(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(id) => id.name.as_str() == "require",
        Expression::StaticMemberExpression(member)
            if member.property.name.as_str() == "require" =>
        {
            match &member.object {
                Expression::Identifier(object) => object.name.as_str() == "module",
                Expression::StaticMemberExpression(main) => {
                    main.property.name.as_str() == "main"
                        && matches!(&main.object, Expression::Identifier(id) if id.name.as_str() == "require")
                }
                _ => false,
            }
        }
        Expression::CallExpression(call) => match &call.callee {
            Expression::Identifier(id) => id.name.as_str() == "createRequire",
            Expression::StaticMemberExpression(member) => {
                member.property.name.as_str() == "createRequire"
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_require_of(expression: &Expression<'_>, module: &str) -> bool {
    match expression {
        Expression::CallExpression(call) => {
            is_require_callee(&call.callee)
                && literal_argument(call.arguments.first()) == Some(module)
        }
        Expression::ParenthesizedExpression(inner) => is_require_of(&inner.expression, module),
        _ => false,
    }
}

/// `require('vscode')`, possibly wrapped by a bundler's interop helper
/// (`__toESM(require("vscode"))`, `__importStar(...)`).
fn is_vscode_require(expression: &Expression<'_>) -> bool {
    if is_require_of(expression, "vscode") {
        return true;
    }
    match expression {
        Expression::CallExpression(call) => call
            .arguments
            .first()
            .and_then(Argument::as_expression)
            .is_some_and(is_vscode_require),
        Expression::ParenthesizedExpression(inner) => is_vscode_require(&inner.expression),
        _ => false,
    }
}

/// The property names of a member chain, base first, and its base: `a.b['c'].d`
/// gives `["b", "c", "d"]` and `a`. Stops at anything but static or
/// string-literal members.
fn member_chain<'b, 'a>(expression: &'b Expression<'a>) -> (Vec<String>, &'b Expression<'a>) {
    let mut properties = Vec::new();
    let mut current = expression;
    loop {
        match current {
            Expression::StaticMemberExpression(member) => {
                properties.push(member.property.name.as_str().to_string());
                current = &member.object;
            }
            Expression::ComputedMemberExpression(member) => match &member.expression {
                Expression::StringLiteral(key) => {
                    properties.push(key.value.as_str().to_string());
                    current = &member.object;
                }
                _ => break,
            },
            Expression::ParenthesizedExpression(inner) => current = &inner.expression,
            _ => break,
        }
    }
    properties.reverse();
    (properties, current)
}

/// A numeric literal as webpack writes module ids (`1398`).
fn module_id(value: f64) -> Option<String> {
    (value.fract() == 0.0 && value >= 0.0).then(|| format!("{value:.0}"))
}

/// Finds webpack module-table entries that only re-export `vscode`:
/// `1398(e){e.exports=require("vscode")}` or `91398:e=>{e.exports=require("vscode")}`.
#[derive(Default)]
struct WebpackVscodeModules {
    ids: HashSet<String>,
}

impl<'a> Visit<'a> for WebpackVscodeModules {
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let id = match &it.key {
            PropertyKey::NumericLiteral(number) => module_id(number.value),
            _ => None,
        };
        let body = match &it.value {
            Expression::FunctionExpression(function) => function.body.as_deref(),
            Expression::ArrowFunctionExpression(arrow) => Some(&*arrow.body),
            _ => None,
        };
        let exports_vscode = body.is_some_and(|body| {
            body.statements.iter().any(|statement| {
                let Statement::ExpressionStatement(statement) = statement else {
                    return false;
                };
                let Expression::AssignmentExpression(assignment) = &statement.expression else {
                    return false;
                };
                let exports = matches!(
                    &assignment.left,
                    AssignmentTarget::StaticMemberExpression(member)
                        if member.property.name.as_str() == "exports"
                );
                exports && is_require_of(&assignment.right, "vscode")
            })
        });
        if let (Some(id), true) = (id, exports_vscode) {
            self.ids.insert(id);
        }
        walk::walk_object_property(self, it);
    }
}

/// Identity of a binding: its symbol, or its name for an implicit global
/// (`x = require('vscode')` without a declaration).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Symbol(SymbolId),
    Global(String),
}

/// What one file contributes to the scan.
struct FileVisitor<'s> {
    surface: &'s ApiSurface,
    /// Webpack module ids that re-export `vscode`.
    webpack_ids: HashSet<String>,
    scoping: Option<Scoping>,
    /// Binding → path inside the `vscode` module (`[]` for the module).
    bindings: HashMap<Key, Vec<String>>,
    uses: BTreeSet<String>,
    inferred: BTreeSet<String>,
    unknown: BTreeSet<String>,
    specifiers: Vec<String>,
    references_vscode: bool,
    opaque: usize,
    dynamic_requires: usize,
    dynamic_code: usize,
    module_hooks: bool,
    native: BTreeSet<String>,
    markers: BTreeSet<String>,
    esm_vscode: bool,
    /// The module was stored somewhere (`module.exports = require('vscode')`).
    reexports: bool,
    starts_workers: bool,
}

/// esbuild/TypeScript default-import interop reads `.default`: `import vscode
/// from 'vscode'` becomes `import_vscode.default.window`.
fn without_default(mut path: Vec<String>) -> Vec<String> {
    while path.first().map(String::as_str) == Some("default") {
        path.remove(0);
    }
    path
}

impl<'s> FileVisitor<'s> {
    fn new(surface: &'s ApiSurface) -> Self {
        Self {
            surface,
            webpack_ids: HashSet::new(),
            scoping: None,
            bindings: HashMap::new(),
            uses: BTreeSet::new(),
            inferred: BTreeSet::new(),
            unknown: BTreeSet::new(),
            specifiers: Vec::new(),
            references_vscode: false,
            opaque: 0,
            dynamic_requires: 0,
            dynamic_code: 0,
            module_hooks: false,
            native: BTreeSet::new(),
            markers: BTreeSet::new(),
            esm_vscode: false,
            reexports: false,
            starts_workers: false,
        }
    }

    fn declared(identifier: &BindingIdentifier<'_>) -> Key {
        match identifier.symbol_id.get() {
            Some(symbol) => Key::Symbol(symbol),
            None => Key::Global(identifier.name.as_str().to_string()),
        }
    }

    fn referenced(&self, identifier: &IdentifierReference<'_>) -> Key {
        let symbol = identifier
            .reference_id
            .get()
            .and_then(|reference| self.scoping.as_ref()?.get_reference(reference).symbol_id());
        match symbol {
            Some(symbol) => Key::Symbol(symbol),
            None => Key::Global(identifier.name.as_str().to_string()),
        }
    }

    fn binding_of(&self, identifier: &IdentifierReference<'_>) -> Option<Vec<String>> {
        self.bindings.get(&self.referenced(identifier)).cloned()
    }

    fn specifier(&mut self, specifier: &str) {
        if specifier == "vscode" {
            self.references_vscode = true;
        }
        if specifier.ends_with(".node") || NATIVE_LOADERS.contains(&specifier) {
            self.native.insert(specifier.to_string());
        }
        self.specifiers.push(specifier.to_string());
    }

    /// The API path a full path inside the module names, if it names one
    /// completely: `window.showInformationMessage`, `Uri` — not the module
    /// itself nor a bare namespace.
    fn api_path(&self, full: &[String]) -> Option<String> {
        let head = full.first()?;
        if self.surface.is_namespace(head) {
            full.get(1).map(|member| format!("{head}.{member}"))
        } else {
            Some(head.clone())
        }
    }

    /// A use of `full` (a path inside the `vscode` module).
    fn record(&mut self, full: &[String]) {
        let full = without_default(full.to_vec());
        match self.api_path(&full) {
            Some(path) if self.surface.get(&path).is_some() => {
                self.uses.insert(path);
            }
            Some(path) => {
                self.unknown.insert(path);
            }
            None => self.opaque += 1,
        }
    }

    /// Binds a declaration pattern to `prefix` (a path inside the module).
    /// Destructuring reads the properties, so a complete API path is a use.
    fn bind(&mut self, pattern: &BindingPattern<'_>, prefix: Vec<String>) {
        match pattern {
            BindingPattern::BindingIdentifier(identifier) => {
                if self.api_path(&prefix).is_some() {
                    self.record(&prefix);
                }
                self.bindings.insert(Self::declared(identifier), prefix);
            }
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    match property.key.static_name() {
                        Some(key)
                            if !property.computed
                                || matches!(property.key, PropertyKey::StringLiteral(_)) =>
                        {
                            let mut path = prefix.clone();
                            path.push(key.to_string());
                            self.bind(&property.value, path);
                        }
                        _ => self.opaque += 1,
                    }
                }
                if object.rest.is_some() {
                    self.opaque += 1;
                }
            }
            BindingPattern::AssignmentPattern(assignment) => self.bind(&assignment.left, prefix),
            BindingPattern::ArrayPattern(_) => self.opaque += 1,
        }
    }

    /// `n(1398)` where webpack module 1398 re-exports `vscode`.
    fn is_webpack_vscode(&self, expression: &Expression<'_>) -> bool {
        let Expression::CallExpression(call) = expression else {
            return false;
        };
        if !matches!(call.callee, Expression::Identifier(_)) {
            return false;
        }
        match call.arguments.as_slice() {
            [Argument::NumericLiteral(number)] => {
                module_id(number.value).is_some_and(|id| self.webpack_ids.contains(&id))
            }
            _ => false,
        }
    }

    /// The path inside the `vscode` module `expression` evaluates to, if
    /// it is the module (`require('vscode')`, a webpack re-export) or a
    /// static path into it.
    fn vscode_value(&mut self, expression: &Expression<'_>) -> Option<Vec<String>> {
        if is_vscode_require(expression) || self.is_webpack_vscode(expression) {
            self.specifier("vscode");
            return Some(Vec::new());
        }
        match expression {
            Expression::Identifier(identifier) => self.binding_of(identifier),
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                let (properties, base) = member_chain(expression);
                let Expression::Identifier(base) = base else {
                    return None;
                };
                let mut path = self.binding_of(base)?;
                path.extend(properties);
                Some(without_default(path))
            }
            Expression::ParenthesizedExpression(inner) => self.vscode_value(&inner.expression),
            _ => None,
        }
    }

    /// Handles a whole member chain once (never its inner links).
    fn member(&mut self, expression: &Expression<'_>) {
        let (properties, base) = member_chain(expression);
        self.member_parts(properties, base);
    }

    fn check_markers(&mut self, text: &str) {
        for marker in WORKBENCH_FILES {
            if text.contains(marker) {
                self.markers.insert((*marker).to_string());
            }
        }
    }
}

impl<'a> Visit<'a> for FileVisitor<'_> {
    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        // Rebuild the expression view of this node from its parts.
        let (mut properties, base) = member_chain(&it.object);
        properties.push(it.property.name.as_str().to_string());
        self.member_parts(properties, base);
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        if let Expression::StringLiteral(key) = &it.expression {
            let (mut properties, base) = member_chain(&it.object);
            properties.push(key.value.as_str().to_string());
            self.member_parts(properties, base);
            return;
        }
        // `x[computed]`: what `x` is used for cannot be known.
        match &it.object {
            object @ (Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)) => self.member(object),
            object => self.visit_expression(object),
        }
        self.visit_expression(&it.expression);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if let Some(prefix) = self.binding_of(it) {
            if self.api_path(&prefix).is_none() {
                self.opaque += 1;
            }
        }
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(init) = &it.init {
            if let Some(prefix) = self.vscode_value(init) {
                self.bind(&it.id, prefix);
                return;
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(identifier) = &it.left {
            if let Some(prefix) = self.vscode_value(&it.right) {
                let key = self.referenced(identifier);
                self.bindings.insert(key, prefix);
                return;
            }
        }
        let stores_module = matches!(
            &it.left,
            AssignmentTarget::StaticMemberExpression(_)
                | AssignmentTarget::ComputedMemberExpression(_)
        ) && self.vscode_value(&it.right).is_some();
        if stores_module {
            // Whoever reads it back is beyond what bindings can follow.
            self.opaque += 1;
            self.reexports = true;
            return;
        }
        let target = match &it.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                let (mut properties, base) = member_chain(&member.object);
                properties.push(member.property.name.as_str().to_string());
                Some((properties, base))
            }
            AssignmentTarget::ComputedMemberExpression(member) => {
                let (mut properties, base) = member_chain(&member.object);
                if let Expression::StringLiteral(key) = &member.expression {
                    properties.push(key.value.as_str().to_string());
                }
                Some((properties, base))
            }
            _ => None,
        };
        if let Some((properties, base)) = target {
            let base_name = match base {
                Expression::Identifier(identifier) => identifier.name.as_str(),
                _ => "",
            };
            let names: Vec<&str> = properties.iter().map(String::as_str).collect();
            let hooks = (base_name == "require" && names.first() == Some(&"extensions"))
                || names.last().is_some_and(|last| {
                    ["_load", "_resolveFilename", "_compile", "_extensions"].contains(last)
                })
                || names.ends_with(&["prototype", "require"]);
            if hooks {
                self.module_hooks = true;
            }
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if is_require_callee(&it.callee) && !it.arguments.is_empty() {
            match literal_argument(it.arguments.first()) {
                Some(specifier) => self.specifier(specifier),
                None => {
                    self.dynamic_requires += 1;
                    for argument in &it.arguments {
                        self.visit_argument(argument);
                    }
                }
            }
            if let Expression::CallExpression(maker) = &it.callee {
                walk::walk_call_expression(self, maker);
            }
            return;
        }
        if let Expression::Identifier(callee) = &it.callee {
            if matches!(callee.name.as_str(), "eval" | "Function") {
                self.dynamic_code += 1;
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        let mut callee = &it.callee;
        while let Expression::ParenthesizedExpression(inner) = callee {
            callee = &inner.expression;
        }
        match callee {
            Expression::Identifier(id) if id.name.as_str() == "Function" => self.dynamic_code += 1,
            Expression::Identifier(id) if id.name.as_str() == "Worker" => {
                self.starts_workers = true
            }
            Expression::StaticMemberExpression(member)
                if member.property.name.as_str() == "Worker" =>
            {
                self.starts_workers = true
            }
            _ => {}
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        match &it.source {
            Expression::StringLiteral(source) => {
                if source.value.as_str() == "vscode" {
                    self.esm_vscode = true;
                }
                self.specifier(source.value.as_str())
            }
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
                if let Some(cooked) = template
                    .quasis
                    .first()
                    .and_then(|q| q.value.cooked.as_ref())
                {
                    self.specifier(cooked.as_str());
                }
            }
            _ => self.dynamic_requires += 1,
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let source = it.source.value.as_str();
        self.specifier(source);
        if source != "vscode" {
            return;
        }
        self.esm_vscode = true;
        for specifier in it.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named) => {
                    let imported = match &named.imported {
                        ModuleExportName::IdentifierName(name) => name.name.as_str(),
                        ModuleExportName::IdentifierReference(name) => name.name.as_str(),
                        ModuleExportName::StringLiteral(name) => name.value.as_str(),
                    };
                    let prefix = vec![imported.to_string()];
                    if self.api_path(&prefix).is_some() {
                        self.record(&prefix);
                    }
                    self.bindings.insert(Self::declared(&named.local), prefix);
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                    self.bindings
                        .insert(Self::declared(&default.local), Vec::new());
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
                    self.bindings
                        .insert(Self::declared(&namespace.local), Vec::new());
                }
            }
        }
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        if let Some(source) = &it.source {
            if source.value.as_str() == "vscode" {
                self.esm_vscode = true;
                self.reexports = true;
                self.opaque += 1;
            }
            self.specifier(source.value.as_str());
        }
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        if it.source.value.as_str() == "vscode" {
            self.esm_vscode = true;
            self.reexports = true;
            self.opaque += 1;
        }
        self.specifier(it.source.value.as_str());
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        self.check_markers(it.value.as_str());
    }

    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        for quasi in &it.quasis {
            self.check_markers(quasi.value.raw.as_str());
        }
        walk::walk_template_literal(self, it);
    }
}

impl FileVisitor<'_> {
    /// A member chain given as its parts: a use when the base is a
    /// `vscode` binding; otherwise a shape-inferred candidate, then the
    /// base is visited on its own.
    fn member_parts(&mut self, properties: Vec<String>, base: &Expression<'_>) {
        if is_vscode_require(base) || self.is_webpack_vscode(base) {
            self.specifier("vscode");
            self.record(&properties);
            return;
        }
        if let Expression::Identifier(identifier) = base {
            if let Some(prefix) = self.binding_of(identifier) {
                let mut full = prefix;
                full.extend(properties);
                self.record(&full);
                return;
            }
            if identifier.name.as_str() == "process"
                && properties.first().map(String::as_str) == Some("dlopen")
            {
                self.native.insert("process.dlopen".into());
            }
        }
        if let Some(path) = properties.windows(2).find_map(|pair| {
            let path = format!("{}.{}", pair[0], pair[1]);
            (self.surface.is_namespace(&pair[0]) && self.surface.get(&path).is_some())
                .then_some(path)
        }) {
            self.inferred.insert(path);
        }
        self.visit_expression(base);
    }
}

/// Deepest `(`/`[`/`{` nesting of `text`, skipping strings, template text
/// and comments (regular expressions are not recognised: an estimate).
fn max_nesting(text: &str) -> usize {
    let bytes = text.as_bytes();
    let (mut depth, mut deepest, mut i) = (0usize, 0usize, 0usize);
    while i < bytes.len() {
        match bytes[i] {
            quote @ (b'"' | b'\'' | b'`') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i += 1;
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    deepest
}

/// Parses `text` as `path`'s kind of JavaScript, retrying a sloppy script
/// when module-or-script detection fails (`with`, legacy octal, ...).
fn parse_and_visit(path: &Path, text: &str, visitor: &mut FileVisitor<'_>) -> Result<(), String> {
    let nesting = max_nesting(text);
    if nesting > MAX_NESTING {
        return Err(format!(
            "nesting {nesting} levels deep (more than {MAX_NESTING}): not analyzed"
        ));
    }
    let attempts: &[SourceType] = match path.extension().and_then(|e| e.to_str()) {
        Some("mjs") => &[SourceType::mjs()],
        Some("cjs") => &[SourceType::cjs(), SourceType::script()],
        _ => &[SourceType::unambiguous(), SourceType::script()],
    };
    let mut first_error = None;
    for source_type in attempts {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, text, *source_type).parse();
        if parsed.errors.is_empty() && !parsed.panicked {
            let mut webpack = WebpackVscodeModules::default();
            webpack.visit_program(&parsed.program);
            visitor.webpack_ids = webpack.ids;
            // Fills in the symbol and reference ids the visitor resolves.
            let semantic = SemanticBuilder::new().build(&parsed.program).semantic;
            visitor.scoping = Some(semantic.into_scoping());
            visitor.visit_program(&parsed.program);
            return Ok(());
        }
        if first_error.is_none() {
            first_error = Some(
                parsed
                    .errors
                    .first()
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "parser gave up".into()),
            );
        }
    }
    Err(first_error.unwrap_or_default())
}

/// Scans the code reachable from `manifest.main` in `extension_dir`, on a
/// thread with a large stack (crafted input can nest deeply).
pub fn scan(extension_dir: &Path, manifest: &Manifest, limits: &ScanLimits) -> ScanResult {
    let (dir, manifest, limits) = (extension_dir.to_path_buf(), manifest.clone(), *limits);
    let entry = manifest.main.clone();
    std::thread::Builder::new()
        .name("native-osscode-scan".into())
        .stack_size(SCAN_STACK_BYTES)
        .spawn(move || scan_here(&dir, &manifest, &limits))
        .ok()
        .and_then(|thread| thread.join().ok())
        .unwrap_or_else(|| ScanResult {
            parse_failures: vec![(
                PathBuf::from(entry.unwrap_or_default()),
                "the analysis failed".into(),
            )],
            ..ScanResult::default()
        })
}

/// Whether `relative` stays inside `root` once symbolic links are resolved.
fn really_inside(root: &Path, relative: &Path) -> bool {
    match (root.canonicalize(), root.join(relative).canonicalize()) {
        (Ok(root), Ok(file)) => file.starts_with(root),
        _ => false,
    }
}

fn scan_here(extension_dir: &Path, manifest: &Manifest, limits: &ScanLimits) -> ScanResult {
    let mut result = ScanResult::default();
    let Some(main) = manifest.main.as_deref().filter(|main| !main.is_empty()) else {
        return result;
    };
    let Some(entry) = join_inside(Path::new(""), main)
        .and_then(|relative| resolve_file(extension_dir, &relative, 0))
        .filter(|entry| really_inside(extension_dir, entry))
    else {
        result.entry_missing = true;
        return result;
    };
    result.module_system = Some(module_system(extension_dir, &entry));
    result.entry = Some(entry.clone());

    let surface = ApiSurface::vscode();
    // Shapes seen in files that do not load `vscode` themselves: they count
    // if some file hands the module over (`module.exports = require('vscode')`).
    let mut pending_inferred = BTreeSet::new();
    let mut reexported = false;
    let mut queue = VecDeque::from([entry.clone()]);
    let mut seen = HashSet::from([entry]);
    while let Some(file) = queue.pop_front() {
        if result.files_parsed + result.parse_failures.len() >= limits.max_files {
            result.file_limit_reached = true;
            break;
        }
        let absolute = extension_dir.join(&file);
        let too_big = absolute
            .metadata()
            .map(|metadata| metadata.len() > limits.max_file_bytes)
            .unwrap_or(false);
        if too_big {
            result
                .parse_failures
                .push((file, format!("larger than {} bytes", limits.max_file_bytes)));
            continue;
        }
        let text = match std::fs::read(&absolute) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => {
                result.parse_failures.push((file, error.to_string()));
                continue;
            }
        };
        let mut visitor = FileVisitor::new(surface);
        if let Err(error) = parse_and_visit(&file, &text, &mut visitor) {
            result.parse_failures.push((file, error));
            continue;
        }
        result.files_parsed += 1;

        for path in visitor.uses {
            result.api_uses.insert(path, ApiUse { inferred: false });
        }
        if visitor.references_vscode {
            for path in visitor.inferred {
                result
                    .api_uses
                    .entry(path)
                    .or_insert(ApiUse { inferred: true });
            }
        } else {
            pending_inferred.extend(visitor.inferred);
        }
        reexported |= visitor.reexports;
        result.imports_vscode_as_esm |= visitor.esm_vscode;
        result.starts_workers |= visitor.starts_workers;
        result.references_vscode |= visitor.references_vscode;
        result.unknown_apis.extend(visitor.unknown);
        result.opaque_vscode_uses += visitor.opaque;
        result.dynamic_requires += visitor.dynamic_requires;
        result.dynamic_code += visitor.dynamic_code;
        result.module_hooks |= visitor.module_hooks;
        result.native_modules.extend(visitor.native);
        result.workbench_markers.extend(visitor.markers);

        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        for specifier in visitor.specifiers {
            if specifier == "vscode" {
                continue;
            }
            if let Some(name) = builtin_name(&specifier) {
                result.node_builtins.insert(name);
                continue;
            }
            let resolved = if is_relative(&specifier) {
                join_inside(&dir, &specifier).and_then(|path| resolve_file(extension_dir, &path, 0))
            } else if specifier.starts_with('/') || specifier.contains(':') {
                None
            } else {
                let (name, subpath) = split_package(&specifier);
                result.packages.insert(name.to_string());
                resolve_package(extension_dir, &dir, name, subpath)
            };
            let resolved = resolved.filter(|path| really_inside(extension_dir, path));
            match resolved {
                Some(path) => {
                    let extension = path.extension().and_then(|e| e.to_str());
                    if extension == Some("node") {
                        result.native_modules.insert(specifier.clone());
                    }
                    if is_script(&path) {
                        if seen.insert(path.clone()) {
                            queue.push_back(path);
                        }
                    } else if !matches!(extension, Some("json" | "node")) {
                        result
                            .skipped_files
                            .insert(path.to_string_lossy().replace('\\', "/"));
                    }
                }
                None => {
                    result.unresolved.insert(specifier);
                }
            }
        }
    }
    if reexported {
        for path in pending_inferred {
            result
                .api_uses
                .entry(path)
                .or_insert(ApiUse { inferred: true });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Temporary extension folder, removed on drop.
    struct Extension(PathBuf);

    impl Extension {
        fn new(main: Option<&str>, files: &[(&str, &str)]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-scan-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut manifest = serde_json::json!({
                "name": "x", "publisher": "p", "version": "1.0.0",
                "engines": { "vscode": "^1.80.0" }
            });
            if let Some(main) = main {
                manifest["main"] = main.into();
            }
            std::fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
            for (name, content) in files {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            Self(dir)
        }

        fn code_file(code: &str) -> Self {
            Self::new(Some("./main.js"), &[("main.js", code)])
        }

        fn scan(&self) -> ScanResult {
            self.scan_with(ScanLimits::default())
        }

        fn scan_with(&self, limits: ScanLimits) -> ScanResult {
            let manifest = Manifest::load(&self.0).unwrap();
            scan(&self.0, &manifest, &limits)
        }
    }

    impl Drop for Extension {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn apis(result: &ScanResult) -> Vec<(&str, bool)> {
        result
            .api_uses
            .iter()
            .map(|(path, usage)| (path.as_str(), usage.inferred))
            .collect()
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn tracks_the_ways_extensions_reach_the_vscode_module() {
        let extension = Extension::new(
            Some("./main.js"),
            &[(
                "main.js",
                r#"
                const vscode = require('vscode');
                vscode.window.showInformationMessage('hi');
                vscode.commands.registerCommand('x.run', () => {});
                new vscode.Disposable(() => {});
                vscode.Uri.file('/tmp');
                const { workspace, window: { createStatusBarItem } } = require("vscode");
                workspace.getConfiguration('x');
                createStatusBarItem();
                var import_vscode = __toESM(require("vscode"));
                import_vscode.languages.registerHoverProvider('x', {});
                const win = vscode.window;
                win.createOutputChannel('x');
                const { showErrorMessage } = vscode.window;
                showErrorMessage('boom');
                "#,
            )],
        );
        let result = extension.scan();
        assert_eq!(
            apis(&result),
            vec![
                ("Disposable", false),
                ("Uri", false),
                ("commands.registerCommand", false),
                ("languages.registerHoverProvider", false),
                ("window.createOutputChannel", false),
                ("window.createStatusBarItem", false),
                ("window.showErrorMessage", false),
                ("window.showInformationMessage", false),
                ("workspace.getConfiguration", false),
            ]
        );
        assert!(result.unknown_apis.is_empty(), "{:?}", result.unknown_apis);
        assert_eq!(result.opaque_vscode_uses, 0);
        assert_eq!(result.module_system, Some(ModuleSystem::CommonJs));
    }

    #[test]
    fn tracks_es_module_imports() {
        let extension = Extension::new(
            Some("./main.mjs"),
            &[(
                "main.mjs",
                r#"
                import * as vscode from 'vscode';
                import { window as w, env } from 'vscode';
                import defaultVscode from 'vscode';
                vscode.commands.executeCommand('x');
                w.showWarningMessage('careful');
                env.openExternal(null);
                defaultVscode.workspace.findFiles('**');
                "#,
            )],
        );
        let result = extension.scan();
        assert_eq!(
            apis(&result),
            vec![
                ("commands.executeCommand", false),
                ("env.openExternal", false),
                ("window.showWarningMessage", false),
                ("workspace.findFiles", false),
            ]
        );
        assert_eq!(result.module_system, Some(ModuleSystem::Esm));
    }

    #[test]
    fn apis_missing_from_vscode_d_ts_are_reported() {
        let extension = Extension::new(
            Some("./main.js"),
            &[(
                "main.js",
                "const v = require('vscode'); v.window.showSomethingProposed(); v.NotAThing;",
            )],
        );
        let result = extension.scan();
        assert!(result.api_uses.is_empty());
        assert_eq!(
            result.unknown_apis,
            set(&["NotAThing", "window.showSomethingProposed"])
        );
    }

    #[test]
    fn opaque_uses_of_the_module_are_counted() {
        let extension = Extension::new(
            Some("./main.js"),
            &[(
                "main.js",
                "const vscode = require('vscode'); register(vscode); vscode.window[name](); \
                 const w = vscode.window;",
            )],
        );
        let result = extension.scan();
        assert_eq!(
            result.opaque_vscode_uses, 2,
            "passed around, dynamic member"
        );
    }

    #[test]
    fn webpack_module_tables_are_followed_exactly() {
        // As in the ESLint and YAML bundles: `vscode` is a module-table
        // entry reached through `n(<id>)`; classes are only visible this way.
        let extension = Extension::new(
            Some("./dist/extension.js"),
            &[(
                "dist/extension.js",
                r#"
                (()=>{var t={1398(e){e.exports=require("vscode")},91398:e=>{"use strict";e.exports=require("vscode")},
                5317(e){e.exports=require("child_process")}},o={};function n(i){return t[i](o)}
                const i=n(1398);new i.Range(0,0,0,0);i.window.showInformationMessage("x");
                n(91398).commands.registerCommand("a",()=>{});n(5317).window.showErrorMessage("not vscode");})();
                "#,
            )],
        );
        let result = extension.scan();
        assert_eq!(
            apis(&result),
            vec![
                ("Range", false),
                ("commands.registerCommand", false),
                ("window.showErrorMessage", true),
                ("window.showInformationMessage", false),
            ]
        );
    }

    #[test]
    fn bindings_follow_scopes_not_names() {
        // Minified bundles reuse short names in every function: `r` is the
        // vscode module in one, a language client library in the other.
        let extension = Extension::new(
            Some("./main.js"),
            &[(
                "main.js",
                r#"
                function a(){ const r = require('vscode'); r.window.showInformationMessage(); }
                function b(){ const r = other(); r.LanguageClient; r.window.fakeOne(); new r.Disposable(); }
                function c(r){ r.commands.registerCommand('x'); }
                "#,
            )],
        );
        let result = extension.scan();
        // `c`'s parameter may well be the module: only its shape says so.
        assert_eq!(
            apis(&result),
            vec![
                ("commands.registerCommand", true),
                ("window.showInformationMessage", false)
            ]
        );
        assert!(result.unknown_apis.is_empty(), "{:?}", result.unknown_apis);
    }

    #[test]
    fn bundles_that_hide_the_binding_are_scanned_by_shape() {
        let extension = Extension::new(
            Some("./dist/extension.js"),
            &[(
                "dist/extension.js",
                r#"
                var e={v:function(){return require("vscode")}};
                e.v().window.showInformationMessage("x");const r=e.v();r.commands.registerCommand("a",()=>{});
                process.env.HOME; foo.window.open(); r.window.notAnApi();
                "#,
            )],
        );
        let result = extension.scan();
        assert_eq!(
            apis(&result),
            vec![
                ("commands.registerCommand", true),
                ("window.showInformationMessage", true),
            ]
        );
        assert!(result.unknown_apis.is_empty(), "no guess on unknown names");
    }

    #[test]
    fn shapes_are_ignored_in_code_that_never_loads_vscode() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                ("main.js", "require('./lib');"),
                ("lib.js", "x.window.showInformationMessage('not vscode');"),
            ],
        );
        assert!(extension.scan().api_uses.is_empty());
    }

    #[test]
    fn follows_local_files_and_packages() {
        let extension = Extension::new(
            Some("./out/main"),
            &[
                (
                    "out/main.js",
                    "const a = require('./lib/a'); require('dep'); require('./missing'); \
                     require('../../outside'); require('fs'); require('node:child_process'); \
                     import('worker_threads'); require('./data.json');",
                ),
                ("out/lib/a.js", "require('../b');"),
                (
                    "out/b.js",
                    "const vscode = require('vscode'); vscode.window.createTerminal();",
                ),
                ("out/data.json", "{}"),
                (
                    "node_modules/dep/package.json",
                    r#"{ "main": "lib/index.js" }"#,
                ),
                (
                    "node_modules/dep/lib/index.js",
                    "export { thing } from './thing.mjs'; import 'os';",
                ),
                (
                    "node_modules/dep/lib/thing.mjs",
                    "import { debug } from 'vscode'; debug.startDebugging();",
                ),
            ],
        );
        let result = extension.scan();
        assert_eq!(result.files_parsed, 5);
        assert_eq!(
            apis(&result),
            vec![
                ("debug.startDebugging", false),
                ("window.createTerminal", false)
            ]
        );
        assert_eq!(
            result.node_builtins,
            set(&["child_process", "fs", "os", "worker_threads"])
        );
        assert_eq!(result.packages, set(&["dep"]));
        assert_eq!(result.unresolved, set(&["../../outside", "./missing"]));
        assert!(result.references_vscode);
    }

    #[test]
    fn detects_what_the_runtime_must_provide() {
        let extension = Extension::new(
            Some("./main.js"),
            &[(
                "main.js",
                r#"
                require('./build/Release/addon.node');
                require('bindings')('other');
                require.extensions['.txt'] = () => {};
                const Module = require('module');
                Module._load = function () {};
                require(dynamicName);
                eval('1 + 1');
                new Function('return 1');
                process.dlopen(module, 'x.node');
                "#,
            )],
        );
        let result = extension.scan();
        assert_eq!(
            result.native_modules,
            set(&["./build/Release/addon.node", "bindings", "process.dlopen"])
        );
        assert!(result.module_hooks);
        assert_eq!(result.dynamic_requires, 1);
        assert_eq!(result.dynamic_code, 2);
        assert_eq!(result.node_builtins, set(&["module"]));
    }

    #[test]
    fn detects_workbench_patching() {
        let extension = Extension::new(
            Some("./main.js"),
            &[(
                "main.js",
                r#"
                const vscode = require('vscode');
                const css = require('path').join(vscode.env.appRoot, 'out/vs/workbench/workbench.desktop.main.css');
                const html = `${vscode.env.appRoot}/out/vs/code/electron-sandbox/workbench/workbench.html`;
                "#,
            )],
        );
        let result = extension.scan();
        assert!(result.api_uses.contains_key("env.appRoot"));
        assert_eq!(
            result.workbench_markers,
            set(&["workbench.desktop.main.css", "workbench.html"])
        );
    }

    #[test]
    fn entry_points_resolve_like_node() {
        for (main, file) in [
            ("./out/extension", "out/extension.js"),
            ("out/extension.js", "out/extension.js"),
            ("./dist/main.cjs", "dist/main.cjs"),
            ("./lib", "lib/index.js"),
        ] {
            let extension = Extension::new(Some(main), &[(file, "")]);
            let result = extension.scan();
            assert_eq!(result.entry.as_deref(), Some(Path::new(file)), "{main}");
            assert!(!result.entry_missing);
        }
    }

    #[test]
    fn a_missing_entry_point_is_reported() {
        let result = Extension::new(Some("./out/gone.js"), &[]).scan();
        assert!(result.entry_missing);
        assert_eq!(result.entry, None);
        assert_eq!(result.files_parsed, 0);
    }

    #[test]
    fn an_extension_without_code_has_nothing_to_scan() {
        let result = Extension::new(None, &[]).scan();
        assert!(!result.entry_missing);
        assert_eq!(result.entry, None);
        assert_eq!(result.module_system, None);
    }

    #[test]
    fn es_modules_are_recognised_by_package_type() {
        let extension = Extension::new(Some("./main.js"), &[("main.js", "export const x = 1;")]);
        let package = extension.0.join("package.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&package).unwrap()).unwrap();
        manifest["type"] = "module".into();
        std::fs::write(&package, manifest.to_string()).unwrap();
        assert_eq!(extension.scan().module_system, Some(ModuleSystem::Esm));
    }

    #[test]
    fn sloppy_scripts_still_parse() {
        // Valid scripts that are invalid modules: `with`, legacy octal.
        let extension = Extension::new(
            Some("./main.js"),
            &[("main.js", "with (Math) { max(1, 2); } var n = 017; require('vscode').window.showInformationMessage();")],
        );
        let result = extension.scan();
        assert!(
            result.parse_failures.is_empty(),
            "{:?}",
            result.parse_failures
        );
        assert_eq!(
            apis(&result),
            vec![("window.showInformationMessage", false)]
        );
    }

    #[test]
    fn unparseable_files_are_reported() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                ("main.js", "require('./broken');"),
                ("broken.js", "function ("),
            ],
        );
        let result = extension.scan();
        assert_eq!(result.files_parsed, 1);
        assert_eq!(result.parse_failures.len(), 1);
        assert_eq!(result.parse_failures[0].0, Path::new("broken.js"));
    }

    #[test]
    fn the_file_limit_is_honoured() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                ("main.js", "require('./a'); require('./b');"),
                ("a.js", ""),
                ("b.js", ""),
            ],
        );
        let result = extension.scan_with(ScanLimits {
            max_files: 2,
            ..ScanLimits::default()
        });
        assert_eq!(result.files_parsed, 2);
        assert!(result.file_limit_reached);
    }

    #[test]
    fn es_module_imports_of_vscode_are_flagged() {
        // No host resolves `vscode` for `import` today; createRequire works.
        for (file, code, flagged) in [
            (
                "main.mjs",
                "import * as vscode from 'vscode'; vscode.window.showInformationMessage();",
                true,
            ),
            ("main.mjs", "export * from 'vscode';", true),
            ("main.mjs", "const v = await import('vscode');", true),
            (
                "main.mjs",
                "import { createRequire } from 'node:module'; \
                 createRequire(import.meta.url)('vscode').window.showInformationMessage();",
                false,
            ),
        ] {
            let extension = Extension::new(Some(&format!("./{file}")), &[(file, code)]);
            let result = extension.scan();
            assert_eq!(result.imports_vscode_as_esm, flagged, "{code}");
            if !flagged {
                assert_eq!(
                    apis(&result),
                    vec![("window.showInformationMessage", false)]
                );
            }
        }
    }

    #[test]
    fn a_re_exported_vscode_module_is_opaque_and_its_shapes_count_everywhere() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                ("vs.js", "module.exports = require('vscode');"),
                (
                    "main.js",
                    "require('./vs').window.createWebviewPanel('a', 'b', 1, {});",
                ),
            ],
        );
        let result = extension.scan();
        assert!(result.opaque_vscode_uses >= 1);
        assert_eq!(apis(&result), vec![("window.createWebviewPanel", true)]);
    }

    #[test]
    fn default_interop_is_transparent() {
        let extension = Extension::code_file(
            "__importDefault(require('vscode')).default.window.showInformationMessage(); \
             const v = __toESM(require('vscode')); v.default.commands.registerCommand('x');",
        );
        let result = extension.scan();
        assert_eq!(
            apis(&result),
            vec![
                ("commands.registerCommand", false),
                ("window.showInformationMessage", false)
            ]
        );
        assert!(result.unknown_apis.is_empty(), "{:?}", result.unknown_apis);
    }

    #[test]
    fn other_ways_to_require_are_followed() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                (
                    "main.js",
                    "module.require('./x'); require.main.require('./y');",
                ),
                ("x.js", ""),
                ("y.js", ""),
            ],
        );
        assert_eq!(extension.scan().files_parsed, 3);
    }

    #[test]
    fn code_the_scan_cannot_follow_is_recorded() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                (
                    "main.js",
                    "const { Worker } = require('worker_threads'); new Worker(__dirname + '/w.js'); \
                     require('./impl.ts');",
                ),
                ("impl.ts", "export const x: number = 1;"),
            ],
        );
        let result = extension.scan();
        assert!(result.starts_workers);
        assert_eq!(result.skipped_files, set(&["impl.ts"]));
    }

    #[test]
    fn nesting_too_deep_is_a_parse_failure_not_a_crash() {
        let code = format!("x = {}1{};", "(".repeat(5_000), ")".repeat(5_000));
        let extension = Extension::code_file(&code);
        let started = std::time::Instant::now();
        let result = extension.scan();
        assert_eq!(result.parse_failures.len(), 1);
        assert!(
            result.parse_failures[0].1.contains("nesting"),
            "{:?}",
            result.parse_failures
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn very_long_member_chains_do_not_crash() {
        let code = format!("const v = require('vscode'); v{};", ".a".repeat(200_000));
        let result = Extension::code_file(&code).scan();
        assert_eq!(result.files_parsed, 1);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_leaving_the_extension_are_not_followed() {
        let outside = Extension::new(
            None,
            &[(
                "secret.js",
                "require('vscode').window.showInformationMessage();",
            )],
        );
        let extension = Extension::new(Some("./main.js"), &[("main.js", "require('./link');")]);
        std::os::unix::fs::symlink(outside.0.join("secret.js"), extension.0.join("link.js"))
            .unwrap();
        let result = extension.scan();
        assert_eq!(result.files_parsed, 1);
        assert_eq!(result.unresolved, set(&["./link"]));
    }

    #[test]
    fn package_exports_conditions_and_subpaths_resolve() {
        let extension = Extension::new(
            Some("./main.js"),
            &[
                ("main.js", "require('dep'); require('dep/sub');"),
                (
                    "node_modules/dep/package.json",
                    r#"{ "exports": { ".": { "node": { "require": "./cjs.js", "import": "./esm.mjs" } }, "./sub": { "default": "./sub.js" } } }"#,
                ),
                ("node_modules/dep/cjs.js", ""),
                ("node_modules/dep/sub.js", ""),
            ],
        );
        let result = extension.scan();
        assert!(result.unresolved.is_empty(), "{:?}", result.unresolved);
        assert_eq!(result.files_parsed, 3);
    }

    #[test]
    fn webpack_ids_only_count_through_a_plain_function_call() {
        let extension = Extension::code_file(
            r#"var t={1398(e){e.exports=require("vscode")}};function n(i){return t[i]()}
            a.b(1398).window.createOutputChannel("x");n(1398).window.showInformationMessage("y");"#,
        );
        let result = extension.scan();
        assert_eq!(
            apis(&result),
            vec![
                ("window.createOutputChannel", true),
                ("window.showInformationMessage", false)
            ]
        );
    }
}
