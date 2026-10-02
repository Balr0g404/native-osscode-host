//! `vscode.Uri`: a URI split into scheme, authority, path, query and
//! fragment, with VS Code's rules for turning file paths into URIs and back
//! — the part that differs per OS (Windows drive letters, UNC shares).
//!
//! Path conversions take an explicit `windows` flag instead of looking at
//! the host OS, so every platform's behavior is testable everywhere.

use std::fmt;

/// An absolute URI, normalized the way VS Code's `URI` class does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Uri {
    scheme: String,
    authority: String,
    path: String,
    query: String,
    fragment: String,
}

/// Why a string is not a URI VS Code accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UriError {
    /// The scheme is not `[A-Za-z][A-Za-z0-9+.-]*`.
    InvalidScheme(String),
    /// With an authority, a path must be empty or start with `/`.
    RelativePathWithAuthority,
    /// Without an authority, a path must not start with `//`.
    DoubleSlashWithoutAuthority,
}

impl fmt::Display for UriError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UriError::InvalidScheme(scheme) => write!(f, "invalid URI scheme: {scheme:?}"),
            UriError::RelativePathWithAuthority => {
                f.write_str("a URI with an authority needs an absolute path")
            }
            UriError::DoubleSlashWithoutAuthority => {
                f.write_str("a URI without an authority cannot have a path starting with //")
            }
        }
    }
}

impl std::error::Error for UriError {}

fn valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

impl Uri {
    /// Builds a URI from decoded components, validating them as VS Code
    /// does. An empty scheme is read as `file`.
    pub fn from_components(
        scheme: &str,
        authority: &str,
        path: &str,
        query: &str,
        fragment: &str,
    ) -> Result<Self, UriError> {
        let scheme = if scheme.is_empty() { "file" } else { scheme };
        if !valid_scheme(scheme) {
            return Err(UriError::InvalidScheme(scheme.to_owned()));
        }
        // http(s) and file paths are always absolute; a missing leading
        // slash is added, as VS Code does.
        let mut path = path.to_owned();
        if matches!(scheme, "https" | "http" | "file") && !path.starts_with('/') {
            path.insert(0, '/');
        }
        if !authority.is_empty() {
            if !path.is_empty() && !path.starts_with('/') {
                return Err(UriError::RelativePathWithAuthority);
            }
        } else if path.starts_with("//") {
            return Err(UriError::DoubleSlashWithoutAuthority);
        }
        Ok(Self {
            scheme: scheme.to_owned(),
            authority: authority.to_owned(),
            path,
            query: query.to_owned(),
            fragment: fragment.to_owned(),
        })
    }

    /// `Uri.parse`: reads an encoded URI string.
    pub fn parse(value: &str) -> Result<Self, UriError> {
        let (rest, fragment) = split_once_or_all(value, '#');
        let (rest, query) = split_once_or_all(rest, '?');
        let (scheme, rest) = match rest.split_once(':') {
            // A scheme is what comes before the first ':' when no '/'
            // precedes it.
            Some((scheme, rest)) if !scheme.contains('/') && !scheme.is_empty() => (scheme, rest),
            _ => ("", rest),
        };
        let (authority, path) = match rest.strip_prefix("//") {
            Some(after) => match after.find('/') {
                Some(slash) => (&after[..slash], &after[slash..]),
                None => (after, ""),
            },
            None => ("", rest),
        };
        Self::from_components(
            scheme,
            &percent_decode(authority),
            &percent_decode(path),
            &percent_decode(query.unwrap_or("")),
            &percent_decode(fragment.unwrap_or("")),
        )
    }

