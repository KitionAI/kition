//! The chats belong to the workspace, not to the path its folder has: a folder that was moved
//! brings them, and a copy has its own.

mod support;

use std::path::Path;
use std::time::Duration;

use kition_store::Db;
use kition_workspacestorage::start_mirroring;
use support::{ANN, BEN, Computer, EMPTY, copy, files, id, ok, put, shown};

fn move_to(from: &Path, to: &Path) {
    ok(std::fs::create_dir_all(to.parent().unwrap_or(to)));
    ok(std::fs::rename(from, to));
}

fn delete_all(computer: &Computer) {
    for row in computer.rows() {
        computer.delete(row.id);
    }
    computer.look();
}

#[test]
fn a_workspace_that_was_moved_or_renamed_brings_its_chats() {
    let disk = ok(tempfile::tempdir());
    let first = disk.path().join("Old/Notes");
    ok(std::fs::create_dir_all(&first));
    let mut ann = Computer::start(ANN, &first);
    let plan = ann.chat_with(1, "Plan", &["one"]);
    // This one is only in the database yet, and that one is deleted.
    let gone = ann.chat_with(2, "Gone", &["gone"]);
    ann.delete(gone);
    let unwritten = ann.chat(3, "Unwritten");
    ann.say(unwritten, &["late"]);
    let mut at = first;
    let workspace_id = ann.mirror.workspace_id().to_owned();
    // The folder is renamed, moved, and then the folder above it is renamed.
    for (from, to) in [
        ("Old/Notes", "Old/Diary"),
        ("Old/Diary", "New/Deep/Diary"),
        ("New/Deep", "New/Flat"),
    ] {
        move_to(&disk.path().join(from), &disk.path().join(to));
        at = match at.strip_prefix(disk.path().join(from)) {
            Ok(rest) if rest.as_os_str().is_empty() => disk.path().join(to),
            Ok(rest) => disk.path().join(to).join(rest),
            Err(_) => panic!("{} is not in {from}", at.display()),
        };
        ann = ann.restart_on(&at);
        ann.look();
        assert_eq!(ann.mirror.workspace_id(), workspace_id);
        assert_eq!(
            ann.history(),
            [shown("Plan", &["one"]), shown("Unwritten", &["late"])],
            "{to}"
        );
    }
    ann.say(plan, &["two"]);
    ann.look();
    assert_eq!(ann.said(plan), ["one", "two"], "in the same row");
    assert_eq!(files(&at).len(), 3, "two logs and a mark");
}

#[test]
fn a_copy_is_another_workspace() {
    let disk = ok(tempfile::tempdir());
    let (original, other) = (disk.path().join("Notes"), disk.path().join("Notes copy"));
    ok(std::fs::create_dir(&original));
    let ann = Computer::start(ANN, &original);
    ann.chat_with(1, "Plan", &["one"]);
    copy(&original, &other);
    let copied = ann.restart_on(&other);
    assert_ne!(copied.mirror.workspace_id(), ann.mirror.workspace_id());
    copied.look();
    let plan = [shown("Plan", &["one"])];
    assert_eq!(copied.history(), plan, "from its own files");
    // From here on each goes its own way.
    copied.say(copied.number(&id(1)), &["in the copy"]);
    copied.look();
    let ann = ann.restart_on(&original);
    ann.look();
    assert_eq!(ann.history(), plan);
    delete_all(&ann);
    let copied = copied.restart_on(&other);
    copied.look();
    assert_eq!(copied.history(), [shown("Plan", &["one", "in the copy"])]);
    assert_eq!(ann.restart_on(&original).history(), EMPTY);
}

/// The one case that cannot be told apart: the copy is opened while the original is not there.
/// It takes the rows; the original reads its chats from its files when it is back.
#[test]
fn a_copy_opened_while_the_original_is_away_leaves_it_whole() {
    let disk = ok(tempfile::tempdir());
    let (original, other) = (disk.path().join("Drive/Notes"), disk.path().join("Notes"));
    ok(std::fs::create_dir_all(&original));
    let ann = Computer::start(ANN, &original);
    ann.chat_with(1, "Plan", &["one"]);
    copy(&original, &other);
    let away = disk.path().join("away");
    ok(std::fs::rename(disk.path().join("Drive"), &away));
    let copied = ann.restart_on(&other);
    copied.look();
    let plan = [shown("Plan", &["one"])];
    assert_eq!(copied.history(), plan);
    ok(std::fs::rename(&away, disk.path().join("Drive")));
    let back = ann.restart_on(&original);
    back.look();
    assert_eq!(back.history(), plan);
    assert_ne!(back.mirror.workspace_id(), copied.mirror.workspace_id());
    let copied = copied.restart_on(&other);
    copied.look();
    assert_eq!(copied.history(), plan);
}

