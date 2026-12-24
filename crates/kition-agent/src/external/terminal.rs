//! Agents that run in a terminal: Claude Code always (its own sign-in and
//! approval screens stay as they are), Codex when the user wants its full
//! command line. Each session gets one pseudo-terminal running the agent's
//! program by absolute path; Kition never types into it on its own. Output
//! is kept in a bounded buffer numbered by sequence, so a reconnecting view
//! replays what it missed.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::watch;

/// The most output kept per terminal.
const BUFFER_BYTES: usize = 512 * 1024;

/// One piece of output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Counts the chunks of a terminal from 1.
    pub seq: u64,
    pub data: Vec<u8>,
}

#[derive(Default)]
struct Buffer {
    chunks: VecDeque<Chunk>,
    bytes: usize,
    next: u64,
}

impl Buffer {
    fn push(&mut self, data: Vec<u8>) -> u64 {
        self.next += 1;
        self.bytes += data.len();
        self.chunks.push_back(Chunk {
            seq: self.next,
            data,
        });
        while self.bytes > BUFFER_BYTES && self.chunks.len() > 1 {
            if let Some(old) = self.chunks.pop_front() {
                self.bytes -= old.data.len();
            }
        }
        self.next
    }

    fn after(&self, seq: u64) -> Vec<Chunk> {
        self.chunks
            .iter()
            .filter(|chunk| chunk.seq > seq)
            .cloned()
            .collect()
    }
}

/// What a running terminal reports: its last output, and its exit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub seq: u64,
    /// The exit code once the program ended.
    pub exited: Option<i32>,
}

/// One agent program in a pseudo-terminal.
pub struct Terminal {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    buffer: Arc<Mutex<Buffer>>,
    state: watch::Receiver<State>,
    /// Held to read by each kit write its agent has under way, and to write
    /// by the exit once the program ended, so the exit waits for them.
    writes: tokio::sync::RwLock<()>,
    /// Set once the exit was settled: the writes under way are logged and
    /// the session's turn ended (`crate::terminals`). Until then the exit
    /// is not published.
    settled: watch::Sender<bool>,
}

/// How to start a terminal agent.
pub struct Launch<'a> {
    pub program: &'a Path,
    pub args: Vec<String>,
    pub cwd: &'a Path,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

