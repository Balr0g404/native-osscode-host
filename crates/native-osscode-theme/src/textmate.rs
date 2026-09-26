//! TextMate token theming: which style a scope gets. A port of
//! vscode-textmate's `theme.ts` (the trie, specificity and parent-scope
//! rules), tested with its own test cases.

use crate::color::{is_valid_hex, Color};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

/// Rules are untrusted input, and each dot of a scope is a level of the
/// trie: a scope with more segments than this is ignored (real scopes have
/// about ten).
pub const MAX_SCOPE_SEGMENTS: usize = 64;

/// Scope selectors kept from a theme (one rule can list several); later
/// ones are ignored. Large real themes have a few thousand.
pub const MAX_SELECTORS: usize = 50_000;

/// JavaScript's `trim()`, which also strips a byte order mark.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// Italic, bold, underline, strikethrough — a set of flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct FontStyle(u8);

impl FontStyle {
    pub const NONE: FontStyle = FontStyle(0);
    pub const ITALIC: FontStyle = FontStyle(1);
    pub const BOLD: FontStyle = FontStyle(2);
    pub const UNDERLINE: FontStyle = FontStyle(4);
    pub const STRIKETHROUGH: FontStyle = FontStyle(8);

    pub fn contains(self, other: FontStyle) -> bool {
        self.0 & other.0 == other.0
    }

    fn with(self, other: FontStyle) -> FontStyle {
        FontStyle(self.0 | other.0)
    }

    /// vscode-textmate's parsing of a `fontStyle` setting: space-separated
    /// words, unknown ones ignored, `""` meaning explicitly none.
    pub fn parse(text: &str) -> FontStyle {
        text.split(' ')
            .fold(FontStyle::NONE, |style, word| match word {
                "italic" => style.with(FontStyle::ITALIC),
                "bold" => style.with(FontStyle::BOLD),
                "underline" => style.with(FontStyle::UNDERLINE),
                "strikethrough" => style.with(FontStyle::STRIKETHROUGH),
                _ => style,
            })
    }
}

/// vscode-textmate's `fontStyleToString`.
pub fn font_style_string(style: Option<FontStyle>) -> String {
    let Some(style) = style else {
        return "not set".into();
    };
    if style == FontStyle::NONE {
        return "none".into();
    }
    [
        (FontStyle::ITALIC, "italic"),
        (FontStyle::BOLD, "bold"),
        (FontStyle::UNDERLINE, "underline"),
        (FontStyle::STRIKETHROUGH, "strikethrough"),
    ]
    .iter()
    .filter(|(flag, _)| style.contains(*flag))
    .map(|(_, name)| *name)
    .collect::<Vec<_>>()
    .join(" ")
}

/// What a scope resolves to; `None` means the theme does not set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub font_style: Option<FontStyle>,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
}

/// One scope selector of a rule (`source.css selector bar` →
/// scope `bar`, parents `[selector, source.css]`).
#[derive(Debug, Clone)]
struct ParsedRule {
    scope: String,
    parents: Option<Vec<String>>,
    index: usize,
    style: Style,
}

/// vscode-textmate's `parseTheme`, and how many selectors were ignored
/// ([`MAX_SCOPE_SEGMENTS`], [`MAX_SELECTORS`]).
fn parse_rules(rules: &[Value]) -> (Vec<ParsedRule>, usize) {
    let mut parsed = Vec::new();
    let mut ignored = 0;
    for (index, entry) in rules.iter().enumerate() {
        let Some(settings) = entry.get("settings").filter(|settings| !settings.is_null()) else {
            continue;
        };
        let scopes: Vec<String> = match entry.get("scope") {
            Some(Value::String(scope)) => scope
                .trim_start_matches(',')
                .trim_end_matches(',')
                .split(',')
                .map(str::to_string)
                .collect(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => vec![String::new()],
        };
        let color = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_str)
                .filter(|hex| is_valid_hex(hex))
                .and_then(Color::from_hex)
        };
        let style = Style {
            font_style: settings
                .get("fontStyle")
                .and_then(Value::as_str)
                .map(FontStyle::parse),
            foreground: color("foreground"),
            background: color("background"),
        };
        for scope in scopes {
            let segments: Vec<&str> = js_trim(&scope).split(' ').collect();
            let (last, parents) = segments.split_last().expect("split yields one segment");
            let too_deep = segments
                .iter()
                .any(|segment| segment.split('.').count() > MAX_SCOPE_SEGMENTS);
            if too_deep || parsed.len() >= MAX_SELECTORS {
                ignored += 1;
                continue;
            }
            let parents = (!parents.is_empty())
                .then(|| parents.iter().rev().map(|p| p.to_string()).collect());
            parsed.push(ParsedRule {
                scope: last.to_string(),
                parents,
                index,
                style,
            });
        }
    }
    (parsed, ignored)
}

