//! Webviews, from their wire form to the editor's.

use std::collections::HashMap;

use native_osscode_api::webview::{CommandUris, Webview};
use native_osscode_protocol::{WebviewText, WireWebview};

/// The longest document or message: a runtime cannot fill the memory with
/// parts of one.
const MAX_TEXT: usize = 64 * 1024 * 1024;

pub(crate) fn webview(wire: WireWebview) -> Webview {
    Webview {
        view_type: wire.view_type,
        title: wire.title,
        view: wire.view,
        scripts: wire.scripts,
        forms: wire.forms,
        command_uris: match wire.command_uris {
            _ if wire.all_command_uris => CommandUris::All,
            Some(commands) => CommandUris::Only(commands),
            None => CommandUris::None,
        },
        roots: wire.roots.into_iter().map(Into::into).collect(),
    }
}

/// The texts that arrive in parts.
#[derive(Default)]
pub(crate) struct Texts(HashMap<(String, WebviewText), Option<String>>);

impl Texts {
    /// Adds a part. The whole text once the last one is there, or an error if
    /// it is too long.
    pub(crate) fn add(
        &mut self,
        key: &str,
        what: WebviewText,
        part: String,
        last: bool,
    ) -> Result<Option<String>, String> {
        let id = (key.to_string(), what);
        // `None`: it was too long already.
        let text = self
            .0
            .entry(id.clone())
            .or_insert_with(|| Some(String::new()));
        *text = text
            .take()
            .filter(|text| text.len() + part.len() <= MAX_TEXT)
            .map(|text| text + &part);
        if !last {
            return Ok(None);
        }
        match self.0.remove(&id).flatten() {
            Some(text) => Ok(Some(text)),
            None => Err(format!(
                "a webview's {what:?} over {MAX_TEXT} bytes was dropped"
            )),
        }
    }

    pub(crate) fn forget(&mut self, key: &str) {
        self.0.retain(|(owner, _), _| owner != key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_whole_with_its_last_part_and_not_without_bound() {
        let mut texts = Texts::default();
        let html = WebviewText::Html;
        let message = WebviewText::Message;
        assert_eq!(texts.add("1", html, "a".into(), false), Ok(None));
        assert_eq!(
            texts.add("1", message, "m".into(), true),
            Ok(Some("m".into()))
        );
        assert_eq!(
            texts.add("1", html, "b".into(), true),
            Ok(Some("ab".into()))
        );

        let half = "x".repeat(MAX_TEXT / 2 + 1);
        assert_eq!(texts.add("1", html, half.clone(), false), Ok(None));
        assert_eq!(texts.add("1", html, half, false), Ok(None));
        assert!(texts.add("1", html, "c".into(), true).is_err());
        assert_eq!(texts.add("1", html, "d".into(), true), Ok(Some("d".into())));
    }
}
