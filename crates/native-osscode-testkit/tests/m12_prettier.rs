//! M12 (docs/PLAN.md §29): the first real extension, end to end —
//!
//! ```text
//! VSIX → Compatibility Analyzer → runtime selection → ExtensionHost
//!      → TestEditor → document formatted
//! ```
//!
//! The extension is esbenp.prettier-vscode 12.4.0, unmodified
//! (fixtures/vsix/README.md), installed from its VSIX and run from its
//! install folder. It activates on `onStartupFinished`, registers its
//! formatting, range formatting and code action providers, and drives its
//! bundled Prettier 3.

use native_osscode_api::workspace::language::FormattingOptions;
use native_osscode_api::workspace::{apply_edits, Position, Range, Uri};
use native_osscode_compat::report::{analyze_vsix, HostSupport, Level, Status};
use native_osscode_core::ExtensionHost;
use native_osscode_manifest::ActivationEvent;
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::{ExtensionRuntime, RuntimeKind};
use native_osscode_testkit::{fixture_dir, node_runtime, TestHost};
use native_osscode_vsix::{IfInstalled, Installer, Vsix};
use serde_json::json;
use std::path::PathBuf;

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("native-osscode-m12-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn uri(&self, name: &str) -> Uri {
        Uri::file(&self.0.join(name).to_string_lossy(), cfg!(windows))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn vsix_path() -> PathBuf {
    fixture_dir("vsix").join("esbenp.prettier-vscode-12.4.0.vsix")
}

/// The runtime the report says can run the extension. (Runtime selection
/// proper is M22; this is its simplest form: the first supported one, in the
/// order the analyzer lists them, Node first.)
fn select_runtime(
    report: &native_osscode_compat::report::CompatibilityReport,
) -> Box<dyn ExtensionRuntime> {
    for fit in &report.runtimes {
        if fit.support == Level::Supported && fit.runtime.eq_ignore_ascii_case("node") {
            return Box::new(node_runtime());
        }
    }
    panic!("no runtime can run Prettier: {:?}", report.runtimes);
}

/// The whole pipeline up to a launched, not yet activated, Prettier whose
/// workspace is `work`.
fn launch_prettier(work: &TempDir) -> TestHost {
    let report = analyze_vsix(&vsix_path(), &HostSupport::current()).expect("analyze");
    assert_eq!(report.id, "esbenp.prettier-vscode");
    assert_ne!(report.status, Status::Unsupported, "{}", report.to_text());
    assert!(!report.blocked, "{:?}", report.blockers);
    let runtime = select_runtime(&report);
    assert_eq!(runtime.kind(), RuntimeKind::Node);

    let installed = Installer::new(work.0.join(".extensions"))
        .install(
            &Vsix::open(&vsix_path()).expect("open VSIX"),
            IfInstalled::Replace,
        )
        .expect("install");
    let (host, notifications) =
        ExtensionHost::launch(&*runtime, &NativePlatform, &installed.location).expect("launch");
    assert!(!host.is_activated());
    let mut host = TestHost::new(host, notifications);
    host.set_workspace_folders(vec![(work.uri(""), "work".into())])
        .unwrap();
    host
}

/// Prettier's real startup: `onStartupFinished` activates it.
fn start(host: &mut TestHost) {
    let activated = host
        .fire_activation(&ActivationEvent::OnStartupFinished)
        .expect("activate");
    assert!(activated, "onStartupFinished activates Prettier");
}

fn format(host: &mut TestHost, uri: &Uri, language: &str, text: &str) -> String {
    host.open_document(uri, language, text).unwrap();
    host.set_active_document(Some(uri)).unwrap();
    let edits = host
        .provide_formatting(
            uri,
            FormattingOptions {
                tab_size: 2,
                insert_spaces: true,
            },
        )
        .expect("formatting")
        .expect("Prettier registered a formatter");
    let document = host.editor().document(uri).unwrap();
    apply_edits(&document, &edits).unwrap()
}

#[test]
fn prettier_formats_documents() {
    let work = TempDir::new("format");
    let mut host = launch_prettier(&work);
    // An event Prettier did not declare activates nothing.
    assert!(!host
        .fire_activation(&ActivationEvent::OnLanguage("rust".into()))
        .unwrap());
    assert!(!host.host().is_activated());
    start(&mut host);

    // Its startup is logged in its own output channel.
    let log: String = host
        .editor()
        .outputs()
        .into_iter()
        .filter(|(channel, _)| channel == "Prettier")
        .map(|(_, text)| text)
        .collect();
    assert!(
        log.contains("Extension Name: esbenp.prettier-vscode"),
        "{log}"
    );

    assert_eq!(
        format(
            &mut host,
            &work.uri("a.js"),
            "javascript",
            "const a   =  {b:1,c:[1,2,3]}\nfunction f(x){return x+1}\n"
        ),
        "const a = { b: 1, c: [1, 2, 3] };\nfunction f(x) {\n  return x + 1;\n}\n"
    );
    assert_eq!(
        format(
            &mut host,
            &work.uri("c.json"),
            "json",
            "{\"a\":1,\"b\":[1,2]}"
        ),
        "{ \"a\": 1, \"b\": [1, 2] }\n"
    );
    assert_eq!(
        format(
            &mut host,
            &work.uri("d.css"),
            "css",
            "a{color:red;margin:0 auto}"
        ),
        "a {\n  color: red;\n  margin: 0 auto;\n}\n"
    );
    assert_eq!(
        format(&mut host, &work.uri("e.md"), "markdown", "# T\n* a\n* b\n"),
        "# T\n\n- a\n- b\n"
    );

    // Nothing to do: no edits.
    let clean = work.uri("clean.js");
    host.open_document(&clean, "javascript", "const a = 1;\n")
        .unwrap();
    let edits = host
        .provide_formatting(&clean, FormattingOptions::default())
        .unwrap()
        .unwrap();
    assert!(edits.is_empty(), "{edits:?}");

    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

#[test]
fn prettier_reads_the_editor_settings_and_the_project_configuration() {
    let work = TempDir::new("config");
    let mut host = launch_prettier(&work);
    start(&mut host);

    // The editor's `prettier.*` settings reach the extension...
    host.set_configuration(json!({ "prettier.singleQuote": true }))
        .unwrap();
    assert_eq!(
        format(
            &mut host,
            &work.uri("a.js"),
            "javascript",
            "const a = \"x\";"
        ),
        "const a = 'x';\n"
    );

    // ...and the project's own configuration file wins over them.
    std::fs::write(
        work.0.join(".prettierrc"),
        r#"{ "semi": false, "singleQuote": false }"#,
    )
    .unwrap();
    assert_eq!(
        format(&mut host, &work.uri("b.js"), "javascript", "const a = 'x';"),
        "const a = \"x\"\n"
    );
    host.shutdown().expect("shutdown");
}

#[test]
fn prettier_leaves_a_broken_document_and_ignored_files_alone() {
    let work = TempDir::new("broken");
    std::fs::write(work.0.join(".prettierignore"), "generated/\n").unwrap();
    let mut host = launch_prettier(&work);
    start(&mut host);

    let broken = work.uri("broken.js");
    host.open_document(&broken, "javascript", "const = ;")
        .unwrap();
    let edits = host
        .provide_formatting(&broken, FormattingOptions::default())
        .unwrap()
        .unwrap();
    assert!(edits.is_empty(), "the document is left as it is: {edits:?}");

    std::fs::create_dir_all(work.0.join("generated")).unwrap();
    let ignored = work.uri("generated/x.js");
    assert_eq!(
        format(&mut host, &ignored, "javascript", "let   x=1"),
        "let   x=1"
    );

    // The runtime survives and formats the next document.
    assert_eq!(
        format(&mut host, &work.uri("fine.js"), "javascript", "let x=1"),
        "let x = 1;\n"
    );
    host.shutdown().expect("shutdown");
}

#[test]
fn prettier_formats_a_range_and_offers_a_fix_all_code_action() {
    let work = TempDir::new("range");
    let mut host = launch_prettier(&work);
    start(&mut host);

    let uri = work.uri("a.js");
    host.open_document(&uri, "javascript", "let   a=1\nlet   b=2\n")
        .unwrap();
    host.set_active_document(Some(&uri)).unwrap();
    // The second line: Prettier's extension passes `rangeStart` on only when
    // it is not 0, so a range at the very start formats the whole document.
    let second_line = Range::new(Position::new(1, 0), Position::new(1, 9));

    let edits = host
        .provide_range_formatting(&uri, second_line, FormattingOptions::default())
        .unwrap()
        .expect("a range formatter is registered");
    let document = host.editor().document(&uri).unwrap();
    let formatted = apply_edits(&document, &edits).unwrap();
    assert!(formatted.ends_with("let b = 2;\n"), "{formatted:?}");
    assert!(
        formatted.starts_with("let   a=1"),
        "the first line is untouched: {formatted:?}"
    );

    let actions = host
        .provide_code_actions(&uri, second_line, &["source.fixAll"])
        .unwrap();
    assert_eq!(actions.len(), 1, "{actions:?}");
    assert_eq!(actions[0].kind.as_deref(), Some("source.fixAll.prettier"));
    let edit = actions[0]
        .edit
        .as_ref()
        .expect("the action carries its edit");
    assert_eq!(edit.size(), 1);
    assert_eq!(
        host.provide_code_actions(&uri, second_line, &["refactor"])
            .unwrap()
            .len(),
        0
    );
    host.shutdown().expect("shutdown");
}
