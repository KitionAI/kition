//! Several computers on one workspace, each with a copy of the folder that a sync client keeps:
//! files come late, in any order, in part or not at all.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use kition_store::rows::AgentSession;
use kition_workspacestorage::history::{ChatId, History};
use serde_json::{Map, Value};
use support::{
    ANN, BEN, CAT, Computer, EMPTY, Random, Shared, Shown, chat_id, id, is_of, is_whole, lines,
    locked, message, ok, shown,
};

fn log_of(computer: &str, chat: &str) -> String {
    format!("{chat}/{computer}.jsonl")
}

fn mark_of(computer: &str, chat: &str) -> String {
    format!("{chat}/{computer}.deleted")
}

/// Two computers that both have the chat 1, "Plan", with one message in it.
fn two() -> Shared {
    let mut shared = Shared::new(&[ANN, BEN]);
    shared.computers[0].chat_with(1, "Plan", &["one"]);
    shared.rest();
    shared
}

/// Everybody's history, when it is the same.
fn everybodys(shared: &Shared) -> Vec<Shown> {
    let first = shared.computers[0].history();
    for computer in &shared.computers {
        assert_eq!(computer.history(), first, "{}", computer.name);
    }
    first
}

fn chat_ids(computer: &Computer) -> BTreeSet<String> {
    computer.rows().into_iter().map(|row| row.chat_id).collect()
}

#[test]
fn a_chat_goes_on_on_another_computer_and_comes_back() {
    let mut shared = two();
    let [ann, ben] = &shared.computers[..] else {
        panic!("two computers")
    };
    assert_eq!(ben.files().len(), 1, "who only read it writes nothing");
    ben.say(1, &["two"]);
    ann.chat_with(2, "Other", &["else"]);
    shared.rest();
    shared.computers[0].say(1, &["three"]);
    shared.rest();
    assert_eq!(
        everybodys(&shared),
        [
            shown("Other", &["else"]),
            shown("Plan", &["one", "two", "three"])
        ]
    );
    assert_eq!(
        shared.computers[0].said(1),
        ["one", "two", "three"],
        "in the row it was open in"
    );
}

#[test]
fn chats_that_part_are_both_there_on_every_computer() {
    let mut shared = Shared::new(&[ANN, BEN, CAT]);
    let chat = shared.computers[0].chat_with(1, "Plan", &["one"]);
    shared.computers[0].rename(chat, "Harbour", 10);
    shared.rest();
    // All three go on with it before anything is synced.
    for (place, text) in ["ann", "ben", "cat"].into_iter().enumerate() {
        shared.computers[place].say(1, &[text, "more"]);
        shared.look(place);
    }
    shared.rest();
    let all = [
        shown("Harbour", &["one", "ann", "more"]),
        shown("Harbour", &["one", "ben", "more"]),
        shown("Harbour", &["one", "cat", "more"]),
    ];
    assert_eq!(everybodys(&shared), all);
    let ids = chat_ids(&shared.computers[0]);
    assert!(ids.len() == 3 && ids.contains(&id(1)), "{ids:?}");
    for (place, text) in ["ann", "ben", "cat"].into_iter().enumerate() {
        let computer = &shared.computers[place];
        assert_eq!(chat_ids(computer), ids, "the same ids everywhere");
        assert_eq!(
            computer.said(1),
            ["one", text, "more"],
            "the open chat is the one that was written in"
        );
    }

    // Each goes on by itself, and has names of its own from here on.
    let second = shared.computers[1].row(1).chat_id;
    shared.computers[1].say(1, &["again"]);
    shared.computers[1].rename(1, "Lantern", 20);
    shared.rest();
    let mut all = all.to_vec();
    all[1] = shown("Lantern", &["one", "ben", "more", "again"]);
    all.sort();
    assert_eq!(everybodys(&shared), all);
    assert_eq!(chat_ids(&shared.computers[2]), ids);

    // A computer without a database, and one that never had the folder.
    shared.lose_database(1);
    shared.rest();
    assert_eq!(everybodys(&shared), all);
    assert_eq!(chat_ids(&shared.computers[1]), ids);
    let row = shared.computers[1].number(&second);
    assert_eq!(
        shared.computers[1].said(row),
        ["one", "ben", "more", "again"]
    );
}