/// vscode-textmate's `strArrCmp`: `None` first, then shorter first, then
/// element by element.
fn compare_parents(a: &Option<Vec<String>>, b: &Option<Vec<String>>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(a), Some(b)) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
    }
}

#[derive(Debug, Clone)]
struct TrieRule {
    depth: usize,
    parents: Arc<[String]>,
    style: Style,
}

impl TrieRule {
    fn accept_overwrite(&mut self, depth: usize, style: Style) {
        self.depth = self.depth.max(depth);
        if style.font_style.is_some() {
            self.style.font_style = style.font_style;
        }
        if style.foreground.is_some() {
            self.style.foreground = style.foreground;
        }
        if style.background.is_some() {
            self.style.background = style.background;
        }
    }

    /// vscode-textmate's `_cmpBySpecificity`: deeper scopes first, then
    /// longer parent scopes, then more parent scopes.
    fn specificity(a: &TrieRule, b: &TrieRule) -> Ordering {
        if a.depth != b.depth {
            return b.depth.cmp(&a.depth);
        }
        let (mut i, mut j) = (0, 0);
        loop {
            if a.parents.get(i).map(String::as_str) == Some(">") {
                i += 1;
            }
            if b.parents.get(j).map(String::as_str) == Some(">") {
                j += 1;
            }
            if i >= a.parents.len() || j >= b.parents.len() {
                break;
            }
            // JavaScript string lengths: UTF-16 units.
            let length = |parent: &str| parent.encode_utf16().count();
            let longer = length(&b.parents[j]).cmp(&length(&a.parents[i]));
            if longer != Ordering::Equal {
                return longer;
            }
            i += 1;
            j += 1;
        }
        b.parents.len().cmp(&a.parents.len())
    }
}

#[derive(Debug, Clone)]
struct TrieNode {
    main: TrieRule,
    /// Shared with the node's children until one of them adds a rule:
    /// every child starts from a copy, and a theme may nest scopes deeply.
    with_parents: Arc<Vec<TrieRule>>,
    /// Position of each `with_parents` rule by its parent scopes, where
    /// vscode-textmate searches the list (quadratic on large themes).
    by_parents: Arc<HashMap<Arc<[String]>, usize>>,
    children: HashMap<String, TrieNode>,
}

fn split_head(scope: &str) -> (&str, &str) {
    scope.split_once('.').unwrap_or((scope, ""))
}

impl TrieNode {
    /// vscode-textmate's recursive `insert`, as a loop.
    fn insert(&mut self, scope: &str, parents: Option<&[String]>, style: Style) {
        let mut node = self;
        let mut depth = 0;
        let mut rest = scope;
        while !rest.is_empty() {
            let (head, tail) = split_head(rest);
            if !node.children.contains_key(head) {
                // A new child starts from what applies here now.
                let child = TrieNode {
                    main: node.main.clone(),
                    with_parents: node.with_parents.clone(),
                    by_parents: node.by_parents.clone(),
                    children: HashMap::new(),
                };
                node.children.insert(head.to_string(), child);
            }
            node = node.children.get_mut(head).expect("inserted above");
            depth += 1;
            rest = tail;
        }
        node.insert_here(depth, parents, style);
    }

    fn insert_here(&mut self, depth: usize, parents: Option<&[String]>, style: Style) {
        let Some(parents) = parents else {
            self.main.accept_overwrite(depth, style);
            return;
        };
        let with_parents = Arc::make_mut(&mut self.with_parents);
        if let Some(&position) = self.by_parents.get(parents) {
            with_parents[position].accept_overwrite(depth, style);
            return;
        }
        let inherited = Style {
            font_style: style.font_style.or(self.main.style.font_style),
            foreground: style.foreground.or(self.main.style.foreground),
            background: style.background.or(self.main.style.background),
        };
        let parents: Arc<[String]> = parents.into();
        Arc::make_mut(&mut self.by_parents).insert(parents.clone(), with_parents.len());
        with_parents.push(TrieRule {
            depth,
            parents,
            style: inherited,
        });
    }

