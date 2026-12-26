//! What is one chat, and which: worked out from the words alone, so that every computer that has
//! the same files comes to the same chats, in whatever order the files came.
//!
//! The first `n` events of a chat have an id made of what they say ([`ChatId::with`]), without
//! their numbers and times: each computer numbers its own. Where two histories part, the branch
//! with the smallest id keeps the chat's id, and every other branch is a chat of its own, whose id
//! is the id of its history up to the event that parts it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The identity of a chat, and of the first events of one: 32 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChatId([u8; 16]);

impl ChatId {
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text
            .bytes()
            .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'));
        let mut id = [0; 16];
        (digits && hex::decode_to_slice(text, &mut id).is_ok()).then_some(Self(id))
    }

    /// The id of the history that goes on from this one with `event`.
    fn with(self, event: &Map<String, Value>) -> Self {
        let mut said = String::new();
        write_object(event, &mut said);
        let digest = Sha256::new()
            .chain_update(self.0)
            .chain_update(said.as_bytes())
            .finalize();
        let mut id = [0; 16];
        id.iter_mut().zip(digest).for_each(|(to, byte)| *to = byte);
        Self(id)
    }
}

impl fmt::Display for ChatId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&hex::encode(self.0))
    }
}

impl fmt::Debug for ChatId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

/// `value` as JSON with the keys of every object in order: the same words, the same text.
pub fn sorted_json(value: &Value) -> String {
    let mut text = String::new();
    write_value(value, &mut text);
    text
}

fn write_value(value: &Value, text: &mut String) {
    match value {
        Value::Object(object) => write_object(object, text),
        Value::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                write_value(item, text);
            }
            text.push(']');
        }
        plain => text.push_str(&plain.to_string()),
    }
}

fn write_object(object: &Map<String, Value>, text: &mut String) {
    let fields: BTreeMap<&String, &Value> = object.iter().collect();
    text.push('{');
    for (index, (name, value)) in fields.into_iter().enumerate() {
        if index > 0 {
            text.push(',');
        }
        text.push_str(&Value::from(name.as_str()).to_string());
        text.push(':');
        write_value(value, text);
    }
    text.push('}');
}

/// The ids of a chat's first 0, 1, 2 ... events; the first is the id the chat began with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History(Vec<ChatId>);

impl History {
    pub fn new<'a>(
        origin: ChatId,
        events: impl IntoIterator<Item = &'a Map<String, Value>>,
    ) -> Self {
        let mut steps = vec![origin];
        let mut last = origin;
        for event in events {
            last = last.with(event);
            steps.push(last);
        }
        Self(steps)
    }

    /// How many events it has.
    pub fn events(&self) -> usize {
        self.0.len().saturating_sub(1)
    }

    /// Whether `other` is this history, or goes on from it.
    pub fn begins(&self, other: &Self) -> bool {
        self.0.last().is_some() && self.0.last() == other.0.get(self.events())
    }

    /// This history as one of `chat`'s: of a log that is cut before `chat` parted, only the folder
    /// says so.
    pub fn through(&self, chat: ChatId) -> Self {
        let mut through = self.clone();
        if self.depth(chat).is_none() {
            through.0.push(chat);
        }
        through
    }

    /// After how many events this history has the id, when it goes through it.
    pub fn depth(&self, id: ChatId) -> Option<usize> {
        self.0.iter().position(|step| *step == id)
    }
}

/// What a deletion says: the chat, and the chats of the same origin the person still had.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mark {
    pub chat: ChatId,
    pub kept: BTreeSet<ChatId>,
}

impl Mark {
    /// Whether the deleted chat is this history: it goes through the chat, and not on into one
    /// that was kept.
    pub fn covers(&self, history: &History) -> bool {
        history.depth(self.chat).is_some_and(|deleted| {
            !self
                .kept
                .iter()
                .any(|kept| history.depth(*kept).is_some_and(|depth| depth > deleted))
        })
    }
}

