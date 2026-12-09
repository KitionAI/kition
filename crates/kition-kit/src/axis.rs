// Copied from kition-sdk crates/kition-kit/src/axis.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Grid lease geometry shared by kits and hosts. All coordinates are zero-based.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Rows,
    Columns,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MoveKind {
    Insert,
    Delete,
}

/// A structural operation in the coordinates immediately before that operation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AxisMove {
    pub scope: String,
    pub axis: Axis,
    pub at: u32,
    pub count: u32,
    pub kind: MoveKind,
}

impl AxisMove {
    pub fn validate(&self) -> Result<(), String> {
        if self.scope.is_empty() || self.count == 0 || self.at.checked_add(self.count).is_none() {
            return Err("expected a named scope and a nonempty u32 axis span".into());
        }
        Ok(())
    }
}

/// Half-open row and column intervals on a durable sheet.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CellRect {
    pub scope: String,
    pub rows: [u32; 2],
    pub cols: [u32; 2],
}

/// Moves the first and last occupied cells independently. A deleted endpoint lands on
/// the predecessor of the deletion. At zero that predecessor is outside the grid.
/// Returns `None` for an empty interval and an error for invalid or overflowing coordinates.
pub fn move_rectangle(rect: &CellRect, movement: &AxisMove) -> Result<Option<CellRect>, String> {
    movement.validate()?;
    if rect.scope.is_empty() || rect.rows[0] > rect.rows[1] || rect.cols[0] > rect.cols[1] {
        return Err("invalid cell rectangle".into());
    }
    if rect.rows[0] == rect.rows[1] || rect.cols[0] == rect.cols[1] {
        return Ok(None);
    }
    let mut next = rect.clone();
    if rect.scope == movement.scope {
        let range = match movement.axis {
            Axis::Rows => &mut next.rows,
            Axis::Columns => &mut next.cols,
        };
        let at = i64::from(movement.at);
        let count = i64::from(movement.count);
        let cell = |index: u32| {
            let i = i64::from(index);
            match movement.kind {
                _ if i < at => i,
                MoveKind::Insert => i + count,
                MoveKind::Delete => (i - count).max(at - 1),
            }
        };
        let start = cell(range[0]).max(0);
        let end = cell(range[1] - 1) + 1;
        if start >= end {
            return Ok(None);
        }
        let coordinate = |i| u32::try_from(i).map_err(|_| "moved rectangle exceeds u32 coordinates");
        *range = [coordinate(start)?, coordinate(end)?];
    }
    Ok(Some(next))
}
