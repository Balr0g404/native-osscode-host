//! `engines.vscode` compatibility, mirroring VS Code's own
//! `extensionValidator.ts` exactly (its test table is ported below), so an
//! extension is accepted or rejected here as it would be by VS Code.
//!
//! Syntax: `*`, or `[^|>=]MAJOR.MINOR.PATCH[-PRERELEASE]` where each part
//! may be `x`. A bare version is an exact match; `^` relaxes minor and patch
//! (only patch below 1.0.0); `>=` is a minimum. A pre-release of the form
//! `-YYYYMMDD[HH[MM]]` also requires the product to be built on or after
//! that UTC date.

use std::fmt;

/// UTC build date of a VS Code product, to the minute, ordered
/// chronologically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProductDate {
    year: u32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
}

fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl ProductDate {
    /// Parses the start of an ISO 8601 UTC timestamp: `YYYY-MM-DD`, or
    /// `YYYY-MM-DDTHH:MM` followed by anything (seconds, `Z`, ...).
    pub fn parse_iso(text: &str) -> Option<Self> {
        let field = |range: std::ops::Range<usize>| text.get(range).and_then(digits);
        if text.get(4..5)? != "-" || text.get(7..8)? != "-" {
            return None;
        }
        let (year, month, day) = (field(0..4)?, field(5..7)?, field(8..10)?);
        let (hour, minute) = if text.len() == 10 {
            (0, 0)
        } else {
            if text.get(10..11)? != "T" || text.get(13..14)? != ":" {
                return None;
            }
            (field(11..13)?, field(14..16)?)
        };
        let valid =
            (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60;
        valid.then_some(Self {
            year,
            month,
            day,
            hour,
            minute,
        })
    }

    /// `-YYYYMMDD`, `-YYYYMMDDHH` or `-YYYYMMDDHHMM` (VS Code's
    /// `NOT_BEFORE_REGEXP`); anything else is an ordinary pre-release.
    fn from_prerelease(prerelease: &str) -> Option<Self> {
        let stamp = prerelease.strip_prefix('-')?;
        if ![8, 10, 12].contains(&stamp.len()) {
            return None;
        }
        let field = |range: std::ops::Range<usize>| stamp.get(range).and_then(digits);
        Some(Self {
            year: field(0..4)?,
            month: field(4..6)?,
            day: field(6..8)?,
            hour: if stamp.len() >= 10 { field(8..10)? } else { 0 },
            minute: if stamp.len() == 12 { field(10..12)? } else { 0 },
        })
    }
}

/// A version or requirement after VS Code's `normalizeVersion`: each part's
/// base value and whether it must match exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Normalized {
    major: u64,
    major_must_equal: bool,
    minor: u64,
    minor_must_equal: bool,
    patch: u64,
    patch_must_equal: bool,
    is_minimum: bool,
    not_before: Option<ProductDate>,
}

/// VS Code's `parseVersion` followed by `normalizeVersion`.
fn normalize(text: &str) -> Option<Normalized> {
    let text = text.trim();
    if text == "*" {
        return Some(Normalized {
            major: 0,
            major_must_equal: false,
            minor: 0,
            minor_must_equal: false,
            patch: 0,
            patch_must_equal: false,
            is_minimum: false,
            not_before: None,
        });
    }
    let (has_caret, has_greater_equals, rest) = if let Some(rest) = text.strip_prefix('^') {
        (true, false, rest)
    } else if let Some(rest) = text.strip_prefix(">=") {
        (false, true, rest)
    } else {
        (false, false, text)
    };
    let mut parts = rest.splitn(3, '.');
    let (major, minor, patch_and_prerelease) = (parts.next()?, parts.next()?, parts.next()?);
    let (patch, prerelease) = match patch_and_prerelease.find('-') {
        Some(dash) => patch_and_prerelease.split_at(dash),
        None => (patch_and_prerelease, ""),
    };
    // `x` is a wildcard: base 0, need not match.
    let part = |text: &str| -> Option<(u64, bool)> {
        if text == "x" {
            Some((0, false))
        } else if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
            text.parse().ok().map(|value| (value, true))
        } else {
            None
        }
    };
    let (major, major_must_equal) = part(major)?;
    let (minor, mut minor_must_equal) = part(minor)?;
    let (patch, mut patch_must_equal) = part(patch)?;
    if has_caret {
        if major == 0 {
            patch_must_equal = false;
        } else {
            minor_must_equal = false;
            patch_must_equal = false;
        }
    }
    Some(Normalized {
        major,
        major_must_equal,
        minor,
        minor_must_equal,
        patch,
        patch_must_equal,
        is_minimum: has_greater_equals,
        not_before: ProductDate::from_prerelease(prerelease),
    })
}

