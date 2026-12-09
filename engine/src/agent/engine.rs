// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// Written for ForzaMP; fh2-mods (conner-mcvay, MIT) used as inspiration and reference; no code copied.
//! The engine child (`lobby-engine serve --profile public`, the same executable) and the controller side
//! of its control channel (DEDICATED_SERVER.md §3; one JSON object per line, the controller speaks
//! first). Replies are matched to their request by `id`; events go to the agent's loop.
//!
//! The transport is the engine's own per OS ([`Channel`]): on Unix the engine listens on the Unix
//! socket and the agent connects; on Windows the agent creates a fresh named pipe and a secret for
//! each engine start (`super::pipe_server`), the engine connects to it, and the agent's `hello`
//! carries the secret. Everything above the transport is the same.

use std::{
    collections::HashMap,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::{
    io::{BufRead, BufReader, Read},
    os::unix::net::UnixStream,
    path::PathBuf,
};
#[cfg(windows)]
use std::{
    os::windows::process::CommandExt,
    sync::atomic::{AtomicBool, Ordering},
};

use serde_json::{Map, Value, json};

/// A control line's limit (§3.2).
const LINE_MAX: usize = 1024 * 1024;
/// How long a request waits for its reply.
const REPLY_WAIT: Duration = Duration::from_secs(10);

/// What the reader thread hands the agent's loop.
/// Events and closes carry their session's generation, so a late line of an ended engine never
/// reaches the next one's state.
pub enum Input {
    Event(u64, Value),
    /// EOF or a read error on the control channel.
    Closed(u64),
    Signal,
    /// The answer of a car meet's `POST …/game-sessions` (a call off the loop, §4.4).
    GameSession(u64, SessionAnswer),
}

/// A `GameModeSession` answer of the agent's route (WORLDS_OFFICIAL.md §11.4): the MPSD session's
/// `name`/`templateName` and the new group world the server opened for its players.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeSession {
    pub name: String,
    pub template: String,
    pub world: String,
    pub activity: &'static str,
}

/// What the game-session call came back with, for `world.gameSession.answer`.
pub struct SessionAnswer {
    pub world: String,
    pub rid: u64,
    /// The session and its group world, or the refusal's code (`refused`, `network`, `body`).
    pub session: Result<MadeSession, &'static str>,
    pub status: Option<u16>,
}

/// A refused command (`ok: false`), or no reply at all (`code` `"gone"`).
#[derive(Debug, Clone)]
pub struct CmdError {
    pub code: String,
    pub reason: Option<String>,
    /// The field a `bad_request` names.
    pub field: Option<String>,
    pub retry_after: Option<Duration>,
}

impl CmdError {
    fn gone() -> CmdError {
        CmdError {
            code: "gone".into(),
            reason: None,
            field: None,
            retry_after: None,
        }
    }
}

type Pending = Arc<Mutex<HashMap<u32, Sender<Value>>>>;

/// Where one engine start is reached: Unix, the engine's socket path (the engine listens);
/// Windows, a pipe the agent created for this start (the engine connects) and its secret.
pub struct Channel {
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(windows)]
    pipe: super::pipe_server::Listening,
}

impl Channel {
    /// Unix: the configured socket (`FI_WORLDS_CONTROL`). Windows: a new pipe and secret; the
    /// setting is not used there (the default path stands in the configuration).
    #[cfg(unix)]
    pub fn new(control: &Path) -> std::io::Result<Channel> {
        Ok(Channel {
            path: control.to_path_buf(),
        })
    }

    #[cfg(windows)]
    pub fn new(_control: &Path) -> std::io::Result<Channel> {
        Ok(Channel {
            pipe: super::pipe_server::create()?,
        })
    }

    /// `serve --control`'s value: `unix:<path>` or `pipe:<name>`.
    pub fn endpoint(&self) -> String {
        #[cfg(unix)]
        return format!("unix:{}", self.path.display());
        #[cfg(windows)]
        return format!("pipe:{}", self.pipe.name());
    }

    /// The secret `serve` gets in `FI_DS_CONTROL_SECRET` (Windows only).
    fn secret(&self) -> Option<String> {
        #[cfg(unix)]
        return None;
        #[cfg(windows)]
        return Some(self.pipe.secret().to_string());
    }
}

/// The writing half of a session.
enum Writer {
    #[cfg(unix)]
    Unix(Mutex<UnixStream>),
    /// The pipe's I/O thread writes what is queued; `closed` ends it.
    #[cfg(windows)]
    Pipe {
        lines: Sender<Vec<u8>>,
        closed: Arc<AtomicBool>,
    },
}