/// One chat among the histories of one origin.
#[derive(Debug, PartialEq, Eq)]
pub struct Chat {
    pub id: ChatId,
    /// The place of the history that says all of it.
    pub whole: usize,
    /// The places of the histories that begin it, the whole one among them.
    pub parts: Vec<usize>,
}

/// The chats `histories` (all of one origin) are. `given` are ids some computer already knows a
/// second chat by: it keeps its id although the chat it parted from is gone.
pub fn chats(histories: &[History], given: &BTreeSet<ChatId>) -> Vec<Chat> {
    let mut longest: Vec<(usize, &History)> = histories.iter().enumerate().collect();
    longest.sort_by_key(|(place, history)| (std::cmp::Reverse(history.events()), *place));
    let mut whole: Vec<(usize, &History)> = Vec::new();
    for (place, history) in longest {
        if !whole.iter().any(|(_, longer)| history.begins(longer)) {
            whole.push((place, history));
        }
    }
    let mut next: BTreeMap<ChatId, BTreeSet<ChatId>> = BTreeMap::new();
    for (_, history) in &whole {
        for (from, to) in history.0.iter().zip(history.0.iter().skip(1)) {
            next.entry(*from).or_default().insert(*to);
        }
    }
    let mut own_id = given.clone();
    own_id.extend(next.values().flat_map(|branches| branches.iter().skip(1)));
    let mut chats: Vec<Chat> = whole
        .into_iter()
        .filter_map(|(place, history)| {
            let mut steps = history.0.iter().rev();
            let id = steps
                .find(|step| own_id.contains(*step))
                .or(history.0.first())?;
            Some(Chat {
                id: *id,
                whole: place,
                parts: histories
                    .iter()
                    .enumerate()
                    .filter(|(_, part)| part.begins(history))
                    .map(|(place, _)| place)
                    .collect(),
            })
        })
        .collect();
    chats.sort_by_key(|chat| chat.id);
    chats
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn id(text: &str) -> ChatId {
        ChatId::parse(text).unwrap_or_else(|| panic!("{text} is no id"))
    }

    fn origin() -> ChatId {
        id("0123456789abcdef0123456789abcdef")
    }

    fn said(words: &[&str]) -> History {
        let events: Vec<_> = words
            .iter()
            .map(|word| {
                let Value::Object(event) = json!({ "type": "user/message", "text": word }) else {
                    panic!("an object")
                };
                event
            })
            .collect();
        History::new(origin(), &events)
    }

    fn ids(histories: &[History], given: &BTreeSet<ChatId>) -> Vec<(ChatId, usize)> {
        chats(histories, given)
            .into_iter()
            .map(|chat| (chat.id, histories[chat.whole].events()))
            .collect()
    }

    #[test]
    fn an_id_is_32_lowercase_hex_digits() {
        let text = "0123456789abcdef0123456789abcdef";
        assert_eq!(id(text).to_string(), text);
        for other in ["", "12", "0123456789ABCDEF0123456789abcdef", "session.json"] {
            assert_eq!(ChatId::parse(other), None, "{other}");
        }
    }

    #[test]
    fn an_event_is_what_it_says_whatever_the_order_of_its_fields() {
        let event = |text: &str| match serde_json::from_str(text) {
            Ok(Value::Object(event)) => event,
            other => panic!("{other:?}"),
        };
        let one = origin().with(&event(r#"{"type":"a","value":{"x":1.0,"y":[0.1,1e300]}}"#));
        let same = origin().with(&event(
            r#"{ "value": { "y": [0.1, 1e300], "x": 1.0 }, "type": "a" }"#,
        ));
        let other = origin().with(&event(r#"{"type":"a","value":{"x":1,"y":[0.1,1e300]}}"#));
        assert_eq!(one, same);
        assert_ne!(one, other);
    }

    /// A number that a parser rounds differently each time would make another chat of the same
    /// words on every computer.
    #[test]
    fn a_number_read_again_is_the_same_number() {
        let number = 5e-324_f64;
        let mut bits = 0x3ff1_2345_6789_abcd_u64;
        for step in 0..2_000 {
            bits = bits
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(step);
            let number = Some(f64::from_bits(bits))
                .filter(|number| number.is_finite())
                .unwrap_or(number);
            let text = json!({ "n": number }).to_string();
            let again: Value = serde_json::from_str(&text).unwrap_or_default();
            assert_eq!(sorted_json(&again), text);
        }
    }

    #[test]
    fn a_history_that_goes_on_is_the_same_chat() {
        let histories = [
            said(&["a"]),
            said(&["a", "b", "c"]),
            said(&[]),
            said(&["a"]),
        ];
        assert_eq!(
            chats(&histories, &BTreeSet::new()),
            [Chat {
                id: origin(),
                whole: 1,
                parts: vec![0, 1, 2, 3],
            }]
        );
    }

    #[test]
    fn histories_that_part_are_chats_with_the_same_ids_on_every_computer() {
        let three = [
            said(&["a", "b"]),
            said(&["a", "c", "d"]),
            said(&["a", "e"]),
            said(&["a"]),
        ];
        let expected = ids(&three, &BTreeSet::new());
        assert_eq!(expected.len(), 3);
        assert_eq!(
            expected.iter().filter(|(id, _)| *id == origin()).count(),
            1,
            "one of them keeps the id"
        );
        let mut turned = three.clone();
        for _ in 0..4 {
            turned.rotate_left(1);
            assert_eq!(ids(&turned, &BTreeSet::new()), expected);
        }
        // The part before the parting belongs to all of them.
        for chat in chats(&three, &BTreeSet::new()) {
            assert_eq!(chat.parts, [chat.whole, 3]);
        }
    }

    #[test]
    fn a_second_chat_keeps_its_id_when_the_first_one_is_gone_or_a_third_comes() {
        let two = [said(&["a", "b"]), said(&["a", "c"])];
        let all = chats(&two, &BTreeSet::new());
        let second = all
            .iter()
            .find(|chat| chat.id != origin())
            .unwrap_or_else(|| panic!("{all:?}"));
        let alone = [two[second.whole].clone()];
        assert_eq!(
            ids(&alone, &BTreeSet::from([second.id])),
            [(second.id, 2)],
            "its id was given"
        );
        for word in ["d", "e", "f", "g", "h"] {
            let three = [alone[0].clone(), said(&["a", word])];
            let ids: Vec<ChatId> = ids(&three, &BTreeSet::from([second.id]))
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            assert!(
                ids.contains(&second.id) && ids.len() == 2,
                "{word}: {ids:?}"
            );
        }
    }

    #[test]
    fn a_mark_covers_what_goes_on_from_the_chat_but_not_a_kept_one() {
        let two = [said(&["a", "b"]), said(&["a", "c"])];
        let all = chats(&two, &BTreeSet::new());
        let second = all
            .iter()
            .find(|chat| chat.id != origin())
            .unwrap_or_else(|| panic!("{all:?}"));
        let (theirs, first) = (&two[second.whole], &two[1 - second.whole]);
        let mark = |chat: ChatId, kept: &[ChatId]| Mark {
            chat,
            kept: kept.iter().copied().collect(),
        };
        let whole = mark(origin(), &[]);
        assert!(whole.covers(first) && whole.covers(theirs) && whole.covers(&said(&[])));
        let but = mark(origin(), &[second.id]);
        assert!(but.covers(first) && but.covers(&said(&["a"])) && !but.covers(theirs));
        let only = mark(second.id, &[origin()]);
        assert!(only.covers(theirs) && !only.covers(first) && !only.covers(&said(&["a"])));
        assert!(!mark(id("ffffffffffffffffffffffffffffffff"), &[]).covers(first));
    }
}
