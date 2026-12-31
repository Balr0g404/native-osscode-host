//! `theme-preview` on a real theme extension, with no JS runtime involved.

use std::path::PathBuf;
use std::process::Command;

fn catppuccin() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix")
}

#[test]
fn previews_every_theme_of_a_vsix() {
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--no-color")
        .arg(catppuccin())
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for name in [
        "Catppuccin Mocha",
        "Catppuccin Macchiato",
        "Catppuccin Frappé",
        "Catppuccin Latte",
    ] {
        assert!(stdout.contains(name), "{name} missing:\n{stdout}");
    }
    assert!(stdout.contains("color IDs mapped"), "{stdout}");
    assert!(stdout.contains("editor.background  #1e1e2e"), "{stdout}");
    assert!(stdout.contains("comment"), "{stdout}");
    assert!(!stdout.contains('\x1b'), "--no-color still printed escapes");
}

#[test]
fn prints_ansi_swatches_by_default() {
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg(catppuccin())
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    // Mocha's editor background as a 24-bit background swatch.
    assert!(stdout.contains("\x1b[48;2;30;30;46m"), "{stdout}");
}

#[test]
fn json_output_is_the_editor_themes() {
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--json")
        .arg(catppuccin())
        .output()
        .unwrap();
    assert!(output.status.success());
    let all: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let themes = &all["color_themes"];
    assert_eq!(themes[0]["name"], "Catppuccin Mocha");
    assert_eq!(themes[0]["colors"]["editor.background"], "#1e1e2e");
    assert_eq!(themes[0]["appearance"], "dark");
    assert_eq!(all["file_icon_themes"], serde_json::json!([]));
}

#[test]
fn no_argument_is_a_usage_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn an_extension_without_themes_fails() {
    let hello = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hello-world");
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg(hello)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no theme"));
}

#[test]
fn text_from_a_theme_cannot_drive_the_terminal() {
    let dir = std::env::temp_dir().join(format!(
        "native-osscode-theme-preview-evil-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{ "name": "evil", "publisher": "p", "version": "1.0.0", "engines": { "vscode": "^1.0.0" },
             "contributes": { "themes": [{ "label": "Evil\u001b]0;pwned\u0007\u001b[2J\u202e", "uiTheme": "vs-dark", "path": "./t.json" }] } }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("t.json"),
        r#"{ "colors": { "editor.background": "\u001b[31mred" } }"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--no-color")
        .arg(&dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout}");
    assert!(
        !stdout.contains('\x1b') && !stdout.contains('\u{7}') && !stdout.contains('\u{202e}'),
        "{stdout:?}"
    );
    assert!(stdout.contains("Evil\\u{1b}]0;pwned"), "{stdout}");
    assert!(stdout.contains("warning:"), "{stdout}");
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

#[test]
fn previews_a_file_icon_theme() {
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--no-color")
        .arg(fixture("file-icon-theme"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The label comes localized from package.nls.json.
    assert!(
        stdout.contains("Seti (Visual Studio Code) (file icons)"),
        "{stdout}"
    );
    assert!(stdout.contains("glyph U+E"), "{stdout}");

    let json = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--json")
        .arg(fixture("file-icon-theme"))
        .output()
        .unwrap();
    let all: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    let seti = &all["file_icon_themes"][0];
    assert_eq!(seti["id"], "vs-seti");
    // A path, written with the OS's separator.
    assert_eq!(
        std::path::Path::new(seti["fonts"][0]["sources"][0]["path"].as_str().unwrap()),
        std::path::Path::new("icons/seti.woff")
    );
    let package = &seti["samples"][0];
    assert_eq!(package["item"], "package.json");
    assert!(package["icon"]["glyph"].is_string(), "{package}");
}

#[test]
fn previews_a_product_icon_theme() {
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--no-color")
        .arg(fixture("product-icon-theme"))
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("Fluent Icons (product icons)"), "{stdout}");
    assert!(stdout.contains("editor icons styled"), "{stdout}");
    assert!(stdout.contains("view.explorer"), "{stdout}");
    assert!(stdout.contains("U+2710"), "{stdout}");
}

#[test]
fn a_broken_theme_does_not_hide_the_others() {
    let dir = std::env::temp_dir().join(format!(
        "native-osscode-theme-preview-partial-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{ "name": "partial", "publisher": "p", "version": "1.0.0", "engines": { "vscode": "^1.0.0" },
             "contributes": { "themes": [{ "label": "Good", "uiTheme": "vs-dark", "path": "./good.json" },
                                         { "label": "Bad", "uiTheme": "vs-dark", "path": "./missing.json" }] } }"#,
    )
    .unwrap();
    std::fs::write(dir.join("good.json"), "{}").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_theme-preview"))
        .arg("--no-color")
        .arg(&dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Good (dark)"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing.json"));
}
