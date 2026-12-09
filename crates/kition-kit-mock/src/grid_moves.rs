// Copied from kition-sdk crates/kition-kit-mock/src/grid_moves.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Structural edits in the mock grid are list operations on its rows and columns.

use kition_kit::axis::{Axis, AxisMove, CellRect, MoveKind, move_rectangle};
use serde_json::{Value, json};

pub fn live_axis_moves(changes: &[u8]) -> Result<Vec<AxisMove>, String> {
    let batch: Value = serde_json::from_slice(changes).map_err(|e| e.to_string())?;
    let mut moves = Vec::new();
    for transaction in batch["changes"].as_array().ok_or("expected transactions")? {
        for op in transaction["ops"].as_array().ok_or("expected operations")? {
            let axis = match op["field"].as_str() {
                Some("rows") => Axis::Rows,
                Some("columns") => Axis::Columns,
                _ => continue,
            };
            let kind = match op["op"].as_str() {
                Some("listInsert") => MoveKind::Insert,
                Some("listRemove") => MoveKind::Delete,
                _ => continue,
            };
            let scope = op["id"].as_str().ok_or("missing grid id")?.into();
            let at = serde_json::from_value(op["index"].clone()).map_err(|e| e.to_string())?;
            moves.push(AxisMove { scope, axis, at, count: 1, kind });
        }
    }
    Ok(moves)
}

/// Follow a remote submission while keeping the rest of the in-place editor state.
pub fn moved_editor_state(state: &Value, moves: &[AxisMove]) -> Result<Value, String> {
    let mut state = state.clone();
    for key in ["held", "editRange"] {
        let Some(value) = state.get_mut(key).filter(|v| !v.is_null()) else { continue };
        let mut rect: Option<CellRect> = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        for movement in moves {
            let Some(current) = rect else { break };
            rect = move_rectangle(&current, movement)?;
        }
        *value = json!(rect);
    }
    Ok(state)
}