#[test]
fn another_workspace_at_the_same_path_has_its_own_chats() {
    let disk = ok(tempfile::tempdir());
    let (path, aside) = (disk.path().join("Notes"), disk.path().join("aside"));
    ok(std::fs::create_dir(&path));
    let ann = Computer::start(ANN, &path);
    ann.chat_with(1, "First's", &["one"]);
    ok(std::fs::rename(&path, &aside));
    ok(std::fs::create_dir(&path));
    let second = ann.restart_on(&path);
    second.look();
    assert_eq!(second.history(), EMPTY);
    second.chat_with(2, "Second's", &["two"]);
    assert_eq!(second.history(), [shown("Second's", &["two"])]);
    // The first one's chats wait for it, wherever it is opened again.
    let first = second.restart_on(&aside);
    first.look();
    assert_eq!(first.history(), [shown("First's", &["one"])]);
    assert_eq!(files(&aside).len(), 1);
}

/// A manifest that was damaged is made anew, and a sync client may bring another one: the folder
/// is the same, and so are its chats.
#[test]
fn a_new_manifest_in_the_same_folder_keeps_the_chats() {
    let workspace = ok(tempfile::tempdir());
    let ann = Computer::start(ANN, workspace.path());
    let chat = ann.chat_with(1, "Plan", &["one"]);
    ann.say(chat, &["two"]);
    ok(std::fs::write(
        workspace.path().join(".kition/workspace.json"),
        "{",
    ));
    let again = ann.restart_on(workspace.path());
    again.look();
    assert_ne!(again.mirror.workspace_id(), ann.mirror.workspace_id());
    assert_eq!(again.history(), [shown("Plan", &["one", "two"])]);
    assert_eq!(again.said(chat), ["one", "two"], "in the same row");
}

#[test]
fn a_new_manifest_checks_each_chat_folder() {
    let disk = ok(tempfile::tempdir());
    let (path, old) = (disk.path().join("Notes"), disk.path().join("Old"));
    ok(std::fs::create_dir(&path));
    let ann = Computer::start(ANN, &path);
    let here = ann.chat_with(1, "Here", &["one"]);
    let away = ann.chat_with(2, "Away", &["two"]);
    let earlier = ann.chat_with(3, "Earlier", &["three"]);
    // Two generations of rows at this path. Only the first and third folders come along.
    ok(ann.conn().execute(
        "UPDATE agent_sessions SET workspace_id = '1111111111111111' WHERE id = ?1",
        [earlier],
    ));
    ann.say(here, &["later"]);
    ann.say(away, &["private"]);
    ann.say(earlier, &["also later"]);
    move_to(&path, &old);
    for chat in [1, 3] {
        copy(&support::agents(&old).join(id(chat)), &ann.path(&id(chat)));
    }
    let again = ann.restart_on(&path);
    again.look();
    assert_eq!(
        again.history(),
        [
            shown("Earlier", &["three", "also later"]),
            shown("Here", &["one", "later"]),
        ]
    );
    assert_eq!(again.number(&id(1)), here);
    assert_eq!(again.number(&id(3)), earlier);
    assert!(!again.path(&id(2)).exists());
    assert_eq!(again.row(away).workspace_id, ann.workspace_id());
    let back = again.restart_on(&old);
    back.look();
    assert_eq!(back.number(&id(2)), away);
    assert_eq!(back.said(away), ["two", "private"]);
}

#[test]
fn a_new_manifest_with_two_rows_for_one_folder_reads_its_files() {
    let workspace = ok(tempfile::tempdir());
    let ann = Computer::start(ANN, workspace.path());
    let first = ann.chat_with(1, "Plan", &["one"]);
    ann.say(first, &["first"]);
    let second = ann.chat(1, "Plan");
    ann.say(second, &["one", "second"]);
    ok(ann.conn().execute(
        "UPDATE agent_sessions SET workspace_id = '2222222222222222' WHERE id = ?1",
        [second],
    ));
    ok(std::fs::remove_file(
        workspace.path().join(".kition/workspace.json"),
    ));
    let again = ann.restart_on(workspace.path());
    again.look();
    assert_eq!(again.history(), [shown("Plan", &["one"])]);
    assert_eq!(again.said(first), ["one", "first"]);
    assert_eq!(again.said(second), ["one", "second"]);
}

