// Copied from kition-sdk crates/kition-kits/tests/password.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
//! `regressions/issue-open-with-a-password`: a file that is encrypted, opened headless against the
//! mock kit, whose files that start with `LOCKED <password>` open with that password only.
//!
//! - An agent that meets one is told that it needs a password and where the person gives it; no
//!   answer holds a password.
//! - Nothing that holds its content is kept beside it, where anybody could read it (document-data
//!   standard D21): no comments, no KDM state, no draft. What was kept before it had a password is
//!   not brought in and not written over.
//!
//! The kit stands in for the mock through a shell-script launcher, so these tests run on Unix.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use kition_kits::{Caller, KitDefinition, KitError, KitManager, PASSWORD_VARIABLE};
use serde_json::{Map, Value, json};

#[path = "support/binary.rs"]
mod binary;

fn manifest() -> Value {
    serde_json::from_str(&include_str!("support/example.json").replace("example", "vault")).unwrap()
}

fn kit(manifest: &Value) -> &'static KitDefinition {
    KitDefinition::from_manifest(manifest).unwrap_or_else(|error| panic!("{error}"))
}

struct Fixture {
    kits: KitManager,
    workspace: tempfile::TempDir,
    _bin: tempfile::TempDir,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        Self::with(files, &manifest(), "1")
    }

    /// The kit of `manifest`, its mock run with `KITION_KIT_MOCK_THREADS=<threads>`.
    fn with(files: &[(&str, &str)], manifest: &Value, threads: &str) -> Self {
        let mock = binary::mock_binary().expect("build kition-kit-mock first (cargo build -p kition-kit-mock)");
        let bin = tempfile::tempdir().unwrap();
        let executable = bin.path().join("kition-vault");
        let env = format!(
            "KITION_KIT_MOCK_AS=kit.vault:vault KITION_KIT_MOCK_VERSION=0.1.0 KITION_KIT_MOCK_KDM_STATE=full KITION_KIT_MOCK_PROTECTS=1 KITION_KIT_MOCK_THREADS={threads}"
        );
        std::fs::write(&executable, format!("#!/bin/sh\n{env} exec '{}' \"$@\"\n", mock.display())).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let workspace = tempfile::tempdir().unwrap();
        for (file, text) in files {
            std::fs::write(workspace.path().join(file), text).unwrap();
        }
        let root = std::fs::canonicalize(workspace.path()).unwrap();
        let kits = KitManager::new(Some(root), vec![(kit(manifest), Some(executable))]).with_headless_drafts();
        Self { kits, workspace, _bin: bin }
    }

    fn file(&self, path: &str) -> PathBuf {
        self.workspace.path().join(path)
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.file(path)).unwrap()
    }

    /// A tool's answer, or its error as the agent reads it.
    async fn tool(&self, kits: &KitManager, tool: &str, input: Value) -> Result<Value, Value> {
        match kition_kits::tools::call(kits, tool, &input).await {
            Some(Ok(output)) => Ok(output.output),
            Some(Err(error)) => Err(error.structured()),
            None => panic!("{tool} is not a kit tool"),
        }
    }

    /// Opens `path` with `password`, adds the comment `body` and a word, and saves.
    async fn comment_and_save(&self, path: &str, password: Option<&str>, body: &str) {
        let opened = match password {
            Some(password) => self.kits.open_with_password(Caller::User, path, password).await,
            None => self.kits.open(Caller::User, path).await,
        };
        let view = opened.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(view.encrypted, password.is_some());
        for (command, name, value) in [("comment.add", "body", body), ("text.append", "text", " more")] {
            let params = Map::from_iter([(name.to_owned(), json!(value))]);
            self.kits.execute(Caller::Agent, "kit.vault", &view.document_id, command, params).await.unwrap_or_else(|error| panic!("{error}"));
        }
        let saved = self.kits.save(Caller::Agent, "kit.vault", &view.document_id).await.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(saved.warnings, Vec::<String>::new());
    }

    /// The files kept beside `path` that hold its content: its state, comments, history and drafts.
    fn kept(&self, path: &str) -> Vec<String> {
        let store = kition_document_store::DocumentStore::new(std::fs::canonicalize(self.workspace.path()).unwrap());
        let Some(file_id) = store.file_id(path).unwrap() else { return Vec::new() };
        let folder = self.file(".kition/data").join(file_id);
        ["state.bin", "comments.json", "history.json", "drafts/draft.json", "drafts/draft.kdm", "drafts/draft.vault"]
            .into_iter()
            .filter(|part| folder.join(part).exists())
            .map(str::to_owned)
            .collect()
    }

    /// The copies kept of `path` as it was before a save replaced it.
    fn originals(&self, path: &str) -> usize {
        let store = kition_document_store::DocumentStore::new(std::fs::canonicalize(self.workspace.path()).unwrap());
        store.originals(path).unwrap().list().unwrap().len()
    }

    fn comments(&self, path: &str) -> String {
        let store = kition_document_store::DocumentStore::new(std::fs::canonicalize(self.workspace.path()).unwrap());
        let file_id = store.file_id(path).unwrap().unwrap();
        String::from_utf8(store.read_comments(&file_id).unwrap().unwrap()).unwrap()
    }
}

