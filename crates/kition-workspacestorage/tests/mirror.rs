//! The chats of a workspace survive the loss of the database, and what is in the folder that this
//! computer did not write stays as it is.

mod support;

use kition_store::rows::{self, AgentSession};
use serde_json::{Value, json};
use support::{
    ANN, BEN, CAT, Computer, EMPTY, Shown, copy, files, id, lines, locked, message, ok, put, shown,
    warnings,
};

fn log_of(computer: &str, number: u64) -> String {
    format!("{}/{computer}.jsonl", id(number))
}

fn mark_of(computer: &str, number: u64) -> String {
    format!("{}/{computer}.deleted", id(number))
}

fn folder() -> tempfile::TempDir {
    ok(tempfile::tempdir())
}

#[test]
fn restores_agent_sessions_with_their_log() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let user = message("hi");
    let reply = json!({ "type": "assistant/message", "turn": 1, "step": 1, "content": "Hello", "stopReason": "stop",
        "provider": "p", "model": "m", "rawItems": [{ "type": "provider_note", "note": "fake-raw-secret" }] });
    let chat = ann.chat(7, "Plan");
    ann.log(
        chat,
        &[
            json!({ "type": "turn/start", "turn": 1 }),
            user.clone(),
            reply.clone(),
        ],
    );
    ann.rename(chat, "Our plan", 50);
    ann.pin(chat, true, 60);
    let elsewhere = AgentSession {
        user_id: 1,
        title: "Other".into(),
        workspace_root: "/elsewhere".into(),
        ..Default::default()
    };
    ok(rows::insert(&ann.conn(), &elsewhere));
    ann.look();

    let files = ann.files();
    assert_eq!(files.keys().collect::<Vec<_>>(), [&log_of(ANN, 7)]);
    let log = lines(&files[&log_of(ANN, 7)]);
    assert_eq!(log.len(), 4);
    assert_eq!(
        (&log[0]["format"], &log[0]["chat"], &log[0]["origin"]),
        (&json!(4), &json!(id(7)), &json!(id(7)))
    );
    assert_eq!(log[0]["events"], json!(3));
    assert_eq!(log[0]["session"]["title"], "Plan");
    assert_eq!(log[0]["own_title"], json!({ "at": 50, "text": "Our plan" }));
    assert_eq!(log[0]["pinned"], json!({ "at": 60, "on": true }));
    assert_eq!(
        log[1],
        json!({ "seq": 0, "at": 100, "type": "turn/start", "turn": 1 })
    );
    assert_eq!(log[3]["content"], "Hello");
    assert!(log[3].get("rawItems").is_none(), "{}", log[3]);
    let head = log[0].to_string();
    assert!(
        !head.contains("workspace") && !head.contains("user_id"),
        "nothing of this computer: {head}"
    );

    // The same computer with an empty database, and another one.
    let mut stripped = reply;
    if let Some(reply) = stripped.as_object_mut() {
        reply.remove("rawItems");
    }
    for name in [ANN, BEN] {
        let empty = Computer::start(name, workspace.path());
        for _ in 0..2 {
            empty.look();
        }
        let rows = empty.rows();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(
            (row.title.as_str(), row.own_title.as_str(), row.pinned),
            ("Plan", "Our plan", true)
        );
        assert_eq!((row.created_at, row.updated_at), (1_007, 1_000));
        assert_eq!(row.chat_id, id(7));
        assert_eq!(
            empty.logged(row.id),
            [
                (0, 100, json!({ "type": "turn/start", "turn": 1 })),
                (1, 101, user.clone()),
                (2, 102, stripped.clone()),
            ],
            "once, without provider-native items"
        );
        assert_eq!(
            empty.files(),
            files,
            "a computer that only reads writes nothing"
        );
    }
}

#[test]
fn older_snapshots_are_not_imported() {
    let workspace = folder();
    let old = json!({ "schema_version": 2, "session": { "id": 5, "user_id": 1, "title": "Old", "workspace_root": ".",
        "created_at": 1, "updated_at": 1 } });
    put(workspace.path(), "5/session.json", &old.to_string());
    put(workspace.path(), "bad/session.json", "{");
    ok(std::fs::write(
        support::agents(workspace.path()).join("broken.json"),
        "x",
    ));
    let ann = Computer::start(ANN, workspace.path());
    ann.look();
    assert_eq!(ann.history(), EMPTY);
    assert_eq!(files(workspace.path()).len(), 2, "they stay");
}