#[test]
fn a_late_chat_folder_keeps_deletions_and_new_messages_after_a_new_manifest() {
    let disk = ok(tempfile::tempdir());
    let path = disk.path().join("Notes");
    ok(std::fs::create_dir(&path));
    let ann = Computer::start(ANN, &path);
    ann.chat_with(1, "Here", &["one"]);
    let gone = ann.chat_with(2, "Gone", &["deleted words"]);
    let plan = ann.chat_with(3, "Plan", &["first"]);
    let late = disk.path().join("Late");
    for chat in [2, 3] {
        move_to(&ann.path(&id(chat)), &late.join(id(chat)));
    }
    ann.delete(gone);
    ann.say(plan, &["latest"]);
    ok(std::fs::write(path.join(".kition/workspace.json"), "{"));

    let again = ann.restart_on(&path);
    again.look();
    assert_ne!(again.workspace_id(), ann.workspace_id());
    assert_eq!(again.history(), [shown("Here", &["one"])]);
    assert_eq!(again.row(plan).workspace_id, ann.workspace_id());
    assert!(!again.path(&id(3)).exists());

    move_to(&late.join(id(2)), &again.path(&id(2)));
    ok(again.mirror.look_for_news());
    assert!(!again.database_holds("deleted words"));
    assert_eq!(again.row(gone).workspace_id, again.workspace_id());
    assert!(again.path(&format!("{}/{ANN}.deleted", id(2))).is_file());

    let back = again.restart_on(&path);
    move_to(&late.join(id(3)), &back.path(&id(3)));
    back.look();
    assert_eq!(back.number(&id(3)), plan);
    let kept = [shown("Here", &["one"]), shown("Plan", &["first", "latest"])];
    assert_eq!(back.history(), kept);
    let ben = Computer::start(BEN, &path);
    ben.look();
    assert_eq!(ben.history(), kept);
}

#[test]
fn a_late_chat_folder_in_another_workspace_at_the_same_path_gets_only_its_files() {
    let disk = ok(tempfile::tempdir());
    let (path, moved) = (disk.path().join("Notes"), disk.path().join("Moved"));
    ok(std::fs::create_dir(&path));
    let ann = Computer::start(ANN, &path);
    ann.chat_with(1, "Here", &["one"]);
    let plan = ann.chat_with(2, "Plan", &["first"]);
    ann.say(plan, &["private"]);
    let late = disk.path().join("Late");
    move_to(&ann.path(&id(2)), &late);
    ok(std::fs::write(path.join(".kition/workspace.json"), "{"));
    let again = ann.restart_on(&path);
    again.look();
    move_to(&path, &moved);

    copy(&late, &support::agents(&path).join(id(2)));
    let other = again.restart_on(&path);
    other.look();
    assert_eq!(other.history(), [shown("Plan", &["first"])]);
    assert_eq!(other.row(plan).workspace_id, ann.workspace_id());

    let back = other.restart_on(&moved);
    move_to(&late, &back.path(&id(2)));
    back.look();
    assert_eq!(back.number(&id(2)), plan);
    assert_eq!(back.said(plan), ["first", "private"]);
}

/// The folder of a chat came, and the workspace was copied before it looked again.
#[test]
fn a_copy_of_a_workspace_that_waits_for_its_chats_gets_only_their_files() {
    for moved in [false, true] {
        copies_a_waiting_workspace(moved);
    }
}

/// `moved`: the workspace has another place by then.
fn copies_a_waiting_workspace(moved: bool) {
    let disk = ok(tempfile::tempdir());
    let (mut path, copied) = (disk.path().join("Notes"), disk.path().join("Copy"));
    ok(std::fs::create_dir(&path));
    let ann = Computer::start(ANN, &path);
    let plan = ann.chat_with(1, "Plan", &["first"]);
    let late = disk.path().join("Late");
    move_to(&ann.path(&id(1)), &late);
    ann.say(plan, &["private"]);
    ok(std::fs::write(path.join(".kition/workspace.json"), "{"));
    let mut again = ann.restart_on(&path);
    again.look();
    assert_eq!(again.history(), EMPTY);
    if moved {
        let old = std::mem::replace(&mut path, disk.path().join("Moved"));
        move_to(&old, &path);
        again = again.restart_on(&path);
        again.look();
        assert_eq!(again.history(), EMPTY);
    }

    move_to(&late, &again.path(&id(1)));
    copy(&path, &copied);
    let other = again.restart_on(&copied);
    other.look();
    assert_ne!(other.workspace_id(), again.workspace_id());
    assert_eq!(other.history(), [shown("Plan", &["first"])]);

    let back = other.restart_on(&path);
    back.look();
    assert_eq!(back.workspace_id(), again.workspace_id());
    assert_eq!(back.number(&id(1)), plan);
    assert_eq!(back.said(plan), ["first", "private"]);
}