#[tokio::test]
async fn an_agent_is_told_where_a_password_is_given() {
    let f = Fixture::new(&[("a.vault", "LOCKED tiger\nthe plan"), ("torn.vault", "LOCKED tiger\nTORN")]);
    let inspect = |path: &str| json!({ "path": path });

    let needed = f.tool(&f.kits, "vault_inspect", inspect("a.vault")).await.unwrap_err();
    assert_eq!(needed["error"]["code"], "password-required", "{needed}");
    assert!(needed["error"]["message"].as_str().unwrap().contains(PASSWORD_VARIABLE), "{needed}");
    assert_eq!(needed["error"]["retryable"], Value::Null, "the same call fails again: {needed}");

    let wrong = f.kits.clone().with_password("lion");
    let refused = f.tool(&wrong, "vault_inspect", inspect("a.vault")).await.unwrap_err();
    assert_eq!(refused["error"]["code"], "password-incorrect", "{refused}");
    assert!(!refused.to_string().contains("lion") && !refused.to_string().contains("tiger"), "{refused}");

    let right = f.kits.clone().with_password("tiger");
    let read = f.tool(&right, "vault_inspect", inspect("a.vault")).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(read.to_string().contains("the plan") && !read.to_string().contains("tiger"), "{read}");
    let step = json!({ "command": "text.append", "params": { "text": " B" } });
    let ran = f.tool(&right, "vault_run", json!({ "path": "a.vault", "steps": [step] })).await.unwrap_or_else(|error| panic!("{error}"));
    assert!(!ran.to_string().contains("tiger"), "{ran}");
    assert_eq!(f.read("a.vault"), "LOCKED tiger\nthe plan B", "saved under its password");
    // A damaged file is not taken for a wrong password.
    let torn = f.tool(&right, "vault_inspect", inspect("torn.vault")).await.unwrap_err();
    assert_eq!(torn["error"]["code"], "unsupported", "{torn}");
    // The variable is this process's: no kit is started with it.
    assert!(!kition_kit_host::kit_home::passes(PASSWORD_VARIABLE));
    f.kits.shutdown().await;
}

#[tokio::test]
async fn nothing_that_holds_the_content_is_kept_beside_an_encrypted_file() {
    let f = Fixture::new(&[("open.vault", "the plan"), ("a.vault", "LOCKED tiger\nthe plan")]);
    f.comment_and_save("open.vault", None, "Why?").await;
    assert_eq!(f.kept("open.vault"), ["comments.json"], "a file anybody opens keeps them");

    f.comment_and_save("a.vault", Some("tiger"), "Why?").await;
    assert_eq!(f.kept("a.vault"), Vec::<String>::new());
    let step = json!({ "command": "text.append", "params": { "text": " drafted" } });
    let refused = f.tool(&f.kits, "vault_run", json!({ "path": "a.vault", "draft": true, "steps": [step] })).await.unwrap_err();
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
    assert!(refused["error"]["message"].as_str().unwrap().contains("password"), "{refused}");
    assert_eq!(f.kept("a.vault"), Vec::<String>::new());
    assert_eq!(f.read("a.vault"), "LOCKED tiger\nthe plan more");

    // Saved under another name it is encrypted as well, and opens again with the same password.
    let view = f.kits.open(Caller::User, "a.vault").await.unwrap_or_else(|error| panic!("{error}"));
    f.kits.save_as(Caller::User, "kit.vault", &view.document_id, "b.vault", None).await.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(f.read("b.vault"), "LOCKED tiger\nthe plan more");
    assert!(f.kits.open(Caller::User, "b.vault").await.unwrap_or_else(|error| panic!("{error}")).encrypted);
    assert_eq!(f.kept("b.vault"), Vec::<String>::new());
    f.kits.shutdown().await;
}

