//! M9's visible result (docs/PLAN.md §29): a VS Code theme or language installed
//! into the editor without starting Node or Deno.

use native_osscode_core::DeclarativeExtension;
use native_osscode_manifest::ExtensionType;
use native_osscode_testkit::{fixture_dir, Contribution, TestEditor};
use native_osscode_vsix::{IfInstalled, Installer, Vsix};
use std::path::PathBuf;

/// Temporary directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "native-osscode-declarative-{name}-{}",
            std::process::id()
        ));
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

fn applied(extension: &DeclarativeExtension) -> TestEditor {
    let editor = TestEditor::default();
    extension.apply(&editor);
    editor
}

#[test]
fn a_published_theme_vsix_reaches_the_editor_without_a_runtime() {
    let extensions = TempDir::new("catppuccin");
    let vsix = Vsix::open(&fixture_dir("vsix/Catppuccin.catppuccin-vsc-3.19.0.vsix")).unwrap();
    let installed = Installer::new(&extensions.0)
        .install(&vsix, IfInstalled::Replace)
        .unwrap();
    // Hybrid: it has code too, but its themes need none of it.
    assert_eq!(installed.extension_type(), ExtensionType::Hybrid);

    let extension = DeclarativeExtension::load(&installed.location).unwrap();
    assert!(extension.errors.is_empty(), "{:?}", extension.errors);
    let themes: Vec<String> = applied(&extension)
        .contributions()
        .into_iter()
        .map(|contribution| match contribution {
            Contribution::ColorTheme { extension, label } => {
                assert_eq!(extension, "Catppuccin.catppuccin-vsc");
                label
            }
            other => panic!("unexpected contribution {other:?}"),
        })
        .collect();
    assert_eq!(themes.len(), 4, "{themes:?}");
    assert!(
        themes.iter().any(|label| label.contains("Mocha")),
        "{themes:?}"
    );
}

#[test]
fn vscode_ini_language_is_detected_and_highlighted() {
    let extension = DeclarativeExtension::load(&fixture_dir("language-ini")).unwrap();
    assert!(extension.errors.is_empty(), "{:?}", extension.errors);
    let editor = applied(&extension);
    let contributions = editor.contributions();
    assert_eq!(
        contributions[..2],
        [
            Contribution::Language {
                extension: "vscode.ini".into(),
                id: "ini".into()
            },
            Contribution::Language {
                extension: "vscode.ini".into(),
                id: "properties".into()
            },
        ],
        "languages first"
    );
    assert_eq!(
        contributions[2],
        Contribution::Grammar {
            extension: "vscode.ini".into(),
            scope_name: "source.ini".into(),
            language: Some("ini".into())
        }
    );
    assert_eq!(
        editor
            .detect_language("/home/me/.gitconfig", None)
            .as_deref(),
        Some("properties")
    );
    assert_eq!(
        editor.detect_language("php.ini", None).as_deref(),
        Some("ini")
    );
}

#[test]
fn broken_contributions_are_reported_and_the_rest_still_loads() {
    let extension = DeclarativeExtension::load(&fixture_dir("declarative-language")).unwrap();
    let errors: Vec<String> = extension
        .errors
        .iter()
        .map(|error| format!("{}[{:?}]", error.point, error.index))
        .collect();
    assert_eq!(
        errors,
        [
            "languages[Some(3)]",
            "grammars[Some(2)]",
            "snippets[Some(2)]"
        ]
    );
    let contributions = applied(&extension).contributions();
    let snippets: Vec<&Contribution> = contributions
        .iter()
        .filter(|contribution| matches!(contribution, Contribution::Snippets { .. }))
        .collect();
    assert_eq!(
        snippets,
        [
            &Contribution::Snippets {
                extension: "native-osscode-host.declarative-language".into(),
                path: "snippets/demo.json".into(),
                count: 4
            },
            &Contribution::Snippets {
                extension: "native-osscode-host.declarative-language".into(),
                path: "snippets/global.code-snippets".into(),
                count: 2
            },
        ]
    );
    assert_eq!(contributions.len(), 3 + 2 + 2, "3 languages, 2 grammars");
}

#[test]
fn icon_themes_reach_the_editor() {
    for (name, expected) in [
        ("file-icon-theme", "FileIconTheme"),
        ("product-icon-theme", "ProductIconTheme"),
        ("declarative-theme", "ColorTheme"),
    ] {
        let extension = DeclarativeExtension::load(&fixture_dir(name)).unwrap();
        assert!(
            extension.errors.is_empty(),
            "{name}: {:?}",
            extension.errors
        );
        let contributions = applied(&extension).contributions();
        assert!(!contributions.is_empty(), "{name}");
        for contribution in contributions {
            assert!(
                format!("{contribution:?}").starts_with(expected),
                "{contribution:?}"
            );
        }
    }
}

#[test]
fn an_extension_with_only_code_contributes_nothing_declarative() {
    let extension = DeclarativeExtension::load(&fixture_dir("hello-world")).unwrap();
    assert!(extension.is_empty());
    assert!(applied(&extension).contributions().is_empty());
}
