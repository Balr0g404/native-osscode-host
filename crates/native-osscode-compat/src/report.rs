//! The compatibility report (docs/PLAN.md §13–14): what an extension needs set
//! against what the host provides, on separate axes — API coverage,
//! runtimes, platforms, contributions, blockers, analysis confidence — and
//! a status that favours critical dependencies over a global score.

use crate::api::{capability_of, Capability, VSCODE_API_VERSION};
use crate::scan::{scan, ModuleSystem, ScanLimits, ScanResult};
use native_osscode_manifest::{
    ActivationEvent, ExtensionType, Manifest, ManifestError, ProductVersion,
};
use native_osscode_platform::Os;
use native_osscode_runtime::{
    DenoRuntime, ExtensionRuntime, NodeRuntime, PlatformSupport, RuntimeCapabilities, RuntimeKind,
    Support,
};
use native_osscode_vsix::{IfInstalled, Installer, Vsix, VsixError};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

/// Contribution points whose absence means the extension's main feature
/// cannot exist (a custom editor, a notebook, ...), not just a gap.
const CRITICAL_CONTRIBUTIONS: &[&str] = &[
    "customEditors",
    "notebooks",
    "notebookRenderer",
    "authentication",
    "terminal",
];

/// `create*` APIs whose object is an extension's feature itself (a WebView,
/// a tree view, a linter's diagnostics...). Every `register*` API is
/// critical too: it registers a provider or handler the host must call.
/// Everyday helpers (output channels, status bar items, quick picks) are
/// not: missing them is a gap, not a blocker.
const CRITICAL_CREATES: &[&str] = &[
    "createWebviewPanel",
    "createTreeView",
    "createTerminal",
    "createSourceControl",
    "createTestController",
    "createNotebookController",
    "createCommentController",
    "createChatParticipant",
    "createDiagnosticCollection",
    "createTaskProvider",
];

/// Activation event kinds the host can fire: those the editor reports to
/// `ExtensionHost::activate_on` (startup, a command invoked, a document of a
/// language opened, a view shown, debugging) and `ExtensionHost::activate_for_workspace` (a folder
/// holds a file).
const HOST_ACTIVATION: &[&str] = &[
    "*",
    "onStartupFinished",
    "onCommand",
    "onLanguage",
    "onView",
    "workspaceContains",
    "onDebug",
    "onDebugResolve",
    "onDebugInitialConfigurations",
    "onDebugDynamicConfigurations",
    "onDebugAdapterProtocolTracker",
];

/// (OS, CPU) targets of docs/PLAN.md §31, and the CPU CI runs each OS on.
const TARGETS: &[(Os, &str)] = &[
    (Os::Linux, "x86_64"),
    (Os::Linux, "aarch64"),
    (Os::Windows, "x86_64"),
    (Os::Windows, "aarch64"),
    (Os::MacOs, "aarch64"),
    (Os::MacOs, "x86_64"),
];

fn ci_arch(os: Os) -> &'static str {
    match os {
        Os::Linux | Os::Windows => "x86_64",
        Os::MacOs => "aarch64",
    }
}

/// The kind an activation event is fired by (`onCommand`, `onLanguage`...).
fn activation_kind(event: &ActivationEvent) -> String {
    match event {
        ActivationEvent::Startup => "*".into(),
        ActivationEvent::OnStartupFinished => "onStartupFinished".into(),
        ActivationEvent::OnCommand(_) => "onCommand".into(),
        ActivationEvent::OnLanguage(_) => "onLanguage".into(),
        ActivationEvent::WorkspaceContains(_) => "workspaceContains".into(),
        ActivationEvent::OnView(_) => "onView".into(),
        ActivationEvent::OnUri(_) => "onUri".into(),
        ActivationEvent::Other(event) => event.split(':').next().unwrap_or_default().to_string(),
    }
}

/// Contribution points the host loads natively and hands to the editor.
const NATIVE_CONTRIBUTIONS: &[&str] = &[
    "themes",
    "iconThemes",
    "productIconThemes",
    "languages",
    "grammars",
    "snippets",
];

/// What the host provides, to analyze extensions against.
#[derive(Debug, Clone)]
pub struct HostSupport {
    /// JS runtimes available, with what each declares it can do.
    pub runtimes: Vec<(RuntimeKind, RuntimeCapabilities)>,
    /// Contribution points the host implements natively (loaders, editor
    /// surfaces). Absent means unsupported.
    pub contributions: BTreeMap<String, Level>,
    /// VS Code version the host stands for when checking `engines.vscode`;
    /// `None`: not checked.
    pub product: Option<ProductVersion>,
    /// Activation event kinds the host fires (`*`, `onCommand`, ...).
    pub activation: BTreeSet<String>,
}

impl HostSupport {
    /// native-osscode-host today: the Node and Deno runtimes, and the
    /// declarative loaders of M9 (`native_osscode_core::declarative`):
    /// color, file icon and product icon themes, languages, grammars and
    /// snippets.
    pub fn current() -> Self {
        Self {
            runtimes: vec![
                (
                    RuntimeKind::Node,
                    NodeRuntime::new("host.js").capabilities().clone(),
                ),
                (
                    RuntimeKind::Deno,
                    DenoRuntime::new("host.js").capabilities().clone(),
                ),
            ],
            contributions: NATIVE_CONTRIBUTIONS
                .iter()
                .map(|point| (point.to_string(), Level::Supported))
                .collect(),
            product: None,
            activation: HOST_ACTIVATION
                .iter()
                .map(|kind| kind.to_string())
                .collect(),
        }
    }

    fn fires(&self, event: &ActivationEvent) -> bool {
        self.activation.contains(&activation_kind(event))
    }

    fn supports_api(&self, path: &str) -> bool {
        self.runtimes
            .iter()
            .any(|(_, capabilities)| capabilities.supports_api(path))
    }
}

/// Overall verdict (docs/PLAN.md §13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Everything it needs is there, and the analysis saw all of it.
    Compatible,
    /// Everything seen is there, but part of the code could not be seen.
    LikelyCompatible,
    /// Some of what it needs is missing.
    Partial,
    /// It cannot work here.
    Unsupported,
    /// Too little could be seen to say.
    Unknown,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Status::Compatible => "COMPATIBLE",
            Status::LikelyCompatible => "LIKELY COMPATIBLE",
            Status::Partial => "PARTIAL",
            Status::Unsupported => "UNSUPPORTED",
            Status::Unknown => "UNKNOWN",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl fmt::Display for Confidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Confidence::High => "HIGH",
            Confidence::Medium => "MEDIUM",
            Confidence::Low => "LOW",
        })
    }
}

/// Support level of one thing (docs/PLAN.md §27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Supported,
    Partial,
    Unsupported,
}