/// The one chat's file never holds the other's words: a person who has only one of them left
/// must find it whole.
#[test]
fn every_chat_has_a_folder_of_its_own_that_says_all_of_it() {
    let mut shared = two();
    for (place, text) in ["ann", "ben"].into_iter().enumerate() {
        shared.computers[place].say(1, &[text]);
        shared.look(place);
    }
    shared.rest();
    let files = shared.computers[0].files();
    for row in shared.computers[0].rows() {
        let said = shared.computers[0].said(row.id);
        let logs = files
            .iter()
            .filter(|(file, _)| file.starts_with(&row.chat_id));
        let whole: Vec<Vec<String>> = logs
            .map(|(_, text)| support::said(lines(text).iter()))
            .collect();
        assert!(whole.contains(&said), "{said:?} in {whole:?}");
        assert!(whole.iter().all(|log| said.starts_with(log)), "{whole:?}");
    }
}

#[test]
fn the_title_and_the_pin_given_last_are_everybodys() {
    let mut shared = two();
    // Ben's change is later, Ann's computer sees it last and has its own.
    shared.computers[0].rename(1, "Ann's name", 50);
    shared.computers[0].pin(1, true, 90);
    shared.computers[1].rename(1, "Ben's name", 60);
    shared.computers[1].pin(1, true, 70);
    shared.computers[1].pin(1, false, 80);
    shared.rest();
    let mut plan = shown("Ben's name", &["one"]);
    plan.pinned = true;
    assert_eq!(everybodys(&shared), [plan.clone()]);
    // A clock that is behind does not lose what the person does now.
    shared.computers[0].rename(1, "Third name", 5);
    shared.computers[0].pin(1, false, 5);
    shared.rest();
    assert_eq!(everybodys(&shared), [shown("Third name", &["one"])]);
    // The title that Kition gives by itself does not replace it.
    let row = AgentSession {
        title: "Automatic".into(),
        updated_at: 9_999,
        ..shared.computers[1].row(1)
    };
    ok(shared.computers[1].conn().execute(
        "UPDATE agent_sessions SET title = ?2, updated_at = ?3 WHERE id = ?1",
        rusqlite::params![row.id, row.title, row.updated_at],
    ));
    shared.rest();
    assert_eq!(everybodys(&shared), [shown("Third name", &["one"])]);
    assert_eq!(shared.computers[0].row(1).title, "Automatic");
}

#[test]
fn a_deleted_chat_goes_everywhere_and_does_not_come_back() {
    let mut shared = Shared::new(&[ANN, BEN, CAT]);
    let chat = shared.computers[0].chat_with(1, "Quiet harbour", &["Quiet boats"]);
    shared.rest();
    let old = shared.cloud.clone();
    // Ben wrote in it, and Ann did not see it yet.
    shared.computers[1].say(1, &["Quiet water"]);
    shared.look(1);
    shared.push(1, 100);
    shared.computers[0].delete(chat);
    shared.look(0);
    let mark = mark_of(ANN, &id(1));
    assert_eq!(
        shared.own_files(0).keys().collect::<Vec<_>>(),
        [&mark],
        "this computer's log goes at once"
    );
    assert!(!shared.own_files(0)[&mark].contains("Quiet"));
    // Ann's computer sees Ben's words come: they are of a chat she deleted.
    shared.pull(0, 100, 0);
    shared.look(0);
    assert_eq!(shared.computers[0].history(), EMPTY);
    // Ben's and Cat's look at the mark.
    shared.rest();
    for computer in &shared.computers {
        assert_eq!(computer.history(), EMPTY);
        assert!(!computer.database_holds("Quiet"), "{}", computer.name);
        assert!(
            computer
                .files()
                .keys()
                .all(|file| file.ends_with(".deleted")),
            "{:?}",
            computer.files().keys()
        );
    }
    // The client brings an old file again, and a computer loses its database.
    for (file, text) in &old {
        shared.place(2, file, Some(text));
    }
    shared.computers[2].look();
    assert_eq!(shared.computers[2].history(), EMPTY);
    for place in 0..3 {
        shared.lose_database(place);
        shared.computers[place].look();
        assert_eq!(shared.computers[place].history(), EMPTY);
    }
}

#[test]
fn deleting_one_of_two_chats_that_parted_leaves_the_other() {
    for kept_first in [true, false] {
        let mut shared = two();
        for (place, text) in ["ann", "ben"].into_iter().enumerate() {
            shared.computers[place].say(1, &[text]);
            shared.look(place);
        }
        shared.rest();
        let rows = shared.computers[0].rows();
        let gone = rows
            .iter()
            .find(|row| (row.chat_id == id(1)) != kept_first)
            .unwrap_or_else(|| panic!("two chats"));
        let kept = rows
            .iter()
            .find(|row| row.id != gone.id)
            .unwrap_or_else(|| panic!("two chats"));
        let left = shared.computers[0].said(kept.id);
        let ann = &shared.computers[0];
        ann.delete(gone.id);
        shared.rest();
        // The other goes on, also on the computer where it is the one that was open.
        for computer in &shared.computers {
            assert_eq!(computer.said(computer.number(&kept.chat_id)), left);
        }
        let ben = &shared.computers[1];
        ben.say(ben.number(&kept.chat_id), &["on"]);
        shared.lose_database(0);
        shared.rest();
        let mut left: Vec<&str> = left.iter().map(String::as_str).collect();
        left.push("on");
        assert_eq!(everybodys(&shared), [shown("Plan", &left)]);
        assert_eq!(chat_ids(&shared.computers[0]).len(), 1);
    }
}

