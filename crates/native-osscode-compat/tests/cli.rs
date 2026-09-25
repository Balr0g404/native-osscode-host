//! The `compat` command line.

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn compat(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_compat"))
        .args(args)
        .output()
        .expect("run compat")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The exact status line ("COMPATIBLE" is also inside "LIKELY COMPATIBLE").
fn status_line(output: &Output) -> String {
    stdout(output)
        .lines()
        .find(|line| line.starts_with("Status "))
        .unwrap_or_default()
        .to_string()
}

#[test]
fn reports_on_an_extension_folder() {
    let output = compat(&[fixture("hello-world").to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    // Runs fine, but has no command palette to show its command in yet.
    assert_eq!(
        status_line(&output),
        "Status              PARTIAL",
        "{}",
        stdout(&output)
    );
}

#[test]
fn reports_on_a_vsix_as_json() {
    let vsix = fixture("vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix");
    let output = compat(&["--json", vsix.to_str().unwrap()]);
    assert!(output.status.success(), "{output:?}");
    let reports: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(reports[0]["id"], "Catppuccin.catppuccin-vsc");
    assert_eq!(reports[0]["status"], "partial");
}

#[test]
fn checks_engines_against_a_given_vscode_version() {
    let output = compat(&[
        "--vscode-version",
        "0.9.0",
        fixture("hello-world").to_str().unwrap(),
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        status_line(&output),
        "Status              UNSUPPORTED",
        "{}",
        stdout(&output)
    );
}

#[test]
fn fails_clearly() {
    let output = compat(&[fixture("does-not-exist").to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("does-not-exist"));
    let usage = compat(&[]);
    assert_eq!(usage.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage"));
}