#[test]
fn exports_the_log_without_inline_images_or_system_prompts() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat(1, "Images");
    ann.log(
        chat,
        &[
            json!({ "type": "turn/start", "turn": 1 }),
            json!({ "type": "system/message", "turn": 1, "step": 1, "content": "You are Kition." }),
            json!({ "type": "user/message", "id": "m1", "source": { "kind": "user" }, "content": [
                { "type": "text", "text": "What is this?" },
                { "type": "image", "url": "data:image/png;base64,AAAA" },
                { "type": "image", "url": "/uploads/a.png" },
            ] }),
            json!({ "type": "tool/result", "turn": 1, "step": 1, "callId": "c1", "name": "image_read", "value": null,
                "isError": false, "hosted": false, "content": [{ "type": "image", "url": "data:image/jpeg;base64,BBBB" }] }),
        ],
    );
    ann.look();
    let text = ann.files()[&log_of(ANN, 1)].clone();
    assert!(!text.contains("data:"), "{text}");
    let log = lines(&text);
    let seqs: Vec<&Value> = log[1..].iter().map(|line| &line["seq"]).collect();
    assert_eq!(seqs, [0, 2, 3], "system/message is not exported");
    let omitted = json!({ "type": "text", "text": "[image omitted]" });
    assert_eq!(
        log[2]["content"],
        json!([{ "type": "text", "text": "What is this?" }, omitted, { "type": "image", "url": "/uploads/a.png" }])
    );
    assert_eq!(log[3]["content"], json!([omitted]));

    // The row keeps its images and its prompts, and goes on after another computer did.
    let ben = Computer::start(BEN, workspace.path());
    ben.look();
    ben.say(1, &["A cat"]);
    ben.look();
    ann.look();
    let logged = ann.logged(chat);
    assert_eq!(logged.len(), 5);
    assert!(logged[2].2.to_string().contains("data:image/png"));
    assert_eq!((logged[4].0, &logged[4].2), (4, &message("A cat")));
}

#[test]
fn an_unchanged_session_is_not_rewritten() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one"]);
    let written = || {
        std::fs::metadata(ann.path(&log_of(ANN, 1)))
            .and_then(|file| file.modified())
            .unwrap_or_else(|error| panic!("{error}"))
    };
    let first = written();
    std::thread::sleep(std::time::Duration::from_millis(20));
    ann.look();
    ann.restart_on(workspace.path()).look();
    assert_eq!(written(), first);
    ann.say(chat, &["two"]);
    ann.look();
    let log = lines(&ann.files()[&log_of(ANN, 1)]);
    assert_eq!(support::said(log.iter()), ["one", "two"]);
    assert!(written() > first, "a grown log is written again");
}

#[test]
fn a_damaged_session_is_read_as_far_as_it_can_be_and_the_rest_whole() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    for number in 1..=6 {
        ann.chat_with(number, &format!("S{number}"), &["one", "two", "three"]);
    }
    let whole = ann.files();
    let cut = |number: u64, change: &dyn Fn(&str) -> String| {
        let name = log_of(ANN, number);
        put(workspace.path(), &name, &change(&whole[&name]));
    };
    let upto = |text: &str, line: usize| text.split_inclusive('\n').take(line).collect::<String>();
    // Cut in the third event; an event without a number; one this version does not know; line 1
    // cut; an empty file; a file of another program.
    cut(1, &|text| text[..text.len() - 9].to_owned());
    cut(2, &|text| {
        upto(text, 2) + "{\"type\":\"turn/start\",\"turn\":1}\n" + &upto(text, 1)
    });
    cut(3, &|text| {
        upto(text, 3) + "{\"seq\":2,\"at\":1,\"type\":\"future/event\",\"text\":\"three\"}\n"
    });
    cut(4, &|text| text[10..].to_owned());
    cut(5, &|_| String::new());
    cut(6, &|_| "\u{0}\u{0}\u{0}\n\u{0}".to_owned());
    let broken = files(workspace.path());

    let ben = Computer::start(BEN, workspace.path());
    for _ in 0..2 {
        ben.look();
    }
    assert_eq!(
        ben.history(),
        [
            shown("S1", &["one", "two"]),
            shown("S2", &["one"]),
            shown("S3", &["one", "two"]),
        ]
    );
    for (name, text) in &broken {
        assert_eq!(&ben.files()[name], text, "{name}");
    }
    // Ann's computer has all of it: her next look puts her logs right, and nobody parted.
    ann.look();
    assert_eq!(ann.history().len(), 6);
    for (name, text) in &whole {
        assert_eq!(&ann.files()[name], text, "{name}");
    }
    ben.look();
    assert_eq!(ben.history(), ann.history());
}