impl Writer {
    fn write(&self, bytes: &[u8]) -> Result<(), ()> {
        match self {
            #[cfg(unix)]
            Writer::Unix(s) => {
                use std::io::Write;
                s.lock()
                    .map_err(|_| ())
                    .and_then(|mut s| s.write_all(bytes).map_err(|_| ()))
            }
            #[cfg(windows)]
            Writer::Pipe { lines, .. } => lines.send(bytes.to_vec()).map_err(|_| ()),
        }
    }

    fn shutdown(&self) {
        match self {
            #[cfg(unix)]
            Writer::Unix(s) => {
                if let Ok(s) = s.lock() {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
            }
            #[cfg(windows)]
            Writer::Pipe { closed, .. } => closed.store(true, Ordering::Release),
        }
    }
}

/// One connected control session.
pub struct Control {
    writer: Writer,
    pending: Pending,
    next: Mutex<u32>,
    /// The pipe's secret, sent in `hello` (Windows).
    secret: Option<String>,
}

impl Control {
    /// Connects (retrying until `deadline`, while `alive` says the engine may still come up).
    /// `child`: the engine's pid, which a pipe's client must be (Windows).
    #[cfg(unix)]
    pub fn connect(
        channel: Channel,
        deadline: Instant,
        alive: &mut dyn FnMut() -> bool,
        _child: Option<u32>,
        generation: u64,
        events: Sender<Input>,
    ) -> Option<Control> {
        let stream = loop {
            match UnixStream::connect(&channel.path) {
                Ok(s) => break s,
                Err(_) if Instant::now() < deadline && alive() => {
                    std::thread::sleep(Duration::from_millis(100))
                }
                Err(_) => return None,
            }
        };
        let reader = stream.try_clone().ok()?;
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let routes = pending.clone();
        std::thread::Builder::new()
            .name("agent-control".into())
            .spawn(move || read_lines(reader, routes, generation, events))
            .ok()?;
        Some(Control {
            writer: Writer::Unix(Mutex::new(stream)),
            pending,
            next: Mutex::new(0),
            secret: None,
        })
    }

    #[cfg(windows)]
    pub fn connect(
        channel: Channel,
        deadline: Instant,
        alive: &mut dyn FnMut() -> bool,
        child: Option<u32>,
        generation: u64,
        events: Sender<Input>,
    ) -> Option<Control> {
        let secret = channel.secret();
        let file = channel.pipe.accept(deadline, alive, child)?;
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let routes = pending.clone();
        let (lines, queued) = mpsc::channel::<Vec<u8>>();
        let closed = Arc::new(AtomicBool::new(false));
        let ends = closed.clone();
        std::thread::Builder::new()
            .name("agent-control".into())
            .spawn(move || {
                super::pipe_server::run(file, queued, ends, LINE_MAX, &mut |line| {
                    route(line, &routes, generation, &events)
                });
                let _ = events.send(Input::Closed(generation));
            })
            .ok()?;
        Some(Control {
            writer: Writer::Pipe { lines, closed },
            pending,
            next: Mutex::new(0),
            secret,
        })
    }

    /// The controller's `hello` (with the pipe's secret on Windows); `Ok` carries its fields.
    pub fn hello(&self) -> Result<Map<String, Value>, CmdError> {
        let mut fields = json!({
            "proto": crate::PROTO_MAX,
            "controller": {"kind": "vm", "version": crate::VERSION},
        });
        if let (Some(secret), Value::Object(m)) = (&self.secret, &mut fields) {
            m.insert("secret".into(), json!(secret));
        }
        self.request("hello", fields)
    }

