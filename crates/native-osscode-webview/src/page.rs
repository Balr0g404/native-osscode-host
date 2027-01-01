//! The two documents of a webview: the page itself, and in it the
//! extension's, prepared as VS Code does (`toContentHtml` in
//! src/vs/workbench/contrib/webview/browser/pre/index.html).

use crate::{Content, Theme};

/// What `Webview.asWebviewUri` makes of a file: the same as in VS Code, as
/// extensions write it in their policies and take it apart. It leads nowhere:
/// it is replaced by the address of this server.
const RESOURCES: [&str; 2] = [
    "https://file%2B.vscode-resource.vscode-cdn.net/",
    "https://file+.vscode-resource.vscode-cdn.net/",
];

/// Makes the addresses of files those of the server at `base`.
pub(crate) fn localize(text: &str, base: &str) -> String {
    let mut text = text.to_string();
    for resources in RESOURCES {
        if text.contains(resources) {
            text = text.replace(resources, &format!("{base}file/"));
        }
    }
    text
}

/// The scheme extensions wrote before `asWebviewUri`, in an address or in a
/// content security policy.
fn modernize(html: String, base: &str) -> String {
    let mut html = html;
    for old in ["vscode-webview-resource:", "vscode-resource:"] {
        if !html.contains(old) {
            continue;
        }
        let mut pieces = html.split(old);
        let mut result = pieces.next().unwrap_or_default().to_string();
        for piece in pieces {
            match piece.as_bytes() {
                [b'/', next, ..] if *next != b'/' => {
                    result.push_str(base);
                    result.push_str("file");
                }
                [] | [b' ' | b';' | b'"' | b'\n', ..] => result.push_str("'self'"),
                _ => result.push_str(old),
            }
            result.push_str(piece);
        }
        html = result;
    }
    html
}

/// The page, and its content security policy.
pub(crate) fn outer(nonce: &str) -> (String, String) {
    let page = include_str!("page.html").replace("{{nonce}}", nonce);
    let policy = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; \
         frame-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'"
    );
    (page, policy)
}

/// A JSON text, in a script of an HTML document.
fn in_script(json: &str) -> String {
    json.replace('<', "\\u003c")
}

/// The extension's document. What is added goes first: the parser puts it in
/// the head, before the policy the document declares, which would refuse it.
pub(crate) fn document(
    content: &Content,
    theme: &Theme,
    saved: Option<&str>,
    base: &str,
) -> String {
    let html = modernize(localize(&content.html, base), base);
    let mut document = String::from("<!DOCTYPE html>\n<style id=\"_defaultStyles\">");
    document.push_str(&theme.to_css());
    document.push_str(include_str!("document.css"));
    document.push_str("</style>\n");
    if content.scripts {
        document.push_str("<script id=\"_vscodeApiScript\">");
        document.push_str(
            &include_str!("document.js").replace("{{state}}", &in_script(saved.unwrap_or("null"))),
        );
        document.push_str("</script>\n");
    }
    document.push_str(&with_theme(&html, theme));
    document
}

/// The body says which kind of theme there is, before any script reads it.
/// Without a `<body>`, the page adds it when the document is loaded.
fn with_theme(html: &str, theme: &Theme) -> String {
    let lower = html.to_ascii_lowercase();
    let found = lower.match_indices("<body").find(|(at, tag)| {
        matches!(
            lower.as_bytes().get(at + tag.len()),
            Some(b'>' | b' ' | b'\n' | b'\r' | b'\t')
        )
    });
    let Some((at, tag)) = found else {
        return html.to_string();
    };
    let start = at + tag.len();
    let end = lower[start..]
        .find('>')
        .map_or(lower.len(), |end| start + end);
    let class = theme.kind.class();
    let mut result = html[..start].to_string();
    result.push_str(&format!(" data-vscode-theme-kind=\"{class}\""));
    let attributes = &lower[start..end];
    let quoted = ["class=\"", "class='"]
        .iter()
        .find_map(|name| attributes.find(name).map(|at| at + name.len()));
    match quoted {
        Some(inside) => {
            result.push_str(&html[start..start + inside]);
            result.push_str(class);
            result.push(' ');
            result.push_str(&html[start + inside..]);
        }
        None => {
            if !attributes.contains("class=") {
                result.push_str(&format!(" class=\"{class}\""));
            }
            result.push_str(&html[start..]);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://127.0.0.1:1/t/";

    #[test]
    fn the_addresses_of_files_are_made_local() {
        let html = "<img src=\"https://file%2B.vscode-resource.vscode-cdn.net/a/b%20c.png\">\
                    <img src='https://file+.vscode-resource.vscode-cdn.net/d'>";
        assert_eq!(
            localize(html, BASE),
            "<img src=\"http://127.0.0.1:1/t/file/a/b%20c.png\"><img src='http://127.0.0.1:1/t/file/d'>"
        );
        let old = "<meta content=\"img-src vscode-resource: https:; style-src vscode-resource:\">\
                   <img src=\"vscode-resource:/a.png\">";
        assert_eq!(
            modernize(old.into(), BASE),
            "<meta content=\"img-src 'self' https:; style-src 'self'\">\
             <img src=\"http://127.0.0.1:1/t/file/a.png\">"
        );
    }

    #[test]
    fn the_body_says_the_theme() {
        let theme = Theme::default();
        let themed = |html: &str| with_theme(html, &theme);
        let kind = "data-vscode-theme-kind=\"vscode-dark\"";
        assert_eq!(
            themed("<html><BODY>é"),
            format!("<html><BODY {kind} class=\"vscode-dark\">é")
        );
        assert_eq!(
            themed("<body id=x class=\"a b\" onload='c'>"),
            format!("<body {kind} id=x class=\"vscode-dark a b\" onload='c'>")
        );
        assert_eq!(themed("<body class=a>"), format!("<body {kind} class=a>"));
        for untouched in ["<p>no body</p>", "<bodyguard>", ""] {
            assert_eq!(themed(untouched), untouched);
        }
        assert_eq!(themed("<body"), "<body");
    }

    #[test]
    fn a_saved_state_cannot_end_the_script() {
        let content = Content {
            scripts: true,
            html: "<p>".into(),
            ..Content::default()
        };
        let saved = Some(r#"{"a":"</script><script>alert(1)"}"#);
        let document = document(&content, &Theme::default(), saved, BASE);
        assert_eq!(document.matches("</script>").count(), 1);
        assert!(document.contains("\\u003c/script>"));
    }
}
