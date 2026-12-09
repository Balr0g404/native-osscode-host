//! Activation events (`activationEvents`): what makes VS Code start an
//! extension's code (docs/PLAN.md §23: the runtime starts only when one fires).

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ActivationEvent {
    /// `*`: as soon as the editor starts.
    Startup,
    /// `onStartupFinished`: shortly after startup, without delaying it.
    OnStartupFinished,
    /// `onCommand:<command>`.
    OnCommand(String),
    /// `onLanguage:<language id>`: a document of that language is opened.
    OnLanguage(String),
    /// `workspaceContains:<glob>`.
    WorkspaceContains(String),
    /// `onView:<view id>`.
    OnView(String),
    /// `onUri`, which VS Code scopes to the extension itself as
    /// `onUri:<extension id>`.
    OnUri(Option<String>),
    /// Any other event, kept verbatim (`onDebug`, `onFileSystem:sftp`, ...).
    Other(String),
}

impl ActivationEvent {
    pub fn parse(event: &str) -> Self {
        let argument = |prefix: &str| event.strip_prefix(prefix).map(str::to_string);
        if event == "*" {
            ActivationEvent::Startup
        } else if event == "onStartupFinished" {
            ActivationEvent::OnStartupFinished
        } else if event == "onUri" {
            ActivationEvent::OnUri(None)
        } else if let Some(command) = argument("onCommand:") {
            ActivationEvent::OnCommand(command)
        } else if let Some(language) = argument("onLanguage:") {
            ActivationEvent::OnLanguage(language)
        } else if let Some(glob) = argument("workspaceContains:") {
            ActivationEvent::WorkspaceContains(glob)
        } else if let Some(view) = argument("onView:") {
            ActivationEvent::OnView(view)
        } else if let Some(extension) = argument("onUri:") {
            ActivationEvent::OnUri(Some(extension))
        } else {
            ActivationEvent::Other(event.to_string())
        }
    }
}

impl fmt::Display for ActivationEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActivationEvent::Startup => f.write_str("*"),
            ActivationEvent::OnStartupFinished => f.write_str("onStartupFinished"),
            ActivationEvent::OnCommand(command) => write!(f, "onCommand:{command}"),
            ActivationEvent::OnLanguage(language) => write!(f, "onLanguage:{language}"),
            ActivationEvent::WorkspaceContains(glob) => write!(f, "workspaceContains:{glob}"),
            ActivationEvent::OnView(view) => write!(f, "onView:{view}"),
            ActivationEvent::OnUri(None) => f.write_str("onUri"),
            ActivationEvent::OnUri(Some(extension)) => write!(f, "onUri:{extension}"),
            ActivationEvent::Other(event) => f.write_str(event),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_common_events() {
        assert_eq!(ActivationEvent::parse("*"), ActivationEvent::Startup);
        assert_eq!(
            ActivationEvent::parse("onStartupFinished"),
            ActivationEvent::OnStartupFinished
        );
        assert_eq!(
            ActivationEvent::parse("onCommand:eslint.executeAutofix"),
            ActivationEvent::OnCommand("eslint.executeAutofix".into())
        );
        assert_eq!(
            ActivationEvent::parse("onLanguage:yaml"),
            ActivationEvent::OnLanguage("yaml".into())
        );
        assert_eq!(
            ActivationEvent::parse("workspaceContains:**/.eslintrc"),
            ActivationEvent::WorkspaceContains("**/.eslintrc".into())
        );
        assert_eq!(
            ActivationEvent::parse("onView:gitlens.views.home"),
            ActivationEvent::OnView("gitlens.views.home".into())
        );
        assert_eq!(
            ActivationEvent::parse("onUri"),
            ActivationEvent::OnUri(None)
        );
        assert_eq!(
            ActivationEvent::parse("onUri:a.b"),
            ActivationEvent::OnUri(Some("a.b".into()))
        );
    }

    #[test]
    fn keeps_everything_else_verbatim() {
        for other in [
            "onDebug",
            "onFileSystem:sftp",
            "onCommand",
            "onSomethingNew:x:y",
        ] {
            assert_eq!(
                ActivationEvent::parse(other),
                ActivationEvent::Other(other.into())
            );
        }
    }

    #[test]
    fn displays_as_written() {
        for event in [
            "*",
            "onStartupFinished",
            "onCommand:a.b",
            "onLanguage:yaml",
            "workspaceContains:**/x",
            "onView:v",
            "onUri",
            "onUri:a.b",
            "onFileSystem:sftp",
        ] {
            assert_eq!(ActivationEvent::parse(event).to_string(), event);
        }
    }
}