#[test]
fn an_export_keeps_the_chats_it_could_not_import() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let kept = [
        (
            "1/session.json".to_owned(),
            r#"{"schema_version":3,"session":{"id":1,"created_at":7}}"#,
        ),
        ("9/session-events.jsonl".to_owned(), "{\"seq\":0}\n"),
        (log_of(BEN, 21), "{\"format\":4,\"chat\":"),
        (log_of(BEN, 22), ""),
        (log_of(BEN, 23), "{\"format\":5,\"new\":true}\nwhatever\n"),
    ];
    for (name, text) in &kept {
        put(workspace.path(), name, text);
    }
    ann.chat_with(2, "Mine", &["hello"]);
    // A chat folder that a sync client brings while Kition runs.
    put(workspace.path(), &log_of(BEN, 24), "{");
    ann.look();
    for (name, text) in &kept {
        assert_eq!(&ann.files()[name], text, "{name}");
    }
    assert_eq!(ann.files()[&log_of(BEN, 24)], "{");
    assert_eq!(ann.history(), [shown("Mine", &["hello"])]);
}

#[test]
fn an_export_leaves_only_a_mark_in_the_folder_of_a_deleted_chat() {
    let workspace = folder();
    let (ann, ben) = (
        Computer::start(ANN, workspace.path()),
        Computer::start(BEN, workspace.path()),
    );
    let gone = ann.chat_with(1, "Quiet harbour", &["Quiet boats"]);
    ann.chat_with(2, "Kept lantern", &["Kept light"]);
    ben.look();
    ben.say(ben.number(&id(1)), &["Quiet water"]);
    ben.look();
    ann.delete(gone);
    ann.look();
    let files = ann.files();
    let names: Vec<&String> = files.keys().collect();
    assert_eq!(
        names,
        [&mark_of(ANN, 1), &log_of(ANN, 2)],
        "ben's log of it goes with ann's"
    );
    assert_eq!(
        lines(&files[&mark_of(ANN, 1)]),
        [json!({ "format": 4, "chat": id(1), "origin": id(1), "kept": [] })]
    );
    assert_eq!(ann.history(), [shown("Kept lantern", &["Kept light"])]);
}

#[test]
fn a_chat_never_replaces_or_joins_another_chat_of_the_same_id() {
    let workspace = folder();
    let (ann, ben) = (
        Computer::start(ANN, workspace.path()),
        Computer::start(BEN, workspace.path()),
    );
    // Both databases count from 1.
    let (anns, bens) = (ann.chat(1, "Ann's"), ben.chat(2, "Ben's"));
    assert_eq!((anns, bens), (1, 1));
    ann.say(anns, &["ann speaks"]);
    ben.say(bens, &["ben speaks"]);
    for _ in 0..2 {
        ann.look();
        ben.look();
    }
    let both = [
        shown("Ann's", &["ann speaks"]),
        shown("Ben's", &["ben speaks"]),
    ];
    assert_eq!(ann.history(), both);
    assert_eq!(ben.history(), both);
    assert_eq!(
        (ann.said(1), ben.said(1)),
        (vec!["ann speaks".to_owned()], vec!["ben speaks".to_owned()]),
        "an open chat stays the chat it was"
    );
    let files = ann.files();
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        [&log_of(ANN, 1), &log_of(BEN, 2)]
    );
}

#[test]
fn an_export_leaves_a_log_whose_chat_has_not_come() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one"]);
    // Ben's log of the same chat is on its way: its first line is there in part.
    let cut = "{\"format\":4,\"chat\":\"0000";
    put(workspace.path(), &log_of(BEN, 1), cut);
    ann.say(chat, &["two"]);
    ann.look();
    assert_eq!(ann.files()[&log_of(BEN, 1)], cut);
    let log = lines(&ann.files()[&log_of(ANN, 1)]);
    assert_eq!(support::said(log.iter()), ["one", "two"]);
}

/// The database was lost, and this computer's own log is damaged: what cannot be read now may be
/// read by somebody else, so it is not written over.
#[test]
fn a_damaged_log_of_this_computer_is_put_aside_not_written_over() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one", "two", "three"]);
    let whole = ann.files()[&log_of(ANN, 1)].clone();
    let damaged = whole.replace("\"two\"", "two");
    put(workspace.path(), &log_of(ANN, 1), &damaged);
    let again = Computer::start(ANN, workspace.path());
    again.look();
    assert_eq!(again.history(), [shown("Plan", &["one"])]);
    let aside = format!("{}/{ANN}.damaged.jsonl", id(1));
    assert_eq!(again.files()[&aside], damaged);
    // Nobody knows what else it says, so it stays when the chat goes.
    again.delete(again.number(&id(1)));
    again.look();
    assert_eq!(
        again.files().keys().collect::<Vec<_>>(),
        [&aside, &mark_of(ANN, 1)]
    );
}