impl From<Support> for Level {
    fn from(support: Support) -> Self {
        match support {
            Support::Supported => Level::Supported,
            Support::Partial => Level::Partial,
            Support::Unsupported => Level::Unsupported,
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Supported => "supported",
            Level::Partial => "partial",
            Level::Unsupported => "unsupported",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformStatus {
    /// A runtime that can run it is covered by automated tests there.
    Tested,
    Untested,
    Unsupported,
}

impl fmt::Display for PlatformStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlatformStatus::Tested => "tested",
            PlatformStatus::Untested => "untested",
            PlatformStatus::Unsupported => "unsupported",
        })
    }
}

/// What the extension's code needs from a JS runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Requirement {
    CommonJs,
    Esm,
    Npm,
    NodeApi,
    ChildProcess,
    WorkerThreads,
    ModuleHooks,
    /// `import ... from 'vscode'` in an ES module.
    VscodeEsmImport,
}

impl Requirement {
    fn support(self, capabilities: &RuntimeCapabilities) -> Support {
        match self {
            Requirement::CommonJs => capabilities.commonjs,
            Requirement::Esm => capabilities.esm,
            Requirement::Npm => capabilities.npm,
            Requirement::NodeApi => capabilities.node_api,
            Requirement::ChildProcess => capabilities.child_process,
            Requirement::WorkerThreads => capabilities.worker_threads,
            Requirement::ModuleHooks => capabilities.module_hooks,
            Requirement::VscodeEsmImport => capabilities.vscode_esm_import,
        }
    }
}

impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Requirement::CommonJs => "CommonJS",
            Requirement::Esm => "ES modules",
            Requirement::Npm => "npm packages",
            Requirement::NodeApi => "Node-API native addons",
            Requirement::ChildProcess => "child_process",
            Requirement::WorkerThreads => "worker_threads",
            Requirement::ModuleHooks => "module loading hooks",
            Requirement::VscodeEsmImport => "`import` of the vscode module from an ES module",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiUsage {
    pub path: String,
    pub capability: Capability,
    pub supported: bool,
    /// Recognised only by its shape in a bundle.
    pub inferred: bool,
}

