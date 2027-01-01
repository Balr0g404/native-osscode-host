//! `vscode.Position` and `vscode.Range`: zero-based line, and a column
//! counted in UTF-16 code units — what JavaScript strings index by.

/// `vscode.Position`. Ordered by line, then character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

impl Position {
    pub const fn new(line: u32, character: u32) -> Self {
        Self { line, character }
    }
}

/// `vscode.Range`: `start <= end`, end exclusive. [`Range::new`] swaps its
/// arguments when needed, as VS Code's constructor does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

impl Range {
    pub fn new(a: Position, b: Position) -> Self {
        if a <= b {
            Self { start: a, end: b }
        } else {
            Self { start: b, end: a }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub fn is_single_line(&self) -> bool {
        self.start.line == self.end.line
    }

    pub fn contains(&self, position: Position) -> bool {
        self.start <= position && position <= self.end
    }

    /// Whether the two ranges share at least one position. Touching ranges
    /// (`a.end == b.start`) do not overlap for edits, see
    /// [`Range::overlaps_interior`].
    pub fn intersects(&self, other: &Range) -> bool {
        self.start <= other.end && other.start <= self.end
    }

    /// Whether the two ranges share more than a boundary: what makes two
    /// edits conflict.
    pub fn overlaps_interior(&self, other: &Range) -> bool {
        self.start < other.end && other.start < self.end
    }
}

/// `vscode.Selection`: where it starts and where the cursor is, which may be
/// before. A cursor alone has both at the same place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Selection {
    pub anchor: Position,
    /// The cursor.
    pub active: Position,
}

impl Selection {
    pub const fn new(anchor: Position, active: Position) -> Self {
        Self { anchor, active }
    }

    /// A cursor that selects nothing.
    pub const fn cursor(at: Position) -> Self {
        Self::new(at, at)
    }
}