#[test]
fn a_mark_that_has_not_come_whole_changes_nothing_yet() {
    let mut shared = two();
    let ann = &shared.computers[0];
    ann.delete(1);
    shared.look(0);
    let mark = mark_of(ANN, &id(1));
    let text = shared.own_files(0)[&mark].clone();
    shared.place(1, &mark, Some(&text[..text.len() / 2]));
    let before = shared.computers[1].files();
    let ben = &shared.computers[1];
    ben.say(1, &["two"]);
    ben.look();
    assert_eq!(
        ben.files(),
        before,
        "it may be this chat, or one that parted"
    );
    assert_eq!(ben.history(), [shown("Plan", &["one", "two"])]);
    // An empty database does not take the chat in either.
    let empty = Computer::start(CAT, &ben.workspace);
    empty.look();
    assert_eq!(empty.history(), EMPTY);
    shared.place(1, &mark, Some(&text));
    for computer in [&shared.computers[1], &empty] {
        computer.look();
        assert_eq!(computer.history(), EMPTY);
    }
}

/// Only its first line came before the person deleted it: nothing of it is in the database, but
/// the chat is another computer's too.
#[test]
fn a_chat_that_is_empty_here_is_deleted_everywhere() {
    let mut shared = two();
    let log = log_of(ANN, &id(1));
    let head: String = shared.cloud[&log].split_inclusive('\n').take(1).collect();
    shared.lose_database(1);
    shared.place(1, &log, Some(&head));
    let ben = &shared.computers[1];
    ben.look();
    assert_eq!(ben.history(), [shown("Plan", &[])]);
    ben.delete(ben.number(&id(1)));
    ben.look();
    assert!(ben.files().contains_key(&mark_of(BEN, &id(1))));
    shared.pull(1, 100, 0);
    shared.rest();
    assert_eq!(everybodys(&shared), EMPTY);

    // One that no other computer has leaves nothing.
    let ann = &shared.computers[0];
    let unsaid = ann.chat(2, "New chat");
    ann.look();
    ann.delete(unsaid);
    let files = ann.files();
    ann.look();
    assert_eq!(ann.files(), files);
}

/// A log that is cut says less, and never what is not so: that the chat is another, that it goes
/// by another's name, or that there is no more of it.
#[test]
fn a_log_cut_anywhere_counts_as_far_as_it_can_be_read() {
    let shared = two();
    let ann = &shared.computers[0];
    ann.say(1, &["two", "three"]);
    ann.look();
    let log = log_of(ANN, &id(1));
    let text = ann.files()[&log].clone();
    let texts = ["one", "two", "three"];
    for cut in (0..text.len()).step_by(7).chain([text.len() - 1]) {
        let folder = Shared::new(&[BEN]);
        let ben = &folder.computers[0];
        ben.put(&log, &text[..cut]);
        ben.look();
        let read = text[..cut].matches("\"}]}").count();
        match ben.history().as_slice() {
            [] => assert_eq!(read, 0, "{cut}"),
            [chat] => assert_eq!(chat, &shown("Plan", &texts[..read]), "{cut}"),
            more => panic!("{cut}: {more:?}"),
        }
        ben.put(&log, &text);
        ben.look();
        assert_eq!(
            ben.history(),
            [shown("Plan", &texts)],
            "{cut}: the rest comes to the same chat"
        );
    }
}

/// Sync clients keep both of two files they cannot join, the second under a longer name.
#[test]
fn a_conflict_copy_is_the_computers_it_is_named_by() {
    let shared = two();
    let copy = |computer: &str| format!("{}/{computer} (conflicted copy).jsonl", id(1));
    let log = |computer: &Computer, name: &str| computer.files()[&log_of(name, &id(1))].clone();
    shared.computers[1].say(1, &["two"]);
    shared.look(1);
    let (anns, bens) = (
        log(&shared.computers[0], ANN),
        log(&shared.computers[1], BEN),
    );
    let ann = &shared.computers[0];
    ann.put(&copy(BEN), &bens);
    ann.put(&copy(ANN), &anns);
    ann.look();
    assert_eq!(ann.history(), [shown("Plan", &["one", "two"])]);
    ann.delete(1);
    ann.look();
    assert_eq!(
        ann.files().keys().collect::<Vec<_>>(),
        [&mark_of(ANN, &id(1))],
        "the person deleted it here"
    );
}