/// Distinct APIs used and how many the host implements. Not a probability
/// that the extension works (docs/PLAN.md §13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiCoverage {
    pub apis: Vec<ApiUsage>,
    /// APIs used that `vscode.d.ts` does not have (proposed, newer, typos);
    /// never supported.
    pub unknown: Vec<String>,
    pub supported: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuntimeFit {
    pub runtime: String,
    pub support: Level,
    pub unmet: Vec<Requirement>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformFit {
    pub os: String,
    pub status: PlatformStatus,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActivationFit {
    pub event: String,
    /// The host fires this kind of event.
    pub supported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContributionFit {
    pub point: String,
    pub capability: Capability,
    pub support: Level,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    /// It cannot work here at all.
    Hard,
    /// A capability its main features depend on is missing.
    Capability,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Blocker {
    pub kind: BlockerKind,
    pub capability: Option<Capability>,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompatibilityReport {
    pub id: String,
    pub version: String,
    pub display_name: Option<String>,
    /// `declarative`, `executable` or `hybrid` (docs/PLAN.md §5).
    pub extension_type: String,
    pub status: Status,
    /// Capability blockers are present (status `PARTIAL / BLOCKED`).
    pub blocked: bool,
    pub confidence: Confidence,
    pub confidence_reasons: Vec<String>,
    pub api_coverage: ApiCoverage,
    pub requirements: Vec<Requirement>,
    pub node_builtins: Vec<String>,
    /// Empty when there is no desktop code to run.
    pub runtimes: Vec<RuntimeFit>,
    /// Empty when there is no desktop code to run.
    pub platforms: Vec<PlatformFit>,
    pub contributions: Vec<ContributionFit>,
    /// The activation events VS Code would use; empty without desktop code.
    pub activation: Vec<ActivationFit>,
    pub blockers: Vec<Blocker>,
    /// Runtime observation (docs/PLAN.md §12 C) comes with the compatibility
    /// database (M20); always `None` for now.
    pub observed: Option<String>,
    /// `vscode.d.ts` version the APIs were checked against.
    pub api_version: String,
}

#[derive(Debug)]
pub enum CompatError {
    Manifest(ManifestError),
    Vsix(VsixError),
    Io(std::io::Error),
}

impl fmt::Display for CompatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompatError::Manifest(error) => write!(f, "invalid manifest: {error}"),
            CompatError::Vsix(error) => error.fmt(f),
            CompatError::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for CompatError {}

fn contributes_something(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

fn contribution_capability(point: &str) -> Capability {
    match point {
        "themes" | "colors" => Capability::Themes,
        "iconThemes" | "icons" => Capability::Icons,
        "productIconThemes" => Capability::ProductIcons,
        "grammars" => Capability::Grammars,
        "snippets" => Capability::Snippets,
        "languages"
        | "jsonValidation"
        | "semanticTokenTypes"
        | "semanticTokenModifiers"
        | "semanticTokenScopes" => Capability::Languages,
        "commands" => Capability::Commands,
        "menus" | "submenus" => Capability::Menus,
        "keybindings" => Capability::Keybindings,
        "configuration" | "configurationDefaults" => Capability::Configuration,
        "views" | "viewsContainers" | "viewsWelcome" | "walkthroughs" => Capability::Views,
        "customEditors" => Capability::WebView,
        "debuggers" | "breakpoints" => Capability::Debug,
        "notebooks" | "notebookRenderer" => Capability::Notebook,
        "taskDefinitions" | "problemMatchers" | "problemPatterns" => Capability::Tasks,
        "terminal" => Capability::Terminal,
        "authentication" => Capability::Authentication,
        _ => Capability::Other,
    }
}

/// OS and CPUs a compiled addon was built for, from its header (ELF, PE,
/// thin or fat Mach-O). `None` CPU: not recognised, assumed to match any.
fn binary_targets(path: &Path) -> Vec<(Os, Option<&'static str>)> {
    use std::io::Read;
    let mut header = Vec::new();
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    if file.take(4096).read_to_end(&mut header).is_err() || header.len() < 8 {
        return Vec::new();
    }
    let u16_le = |at: usize| {
        header
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_le = |at: usize| {
        header
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u32_be = |at: usize| {
        header
            .get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mach_cpu = |cpu: u32| match cpu {
        0x0100_0007 => Some("x86_64"),
        0x0100_000c => Some("aarch64"),
        7 => Some("x86"),
        12 => Some("arm"),
        _ => None,
    };
    match header[..4] {
        [0x7f, b'E', b'L', b'F'] => {
            let machine = if header[5] == 2 {
                header.get(18..20).map(|b| u16::from_be_bytes([b[0], b[1]]))
            } else {
                u16_le(18)
            };
            let cpu = match machine {
                Some(0x3e) => Some("x86_64"),
                Some(0xb7) => Some("aarch64"),
                Some(0x03) => Some("x86"),
                Some(0x28) => Some("arm"),
                _ => None,
            };
            vec![(Os::Linux, cpu)]
        }
        [b'M', b'Z', ..] => {
            let cpu = u32_le(0x3c).and_then(|offset| {
                let offset = offset as usize;
                if header.get(offset..offset + 4) != Some(b"PE\0\0") {
                    return None;
                }
                match u16_le(offset + 4)? {
                    0x8664 => Some("x86_64"),
                    0xaa64 => Some("aarch64"),
                    0x014c => Some("x86"),
                    _ => None,
                }
            });
            vec![(Os::Windows, cpu)]
        }
        [0xcf | 0xce, 0xfa, 0xed, 0xfe] => vec![(Os::MacOs, u32_le(4).and_then(mach_cpu))],
        [0xfe, 0xed, 0xfa, 0xcf | 0xce] => vec![(Os::MacOs, u32_be(4).and_then(mach_cpu))],
        [0xca, 0xfe, 0xba, 0xbe] => {
            let count = u32_be(4).unwrap_or(0).min(16) as usize;
            let cpus: Vec<_> = (0..count)
                .map(|index| (Os::MacOs, u32_be(8 + index * 20).and_then(mach_cpu)))
                .collect();
            if cpus.is_empty() {
                vec![(Os::MacOs, None)]
            } else {
                cpus
            }
        }
        _ => Vec::new(),
    }
}

/// The `.node` binaries shipped in the package, and what they target.
fn native_binaries(root: &Path) -> (usize, Vec<(Os, Option<&'static str>)>) {
    let mut count = 0;
    let mut targets = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut visited = 0;
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 200_000 {
                return (count, targets);
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|e| e == "node") {
                count += 1;
                targets.extend(binary_targets(&path));
            }
        }
    }
    (count, targets)
}

fn os_name(os: Os) -> &'static str {
    match os {
        Os::Linux => "Linux",
        Os::Windows => "Windows",
        Os::MacOs => "macOS",
    }
}

fn rank(status: PlatformStatus) -> u8 {
    match status {
        PlatformStatus::Tested => 2,
        PlatformStatus::Untested => 1,
        PlatformStatus::Unsupported => 0,
    }
}

fn platform_status(support: PlatformSupport) -> PlatformStatus {
    match support {
        PlatformSupport::Tested => PlatformStatus::Tested,
        PlatformSupport::Untested => PlatformStatus::Untested,
        PlatformSupport::Unsupported => PlatformStatus::Unsupported,
    }
}

/// A `register*` API, or a `create*` one from [`CRITICAL_CREATES`].
fn is_critical(path: &str) -> bool {
    let Some((_, member)) = path.split_once('.') else {
        return false;
    };
    member.starts_with("register") || CRITICAL_CREATES.contains(&member)
}

/// Dependencies other than VS Code's built-in extensions (`vscode.*`).
fn third_party_dependencies(manifest: &Manifest) -> Vec<String> {
    manifest
        .extension_dependencies
        .iter()
        .chain(&manifest.extension_pack)
        .filter(|id| !id.key().starts_with("vscode."))
        .map(ToString::to_string)
        .collect()
}

fn confidence(scan: &ScanResult, manifest: &Manifest) -> (Confidence, Vec<String>) {
    let mut level = Confidence::High;
    let mut reasons = Vec::new();
    let mut lower = |to: Confidence, reason: String, reasons: &mut Vec<String>| {
        level = level.min(to);
        reasons.push(reason);
    };
    if let Some((file, error)) = scan
        .parse_failures
        .iter()
        .find(|(file, _)| Some(file) == scan.entry.as_ref())
    {
        lower(
            Confidence::Low,
            format!("the entry point {} does not parse: {error}", file.display()),
            &mut reasons,
        );
    }
    let hidden = scan.references_vscode && scan.api_uses.is_empty() && scan.unknown_apis.is_empty();
    if hidden {
        lower(
            Confidence::Low,
            "the code loads the `vscode` module but none of its uses can be seen".into(),
            &mut reasons,
        );
    } else if scan.opaque_vscode_uses > 0 {
        lower(
            Confidence::Medium,
            format!(
                "{} use(s) of the `vscode` module as a value, which cannot be followed",
                scan.opaque_vscode_uses
            ),
            &mut reasons,
        );
    }
    let inferred = scan
        .api_uses
        .values()
        .filter(|usage| usage.inferred)
        .count();
    if inferred > 0 {
        lower(
            Confidence::Medium,
            format!("{inferred} API use(s) recognised only by their shape in a bundle"),
            &mut reasons,
        );
    }
    if scan.dynamic_requires > 0 {
        lower(
            Confidence::Medium,
            format!(
                "{} require/import of computed module names",
                scan.dynamic_requires
            ),
            &mut reasons,
        );
    }
    if scan.dynamic_code > 0 {
        lower(
            Confidence::Medium,
            format!(
                "{} use(s) of eval or the Function constructor",
                scan.dynamic_code
            ),
            &mut reasons,
        );
    }
    if !scan.unresolved.is_empty() {
        let names: Vec<&str> = scan.unresolved.iter().map(String::as_str).collect();
        lower(
            Confidence::Medium,
            format!("modules not found in the package: {}", names.join(", ")),
            &mut reasons,
        );
    }
    let other_failures = scan
        .parse_failures
        .iter()
        .filter(|(file, _)| Some(file) != scan.entry.as_ref())
        .count();
    if other_failures > 0 {
        lower(
            Confidence::Medium,
            format!("{other_failures} file(s) could not be parsed"),
            &mut reasons,
        );
    }
    if scan.starts_workers {
        lower(
            Confidence::Medium,
            "starts worker threads, whose scripts are not analyzed".into(),
            &mut reasons,
        );
    }
    if scan.node_builtins.contains("child_process") {
        lower(
            Confidence::Medium,
            "starts child processes: what they run (e.g. a language server) is not analyzed".into(),
            &mut reasons,
        );
    }
    if !scan.skipped_files.is_empty() {
        let names: Vec<&str> = scan.skipped_files.iter().map(String::as_str).collect();
        lower(
            Confidence::Medium,
            format!(
                "requires files that are not JavaScript, not analyzed: {}",
                names.join(", ")
            ),
            &mut reasons,
        );
    }
    let others = third_party_dependencies(manifest);
    if !others.is_empty() {
        lower(
            Confidence::Medium,
            format!(
                "depends on other extensions, whose compatibility this report does not cover: {}",
                others.join(", ")
            ),
            &mut reasons,
        );
    }
    if scan.file_limit_reached {
        lower(
            Confidence::Medium,
            "too many files: the analysis stopped early".into(),
            &mut reasons,
        );
    }
    if !scan.workbench_markers.is_empty() && !scan.api_uses.contains_key("env.appRoot") {
        lower(
            Confidence::Medium,
            "mentions VS Code's own workbench files".into(),
            &mut reasons,
        );
    }
    (level, reasons)
}

fn build(
    extension_dir: &Path,
    manifest: &Manifest,
    scan: &ScanResult,
    host: &HostSupport,
) -> CompatibilityReport {
    let has_desktop_code = manifest
        .main
        .as_deref()
        .is_some_and(|main| !main.is_empty());
    let mut blockers = Vec::new();
    let hard = |description: String| Blocker {
        kind: BlockerKind::Hard,
        capability: None,
        description,
    };

    // Contributions.
    let contributions: Vec<ContributionFit> = manifest
        .contributes
        .iter()
        .filter(|(_, value)| contributes_something(value))
        .map(|(point, _)| ContributionFit {
            point: point.clone(),
            capability: contribution_capability(point),
            support: host
                .contributions
                .get(point)
                .copied()
                .unwrap_or(Level::Unsupported),
        })
        .collect();
    let contribution_gaps: Vec<&str> = contributions
        .iter()
        .filter(|fit| fit.support != Level::Supported)
        .map(|fit| fit.point.as_str())
        .collect();

    // APIs.
    let mut apis: Vec<ApiUsage> = scan
        .api_uses
        .iter()
        .map(|(path, usage)| ApiUsage {
            path: path.clone(),
            capability: capability_of(path),
            supported: host.supports_api(path),
            inferred: usage.inferred,
        })
        .collect();
    apis.sort_by(|a, b| a.path.cmp(&b.path));
    let unknown: Vec<String> = scan.unknown_apis.iter().cloned().collect();
    let supported = apis.iter().filter(|usage| usage.supported).count();
    let api_coverage = ApiCoverage {
        total: apis.len() + unknown.len(),
        supported,
        apis,
        unknown,
    };

    // Requirements, runtimes and platforms.
    let (binary_count, binary_targets) = if has_desktop_code {
        native_binaries(extension_dir)
    } else {
        (0, Vec::new())
    };
    let mut requirements = BTreeSet::new();
    if has_desktop_code && scan.entry.is_some() {
        requirements.insert(match scan.module_system {
            Some(ModuleSystem::Esm) => Requirement::Esm,
            _ => Requirement::CommonJs,
        });
        if !scan.packages.is_empty() {
            requirements.insert(Requirement::Npm);
        }
        if !scan.native_modules.is_empty() || binary_count > 0 {
            requirements.insert(Requirement::NodeApi);
        }
        if scan.node_builtins.contains("child_process") {
            requirements.insert(Requirement::ChildProcess);
        }
        if scan.node_builtins.contains("worker_threads") {
            requirements.insert(Requirement::WorkerThreads);
        }
        if scan.module_hooks {
            requirements.insert(Requirement::ModuleHooks);
        }
        if scan.imports_vscode_as_esm {
            requirements.insert(Requirement::VscodeEsmImport);
        }
    }
    let requirements: Vec<Requirement> = requirements.into_iter().collect();

    let runs_on_desktop = has_desktop_code && scan.entry.is_some();
    let runtimes: Vec<RuntimeFit> = if runs_on_desktop {
        host.runtimes
            .iter()
            .map(|(kind, capabilities)| {
                let unmet: Vec<Requirement> = requirements
                    .iter()
                    .copied()
                    .filter(|requirement| requirement.support(capabilities) != Support::Supported)
                    .collect();
                let support = if unmet
                    .iter()
                    .any(|requirement| requirement.support(capabilities) == Support::Unsupported)
                {
                    Level::Unsupported
                } else if unmet.is_empty() {
                    Level::Supported
                } else {
                    Level::Partial
                };
                RuntimeFit {
                    runtime: kind.to_string(),
                    support,
                    unmet,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let platforms: Vec<PlatformFit> = if runs_on_desktop {
        TARGETS
            .iter()
            .map(|&(os, cpu)| {
                let runtime_status = host
                    .runtimes
                    .iter()
                    .zip(&runtimes)
                    .filter(|(_, fit)| fit.support != Level::Unsupported)
                    .map(|((_, capabilities), _)| {
                        platform_status(capabilities.platform_support(os))
                    })
                    .max_by_key(|status| rank(*status))
                    .unwrap_or(PlatformStatus::Unsupported);
                // Tested means covered by CI, which runs one CPU per OS.
                let runtime_status =
                    if runtime_status == PlatformStatus::Tested && cpu != ci_arch(os) {
                        PlatformStatus::Untested
                    } else {
                        runtime_status
                    };
                let name = format!("{} {cpu}", os_name(os));
                let has_binary = binary_targets.iter().any(|(target, target_cpu)| {
                    *target == os && target_cpu.is_none_or(|c| c == cpu)
                });
                if !binary_targets.is_empty() && !has_binary {
                    PlatformFit {
                        status: PlatformStatus::Unsupported,
                        reason: Some(format!("the package has no native binary for {name}")),
                        os: name,
                    }
                } else {
                    let reason = (requirements.contains(&Requirement::NodeApi)
                        && binary_count == 0)
                        .then(|| {
                            "native addons are built or downloaded at install time: not checked"
                                .to_string()
                        });
                    PlatformFit {
                        os: name,
                        status: runtime_status,
                        reason,
                    }
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let activation: Vec<ActivationFit> = if runs_on_desktop {
        // A declared event is often also implied by a contribution.
        let mut seen = BTreeSet::new();
        manifest
            .effective_activation_events()
            .iter()
            .filter(|event| seen.insert(event.to_string()))
            .map(|event| ActivationFit {
                event: event.to_string(),
                supported: host.fires(event),
            })
            .collect()
    } else {
        Vec::new()
    };

    // Hard blockers: it cannot work here.
    if scan.workbench_markers.iter().next().is_some() && scan.api_uses.contains_key("env.appRoot") {
        blockers.push(hard(
            "modifies VS Code's own workbench files, which this host does not have (docs/PLAN.md §17)"
                .into(),
        ));
    }
    if !has_desktop_code && manifest.browser.is_some() {
        blockers.push(hard(
            "web extension (`browser` entry only): needs a web worker host; the desktop runtimes \
             cannot run it"
                .into(),
        ));
    }
    if scan.entry_missing {
        blockers.push(hard(format!(
            "the `main` entry point `{}` does not exist in the package",
            manifest.main.as_deref().unwrap_or_default()
        )));
    }
    if runs_on_desktop && runtimes.iter().all(|fit| fit.support == Level::Unsupported) {
        let unmet: BTreeSet<String> = runtimes
            .iter()
            .flat_map(|fit| fit.unmet.iter().map(ToString::to_string))
            .collect();
        blockers.push(hard(format!(
            "no runtime provides what it needs: {}",
            unmet.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    if let Some(product) = &host.product {
        if let Err(mismatch) = manifest.check_engine(product) {
            blockers.push(hard(format!(
                "`engines.vscode` {} rules out the VS Code version this host stands for: {mismatch}",
                manifest.engine
            )));
        }
    }
    if !has_desktop_code
        && manifest.browser.is_none()
        && !contributions.is_empty()
        && contribution_gaps.len() == contributions.len()
    {
        blockers.push(hard(format!(
            "nothing it contributes is supported yet: {} (native loaders arrive with docs/PLAN.md M9)",
            contribution_gaps.join(", ")
        )));
    }

    // Capability blockers: what it registers or creates cannot exist here.
    let mut missing_registrations: BTreeMap<Capability, Vec<&str>> = BTreeMap::new();
    for usage in &api_coverage.apis {
        if !usage.supported && is_critical(&usage.path) {
            missing_registrations
                .entry(usage.capability)
                .or_default()
                .push(&usage.path);
        }
    }
    for fit in &contributions {
        if CRITICAL_CONTRIBUTIONS.contains(&fit.point.as_str()) && fit.support != Level::Supported {
            missing_registrations
                .entry(fit.capability)
                .or_default()
                .push(&fit.point);
        }
    }
    for (capability, what) in missing_registrations {
        blockers.push(Blocker {
            kind: BlockerKind::Capability,
            capability: Some(capability),
            description: format!(
                "{capability}: registers or creates what the host does not support ({})",
                what.join(", ")
            ),
        });
    }

    let capability_blocker = |capability: Option<Capability>, description: String| Blocker {
        kind: BlockerKind::Capability,
        capability,
        description,
    };
    if runs_on_desktop && !activation.iter().any(|fit| fit.supported) {
        let events: Vec<&str> = activation.iter().map(|fit| fit.event.as_str()).collect();
        blockers.push(capability_blocker(
            None,
            if events.is_empty() {
                "never activates here: it declares no activation event".into()
            } else {
                format!(
                    "never activates here: the host fires none of its activation events ({})",
                    events.join(", ")
                )
            },
        ));
    }
    let built_in: Vec<String> = manifest
        .extension_dependencies
        .iter()
        .filter(|id| id.key().starts_with("vscode."))
        .map(ToString::to_string)
        .collect();
    if !built_in.is_empty() {
        blockers.push(capability_blocker(
            Some(Capability::Extensions),
            format!(
                "depends on built-in VS Code extensions this host does not ship: {}",
                built_in.join(", ")
            ),
        ));
    }
    if !manifest.enabled_api_proposals.is_empty() {
        blockers.push(capability_blocker(
            None,
            format!(
                "uses proposed APIs, which only VS Code Insiders provides: {}",
                manifest.enabled_api_proposals.join(", ")
            ),
        ));
    }

    let (confidence, confidence_reasons) = if has_desktop_code {
        confidence(scan, manifest)
    } else {
        let members = third_party_dependencies(manifest);
        if contributions.is_empty() && !members.is_empty() {
            (
                Confidence::Low,
                vec![format!(
                    "its compatibility is that of the extensions it brings in: {}",
                    members.join(", ")
                )],
            )
        } else if !members.is_empty() {
            (
                Confidence::Medium,
                vec![format!(
                    "depends on other extensions, whose compatibility this report does not cover: {}",
                    members.join(", ")
                )],
            )
        } else {
            (Confidence::High, Vec::new())
        }
    };
    let blocked = blockers
        .iter()
        .any(|blocker| blocker.kind == BlockerKind::Capability);
    let any_hard = blockers
        .iter()
        .any(|blocker| blocker.kind == BlockerKind::Hard);
    let runtime_gap = runtimes.iter().all(|fit| fit.support != Level::Supported);
    let status = if any_hard {
        Status::Unsupported
    } else if confidence == Confidence::Low {
        Status::Unknown
    } else if blocked
        || !contribution_gaps.is_empty()
        || (has_desktop_code && (api_coverage.supported < api_coverage.total || runtime_gap))
    {
        Status::Partial
    } else if confidence == Confidence::High {
        Status::Compatible
    } else {
        Status::LikelyCompatible
    };

    let extension_type = match manifest.extension_type() {
        ExtensionType::Declarative => "declarative",
        ExtensionType::Executable => "executable",
        ExtensionType::Hybrid => "hybrid",
    };
    CompatibilityReport {
        id: manifest.id().to_string(),
        version: manifest.version.clone(),
        display_name: manifest.display_name.clone(),
        extension_type: extension_type.into(),
        status,
        blocked,
        confidence,
        confidence_reasons,
        api_coverage,
        requirements,
        node_builtins: scan.node_builtins.iter().cloned().collect(),
        runtimes,
        platforms,
        contributions,
        activation,
        blockers,
        observed: None,
        api_version: VSCODE_API_VERSION.into(),
    }
}

/// Analyzes the extension installed or unpacked in `extension_dir`.
pub fn analyze(
    extension_dir: &Path,
    host: &HostSupport,
) -> Result<CompatibilityReport, CompatError> {
    let manifest = Manifest::load(extension_dir).map_err(CompatError::Manifest)?;
    let scanned = scan(extension_dir, &manifest, &ScanLimits::default());
    Ok(build(extension_dir, &manifest, &scanned, host))
}

/// Analyzes a `.vsix` by unpacking it (with the VSIX installer's safety
/// checks) into a temporary folder.
pub fn analyze_vsix(path: &Path, host: &HostSupport) -> Result<CompatibilityReport, CompatError> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let vsix = Vsix::open(path).map_err(CompatError::Vsix)?;
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "native-osscode-compat-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = Installer::new(&dir)
        .install(&vsix, IfInstalled::Replace)
        .map_err(CompatError::Vsix)
        .and_then(|installed| analyze(&installed.location, host));
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn join<T: fmt::Display>(items: impl IntoIterator<Item = T>, separator: &str) -> String {
    items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>()
        .join(separator)
}

impl CompatibilityReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("the report serializes")
    }

    /// The layout of docs/PLAN.md §13's example.
    pub fn to_text(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let name = self.display_name.as_deref().unwrap_or(&self.id);
        let _ = writeln!(out, "{name} ({} {})\n", self.id, self.version);
        let row = |out: &mut String, label: &str, value: String| {
            let _ = writeln!(out, "{label:<20}{value}");
        };
        let status = if self.blocked {
            format!("{} / BLOCKED", self.status)
        } else {
            self.status.to_string()
        };
        row(&mut out, "Type", self.extension_type.clone());
        row(&mut out, "Status", status);
        row(&mut out, "Confidence", self.confidence.to_string());
        let coverage = &self.api_coverage;
        let percent = (coverage.supported * 100)
            .checked_div(coverage.total)
            .map(|percent| format!(" ({percent} %)"))
            .unwrap_or_default();
        row(
            &mut out,
            "API coverage",
            format!("{} of {} APIs{percent}", coverage.supported, coverage.total),
        );
        row(
            &mut out,
            "Runtimes",
            if self.runtimes.is_empty() {
                "none needed".into()
            } else {
                join(
                    self.runtimes
                        .iter()
                        .map(|fit| format!("{}: {}", fit.runtime, fit.support)),
                    " · ",
                )
            },
        );
        row(
            &mut out,
            "Platforms",
            if self.platforms.is_empty() {
                "n/a".into()
            } else {
                join(
                    self.platforms
                        .iter()
                        .map(|fit| format!("{}: {}", fit.os, fit.status)),
                    " · ",
                )
            },
        );
        if !self.activation.is_empty() {
            row(
                &mut out,
                "Activation",
                join(
                    self.activation.iter().map(|fit| {
                        format!(
                            "{}: {}",
                            fit.event,
                            if fit.supported { "fired" } else { "not fired" }
                        )
                    }),
                    " · ",
                ),
            );
        }
        row(
            &mut out,
            "Contributions",
            if self.contributions.is_empty() {
                "none".into()
            } else {
                join(
                    self.contributions
                        .iter()
                        .map(|fit| format!("{}: {}", fit.point, fit.support)),
                    " · ",
                )
            },
        );
        row(
            &mut out,
            "Blocking",
            if self.blockers.is_empty() {
                "none".into()
            } else {
                format!("{}", self.blockers.len())
            },
        );
        row(
            &mut out,
            "Observed",
            self.observed
                .clone()
                .unwrap_or_else(|| "not observed yet".into()),
        );

        for blocker in &self.blockers {
            let _ = writeln!(out, "\n! {}", blocker.description);
        }
        let mut gaps: BTreeMap<Capability, Vec<String>> = BTreeMap::new();
        for usage in coverage.apis.iter().filter(|usage| !usage.supported) {
            let mark = if usage.inferred { " (inferred)" } else { "" };
            gaps.entry(usage.capability)
                .or_default()
                .push(format!("{}{mark}", usage.path));
        }
        if !gaps.is_empty() || !coverage.unknown.is_empty() {
            let _ = writeln!(
                out,
                "\nAPIs the host does not provide (today a missing API throws when called: \
                 code that uses it fails, possibly at activation)"
            );
            for (capability, paths) in gaps {
                let _ = writeln!(out, "  {:<18}{}", capability.to_string(), paths.join(", "));
            }
            if !coverage.unknown.is_empty() {
                let _ = writeln!(
                    out,
                    "  {:<18}{}",
                    "Not in vscode.d.ts",
                    coverage.unknown.join(", ")
                );
            }
        }
        if !self.requirements.is_empty() {
            let _ = writeln!(
                out,
                "\nRequires            {}",
                join(&self.requirements, ", ")
            );
        }
        for fit in self.runtimes.iter().filter(|fit| !fit.unmet.is_empty()) {
            let _ = writeln!(out, "  {} lacks: {}", fit.runtime, join(&fit.unmet, ", "));
        }
        for fit in self.platforms.iter().filter(|fit| fit.reason.is_some()) {
            let _ = writeln!(
                out,
                "  {}: {}",
                fit.os,
                fit.reason.as_deref().unwrap_or_default()
            );
        }
        if !self.confidence_reasons.is_empty() {
            let _ = writeln!(out, "\nConfidence notes");
            for reason in &self.confidence_reasons {
                let _ = writeln!(out, "  - {reason}");
            }
        }
        let _ = writeln!(
            out,
            "\nAPI coverage counts distinct APIs against VS Code {}; it is not a probability \
             that the extension works.",
            self.api_version
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use native_osscode_runtime::Support as RuntimeSupport;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
    }

    /// Temporary extension folder, removed on drop.
    struct Extension(PathBuf);

    impl Extension {
        fn new(manifest: serde_json::Value, files: &[(&str, &[u8])]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "native-osscode-report-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut full = serde_json::json!({
                "name": "x", "publisher": "p", "version": "1.0.0",
                "engines": { "vscode": "^1.80.0" }
            });
            for (key, value) in manifest.as_object().unwrap() {
                full[key] = value.clone();
            }
            std::fs::write(dir.join("package.json"), full.to_string()).unwrap();
            for (name, content) in files {
                let path = dir.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, content).unwrap();
            }
            Self(dir)
        }

        /// Code activated on startup, so activation never gets in the way.
        fn code(code: &str) -> Self {
            Self::new(
                serde_json::json!({ "main": "./main.js", "activationEvents": ["onStartupFinished"] }),
                &[("main.js", code.as_bytes())],
            )
        }

        fn with(manifest: serde_json::Value, code: &str) -> Self {
            let mut full = serde_json::json!({ "main": "./main.js", "activationEvents": ["onStartupFinished"] });
            for (key, value) in manifest.as_object().unwrap() {
                full[key] = value.clone();
            }
            Self::new(full, &[("main.js", code.as_bytes())])
        }

        fn report(&self) -> CompatibilityReport {
            analyze(&self.0, &HostSupport::current()).unwrap()
        }
    }

    impl Drop for Extension {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SUPPORTED_CODE: &str =
        "const v = require('vscode'); v.window.showInformationMessage('x');";

    fn blocker_kinds(report: &CompatibilityReport) -> Vec<BlockerKind> {
        report.blockers.iter().map(|blocker| blocker.kind).collect()
    }

    fn mentions(report: &CompatibilityReport, text: &str) -> bool {
        report
            .blockers
            .iter()
            .any(|blocker| blocker.description.contains(text))
            || report
                .confidence_reasons
                .iter()
                .any(|reason| reason.contains(text))
    }

    #[test]
    fn hello_world_runs_but_its_palette_entry_has_nowhere_to_go() {
        let report = analyze(&fixture("hello-world"), &HostSupport::current()).unwrap();
        assert_eq!(
            report.confidence,
            Confidence::High,
            "{:?}",
            report.confidence_reasons
        );
        assert_eq!(
            (report.api_coverage.supported, report.api_coverage.total),
            (2, 2)
        );
        assert_eq!(report.requirements, vec![Requirement::CommonJs]);
        assert!(report.blockers.is_empty(), "{:?}", report.blockers);
        assert!(report
            .runtimes
            .iter()
            .all(|fit| fit.support == Level::Supported));
        assert_eq!(
            report.activation,
            vec![ActivationFit {
                event: "onCommand:helloWorld.sayHello".into(),
                supported: true
            }]
        );
        // No command palette in this host yet: a UI gap, shown and counted.
        assert_eq!(
            report.contributions,
            vec![ContributionFit {
                point: "commands".into(),
                capability: Capability::Commands,
                support: Level::Unsupported,
            }]
        );
        assert_eq!(report.status, Status::Partial);
        assert!(!report.blocked);
    }

    #[test]
    fn hello_world_is_compatible_once_commands_are_surfaced() {
        let mut host = HostSupport::current();
        host.contributions
            .insert("commands".into(), Level::Supported);
        let report = analyze(&fixture("hello-world"), &host).unwrap();
        assert_eq!(report.status, Status::Compatible);
    }

    #[test]
    fn platforms_are_os_and_cpu_pairs() {
        let report = analyze(&fixture("hello-world"), &HostSupport::current()).unwrap();
        let names: Vec<&str> = report.platforms.iter().map(|fit| fit.os.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Linux x86_64",
                "Linux aarch64",
                "Windows x86_64",
                "Windows aarch64",
                "macOS aarch64",
                "macOS x86_64"
            ]
        );
        // CI runs on Linux x86_64, Windows x86_64 and macOS aarch64 only.
        assert_eq!(platform(&report, "Linux x86_64"), PlatformStatus::Tested);
        assert_eq!(platform(&report, "Linux aarch64"), PlatformStatus::Untested);
        assert_eq!(platform(&report, "macOS aarch64"), PlatformStatus::Tested);
    }

    #[test]
    fn a_theme_without_a_native_loader_is_unsupported() {
        let mut host = HostSupport::current();
        host.contributions.clear();
        let report = analyze(&fixture("declarative-theme"), &host).unwrap();
        assert_eq!(report.extension_type, "declarative");
        assert_eq!(report.status, Status::Unsupported);
        assert_eq!(blocker_kinds(&report), vec![BlockerKind::Hard]);
        assert!(report.runtimes.is_empty(), "no code, no runtime needed");
        assert!(report.platforms.is_empty());
    }

    #[test]
    fn a_theme_with_a_native_loader_is_compatible() {
        let report = analyze(&fixture("declarative-theme"), &HostSupport::current()).unwrap();
        assert_eq!(report.status, Status::Compatible);
        assert_eq!(report.confidence, Confidence::High);
    }

    #[test]
    fn contributions_without_code_all_count() {
        // Keybindings are not one of the natively loaded points, but a
        // keybindings-only extension still does nothing here.
        let extension = Extension::new(
            serde_json::json!({ "contributes": { "keybindings": [{ "command": "x", "key": "ctrl+k" }] } }),
            &[],
        );
        assert_eq!(extension.report().status, Status::Unsupported);
    }

    #[test]
    fn an_extension_pack_is_as_compatible_as_its_members() {
        let pack = Extension::new(serde_json::json!({ "extensionPack": ["a.b", "c.d"] }), &[]);
        let report = pack.report();
        assert_eq!(report.status, Status::Unknown);
        assert!(mentions(&report, "a.b"), "{:?}", report.confidence_reasons);
    }

    #[test]
    fn dependencies_on_built_in_vscode_extensions_block() {
        let report = Extension::with(
            serde_json::json!({ "extensionDependencies": ["vscode.git"] }),
            SUPPORTED_CODE,
        )
        .report();
        assert!(report.blocked);
        assert!(mentions(&report, "vscode.git"));
        let report = Extension::with(
            serde_json::json!({ "extensionDependencies": ["someone.else"] }),
            SUPPORTED_CODE,
        )
        .report();
        assert_eq!(report.confidence, Confidence::Medium);
        assert_eq!(report.status, Status::LikelyCompatible);
        assert!(mentions(&report, "someone.else"));
    }

    #[test]
    fn proposed_apis_block() {
        let report = Extension::with(
            serde_json::json!({ "enabledApiProposals": ["chatParticipant"] }),
            SUPPORTED_CODE,
        )
        .report();
        assert!(report.blocked);
        assert!(mentions(&report, "chatParticipant"));
    }

    #[test]
    fn an_extension_the_host_can_never_activate_is_blocked() {
        let report = Extension::with(
            serde_json::json!({ "activationEvents": ["onWebviewPanel:foo", "onFileSystem:bar"] }),
            SUPPORTED_CODE,
        )
        .report();
        assert!(report.blocked);
        assert!(mentions(&report, "never activates"));
        assert!(report.activation.iter().all(|fit| !fit.supported));
    }

    #[test]
    fn a_web_only_extension_is_unsupported() {
        let report = analyze(&fixture("browser-only"), &HostSupport::current()).unwrap();
        assert_eq!(report.status, Status::Unsupported);
        assert_eq!(blocker_kinds(&report), vec![BlockerKind::Hard]);
    }

    #[test]
    fn a_missing_entry_point_is_unsupported() {
        let extension = Extension::new(serde_json::json!({ "main": "./gone.js" }), &[]);
        let report = extension.report();
        assert_eq!(report.status, Status::Unsupported);
        assert!(mentions(&report, "gone.js"), "{:?}", report.blockers);
    }

    #[test]
    fn registering_what_the_host_cannot_host_blocks() {
        // docs/PLAN.md §14: high coverage does not help if the core feature is
        // a custom editor or a notebook.
        for (api, capability) in [
            (
                "v.window.registerCustomEditorProvider('p', {})",
                Capability::WebView,
            ),
            (
                "v.notebooks.createNotebookController('c', 't', 'l')",
                Capability::Notebook,
            ),
        ] {
            let report = Extension::code(&format!("{SUPPORTED_CODE} {api};")).report();
            assert_eq!(report.status, Status::Partial, "{api}");
            assert!(report.blocked, "{api}");
            assert_eq!(report.blockers[0].capability, Some(capability), "{api}");
        }
    }

    #[test]
    fn formatters_and_diagnostics_are_hosted_since_m11() {
        for api in [
            "v.languages.registerDocumentFormattingEditProvider('x', {})",
            "v.languages.createDiagnosticCollection('x')",
            "v.languages.registerHoverProvider('x', {})",
            "v.workspace.applyEdit(new v.WorkspaceEdit())",
            "v.window.createWebviewPanel('p', 't', 1, {})",
            "v.window.registerWebviewViewProvider('p', {})",
            "v.tests.createTestController('c', 'l')",
            "v.debug.registerDebugConfigurationProvider('x', {})",
            "v.scm.createSourceControl('c', 'l')",
        ] {
            let report = Extension::code(&format!("{SUPPORTED_CODE} {api};")).report();
            assert_eq!(report.status, Status::Compatible, "{api}");
            assert!(!report.blocked, "{api}");
        }
    }

    #[test]
    fn missing_everyday_apis_are_partial_but_not_blocked() {
        for api in [
            "v.window.onDidChangeWindowState(() => {})",
            "v.window.withScmProgress(() => {})",
        ] {
            let report = Extension::code(&format!("{SUPPORTED_CODE} {api};")).report();
            assert_eq!(report.status, Status::Partial, "{api}");
            assert!(!report.blocked, "{api}");
        }
    }

    #[test]
    fn unknown_apis_count_against_coverage() {
        let report =
            Extension::code(&format!("{SUPPORTED_CODE} v.window.proposedThing();")).report();
        assert_eq!(report.status, Status::Partial);
        assert_eq!(
            (report.api_coverage.supported, report.api_coverage.total),
            (1, 2)
        );
        assert_eq!(
            report.api_coverage.unknown,
            vec!["window.proposedThing".to_string()]
        );
    }

    #[test]
    fn uncertainty_turns_compatible_into_likely_compatible() {
        let report = Extension::code(&format!("{SUPPORTED_CODE} require(name);")).report();
        assert_eq!(report.confidence, Confidence::Medium);
        assert_eq!(report.status, Status::LikelyCompatible);
    }

    #[test]
    fn unseen_code_lowers_confidence() {
        for code in [
            "new (require('worker_threads').Worker)(__dirname + '/w.js');",
            "require('child_process').fork(__dirname + '/server.js');",
            "require('./impl.ts');",
        ] {
            let extension = Extension::new(
                serde_json::json!({ "main": "./main.js", "activationEvents": ["onStartupFinished"] }),
                &[
                    ("main.js", format!("{SUPPORTED_CODE} {code}").as_bytes()),
                    ("impl.ts", b""),
                ],
            );
            let report = extension.report();
            assert_eq!(report.confidence, Confidence::Medium, "{code}");
            assert_eq!(report.status, Status::LikelyCompatible, "{code}");
        }
    }

    #[test]
    fn code_that_hides_all_its_api_use_is_unknown() {
        for code in [
            "const v = require('vscode'); setup(v);",
            "module.exports = require('vscode');",
            "require('module').createRequire(__filename)('vscode');",
        ] {
            let report = Extension::code(code).report();
            assert_eq!(report.confidence, Confidence::Low, "{code}");
            assert_eq!(report.status, Status::Unknown, "{code}");
        }
    }

    #[test]
    fn es_module_imports_of_vscode_need_node() {
        // Prettier's case: only the Node host serves `vscode` to `import`.
        let extension = Extension::new(
            serde_json::json!({ "main": "./main.mjs", "activationEvents": ["onStartupFinished"] }),
            &[(
                "main.mjs",
                b"import * as vscode from 'vscode'; vscode.window.showInformationMessage('x');",
            )],
        );
        let report = extension.report();
        assert_ne!(report.status, Status::Unsupported, "{}", report.to_text());
        assert!(report.requirements.contains(&Requirement::VscodeEsmImport));
        let fit = |name: &str| {
            report
                .runtimes
                .iter()
                .find(|fit| fit.runtime.eq_ignore_ascii_case(name))
                .unwrap()
        };
        assert_eq!(fit("node").support, Level::Supported);
        assert_eq!(fit("deno").unmet, vec![Requirement::VscodeEsmImport]);
    }

    #[test]
    fn workbench_patching_is_unsupported() {
        // docs/PLAN.md §17.
        let report = Extension::code(
            "const v = require('vscode'); \
             require('fs').writeFileSync(require('path').join(v.env.appRoot, \
             'out/vs/workbench/workbench.desktop.main.css'), css);",
        )
        .report();
        assert_eq!(report.status, Status::Unsupported);
        assert!(mentions(&report, "workbench"));
    }

    /// Minimal headers carrying the OS and CPU a `.node` file targets.
    fn elf(machine: u16) -> Vec<u8> {
        let mut header = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        header.resize(18, 0);
        header.extend_from_slice(&machine.to_le_bytes());
        header
    }

    fn pe(machine: u16) -> Vec<u8> {
        let mut header = vec![0u8; 0x80];
        header[0] = b'M';
        header[1] = b'Z';
        header[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        header[0x40..0x44].copy_from_slice(b"PE\0\0");
        header[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
        header
    }

    fn mach_o(cpu: u32) -> Vec<u8> {
        let mut header = vec![0xcf, 0xfa, 0xed, 0xfe];
        header.extend_from_slice(&cpu.to_le_bytes());
        header
    }

    fn native(binaries: &[(&str, Vec<u8>)]) -> Extension {
        let main = format!("{SUPPORTED_CODE} require('./build/Release/addon.node');");
        let mut files: Vec<(&str, &[u8])> = vec![("main.js", main.as_bytes())];
        for (name, bytes) in binaries {
            files.push((name, bytes));
        }
        Extension::new(
            serde_json::json!({ "main": "./main.js", "activationEvents": ["onStartupFinished"] }),
            &files,
        )
    }

    fn platform(report: &CompatibilityReport, os: &str) -> PlatformStatus {
        report
            .platforms
            .iter()
            .find(|fit| fit.os == os)
            .unwrap()
            .status
    }

    #[test]
    fn native_binaries_decide_the_platforms() {
        let report = native(&[("build/Release/addon.node", elf(0x3e))]).report();
        assert!(report.requirements.contains(&Requirement::NodeApi));
        assert_eq!(platform(&report, "Linux x86_64"), PlatformStatus::Tested);
        assert_eq!(
            platform(&report, "Linux aarch64"),
            PlatformStatus::Unsupported
        );
        assert_eq!(
            platform(&report, "Windows x86_64"),
            PlatformStatus::Unsupported
        );
        assert_eq!(
            platform(&report, "macOS aarch64"),
            PlatformStatus::Unsupported
        );

        let report = native(&[
            ("build/Release/addon.node", elf(0x3e)),
            ("prebuilds/win32-x64/addon.node", pe(0x8664)),
            ("prebuilds/darwin-arm64/addon.node", mach_o(0x0100_000c)),
        ])
        .report();
        for os in ["Linux x86_64", "Windows x86_64", "macOS aarch64"] {
            assert_eq!(platform(&report, os), PlatformStatus::Tested, "{os}");
        }
        assert_eq!(
            platform(&report, "macOS x86_64"),
            PlatformStatus::Unsupported
        );
    }

    #[test]
    fn a_binary_for_another_cpu_does_not_count() {
        // Review finding: an aarch64-only ELF used to pass as "Linux: tested".
        let report = native(&[("build/Release/addon.node", elf(0xb7))]).report();
        assert_eq!(
            platform(&report, "Linux x86_64"),
            PlatformStatus::Unsupported
        );
        assert_eq!(platform(&report, "Linux aarch64"), PlatformStatus::Untested);
    }

    #[test]
    fn a_requirement_no_runtime_meets_is_unsupported() {
        let mut host = HostSupport::current();
        for (_, capabilities) in &mut host.runtimes {
            capabilities.node_api = RuntimeSupport::Unsupported;
        }
        let report = analyze(&native(&[("build/Release/addon.node", elf(0x3e))]).0, &host).unwrap();
        assert_eq!(report.status, Status::Unsupported);
        assert!(report
            .runtimes
            .iter()
            .all(|fit| fit.unmet == vec![Requirement::NodeApi]));
    }

    #[test]
    fn an_incompatible_engine_is_unsupported_when_a_product_is_given() {
        let mut host = HostSupport::current();
        host.product = Some(ProductVersion::parse("1.79.0").unwrap());
        let extension = Extension::code(SUPPORTED_CODE);
        assert_eq!(
            analyze(&extension.0, &host).unwrap().status,
            Status::Unsupported
        );
        host.product = Some(ProductVersion::parse("1.80.0").unwrap());
        assert_eq!(
            analyze(&extension.0, &host).unwrap().status,
            Status::Compatible
        );
    }

    #[test]
    fn a_real_published_vsix_is_analyzed() {
        let path = fixture("vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix");
        let report = analyze_vsix(&path, &HostSupport::current()).unwrap();
        assert_eq!(report.id, "Catppuccin.catppuccin-vsc");
        assert_eq!(report.extension_type, "hybrid");
        assert_eq!(
            report.confidence,
            Confidence::High,
            "{:?}",
            report.confidence_reasons
        );
        assert_eq!(
            (report.api_coverage.supported, report.api_coverage.total),
            (13, 13)
        );
        assert_eq!(report.status, Status::Partial);
        assert!(!report.blocked, "{:?}", report.blockers);
    }

    #[test]
    fn renders_as_text_and_json() {
        let report = analyze(&fixture("hello-world"), &HostSupport::current()).unwrap();
        let text = report.to_text();
        assert!(
            text.lines()
                .any(|line| line == "Status              PARTIAL"),
            "{text}"
        );
        assert!(text.contains("2 of 2"), "{text}");
        let json: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
        assert_eq!(json["status"], "partial");
        assert_eq!(json["api_coverage"]["total"], 2);
    }
}