    /// vscode-textmate's recursive `match`, as a loop.
    fn matching(&self, scope: &str) -> Vec<&TrieRule> {
        let mut node = self;
        let mut rest = scope;
        while !rest.is_empty() {
            let (head, tail) = split_head(rest);
            match node.children.get(head) {
                Some(child) => node = child,
                None => break,
            }
            rest = tail;
        }
        let mut rules: Vec<&TrieRule> = node
            .with_parents
            .iter()
            .chain(std::iter::once(&node.main))
            .collect();
        rules.sort_by(|a, b| TrieRule::specificity(a, b));
        rules
    }
}

/// `scope` or one of its dot-descendants (`a.b` matches `a.b` and `a.b.c`).
fn matches_scope(scope: &str, pattern: &str) -> bool {
    scope == pattern
        || (scope.starts_with(pattern) && scope.as_bytes().get(pattern.len()) == Some(&b'.'))
}

/// vscode-textmate's `_scopePathMatchesParentScopes`; `ancestors` is the
/// scope path above the token, outermost first.
fn ancestors_match(ancestors: &[&str], parents: &[String]) -> bool {
    let mut cursor = ancestors.len();
    let mut index = 0;
    while index < parents.len() {
        let mut pattern = parents[index].as_str();
        let mut must_match = false;
        if pattern == ">" {
            if index == parents.len() - 1 {
                return false;
            }
            index += 1;
            pattern = &parents[index];
            must_match = true;
        }
        loop {
            if cursor == 0 {
                return false;
            }
            if matches_scope(ancestors[cursor - 1], pattern) {
                break;
            }
            if must_match {
                return false;
            }
            cursor -= 1;
        }
        cursor -= 1;
        index += 1;
    }
    true
}

/// A TextMate token theme (`tokenColors`), resolved as vscode-textmate does.
/// Its defaults are the leading rules without a scope; VS Code puts one
/// there itself (see `ColorTheme::load`).
#[derive(Debug, Clone)]
pub struct TokenTheme {
    root: TrieNode,
    defaults: Style,
    ignored: usize,
}

impl TokenTheme {
    /// Builds a theme from `tokenColors`-style rules.
    pub fn from_rules(rules: &[Value]) -> Self {
        let (mut parsed, ignored) = parse_rules(rules);
        parsed.sort_by(|a, b| {
            a.scope
                .cmp(&b.scope)
                .then_with(|| compare_parents(&a.parents, &b.parents))
                .then_with(|| a.index.cmp(&b.index))
        });
        let mut defaults = Style {
            font_style: Some(FontStyle::NONE),
            foreground: Color::from_hex("#000000"),
            background: Color::from_hex("#ffffff"),
        };
        let first_real = parsed
            .iter()
            .take_while(|rule| rule.scope.is_empty())
            .count();
        for rule in &parsed[..first_real] {
            defaults.font_style = rule.style.font_style.or(defaults.font_style);
            defaults.foreground = rule.style.foreground.or(defaults.foreground);
            defaults.background = rule.style.background.or(defaults.background);
        }
        let mut root = TrieNode {
            main: TrieRule {
                depth: 0,
                parents: Arc::from([]),
                style: Style::default(),
            },
            with_parents: Arc::default(),
            by_parents: Arc::default(),
            children: HashMap::new(),
        };
        for rule in &parsed[first_real..] {
            root.insert(&rule.scope, rule.parents.as_deref(), rule.style);
        }
        Self {
            root,
            defaults,
            ignored,
        }
    }

    /// The rule that styles the innermost scope of `path` (outermost
    /// first), as vscode-textmate matches it; parts the rule leaves unset
    /// are `None`. (A tokenizer then takes them from the enclosing scopes,
    /// and from [`TokenTheme::defaults`] at the top.)
    pub fn matching(&self, path: &[&str]) -> Style {
        let Some((scope, ancestors)) = path.split_last() else {
            return self.defaults;
        };
        self.root
            .matching(scope)
            .into_iter()
            .find(|rule| ancestors_match(ancestors, &rule.parents))
            .map(|rule| rule.style)
            .unwrap_or_default()
    }

    /// Foreground, background and font style of unscoped text.
    pub fn defaults(&self) -> Style {
        self.defaults
    }

