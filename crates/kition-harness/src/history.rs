//! Which logged events a request carries: recent turns in full, older turns
//! as plain conversation, at most 16 messages of it by default.

use crate::events::{EventBody, MessageSource, SessionEvent};

/// How much history a request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryBudget {
    /// The newest turns sent in full, the current turn included.
    pub full_turns: usize,
    /// At most this many user messages and assistant text replies from
    /// older turns, newest kept.
    pub older_messages: usize,
}

impl Default for HistoryBudget {
    fn default() -> Self {
        Self {
            full_turns: 3,
            older_messages: 16,
        }
    }
}

/// The events a request is derived from under `budget`. The newest
/// `full_turns` turns are kept whole (`full_turns == 0` keeps everything
/// since the first turn, so the current turn is never dropped). Before them
/// only real conversation survives: user messages the client sent (see
/// [`crate::events::MessageSource::is_client_input`]; recovery context and tool follow-ups
/// are dropped) and assistant text replies without tool calls. At most
/// `older_messages` of them are kept, newest first, plus the newest older
/// system message. The answers whose question is not among them go too, and an approval brings along
/// what the person had asked for, so what is sent begins with the person's words.
pub fn bound_history(events: &[SessionEvent], budget: HistoryBudget) -> Vec<SessionEvent> {
    let starts: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| matches!(event.body, EventBody::TurnStart { .. }))
        .map(|(index, _)| index)
        .collect();
    let first = starts.first().copied().unwrap_or(events.len());
    let full_from = if budget.full_turns == 0 {
        first
    } else {
        starts
            .len()
            .checked_sub(budget.full_turns)
            .and_then(|index| starts.get(index).copied())
            .unwrap_or(first)
    };
    let (older, recent) = events.split_at(full_from);
    let conversation: Vec<usize> = older
        .iter()
        .enumerate()
        .filter(|(_, event)| match &event.body {
            EventBody::AssistantMessage {
                tool_calls,
                content,
                ..
            } => tool_calls.is_empty() && !content.is_empty(),
            _ => is_client_input(event),
        })
        .map(|(index, _)| index)
        .collect();
    let (cut, newest) =
        conversation.split_at(conversation.len().saturating_sub(budget.older_messages));
    let asks = |index: &&usize| is_from_person(&older[**index]);
    let first_input = newest
        .iter()
        .map(|index| &older[*index])
        .chain(recent)
        .find(|event| is_client_input(event));
    let conversation: Vec<usize> = match newest.iter().position(|index| asks(&index)) {
        Some(asked) => newest[asked..].to_vec(),
        // An approval or a follow-up the person did not write comes first: it goes on from what they
        // asked for before, so that goes along.
        None if first_input.is_some_and(|event| !is_from_person(event)) => cut
            .iter()
            .rfind(asks)
            .map(|asked| std::iter::once(asked).chain(newest).copied().collect())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let system = older
        .iter()
        .rposition(|event| matches!(event.body, EventBody::SystemMessage { .. }));
    // One pass in log order: no re-sorting needed.
    let mut kept: Vec<SessionEvent> = older
        .iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) == system || conversation.binary_search(index).is_ok())
        .map(|(_, event)| event.clone())
        .collect();
    kept.extend(recent.iter().cloned());
    kept
}

fn is_client_input(event: &SessionEvent) -> bool {
    matches!(&event.body, EventBody::UserMessage { source, .. } if source.is_client_input())
}

