// Copied from kition-sdk crates/kition-kits/src/tools/found.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What `<prefix>_check` lists of what a kit found: a file made from a template brings the same fault
//! many times (a picture without a description, a link to a bookmark that is gone), and nobody asked
//! for those to be mended. An agent is given the first of each code and how many more there are, and
//! reads one code whole, a page at a time, when it names it. Every kit's list is cut the same way
//! here; `documents.check` and an environment's scoring take the kit's whole list.
//!
//! An answer keeps to its size whatever was found: codes too many to be named in one are named a page
//! at a time, and a diagnostic longer than an answer is read in parts.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

/// How many diagnostics of one code are listed at most, unless the call names the code.
pub(crate) const OF_A_CODE: usize = 10;
/// How many characters a check's answer takes at most, its summary and its JSON as they are sent
/// ([`super::KitToolOutput::text`]), with what others changed ([`attached`]). With the little a call
/// may still add to any answer it is about 6,000.
pub(crate) const ANSWER_CHARS: usize = 5_700;
/// How many of them what others changed may take.
const ATTACHED_CHARS: usize = 1_500;
/// How many characters of a message are left of one that is shortened, more while there is room.
const SHORT: [usize; 3] = [300, 150, 75];
/// How many characters a code's name, a path or an agent's name keeps, and the target of a shortened
/// diagnostic may have.
const NAME: usize = 200;

/// The first `most` characters of `text`, with an ellipsis when there were more.
pub(crate) fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

/// The largest number up to `limit` that `holds`, which holds for every smaller one too; 0 is not asked.
pub(crate) fn most(limit: usize, holds: impl Fn(usize) -> bool) -> usize {
    let (mut held, mut over) = (0, limit + 1);
    while over - held > 1 {
        let middle = held + (over - held) / 2;
        if holds(middle) { held = middle } else { over = middle }
    }
    held
}

fn code_of(diagnostic: &Value) -> &str {
    diagnostic["code"].as_str().unwrap_or_default()
}

fn chars(diagnostic: &Value) -> usize {
    // The comma after it is counted too.
    diagnostic.to_string().chars().count() + 1
}

/// How much of what was found an answer lists; the codes it names and does not list are counted.
#[derive(Clone, Copy, Debug)]
struct Cut {
    /// How many codes it names, the first in the kit's order: errors come first.
    named: usize,
    /// How many of those it lists.
    listed: usize,
    /// How many diagnostics of each.
    most: usize,
    /// The characters of a message, in a diagnostic that says nothing but where; `None` lists a
    /// diagnostic as the kit found it.
    message: Option<usize>,
}

/// What an answer lists of what was found.
#[derive(Debug, PartialEq)]
pub(crate) struct Listed {
    pub diagnostics: Vec<Value>,
    /// How many of each named code are not listed.
    pub left_out: Map<String, Value>,
    /// One of them was shortened.
    pub shortened: bool,
    /// The first code that is not named, when there is one.
    pub next: Option<usize>,
}

/// What a kit found, and where the diagnostics of each code are in it.
pub(crate) struct Found<'a> {
    pub all: &'a [Value],
    /// In the order of the first of each.
    codes: Vec<(&'a str, Vec<usize>)>,
}

impl<'a> Found<'a> {
    pub(crate) fn new(all: &'a [Value]) -> Self {
        let mut codes: Vec<(&str, Vec<usize>)> = Vec::new();
        let mut nth: HashMap<&str, usize> = HashMap::new();
        for (at, diagnostic) in all.iter().enumerate() {
            let code = code_of(diagnostic);
            let nth = *nth.entry(code).or_insert_with(|| {
                codes.push((code, Vec::new()));
                codes.len() - 1
            });
            codes[nth].1.push(at);
        }
        Self { all, codes }
    }

    /// How many codes there are.
    pub(crate) fn codes(&self) -> usize {
        self.codes.len()
    }