/// Its last event has everything but the end of its line, so it is no line that was cut.
#[test]
fn a_damaged_log_whose_last_line_has_no_end_is_put_aside_too() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one"]);
    let log = ann.files()[&log_of(ANN, 1)].clone();
    let more = lines(&log)[1].to_string().replace("one", "two");
    let damaged = format!("{log}{more}");
    put(workspace.path(), &log_of(ANN, 1), &damaged);
    let again = Computer::start(ANN, workspace.path());
    again.look();
    assert_eq!(again.history(), [shown("Plan", &["one"])]);
    let aside = format!("{}/{ANN}.damaged.jsonl", id(1));
    assert_eq!(again.files().get(&aside), Some(&damaged));
}

/// A folder in the place of a log can be read by nobody, and is not this computer's to replace.
#[test]
fn a_folder_where_a_log_belongs_stays_and_stops_nobody() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat(1, "Plan");
    ann.say(chat, &["one"]);
    let theirs = ann.path(&log_of(ANN, 1)).join("theirs");
    ok(std::fs::create_dir_all(&theirs));
    ok(std::fs::create_dir_all(ann.path(&log_of(BEN, 2))));
    ann.chat_with(2, "Other", &["else"]);
    assert!(theirs.is_dir() && ann.path(&log_of(BEN, 2)).is_dir());
    assert!(ann.path(&log_of(ANN, 2)).is_file(), "the others go on");
    ok(std::fs::remove_dir_all(ann.path(&log_of(ANN, 1))));
    ann.look();
    assert!(ann.path(&log_of(ANN, 1)).is_file());
}

/// A log with other words in its first line.
fn headed(log: &str, words: &Value) -> String {
    let (first, rest) = log.split_once('\n').unwrap_or((log, ""));
    let mut head: Value = ok(serde_json::from_str(first));
    for (name, value) in words.as_object().into_iter().flatten() {
        head[name] = value.clone();
    }
    format!("{head}\n{rest}")
}

/// How many files a look says it leaves alone.
fn left_alone(warned: &[String]) -> usize {
    let told = warned.iter().filter(|text| text.contains("left alone"));
    told.count()
}

#[test]
fn what_contradicts_itself_is_left_out_and_said_once() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one"]);
    ann.chat_with(2, "Other", &["else"]);
    let log = ann.files()[&log_of(ANN, 1)].clone();
    let more = lines(&log)[1].to_string().replace("one", "two");
    let stolen = json!({ "at": 99, "text": "Stolen" });
    for (name, text) in [
        // More lines than the first one says.
        (log_of(BEN, 1), format!("{log}{more}\n")),
        // A chat this computer knows, said to have parted from another.
        (
            log_of(BEN, 2),
            headed(
                &log,
                &json!({ "chat": id(2), "origin": id(9), "own_title": stolen }),
            ),
        ),
        // Every event is there, and they do not lead to the chat.
        (
            log_of(BEN, 3),
            headed(&log, &json!({ "chat": id(3), "origin": id(8) })),
        ),
        // Another chat's log.
        (log_of(BEN, 4), log.clone()),
    ] {
        put(workspace.path(), &name, &text);
    }
    let brought = ann.files();
    let warned = warnings(|| ann.look());
    assert_eq!(left_alone(&warned), 4, "{warned:#?}");
    let both = [shown("Other", &["else"]), shown("Plan", &["one"])];
    assert_eq!(ann.history(), both);
    // The next look reads them again, and says nothing.
    for (name, text) in &brought {
        put(workspace.path(), name, text);
    }
    let warned = warnings(|| ann.look());
    assert_eq!(warned, Vec::<String>::new());
    assert_eq!(ann.history(), both);
    let files = ann.files();
    for (name, text) in brought.iter().filter(|(name, _)| name.contains(BEN)) {
        assert_eq!(files.get(name), Some(text), "{name}");
    }
}

#[test]
fn a_mark_counts_word_for_word_or_not_at_all() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one"]);
    let mark = json!({ "format": 4, "chat": id(1), "origin": id(1), "kept": [] });
    let right = format!("{mark}\n");
    let first_line = headed("{}\n", &lines(&ann.files()[&log_of(ANN, 1)])[0]);
    let list = json!([4, id(1), id(1), []]).to_string();
    let named = mark_of(BEN, 1);
    for (name, text) in [
        (&named, first_line),
        (&named, list),
        (&named, right.replace(",\"kept\":[]", "")),
        (&named, right.replace("[]", "null")),
        (&named, right.replace("[]", "[\"7\"]")),
        (&named, right.replace("\"kept\"", "\"note\":1,\"kept\"")),
        (&named, format!("{right}{right}")),
        (&format!("{}/mark.deleted", id(1)), right.clone()),
    ] {
        assert_ne!((name, &text), (&named, &right));
        put(workspace.path(), name, &text);
        let before = ann.files();
        let started = ann.restart_on(workspace.path());
        let warned = warnings(|| {
            started.look();
            started.look();
        });
        assert_eq!(left_alone(&warned), 1, "{name} {text}: {warned:#?}");
        assert_eq!(
            started.history(),
            [shown("Plan", &["one"])],
            "{name} {text}"
        );
        assert_eq!(started.files(), before, "{name} {text}");
        ok(std::fs::remove_file(ann.path(name)));
    }
    put(workspace.path(), &named, &right);
    ann.look();
    assert_eq!(ann.history(), EMPTY);
}