#[test]
fn a_workspace_opens_and_retries_listing_its_chats() {
    let disk = ok(tempfile::tempdir());
    let path = disk.path().join("Notes");
    ok(std::fs::create_dir(&path));
    let ann = Computer::start(ANN, &path);
    let plan = ann.chat_with(1, "Plan", &["first"]);
    let gone = ann.chat_with(2, "Gone", &["deleted words"]);
    ann.say(plan, &["latest"]);
    ann.delete(gone);
    ok(std::fs::write(path.join(".kition/workspace.json"), "{"));

    // A file in the way makes listing fail even with full permissions.
    let agents = support::agents(&path);
    let away = disk.path().join("Away");
    move_to(&agents, &away);
    ok(std::fs::write(&agents, "in the way"));
    let again = ann.restart_on(&path);
    assert!(again.mirror.look_for_news().is_err());
    assert_eq!(again.history(), EMPTY);
    let new = again.chat(3, "New");
    again.say(new, &["now"]);
    assert!(again.mirror.look().is_err());
    assert_eq!(again.history(), [shown("New", &["now"])]);
    assert_eq!(ok(std::fs::read_to_string(&agents)), "in the way");

    ok(std::fs::remove_file(&agents));
    move_to(&away, &agents);
    again.look();
    assert_eq!(again.number(&id(1)), plan);
    assert_eq!(
        again.history(),
        [shown("New", &["now"]), shown("Plan", &["first", "latest"])]
    );
    assert!(!again.database_holds("deleted words"));
    assert_eq!(again.row(gone).workspace_id, again.workspace_id());
}

/// The first list of chats must have what other computers did; the rest follows by itself, and a
/// chat that cannot be kept stops neither the others nor the mirroring.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mirroring_goes_on_when_a_chat_cannot_be_kept() {
    let workspace = ok(tempfile::tempdir());
    let ben = Computer::start(BEN, workspace.path());
    ben.chat_with(1, "Ben's", &["one"]);
    let ann = Computer::start_with(ANN, workspace.path(), ok(Db::open_in_memory()));
    // A file stands where the folder of the chat 2 should be.
    let broken = ann.chat(2, "Broken");
    ann.say(broken, &["two"]);
    ok(std::fs::write(
        support::agents(workspace.path()).join(id(2)),
        "in the way",
    ));
    put(workspace.path(), &format!("{}/{BEN}.jsonl", id(9)), "{");
    start_mirroring(ann.mirror.clone());
    assert!(ann.history().contains(&shown("Ben's", &["one"])), "at once");
    for number in 3..6 {
        let chat = ann.chat(number, "Fine");
        ann.say(chat, &["three"]);
        let log = ann.path(&format!("{}/{ANN}.jsonl", id(number)));
        for _ in 0..500 {
            if log.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(log.exists(), "the chat {number} was not written");
    }
    assert_eq!(ann.said(broken), ["two"]);
}

#[test]
fn a_folder_that_is_no_longer_the_workspace_is_left_alone() {
    let disk = ok(tempfile::tempdir());
    let (notes, away) = (disk.path().join("Notes"), disk.path().join("Away"));
    ok(std::fs::create_dir(&notes));
    let ann = Computer::start(ANN, &notes);
    let chat = ann.chat_with(1, "Plan", &["one"]);
    ann.say(chat, &["two"]);
    move_to(&notes, &away);
    assert!(ann.mirror.look().is_err());
    assert!(!notes.exists(), "the folder is not made again");
    // Another workspace comes to its place.
    ok(std::fs::create_dir(&notes));
    let ben = Computer::start(BEN, &notes);
    ben.chat_with(2, "Theirs", &["else"]);
    let theirs = files(&notes);
    assert!(ann.mirror.look_for_news().is_err());
    assert!(ann.mirror.look().is_err());
    assert_eq!(files(&notes), theirs, "nothing is written there");
    assert_eq!(ann.history(), [shown("Plan", &["one", "two"])]);
    // The workspace comes back.
    ok(std::fs::remove_dir_all(&notes));
    move_to(&away, &notes);
    ann.look();
    let log = files(&notes)[&format!("{}/{ANN}.jsonl", id(1))].clone();
    assert!(log.contains("two"), "{log}");
}