fn is_from_person(event: &SessionEvent) -> bool {
    matches!(&event.body, EventBody::UserMessage { source, .. } if *source == MessageSource::user())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::events::{ContentBlock, LoggedCall, TurnEndReason};

    fn at(seq: u64, body: EventBody) -> SessionEvent {
        SessionEvent { seq, at: 0, body }
    }

    fn turn(seq: &mut u64, number: u32, text: &str) -> Vec<SessionEvent> {
        let mut next = |body| {
            *seq += 1;
            at(*seq, body)
        };
        vec![
            next(EventBody::TurnStart { turn: number }),
            next(EventBody::UserMessage {
                id: String::new(),
                content: vec![ContentBlock::text(format!("ask {text}"))],
                source: crate::events::MessageSource::user(),
            }),
            next(EventBody::AssistantMessage {
                turn: 1,
                step: 1,
                provider: String::new(),
                content: String::new(),
                tool_calls: vec![LoggedCall {
                    call_id: format!("c{number}"),
                    name: "read".into(),
                    arguments: json!({}),
                }],
                stop_reason: "tool_use".into(),
                model: "m".into(),
                raw_items: Vec::new(),
                usage: None,
            }),
            next(EventBody::ToolCall {
                turn: 1,
                step: 1,
                hosted: false,
                call_id: format!("c{number}"),
                name: "read".into(),
                arguments: json!({}),
            }),
            next(EventBody::ToolResult {
                turn: 1,
                step: 1,
                hosted: false,
                call_id: format!("c{number}"),
                name: "read".into(),
                value: json!({}),
                content: vec![ContentBlock::text("data")],
                is_error: false,
                meta: None,
            }),
            next(EventBody::AssistantMessage {
                turn: 1,
                step: 1,
                provider: String::new(),
                content: format!("answer {text}"),
                tool_calls: Vec::new(),
                stop_reason: "stop".into(),
                model: "m".into(),
                raw_items: Vec::new(),
                usage: None,
            }),
            next(EventBody::TurnEnd {
                turn: number,
                reason: TurnEndReason::Completed,
                error: String::new(),
            }),
        ]
    }

    #[test]
    fn older_turns_keep_only_their_conversation() {
        let mut seq = 0;
        let mut events = vec![at(
            0,
            EventBody::SystemMessage {
                turn: 1,
                step: 1,
                content: "sys".into(),
            },
        )];
        for number in 1..=4 {
            events.extend(turn(&mut seq, number, &number.to_string()));
        }
        let kept = bound_history(
            &events,
            HistoryBudget {
                full_turns: 2,
                older_messages: 16,
            },
        );
        let kinds: Vec<&str> = kept.iter().map(|event| event.body.kind()).collect();
        assert_eq!(
            kinds.iter().filter(|kind| **kind == "tool/result").count(),
            2
        );
        assert_eq!(
            kinds.iter().filter(|kind| **kind == "turn/start").count(),
            2
        );
        assert_eq!(kinds[0], "system/message");
        let texts: Vec<String> = kept
            .iter()
            .filter_map(|event| match &event.body {
                EventBody::AssistantMessage {
                    content,
                    tool_calls,
                    ..
                } if tool_calls.is_empty() => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["answer 1", "answer 2", "answer 3", "answer 4"]);
    }

    #[test]
    fn older_conversation_is_capped_newest_first() {
        let mut seq = 0;
        let mut events = Vec::new();
        for number in 1..=10 {
            events.extend(turn(&mut seq, number, &number.to_string()));
        }
        let kept = bound_history(
            &events,
            HistoryBudget {
                full_turns: 1,
                older_messages: 4,
            },
        );
        let older_users: Vec<String> = kept
            .iter()
            .take_while(|event| !matches!(event.body, EventBody::TurnStart { turn: 10 }))
            .filter_map(|event| match &event.body {
                EventBody::UserMessage { content, .. } => match &content[0] {
                    ContentBlock::Text { text } => Some(text.clone()),
                    ContentBlock::Image { .. } => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(older_users, ["ask 8", "ask 9"]);
    }

    #[test]
    fn an_answer_whose_question_is_cut_off_goes_with_it() {
        let mut seq = 0;
        let mut events = Vec::new();
        for number in 1..=4 {
            events.extend(turn(&mut seq, number, &number.to_string()));
        }
        let budget = HistoryBudget {
            full_turns: 1,
            older_messages: 3,
        };
        let kept = bound_history(&events, budget);
        let texts: Vec<String> = kept
            .iter()
            .take_while(|event| !matches!(event.body, EventBody::TurnStart { .. }))
            .filter_map(|event| match &event.body {
                EventBody::UserMessage { content, .. } => match &content[0] {
                    ContentBlock::Text { text } => Some(text.clone()),
                    ContentBlock::Image { .. } => None,
                },
                EventBody::AssistantMessage { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["ask 3", "answer 3"]);
    }

    /// A task the person approved step by step: every turn after the first begins with an approval.
    #[test]
    fn an_approval_goes_with_what_the_person_asked_for() {
        let mut seq = 0;
        let mut events = turn(&mut seq, 1, "before");
        for number in 2..=6 {
            events.extend(turn(&mut seq, number, &number.to_string()));
            if number == 2 {
                continue;
            }
            for event in &mut events {
                if let EventBody::UserMessage {
                    source, content, ..
                } = &mut event.body
                    && *content == [ContentBlock::text(format!("ask {number}"))]
                {
                    *source =
                        MessageSource::new(["approval", "context-action"][number as usize % 2]);
                }
            }
        }
        for (older_messages, sent) in [
            (3, vec!["ask 2", "answer 4", "ask 5", "answer 5", "ask 6"]),
            (1, vec!["ask 2", "answer 5", "ask 6"]),
            (0, vec!["ask 2", "ask 6"]),
            (
                16,
                vec![
                    "ask before",
                    "answer before",
                    "ask 2",
                    "answer 2",
                    "ask 3",
                    "answer 3",
                    "ask 4",
                    "answer 4",
                    "ask 5",
                    "answer 5",
                    "ask 6",
                ],
            ),
        ] {
            let budget = HistoryBudget {
                full_turns: 1,
                older_messages,
            };
            let kept = bound_history(&events, budget);
            let mut texts: Vec<String> = kept
                .iter()
                .filter_map(|event| match &event.body {
                    EventBody::UserMessage { content, .. } => match &content[0] {
                        ContentBlock::Text { text } => Some(text.clone()),
                        ContentBlock::Image { .. } => None,
                    },
                    EventBody::AssistantMessage { content, .. } if !content.is_empty() => {
                        Some(content.clone())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(texts.pop().as_deref(), Some("answer 6"));
            assert_eq!(texts, sent, "{older_messages}");
        }
    }

    #[test]
    fn older_turns_keep_client_input_not_runtime_context() {
        let from = |kind: &str, text: &str| EventBody::UserMessage {
            id: String::new(),
            content: vec![ContentBlock::text(text)],
            source: crate::events::MessageSource::new(kind),
        };
        let user = |text: &str| from("user", text);
        let reply = |text: &str| EventBody::AssistantMessage {
            turn: 1,
            step: 1,
            provider: String::new(),
            content: text.into(),
            tool_calls: Vec::new(),
            stop_reason: "stop".into(),
            model: "m".into(),
            raw_items: Vec::new(),
            usage: None,
        };
        let bodies = vec![
            EventBody::SystemMessage {
                turn: 1,
                step: 1,
                content: "old sys".into(),
            },
            EventBody::TurnStart { turn: 1 },
            EventBody::SystemMessage {
                turn: 1,
                step: 1,
                content: "newer sys".into(),
            },
            user("ask 1"),
            EventBody::AssistantMessage {
                turn: 1,
                step: 1,
                provider: String::new(),
                content: String::new(),
                tool_calls: vec![LoggedCall {
                    call_id: "c1".into(),
                    name: "write".into(),
                    arguments: json!({}),
                }],
                stop_reason: "tool_use".into(),
                model: "m".into(),
                raw_items: Vec::new(),
                usage: None,
            },
            EventBody::ToolCall {
                turn: 1,
                step: 1,
                hosted: false,
                call_id: "c1".into(),
                name: "write".into(),
                arguments: json!({}),
            },
            EventBody::ToolResult {
                turn: 1,
                step: 1,
                hosted: false,
                call_id: "c1".into(),
                name: "write".into(),
                value: json!(null),
                content: vec![ContentBlock::text("failed")],
                is_error: true,
                meta: None,
            },
            from("recovery", "[recovery] the write failed; recover now"),
            from("tool-follow-up", "[image follow-up] saved"),
            reply("answer 1"),
            EventBody::TurnEnd {
                turn: 1,
                reason: TurnEndReason::Completed,
                error: String::new(),
            },
            EventBody::TurnStart { turn: 2 },
            from("approval", "Approved"),
            reply("ran it"),
            EventBody::TurnEnd {
                turn: 2,
                reason: TurnEndReason::Completed,
                error: String::new(),
            },
            EventBody::TurnStart { turn: 3 },
            user("ask 3"),
        ];
        let events: Vec<SessionEvent> = bodies
            .into_iter()
            .enumerate()
            .map(|(index, body)| at(index as u64 + 1, body))
            .collect();
        let kept = bound_history(
            &events,
            HistoryBudget {
                full_turns: 1,
                older_messages: 16,
            },
        );
        let older: Vec<String> = kept
            .iter()
            .take_while(|event| !matches!(event.body, EventBody::TurnStart { turn: 3 }))
            .map(|event| match &event.body {
                EventBody::SystemMessage { content, .. } => format!("system {content}"),
                EventBody::UserMessage { content, .. } => match &content[0] {
                    ContentBlock::Text { text } => format!("user {text}"),
                    ContentBlock::Image { .. } => "image".into(),
                },
                EventBody::AssistantMessage { content, .. } => format!("assistant {content}"),
                other => other.kind().to_owned(),
            })
            .collect();
        assert_eq!(
            older,
            [
                "system newer sys",
                "user ask 1",
                "assistant answer 1",
                "user Approved",
                "assistant ran it",
            ]
        );
    }
}