    /// `Uri.file`: the URI of a filesystem path, written in `windows` or
    /// POSIX style. On Windows both `\` and `/` separate, `C:\a` becomes
    /// path `/C:/a`, and `\\server\share\f` becomes authority `server` and
    /// path `/share/f`.
    pub fn file(path: &str, windows: bool) -> Self {
        let mut path = if windows {
            path.replace('\\', "/")
        } else {
            path.to_owned()
        };
        let mut authority = String::new();
        // UNC: `//server/share/...`. Three slashes are an empty server,
        // which is just a rooted path.
        if path.starts_with("//") && !path.starts_with("///") {
            let after = &path[2..];
            let (server, rest) = match after.find('/') {
                Some(slash) => (&after[..slash], &after[slash..]),
                None => (after, "/"),
            };
            authority = server.to_owned();
            path = rest.to_owned();
        } else if path.starts_with("//") {
            // `///x`: keep one root, as `file:///x`.
            path = format!("/{}", path.trim_start_matches('/'));
        }
        if !path.starts_with('/') {
            path.insert(0, '/');
        }
        Self {
            scheme: "file".to_owned(),
            authority,
            path,
            query: String::new(),
            fragment: String::new(),
        }
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    pub fn authority(&self) -> &str {
        &self.authority
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn fragment(&self) -> &str {
        &self.fragment
    }

    /// `uri.with({ ... })`: any component replaced, then re-validated.
    pub fn with(
        &self,
        scheme: Option<&str>,
        authority: Option<&str>,
        path: Option<&str>,
        query: Option<&str>,
        fragment: Option<&str>,
    ) -> Result<Self, UriError> {
        Self::from_components(
            scheme.unwrap_or(&self.scheme),
            authority.unwrap_or(&self.authority),
            path.unwrap_or(&self.path),
            query.unwrap_or(&self.query),
            fragment.unwrap_or(&self.fragment),
        )
    }

    /// `uri.fsPath`: the filesystem path, for a `windows` or POSIX host.
    /// Windows gets a lowercase drive letter and backslashes, and UNC
    /// paths back their `\\server\share` form.
    pub fn fs_path(&self, windows: bool) -> String {
        let mut value =
            if !self.authority.is_empty() && self.path.len() > 1 && self.scheme == "file" {
                format!("//{}{}", self.authority, self.path)
            } else if has_drive_letter(&self.path) {
                let mut chars = self.path[1..].chars();
                let drive = chars.next().map(|c| c.to_ascii_lowercase()).unwrap_or('c');
                format!("{drive}{}", &self.path[2..])
            } else {
                self.path.clone()
            };
        if windows {
            value = value.replace('/', "\\");
        }
        value
    }

    /// A key two URIs naming the same file share, given the filesystem's
    /// case rule: the encoded form, lowercased when `case_sensitive` is
    /// false. (VS Code leaves this decision to the filesystem provider.)
    pub fn key(&self, case_sensitive: bool) -> String {
        let value = self.to_string();
        if case_sensitive {
            value
        } else {
            value.to_lowercase()
        }
    }
}

/// `/c:` or `/C:`: a Windows drive in a URI path.
fn has_drive_letter(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':'
}

impl fmt::Display for Uri {
    /// `uri.toString()`: the encoded form, with VS Code's choices — drive
    /// letters lowercased and their colon escaped (`file:///c%3A/a`),
    /// lowercase authority, `/` escaped in query and fragment.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.scheme)?;
        f.write_str(":")?;
        if !self.authority.is_empty() || self.scheme == "file" {
            f.write_str("//")?;
        }
        if !self.authority.is_empty() {
            let (userinfo, host) = match self.authority.rsplit_once('@') {
                Some((userinfo, host)) => (Some(userinfo), host),
                None => (None, self.authority.as_str()),
            };
            if let Some(userinfo) = userinfo {
                f.write_str(&encode(userinfo, Allowed::Authority))?;
                f.write_str("@")?;
            }
            f.write_str(&encode(&host.to_lowercase(), Allowed::Authority))?;
        }
        if !self.path.is_empty() {
            if has_drive_letter(&self.path) {
                let drive = self.path.as_bytes()[1].to_ascii_lowercase() as char;
                write!(f, "/{drive}%3A{}", encode(&self.path[3..], Allowed::Path))?;
            } else {
                f.write_str(&encode(&self.path, Allowed::Path))?;
            }
        }
        if !self.query.is_empty() {
            write!(f, "?{}", encode(&self.query, Allowed::Component))?;
        }
        if !self.fragment.is_empty() {
            write!(f, "#{}", encode(&self.fragment, Allowed::Component))?;
        }
        Ok(())
    }
}

fn split_once_or_all(value: &str, separator: char) -> (&str, Option<&str>) {
    match value.split_once(separator) {
        Some((before, after)) => (before, Some(after)),
        None => (value, None),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Allowed {
    Path,
    Authority,
    Component,
}

fn encode(value: &str, allowed: Allowed) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~')
            || (allowed == Allowed::Path && byte == b'/')
            || (allowed == Allowed::Authority && matches!(byte, b'[' | b']' | b':'));
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decodes as UTF-8; a malformed escape stays as written and
/// invalid UTF-8 becomes U+FFFD, rather than failing.
fn percent_decode(value: &str) -> String {
    if !value.contains('%') {
        return value.to_owned();
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(high << 4 | low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|d| d as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_letters() {
        let uri = Uri::file("C:\\Users\\Ann\\a b.txt", true);
        assert_eq!(uri.path(), "/C:/Users/Ann/a b.txt");
        // VS Code lowercases the drive and escapes its colon.
        assert_eq!(uri.to_string(), "file:///c%3A/Users/Ann/a%20b.txt");
        assert_eq!(uri.fs_path(true), "c:\\Users\\Ann\\a b.txt");
        assert_eq!(
            Uri::parse(&uri.to_string()).unwrap().fs_path(true),
            uri.fs_path(true)
        );
    }

    #[test]
    fn drive_letter_case_does_not_change_the_encoded_form() {
        let upper = Uri::file("C:\\x", true);
        let lower = Uri::file("c:\\x", true);
        assert_eq!(upper.to_string(), lower.to_string());
        assert_eq!(upper.fs_path(true), lower.fs_path(true));
    }

    #[test]
    fn unc_paths() {
        let uri = Uri::file("\\\\Server\\Share\\dir\\f.txt", true);
        assert_eq!(uri.authority(), "Server");
        assert_eq!(uri.path(), "/Share/dir/f.txt");
        assert_eq!(uri.to_string(), "file://server/Share/dir/f.txt");
        assert_eq!(uri.fs_path(true), "\\\\Server\\Share\\dir\\f.txt");
        let bare = Uri::file("\\\\server", true);
        assert_eq!((bare.authority(), bare.path()), ("server", "/"));
    }

    #[test]
    fn posix_paths_keep_backslashes_and_colons() {
        let uri = Uri::file("/home/a/we\\ird:name", false);
        assert_eq!(uri.path(), "/home/a/we\\ird:name");
        assert_eq!(uri.fs_path(false), "/home/a/we\\ird:name");
        assert_eq!(uri.to_string(), "file:///home/a/we%5Cird%3Aname");
    }

    #[test]
    fn unicode_round_trips_through_percent_encoding() {
        let uri = Uri::file("/tmp/café/日本語 😀.rs", false);
        let text = uri.to_string();
        assert_eq!(
            text,
            "file:///tmp/caf%C3%A9/%E6%97%A5%E6%9C%AC%E8%AA%9E%20%F0%9F%98%80.rs"
        );
        assert_eq!(Uri::parse(&text).unwrap(), uri);
    }

    #[test]
    fn parse_reads_all_components() {
        let uri = Uri::parse("https://User@Example.COM:8080/a%20b?x=1%2F2#frag").unwrap();
        assert_eq!(uri.scheme(), "https");
        assert_eq!(uri.authority(), "User@Example.COM:8080");
        assert_eq!(uri.path(), "/a b");
        assert_eq!(uri.query(), "x=1/2");
        assert_eq!(uri.fragment(), "frag");
        assert_eq!(
            uri.to_string(),
            "https://User@example.com:8080/a%20b?x%3D1%2F2#frag"
        );
    }

    #[test]
    fn untitled_and_opaque_uris() {
        let uri = Uri::parse("untitled:Untitled-1").unwrap();
        assert_eq!(
            (uri.scheme(), uri.authority(), uri.path()),
            ("untitled", "", "Untitled-1")
        );
        assert_eq!(uri.to_string(), "untitled:Untitled-1");
    }

    #[test]
    fn malformed_escapes_survive_decoding() {
        let uri = Uri::parse("file:///a%zz%4").unwrap();
        assert_eq!(uri.path(), "/a%zz%4");
        assert_eq!(percent_decode("%41%"), "A%");
    }

    #[test]
    fn validation_follows_vscode() {
        assert!(matches!(
            Uri::from_components("1bad", "", "/", "", ""),
            Err(UriError::InvalidScheme(_))
        ));
        assert_eq!(
            Uri::from_components("http", "host", "path", "", "")
                .unwrap()
                .path(),
            "/path"
        );
        assert_eq!(
            Uri::from_components("foo", "host", "path", "", ""),
            Err(UriError::RelativePathWithAuthority)
        );
        assert_eq!(
            Uri::from_components("foo", "", "//x", "", ""),
            Err(UriError::DoubleSlashWithoutAuthority)
        );
    }

    #[test]
    fn keys_follow_the_filesystem_case_rule() {
        let a = Uri::file("/Work/File.TXT", false);
        let b = Uri::file("/work/file.txt", false);
        assert_ne!(a.key(true), b.key(true));
        assert_eq!(a.key(false), b.key(false));
    }

    #[test]
    fn with_replaces_components() {
        let uri = Uri::file("/a/b.txt", false);
        let moved = uri
            .with(None, None, Some("/c/d.txt"), None, Some("L3"))
            .unwrap();
        assert_eq!(moved.to_string(), "file:///c/d.txt#L3");
    }
}