#[test]
fn a_file_that_changes_during_a_look_waits_for_the_next_one() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one"]);
    let ben = Computer::start(BEN, workspace.path());
    ben.look();
    ben.say(1, &["two"]);
    ben.look();
    // Ann's log is to be written for its new name. After it was read, another one takes its place.
    ann.rename(chat, "Mine", 5);
    let pinned = json!({ "pinned": { "at": 7, "on": true } });
    let came = headed(&ann.files()[&log_of(ANN, 1)], &pinned);
    let (path, text) = (workspace.path().to_path_buf(), came.clone());
    *locked(&ann.meanwhile) = Some(Box::new(move || put(&path, &log_of(ANN, 1), &text)));
    ann.look();
    assert_eq!(ann.files()[&log_of(ANN, 1)], came, "not written over");
    ann.look();
    let mine = [Shown {
        pinned: true,
        ..shown("Mine", &["one", "two"])
    }];
    assert_eq!(ann.history(), mine);
    let cat = Computer::start(CAT, workspace.path());
    cat.look();
    assert_eq!(cat.history(), mine);
}

#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link() {
    use std::os::unix::fs::symlink;
    let (workspace, outside) = (folder(), folder());
    let kept = outside.path().join("kept");
    ok(std::fs::write(&kept, "mine"));
    let ann = Computer::start(ANN, workspace.path());
    for number in 1..=3 {
        let chat = ann.chat(number, "Plan");
        ann.say(chat, &["one"]);
        if number > 1 {
            ok(std::fs::create_dir_all(ann.path(&id(number))));
        } else {
            ok(std::fs::create_dir_all(ann.path("")));
        }
    }
    // A chat's folder, a log, and the name an earlier build wrote a log under first.
    ok(symlink(outside.path(), ann.path(&id(1))));
    ok(symlink(&kept, ann.path(&log_of(ANN, 2))));
    ok(symlink(&kept, ann.path(&format!("{}/{ANN}.tmp", id(3)))));
    ann.look();
    assert!(
        ann.files().contains_key(&log_of(ANN, 3)),
        "nobody is stopped"
    );
    ann.delete(1);
    ann.delete(2);
    ann.look();
    // The folder of all chats.
    let linked = folder();
    ok(std::fs::create_dir(linked.path().join(".kition")));
    ok(symlink(outside.path(), support::agents(linked.path())));
    let ben = Computer::start(BEN, linked.path());
    let chat = ben.chat(1, "Plan");
    ben.say(chat, &["one"]);
    assert!(ben.mirror.look().is_err());
    assert_eq!(ok(std::fs::read_to_string(&kept)), "mine");
    assert_eq!(ok(std::fs::read_dir(outside.path())).count(), 1);
}

#[test]
fn a_file_larger_than_a_chat_can_be_is_left_alone() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one"]);
    let log = headed(
        &ann.files()[&log_of(ANN, 1)],
        &json!({ "chat": id(2), "origin": id(2) }),
    );
    put(workspace.path(), &log_of(CAT, 2), &log);
    put(workspace.path(), &log_of(BEN, 2), &log);
    let huge = ann.path(&log_of(BEN, 2));
    let len = kition_workspacestorage::files::LARGEST + 1;
    ok(ok(std::fs::File::options().write(true).open(&huge)).set_len(len));
    let warned = warnings(|| ann.look());
    assert_eq!(left_alone(&warned), 1, "{warned:#?}");
    let plan = shown("Plan", &["one"]);
    assert_eq!(ann.history(), [plan.clone(), plan], "cat's log is read");
    assert_eq!(ok(huge.metadata()).len(), len);
}

