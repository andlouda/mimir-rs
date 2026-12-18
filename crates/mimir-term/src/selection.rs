//! Mimir's own selection model, independent of the grid implementation.

/// A cell position in the grid.
///
/// `line` counts from the top of the screen; negative lines are in the
/// scrollback, so `-1` is the row that most recently scrolled off the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GridPoint {
    pub line: i32,
    pub column: usize,
}

impl GridPoint {
    pub fn new(line: i32, column: usize) -> Self {
        Self { line, column }
    }
}

/// A stream selection between the cell where the drag started and the cell
/// under the pointer. Both ends are inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    anchor: GridPoint,
    head: GridPoint,
}

impl Selection {
    /// Starts a selection at the pressed cell.
    pub fn new(anchor: GridPoint) -> Self {
        Self {
            anchor,
            head: anchor,
        }
    }

    pub fn anchor(&self) -> GridPoint {
        self.anchor
    }

    pub fn head(&self) -> GridPoint {
        self.head
    }

    /// Moves the dragged end. It may lie before the anchor and in the scrollback.
    pub fn set_head(&mut self, head: GridPoint) {
        self.head = head;
    }

    /// Start and end in reading order, both inclusive.
    pub fn range(&self) -> (GridPoint, GridPoint) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// Whether `point` is inside the selection.
    pub fn contains(&self, point: GridPoint) -> bool {
        let (start, end) = self.range();
        start <= point && point <= end
    }
}