/// VS Code's `isValidVersion`: does `version` (built on `date`, if known)
/// satisfy `desired`?
fn is_valid_version(version: &Normalized, date: Option<ProductDate>, desired: &Normalized) -> bool {
    let too_early = matches!(
        (date, desired.not_before),
        (Some(date), Some(not_before)) if date < not_before
    );
    let (major, minor, patch) = (version.major, version.minor, version.patch);

    if desired.is_minimum {
        if major != desired.major {
            return major > desired.major;
        }
        if minor != desired.minor {
            return minor > desired.minor;
        }
        return !too_early && patch >= desired.patch;
    }

    let mut desired = *desired;
    // Anything < 1.0.0 is compatible with >= 1.0.0, except exact matches.
    if major == 1
        && desired.major == 0
        && (!desired.major_must_equal || !desired.minor_must_equal || !desired.patch_must_equal)
    {
        desired.major = 1;
        desired.minor = 0;
        desired.patch = 0;
        desired.major_must_equal = true;
        desired.minor_must_equal = false;
        desired.patch_must_equal = false;
    }

    if major != desired.major {
        return major > desired.major && !desired.major_must_equal;
    }
    if minor != desired.minor {
        return minor > desired.minor && !desired.minor_must_equal;
    }
    if patch != desired.patch {
        return patch > desired.patch && !desired.patch_must_equal;
    }
    !too_early
}

/// A VS Code product an extension is checked against: its version and,
/// when known, its build date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductVersion {
    version: Normalized,
    date: Option<ProductDate>,
}

impl ProductVersion {
    /// `MAJOR.MINOR.PATCH[-PRERELEASE]`, e.g. `1.90.0` or `1.91.0-insider`.
    pub fn parse(version: &str) -> Option<Self> {
        Some(Self {
            version: normalize(version)?,
            date: None,
        })
    }

    pub fn with_date(mut self, date: ProductDate) -> Self {
        self.date = Some(date);
        self
    }
}

/// Why an extension's `engines.vscode` rules it out, with VS Code's
/// reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMismatch {
    /// Not in the syntax VS Code understands (e.g. `1.60`, `~1.60.0`).
    InvalidSyntax,
    /// Too loose to promise API compatibility: from 1.0.0 the major version
    /// must be given; below it, major and minor (e.g. `*`, `x.x.x`).
    NotSpecificEnough,
    /// Well-formed but not satisfied by the product.
    Incompatible,
}

impl fmt::Display for EngineMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EngineMismatch::InvalidSyntax => {
                "`engines.vscode` cannot be parsed; use e.g. ^1.22.0 or ^1.22.x"
            }
            EngineMismatch::NotSpecificEnough => {
                "`engines.vscode` is not specific enough; give at least the major version \
                 (and the minor one before 1.0.0)"
            }
            EngineMismatch::Incompatible => "the product version does not satisfy `engines.vscode`",
        })
    }
}

impl std::error::Error for EngineMismatch {}

/// The `engines.vscode` field of a manifest. Kept even when unparseable:
/// a declarative extension is never checked against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineRequirement {
    raw: String,
    normalized: Option<Normalized>,
}

