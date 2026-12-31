//! M12 (docs/PLAN.md §29), continued: two real language-client extensions, run
//! from their unmodified VSIX packages with their real servers —
//! redhat.vscode-yaml 1.24.0 (yaml-language-server) and
//! dbaeumer.vscode-eslint 3.0.34 (with the ESLint of
//! fixtures/eslint-project; run `npm ci` there first).
//!
//! Each starts its server as a child process, talks LSP to it through
//! `vscode-languageclient`, and reports what the server finds with
//! `languages.createDiagnosticCollection` — which reaches the editor as
//! diagnostics, here the `TestEditor`'s.

use native_osscode_api::workspace::language::{
    DiagnosticSeverity, FormattingOptions, ProviderKind,
};
use native_osscode_api::workspace::store::ContentChange;
use native_osscode_api::workspace::{apply_edits, Position, Range, Uri};
use native_osscode_compat::report::{analyze_vsix, HostSupport, Level, Status};
use native_osscode_core::ExtensionHost;
use native_osscode_manifest::ActivationEvent;
use native_osscode_platform::NativePlatform;
use native_osscode_testkit::{fixture_dir, node_runtime, TestHost};
use native_osscode_vsix::{IfInstalled, Installer, Vsix};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a language server may take to start and answer.
const SERVER: Duration = Duration::from_secs(60);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("native-osscode-m12-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn uri(path: &Path) -> Uri {
    Uri::file(&path.to_string_lossy(), cfg!(windows))
}

/// VSIX → analyzer → install → launch under Node, with `workspace` as the
/// workspace folder. Returns the host and the analyzer's verdict.
fn launch(
    vsix: &str,
    workspace: &Path,
    scratch: &TempDir,
) -> (TestHost, native_osscode_compat::report::CompatibilityReport) {
    let path = fixture_dir("vsix").join(vsix);
    let report = analyze_vsix(&path, &HostSupport::current()).expect("analyze");
    assert_ne!(report.status, Status::Unsupported, "{}", report.to_text());
    let node = report
        .runtimes
        .iter()
        .find(|fit| fit.runtime.eq_ignore_ascii_case("node"))
        .unwrap();
    assert_eq!(node.support, Level::Supported, "{}", report.to_text());

    let installed = Installer::new(scratch.0.join("extensions"))
        .install(&Vsix::open(&path).expect("open VSIX"), IfInstalled::Replace)
        .expect("install");
    let (host, notifications) =
        ExtensionHost::launch(&node_runtime(), &NativePlatform, &installed.location)
            .expect("launch");
    let mut host = TestHost::new(host, notifications);
    host.set_workspace_folders(vec![(uri(workspace), "work".into())])
        .unwrap();
    (host, report)
}

fn replace_all(text: &str) -> ContentChange {
    ContentChange {
        range: None,
        text: text.to_owned(),
    }
}

fn channel_text(host: &TestHost, channel: &str) -> String {
    host.editor()
        .outputs()
        .into_iter()
        .filter(|(name, _)| name == channel)
        .map(|(_, text)| text)
        .collect()
}

#[test]
fn yaml_language_server_reports_diagnostics_and_formats() {
    let work = TempDir::new("yaml");
    let (mut host, report) = launch("redhat.vscode-yaml-1.24.0.vsix", &work.0, &work);
    // Every API the extension uses is routed to the editor now.
    assert!(!report.blocked, "{}", report.to_text());
    assert_eq!(report.id, "redhat.vscode-yaml");

    let file = work.0.join("config.yaml");
    let document = uri(&file);
    let text = "a: 1\na: 2\nb:   [1, 2]\n";
    std::fs::write(&file, text).unwrap();

    // Opening a YAML document activates the extension (`onLanguage:yaml`),
    // which starts yaml-language-server and syncs the document to it.
    assert!(!host.host().is_activated());
    host.open_document(&document, "yaml", text).unwrap();
    assert!(host.host().is_activated());
    host.set_active_document(Some(&document)).unwrap();

    assert!(
        host.wait_until(SERVER, |editor| !editor.diagnostics().is_empty()),
        "no diagnostics; YAML output: {}",
        channel_text(&host, "YAML Support")
    );
    let diagnostics = host.editor().diagnostics();
    assert_eq!(diagnostics.len(), 1);
    let (_, reported_for, found) = &diagnostics[0];
    // Compared as VS Code does, by `toString()`: the server may write the
    // drive letter in lowercase.
    assert_eq!(reported_for.to_string(), document.to_string());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].message, "Map keys must be unique");
    assert_eq!(found[0].severity, DiagnosticSeverity::Error);
    assert_eq!(found[0].source.as_deref(), Some("YAML"));
    assert_eq!(
        found[0].range,
        Range::new(Position::new(1, 0), Position::new(1, 5)),
        "the duplicate key, on the second line"
    );

    // The server's formatter, through the provider the client registers once
    // the server has said it can format.
    assert!(
        host.wait_for_provider(SERVER, ProviderKind::Formatting, &document),
        "YAML output: {}",
        channel_text(&host, "YAML Support")
    );
    let edits = host
        .provide_formatting(&document, FormattingOptions::default())
        .expect("formatting")
        .expect("a formatter is registered");
    let current = host.editor().document(&document).unwrap();
    assert_eq!(
        apply_edits(&current, &edits).unwrap(),
        "a: 1\na: 2\nb: [1, 2]\n"
    );

    // Fixing the text clears the diagnostics.
    host.change_document(&document, &[replace_all("a: 1\nb: 2\n")])
        .unwrap();
    assert!(
        host.wait_until(SERVER, |editor| editor.diagnostics().is_empty()),
        "{:?}",
        host.editor().diagnostics()
    );

    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

