//! The loaders against VS Code's own Ini extension and a fixture made to
//! exercise VS Code's edge cases.

use native_osscode_languages::language::{AutoClosingPair, IndentAction, JsRegex, LineComment};
use native_osscode_languages::{
    Grammar, LanguageContribution, LanguageRegistry, LoadError, SnippetFile, TokenType,
};
use native_osscode_manifest::Manifest;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn contributions(manifest: &Manifest, point: &str) -> Vec<Value> {
    manifest
        .contributes
        .get(point)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn regex(pattern: &str) -> JsRegex {
    JsRegex {
        pattern: pattern.into(),
        flags: String::new(),
    }
}

/// The registry of `name`'s languages, and the per-entry results.
fn languages(
    name: &str,
) -> (
    LanguageRegistry,
    Vec<Result<LanguageContribution, LoadError>>,
) {
    let dir = fixture(name);
    let manifest = Manifest::load(&dir).unwrap();
    let results: Vec<_> = contributions(&manifest, "languages")
        .iter()
        .map(|entry| LanguageContribution::load(&dir, entry))
        .collect();
    let mut registry = LanguageRegistry::new();
    for language in results.iter().flatten() {
        registry.register(&dir, language);
    }
    (registry, results)
}

#[test]
fn vscode_ini_languages_are_registered_and_detected() {
    let (registry, results) = languages("language-ini");
    assert!(results.iter().all(Result::is_ok));
    let ini = registry.language("ini").unwrap();
    assert_eq!(ini.name.as_deref(), Some("Ini"));
    assert_eq!(ini.aliases, ["ini", "Ini", "ini"]);
    assert_eq!(ini.mimetypes, ["text/x-ini"]);
    let configuration = registry.configuration("ini").unwrap();
    let comments = configuration.comments.unwrap();
    assert_eq!(
        comments.line_comment,
        Some(LineComment {
            comment: ";".into(),
            no_indent: None
        })
    );
    assert_eq!(comments.block_comment, Some((";".into(), " ".into())));
    assert_eq!(configuration.brackets.unwrap().len(), 3);
    assert_eq!(
        configuration.auto_closing_pairs.unwrap()[3],
        AutoClosingPair {
            open: "\"".into(),
            close: "\"".into(),
            not_in: Some(vec!["string".into()])
        }
    );
    assert!(configuration.diagnostics.is_empty());

    for (path, language) in [
        ("/home/me/settings.INI", "ini"),
        ("C:\\repo\\.editorconfig", "properties"),
        ("/etc/gitconfig", "properties"),
        ("/home/me/.config/git/config", "properties"),
        ("/home/me/repo/.git/config", "properties"),
    ] {
        assert_eq!(registry.detect(path, None), Some(language), "{path}");
    }
    assert_eq!(registry.detect("/home/me/config", None), None);
    assert_eq!(registry.language_by_name("PROPERTIES"), Some("properties"));
}

#[test]
fn vscode_ini_grammar_is_shared_by_both_languages() {
    let dir = fixture("language-ini");
    let manifest = Manifest::load(&dir).unwrap();
    let grammars: Vec<Grammar> = contributions(&manifest, "grammars")
        .iter()
        .map(|entry| Grammar::load(&dir, entry).unwrap())
        .collect();
    assert_eq!(grammars.len(), 2);
    for (grammar, language) in grammars.iter().zip(["ini", "properties"]) {
        assert_eq!(grammar.language.as_deref(), Some(language));
        assert_eq!(grammar.scope_name, "source.ini");
        assert_eq!(grammar.grammar["scopeName"], "source.ini");
        assert_eq!(grammar.balanced_bracket_scopes, ["*"]);
        assert!(grammar.unbalanced_bracket_scopes.is_empty());
    }
}

#[test]
fn language_declarations_follow_vscode() {
    let (registry, results) = languages("declarative-language");
    match &results[3] {
        Err(error) => assert!(error.to_string().contains("`id` is mandatory"), "{error}"),
        Ok(language) => panic!("a language without an id was accepted: {language:?}"),
    }

    let demo = registry.language("demo").unwrap();
    assert_eq!(demo.name.as_deref(), Some("Demo"));
    assert_eq!(demo.aliases, ["demo", "Demo", "demo-lang", "demo"]);
    assert_eq!(demo.mimetypes, ["text/x-demo-source", "text/x-demo"]);
    assert_eq!(demo.extensions, [".demo", ".demo.txt", ".dm"]);
    assert_eq!(demo.filenames, ["Demofile"]);
    assert_eq!(demo.configuration_files.len(), 1);

    let template = registry.language("demo-template").unwrap();
    assert_eq!(template.name, None, "`\"aliases\": []` means no name");

    assert_eq!(registry.detect("src/main.demo", None), Some("demo"));
    assert_eq!(registry.detect("notes.DEMO.TXT", None), Some("demo"));
    assert_eq!(registry.detect("/x/Demofile", None), Some("demo"));
    assert_eq!(registry.detect("/etc/demo/app.conf", None), Some("demo"));
    assert_eq!(registry.detect("/etc/app.conf", None), None);
    assert_eq!(
        registry.detect("/usr/bin/run", Some("\u{feff}#!/usr/bin/env demo")),
        Some("demo")
    );
    assert_eq!(registry.detect("/usr/bin/run", Some("#!/bin/sh")), None);
    assert_eq!(registry.language_by_mime_type("text/x-demo"), Some("demo"));
    assert!(registry.is_registered("demo") && !registry.is_registered(""));
}

#[test]
fn a_language_configuration_keeps_what_vscode_keeps() {
    let (registry, _) = languages("declarative-language");
    let configuration = registry.configuration("demo").unwrap();
    assert_eq!(
        configuration.comments.unwrap().line_comment,
        Some(LineComment {
            comment: "//".into(),
            no_indent: Some(true)
        })
    );
    assert_eq!(
        configuration.brackets,
        Some(vec![("{".into(), "}".into())]),
        "a pair of three is dropped"
    );
    assert_eq!(configuration.auto_closing_pairs.unwrap().len(), 2);
    assert_eq!(
        configuration.surrounding_pairs,
        Some(vec![("{".into(), "}".into()), ("<".into(), ">".into())])
    );
    assert_eq!(
        configuration.auto_close_before.as_deref(),
        Some(";:.,=}])> \n\t")
    );
    assert_eq!(
        configuration.word_pattern,
        Some(regex("(-?\\d*\\.\\d\\w*)|([^\\s]+)"))
    );
    let indentation = configuration.indentation_rules.unwrap();
    assert_eq!(indentation.increase_indent_pattern.flags, "u");
    assert_eq!(indentation.decrease_indent_pattern, regex("^\\s*\\}"));
    let folding = configuration.folding.unwrap();
    assert_eq!(folding.off_side, Some(true));
    assert_eq!(
        folding.markers,
        Some((regex("^\\s*#region\\b"), regex("^\\s*#endregion\\b")))
    );
    let rules = configuration.on_enter_rules.unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].action.indent, IndentAction::None);
    assert_eq!(rules[0].action.append_text.as_deref(), Some("// "));
    // One warning each: the three-string bracket, the pair without
    // `close`, and the unknown indent action.
    assert_eq!(
        configuration.diagnostics.len(),
        3,
        "{:?}",
        configuration.diagnostics
    );
}

