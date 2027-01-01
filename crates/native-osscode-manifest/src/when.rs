//! `when` clauses: the conditions of menu items, commands and views, parsed
//! and evaluated as VS Code does (`contextkey.ts` and `scanner.ts` in
//! src/vs/platform/contextkey/common).

use fancy_regex::Regex;
use serde_json::Value;
use std::iter::Peekable;
use std::str::Chars;

/// Parentheses within parentheses; more is refused.
const MAX_DEPTH: usize = 64;
/// Steps a regular expression may go back before it is taken not to match.
const BACKTRACK_LIMIT: usize = 100_000;

/// A parsed condition.
#[derive(Debug, Clone)]
pub struct When(Expr);

#[derive(Debug, Clone)]
enum Expr {
    Constant(bool),
    Has(String),
    Not(Box<Expr>),
    Equals(String, String),
    In(String, String),
    Compare(String, Comparison, f64),
    Matches(String, Box<Regex>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Comparison {
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    Quoted(String),
    /// The pattern and its flags.
    Regex(String, String),
    Open,
    Close,
    Not,
    Equal,
    NotEqual,
    Matches,
    Compare(Comparison),
    And,
    Or,
}

impl When {
    /// `None` when VS Code cannot read it either. An item with such a
    /// condition is then shown, as if it had none.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parser = Parser {
            tokens: tokens(text)?.into_iter().peekable(),
            depth: 0,
        };
        let expr = parser.or()?;
        parser.tokens.next().is_none().then_some(Self(expr))
    }

    /// Whether it holds, `context` giving the value of each key. The keys
    /// that say which system this is (`isLinux`...) need not be given.
    pub fn holds(&self, context: &dyn Fn(&str) -> Option<Value>) -> bool {
        self.0.holds(&|key| constant(key).or_else(|| context(key)))
    }
}

fn constant(key: &str) -> Option<Value> {
    Some(Value::Bool(match key {
        "isLinux" => cfg!(target_os = "linux"),
        "isMac" | "isMacNative" => cfg!(target_os = "macos"),
        "isWindows" => cfg!(windows),
        "isWeb" | "isChromeOS" | "isEdge" | "isFirefox" | "isChrome" | "isSafari" => false,
        _ => return None,
    }))
}

impl Expr {
    fn holds(&self, context: &dyn Fn(&str) -> Option<Value>) -> bool {
        match self {
            Expr::Constant(value) => *value,
            Expr::Has(key) => truthy(context(key).as_ref()),
            Expr::Not(expr) => !expr.holds(context),
            Expr::Equals(key, text) => {
                context(key).is_some_and(|value| loosely_equal(&value, text))
            }
            Expr::In(key, list) => match (context(list), context(key)) {
                (Some(Value::Array(items)), Some(item)) => items.contains(&item),
                (Some(Value::Object(map)), Some(Value::String(item))) => map.contains_key(&item),
                _ => false,
            },
            Expr::Compare(key, comparison, limit) => {
                let Some(value) = context(key).as_ref().and_then(leading_number) else {
                    return false;
                };
                match comparison {
                    Comparison::Less => value < *limit,
                    Comparison::LessOrEqual => value <= *limit,
                    Comparison::Greater => value > *limit,
                    Comparison::GreaterOrEqual => value >= *limit,
                }
            }
            // A key that is not set is the text `undefined`, as in JavaScript.
            Expr::Matches(key, regex) => {
                let text = context(key).map_or_else(|| "undefined".to_string(), |v| js_text(&v));
                regex.is_match(&text).unwrap_or(false)
            }
            Expr::And(all) => all.iter().all(|expr| expr.holds(context)),
            Expr::Or(any) => any.iter().any(|expr| expr.holds(context)),
        }
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `String(value)`.
fn js_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        // `[1, null].toString()` is `1,`.
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                item => js_text(item),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if number.is_f64() => float.to_string(),
            _ => number.to_string(),
        },
        Value::Null | Value::Bool(_) => value.to_string(),
    }
}

/// `value == text`, with JavaScript's conversions.
fn loosely_equal(value: &Value, text: &str) -> bool {
    let number = || match text.trim() {
        "" => Some(0.0),
        text if text.contains(|c: char| c.is_ascii_digit()) => text.parse::<f64>().ok(),
        _ => None,
    };
    match value {
        Value::Null => false,
        Value::Bool(value) => number() == Some(f64::from(u8::from(*value))),
        Value::Number(value) => value.as_f64().is_some() && number() == value.as_f64(),
        value => js_text(value) == text,
    }
}

/// `parseFloat(value)`: the number a text starts with.
fn leading_number(value: &Value) -> Option<f64> {
    let text = match value {
        Value::Number(number) => return number.as_f64(),
        Value::Bool(_) | Value::Null => return None,
        value => js_text(value),
    };
    let text = text.trim_start();
    let end = text
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))
        .map(|(at, _)| at + 1)
        .last()?;
    (1..=end).rev().find_map(|end| text[..end].parse().ok())
}