#[tokio::test]
async fn what_was_kept_before_a_file_had_a_password_is_left_as_it_is() {
    let f = Fixture::new(&[("a.vault", "the plan")]);
    f.comment_and_save("a.vault", None, "Before").await;
    let before = f.comments("a.vault");
    assert!(before.contains("Before"));
    let step = json!({ "command": "text.append", "params": { "text": " drafted" } });
    f.tool(&f.kits, "vault_run", json!({ "path": "a.vault", "draft": true, "steps": [step] })).await.unwrap_or_else(|error| panic!("{error}"));

    // Another program encrypts the file.
    std::fs::write(f.file("a.vault"), "LOCKED tiger\nanother plan").unwrap();
    let refused = f.kits.open(Caller::User, "a.vault").await.unwrap_err();
    assert!(matches!(refused, KitError::Kit { reason: Some(kition_kit_process_protocol::ErrorReason::PasswordRequired), .. }), "{refused}");
    f.comment_and_save("a.vault", Some("tiger"), "After").await;
    assert_eq!(f.comments("a.vault"), before, "neither written over nor added to");
    // The draft of the file anybody opened does not take the encrypted file's place.
    let merge = kition_kits::drafts::merge(&f.kits, "a.vault", true, None).await.unwrap_err();
    assert!(merge.message.contains("password"), "{}", merge.message);
    assert_eq!(f.read("a.vault"), "LOCKED tiger\nanother plan more");
    f.kits.shutdown().await;
}

/// regressions/issue-encrypted-stored-data: another program made the file, so its first save here keeps it
/// as it was. The save that gives it a password does not: anybody could read the copy. One that had a
/// password is kept as any other.
#[tokio::test]
async fn the_save_that_protects_a_file_keeps_no_copy_of_it_in_the_clear() {
    let f = Fixture::new(&[("a.vault", "the plan"), ("b.vault", "the plan"), ("c.vault", "LOCKED tiger\nthe plan")]);
    let kits = f.kits.clone().with_password("tiger");
    for (path, command, params, kept) in [
        ("a.vault", "text.append", json!({ "text": " more" }), 1),
        ("b.vault", "file.protect", json!({ "password": "tiger" }), 0),
        ("c.vault", "text.append", json!({ "text": " more" }), 1),
    ] {
        let id = kits.open(Caller::User, path).await.unwrap_or_else(|error| panic!("{error}")).document_id;
        let params = params.as_object().unwrap().clone();
        f.kits.execute(Caller::User, "kit.vault", &id, command, params).await.unwrap_or_else(|error| panic!("{error}"));
        f.kits.save(Caller::User, "kit.vault", &id).await.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(f.originals(path), kept, "{path}");
    }
    assert_eq!(f.read("b.vault"), "LOCKED tiger\nthe plan");
    f.kits.shutdown().await;
}