impl Terminal {
    pub fn start(launch: Launch<'_>) -> Result<Arc<Self>, String> {
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: launch.rows.max(4),
                cols: launch.cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| format!("could not open a terminal: {error}"))?;
        let mut command = CommandBuilder::new(launch.program);
        command.args(&launch.args);
        command.cwd(launch.cwd);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env_remove("NO_COLOR");
        for (key, value) in &launch.env {
            command.env(key, value);
        }
        let child = pty
            .slave
            .spawn_command(command)
            .map_err(|error| format!("could not start {}: {error}", launch.program.display()))?;
        drop(pty.slave);
        let mut reader = pty
            .master
            .try_clone_reader()
            .map_err(|error| error.to_string())?;
        let writer = pty
            .master
            .take_writer()
            .map_err(|error| error.to_string())?;
        let buffer = Arc::new(Mutex::new(Buffer::default()));
        let (tx, rx) = watch::channel(State::default());
        let terminal = Arc::new(Self {
            master: Mutex::new(pty.master),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
            buffer: buffer.clone(),
            state: rx,
            writes: tokio::sync::RwLock::new(()),
            settled: watch::channel(false).0,
        });
        let waiter = Arc::downgrade(&terminal);
        std::thread::spawn(move || {
            let mut bytes = [0_u8; 16 * 1024];
            loop {
                match reader.read(&mut bytes) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        let seq = buffer
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push(bytes[..read].to_vec());
                        tx.send_modify(|state| state.seq = seq);
                    }
                }
            }
            // The output closed; the program ends with it or soon after.
            let mut code = -1;
            for _ in 0..200 {
                let Some(terminal) = waiter.upgrade() else {
                    break;
                };
                let status = terminal
                    .child
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .try_wait();
                if let Ok(Some(status)) = status {
                    code = status.exit_code() as i32;
                    break;
                }
                drop(terminal);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            tx.send_modify(|state| state.exited = Some(code));
        });
        Ok(terminal)
    }

    /// Output after `seq`, oldest first; the buffer keeps the last 512 KiB.
    pub fn after(&self, seq: u64) -> Vec<Chunk> {
        self.buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .after(seq)
    }

    /// Follows the terminal's state.
    pub fn watch(&self) -> watch::Receiver<State> {
        self.state.clone()
    }

    pub fn exited(&self) -> Option<i32> {
        self.state.borrow().exited
    }

    /// The gate a kit write of the agent holds (to read) while under way,
    /// and the exit takes (to write) to wait for them.
    pub fn writes(&self) -> &tokio::sync::RwLock<()> {
        &self.writes
    }

    /// Follows whether the exit was settled.
    pub fn settled(&self) -> watch::Receiver<bool> {
        self.settled.subscribe()
    }

    /// Marks the exit settled: it may be published now.
    pub fn settle(&self) {
        self.settled.send_replace(true);
    }

    /// Writes what the user typed or pasted.
    pub fn input(&self, data: &[u8]) -> Result<(), String> {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        writer
            .write_all(data)
            .and_then(|()| writer.flush())
            .map_err(|error| format!("the terminal is closed: {error}"))
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self
            .master
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .resize(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            });
    }

    pub fn kill(&self) {
        let _ = self
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kill();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Kition's MCP servers for Claude Code in session `session_id`, as an
/// `--mcp-config` file only the user can read: the kit tools at `url` and
/// the session's context server at `context_url` (the open document). The
/// file holds the session's token, which opens those two endpoints and
/// nothing else.
pub fn claude_mcp_config(
    dir: &Path,
    session_id: i64,
    url: &str,
    context_url: Option<&str>,
    token: &str,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let path = claude_config_path(dir, session_id);
    let server = |url: &str| serde_json::json!({ "type": "http", "url": url, "headers": { "Kition-Token": token } });
    let mut servers = serde_json::Map::new();
    servers.insert("kition".into(), server(url));
    if let Some(context_url) = context_url {
        servers.insert("kition-context".into(), server(context_url));
    }
    let config = serde_json::json!({ "mcpServers": servers });
    write_private(&path, config.to_string().as_bytes())?;
    Ok(path)
}

/// Where session `session_id`'s Claude Code MCP config is.
pub fn claude_config_path(dir: &Path, session_id: i64) -> PathBuf {
    dir.join(format!("claude-mcp-{session_id}.json"))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| error.to_string())?;
    file.write_all(bytes).map_err(|error| error.to_string())
}