#[test]
fn eslint_server_reports_diagnostics_and_quick_fixes() {
    native_osscode_testkit::require!(EslintProject);
    let project = fixture_dir("eslint-project");
    let scratch = TempDir::new("eslint");
    let (mut host, report) = launch("dbaeumer.vscode-eslint-3.0.34.vsix", &project, &scratch);
    // Terminals and task providers are hosted since the API-surface work, so
    // nothing blocks ESLint any more; what is still missing is named.
    assert!(!report.blocked, "{}", report.to_text());
    assert_eq!(report.id, "dbaeumer.vscode-eslint");

    // ESLint activates when the editor has started.
    assert!(host
        .fire_activation(&ActivationEvent::OnStartupFinished)
        .unwrap());
    let document = uri(&project.join("lint-me.js"));
    host.open_document(
        &document,
        "javascript",
        "var x = 1\nfunction f() { return 2 }\n",
    )
    .unwrap();
    host.set_active_document(Some(&document)).unwrap();

    assert!(
        host.wait_until(SERVER, |editor| editor
            .diagnostics()
            .iter()
            .any(|(_, _, found)| found.len() == 4)),
        "no diagnostics; ESLint output: {}",
        channel_text(&host, "ESLint")
    );
    let diagnostics = host.editor().diagnostics();
    let (collection, reported_for, found) = &diagnostics[0];
    assert_eq!(
        (collection.as_str(), reported_for.to_string()),
        ("eslint", document.to_string())
    );
    let summary: Vec<_> = found
        .iter()
        .map(|d| (d.severity, d.message.as_str(), d.code.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            (
                DiagnosticSeverity::Warning,
                "'x' is assigned a value but never used.",
                Some("no-unused-vars")
            ),
            (
                DiagnosticSeverity::Error,
                "Missing semicolon.",
                Some("semi")
            ),
            (
                DiagnosticSeverity::Warning,
                "'f' is defined but never used.",
                Some("no-unused-vars")
            ),
            (
                DiagnosticSeverity::Error,
                "Missing semicolon.",
                Some("semi")
            ),
        ]
    );
    assert!(found.iter().all(|d| d.source.as_deref() == Some("eslint")));
    // ESLint's end position of the first `semi` is the start of the next line.
    assert_eq!(found[1].range.start, Position::new(0, 9));

    // Its quick fixes, through the code action provider the client
    // registered: the diagnostics of the range go along with the request.
    let first_line = Range::new(Position::new(0, 0), Position::new(0, 10));
    let actions = host
        .provide_code_actions(&document, first_line, &["quickfix"])
        .expect("code actions");
    // ESLint's actions are commands: the editor runs them in the extension,
    // which has the server compute the fix and send it back as a workspace
    // edit — applied here by the editor.
    let fix = actions
        .iter()
        .find(|action| action.title.contains("semi"))
        .unwrap_or_else(|| panic!("no semi fix among {actions:?}"));
    assert_eq!(fix.kind.as_deref(), Some("quickfix"));
    let command = fix.command.as_ref().expect("the fix is a command");
    assert_eq!(command.command, "eslint.applySingleFix");
    host.execute_command_with(&command.command, command.arguments.clone())
        .expect("run the fix");
    assert!(
        host.wait_until(SERVER, |editor| editor.document_text(&document).as_deref()
            == Some("var x = 1;\nfunction f() { return 2 }\n")),
        "text: {:?}; ESLint output: {}",
        host.editor().document_text(&document),
        channel_text(&host, "ESLint")
    );

    // Fixing the text clears the diagnostics.
    host.change_document(&document, &[replace_all("export const x = 1;\n")])
        .unwrap();
    assert!(
        host.wait_until(SERVER, |editor| editor
            .diagnostics()
            .iter()
            .all(|(_, _, found)| found.is_empty())),
        "{:?}",
        host.editor().diagnostics()
    );

    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}