impl EngineRequirement {
    pub fn parse(raw: &str) -> Self {
        Self {
            raw: raw.to_string(),
            normalized: normalize(raw),
        }
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Whether VS Code can parse it at all (`isValidVersionStr`).
    pub fn is_valid(&self) -> bool {
        self.normalized.is_some()
    }

    /// Whether `product` satisfies the requirement (`isValidVersion`),
    /// ignoring how specific the requirement is.
    pub fn accepts(&self, product: &ProductVersion) -> bool {
        self.normalized
            .is_some_and(|desired| is_valid_version(&product.version, product.date, &desired))
    }

    /// Full check VS Code applies to an extension with code
    /// (`isVersionValid`): parseable, specific enough, and satisfied.
    pub fn check(&self, product: &ProductVersion) -> Result<(), EngineMismatch> {
        let desired = self.normalized.ok_or(EngineMismatch::InvalidSyntax)?;
        let specific_enough = if desired.major == 0 {
            desired.major_must_equal && desired.minor_must_equal
        } else {
            desired.major_must_equal
        };
        if !specific_enough {
            return Err(EngineMismatch::NotSpecificEnough);
        }
        if !is_valid_version(&product.version, product.date, &desired) {
            return Err(EngineMismatch::Incompatible);
        }
        Ok(())
    }
}

impl EngineRequirement {
    /// VS Code's `isEngineValid`, applied when installing an extension:
    /// the literal `*` passes, anything else gets [`EngineRequirement::check`]
    /// — even an extension without code, which is never checked once
    /// installed.
    pub fn check_install(&self, product: &ProductVersion) -> Result<(), EngineMismatch> {
        if self.raw == "*" {
            return Ok(());
        }
        self.check(product)
    }
}

impl fmt::Display for EngineRequirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

/// VS Code's `isValidExtensionVersion`: built-in extensions and extensions
/// without code (no `main`, no `browser`) are never checked.
pub fn check_extension_engine(
    requirement: &EngineRequirement,
    product: &ProductVersion,
    is_builtin: bool,
    has_code: bool,
) -> Result<(), EngineMismatch> {
    if is_builtin || !has_code {
        return Ok(());
    }
    requirement.check(product)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `isValidVersion` cases from VS Code's extensionValidator.test.ts
    /// (product, engines.vscode, accepted); product date 2021-05-11T21:54Z.
    const VERSION_CASES: &[(&str, &str, bool)] = &[
        ("0.10.0-dev", "x.x.x", true),
        ("0.10.0-dev", "0.x.x", true),
        ("0.10.0-dev", "0.10.0", true),
        ("0.10.0-dev", "0.10.2", false),
        ("0.10.0-dev", "^0.10.2", false),
        ("0.10.0-dev", "0.10.x", true),
        ("0.10.0-dev", "^0.10.0", true),
        ("0.10.0-dev", "*", true),
        ("0.10.0-dev", ">=0.0.1", true),
        ("0.10.0-dev", ">=0.0.10", true),
        ("0.10.0-dev", ">=0.10.0", true),
        ("0.10.0-dev", ">=0.10.1", false),
        ("0.10.0-dev", ">=1.0.0", false),
        ("0.10.0", "x.x.x", true),
        ("0.10.0", "0.x.x", true),
        ("0.10.0", "0.10.0", true),
        ("0.10.0", "0.10.2", false),
        ("0.10.0", "^0.10.2", false),
        ("0.10.0", "0.10.x", true),
        ("0.10.0", "^0.10.0", true),
        ("0.10.0", "*", true),
        ("0.10.1", "x.x.x", true),
        ("0.10.1", "0.x.x", true),
        ("0.10.1", "0.10.0", false),
        ("0.10.1", "0.10.2", false),
        ("0.10.1", "^0.10.2", false),
        ("0.10.1", "0.10.x", true),
        ("0.10.1", "^0.10.0", true),
        ("0.10.1", "*", true),
        ("0.10.100", "x.x.x", true),
        ("0.10.100", "0.x.x", true),
        ("0.10.100", "0.10.0", false),
        ("0.10.100", "0.10.2", false),
        ("0.10.100", "^0.10.2", true),
        ("0.10.100", "0.10.x", true),
        ("0.10.100", "^0.10.0", true),
        ("0.10.100", "*", true),
        ("0.11.0", "x.x.x", true),
        ("0.11.0", "0.x.x", true),
        ("0.11.0", "0.10.0", false),
        ("0.11.0", "0.10.2", false),
        ("0.11.0", "^0.10.2", false),
        ("0.11.0", "0.10.x", false),
        ("0.11.0", "^0.10.0", false),
        ("0.11.0", "*", true),
        ("1.0.0", "x.x.x", true),
        ("1.0.0", "0.x.x", true),
        ("1.0.0", "0.10.0", false),
        ("1.0.0", "0.10.2", false),
        ("1.0.0", "^0.10.2", true),
        ("1.0.0", "0.10.x", true),
        ("1.0.0", "^0.10.0", true),
        ("1.0.0", "1.0.0", true),
        ("1.0.0", "^1.0.0", true),
        ("1.0.0", "^2.0.0", false),
        ("1.0.0", "*", true),
        ("1.0.0", ">=0.0.1", true),
        ("1.0.0", ">=0.0.10", true),
        ("1.0.0", ">=0.10.0", true),
        ("1.0.0", ">=0.10.1", true),
        ("1.0.0", ">=1.0.0", true),
        ("1.0.0", ">=1.1.0", false),
        ("1.0.0", ">=1.0.1", false),
        ("1.0.0", ">=2.0.0", false),
        ("1.0.100", "x.x.x", true),
        ("1.0.100", "0.x.x", true),
        ("1.0.100", "0.10.0", false),
        ("1.0.100", "0.10.2", false),
        ("1.0.100", "^0.10.2", true),
        ("1.0.100", "0.10.x", true),
        ("1.0.100", "^0.10.0", true),
        ("1.0.100", "1.0.0", false),
        ("1.0.100", "^1.0.0", true),
        ("1.0.100", "^1.0.1", true),
        ("1.0.100", "^2.0.0", false),
        ("1.0.100", "*", true),
        ("1.100.0", "x.x.x", true),
        ("1.100.0", "0.x.x", true),
        ("1.100.0", "0.10.0", false),
        ("1.100.0", "0.10.2", false),
        ("1.100.0", "^0.10.2", true),
        ("1.100.0", "0.10.x", true),
        ("1.100.0", "^0.10.0", true),
        ("1.100.0", "1.0.0", false),
        ("1.100.0", "^1.0.0", true),
        ("1.100.0", "^1.1.0", true),
        ("1.100.0", "^1.100.0", true),
        ("1.100.0", "^2.0.0", false),
        ("1.100.0", "*", true),
        ("1.100.0", ">=1.99.0", true),
        ("1.100.0", ">=1.100.0", true),
        ("1.100.0", ">=1.101.0", false),
        ("2.0.0", "x.x.x", true),
        ("2.0.0", "0.x.x", false),
        ("2.0.0", "0.10.0", false),
        ("2.0.0", "0.10.2", false),
        ("2.0.0", "^0.10.2", false),
        ("2.0.0", "0.10.x", false),
        ("2.0.0", "^0.10.0", false),
        ("2.0.0", "1.0.0", false),
        ("2.0.0", "^1.0.0", false),
        ("2.0.0", "^1.1.0", false),
        ("2.0.0", "^1.100.0", false),
        ("2.0.0", "^2.0.0", true),
        ("2.0.0", "*", true),
    ];

    /// `isValidExtensionVersion` cases from the same file (product,
    /// engines.vscode, builtin, has main, accepted).
    const EXTENSION_CASES: &[(&str, &str, bool, bool, bool)] = &[
        ("0.10.0-dev", "*", true, true, true),
        ("0.10.0-dev", "x.x.x", true, true, true),
        ("0.10.0-dev", "0.x.x", true, true, true),
        ("0.10.0-dev", "0.10.x", true, true, true),
        ("1.10.0-dev", "1.x.x", true, true, true),
        ("1.10.0-dev", "1.10.x", true, true, true),
        ("0.10.0-dev", "*", true, false, true),
        ("0.10.0-dev", "x.x.x", true, false, true),
        ("0.10.0-dev", "0.x.x", true, false, true),
        ("0.10.0-dev", "0.10.x", true, false, true),
        ("1.10.0-dev", "1.x.x", true, false, true),
        ("1.10.0-dev", "1.10.x", true, false, true),
        ("0.10.0-dev", "*", false, true, false),
        ("0.10.0-dev", "x.x.x", false, true, false),
        ("0.10.0-dev", "0.x.x", false, true, false),
        ("0.10.0-dev", "0.10.x", false, true, true),
        ("1.10.0-dev", "1.x.x", false, true, true),
        ("1.10.0-dev", "1.10.x", false, true, true),
        ("0.10.0-dev", "*", false, false, true),
        ("0.10.0-dev", "x.x.x", false, false, true),
        ("0.10.0-dev", "0.x.x", false, false, true),
        ("0.10.0-dev", "0.10.x", false, false, true),
        ("1.10.0-dev", "1.x.x", false, false, true),
        ("1.10.0-dev", "1.10.x", false, false, true),
        ("0.10.0-dev", ">=0.9.1-pre.1", false, false, true),
        ("0.10.0-dev", "*", false, false, true),
        ("0.10.0-dev", "x.x.x", false, false, true),
        ("0.10.0-dev", "0.x.x", false, false, true),
        ("0.10.0-dev", "0.10.x", false, false, true),
        ("1.10.0-dev", "1.x.x", false, false, true),
        ("1.10.0-dev", "1.10.x", false, false, true),
        ("0.10.0-dev", "*", false, false, true),
        ("0.10.0-dev", "x.x.x", false, false, true),
        ("0.10.0-dev", "0.x.x", false, false, true),
        ("0.10.0-dev", "0.10.x", false, false, true),
        ("1.10.0-dev", "1.x.x", false, false, true),
        ("1.10.0-dev", "1.10.x", false, false, true),
        ("0.10.0-dev", "x.x.x", false, true, false),
        ("0.10.0-dev", "0.x.x", false, true, false),
        ("0.10.0-dev", "0.10.0", false, true, true),
        ("0.10.0-dev", "0.10.2", false, true, false),
        ("0.10.0-dev", "^0.10.2", false, true, false),
        ("0.10.0-dev", "0.10.x", false, true, true),
        ("0.10.0-dev", "^0.10.0", false, true, true),
        ("0.10.0-dev", "*", false, true, false),
        ("0.10.0", "x.x.x", false, true, false),
        ("0.10.0", "0.x.x", false, true, false),
        ("0.10.0", "0.10.0", false, true, true),
        ("0.10.0", "0.10.2", false, true, false),
        ("0.10.0", "^0.10.2", false, true, false),
        ("0.10.0", "0.10.x", false, true, true),
        ("0.10.0", "^0.10.0", false, true, true),
        ("0.10.0", "*", false, true, false),
        ("0.10.1", "x.x.x", false, true, false),
        ("0.10.1", "0.x.x", false, true, false),
        ("0.10.1", "0.10.0", false, true, false),
        ("0.10.1", "0.10.2", false, true, false),
        ("0.10.1", "^0.10.2", false, true, false),
        ("0.10.1", "0.10.x", false, true, true),
        ("0.10.1", "^0.10.0", false, true, true),
        ("0.10.1", "*", false, true, false),
        ("0.10.100", "x.x.x", false, true, false),
        ("0.10.100", "0.x.x", false, true, false),
        ("0.10.100", "0.10.0", false, true, false),
        ("0.10.100", "0.10.2", false, true, false),
        ("0.10.100", "^0.10.2", false, true, true),
        ("0.10.100", "0.10.x", false, true, true),
        ("0.10.100", "^0.10.0", false, true, true),
        ("0.10.100", "*", false, true, false),
        ("0.11.0", "x.x.x", false, true, false),
        ("0.11.0", "0.x.x", false, true, false),
        ("0.11.0", "0.10.0", false, true, false),
        ("0.11.0", "0.10.2", false, true, false),
        ("0.11.0", "^0.10.2", false, true, false),
        ("0.11.0", "0.10.x", false, true, false),
        ("0.11.0", "^0.10.0", false, true, false),
        ("0.11.0", "*", false, true, false),
        ("1.0.0", "x.x.x", false, true, false),
        ("1.0.0", "0.x.x", false, true, false),
        ("1.0.0", "0.10.0", false, true, false),
        ("1.0.0", "0.10.2", false, true, false),
        ("1.0.0", "^0.10.2", false, true, true),
        ("1.0.0", "0.10.x", false, true, true),
        ("1.0.0", "^0.10.0", false, true, true),
        ("1.0.0", "*", false, true, false),
        ("1.10.0", "x.x.x", false, true, false),
        ("1.10.0", "1.x.x", false, true, true),
        ("1.10.0", "1.10.0", false, true, true),
        ("1.10.0", "1.10.2", false, true, false),
        ("1.10.0", "^1.10.2", false, true, false),
        ("1.10.0", "1.10.x", false, true, true),
        ("1.10.0", "^1.10.0", false, true, true),
        ("1.10.0", "*", false, true, false),
        ("1.0.0", "x.x.x", false, true, false),
        ("1.0.0", "0.x.x", false, true, false),
        ("1.0.0", "0.10.0", false, true, false),
        ("1.0.0", "0.10.2", false, true, false),
        ("1.0.0", "^0.10.2", false, true, true),
        ("1.0.0", "0.10.x", false, true, true),
        ("1.0.0", "^0.10.0", false, true, true),
        ("1.0.0", "1.0.0", false, true, true),
        ("1.0.0", "^1.0.0", false, true, true),
        ("1.0.0", "^2.0.0", false, true, false),
        ("1.0.0", "*", false, true, false),
        ("1.0.100", "x.x.x", false, true, false),
        ("1.0.100", "0.x.x", false, true, false),
        ("1.0.100", "0.10.0", false, true, false),
        ("1.0.100", "0.10.2", false, true, false),
        ("1.0.100", "^0.10.2", false, true, true),
        ("1.0.100", "0.10.x", false, true, true),
        ("1.0.100", "^0.10.0", false, true, true),
        ("1.0.100", "1.0.0", false, true, false),
        ("1.0.100", "^1.0.0", false, true, true),
        ("1.0.100", "^1.0.1", false, true, true),
        ("1.0.100", "^2.0.0", false, true, false),
        ("1.0.100", "*", false, true, false),
        ("1.100.0", "x.x.x", false, true, false),
        ("1.100.0", "0.x.x", false, true, false),
        ("1.100.0", "0.10.0", false, true, false),
        ("1.100.0", "0.10.2", false, true, false),
        ("1.100.0", "^0.10.2", false, true, true),
        ("1.100.0", "0.10.x", false, true, true),
        ("1.100.0", "^0.10.0", false, true, true),
        ("1.100.0", "1.0.0", false, true, false),
        ("1.100.0", "^1.0.0", false, true, true),
        ("1.100.0", "^1.1.0", false, true, true),
        ("1.100.0", "^1.100.0", false, true, true),
        ("1.100.0", "^2.0.0", false, true, false),
        ("1.100.0", "*", false, true, false),
        ("2.0.0", "x.x.x", false, true, false),
        ("2.0.0", "0.x.x", false, true, false),
        ("2.0.0", "0.10.0", false, true, false),
        ("2.0.0", "0.10.2", false, true, false),
        ("2.0.0", "^0.10.2", false, true, false),
        ("2.0.0", "0.10.x", false, true, false),
        ("2.0.0", "^0.10.0", false, true, false),
        ("2.0.0", "1.0.0", false, true, false),
        ("2.0.0", "^1.0.0", false, true, false),
        ("2.0.0", "^1.1.0", false, true, false),
        ("2.0.0", "^1.100.0", false, true, false),
        ("2.0.0", "^2.0.0", false, true, true),
        ("2.0.0", "*", false, true, false),
        ("1.10.0", "^1.10.0-20210511", false, true, true),
        ("1.10.0", "^1.10.0-20210510", false, true, true),
        ("1.10.0", "^1.10.0-20210512", false, true, false),
        ("1.10.1", "^1.10.0-20200101", false, true, true),
        ("1.11.0", "^1.10.0-20200101", false, true, true),
        ("1.10.0", "^1.10.0-202105111400", false, true, true),
        ("1.10.0", "^1.10.0-202105112359", false, true, false),
        ("1.10.0", "^1.10.0-202105110000", false, true, true),
    ];

    /// The product date VS Code's test file uses.
    fn test_date() -> ProductDate {
        ProductDate::parse_iso("2021-05-11T21:54:30.577Z").unwrap()
    }

    fn product(version: &str) -> ProductVersion {
        ProductVersion::parse(version)
            .unwrap_or_else(|| panic!("product version {version}"))
            .with_date(test_date())
    }

    #[test]
    fn accepts_exactly_what_vscode_accepts() {
        for &(product_version, required, expected) in VERSION_CASES {
            assert_eq!(
                EngineRequirement::parse(required).accepts(&product(product_version)),
                expected,
                "product {product_version}, engines.vscode {required}"
            );
        }
    }

    #[test]
    fn checks_extensions_exactly_like_vscode() {
        for &(product_version, required, builtin, has_code, expected) in EXTENSION_CASES {
            let result = check_extension_engine(
                &EngineRequirement::parse(required),
                &product(product_version),
                builtin,
                has_code,
            );
            assert_eq!(
                result.is_ok(),
                expected,
                "product {product_version}, engines.vscode {required}, builtin {builtin}, \
                 has code {has_code}: {result:?}"
            );
        }
    }

    #[test]
    fn browser_only_extensions_are_checked_too() {
        // "has code" covers `browser` as well as `main`.
        let result = check_extension_engine(
            &EngineRequirement::parse("^1.45.0"),
            &ProductVersion::parse("1.44.0").unwrap(),
            false,
            true,
        );
        assert_eq!(result, Err(EngineMismatch::Incompatible));
    }

    #[test]
    fn recognises_valid_syntax() {
        for valid in [
            "0.10.0-dev",
            "0.10.0",
            "x.x.x",
            "0.x.x",
            "0.10.x",
            "^0.10.0",
            "*",
            " ^1.2.3 ",
            ">=1.60.0",
        ] {
            assert!(EngineRequirement::parse(valid).is_valid(), "{valid:?}");
        }
        for invalid in ["0.x.x.x", "0.10", "0.10.", "", "~1.2.3", "^1.2.3 || ^2.0.0"] {
            assert!(!EngineRequirement::parse(invalid).is_valid(), "{invalid:?}");
        }
    }

    #[test]
    fn why_a_requirement_is_rejected() {
        let product = ProductVersion::parse("1.90.0").unwrap();
        let check = |required: &str| {
            check_extension_engine(&EngineRequirement::parse(required), &product, false, true)
        };
        assert_eq!(check("^1.60.0"), Ok(()));
        assert_eq!(check("1.60"), Err(EngineMismatch::InvalidSyntax));
        assert_eq!(check("x.x.x"), Err(EngineMismatch::NotSpecificEnough));
        assert_eq!(check("^1.95.0"), Err(EngineMismatch::Incompatible));
    }

    #[test]
    fn install_checks_every_extension_and_lets_exactly_star_through() {
        // VS Code's `isEngineValid`, used by `install(vsix)`: no exemption
        // for extensions without code, only for the literal `*`.
        let product = ProductVersion::parse("1.90.0").unwrap();
        let check = |required: &str| EngineRequirement::parse(required).check_install(&product);
        assert_eq!(check("*"), Ok(()));
        assert_eq!(check("^1.80.0"), Ok(()));
        assert_eq!(check("^1.95.0"), Err(EngineMismatch::Incompatible));
        assert_eq!(check("x.x.x"), Err(EngineMismatch::NotSpecificEnough));
        assert_eq!(check(" * "), Err(EngineMismatch::NotSpecificEnough));
        assert_eq!(check("1.60"), Err(EngineMismatch::InvalidSyntax));
    }

    #[test]
    fn only_8_10_or_12_digit_prereleases_are_dates() {
        let old_product = ProductVersion::parse("1.10.0")
            .unwrap()
            .with_date(ProductDate::parse_iso("2000-01-01T00:00:00Z").unwrap());
        assert!(!EngineRequirement::parse("^1.10.0-20210511").accepts(&old_product));
        assert!(EngineRequirement::parse("^1.10.0-222222222").accepts(&old_product));
        assert!(EngineRequirement::parse("^1.10.0-insider").accepts(&old_product));
    }

    #[test]
    fn a_product_without_a_date_ignores_date_requirements() {
        let product = ProductVersion::parse("1.10.0").unwrap();
        assert!(EngineRequirement::parse("^1.10.0-20991231").accepts(&product));
    }

    #[test]
    fn parses_iso_product_dates() {
        let date = ProductDate::parse_iso("2021-05-11T21:54:30.577Z").unwrap();
        assert!(date > ProductDate::parse_iso("2021-05-11T21:53:59Z").unwrap());
        assert!(date < ProductDate::parse_iso("2021-05-11T21:55:00Z").unwrap());
        assert_eq!(ProductDate::parse_iso("11/05/2021"), None);
    }
}
