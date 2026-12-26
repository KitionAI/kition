// Copied from kition-sdk crates/kition-kit-process-protocol/src/answer_parts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! An answer longer than a message (protocol section 2), in parts. A connection whose client asked
//! for [`ANSWER_PARTS_FEATURE`](crate::ANSWER_PARTS_FEATURE) gets the text of such an answer as
//! `kit.answerPart` notifications, in order, and puts it together again. What the answer holds is
//! not looked at: a movie in an export's `data`, a saved file and a KDM state all arrive.

use serde::Deserialize;
use serde_json::Value;

use crate::error::RpcError;
use crate::framing;
use crate::jsonrpc::{Message, Notification, RequestId};
use crate::methods::{AnswerPart, NotificationMethod as _};
use crate::types::{AnswerPartParams, FILE_CHUNK};

/// The most bytes of an answer's text in one part.
pub const MAX_PART_BYTES: usize = FILE_CHUNK;

/// The most bytes of an answer's text in all its parts: sixteen messages.
pub const MAX_ANSWER_BYTES: usize = 16 * framing::MAX_MESSAGE_BYTES;

/// The parts of `frame`, an encoded answer of more than `limit` bytes, each a whole frame; `None`
/// for a message that fits, for one that is no answer to a request, and for an answer longer than
/// parts hold ([`MAX_ANSWER_BYTES`]).
pub fn split(frame: &[u8], limit: usize) -> Option<Parts<'_>> {
    split_at_most(frame, limit, MAX_PART_BYTES, MAX_ANSWER_BYTES)
}

fn split_at_most(frame: &[u8], limit: usize, most: usize, whole: usize) -> Option<Parts<'_>> {
    #[derive(Deserialize)]
    struct Envelope {
        id: Option<RequestId>,
        method: Option<String>,
    }
    // The newline at the end is no part of the message.
    let text = frame.strip_suffix(b"\n").unwrap_or(frame);
    if text.len() <= limit || text.len() > whole {
        return None;
    }
    let Envelope { id, method } = serde_json::from_slice(text).ok()?;
    if method.is_some() {
        return None;
    }
    Some(Parts { id: id?, rest: std::str::from_utf8(text).ok()?, most, done: false })
}

/// The frames of an answer's parts ([`split`]), each made when it is asked for.
pub struct Parts<'a> {
    id: RequestId,
    rest: &'a str,
    /// The most bytes of the answer's text in one part.
    most: usize,
    done: bool,
}

impl Iterator for Parts<'_> {
    type Item = Vec<u8>;

    fn next(&mut self) -> Option<Vec<u8>> {
        if self.done {
            return None;
        }
        let mut end = self.rest.len().min(self.most);
        while !self.rest.is_char_boundary(end) {
            end -= 1;
        }
        let (text, rest) = self.rest.split_at(end);
        self.rest = rest;
        self.done = rest.is_empty();
        let part = AnswerPartParams { id: self.id.clone(), text: text.to_owned(), done: self.done };
        let part = Notification::new(AnswerPart::NAME, Some(serde_json::to_value(part).ok()?));
        framing::encode(&part.to_value()).ok()
    }
}

/// The error sent in place of `what` (`the answer`, a method), a message of `size` bytes, where one
/// holds `limit`: the other side skips it unread (section 2), and whoever waits for it would go on
/// waiting.
pub fn too_long(what: &str, size: usize, limit: usize) -> RpcError {
    const MB: usize = 1024 * 1024;
    RpcError::internal(format!(
        "{what} is {} MB and a message holds {} MB: a kit hands a large file over in parts, as its command's `outputs` (file.takeOutput)",
        size.div_ceil(MB),
        limit / MB
    ))
}

/// The outcome of request `id` from the `text` its answer's parts make: an error when that is no
/// answer to the request.
pub fn read(id: &RequestId, text: &str) -> Result<Value, RpcError> {
    match Message::parse(text) {
        Ok(Message::Response(answer)) if answer.id.as_ref() == Some(id) => answer.outcome,
        _ => Err(RpcError::parse_error()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::jsonrpc::{Request, Response};

    /// The parts of `frame` as a client reads them.
    fn parts(frame: &[u8], limit: usize, most: usize) -> Vec<AnswerPartParams> {
        let parts = split_at_most(frame, limit, most, usize::MAX).unwrap_or_else(|| panic!("not in parts"));
        parts
            .map(|frame| match Message::parse(std::str::from_utf8(&frame).unwrap_or_default()) {
                Ok(Message::Notification(part)) => {
                    assert_eq!((part.method.as_str(), frame.last()), ("kit.answerPart", Some(&b'\n')));
                    serde_json::from_value(part.params.unwrap_or_default()).unwrap_or_else(|error| panic!("{error}"))
                }
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// Text of more than one byte a character, and characters JSON writes as two, are cut and put
    /// together without a difference.
    #[test]
    fn an_answer_in_parts_is_the_answer() {
        let error = RpcError::internal("\u{5b57}\u{4f53} \"a\\b\" \n \u{1f600} ".repeat(9));
        let result = json!({ "changed": false, "result": { "data": "\u{5b57}\u{1f600}\"\\\n".repeat(40), "note": null } });
        for id in [RequestId::Number(7), RequestId::String("seven".into())] {
            for outcome in [Ok(result.clone()), Err(error.clone())] {
                let frame = framing::encode(&Response { id: Some(id.clone()), outcome: outcome.clone() }.to_value()).unwrap_or_default();
                for most in [4, 5, 7, 64, 4096] {
                    let parts = parts(&frame, 32, most);
                    assert!(parts.iter().all(|part| part.id == id && part.text.len() <= most && !part.text.is_empty()));
                    let (last, before) = parts.split_last().unwrap_or_else(|| panic!("no parts"));
                    assert!(last.done && before.iter().all(|part| !part.done), "only the last part is done");
                    let text: String = parts.iter().map(|part| part.text.as_str()).collect();
                    assert_eq!(read(&id, &text), outcome, "{most}");
                }
            }
        }
    }

    #[test]
    fn only_an_answer_past_the_limit_goes_in_parts() {
        let long = "a".repeat(100);
        let answer = framing::encode(&Response { id: Some(1.into()), outcome: Ok(json!(long)) }.to_value()).unwrap_or_default();
        assert!(split(&answer, answer.len() - 1).is_none(), "the newline does not count");
        assert!(split(&answer, answer.len() - 2).is_some());
        assert!(split_at_most(&answer, 10, 20, answer.len() - 1).is_some(), "as long as parts hold");
        assert!(split_at_most(&answer, 10, 20, answer.len() - 2).is_none(), "longer than parts hold");
        let request = Request { id: 1.into(), method: "storage.write".into(), params: Some(json!({ "data": long })) };
        let notification = Notification::new("kit.log", Some(json!({ "level": "info", "message": long })));
        let unread = Response { id: None, outcome: Err(RpcError::internal(long)) };
        for message in [request.to_value(), notification.to_value(), unread.to_value()] {
            assert!(split(&framing::encode(&message).unwrap_or_default(), 10).is_none(), "{message}");
        }
    }

    #[test]
    fn a_text_that_is_no_answer_to_the_request_fails_it() {
        for text in ["{", r#"{"jsonrpc":"2.0","id":8,"result":1}"#, r#"{"jsonrpc":"2.0","method":"kit.log"}"#] {
            assert_eq!(read(&7.into(), text), Err(RpcError::parse_error()), "{text}");
        }
    }
}