    /// One request; waits for its reply. `Ok` carries the reply's fields.
    pub fn request(&self, op: &str, fields: Value) -> Result<Map<String, Value>, CmdError> {
        let id = {
            let mut n = self.next.lock().map_err(|_| CmdError::gone())?;
            *n = n.wrapping_add(1).max(1);
            *n
        };
        let mut line = match fields {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        line.insert("id".into(), json!(id));
        line.insert("op".into(), json!(op));
        let (tx, rx) = mpsc::channel();
        if let Ok(mut p) = self.pending.lock() {
            p.insert(id, tx);
        }
        let mut text = Value::Object(line).to_string();
        text.push('\n');
        let written = self.writer.write(text.as_bytes());
        let reply = written.ok().and_then(|()| rx.recv_timeout(REPLY_WAIT).ok());
        if let Ok(mut p) = self.pending.lock() {
            p.remove(&id);
        }
        let Some(Value::Object(mut reply)) = reply else {
            return Err(CmdError::gone());
        };
        if reply.get("ok").and_then(Value::as_bool) == Some(true) {
            reply.remove("id");
            reply.remove("ok");
            return Ok(reply);
        }
        let error = reply.get("error").cloned().unwrap_or(Value::Null);
        Err(CmdError {
            code: error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("internal")
                .to_string(),
            reason: error
                .get("reason")
                .and_then(Value::as_str)
                .map(String::from),
            field: error.get("field").and_then(Value::as_str).map(String::from),
            retry_after: error
                .get("retryAfterMs")
                .and_then(Value::as_u64)
                .map(Duration::from_millis),
        })
    }

    /// A request retried on `busy` (after its `retryAfterMs`, at most 2 s, three times): every
    /// command the agent sends is a latest-wins snapshot or idempotent, so the retry resends it.
    pub fn request_retry(&self, op: &str, fields: Value) -> Result<Map<String, Value>, CmdError> {
        let mut tries = 0;
        loop {
            match self.request(op, fields.clone()) {
                Err(e) if e.code == "busy" && tries < 3 => {
                    tries += 1;
                    std::thread::sleep(
                        e.retry_after
                            .unwrap_or(Duration::from_secs(1))
                            .min(Duration::from_secs(2)),
                    );
                }
                other => return other,
            }
        }
    }

    pub fn shutdown_write(&self) {
        self.writer.shutdown();
    }
}

/// One line from the engine: an event to the loop, a reply to its request. False when the loop
/// is gone.
fn route(line: &[u8], pending: &Pending, generation: u64, events: &Sender<Input>) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(line) else {
        return true;
    };
    if value.get("ev").is_some() {
        return events.send(Input::Event(generation, value)).is_ok();
    }
    if let Some(id) = value.get("id").and_then(Value::as_u64)
        && let Ok(p) = pending.lock()
        && let Some(tx) = u32::try_from(id).ok().and_then(|id| p.get(&id))
    {
        let _ = tx.send(value);
    }
    true
}

#[cfg(unix)]
fn read_lines(stream: UnixStream, pending: Pending, generation: u64, events: Sender<Input>) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = (&mut reader)
            .take(LINE_MAX as u64 + 1)
            .read_until(b'\n', &mut buf)
            .unwrap_or_default();
        if n == 0 || (buf.len() > LINE_MAX && buf.last() != Some(&b'\n')) {
            let _ = events.send(Input::Closed(generation));
            return;
        }
        if !route(&buf, &pending, generation, &events) {
            return;
        }
    }
}

/// Spawns `lobby-engine serve --profile public` from this executable, its stdout and stderr shared with
/// the agent's (both are JSON lines to the VM's log; nothing here reads them).
/// `lobby-engine serve`'s arguments for the agent's engine (the tests parse exactly these).
pub fn serve_args(
    bind: &str,
    control: &str,
    max_worlds: usize,
    max_seats: usize,
    memory_limit_mb: u64,
) -> Vec<String> {
    vec![
        "serve".into(),
        "--profile".into(),
        "public".into(),
        "--bind".into(),
        bind.into(),
        "--control".into(),
        control.into(),
        "--max-worlds".into(),
        max_worlds.to_string(),
        "--max-seats".into(),
        max_seats.to_string(),
        "--memory-limit-mb".into(),
        memory_limit_mb.to_string(),
    ]
}

pub fn spawn(
    bind: &str,
    channel: &Channel,
    max_worlds: usize,
    max_seats: usize,
    memory_limit_mb: u64,
) -> std::io::Result<Child> {
    let exe = std::env::current_exe()?;
    let mut command = Command::new(exe);
    command
        .args(serve_args(
            bind,
            &channel.endpoint(),
            max_worlds,
            max_seats,
            memory_limit_mb,
        ))
        // the launcher's pipe secret is never passed on (contract §3.1); on Windows the agent is
        // this engine's launcher and passes its own
        .env_remove(crate::cli::SECRET_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    if let Some(secret) = channel.secret() {
        command.env(crate::cli::SECRET_ENV, secret);
    }
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let child = command.spawn()?;
    #[cfg(windows)]
    engine_job(&child);
    Ok(child)
}

/// No console window for the engine (the node may run detached, with no console to share).
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Puts the engine in the agent's kill-on-close job (made once, kept for the agent's life), so the
/// engine ends with the agent however the agent ends. A refusal (an old Windows or Wine without
/// nested jobs) is logged and the engine runs on: it also exits when its pipe closes.
#[cfg(windows)]
fn engine_job(child: &Child) {
    use crate::{job::Job, log, log_ids};
    static JOB: std::sync::OnceLock<Option<Job>> = std::sync::OnceLock::new();
    let assigned = match JOB.get_or_init(|| Job::kill_on_close().ok()) {
        Some(job) => job.assign(child),
        None => Err(std::io::Error::other("no job")),
    };
    if let Err(e) = assigned {
        log::warn(log_ids::AGENT_ENGINE_JOB)
            .msg(&e.to_string())
            .emit();
    }
}

/// The receiver end the loop reads, and its sender for the reader thread and the signal watcher.
pub fn channel() -> (Sender<Input>, Receiver<Input>) {
    mpsc::channel()
}
