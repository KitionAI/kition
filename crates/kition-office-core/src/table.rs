// Copied from kition-sdk crates/kition-office-core/src/table.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A table as a drawing object (`kind: "table"`): what `drawing.describe` answers for a table
//! and what `drawing.insert {kind: "table", frame, table}` takes, in one member set read and
//! written the same way: the cells' texts by row, the columns' widths and the rows' heights
//! (points), the table style, its six style options, the cells' own fills and the size of their
//! text (`textSize`, points; left out: the kit's own size for a new table).
//!
//! ```json
//! { "cells": [["Region", "Sales"], ["East", "10"]], "widths": [200, 120], "heights": [30, 30],
//!   "style": "Medium Style 2 - Accent 1", "headerRow": true, "bandedRows": true,
//!   "fills": [{ "cell": { "row": 1, "column": 1 }, "fill": { "color": { "rgb": "#DDF1E6" } } }] }
//! ```
//!
//! `cells` is a rectangle of plain texts, one list per row. `widths` and `heights`, when given,
//! have one value per column and per row; left out on insert, the kit shares the frame's width
//! and height out evenly. A style option left out is `false`, except `headerRow` and
//! `bandedRows`, which are `true` as a new table in an Office application has them. `fills` names
//! cells by `{row, column}`, counted from 0.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Fill;
use crate::ops::{DrawingError, Result};

/// Most rows or columns of one table.
pub const MAX_CELLS_PER_SIDE: usize = 1_000;

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn yes() -> bool {
    true
}

/// One cell's own fill: the cell by `{row, column}` from 0, and its fill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellFill {
    pub cell: CellAt,
    pub fill: Fill,
}

/// A cell of a table by `row` and `column`, from 0. Read from an object by name only, never from
/// a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "std::collections::BTreeMap<String, usize>")]
pub struct CellAt {
    pub row: usize,
    pub column: usize,
}

impl TryFrom<std::collections::BTreeMap<String, usize>> for CellAt {
    type Error = String;
    fn try_from(named: std::collections::BTreeMap<String, usize>) -> std::result::Result<CellAt, String> {
        match (named.get("row"), named.get("column"), named.len()) {
            (Some(row), Some(column), 2) => Ok(CellAt { row: *row, column: *column }),
            _ => Err("a cell is {row, column} by name, each counted from 0".into()),
        }
    }
}

/// A table's description (module docs).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSpec {
    pub cells: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widths: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heights: Vec<f64>,
    /// The table style's name, as the kit's `table.style` takes it; left out: the kit's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub header_row: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub total_row: bool,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub banded_rows: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub banded_columns: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub first_column: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub last_column: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<CellFill>,
    /// The size of every cell's text in points; left out: the kit's own size for a new table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<f64>,
}

/// The members a `table` takes.
const MEMBERS: [&str; 12] =
    ["cells", "widths", "heights", "style", "headerRow", "totalRow", "bandedRows", "bandedColumns", "firstColumn", "lastColumn", "fills", "textSize"];

impl TableSpec {
    /// The table's rows and columns.
    pub fn size(&self) -> (usize, usize) {
        (self.cells.len(), self.cells.first().map_or(0, Vec::len))
    }

    /// Parses and checks a `table` member: a rectangle of cell texts, sizes that match it, fills of
    /// cells that are there, and no member it does not take.
    pub fn parse(value: &Value) -> Result<TableSpec> {
        let Some(given) = value.as_object() else {
            return Err(DrawingError::invalid(
                "`table` is an object: {cells: [[\"A\", \"B\"], [\"1\", \"2\"]], widths?, heights?, style?, headerRow?, …}",
            ));
        };
        if let Some(other) = given.keys().find(|key| !MEMBERS.contains(&key.as_str())) {
            return Err(DrawingError::invalid(format!("`table` has no `{other}`: it takes {}", MEMBERS.join(", "))));
        }
        let mut spec: TableSpec = serde_json::from_value(value.clone()).map_err(|error| DrawingError::invalid(format!("`table`: {error}")))?;
        spec.text_size = spec.text_size.map(|size| crate::chart::text_size(size, "table.textSize")).transpose().map_err(DrawingError::invalid)?;
        spec.check()?;
        Ok(spec)
    }

