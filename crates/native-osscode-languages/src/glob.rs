//! File name patterns (`filenamePatterns`, snippet `include`/`exclude`),
//! matched case-insensitively as VS Code's `glob.parse(pattern, { ignoreCase:
//! true })` does: `*` and `?` stay within a path segment, `**` spans
//! segments, `{a,b}` is an alternative and `[...]` (`[!...]`) a character
//! class. Paths are matched with `/` separators; `\` is taken as one.

use regex::Regex;

/// Most characters of a pattern compiled; longer ones never match.
const MAX_PATTERN: usize = 1024;

/// A compiled pattern.
#[derive(Debug, Clone)]
pub(crate) struct Glob(Regex);

impl Glob {
    pub(crate) fn new(pattern: &str) -> Option<Self> {
        if pattern.len() > MAX_PATTERN {
            return None;
        }
        let chars: Vec<char> = pattern.chars().collect();
        let mut regex = String::from("(?i)^");
        let mut i = 0;
        translate(&chars, &mut i, &mut regex, false);
        regex.push('$');
        Regex::new(&regex).ok().map(Self)
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        self.0.is_match(&path.replace('\\', "/"))
    }
}

/// Translates `chars[*i..]` into `out`, up to the `}` closing a group when
/// `in_group` (which is consumed).
fn translate(chars: &[char], i: &mut usize, out: &mut String, in_group: bool) {
    while *i < chars.len() {
        let c = chars[*i];
        *i += 1;
        match c {
            '*' if chars.get(*i) == Some(&'*') => {
                while chars.get(*i) == Some(&'*') {
                    *i += 1;
                }
                if matches!(chars.get(*i), Some('/' | '\\')) {
                    *i += 1;
                    // Any number of whole segments, none included.
                    out.push_str("(?:[^/]*/)*");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '/' | '\\' => out.push('/'),
            '{' if closes(chars, *i, '{', '}') => {
                out.push_str("(?:");
                translate(chars, i, out, true);
                out.push(')');
            }
            '}' if in_group => return,
            ',' if in_group => out.push('|'),
            '[' if closes(chars, *i, '[', ']') => {
                out.push('[');
                if matches!(chars.get(*i), Some('!' | '^')) {
                    out.push('^');
                    *i += 1;
                }
                while chars[*i] != ']' {
                    let c = chars[*i];
                    if c == '-' {
                        out.push('-');
                    } else {
                        out.push_str(&regex::escape(&c.to_string()));
                    }
                    *i += 1;
                }
                *i += 1;
                out.push(']');
            }
            other => out.push_str(&regex::escape(&other.to_string())),
        }
    }
}

/// Whether the group opened just before `from` is closed.
fn closes(chars: &[char], from: usize, open: char, close: char) -> bool {
    let mut depth = 1;
    for &c in &chars[from..] {
        if c == open && open != '[' {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, path: &str) -> bool {
        Glob::new(pattern).unwrap().matches(path)
    }

    #[test]
    fn stars_stay_within_a_segment_unless_doubled() {
        assert!(matches("*.d.ts", "index.d.ts"));
        assert!(!matches("*.ts", "src/index.ts"));
        assert!(matches("**/.git/config", "/home/me/repo/.git/config"));
        assert!(matches("**/.git/config", ".git/config"));
        assert!(!matches("**/.git/config", "/home/me/repo/.git/config.bak"));
        assert!(matches("src/**", "src/a/b.rs"));
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "a/c"));
    }

    #[test]
    fn groups_classes_and_case() {
        assert!(matches("{.babelrc,.babelrc.json}", ".babelrc.json"));
        assert!(matches("[Dd]ockerfile.*", "dockerfile.dev"));
        assert!(matches("file[!0-9]", "filex"));
        assert!(!matches("file[!0-9]", "file1"));
        assert!(matches("*.MD", "readme.md"));
        assert!(matches(
            "**/.config/git/config",
            "C:\\Users\\me\\.config\\git\\config"
        ));
        assert!(matches("a{b", "a{b"), "an unclosed group is literal");
        assert!(matches("x.(y)+", "x.(y)+"), "regex syntax is literal");
    }
}