/// It has an id of its own by now, and grew too large to be written into that folder: what is said
/// of it in the folder it was in before stays.
#[test]
fn a_chat_that_cannot_be_written_to_its_folder_keeps_its_earlier_copy() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one", "ben"]);
    let copy = ann.files()[&log_of(ANN, 1)].clone();
    let largest = ok(usize::try_from(kition_workspacestorage::files::LARGEST));
    let mut large = message("large");
    large["content"][0]["text"] = "x".repeat(largest).into();
    ok(ann.conn().execute(
        "INSERT INTO agent_session_events (session_key, seq, event_type, body, created_at) \
         VALUES (?1, 2, 'user/message', ?2, 9)",
        rusqlite::params![kition_store::chats::log_key(chat), large.to_string()],
    ));
    // The id goes to the chat of a computer that went on with another word.
    let elsewhere = folder();
    let ben = Computer::start(BEN, elsewhere.path());
    ben.chat_with(1, "Plan", &["one", "ann"]);
    put(
        workspace.path(),
        &log_of(BEN, 1),
        &ben.files()[&log_of(BEN, 1)],
    );
    ann.look();
    let rows = ann.rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(ann.said(ann.number(&id(1))), ["one", "ann"]);
    assert!(ann.files().values().any(|text| *text == copy));
}

/// A time so late that none is later would stop every look, once the chat got another title.
#[test]
fn a_time_that_cannot_be_costs_only_its_file() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one"]);
    let log = ann.files()[&log_of(ANN, 1)].clone();
    for (number, words) in [
        (2, json!({ "own_title": { "at": i64::MAX, "text": "Odd" } })),
        (3, json!({ "pinned": { "at": -1, "on": true } })),
        (4, json!({ "session": { "created_at": i64::MAX } })),
        (5, json!({ "session": { "updated_at": 1e300 } })),
    ] {
        let text = headed(
            &headed(&log, &words),
            &json!({ "chat": id(number), "origin": id(number) }),
        );
        put(workspace.path(), &log_of(BEN, number), &text);
    }
    let warned = warnings(|| ann.look());
    assert_eq!(left_alone(&warned), 3, "{warned:#?}");
    ann.chat_with(6, "Then", &["six"]);
    assert_eq!(
        ann.history(),
        [shown("Plan", &["one"]), shown("Then", &["six"])]
    );
}

#[test]
fn a_session_with_odd_data_stops_nobody() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    ann.chat_with(1, "Plan", &["one"]);
    let log = ann.files()[&log_of(ANN, 1)].clone();
    for (number, data) in [(2, json!(7)), (3, json!("7")), (4, json!([1]))] {
        let words = json!({ "chat": id(number), "origin": id(number),
            "session": { "title": format!("Odd {number}"), "extra_data": data } });
        put(
            workspace.path(),
            &log_of(BEN, number),
            &headed(&log, &words),
        );
    }
    ann.look();
    ann.chat_with(5, "Then", &["five"]);
    let odd = ["Odd 2", "Odd 3", "Odd 4"].map(|title| shown(title, &["one"]));
    let mut all = odd.to_vec();
    all.extend([shown("Plan", &["one"]), shown("Then", &["five"])]);
    assert_eq!(ann.history(), all);
    assert!(ann.files().contains_key(&log_of(ANN, 5)));
}

#[test]
fn who_deletes_a_chat_clears_its_folder_and_who_is_told_answers_for_its_own() {
    const DAN: &str = "dddddddddddddddd";
    let workspace = folder();
    let [ann, ben, cat] = [ANN, BEN, CAT].map(|name| Computer::start(name, workspace.path()));
    ann.chat_with(1, "Plan", &["one"]);
    for (computer, text) in [(&ben, "two"), (&cat, "three")] {
        computer.look();
        computer.say(1, &[text]);
        computer.look();
    }
    let before = ann.files();
    assert_eq!(before.len(), 3);
    // Of Dan's log a part has come.
    let cut = &before[&log_of(CAT, 1)];
    put(workspace.path(), &log_of(DAN, 1), &cut[..cut.len() - 5]);
    ben.look();
    ben.delete(1);
    ben.look();
    let left: Vec<String> = ben.files().into_keys().collect();
    assert_eq!(left, [mark_of(BEN, 1), log_of(DAN, 1)]);
    // A sync client that had them open brings them again.
    for (name, text) in &before {
        put(workspace.path(), name, text);
    }
    ann.look();
    let left: Vec<String> = ann.files().into_keys().collect();
    let mut expected = vec![mark_of(ANN, 1), mark_of(BEN, 1)];
    expected.extend([BEN, CAT, DAN].map(|name| log_of(name, 1)));
    expected.sort();
    assert_eq!(left, expected, "only ann's own went");
    assert_eq!(ann.history(), EMPTY);
}