/// Ann's and Ben's computers have each gone on from the same chat, and both know both by now.
/// The id of the second one, which is Ben's (`ben` has the greater id).
fn parted() -> (Shared, String) {
    let mut shared = two();
    for (place, text) in ["ann", "ben"].into_iter().enumerate() {
        shared.computers[place].say(1, &[text]);
        shared.look(place);
    }
    shared.rest();
    let second = shared.computers[1].row(1).chat_id;
    assert_ne!(second, id(1));
    (shared, second)
}

/// Before the event that parts it has come, the second chat looks like the first one: whoever
/// took it for that would delete both with it.
#[test]
fn a_chat_that_has_not_come_to_where_it_parted_is_no_chat_yet() {
    let (shared, second) = parted();
    let log = log_of(BEN, &second);
    let text = shared.computers[1].files()[&log].clone();
    let upto =
        |text: &str, line: usize| -> String { text.split_inclusive('\n').take(line).collect() };
    let folder = Shared::new(&[CAT]);
    let cat = &folder.computers[0];
    for part in [
        upto(&text, 1),
        upto(&text, 2),
        text[..text.len() - 9].into(),
    ] {
        cat.put(&log, &part);
        cat.look();
        assert_eq!(cat.history(), EMPTY);
        assert_eq!(cat.files().len(), 1, "and nothing is written of it");
    }
    // The first one comes, and is deleted: that says nothing of the second.
    cat.put(
        &log_of(ANN, &id(1)),
        &shared.computers[0].files()[&log_of(ANN, &id(1))],
    );
    cat.look();
    assert_eq!(cat.history(), [shown("Plan", &["one", "ann"])]);
    cat.put(&log, &text);
    cat.look();
    assert_eq!(chat_ids(cat), BTreeSet::from([id(1), second.clone()]));
    cat.delete(cat.number(&second));
    cat.look();
    let mark = lines(&cat.files()[&mark_of(CAT, &second)]);
    assert_eq!(
        (&mark[0]["chat"], &mark[0]["kept"]),
        (&Value::from(second), &serde_json::json!([id(1)]))
    );
}

/// The log of this computer cannot be read just now, and holds the chat the person kept.
#[test]
fn a_log_that_is_not_read_whole_is_never_removed() {
    let mut shared = two();
    // Ben goes on, and does not know yet that Ann did too.
    shared.computers[1].say(1, &["ben"]);
    shared.look(1);
    shared.push(1, 100);
    shared.computers[0].say(1, &["ann"]);
    shared.look(0);
    shared.pull(0, 100, 0);
    shared.look(0);
    let ann = &shared.computers[0];
    assert_eq!(ann.history().len(), 2);
    ann.delete(ann.number(&id(1)));
    shared.look(0);
    let mark = mark_of(ANN, &id(1));
    let text = shared.own_files(0)[&mark].clone();
    // Ben's computer lost its database, and reads half of its own log when the mark comes.
    let log = log_of(BEN, &id(1));
    let whole = shared.own_files(1)[&log].clone();
    shared.place(1, &log, Some(&whole[..whole.len() - 9]));
    shared.place(1, &mark, Some(&text));
    shared.lose_database(1);
    let ben = &shared.computers[1];
    ben.look();
    assert!(ben.files().contains_key(&log), "it may say more");
    shared.place(1, &log, Some(&whole));
    let ben = &shared.computers[1];
    ben.look();
    assert_eq!(ben.history(), [shown("Plan", &["one", "ben"])]);
}

/// A turn goes on from the log it read when it began: what another computer added meanwhile would
/// stand between the question and its answer.
#[test]
fn a_chat_that_answers_is_added_to_when_its_turn_has_ended() {
    let mut shared = two();
    let ann = &shared.computers[0];
    locked(&ann.answering).insert(1);
    ann.say(1, &["ask"]);
    shared.look(0);
    shared.push(0, 100);
    shared.pull(1, 100, 0);
    shared.look(1);
    shared.computers[1].say(1, &["ben"]);
    shared.look(1);
    shared.push(1, 100);
    shared.pull(0, 100, 0);
    for _ in 0..2 {
        shared.look(0);
        assert_eq!(shared.computers[0].said(1), ["one", "ask"]);
    }
    let ann = &shared.computers[0];
    ann.say(1, &["reply"]);
    locked(&ann.answering).clear();
    shared.rest();
    assert_eq!(shared.computers[0].said(1), ["one", "ask", "reply"]);
    assert_eq!(
        everybodys(&shared),
        [
            shown("Plan", &["one", "ask", "ben"]),
            shown("Plan", &["one", "ask", "reply"])
        ]
    );
}