#[test]
fn grammars_follow_vscode() {
    let dir = fixture("declarative-language");
    let manifest = Manifest::load(&dir).unwrap();
    let results: Vec<_> = contributions(&manifest, "grammars")
        .iter()
        .map(|entry| Grammar::load(&dir, entry))
        .collect();

    let demo = results[0].as_ref().unwrap();
    assert_eq!(demo.language.as_deref(), Some("demo"));
    assert_eq!(
        demo.embedded_languages.len(),
        1,
        "non-string languages dropped"
    );
    assert_eq!(demo.embedded_languages["meta.embedded.ini"], "ini");
    assert_eq!(demo.token_types.len(), 1, "unknown token types dropped");
    assert_eq!(demo.token_types["string.quoted.demo"], TokenType::String);
    assert_eq!(demo.grammar["patterns"].as_array().unwrap().len(), 2);

    let injection = results[1].as_ref().unwrap();
    assert_eq!(injection.language, None);
    assert_eq!(injection.inject_to, Some(vec!["source.demo".to_string()]));
    assert_eq!(injection.grammar["injectionSelector"], "L:source.demo");
    assert_eq!(
        injection.balanced_bracket_scopes,
        ["*"],
        "not an array: the default"
    );

    match &results[2] {
        Err(error) => assert!(error.to_string().contains("scopeName"), "{error}"),
        Ok(grammar) => panic!("an empty scopeName was accepted: {grammar:?}"),
    }
}

#[test]
fn snippets_follow_vscode() {
    let dir = fixture("declarative-language");
    let manifest = Manifest::load(&dir).unwrap();
    let (files, errors) = SnippetFile::load_all(&dir, &contributions(&manifest, "snippets"));

    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, 2);
    assert!(
        errors[0].1.to_string().contains(".code-snippets"),
        "{}",
        errors[0].1
    );

    let demo = &files[0];
    assert_eq!(demo.languages, Some(vec!["demo".to_string()]));
    let prefixes: Vec<(&str, &str)> = demo
        .snippets
        .iter()
        .map(|snippet| (snippet.name.as_str(), snippet.prefix.as_str()))
        .collect();
    assert_eq!(
        prefixes,
        [
            ("Print", "pr"),
            ("Print", "print"),
            ("Loop", "loop"),
            ("Template", "")
        ]
    );
    let print = &demo.snippets[0];
    assert_eq!(print.body, "print(${1:value})\n$0");
    assert_eq!(print.description.as_deref(), Some("Prints\na value"));
    assert_eq!(print.identifier, "snippets/demo.json/Print");
    let template = &demo.snippets[3];
    assert!(template.is_file_template);
    assert_eq!(
        template.scopes,
        ["demo"],
        "the contribution's language wins"
    );
    assert_eq!(demo.select("demo").len(), 4);
    assert!(demo.select("ini").is_empty());

    let global = &files[1];
    assert_eq!(global.languages, None);
    let todo = &global.snippets[0];
    assert_eq!(todo.scopes, ["demo", "ini"]);
    assert!(todo.applies_to_file("/src/main.demo"));
    assert!(!todo.applies_to_file("/src/main.ini"), "not included");
    assert!(!todo.applies_to_file("/src/skip.demo"), "excluded");
    let names = |language| -> Vec<&str> {
        global
            .select(language)
            .iter()
            .map(|snippet| snippet.name.as_str())
            .collect()
    };
    assert_eq!(names("ini"), ["Todo", "Everywhere"]);
    assert_eq!(names("rust"), ["Everywhere"]);
}
