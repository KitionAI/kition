// Copied from kition-sdk crates/kition-kit-mock/src/main.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! A minimal kit for plain-text `.mocktext` documents. It implements the
//! headless parts of Kit Process Protocol version 1, reading and writing its
//! documents through the host's `storage.*`, so a host and the conformance suite
//! can be tested without a real editor. It shares no code with
//! `kition-kit-server`: it is a second, independent kit side, which enforces what a kit process
//! serving that crate enforces (a `model.batch` on the agent's connection, a read included, names
//! the agent as its origin), so a host that only passes on the mock fails here first.
//!
//! `KITION_KIT_MOCK_FAULT` makes it misbehave on purpose, which proves that
//! the conformance checks can fail: `stdout-after-ready` or `ignore-token`.
//! `KITION_KIT_MOCK_MAX_SCALE` is the largest `scale` its `view.screenshot`
//! draws (1 unless given), so a host can be tested against a kit that draws
//! previews at scale 2 and one that refuses it. `KITION_KIT_MOCK_SCHEMA=every-kind`
//! adds an enum, a read-only field, a reference, and a read-only type to its
//! object model; `KITION_KIT_MOCK_SCHEMA=tool-ids` adds types it numbers and names by those
//! numbers (tool ids, KitObjectModel OM9). `KITION_KIT_MOCK_KDM_STATE=full` enables snapshot export/open for draft review;
//! `export` enables only export, exercising file-copy review when the kit opens no KDM state; `refuse`
//! has `model.open` and refuses every draft with it. Without
//! this option KDM state transport is absent. `KITION_KIT_MOCK_FILE_KDM_STATE=1` keeps the document's
//! KDM state in its file (the text, a marker line, the content in base64), as kits whose files embed
//! their KDM state do, and serves `file.identity` and `file.fork` (feature
//! `file.identity`), `model.export` and `model.import`; without it the mock declares neither
//! request and answers both "method not found". `KITION_KIT_MOCK_TEMPLATES=1` serves `template.instantiate`
//! (feature `template.instantiate`) with its own code: `.mocktpl` is its template format, written as
//! its text format, a `MACRO` line is reported in `lossy`, a template's KDM state is forked when its
//! files keep one, and attachments and a kept comments part are written as a package. `KITION_KIT_MOCK_SCHEMA=none` leaves documents without
//! an object model (every `model.*` request is not found). `KITION_KIT_MOCK_OUTPUTS` gives it a `file.export`
//! that answers its files as `outputs`, handed over (`1`, feature `file.takeOutput`) or not (`unlisted`), or one file of any size in `data` (`data`). `KITION_KIT_MOCK_SCHEMA=grid` serves ordered
//! batches with moves for the root’s rows and columns and follows held and edited cells in its context. Documents with one answer `model.version` and
//! `model.changes` (a change set since a version, KDM `KdmState::changes_since`); a reload starts the
//! object model again from the text. `file.check` warns (`mock.todo`) while the text holds `TODO`. It reports its manifest's version (`kit.json`), or what
//! `KITION_KIT_MOCK_VERSION` names when it stands in for another kit
//! (`KITION_KIT_MOCK_AS`) or plays a stale executable. `KITION_KIT_MOCK_BATCH=commands` (in a deck, its editing commands)
//! runs `text.append` and `text.clear` inside a `model.batch`, as a real kit runs its
//! commands there. `KITION_KIT_MOCK_PARTS=slides` gives documents slides (a line each, objects
//! `|`-separated, their ids unique only within a slide) and the commands `slide.go`,
//! `slide.inspect` and `shape.text`, which edits an object of the current slide. `KITION_KIT_MOCK_PARTS=deck` makes documents decks: slides and
//! shapes in an object model whose ids (`slide:<n>`, `shape:<n>`) survive edits and reloads, with
//! commands that edit, delete and move shapes and insert slides, and `edit.undo` on the object model
//! (`deck.rs`); with `KITION_KIT_MOCK_DECK=nested` the deck is modelled as a real slide kit models it
//! (shapes numbered per slide with tool ids `shape:<slideId>/<n>`, their text in an owned body of
//! paragraphs without tool ids, slide notes `slide:<slideId>/note:<n>`). `KITION_KIT_MOCK_PARTS=tracks` makes documents timelines of clips on tracks whose
//! integer clip ids survive edits and reloads, with commands that address clips by id, by the
//! selection or by place (a track and the playhead), and `context.under` (`tracks.rs`). `KITION_KIT_MOCK_PARTS=space` makes documents scenes of nodes in space (a json
//! `location` and a `parent` as positions, meshes addressed by element index), with commands that
//! name a node by key, name or world point, `context.under`, `context.covered` and `model.derived`
//! (`space.rs`). `KITION_KIT_MOCK_PARTS=stack` makes documents images whose layers are a KDM tree
//! (groups holding layers), with commands that name a layer by id or by its index among its
//! siblings, `context.under` and the root's derived value (`stack.rs`). `KITION_KIT_MOCK_PARTS=timeline` gives documents a
//! timeline (a sequence a line, ten seconds each), a playhead and an open sequence as editor state,
//! and the render command `file.render` (its manifest's `agent.render`), which draws an explicit
//! view (`target.time`, `target.range` with `target.frames`, `target.sequence`) as a PNG whose
//! bytes carry that view, with the frames it shows. The unlisted command `probe.environment` writes files by path (the current
//! folder, `HOME`, the temporary folder) and answers its folders and variable names, so a host's
//! launch environment can be tested. `KITION_KIT_MOCK_THREADS=1` gives documents comment threads kept in
//! their object model (`comment.add`, `comment.list`, `model.reconcileComments`, `threads.rs`), so a
//! host that keeps a document's comments part can be tested; `fail-list` makes `comment.list` fail
//! (`fail-list:<file>` while that file exists), and with `0` it has none and no `comment.list`. `KITION_KIT_MOCK_MEDIA=1` adds the commands a motion kit
//! reads a media file with, their times in ticks (`media.rs`). `KITION_KIT_MOCK_LATE=<file>`: the start that
//! finds the file takes it away and never reports ready, so a launch that passes the host's limit can be tested.
//! A file whose first line is `LOCKED <password>` is encrypted: it opens with that password only, and
//! a save writes the line again.
//! `KITION_KIT_MOCK_UNDO` (`leave`, `grouped`), `KITION_KIT_MOCK_CHANGES` (`unavailable`, `malformed`)
//! and `KITION_KIT_MOCK_DESCRIBE_FAILS` (`after-undo`, `after-save`, `hang-after-save`) make its undo,
//! its change sets and its reads misbehave, so a host's rollback and save reports can be tested.
//! `KITION_KIT_MOCK_FAILS_AT=<file>`, while the file is there, fails the request it names after as many
//! as it says (`command.list 1`), once. `KITION_KIT_MOCK_SAME_VERSION` answers one `model.version`
//! whatever happens to a document, as one read again from a file that keeps its KDM state has.
//! `KITION_KIT_MOCK_DERIVED_GAPS=<file>`, while the file is there, makes the derived values of the guard
//! matrices fail (`fail`) or leaves an object out of them.
//! `KITION_KIT_MOCK_FAULTS` and `KITION_KIT_MOCK_FAULT_CODES` give every document so many diagnostics, of
//! so many codes; `KITION_KIT_MOCK_FAULT_WORDS` says how long each is.