    /// The `answer` that lists the most of the codes from the `start`th on and `fits`: the first ten of
    /// each code or fewer, then one of each with its message shortened, then one of fewer codes, and of
    /// codes too many to be named, the first of them.
    pub(crate) fn fitting<T>(&self, start: usize, answer: impl Fn(Listed) -> T, fits: impl Fn(&T) -> bool) -> T {
        let codes = self.codes.len().saturating_sub(start);
        let whole = (1..=OF_A_CODE).rev().map(|most| Cut { named: codes, listed: codes, most, message: None });
        let shorter = SHORT.into_iter().map(|message| Cut { named: codes, listed: codes, most: 1, message: Some(message) });
        if let Some(found) = whole.chain(shorter).map(|cut| answer(self.cut(start, cut))).find(|answer| fits(answer)) {
            return found;
        }
        let fewer = |named: usize, listed: usize| answer(self.cut(start, Cut { named, listed, most: 1, message: Some(SHORT[SHORT.len() - 1]) }));
        let named = most(codes, |named| fits(&fewer(named, 0)));
        let listed = |named: usize| most(named, |listed| fits(&fewer(named, listed)));
        if named == codes && listed(named) > 0 {
            return fewer(named, listed(named));
        }
        // The others are named on the next page: a part of this one says what the first of it are.
        let named = (named * 3 / 4).max(1);
        fewer(named, listed(named))
    }

    /// What `cut` lists of the codes from the `start`th on, in the kit's order, and how many of each code
    /// it leaves out. The last of a code that is about the whole document stays: it says how many more
    /// there are that the kit itself did not list (KitAgent A21a).
    fn cut(&self, start: usize, cut: Cut) -> Listed {
        let found = self.all;
        let whole_document = |at: usize| found[at]["target"].as_object().is_none_or(Map::is_empty);
        let mut kept: Vec<usize> = Vec::new();
        let mut left_out = Map::new();
        for (nth, (code, all)) in self.codes.iter().skip(start).take(cut.named).enumerate() {
            let most = if nth < cut.listed { cut.most } else { 0 };
            let last = all.last().copied().filter(|last| most > 0 && all.len() > most && whole_document(*last));
            let listed: Vec<usize> = all.iter().copied().take(most).chain(last).collect();
            if listed.len() < all.len() {
                left_out.insert(short(code, NAME), Value::from(all.len() - listed.len()));
            }
            kept.extend(listed);
        }
        kept.sort_unstable();
        let mut shortened = false;
        let diagnostics = kept
            .into_iter()
            .map(|at| match cut.message.and_then(|message| shorten(&found[at], message)) {
                Some(short) => {
                    shortened = true;
                    short
                }
                None => found[at].clone(),
            })
            .collect();
        let next = Some(start + cut.named).filter(|next| *next < self.codes.len());
        Listed { diagnostics, left_out, shortened, next }
    }

    /// The diagnostics of `code`.
    pub(crate) fn of(&self, code: &str) -> Vec<&'a Value> {
        let all = self.codes.iter().find(|(name, _)| *name == code).map(|(_, all)| all.as_slice()).unwrap_or_default();
        all.iter().map(|at| &self.all[*at]).collect()
    }

    /// The first `named` codes found and how often each, for a call that named another.
    pub(crate) fn names(&self, named: usize) -> String {
        let mut names: Vec<String> = self.codes.iter().take(named).map(|(code, all)| format!("`{}` ({})", short(code, NAME), all.len())).collect();
        if named < self.codes.len() {
            names.push(format!("and {} more codes, which a call without `code` names", self.codes.len() - named));
        }
        names.join(", ")
    }
}

/// `diagnostic` with `message` characters of its message at most and none of what mends it, which a
/// call that names its code gives; its message ends with an ellipsis then. `None` when it is no longer
/// than that.
fn shorten(diagnostic: &Value, message: usize) -> Option<Value> {
    let said = diagnostic["message"].as_str().unwrap_or_default();
    let mut kept = Map::new();
    for member in ["code", "severity", "target"] {
        if let Some(value) = diagnostic.get(member).filter(|value| chars(value) <= NAME) {
            kept.insert(member.to_owned(), value.clone());
        }
    }
    let whole =
        said.chars().count() <= message && diagnostic.as_object().is_none_or(|all| all.keys().all(|key| key == "message" || kept.contains_key(key)));
    if whole {
        return None;
    }
    kept.entry("code").or_insert_with(|| Value::from(short(code_of(diagnostic), NAME)));
    let said: String = said.chars().take(message).collect();
    kept.insert("message".to_owned(), Value::from(format!("{}\u{2026}", said.trim_end())));
    Some(Value::Object(kept))
}