/// The arguments that make Claude Code take its colors from the terminal it
/// runs in, for this start only: it asks the terminal for its background
/// (`auto`) and draws for a light or a dark one. Its own setting is for the
/// person's other terminals, and `dark` in Kition's light one is black text
/// on dark gray. A theme chosen for more than light or dark (for color
/// blindness, the terminal's own colors, a custom one) stays.
pub fn claude_colors(theme: Option<&str>) -> Vec<String> {
    match theme {
        None | Some("dark" | "light") => {
            vec!["--settings".to_owned(), r#"{"theme":"auto"}"#.to_owned()]
        }
        Some(_) => Vec::new(),
    }
}

/// The theme the person set in Claude Code: `settings.json` in its folder
/// (`CLAUDE_CONFIG_DIR`, else `.claude` in `home`), or the older
/// `.claude.json`. `None` when none is set or it cannot be read.
pub fn claude_theme(config_dir: Option<&Path>, home: Option<&Path>) -> Option<String> {
    let files = match (config_dir, home) {
        (Some(dir), _) => [dir.join("settings.json"), dir.join(".claude.json")],
        (None, Some(home)) => [
            home.join(".claude").join("settings.json"),
            home.join(".claude.json"),
        ],
        (None, None) => return None,
    };
    files.iter().find_map(|file| {
        let settings: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
        settings["theme"].as_str().map(str::to_owned)
    })
}

/// The arguments that start `agent` with Kition's MCP servers and
/// `instructions` (`guide::instructions`, empty for none): Claude Code reads
/// the servers from `claude_config` and the instructions from
/// `--append-system-prompt`; Codex the servers from `mcp_url` (kit tools)
/// and `context_url` (the open document) with the token in
/// `KITION_MCP_TOKEN`, and the instructions as `developer_instructions`.
/// Neither is held to Kition's tools: a terminal is the person's own
/// session, with its own approvals.
pub fn args(
    agent: &str,
    mcp_url: Option<&str>,
    context_url: Option<&str>,
    claude_config: Option<&Path>,
    instructions: &str,
) -> Vec<String> {
    match agent {
        "claude" => {
            let mut args = Vec::new();
            if let Some(config) = claude_config {
                args.extend([
                    "--mcp-config".to_owned(),
                    config.to_string_lossy().into_owned(),
                ]);
            }
            if !instructions.is_empty() {
                args.extend(["--append-system-prompt".to_owned(), instructions.to_owned()]);
            }
            args
        }
        "codex-terminal" => {
            let mut args = vec!["--no-alt-screen".to_owned()];
            if !instructions.is_empty() {
                args.extend([
                    "-c".to_owned(),
                    format!("developer_instructions={}", toml_string(instructions)),
                ]);
            }
            if let Some(url) = mcp_url {
                args.extend([
                    "-c".to_owned(),
                    format!("mcp_servers.kition.url={}", toml_string(url)),
                    "-c".to_owned(),
                    "mcp_servers.kition.env_http_headers={ \"Kition-Token\" = \"KITION_MCP_TOKEN\" }"
                        .to_owned(),
                    // Codex otherwise defers MCP tools behind its tool search.
                    "-c".to_owned(),
                    "mcp_servers.kition.omit_tools_from=[\"code_mode\", \"deferred\"]".to_owned(),
                ]);
            }
            if let Some(url) = context_url {
                args.extend([
                    "-c".to_owned(),
                    format!("mcp_servers.kition-context.url={}", toml_string(url)),
                    "-c".to_owned(),
                    "mcp_servers.kition-context.env_http_headers={ \"Kition-Token\" = \"KITION_MCP_TOKEN\" }"
                        .to_owned(),
                ]);
            }
            args
        }
        _ => Vec::new(),
    }
}

/// `text` as a TOML basic string: one line, quotes and control characters escaped.
fn toml_string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            ch if ch.is_control() => quoted.push_str(&format!("\\u{:04X}", ch as u32)),
            ch => quoted.push(ch),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buffer_keeps_the_newest_output_in_order() {
        let mut buffer = Buffer::default();
        for _ in 0..3 {
            buffer.push(vec![0; BUFFER_BYTES / 2]);
        }
        let kept: Vec<u64> = buffer.after(0).iter().map(|chunk| chunk.seq).collect();
        assert_eq!(kept, vec![2, 3]);
        assert_eq!(buffer.after(2).len(), 1);
    }

    #[test]
    fn codex_gets_its_scrollback_and_kition_tools_by_env_header() {
        let codex = args(
            "codex-terminal",
            Some("http://127.0.0.1:5/api/v1/mcp/kits"),
            Some("http://127.0.0.1:5/api/v1/agent/sessions/3/mcp"),
            None,
            "",
        );
        assert_eq!(codex[0], "--no-alt-screen");
        assert!(
            codex.contains(
                &"mcp_servers.kition.url=\"http://127.0.0.1:5/api/v1/mcp/kits\"".to_owned()
            )
        );
        assert!(codex.contains(
            &"mcp_servers.kition-context.url=\"http://127.0.0.1:5/api/v1/agent/sessions/3/mcp\""
                .to_owned()
        ));
        assert!(codex.iter().all(|arg| !arg.contains("tok")));
        assert_eq!(args("claude", None, None, None, ""), Vec::<String>::new());
    }

    #[test]
    fn terminal_agents_get_kition_s_instructions() {
        let claude = args("claude", None, None, None, "Use doc_run.\nNever unzip.");
        assert_eq!(
            claude,
            ["--append-system-prompt", "Use doc_run.\nNever unzip."]
        );
        let codex = args(
            "codex-terminal",
            Some("http://127.0.0.1:5/mcp"),
            None,
            None,
            "Say \"hi\".\nThen stop.",
        );
        assert!(
            codex.contains(&"developer_instructions=\"Say \\\"hi\\\".\\nThen stop.\"".to_owned()),
            "{codex:?}"
        );
        assert!(codex.contains(
            &"mcp_servers.kition.omit_tools_from=[\"code_mode\", \"deferred\"]".to_owned()
        ));
    }

    #[test]
    fn claude_code_draws_for_the_terminal_kition_shows_it_in() {
        let follows = ["--settings", r#"{"theme":"auto"}"#];
        assert_eq!(claude_colors(None), follows);
        assert_eq!(claude_colors(Some("dark")), follows);
        assert_eq!(claude_colors(Some("light")), follows);
        // Chosen for more than light or dark: it stays.
        assert_eq!(claude_colors(Some("dark-daltonized")), [""; 0]);
        assert_eq!(claude_colors(Some("light-ansi")), [""; 0]);
    }

    #[test]
    fn claude_code_s_theme_is_read_where_it_keeps_it() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let write = |file: &str, text: &str| {
            let path = dir.path().join(file);
            let made = path.parent().map(std::fs::create_dir_all);
            assert!(made.is_some_and(|made| made.is_ok()));
            std::fs::write(path, text).unwrap_or_else(|error| panic!("{error}"));
        };
        let home = Some(dir.path());
        assert_eq!(claude_theme(None, home), None, "none set");
        write(".claude.json", r#"{"theme":"light-daltonized"}"#);
        assert_eq!(
            claude_theme(None, home).as_deref(),
            Some("light-daltonized")
        );
        write(".claude/settings.json", r#"{"theme":"dark"}"#);
        assert_eq!(claude_theme(None, home).as_deref(), Some("dark"));
        write("other/settings.json", r#"{"theme":"dark-ansi"}"#);
        let other = dir.path().join("other");
        assert_eq!(
            claude_theme(Some(&other), home).as_deref(),
            Some("dark-ansi")
        );
        write(".claude/settings.json", "not json");
        assert_eq!(
            claude_theme(None, home).as_deref(),
            Some("light-daltonized")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_claude_config_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let path = claude_mcp_config(
            dir.path(),
            3,
            "http://127.0.0.1:5/mcp",
            Some("http://127.0.0.1:5/agent/sessions/3/mcp"),
            "tok",
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let mode = std::fs::metadata(&path).map(|meta| meta.permissions().mode() & 0o777);
        assert_eq!(mode.ok(), Some(0o600));
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(text.contains("\"Kition-Token\":\"tok\""), "{text}");
        assert!(text.contains("\"kition-context\""), "{text}");
        assert_eq!(
            args("claude", Some("u"), None, Some(&path), "")[0],
            "--mcp-config"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_program_runs_echoes_input_and_reports_its_exit() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let terminal = Terminal::start(Launch {
            program: Path::new("/bin/cat"),
            args: Vec::new(),
            cwd: dir.path(),
            env: Vec::new(),
            cols: 80,
            rows: 24,
        })
        .unwrap_or_else(|error| panic!("{error}"));
        terminal
            .input(b"hello\r")
            .unwrap_or_else(|error| panic!("{error}"));
        let mut watch = terminal.watch();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let text: Vec<u8> = terminal
                .after(0)
                .into_iter()
                .flat_map(|chunk| chunk.data)
                .collect();
            if String::from_utf8_lossy(&text).contains("hello") {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "no echo");
            let _ =
                tokio::time::timeout(std::time::Duration::from_millis(200), watch.changed()).await;
        }
        terminal
            .input(&[4])
            .unwrap_or_else(|error| panic!("{error}"));
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while terminal.exited().is_none() {
            assert!(tokio::time::Instant::now() < deadline, "cat did not exit");
            let _ =
                tokio::time::timeout(std::time::Duration::from_millis(200), watch.changed()).await;
        }
        assert_eq!(terminal.exited(), Some(0));
    }
}