/// What a word without quotes may hold, in `scanner.ts`.
fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_<>-./\\:*?+[]^,#@;\"%$".contains(c) || c.is_alphabetic()
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut rest = text.chars().peekable();
    let next_is = |rest: &mut Peekable<Chars>, c: char| rest.next_if_eq(&c).is_some();
    while let Some(c) = rest.next() {
        tokens.push(match c {
            '(' => Token::Open,
            ')' => Token::Close,
            '!' if next_is(&mut rest, '=') => {
                next_is(&mut rest, '=');
                Token::NotEqual
            }
            '!' => Token::Not,
            '=' if next_is(&mut rest, '~') => Token::Matches,
            '=' if next_is(&mut rest, '=') => {
                next_is(&mut rest, '=');
                Token::Equal
            }
            '<' if next_is(&mut rest, '=') => Token::Compare(Comparison::LessOrEqual),
            '<' => Token::Compare(Comparison::Less),
            '>' if next_is(&mut rest, '=') => Token::Compare(Comparison::GreaterOrEqual),
            '>' => Token::Compare(Comparison::Greater),
            '&' if next_is(&mut rest, '&') => Token::And,
            '|' if next_is(&mut rest, '|') => Token::Or,
            '=' | '&' | '|' => return None,
            '\'' => {
                let mut quoted = String::new();
                loop {
                    match rest.next()? {
                        '\'' => break Token::Quoted(quoted),
                        c => quoted.push(c),
                    }
                }
            }
            '/' => regex_token(&mut rest)?,
            c if in_word(c) => {
                let mut word = String::from(c);
                while let Some(c) = rest.next_if(|c| in_word(*c)) {
                    word.push(c);
                }
                Token::Text(word)
            }
            _ => continue,
        });
    }
    Some(tokens)
}

/// What follows the first `/`, up to the one that is neither escaped nor in a
/// class, and the flags.
fn regex_token(rest: &mut Peekable<Chars>) -> Option<Token> {
    let (mut pattern, mut in_class) = (String::new(), false);
    loop {
        let c = rest.next()?;
        match c {
            '\\' => {
                let escaped = rest.next()?;
                // `\/` is how JavaScript writes a slash.
                if escaped != '/' {
                    pattern.push('\\');
                }
                pattern.push(escaped);
                continue;
            }
            '/' if !in_class => break,
            '[' => {
                // A `[` in a class is a plain one in JavaScript only.
                if in_class {
                    pattern.push('\\');
                }
                in_class = true;
            }
            ']' => in_class = false,
            _ => {}
        }
        pattern.push(c);
    }
    let mut flags = String::new();
    while let Some(flag) = rest.next_if(|c| "igsmyu".contains(*c)) {
        flags.push(flag);
    }
    Some(Token::Regex(pattern, flags))
}

struct Parser {
    tokens: Peekable<std::vec::IntoIter<Token>>,
    depth: usize,
}

impl Parser {
    fn or(&mut self) -> Option<Expr> {
        let mut any = vec![self.and()?];
        while self.tokens.next_if_eq(&Token::Or).is_some() {
            any.push(self.and()?);
        }
        Some(one_or(any, Expr::Or))
    }

    fn and(&mut self) -> Option<Expr> {
        let mut all = vec![self.term()?];
        while self.tokens.next_if_eq(&Token::And).is_some() {
            all.push(self.term()?);
        }
        Some(one_or(all, Expr::And))
    }

    fn term(&mut self) -> Option<Expr> {
        if self.tokens.next_if_eq(&Token::Not).is_none() {
            return self.primary();
        }
        let negated = match self.tokens.next()? {
            Token::Open => self.parenthesized()?,
            Token::Text(key) => bare(key)?,
            _ => return None,
        };
        Some(Expr::Not(Box::new(negated)))
    }

    /// After the `(`.
    fn parenthesized(&mut self) -> Option<Expr> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let expr = self.or()?;
        self.depth -= 1;
        (self.tokens.next()? == Token::Close).then_some(expr)
    }

    fn primary(&mut self) -> Option<Expr> {
        let key = match self.tokens.next()? {
            Token::Open => return self.parenthesized(),
            Token::Text(key) if key != "true" && key != "false" => key,
            Token::Text(constant) => return bare(constant),
            _ => return None,
        };

        match self.tokens.peek() {
            Some(Token::Equal) => {
                self.tokens.next();
                Some(self.equals(key))
            }
            Some(Token::NotEqual) => {
                self.tokens.next();
                Some(Expr::Not(Box::new(self.equals(key))))
            }
            Some(Token::Compare(comparison)) => {
                let comparison = *comparison;
                self.tokens.next();
                // Compared with what is not a number, nothing is true.
                let limit = leading_number(&Value::String(self.value()));
                Some(limit.map_or(Expr::Constant(false), |limit| {
                    Expr::Compare(key, comparison, limit)
                }))
            }
            Some(Token::Matches) => {
                self.tokens.next();
                let Some(Token::Regex(pattern, flags)) = self.tokens.next() else {
                    return None;
                };
                Some(Expr::Matches(key, Box::new(regex(&pattern, &flags)?)))
            }
            Some(Token::Text(word)) if word == "in" => {
                self.tokens.next();
                Some(Expr::In(key, self.value()))
            }
            Some(Token::Text(word)) if word == "not" => {
                self.tokens.next();
                if self.tokens.next()? != Token::Text("in".into()) {
                    return None;
                }
                Some(Expr::Not(Box::new(Expr::In(key, self.value()))))
            }
            _ => Some(Expr::Has(key)),
        }
    }

    /// `key == `, then a value: `true` and `false` ask whether the key is
    /// set, unless they are quoted.
    fn equals(&mut self, key: String) -> Expr {
        let quoted = matches!(self.tokens.peek(), Some(Token::Quoted(_)));
        match self.value().as_str() {
            "true" if !quoted => Expr::Has(key),
            "false" if !quoted => Expr::Not(Box::new(Expr::Has(key))),
            value => Expr::Equals(key, value.to_string()),
        }
    }

    /// `foo ==` with nothing after it is accepted: the value is empty.
    fn value(&mut self) -> String {
        let value = self
            .tokens
            .next_if(|token| matches!(token, Token::Text(_) | Token::Quoted(_)));
        match value {
            Some(Token::Text(text) | Token::Quoted(text)) => text,
            _ => String::new(),
        }
    }
}