    /// Selectors ignored for being too deep or too many
    /// ([`MAX_SCOPE_SEGMENTS`], [`MAX_SELECTORS`]).
    pub fn ignored_selectors(&self) -> usize {
        self.ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn theme(rules: serde_json::Value) -> TokenTheme {
        TokenTheme::from_rules(&serde_json::from_value::<Vec<serde_json::Value>>(rules).unwrap())
    }

    fn foreground(theme: &TokenTheme, path: &[&str]) -> Option<String> {
        theme
            .matching(path)
            .foreground
            .map(|color| color.to_string())
    }

    #[test]
    fn deeper_matches_win() {
        let theme = theme(json!([
            { "settings": { "foreground": "#100000", "background": "#200000" } },
            { "scope": "punctuation.definition.string.begin.html", "settings": { "foreground": "#300000" } },
            { "scope": "meta.tag punctuation.definition.string", "settings": { "foreground": "#400000" } },
        ]));
        assert_eq!(
            foreground(&theme, &["punctuation.definition.string.begin.html"]).as_deref(),
            Some("#300000")
        );
    }

    #[test]
    fn parent_matches_win_1() {
        let theme = theme(json!([
            { "settings": { "foreground": "#100000", "background": "#200000" } },
            { "scope": "c a", "settings": { "foreground": "#300000" } },
            { "scope": "d a.b", "settings": { "foreground": "#400000" } },
            { "scope": "a", "settings": { "foreground": "#500000" } },
        ]));
        assert_eq!(
            foreground(&theme, &["d", "a.b"]).as_deref(),
            Some("#400000")
        );
    }

    #[test]
    fn parent_matches_win_2() {
        let theme = theme(json!([
            { "settings": { "foreground": "#100000", "background": "#200000" } },
            { "scope": "meta.tag entity", "settings": { "foreground": "#300000" } },
            { "scope": "meta.selector.css entity.name.tag", "settings": { "foreground": "#400000" } },
            { "scope": "entity", "settings": { "foreground": "#500000" } },
        ]));
        assert_eq!(
            foreground(
                &theme,
                &[
                    "text.html.cshtml",
                    "meta.tag.structure.any.html",
                    "entity.name.tag.structure.any.html"
                ]
            )
            .as_deref(),
            Some("#300000")
        );
    }

    #[test]
    fn vscode_issue_23460() {
        let theme = theme(json!([
            { "settings": { "foreground": "#aec2e0", "background": "#14191f" } },
            { "name": "JSON String", "scope": "meta.structure.dictionary.json string.quoted.double.json", "settings": { "foreground": "#FF410D" } },
            { "scope": "meta.structure.dictionary.json string.quoted.double.json", "settings": { "foreground": "#ffffff" } },
            { "scope": "meta.structure.dictionary.value.json string.quoted.double.json", "settings": { "foreground": "#FF410D" } },
        ]));
        let path = [
            "source.json",
            "meta.structure.dictionary.json",
            "meta.structure.dictionary.value.json",
            "string.quoted.double.json",
        ];
        assert_eq!(foreground(&theme, &path).as_deref(), Some("#ff410d"));
    }

    /// vscode-textmate's "Theme matching can match" suite: (path, expected
    /// foreground, background, font style as `fontStyleToString` prints it).
    #[test]
    fn matches_like_vscode_textmate() {
        let theme = theme(json!([
            { "settings": { "foreground": "#F8F8F2", "background": "#272822" } },
            { "scope": "source, something", "settings": { "background": "#100000" } },
            { "scope": ["bar", "baz"], "settings": { "background": "#200000" } },
            { "scope": "source.css selector bar", "settings": { "fontStyle": "bold" } },
            { "scope": "constant", "settings": { "fontStyle": "italic", "foreground": "#300000" } },
            { "scope": "constant.numeric", "settings": { "foreground": "#400000" } },
            { "scope": "constant.numeric.hex", "settings": { "fontStyle": "bold" } },
            { "scope": "constant.numeric.oct", "settings": { "fontStyle": "bold italic underline" } },
            { "scope": "constant.numeric.dec", "settings": { "fontStyle": "", "foreground": "#500000" } },
            { "scope": "storage.object.bar", "settings": { "fontStyle": "", "foreground": "#600000" } },
        ]));
        // (scope path, foreground, background, font style)
        type Case<'a> = (&'a [&'a str], Option<&'a str>, Option<&'a str>, &'a str);
        let cases: &[Case] = &[
            (&["source"], None, Some("#100000"), "not set"),
            (&["source.ts"], None, Some("#100000"), "not set"),
            (&["source.tss"], None, Some("#100000"), "not set"),
            (&["something"], None, Some("#100000"), "not set"),
            (&["something.ts"], None, Some("#100000"), "not set"),
            (&["something.tss"], None, Some("#100000"), "not set"),
            (&["baz"], None, Some("#200000"), "not set"),
            (&["baz.ts"], None, Some("#200000"), "not set"),
            (&["baz.tss"], None, Some("#200000"), "not set"),
            (&["constant"], Some("#300000"), None, "italic"),
            (&["constant.string"], Some("#300000"), None, "italic"),
            (&["constant.hex"], Some("#300000"), None, "italic"),
            (&["constant.numeric"], Some("#400000"), None, "italic"),
            (&["constant.numeric.baz"], Some("#400000"), None, "italic"),
            (&["constant.numeric.hex"], Some("#400000"), None, "bold"),
            (&["constant.numeric.hex.baz"], Some("#400000"), None, "bold"),
            (
                &["constant.numeric.oct"],
                Some("#400000"),
                None,
                "italic bold underline",
            ),
            (
                &["constant.numeric.oct.baz"],
                Some("#400000"),
                None,
                "italic bold underline",
            ),
            (&["constant.numeric.dec"], Some("#500000"), None, "none"),
            (&["constant.numeric.dec.baz"], Some("#500000"), None, "none"),
            (&["storage.object.bar"], Some("#600000"), None, "none"),
            (&["storage.object.bar.baz"], Some("#600000"), None, "none"),
            (&["storage.object.bart"], None, None, "not set"),
            (&["storage.object"], None, None, "not set"),
            (&["storage"], None, None, "not set"),
            (&[""], None, None, "not set"),
            (&["bazz"], None, None, "not set"),
            (&["asdfg"], None, None, "not set"),
            (&["bar"], None, Some("#200000"), "not set"),
            (
                &["source.css", "selector", "bar"],
                None,
                Some("#200000"),
                "bold",
            ),
        ];
        for (path, foreground, background, font_style) in cases {
            let style = theme.matching(path);
            assert_eq!(
                style.foreground.map(|c| c.to_string()).as_deref(),
                *foreground,
                "{path:?}"
            );
            assert_eq!(
                style.background.map(|c| c.to_string()).as_deref(),
                *background,
                "{path:?}"
            );
            assert_eq!(font_style_string(style.font_style), *font_style, "{path:?}");
        }
    }

    #[test]
    fn global_settings_are_the_defaults() {
        let theme = theme(json!([
            { "settings": { "foreground": "#F8F8F2", "background": "#272822", "fontStyle": "italic" } },
        ]));
        assert_eq!(
            theme
                .defaults()
                .foreground
                .map(|c| c.to_string())
                .as_deref(),
            Some("#f8f8f2")
        );
        assert_eq!(
            theme
                .defaults()
                .background
                .map(|c| c.to_string())
                .as_deref(),
            Some("#272822")
        );
    }

    #[test]
    fn invalid_colors_and_bad_entries_are_ignored() {
        let theme = theme(json!([
            { "scope": "a", "settings": { "foreground": "#zz0000", "background": "red" } },
            { "scope": "b" },
            "not a rule",
            { "scope": ",c,", "settings": { "foreground": "#123456" } },
        ]));
        assert_eq!(theme.matching(&["a"]).foreground, None);
        assert_eq!(foreground(&theme, &["c"]).as_deref(), Some("#123456"));
    }

    #[test]
    fn child_combinator_requires_the_direct_parent() {
        let theme = theme(json!([
            { "scope": "a > b", "settings": { "foreground": "#100000" } },
        ]));
        assert_eq!(foreground(&theme, &["a", "b"]).as_deref(), Some("#100000"));
        assert_eq!(foreground(&theme, &["a", "x", "b"]), None);
    }

    #[test]
    fn rule_with_child_combinator() {
        let theme = theme(json!([
            { "settings": { "foreground": "#100000" } },
            { "scope": "b a", "settings": { "foreground": "#200000" } },
            { "scope": "b > a", "settings": { "foreground": "#300000" } },
            { "scope": "c > b > a", "settings": { "foreground": "#400000" } },
            { "scope": "a", "settings": { "foreground": "#500000" } },
        ]));
        assert_eq!(foreground(&theme, &["b", "a"]).as_deref(), Some("#300000"));
        assert_eq!(
            foreground(&theme, &["b", "c", "a"]).as_deref(),
            Some("#200000")
        );
        assert_eq!(
            foreground(&theme, &["c", "b", "a"]).as_deref(),
            Some("#400000")
        );
        assert_eq!(
            foreground(&theme, &["c", "b", "d", "a"]).as_deref(),
            Some("#200000")
        );
    }

    #[test]
    fn deeper_scopes_have_higher_specificity_issue_233() {
        let theme = theme(json!([
            { "settings": { "foreground": "#100000" } },
            { "scope": "y.z a.b", "settings": { "foreground": "#200000" } },
            { "scope": "x y a.b", "settings": { "foreground": "#300000" } },
        ]));
        assert_eq!(foreground(&theme, &["x", "a.b"]), None);
        assert_eq!(foreground(&theme, &["y", "a.b"]), None);
        assert_eq!(foreground(&theme, &["y.z", "a"]), None);
        assert_eq!(
            foreground(&theme, &["x", "y", "a.b"]).as_deref(),
            Some("#300000")
        );
        assert_eq!(
            foreground(&theme, &["x", "y.z", "a.b"]).as_deref(),
            Some("#200000")
        );
    }

    #[test]
    fn a_leading_byte_order_mark_is_trimmed_like_javascript() {
        let theme = theme(json!([
            { "scope": "\u{feff}comment", "settings": { "foreground": "#100000" } },
        ]));
        assert_eq!(foreground(&theme, &["comment"]).as_deref(), Some("#100000"));
    }

    /// Runs `f` on a thread with a small stack, so recursion over input
    /// size shows up as a crash rather than depending on the test thread.
    fn with_small_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn overly_deep_scopes_are_ignored_without_recursing() {
        with_small_stack(|| {
            let deep = vec!["a"; 100_000].join(".");
            let allowed = vec!["a"; MAX_SCOPE_SEGMENTS].join(".");
            let theme = theme(json!([
                { "scope": deep, "settings": { "foreground": "#100000" } },
                { "scope": format!("x {deep}"), "settings": { "foreground": "#100000" } },
                { "scope": allowed, "settings": { "foreground": "#200000" } },
            ]));
            assert_eq!(theme.ignored_selectors(), 2);
            // Matching a deep scope path walks the trie without recursion.
            assert_eq!(foreground(&theme, &[&deep]).as_deref(), Some("#200000"));
        });
    }

    #[test]
    fn selectors_beyond_the_limit_are_ignored() {
        let scopes: Vec<String> = (0..MAX_SELECTORS + 10).map(|i| format!("s{i}")).collect();
        let theme =
            theme(json!([{ "scope": scopes.join(","), "settings": { "foreground": "#100000" } }]));
        assert_eq!(theme.ignored_selectors(), 10);
        assert_eq!(foreground(&theme, &["s0"]).as_deref(), Some("#100000"));
        assert_eq!(foreground(&theme, &[&format!("s{MAX_SELECTORS}")]), None);
    }

    #[test]
    fn parent_rules_are_shared_down_deep_scopes() {
        // Every trie node below `a` starts from `a`'s 20,000 parent rules;
        // copying them per node would take gigabytes.
        let parents: Vec<String> = (0..20_000).map(|i| format!("p{i} a")).collect();
        let deep = vec!["a"; MAX_SCOPE_SEGMENTS].join(".");
        let mut rules =
            vec![json!({ "scope": parents.join(","), "settings": { "foreground": "#100000" } })];
        for depth in 2..=MAX_SCOPE_SEGMENTS {
            let scope = vec!["a"; depth].join(".");
            rules.push(json!({ "scope": scope, "settings": { "fontStyle": "bold" } }));
        }
        let theme = TokenTheme::from_rules(&rules);
        assert_eq!(
            foreground(&theme, &["p19999", "a"]).as_deref(),
            Some("#100000")
        );
        // Deeper, the plain rule is more specific than the inherited ones.
        let style = theme.matching(&["p19999", &deep]);
        assert_eq!(style.font_style, Some(FontStyle::BOLD));
        assert_eq!(style.foreground, None);
    }
}