/// regressions/issue-draft-takes-no-password: a draft is stored where anybody can read it, so a command
/// that protects it is refused and leaves the stored draft, and the next edit, without a password.
#[tokio::test]
async fn a_draft_takes_no_password() {
    let f = Fixture::new(&[("a.vault", "the plan")]);
    let run = |command: &str, params: Value| json!({ "path": "a.vault", "draft": true, "steps": [{ "command": command, "params": params }] });
    f.tool(&f.kits, "vault_run", run("text.append", json!({ "text": " drafted" }))).await.unwrap_or_else(|error| panic!("{error}"));
    let store = kition_document_store::DocumentStore::new(std::fs::canonicalize(f.workspace.path()).unwrap());
    let stored = f.file(".kition/data").join(store.file_id("a.vault").unwrap().unwrap()).join("drafts/draft.kdm");
    let before = std::fs::read(&stored).unwrap();

    let refused = f.tool(&f.kits, "vault_run", run("file.protect", json!({ "password": "tiger" }))).await.unwrap_err();
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
    assert!(refused["error"]["message"].as_str().unwrap().contains("password") && !refused.to_string().contains("tiger"), "{refused}");
    assert_eq!(std::fs::read(&stored).unwrap(), before);
    f.tool(&f.kits, "vault_run", run("text.append", json!({ "text": " again" }))).await.unwrap_or_else(|error| panic!("{error}"));
    kition_kits::drafts::merge(&f.kits, "a.vault", false, None).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(f.read("a.vault"), "the plan drafted again");
    f.kits.shutdown().await;
}

/// regressions/issue-draft-over-a-locked-file: the kit has to open the file as one that needs no password
/// before a draft replaces it. One it does not read (encrypted in another way, damaged) may be protected.
#[tokio::test]
async fn a_draft_is_not_merged_over_a_file_that_does_not_open() {
    let f = Fixture::new(&[("a.vault", "the plan")]);
    let step = json!({ "command": "text.append", "params": { "text": " drafted" } });
    f.tool(&f.kits, "vault_run", json!({ "path": "a.vault", "draft": true, "steps": [step] })).await.unwrap_or_else(|error| panic!("{error}"));
    for theirs in ["SEALED, and nobody knows how", "LOCKED tiger\nTORN", "LOCKED tiger\nanother plan"] {
        std::fs::write(f.file("a.vault"), theirs).unwrap();
        for password in ["", "tiger"] {
            let kits = f.kits.clone().with_password(password);
            assert!(kition_kits::drafts::merge(&kits, "a.vault", true, None).await.is_err(), "{theirs}");
            assert_eq!(f.read("a.vault"), theirs);
        }
    }
    std::fs::write(f.file("a.vault"), "another plan").unwrap();
    kition_kits::drafts::merge(&f.kits, "a.vault", true, None).await.unwrap_or_else(|error| panic!("{}", error.message));
    assert_eq!(f.read("a.vault"), "the plan drafted");
    f.kits.shutdown().await;
}

/// regressions/issue-password-of-an-open-document: a password given for a file that is open already has to
/// open it, and is kept only then; one that is kept and no longer opens the file gives way to the next.
#[tokio::test]
async fn a_password_given_for_an_open_file_has_to_open_it() {
    use kition_kit_process_protocol::ErrorReason::PasswordIncorrect;
    let wrong = |error: KitError| matches!(error, KitError::Kit { reason: Some(PasswordIncorrect), .. });
    let f = Fixture::new(&[("a.vault", "LOCKED tiger\nthe plan")]);
    let open = |password: &'static str| f.kits.open_with_password(Caller::User, "a.vault", password);
    open("tiger").await.unwrap_or_else(|error| panic!("{error}"));
    assert!(wrong(open("lion").await.unwrap_err()), "a typo is told, also while the file is open");
    f.kits.shutdown().await;
    f.kits.open(Caller::User, "a.vault").await.unwrap_or_else(|error| panic!("the one that opened it is still kept: {error}"));

    // Another program gives the file another password.
    std::fs::write(f.file("a.vault"), "LOCKED lion\nthe plan, changed").unwrap();
    assert!(wrong(f.kits.open(Caller::User, "a.vault").await.unwrap_err()));
    open("lion").await.unwrap_or_else(|error| panic!("{error}"));
    std::fs::write(f.file("a.vault"), "LOCKED zebra\nthe plan, changed again").unwrap();
    let every = f.kits.clone().with_password("zebra");
    assert!(every.open(Caller::User, "a.vault").await.unwrap_or_else(|error| panic!("the one for every file is tried too: {error}")).encrypted);
    f.kits.shutdown().await;
}