    /// Checks what serde cannot: the shape of the cells, the sizes and the filled cells.
    pub fn check(&self) -> Result<()> {
        let (rows, columns) = self.size();
        if rows == 0 || columns == 0 {
            return Err(DrawingError::invalid("`table.cells` has at least one row of at least one cell"));
        }
        if rows > MAX_CELLS_PER_SIDE || columns > MAX_CELLS_PER_SIDE {
            return Err(DrawingError::invalid(format!("a table has at most {MAX_CELLS_PER_SIDE} rows and columns")));
        }
        if let Some(row) = self.cells.iter().position(|row| row.len() != columns) {
            return Err(DrawingError::invalid(format!(
                "`table.cells` row {row} has {} cells and row 0 has {columns}: every row has as many",
                self.cells[row].len()
            )));
        }
        let sizes = |name: &str, values: &[f64], count: usize, what: &str| -> Result<()> {
            if !values.is_empty() && values.len() != count {
                return Err(DrawingError::invalid(format!("`table.{name}` has {} values for {count} {what}: one each", values.len())));
            }
            if values.iter().any(|value| !value.is_finite() || *value <= 0.0 || *value > 1e6) {
                return Err(DrawingError::invalid(format!("`table.{name}` are sizes in points, more than 0")));
            }
            Ok(())
        };
        sizes("widths", &self.widths, columns, "columns")?;
        sizes("heights", &self.heights, rows, "rows")?;
        if let Some(fill) = self.fills.iter().find(|fill| fill.cell.row >= rows || fill.cell.column >= columns) {
            return Err(DrawingError::invalid(format!(
                "`table.fills` names cell {{row: {}, column: {}}}, and the table has {rows} rows and {columns} columns (counted from 0)",
                fill.cell.row, fill.cell.column
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Color, DrawingObject, ObjectKind};
    use crate::ops::DrawingOp;
    use kition_kdm::color::Rgb;
    use serde_json::json;

    /// `drawing.insert {kind: "table", frame, table}` takes the members `drawing.describe` answers
    /// for a table, and the described object goes back through `drawing.insert` unchanged.
    #[test]
    fn a_table_is_inserted_in_the_members_it_is_described_in() {
        let table = json!({
            "cells": [["Region", "Sales"], ["East", "10"]], "widths": [200.0, 120.0], "heights": [30.0, 30.0],
            "style": "Medium Style 2 - Accent 1", "firstColumn": true, "bandedRows": false,
            "fills": [{ "cell": { "row": 1, "column": 1 }, "fill": { "color": { "rgb": "#DDF1E6" } } }]
        });
        let op = DrawingOp::parse(
            "drawing.insert",
            &json!({ "kind": "table", "frame": { "x": 40, "y": 40, "width": 320, "height": 60 }, "table": table }),
        )
        .unwrap_or_else(|error| panic!("{}", error.message));
        let DrawingOp::Insert(object) = op else { panic!("an insert") };
        assert_eq!(object.kind, ObjectKind::Table);
        let spec = object.table.clone().unwrap_or_else(|| panic!("the table"));
        assert_eq!(spec.size(), (2, 2));
        assert!(spec.header_row && !spec.banded_rows && spec.first_column && !spec.total_row);
        assert_eq!(spec.fills[0].fill, Fill::Solid(Color::rgb(Rgb(0xDD, 0xF1, 0xE6))));
        // Described as it was given (options at their defaults left out), and read back the same.
        let described = serde_json::to_value(&*object).unwrap_or_default();
        assert_eq!(described["kind"], "table");
        assert_eq!(described["table"], table, "{described}");
        let again: DrawingObject = serde_json::from_value(described.clone()).unwrap_or_default();
        assert_eq!(again.table, object.table);
        let mut reinserted = described.clone();
        reinserted.as_object_mut().map(|object| object.remove("id"));
        let DrawingOp::Insert(round) = DrawingOp::parse("drawing.insert", &reinserted).unwrap_or_else(|error| panic!("{}", error.message)) else {
            panic!("an insert")
        };
        assert_eq!(round.table, object.table);
    }

    #[test]
    fn a_table_that_is_not_a_rectangle_or_names_cells_it_lacks_is_refused() {
        let insert = |table: Value| DrawingOp::parse("drawing.insert", &json!({ "kind": "table", "table": table }));
        for (table, says) in [
            (json!({ "cells": [["A", "B"], ["1"]] }), "every row has as many"),
            (json!({ "cells": [] }), "at least one row"),
            (json!({ "cells": [["A"]], "widths": [1, 2] }), "one each"),
            (json!({ "cells": [["A"]], "fills": [{ "cell": { "row": 0, "column": 3 }, "fill": { "color": { "rgb": "#000000" } } }] }), "names cell"),
            (json!({ "cells": [["A"]], "rows": 2 }), "has no `rows`"),
        ] {
            let error = insert(table.clone()).err().unwrap_or_else(|| panic!("refused: {table}"));
            assert!(error.message.contains(says), "{table}: {}", error.message);
        }
        let missing = DrawingOp::parse("drawing.insert", &json!({ "kind": "table" })).err().unwrap_or_else(|| panic!("refused"));
        assert!(missing.message.contains("`table`"), "{}", missing.message);
        assert!(insert(json!({ "cells": [["A"]] })).is_ok());
    }
}