/// The chats that parted from one get their ids together. While one of them answers it keeps its
/// own, so a look that gave it to the other had two chats of one id, and a deletion took both.
#[test]
fn chats_that_parted_wait_together_for_a_turn() {
    let mut shared = Shared::new(&[ANN, BEN, CAT]);
    shared.computers[0].chat_with(1, "Plan", &["one"]);
    shared.rest();
    shared.computers[0].say(1, &["ben"]);
    shared.look(0);
    shared.push(0, 100);
    shared.pull(1, 100, 0);
    shared.look(1);
    shared.computers[1].say(1, &["more"]);
    shared.computers[2].say(1, &["ann"]);
    for place in [1, 2] {
        shared.look(place);
        shared.push(place, 100);
    }
    shared.pull(0, 100, 0);
    // The chat that answers is to go on, and Cat's gets the id it has now.
    locked(&shared.computers[0].answering).insert(1);
    for _ in 0..2 {
        shared.look(0);
        assert_eq!(
            shared.computers[0].history(),
            [shown("Plan", &["one", "ben"])]
        );
    }
    let ann = &shared.computers[0];
    locked(&ann.answering).clear();
    shared.look(0);
    let ann = &shared.computers[0];
    assert_eq!(ann.said(1), ["one", "ben", "more"]);
    assert_eq!(chat_ids(ann).len(), 2);
    ann.delete(ann.number(&id(1)));
    shared.rest();
    assert_eq!(
        everybodys(&shared),
        [shown("Plan", &["one", "ben", "more"])]
    );
}

#[test]
fn a_deletion_does_not_wait_for_the_turn_of_a_chat_that_parted() {
    let (mut shared, second) = parted();
    shared.computers[1].say(1, &["more"]);
    shared.look(1);
    shared.push(1, 100);
    shared.pull(0, 100, 0);
    let ann = &shared.computers[0];
    let row = ann.number(&second);
    locked(&ann.answering).insert(row);
    ann.delete(ann.number(&id(1)));
    shared.look(0);
    let ann = &shared.computers[0];
    let files: Vec<String> = ann.files().into_keys().collect();
    assert!(files.contains(&mark_of(ANN, &id(1))), "{files:?}");
    assert!(!files.contains(&log_of(ANN, &id(1))), "{files:?}");
    assert_eq!(ann.said(row), ["one", "ben"]);
    locked(&ann.answering).clear();
    shared.rest();
    assert_eq!(
        everybodys(&shared),
        [shown("Plan", &["one", "ben", "more"])]
    );
}

/// It ran in between, and kept nothing of the chats that the person still had.
#[test]
fn a_deletion_with_an_earlier_version_takes_no_other_chat_with_it() {
    let (mut shared, _) = parted();
    ok(shared.computers[0].conn().execute(
        "UPDATE agent_sessions SET deleted_at = 9 WHERE chat_id = ?1",
        [id(1)],
    ));
    shared.look(0);
    shared.rest();
    let [ann, ben] = &shared.computers[..] else {
        panic!("two computers")
    };
    assert_eq!(ann.history(), [shown("Plan", &["one", "ben"])]);
    assert_eq!(ben.history().len(), 2, "nobody is told");
    assert!(ann.files().keys().all(|file| !file.ends_with(".deleted")));
}

/// Both deletions reach a new computer late, and in either order, after the logs of before.
#[test]
fn two_chats_that_parted_are_deleted_in_any_order() {
    for first_first in [true, false] {
        let (shared, second) = parted();
        let old = shared.cloud.clone();
        let mut order = [id(1), second];
        if !first_first {
            order.reverse();
        }
        let ann = &shared.computers[0];
        for chat in &order {
            ann.delete(ann.number(chat));
            ann.look();
        }
        for late in [0, 1] {
            let folder = Shared::new(&[CAT]);
            let cat = &folder.computers[0];
            for (file, text) in &old {
                cat.put(file, text);
            }
            for chat in [&order[1 - late], &order[late]] {
                let mark = mark_of(ANN, chat);
                cat.look();
                cat.put(&mark, &ann.files()[&mark]);
            }
            cat.look();
            assert_eq!(cat.history(), EMPTY, "{first_first} {late}");
            assert!(!cat.database_holds("one"));
        }
        // The last mark covers the other chat too, which was deleted before it.
        if !first_first {
            let folder = Shared::new(&[CAT]);
            let cat = &folder.computers[0];
            for (file, text) in &old {
                cat.put(file, text);
            }
            cat.put(&mark_of(ANN, &id(1)), &ann.files()[&mark_of(ANN, &id(1))]);
            cat.look();
            assert_eq!(cat.history(), EMPTY);
        }
    }
}