/// A format that holds no comments: those of an encrypted document are in the open document alone. A save
/// says that they were not kept, they stay when the file is read again, and a host that stops says that
/// they are lost, also when the document did not take them back.
#[tokio::test]
async fn comments_an_encrypted_file_has_no_place_for_are_told_and_never_stored() {
    let mut manifest = manifest();
    manifest["collaboration"] = json!({ "comments": { "home": [".vault"] } });
    for refused in [false, true] {
        let signals = tempfile::tempdir().unwrap();
        let refuse = signals.path().join("refuse");
        let f = Fixture::with(&[("a.vault", "LOCKED tiger\nthe plan")], &manifest, &format!("refuse:{}", refuse.display()));
        let id = f.kits.open_with_password(Caller::User, "a.vault", "tiger").await.unwrap_or_else(|error| panic!("{error}")).document_id;
        let params = Map::from_iter([("body".to_owned(), json!("Why?"))]);
        f.kits.execute(Caller::Agent, "kit.vault", &id, "comment.add", params).await.unwrap_or_else(|error| panic!("{error}"));
        let saved = f.kits.save(Caller::Agent, "kit.vault", &id).await.unwrap_or_else(|error| panic!("{error}"));
        assert!(saved.warnings.iter().any(|warning| warning.contains("opens with a password")), "{:?}", saved.warnings);

        if refused {
            std::fs::write(&refuse, "").unwrap();
        }
        std::fs::write(f.file("a.vault"), "LOCKED tiger\nthe plan, changed elsewhere").unwrap();
        let again = f.kits.open(Caller::User, "a.vault").await;
        assert_eq!(again.is_err(), refused, "{:?}", again.err().map(|error| error.to_string()));
        if !refused {
            let listed = f.kits.execute(Caller::User, "kit.vault", &id, "comment.list", Map::new()).await.unwrap_or_else(|error| panic!("{error}"));
            assert!(listed.result.is_some_and(|list| list.to_string().contains("Why?")), "they stay in the document read again");
        }
        assert_eq!(f.kept("a.vault"), Vec::<String>::new(), "refused {refused}");

        let lost = f.kits.shutdown().await;
        assert!(lost.len() == 1 && lost[0].contains("comments of `a.vault`") && lost[0].contains("password"), "refused {refused}: {lost:?}");
        assert_eq!(f.kept("a.vault"), Vec::<String>::new(), "refused {refused}");
        assert_eq!(f.read("a.vault"), "LOCKED tiger\nthe plan, changed elsewhere");
    }
}

/// regressions/issue-encrypted-stored-data: the comments of an encrypted document that no save kept do not
/// go into the file that is there now, when it opens without a password: beside it anybody could read them.
#[tokio::test]
async fn comments_of_an_encrypted_file_do_not_pass_to_a_plain_one() {
    let mut manifest = manifest();
    manifest["collaboration"] = json!({ "comments": { "home": [".vault"] } });
    let f = Fixture::with(&[("a.vault", "LOCKED tiger\nthe plan")], &manifest, "1");
    let id = f.kits.open_with_password(Caller::User, "a.vault", "tiger").await.unwrap_or_else(|error| panic!("{error}")).document_id;
    let params = Map::from_iter([("body".to_owned(), json!("Why?"))]);
    f.kits.execute(Caller::Agent, "kit.vault", &id, "comment.add", params).await.unwrap_or_else(|error| panic!("{error}"));
    f.kits.save(Caller::Agent, "kit.vault", &id).await.unwrap_or_else(|error| panic!("{error}"));

    std::fs::write(f.file("a.vault"), "the plan, for everybody").unwrap();
    let refused = f.kits.open(Caller::User, "a.vault").await.unwrap_err().to_string();
    assert!(refused.contains("comments of `a.vault`") && refused.contains("password") && !refused.contains("Why?"), "{refused}");
    assert_eq!(f.kept("a.vault"), Vec::<String>::new());
    // Closed, it lets them go, and the file opens and keeps comments of its own.
    f.kits.close("kit.vault", &id, true).await.unwrap_or_else(|error| panic!("{error}"));
    f.comment_and_save("a.vault", None, "A question for everybody").await;
    let stored = f.comments("a.vault");
    assert!(stored.contains("for everybody") && !stored.contains("Why?"), "{stored}");
    assert_eq!(f.kits.shutdown().await, Vec::<String>::new());
}