mod comments;
mod deck;
mod grid_moves;
mod kit;
mod matrix;
mod media;
mod order;
mod outputs;
mod paragraphs;
mod projected;
mod raster;
mod reels;
mod replay;
mod space;
mod stack;
mod structure;
mod threads;
mod tracks;

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use kition_kit_process_protocol::framing::{self, read_frame_async, write_frame_async};
use kition_kit_process_protocol::launch::{ENV_ENDPOINT, ENV_PROTOCOL, ENV_SURFACE, ENV_TOKEN, LAUNCH_ARG, ReadyLine, Surface, is_valid_token};
use kition_kit_process_protocol::transport::{BoxReader, BoxWriter, Listener};
use kition_kit_process_protocol::{Message, Response, answer_parts};
use serde_json::Value;
use tokio::io::BufReader;

use kit::{Connection, Fault, Kit, Writer};

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() != Some(LAUNCH_ARG) {
        eprintln!("kition-kit-mock: start through the Kition kit host ({LAUNCH_ARG})");
        return ExitCode::from(2);
    }
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    // Another version still starts: the ready line says the kit's, and kit.initialize refuses.
    if std::env::var(ENV_PROTOCOL).is_err() {
        eprintln!("kition-kit-mock: {ENV_PROTOCOL} is not set");
        return ExitCode::from(2);
    }
    let token = env(ENV_TOKEN);
    if !is_valid_token(&token) {
        eprintln!("kition-kit-mock: {ENV_TOKEN} is missing or malformed");
        return ExitCode::from(2);
    }
    if Surface::from_env(&env(ENV_SURFACE)).is_none() {
        eprintln!("kition-kit-mock: {ENV_SURFACE} must be headless");
        return ExitCode::from(2);
    }
    if std::env::var_os("KITION_KIT_MOCK_LATE").is_some_and(|file| std::fs::remove_file(file).is_ok()) {
        // The host ends the process at its limit; it ends itself when no host is left to.
        std::thread::sleep(std::time::Duration::from_secs(120));
        return ExitCode::FAILURE;
    }
    let fault = Fault::from_env(&env("KITION_KIT_MOCK_FAULT"));
    let endpoint = env(ENV_ENDPOINT);

    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kition-kit-mock: {error}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(serve(endpoint, Kit::new(token, fault)))
}