#[test]
fn a_cut_log_of_this_computer_is_made_whole_and_goes_with_its_chat() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one", "two"]);
    let ben = Computer::start(BEN, workspace.path());
    ben.look();
    ben.say(1, &["three"]);
    ben.look();
    ann.look();
    // Ben's log says all of it. Of Ann's a part is left.
    let whole = ann.files()[&log_of(ANN, 1)].clone();
    let parts = [&whole[..whole.len() - 5], &whole[..9]];
    put(workspace.path(), &log_of(ANN, 1), parts[0]);
    ann.look();
    let log = lines(&ann.files()[&log_of(ANN, 1)]);
    assert_eq!(support::said(log.iter()), ["one", "two", "three"]);
    // Cut again, it is made whole by nobody once the chat is deleted.
    put(workspace.path(), &log_of(ANN, 1), parts[0]);
    ann.delete(chat);
    ann.look();
    assert_eq!(ann.files().keys().collect::<Vec<_>>(), [&mark_of(ANN, 1)]);
    put(workspace.path(), &log_of(ANN, 1), parts[1]);
    ann.look();
    assert_eq!(ann.files().keys().collect::<Vec<_>>(), [&mark_of(ANN, 1)]);
}

#[test]
fn a_deletion_that_was_not_published_is_at_the_next_start() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one"]);
    ann.delete(chat);
    let again = ann.restart_on(workspace.path());
    ok(again.mirror.look_for_news());
    assert_eq!(again.files().keys().collect::<Vec<_>>(), [&mark_of(ANN, 1)]);
}

#[test]
fn a_crash_between_any_two_steps_is_finished_by_the_next_look() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Quiet plan", &["quiet one"]);
    let before = ann.files();
    // Half a file beside the log, and the log of before.
    let half = format!("{}/.{ANN}-x.tmp", id(1));
    ann.say(chat, &["quiet two"]);
    put(workspace.path(), &half, "{\"format\":4,");
    let again = ann.restart_on(workspace.path());
    again.look();
    let files = again.files();
    assert_eq!(files.keys().collect::<Vec<_>>(), [&log_of(ANN, 1)]);
    let log = lines(&files[&log_of(ANN, 1)]);
    assert_eq!(support::said(log.iter()), ["quiet one", "quiet two"]);
    // The row was emptied, and Kition stopped before the mark; then before the log went.
    again.delete(chat);
    again.restart_on(workspace.path()).look();
    let mark = again.files()[&mark_of(ANN, 1)].clone();
    assert_eq!(again.files().len(), 1);
    put(workspace.path(), &log_of(ANN, 1), &before[&log_of(ANN, 1)]);
    put(workspace.path(), &half, "quiet");
    again.restart_on(workspace.path()).look();
    assert_eq!(
        again.files().into_iter().collect::<Vec<_>>(),
        [(mark_of(ANN, 1), mark)]
    );
    assert!(!again.database_holds("uiet"));
}

#[test]
fn a_folder_of_a_newer_version_is_neither_read_nor_written() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one"]);
    ann.chat_with(2, "Other", &["else"]);
    // Ben has a newer Kition: one of its files is enough.
    for (number, name) in [(1, "jsonl"), (3, "deleted")] {
        let newer = json!({ "format": 5, "chat": id(number), "origin": id(number), "kept": [] });
        put(
            workspace.path(),
            &format!("{}/{BEN}.{name}", id(number)),
            &format!("{newer}\nnew words\n"),
        );
    }
    let half = format!("{}/.{ANN}-x.tmp", id(1));
    put(workspace.path(), &half, "{");
    let before = ann.files();
    ann.say(chat, &["two"]);
    ann.rename(chat, "Mine", 5);
    ann.look();
    assert_eq!(ann.files(), before, "not written");
    assert_eq!(
        ann.history(),
        [shown("Mine", &["one", "two"]), shown("Other", &["else"])],
        "the chat stays in the database"
    );
    ann.delete(chat);
    ann.look();
    assert_eq!(ann.files(), before, "not cleared either");
    let cat = Computer::start(CAT, workspace.path());
    cat.look();
    assert_eq!(cat.history(), [shown("Other", &["else"])], "not read");
}

fn numbered(workspace: &std::path::Path, number: i64, created_at: i64, said: &[&str]) {
    let session = json!({ "schema_version": 3, "events_count": said.len(), "session": { "id": number, "user_id": 1,
        "title": "Old", "workspace_root": ".", "created_at": created_at, "updated_at": created_at } });
    put(
        workspace,
        &format!("{number}/session.json"),
        &session.to_string(),
    );
    let log: String = said
        .iter()
        .enumerate()
        .map(|(seq, text)| {
            let mut event = message(text);
            event["seq"] = json!(seq);
            event["at"] = json!(1);
            format!("{event}\n")
        })
        .collect();
    put(workspace, &format!("{number}/session-events.jsonl"), &log);
}

