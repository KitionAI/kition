// Copied from kition-sdk crates/kition-kit/src/paging.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A page of a long list, sized to what an agent is given of one step.
//!
//! Kition's tools give an agent at most [`STEP_RESULT_LIMIT`] bytes of a step's result and cut a
//! longer one. A command that answers a list a page at a time (`limit`, and a `cursor` or an
//! `offset` to go on from) sizes the page itself: only the command can then say where the next page
//! starts, so no item is skipped.

use serde_json::Value;

/// The most bytes of one step's `result` (its JSON text) an agent is given.
pub const STEP_RESULT_LIMIT: usize = 8_000;

/// How many of `items`, from the first, fit in one step's result beside `rest`: the answer without
/// them, with the members a page that is not the last has (its `next`). At least one when there is
/// any, so that a reader always gets on.
#[must_use]
pub fn fitting(rest: &Value, items: &[Value]) -> usize {
    let mut used = rest.to_string().len();
    let mut kept = 0;
    for item in items {
        // An item and the comma after it.
        used += item.to_string().len() + 1;
        if used > STEP_RESULT_LIMIT && kept > 0 {
            break;
        }
        kept += 1;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_holds_what_fits_beside_the_rest_and_at_least_one_item() {
        let rest = json!({ "records": [], "total": 70, "next": { "command": "file.read", "params": { "cursor": "50" } } });
        let items: Vec<Value> = (0..50).map(|i| json!({ "id": i, "text": "é".repeat(700) })).collect();
        let kept = fitting(&rest, &items);
        let with = |kept: usize| {
            let mut answer = rest.clone();
            answer["records"] = json!(items[..kept]);
            answer.to_string().len()
        };
        assert!(kept > 1 && with(kept) <= STEP_RESULT_LIMIT && with(kept + 1) > STEP_RESULT_LIMIT - 1, "{kept}: {}", with(kept));
        assert_eq!(fitting(&rest, &items[..2]), 2, "all of a short page");
        assert_eq!(fitting(&rest, &[json!("x".repeat(20_000))]), 1, "one item however long");
        assert_eq!(fitting(&rest, &[]), 0);
    }
}
