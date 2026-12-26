//! A stable name for this computer, sent to Kition Cloud
//! (`X-Kition-Instance`) with update checks and sign-in so active installs
//! can be counted and a signed-in account linked to the machine.
//!
//! It is an HMAC-SHA256 of the operating system's machine id under a key
//! of its own (below, so no secret): the same after reinstalling Kition, not
//! reversible to the machine id, and another name than any other program
//! gives this computer. Nothing is sent until the
//! window has reported the person's choice (Settings, General, Privacy), and nothing
//! when they turned it off.
//!
//! [`computer_name`] is another name of this computer, for the files a synced
//! workspace keeps apart by computer; it is made the same way under a key of
//! its own (at random when the machine has no id), is not sent anywhere, and
//! says nothing of the id above.

use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use sha2::{Digest, Sha256};

/// The request header that carries the id.
pub const HEADER: &str = "X-Kition-Instance";

const KEY: &[u8] = b"kition.ai desktop install v1";
const COMPUTER_KEY: &[u8] = b"kition.ai computer of a workspace v1";

const UNKNOWN: u8 = 0;
const ON: u8 = 1;
const OFF: u8 = 2;

static SHARING: AtomicU8 = AtomicU8::new(UNKNOWN);
static ID: OnceLock<Option<String>> = OnceLock::new();
static MACHINE: OnceLock<Option<String>> = OnceLock::new();

/// Records the person's choice from Settings.
pub fn set_sharing(enabled: bool) {
    SHARING.store(if enabled { ON } else { OFF }, Ordering::Relaxed);
}

/// The id to send, or `None` when sharing is off, not yet known, or the
/// machine id cannot be read.
pub fn id() -> Option<String> {
    if SHARING.load(Ordering::Relaxed) != ON {
        return None;
    }
    ID.get_or_init(|| machine().map(derive)).clone()
}

/// The machine id, read once.
fn machine() -> Option<&'static str> {
    MACHINE.get_or_init(machine_id).as_deref()
}

/// The name this computer writes its files of a synced workspace under: 16
/// hex digits of the machine id and the path of the database. It stays when
/// the database is lost, and a copy of the database on another machine, or
/// another account's database on this one, has another.
pub fn computer_name(database: &Path) -> String {
    computer_name_of(machine(), database)
}

/// Two computers that do not say which they are would have one name, and each would take the
/// other's files for its own: their names are drawn, and kept beside the database.
fn computer_name_of(machine: Option<&str>, database: &Path) -> String {
    if let Some(machine) = machine {
        return name_of(machine, database);
    }
    // Added to its name, whatever that ends with: in place of the ending it could be the database.
    let mut kept = database.as_os_str().to_owned();
    kept.push(".computer");
    let name = std::fs::read_to_string(&kept).unwrap_or_default();
    let mut digits = name.bytes();
    if name.len() == 16 && digits.all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f')) {
        return name;
    }
    let name = hex::encode(rand::random::<[u8; 8]>());
    if let Err(error) = std::fs::write(&kept, &name) {
        // The next start has another name; the files under this one stay readable.
        tracing::warn!(%error, "the name of this computer could not be kept");
    }
    name
}

fn name_of(machine: &str, database: &Path) -> String {
    let place = format!("{}\n{}", machine.trim(), database.display());
    let mut name = hex::encode(hmac_sha256(COMPUTER_KEY, place.as_bytes()));
    name.truncate(16);
    name
}

fn derive(machine: &str) -> String {
    hex::encode(hmac_sha256(KEY, machine.trim().as_bytes()))
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|value| value ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn usable(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"').trim();
    (value.len() >= 8).then(|| value.to_lowercase())
}

#[cfg(target_os = "macos")]
fn machine_id() -> Option<String> {
    let output = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|line| line.contains("\"IOPlatformUUID\""))
        .and_then(|line| line.split('=').nth(1))
        .and_then(usable)
}

#[cfg(target_os = "windows")]
fn machine_id() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("reg")
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
            "/reg:64",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find(|line| line.contains("MachineGuid"))
        .and_then(|line| line.split_whitespace().last())
        .and_then(usable)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn machine_id() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .find_map(|path| {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|id| usable(&id))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        let digest = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex::encode(digest),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        let long_key = hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        assert_eq!(
            hex::encode(long_key),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn the_id_is_stable_hex_and_hides_the_machine_id() {
        let id = derive("A1B2C3D4-0000-1111-2222-333344445555\n");
        assert_eq!(id, derive("A1B2C3D4-0000-1111-2222-333344445555"));
        assert_eq!(id.len(), 64);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert!(!id.contains("a1b2c3d4"));
        assert_ne!(id, derive("another machine"));
    }

    #[test]
    fn a_computers_name_is_its_own_and_its_databases() {
        let database = Path::new("/Users/ada/Library/desktop.db");
        let name = name_of("a1b2c3d4-0000", database);
        assert_eq!(name, name_of("a1b2c3d4-0000", database));
        assert!(name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(name, name_of("another machine", database));
        assert_ne!(
            name,
            name_of("a1b2c3d4-0000", Path::new("/Users/eve/desktop.db"))
        );
        assert!(!derive("a1b2c3d4-0000").starts_with(&name));
    }

    #[test]
    fn a_computer_without_an_id_draws_a_name_and_keeps_it() {
        let folder = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        // The database may have any name.
        let database = folder.path().join("desktop.computer");
        std::fs::write(&database, "the chats").unwrap_or_else(|err| panic!("{err}"));
        let name = computer_name_of(None, &database);
        assert_eq!(
            std::fs::read_to_string(&database).unwrap_or_default(),
            "the chats"
        );
        assert!(name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(computer_name_of(None, &database), name);
        // Another computer whose database is at the same path.
        std::fs::remove_file(folder.path().join("desktop.computer.computer"))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_ne!(computer_name_of(None, &database), name);
        let known = Some("a1b2c3d4-0000");
        assert_eq!(
            computer_name_of(known, &database),
            name_of("a1b2c3d4-0000", &database)
        );
    }

    #[test]
    fn nothing_is_sent_before_the_choice_or_after_turning_it_off() {
        assert_eq!(id(), None);
        set_sharing(false);
        assert_eq!(id(), None);
        set_sharing(true);
        if let Some(id) = id() {
            assert_eq!(id.len(), 64);
        }
        set_sharing(false);
        assert_eq!(id(), None);
    }

    #[test]
    fn reads_values_from_system_output() {
        assert_eq!(usable(" \"ABCDEF12-34\" "), Some("abcdef12-34".into()));
        assert_eq!(usable("short"), None);
    }
}