/// What cannot be opened now may be readable a moment later: a file that a sync client holds, or
/// one whose rights came wrong.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_opened_is_not_written_over_and_stops_nobody() {
    use std::os::unix::fs::PermissionsExt;
    let shared = two();
    let ann = &shared.computers[0];
    let path = ann.path(&log_of(ANN, &id(1)));
    let rights = |mode: u32| {
        ok(std::fs::set_permissions(
            &path,
            std::fs::Permissions::from_mode(mode),
        ));
    };
    rights(0o000);
    if std::fs::read(&path).is_ok() {
        return; // The superuser opens everything.
    }
    ann.say(1, &["two"]);
    ann.chat_with(2, "Other", &["else"]);
    assert!(ann.path(&log_of(ANN, &id(2))).exists(), "the others go on");
    rights(0o600);
    assert_eq!(
        support::said(lines(&ann.files()[&log_of(ANN, &id(1))]).iter()),
        ["one"]
    );
    ann.look();
    assert_eq!(
        support::said(lines(&ann.files()[&log_of(ANN, &id(1))]).iter()),
        ["one", "two"]
    );
}

// Random runs: every computer writes, names, pins, deletes, looks, stops in the middle and loses
// its database, while the client brings files in any order and in part.

/// A chat of a run, as everybody must have it at the end.
type Held = (String, Vec<String>, (i64, String), (i64, bool));

#[derive(Default)]
struct Told {
    /// Histories that somebody wrote, with the chat each began as.
    words: Vec<(ChatId, Vec<String>)>,
    renames: Vec<(ChatId, (i64, String), Vec<String>)>,
    deletions: Vec<Deletion>,
}

/// A chat a person deleted, and what they still had, written down before the code is asked to.
struct Deletion {
    origin: ChatId,
    /// The words the chat began with, up to the one it has its id from.
    began: Vec<String>,
    /// The chats of the same origin beside it: what each began with, and all that was said in it.
    kept: Vec<(Vec<String>, Vec<String>)>,
}

impl Deletion {
    /// Whether a history goes with the chat: it goes on from where that began, and not on into one
    /// that was kept.
    fn takes(&self, origin: ChatId, said: &[String]) -> bool {
        let kept = |(began, _): &(Vec<String>, Vec<String>)| {
            began.len() > self.began.len() && said.starts_with(began)
        };
        self.origin == origin && said.starts_with(&self.began) && !self.kept.iter().any(kept)
    }
}

fn origin(row: &AgentSession) -> ChatId {
    let began = Some(&row.origin_id).filter(|origin| !origin.is_empty());
    chat_id(began.unwrap_or(&row.chat_id))
}

fn history(origin: ChatId, said: &[String]) -> History {
    let events: Vec<Map<String, Value>> = said
        .iter()
        .filter_map(|text| message(text).as_object().cloned())
        .collect();
    History::new(origin, &events)
}

impl Told {
    fn deleted(&self, origin: ChatId, said: &[String]) -> bool {
        let mut deletions = self.deletions.iter();
        deletions.any(|deletion| deletion.takes(origin, said))
    }
}

fn holds(shared: &Shared, place: usize) -> Vec<Held> {
    let computer = &shared.computers[place];
    let mut chats: Vec<Held> = computer
        .rows()
        .into_iter()
        .map(|row| {
            (
                row.chat_id,
                computer.said(row.id),
                (row.own_title_at, row.own_title),
                (row.pinned_at, row.pinned),
            )
        })
        .filter(|(_, said, title, pin)| !said.is_empty() || title.0 > 0 || pin.0 > 0)
        .collect();
    chats.sort();
    chats
}