async fn serve(endpoint: String, kit: Kit) -> ExitCode {
    let mut listener = match Listener::bind(&endpoint) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("kition-kit-mock: cannot listen: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut stdout = std::io::stdout().lock();
    if stdout.write_all(ReadyLine::default().to_line().as_bytes()).and_then(|()| stdout.flush()).is_err() {
        return ExitCode::FAILURE;
    }
    drop(stdout);

    let kit = Arc::new(kit);
    loop {
        match listener.accept().await {
            Ok((reader, writer)) => {
                tokio::spawn(handle_connection(Arc::clone(&kit), reader, writer));
            }
            Err(error) => {
                eprintln!("kition-kit-mock: accept failed: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
}

/// Reads one connection. The host's answers to the kit's own requests are routed at once; every
/// other message is handled in order on a blocking worker, which may wait for such an answer.
async fn handle_connection(kit: Arc<Kit>, reader: BoxReader, writer: BoxWriter) {
    let writer: Writer = Arc::new(tokio::sync::Mutex::new(writer));
    let connection = Connection::new(Arc::clone(&writer));
    let id = connection.id();
    let (queue, mut messages) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let mut worker = tokio::spawn({
        let kit = Arc::clone(&kit);
        let writer = Arc::clone(&writer);
        async move {
            let mut connection = connection;
            while let Some(message) = messages.recv().await {
                let handled = tokio::task::spawn_blocking({
                    let kit = Arc::clone(&kit);
                    move || {
                        let step = kit.handle(&mut connection, message);
                        (connection, step)
                    }
                })
                .await;
                let Ok((back, step)) = handled else { return };
                connection = back;
                if let Some(reply) = step.reply {
                    answer(&writer, &reply, connection.in_parts).await;
                }
                for (target, notification) in step.broadcast {
                    send(&target, &notification).await;
                }
                if step.shutdown {
                    std::process::exit(0);
                }
                if step.close {
                    return;
                }
            }
        }
    });
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut worker_done = false;
    loop {
        let read = tokio::select! {
            read = read_frame_async(&mut reader, &mut line) => read,
            _ = &mut worker => {
                worker_done = true;
                break;
            }
        };
        let frame = match read {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) if error.is_recoverable() => {
                let reply = Response { id: None, outcome: Err(kition_kit_process_protocol::RpcError::parse_error()) };
                send(&writer, &reply.to_value()).await;
                continue;
            }
            Err(_) => break,
        };
        match Message::parse(&frame) {
            Ok(Message::Response(response)) => kit.answer(id, response),
            Ok(message) => {
                let _ = queue.send(message);
            }
            Err(reply) => send(&writer, &reply.to_value()).await,
        }
    }
    let was_host = kit.disconnect(id);
    drop(queue);
    if !worker_done {
        let _ = worker.await;
    }
    // The host is gone without `kit.shutdown`: the kit ends, its documents unsaved (section 4).
    if was_host {
        std::process::exit(0);
    }
}

/// Sends the answer to a request: in parts when it is longer than a message and the client asked
/// for them, else as [`whole`] has it.
async fn answer(writer: &Writer, reply: &Response, in_parts: bool) {
    let Ok(frame) = framing::encode(&reply.to_value()) else {
        return;
    };
    let mut writer = writer.lock().await;
    if let Some(parts) = answer_parts::split(&frame, framing::MAX_MESSAGE_BYTES).filter(|_| in_parts) {
        for part in parts {
            let _ = write_frame_async(&mut *writer, &part).await;
        }
        return;
    }
    let _ = write_frame_async(&mut *writer, &whole(frame, reply, framing::MAX_MESSAGE_BYTES)).await;
}

/// The `frame` of `reply`, or, when it is longer than a message of `limit` bytes, which the client
/// skips, the error that says so.
fn whole(frame: Vec<u8>, reply: &Response, limit: usize) -> Vec<u8> {
    // The newline at the end is no part of the message.
    let size = frame.len().saturating_sub(1);
    if size <= limit {
        return frame;
    }
    let too_long = Response { id: reply.id.clone(), outcome: Err(answer_parts::too_long("the answer", size, limit)) };
    framing::encode(&too_long.to_value()).unwrap_or_default()
}

async fn send(writer: &Writer, message: &Value) {
    let Ok(frame) = framing::encode(message) else {
        return;
    };
    let mut writer = writer.lock().await;
    let _ = write_frame_async(&mut *writer, &frame).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer that neither a message nor its parts hold ends the request with an error.
    #[test]
    fn an_answer_too_long_to_send_is_sent_as_an_error() {
        let reply = Response { id: Some(7.into()), outcome: Ok(serde_json::json!("a movie")) };
        let frame = framing::encode(&reply.to_value()).unwrap_or_default();
        let length = frame.len() - 1;
        assert_eq!(whole(frame.clone(), &reply, length), frame);
        let sent = whole(frame, &reply, length - 1);
        let Ok(Message::Response(sent)) = Message::parse(std::str::from_utf8(&sent).unwrap_or_default()) else { panic!("no answer") };
        assert_eq!(sent.id, reply.id);
        assert!(sent.outcome.is_err_and(|error| error.message.contains("a message holds")));
    }
}