/// How many of `diagnostics` fit in `room` characters by their own length, one at least.
pub(crate) fn first_page(diagnostics: &[&Value], room: usize) -> usize {
    let mut size = 0;
    let fitting = diagnostics.iter().take_while(|diagnostic| {
        size += chars(diagnostic);
        size <= room
    });
    fitting.count().max(1).min(diagnostics.len())
}

/// Where a check's list goes on: at the `at`th code, or the `at`th diagnostic of the code the call
/// names; one longer than an answer goes on at the character `from` of its JSON. `next` is `12` or
/// `12.5200`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Place {
    pub at: usize,
    pub from: usize,
}

impl Place {
    /// The place a `next` names.
    pub(crate) fn of(next: &str) -> Option<Self> {
        let (at, from) = next.split_once('.').unwrap_or((next, "0"));
        Some(Self { at: at.parse().ok()?, from: from.parse().ok()? })
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.from {
            0 => write!(f, "{}", self.at),
            from => write!(f, "{}.{from}", self.at),
        }
    }
}

/// What others changed (`others`) as a check's answer carries it: whole while it is short, else how
/// much each list holds. A check hands on no revision, so the next call with the same `basis` lists it.
pub(crate) fn others(told: Value) -> Value {
    if chars(&told) <= ATTACHED_CHARS {
        return told;
    }
    let mut brief = json!({ "truncated": {} });
    for list in ["created", "changed", "moved", "deleted"] {
        brief[list] = json!([]);
        let count = told[list].as_array().map_or(0, Vec::len) as u64 + told["truncated"][list].as_u64().unwrap_or(0);
        if count > 0 {
            brief["truncated"][list] = json!(count);
        }
    }
    let by: Vec<&str> = told["by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let more = by.len().saturating_sub(3);
    brief["by"] = by.iter().take(3).map(|name| short(name, 80)).chain((more > 0).then(|| format!("{more} more"))).collect();
    if let Some(line) = told["renumbered"].as_str() {
        brief["renumbered"] = json!(short(line, 300));
    }
    // What is told of objects without a name is left out: the call that lists the rest says it.
    if told["unknown"] == true || told.get("unnamed").is_some() {
        brief["unknown"] = json!(true);
    }
    brief
}

/// A change made outside the agent's calls as a check's answer carries it: its texts shortened when
/// they are long.
pub(crate) fn outside(mut found: super::outside::Outside) -> super::outside::Outside {
    if found.summary.chars().count() + chars(&found.detail) > ATTACHED_CHARS {
        found.summary = short(&found.summary, 3 * NAME);
        if let Some(detail) = found.detail.as_object_mut() {
            for text in detail.values_mut() {
                if let Some(long) = text.as_str() {
                    *text = Value::from(short(long, NAME));
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fault(code: &str, at: usize, message: &str) -> Value {
        json!({ "code": code, "severity": "warning", "target": { "objectId": format!("shape:{at}") }, "message": message })
    }

    /// What is listed of the codes from the `start`th on in `room` characters.
    fn from(found: &[Value], start: usize, room: usize) -> Listed {
        Found::new(found).fitting(start, |listed| listed, |listed| size(listed) <= room)
    }

    fn fitting(found: &[Value], room: usize) -> Listed {
        from(found, 0, room)
    }

    fn size(listed: &Listed) -> usize {
        Value::from(listed.diagnostics.clone()).to_string().chars().count() + Value::from(listed.left_out.clone()).to_string().chars().count()
    }

    #[test]
    fn the_first_of_each_code_is_listed_and_the_rest_counted() {
        let mut found: Vec<Value> = (0..132).map(|at| fault("k.no-text", at, "No text.")).collect();
        found.insert(3, fault("k.broken", 0, "Broken."));
        let listed = fitting(&found, ANSWER_CHARS);
        assert_eq!(listed.diagnostics.len(), OF_A_CODE + 1);
        assert_eq!(listed.diagnostics[3]["code"], "k.broken", "in the kit's order");
        assert_eq!((Value::Object(listed.left_out), listed.shortened), (json!({ "k.no-text": 122 }), false));
        for whole in [&found[..5], &[]] {
            let all = Listed { diagnostics: whole.to_vec(), left_out: Map::new(), shortened: false, next: None };
            assert_eq!(fitting(whole, ANSWER_CHARS), all, "a short list is whole");
        }
    }

    #[test]
    fn long_faults_of_many_codes_still_fit_and_every_code_is_there() {
        let found: Vec<Value> = (0..400).map(|at| fault(&format!("k.code-{}", at % 12), at, &"long ".repeat(40))).collect();
        let listed = fitting(&found, ANSWER_CHARS);
        assert!(!listed.shortened && size(&listed) <= ANSWER_CHARS);
        let codes: std::collections::BTreeSet<&str> = listed.diagnostics.iter().map(code_of).collect();
        assert_eq!(codes.len(), 12);
        let counted: u64 = listed.left_out.values().filter_map(Value::as_u64).sum();
        assert_eq!(counted as usize + listed.diagnostics.len(), found.len());
    }

    /// When one of each does not fit, their messages are shortened, and what mends them is read with the
    /// code; when that does not fit either, the last codes are counted alone.
    #[test]
    fn a_list_that_does_not_fit_is_shortened_and_names_every_code() {
        let mut found: Vec<Value> = (0..30).map(|at| fault(&format!("k.code-{at}"), at, &"x".repeat(1_000))).collect();
        found[0]["fix"] = json!({ "command": "shape.setText", "params": { "text": "y".repeat(900) } });
        found[1]["message"] = json!("Short.");
        let listed = fitting(&found, ANSWER_CHARS);
        assert!(size(&listed) <= ANSWER_CHARS && listed.shortened && listed.left_out.is_empty(), "{listed:?}");
        assert_eq!(listed.diagnostics.len(), 30);
        assert_eq!(listed.diagnostics[1], found[1], "one that is short stays as it is");
        for (short, whole) in listed.diagnostics.iter().zip(&found) {
            assert_eq!((&short["code"], &short["severity"], &short["target"]), (&whole["code"], &whole["severity"], &whole["target"]));
        }
        assert!(
            listed.diagnostics[0]["message"].as_str().is_some_and(|message| message.ends_with("x\u{2026}")) && listed.diagnostics[0]["fix"].is_null()
        );

        let many: Vec<Value> = (0..300).map(|at| fault(&format!("k.code-{:03}", at % 150), at, &"x".repeat(1_000))).collect();
        let listed = fitting(&many, ANSWER_CHARS);
        assert!(size(&listed) <= ANSWER_CHARS && !listed.diagnostics.is_empty());
        let mut named: std::collections::BTreeSet<&str> = listed.left_out.keys().map(String::as_str).collect();
        named.extend(listed.diagnostics.iter().map(code_of));
        assert_eq!(named.len(), 150, "a code that is not listed is counted");
        assert_eq!((listed.left_out["k.code-000"].clone(), listed.left_out["k.code-149"].clone()), (json!(1), json!(2)));
    }

    /// KitAgent A21a: the last invalid value says how many more there are.
    #[test]
    fn the_one_that_says_how_many_more_stays() {
        let mut found: Vec<Value> = (0..20).map(|at| fault("k.invalid-value", at, "Stored.")).collect();
        found.push(json!({ "code": "k.invalid-value", "severity": "warning", "target": {}, "message": "500 more stored values." }));
        let listed = fitting(&found, ANSWER_CHARS);
        assert_eq!(listed.diagnostics.len(), OF_A_CODE + 1);
        assert_eq!(listed.diagnostics[OF_A_CODE]["message"], "500 more stored values.");
        assert_eq!(listed.left_out["k.invalid-value"], 10);
    }

    #[test]
    fn one_code_is_read_whole_page_by_page() {
        let found: Vec<Value> = (0..200).map(|at| fault(if at % 2 == 0 { "k.a" } else { "k.b" }, at, &"long ".repeat(20))).collect();
        let grouped = Found::new(&found);
        let all = grouped.of("k.a");
        assert_eq!(all.len(), 100);
        let mut read = Vec::new();
        while read.len() < all.len() {
            let page: Vec<Value> = all[read.len()..][..first_page(&all[read.len()..], ANSWER_CHARS)].iter().map(|one| (*one).clone()).collect();
            assert!(!page.is_empty() && Value::Array(page.clone()).to_string().chars().count() <= ANSWER_CHARS + 2);
            read.extend(page);
        }
        assert_eq!(read, found.iter().filter(|fault| fault["code"] == "k.a").cloned().collect::<Vec<_>>());
        assert_eq!(grouped.of("k.none"), Vec::<&Value>::new());
        assert_eq!(grouped.names(2), "`k.a` (100), `k.b` (100)");
        assert_eq!(grouped.names(1), "`k.a` (100), and 1 more codes, which a call without `code` names");
    }

    /// Codes too many to be named in one answer are named a page at a time, each once.
    #[test]
    fn a_list_of_codes_too_long_for_an_answer_is_read_page_by_page() {
        let found: Vec<Value> = (0..2_000).map(|at| fault(&format!("k.a-longer-name-of-a-code-{:04}", at % 1_000), at, &"x".repeat(500))).collect();
        let (mut named, mut start) = (Vec::new(), 0);
        loop {
            let page = from(&found, start, ANSWER_CHARS);
            assert!(size(&page) <= ANSWER_CHARS && !page.diagnostics.is_empty() && page.shortened, "{page:?}");
            let mut here: std::collections::BTreeSet<String> = page.left_out.keys().cloned().collect();
            here.extend(page.diagnostics.iter().map(|one| code_of(one).to_owned()));
            named.extend(here);
            let Some(next) = page.next else { break };
            assert!(next > start);
            start = next;
        }
        let every: Vec<String> = (0..1_000).map(|at| format!("k.a-longer-name-of-a-code-{at:04}")).collect();
        assert_eq!(named, every);
    }

    /// A code or a target that is long itself does not fill the answer.
    #[test]
    fn a_long_code_or_target_is_shortened_too() {
        let mut found: Vec<Value> = (0..40).map(|at| fault(&format!("k.code-{at}"), at, "Broken.")).collect();
        found[0]["target"] = json!({ "ids": vec!["an object's id"; 1_000] });
        found[1]["code"] = json!("k.".repeat(10_000));
        let listed = fitting(&found, ANSWER_CHARS);
        assert!(size(&listed) <= ANSWER_CHARS && listed.shortened, "{listed:?}");
        assert_eq!(listed.diagnostics.len(), 40);
        assert_eq!((listed.diagnostics[0]["code"].as_str(), listed.diagnostics[0].get("target")), (Some("k.code-0"), None));
        assert!(listed.diagnostics[1]["code"].as_str().is_some_and(|code| code.chars().count() == NAME + 1));
        assert_eq!(listed.diagnostics[2], found[2]);
    }

    #[test]
    fn a_place_reads_as_it_is_written() {
        for place in [Place::default(), Place { at: 12, from: 0 }, Place { at: 12, from: 5_200 }] {
            assert_eq!(Place::of(&place.to_string()), Some(place));
        }
        for other in ["", "a", "1.", "-1", "1.2.3"] {
            assert_eq!(Place::of(other), None, "{other}");
        }
    }

    /// What others changed is counted when it is long, and says all it did when it is short.
    #[test]
    fn long_changes_of_others_are_counted() {
        let short = json!({ "created": [], "changed": [{ "id": 1 }], "moved": [], "deleted": [], "by": ["other"] });
        assert_eq!(others(short.clone()), short);
        let changed: Vec<Value> = (0..50).map(|at| json!({ "id": at, "fields": ["a field of it"], "values": "x".repeat(80) })).collect();
        let long = json!({
            "created": [], "changed": changed, "moved": [{ "id": 1 }], "deleted": [], "truncated": { "changed": 10, "deleted": 2 },
            "by": vec!["n".repeat(5_000); 9], "renumbered": "r".repeat(5_000)
        });
        let brief = others(long);
        assert!(chars(&brief) <= ATTACHED_CHARS, "{brief}");
        assert_eq!(brief["truncated"], json!({ "changed": 60, "moved": 1, "deleted": 2 }));
        assert_eq!((brief["changed"].clone(), brief["by"][3].clone()), (json!([]), json!("6 more")));
    }
}