fn delete(shared: &Shared, place: usize, row: &AgentSession, told: &mut Told) {
    let computer = &shared.computers[place];
    let words = |row: &AgentSession| -> (Vec<String>, Vec<String>) {
        let said = computer.said(row.id);
        let depth = history(origin(row), &said).depth(chat_id(&row.chat_id));
        let began = said.iter().take(depth.unwrap_or_default());
        (began.cloned().collect(), said)
    };
    let beside = computer.rows().into_iter();
    let kept = beside.filter(|other| other.id != row.id && origin(other) == origin(row));
    told.deletions.push(Deletion {
        origin: origin(row),
        began: words(row).0,
        kept: kept.map(|other| words(&other)).collect(),
    });
    computer.delete(row.id);
}

/// Stops the computer in the middle of a look: before any file was written, or before what was to
/// go was removed.
fn stopped_look(shared: &mut Shared, place: usize, all: bool) {
    let before = shared.own_files(place);
    shared.look(place);
    let after = shared.own_files(place);
    for (file, text) in &before {
        if all || !after.contains_key(file) {
            shared.place(place, file, Some(text));
        }
    }
    for file in after.keys().filter(|_| all) {
        if !before.contains_key(file) {
            shared.place(place, file, None);
        }
    }
    shared.restart(place);
}

fn step(shared: &mut Shared, told: &mut Told, made: &mut u64, clock: &mut i64, cuts: bool) {
    *clock += 1;
    let place = shared.random.below(shared.computers.len());
    let action = shared.random.below(100);
    let rows = shared.computers[place].rows();
    let chosen = rows.get(shared.random.below(rows.len())).cloned();
    match (action, chosen) {
        (..50, None) if *made < 2 => {
            *made += 1;
            shared.computers[place].chat(*made, "New chat");
        }
        (..36, Some(row)) => {
            // Its turn begins or ends.
            if shared.random.chance(30) {
                let mut answering = locked(&shared.computers[place].answering);
                if !answering.remove(&row.id) {
                    answering.insert(row.id);
                }
            }
            let text = if shared.random.chance(10) {
                "same".to_owned()
            } else {
                format!("w{clock};")
            };
            shared.computers[place].say(row.id, &[&text]);
            let said = shared.computers[place].said(row.id);
            told.words.push((origin(&row), said));
        }
        (36..44, Some(row)) => {
            // Clocks differ.
            let at = *clock + i64::try_from(shared.random.below(40)).unwrap_or_default() - 20;
            let computer = &shared.computers[place];
            computer.rename(row.id, &format!("t{clock};"), at);
            let row = computer.row(row.id);
            told.renames.push((
                origin(&row),
                (row.own_title_at, row.own_title),
                computer.said(row.id),
            ));
        }
        (44..48, Some(row)) => shared.computers[place].pin(row.id, !row.pinned, *clock),
        (48..53, Some(row)) => {
            let siblings = |row: &AgentSession| {
                let family = rows.iter().filter(|other| origin(other) == origin(row));
                family.count()
            };
            let parted: Vec<&AgentSession> = rows.iter().filter(|row| siblings(row) > 1).collect();
            let one = parted.get(shared.random.below(parted.len())).copied();
            if let Some(row) = one.or(shared.random.chance(25).then_some(&row)) {
                delete(shared, place, row, told);
            }
        }
        (53..72, _) => match shared.random.below(10) {
            0 => stopped_look(shared, place, true),
            1 => stopped_look(shared, place, false),
            _ => shared.look(place),
        },
        (72..84, _) => shared.push(place, 70),
        (84..97, _) => shared.pull(place, 60, if cuts { 25 } else { 0 }),
        (97, _) => {
            // Kition ends its turns, and brings what they said into the folder, before it stops.
            locked(&shared.computers[place].answering).clear();
            shared.look(place);
            shared.lose_database(place);
            shared.look(place);
        }
        (98.., _) if cuts => {
            // The computer's own logs may be damaged too.
            let own = shared.own_files(place);
            let logs: Vec<_> = own
                .iter()
                .filter(|(file, _)| file.ends_with(".jsonl"))
                .collect();
            if let Some((file, text)) = logs.get(shared.random.below(logs.len())) {
                let cut = shared.random.below(text.len());
                shared.place(place, file, Some(&text[..cut]));
            }
        }
        _ => {}
    }
    for computer in &shared.computers {
        assert_eq!(computer.workspace_id(), shared.computers[0].workspace_id());
    }
}