fn one_or(mut exprs: Vec<Expr>, many: fn(Vec<Expr>) -> Expr) -> Expr {
    if exprs.len() == 1 {
        exprs.remove(0)
    } else {
        many(exprs)
    }
}

fn bare(word: String) -> Option<Expr> {
    match word.as_str() {
        "true" => Some(Expr::Constant(true)),
        "false" => Some(Expr::Constant(false)),
        "in" | "not" => None,
        _ => Some(Expr::Has(word)),
    }
}

fn regex(pattern: &str, flags: &str) -> Option<Regex> {
    // `g`, `y` and `u` change nothing here.
    let flags: String = flags.chars().filter(|c| "ism".contains(*c)).collect();
    let pattern = if flags.is_empty() {
        pattern.to_string()
    } else {
        format!("(?{flags}){pattern}")
    };
    fancy_regex::RegexBuilder::new(&pattern)
        .backtrack_limit(BACKTRACK_LIMIT)
        .build()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn holds(when: &str) -> Option<bool> {
        let context = json!({
            "view": "bookmarks",
            "viewItem": "file+current",
            "on": true,
            "off": false,
            "zero": 0,
            "three": 3,
            "version": "3.5-beta",
            "empty": "",
            "list": ["a", 1],
            "map": { "a": false },
            "item": "a",
            "config.x.y": "b c",
        });
        When::parse(when).map(|parsed| parsed.holds(&|key| context.get(key).cloned()))
    }

    fn check(expected: bool, all: &[&str]) {
        for when in all {
            assert_eq!(holds(when), Some(expected), "{when}");
        }
    }

    #[test]
    fn conditions_hold_as_in_vs_code() {
        check(
            true,
            &[
                "on",
                "!off",
                "!missing",
                "!zero && !empty",
                "view == bookmarks",
                "view == 'bookmarks' && on",
                "view === bookmarks",
                "off || on && three",
                "!(off || missing)",
                "view != files",
                "missing != anything",
                "config.x.y == 'b c'",
                // `true` asks whether it is set; a quoted one is a text.
                "three == true",
                "off == false",
                "missing == false",
                "on != 'true'",
                // JavaScript's `==`.
                "three == 3",
                "three == '3.0'",
                "zero == ''",
                "empty ==",
                "three >= 3 && three < 4",
                "version > 3",
                "item in list",
                "three not in list",
                "item in map",
                "viewItem =~ /^file/",
                "viewItem =~ /FILE\\+/i",
                "viewItem =~ /^(?!folder)\\w+\\+(?=current)/",
                "viewItem =~ /[/+[]current$/",
                "missing =~ /undefined/",
                "true && !false",
            ],
        );
        check(
            false,
            &[
                "off",
                "missing",
                "!on",
                "view == files",
                "on == 'true'",
                "missing == ''",
                "three > abc",
                "missing < 3",
                "on > 0",
                "item in missing",
                "viewItem =~ /^current/",
                "viewItem =~ /a\\/b/",
                "isWeb",
            ],
        );
        check(true, &["isLinux || isMac || isWindows"]);
    }

    #[test]
    fn what_vs_code_cannot_read_is_not_a_condition() {
        for when in [
            "", "a &&", "a b", "a = b", "a & b", "(a", "a)", "!!a", "a not b", "a =~ 'b'",
            "a =~ /b", "a =~ /(/", "a == 'b",
        ] {
            assert!(When::parse(when).is_none(), "{when}");
        }
        let deep = format!("{}a{}", "(".repeat(100_000), ")".repeat(100_000));
        assert!(When::parse(&deep).is_none());
    }

    #[test]
    fn a_costly_expression_gives_up() {
        let when = When::parse("x =~ /^(a|aa)+(?!b)$/").unwrap();
        let text = json!("a".repeat(5000) + "c");
        assert!(!when.holds(&|_| Some(text.clone())));
    }
}