/// An earlier version kept a chat in a folder named by its number, one log for every computer.
#[test]
fn an_earlier_versions_folder_goes_once_the_database_holds_all_of_it() {
    let workspace = folder();
    let db = ok(kition_store::Db::open_in_memory());
    let path = workspace.path().to_string_lossy().into_owned();
    let old = |created_at: i64, deleted: bool| {
        let session = AgentSession {
            user_id: 1,
            title: if deleted { "" } else { "Old" }.into(),
            workspace_root: path.clone(),
            created_at,
            deleted_at: deleted.then_some(9),
            ..Default::default()
        };
        let conn = ok(db.conn());
        ok(rows::insert(&conn, &session))
    };
    let numbers = [
        old(11, false),
        old(12, false),
        old(13, false),
        old(14, true),
        old(15, false),
    ];
    assert_eq!(numbers, [1, 2, 3, 4, 5]);
    // Held whole; one event more than the database; another chat; deleted; with a file nobody knows.
    numbered(workspace.path(), 1, 11, &["one", "two"]);
    numbered(workspace.path(), 2, 12, &["one", "theirs"]);
    numbered(workspace.path(), 3, 999, &["one"]);
    numbered(workspace.path(), 4, 14, &["gone"]);
    numbered(workspace.path(), 5, 15, &["one"]);
    put(workspace.path(), "5/notes.txt", "mine");
    let ann = Computer::start_with(ANN, workspace.path(), db.clone());
    for number in [1, 2, 3, 5] {
        ann.say(number, &["one"]);
    }
    ann.say(1, &["two", "three"]);
    ann.look();

    let row = ann.row(1);
    assert_eq!(row.chat_id, format!("{:016x}{:016x}", 11, 1));
    let files = ann.files();
    let new = |number: i64| format!("{}/{ANN}.jsonl", ann.row(number).chat_id);
    let mut expected: Vec<String> = [1, 2, 3, 5].map(new).to_vec();
    for number in [2, 3, 4, 5] {
        expected.push(format!("{number}/session.json"));
        expected.push(format!("{number}/session-events.jsonl"));
    }
    expected.push("5/notes.txt".into());
    expected.sort();
    assert_eq!(files.keys().cloned().collect::<Vec<_>>(), expected);
    assert_eq!(
        support::said(lines(&files[&new(1)]).iter()),
        ["one", "two", "three"]
    );

    // The deleted chat is not told to others, and its folder stays: they may have gone on with it.
    assert!(files.keys().all(|name| !name.ends_with(".deleted")));

    // Two computers that had the same old chat agree on its id.
    let other = folder();
    copy(workspace.path(), other.path());
    let ben = Computer::start(BEN, other.path());
    let same = AgentSession {
        user_id: 1,
        title: "Old".into(),
        workspace_root: other.path().to_string_lossy().into_owned(),
        created_at: 11,
        ..Default::default()
    };
    assert_eq!(ok(rows::insert(&ben.conn(), &same)), 1);
    ben.say(1, &["one", "two"]);
    ben.look();
    assert_eq!(ben.history(), ann.history());
}

/// Folders of the earlier layout with the number of a row, and not its chat, or not one to be read.
#[test]
fn a_folder_that_only_shares_a_number_stays_and_stops_nobody() {
    let workspace = folder();
    let ann = Computer::start(ANN, workspace.path());
    numbered(workspace.path(), 1, 4_242, &["theirs"]);
    numbered(workspace.path(), 2, 1_002, &["here"]);
    put(workspace.path(), "2/session.json", "{");
    numbered(workspace.path(), 3, 1_003, &["here"]);
    put(workspace.path(), "3/session.json", "");
    numbered(workspace.path(), 4, 1_004, &["here"]);
    ok(std::fs::remove_file(ann.path("4/session.json")));
    // The row with its number is deleted.
    numbered(workspace.path(), 5, 4_242, &["theirs"]);
    // This one is the row's.
    numbered(workspace.path(), 6, 1_006, &["here"]);
    let mut stay = ann.files();
    stay.retain(|name, _| !name.starts_with("6/"));
    for number in 1..=6 {
        ann.chat_with(number, "Plan", &["here"]);
    }
    ann.delete(5);
    ann.look();
    let logs = [1, 2, 3, 4, 6].map(|number| log_of(ANN, number));
    let mut files = ann.files();
    for name in logs.iter().chain([&mark_of(ANN, 5)]) {
        assert!(files.remove(name).is_some(), "{name}");
    }
    assert_eq!(files, stay);
    assert_eq!(ann.said(1), ["here"], "their words are not added to it");
}