/// One run. Whether chats parted in it, and whether one was deleted while its sibling was kept.
fn run(names: &[&str], seed: u64) -> (bool, bool) {
    let cuts = !seed.is_multiple_of(3);
    let mut shared = Shared::new(names);
    shared.random = Random(seed);
    let (mut told, mut made, mut clock) = (Told::default(), 1, 100);
    // Everybody has the first chat.
    shared.computers[0].chat_with(1, "New chat", &["w0;"]);
    told.words.push((chat_id(&id(1)), vec!["w0;".into()]));
    shared.rest();
    for _ in 0..60 {
        step(&mut shared, &mut told, &mut made, &mut clock, cuts);
    }
    for computer in &shared.computers {
        locked(&computer.answering).clear();
    }
    shared.rest();

    let everybodys = holds(&shared, 0);
    for place in 1..names.len() {
        assert_eq!(holds(&shared, place), everybodys, "not the same everywhere");
    }
    let ids: BTreeSet<&String> = everybodys.iter().map(|(chat, ..)| chat).collect();
    assert_eq!(ids.len(), everybodys.len(), "two chats have one id");
    for (origin, said) in &told.words {
        let there = everybodys
            .iter()
            .any(|(_, held, ..)| held.starts_with(said));
        assert!(there || told.deleted(*origin, said), "{said:?} is lost");
    }
    // What the person still had goes with no deletion but its own.
    for (place, deletion) in told.deletions.iter().enumerate() {
        for (_, said) in &deletion.kept {
            let there = everybodys
                .iter()
                .any(|(_, held, ..)| held.starts_with(said));
            let mut others = told.deletions.iter().enumerate();
            let deleted =
                others.any(|(other, later)| other != place && later.takes(deletion.origin, said));
            assert!(there || deleted, "{said:?} went with another chat");
        }
    }
    let mut parted = false;
    let mut families: BTreeMap<ChatId, Vec<&Held>> = BTreeMap::new();
    for row in shared.computers[0].rows() {
        parted |= !row.origin_id.is_empty();
        let family = families.entry(origin(&row)).or_default();
        family.extend(everybodys.iter().filter(|(chat, ..)| *chat == row.chat_id));
    }
    for (origin, chats) in &families {
        let renames = || told.renames.iter().filter(move |(of, ..)| of == origin);
        for (_, said, title, _) in chats {
            assert!(!told.deleted(*origin, said), "{said:?} came back");
            let given = renames().any(|(_, given, then)| given == title && said.starts_with(then));
            // Of a cut log nobody knows after which words its name was given.
            assert!(
                title.0 == 0 || given || cuts,
                "{title:?} is another chat's name"
            );
        }
        let marked = told
            .deletions
            .iter()
            .any(|deletion| deletion.origin == *origin);
        if let ([(.., title, _)], false) = (&chats[..], marked) {
            let last = renames().map(|(_, title, _)| title.clone()).max();
            assert_eq!(*title, last.unwrap_or_default(), "the last title counts");
        }
    }
    let live: BTreeSet<&String> = everybodys.iter().flat_map(|(_, said, ..)| said).collect();
    for word in told.words.iter().flat_map(|(_, said)| said) {
        for computer in shared.computers.iter().filter(|_| !live.contains(word)) {
            // Nobody removes a log that is cut, for it may say more than can be read; but the
            // computer that wrote it does, with a chat that was deleted there.
            let may_stay = |file: &str, text: &str| {
                let (chat, name) = file.split_once('/').unwrap_or_default();
                let own = is_of(file, &computer.name) && computer.deletion(chat).is_some();
                name.ends_with(".jsonl") && !is_whole(text) && !own
            };
            let mut files = computer.files().into_iter();
            let there = files.any(|(file, text)| text.contains(word) && !may_stay(&file, &text));
            assert!(!there, "a file still says {word}");
            assert!(!computer.database_holds(word), "a database holds {word}");
        }
    }
    (
        parted,
        told.deletions
            .iter()
            .any(|deletion| !deletion.kept.is_empty()),
    )
}

/// The seeds are always the same ones, so a run that fails here fails again by itself: put its
/// seed alone in the range.
fn runs(names: &[&str]) {
    let (mut parted, mut kept, mut failed) = (0, 0, Vec::new());
    for seed in 0..40 {
        match std::panic::catch_unwind(|| run(names, seed)) {
            Ok((with_parted, with_kept)) => {
                parted += usize::from(with_parted);
                kept += usize::from(with_kept);
            }
            Err(_) => failed.push(seed),
        }
    }
    assert!(
        failed.is_empty(),
        "{} computers, seeds {failed:?}: each said why above",
        names.len()
    );
    assert!(
        parted > 0 && kept > 0,
        "{parted} {kept}: runs that show nothing"
    );
}

#[test]
fn two_computers_lose_nothing_and_bring_nothing_back_whatever_the_order() {
    runs(&[ANN, BEN]);
}

#[test]
fn three_computers_lose_nothing_and_bring_nothing_back_whatever_the_order() {
    runs(&[ANN, BEN, CAT]);
}
