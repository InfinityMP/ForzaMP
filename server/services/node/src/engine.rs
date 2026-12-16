//! The Lobby Engine as a child role of the same file (SERVER.md §8; DESIGN §3.1).
//!
//! **M1 path (SERVER.md §8a "M1"):** the server starts `forzamp-server engine agent …`, the
//! engine's existing Official Lobbies agent (`lobby_engine::serve_main`, CR-S163 item 1). The agent
//! supervises the engine (`forzamp-server serve --profile public …`, re-executed by the agent
//! from this same file) and places the lobbies, signing its calls to this server's loopback
//! `/vm/v1/agent/*` with `keys/agent.key`, which the server pins as its one trusted agent. M3
//! replaces the agent with the in-process `lobby_engine::placement` and deletes the hop.
//!
//! The child shares the server's standard error (its JSON lines), never its standard output (the
//! `ready` line is the only thing there). It is restarted after 1 s, doubling to 60 s while it
//! keeps failing. Its standard input is a pipe the server holds: at a stop the server closes it
//! (the agent's stop on every OS: its worlds `DELETE`d, its engine shut down, exit 0), waits 5 s,
//! then kills it. If the server itself dies, the closed pipe stops the agent the same way. On
//! Windows the agent is also in a kill-on-close job object the server keeps for its life
//! ([`lobby_engine::job`]), so even a `TerminateProcess` of the server ends the agent and its
//! engine (the agent puts its engine in a job of its own too).

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// Between one lobby's announces on the server's own machine. The engine learns of a player who was just given
/// a seat from an announce's answer, so the player's connection waits up to this long.
pub const ANNOUNCE_SECONDS: u32 = 1;

/// What the agent child is started with.
#[derive(Clone, Debug)]
pub struct EngineArgs {
    /// This executable.
    pub exe: PathBuf,
    /// The server's base URL (its own agent: `http://127.0.0.1:<port>`).
    pub server_url: String,
    /// What the agent signs as.
    pub vm_id: String,
    /// The server may be plain HTTP at any address (a player's PC uses the address its launcher
    /// plays on).
    pub any_http: bool,
    /// Between one lobby's announces; `None`: the agent's default.
    pub announce_seconds: Option<u32>,
    /// `keys/agent.key`.
    pub key_file: PathBuf,
    /// The UDP bind (`<bind>:<port>`).
    pub bind: String,
    /// The control socket path (Unix; on Windows the agent makes a pipe per engine start).
    pub control: PathBuf,
    /// The activities placed.
    pub activities: Vec<&'static str>,
    /// The engine's `--max-worlds` ([`max_worlds`]).
    pub max_worlds: u32,
    /// The FH2 catalog (`gamedbRC.slt` of the install), when known: Road Trip is placed.
    pub catalog: Option<PathBuf>,
}

/// The engine's `--max-worlds` (OD-254 M2 lobby limits): `max_lobbies` when set; with no limit
/// (`-1`), one lobby per player of `capacity` (a lobby holds at least one player) plus the one
/// empty spare per activity placed, so the player capacity limits first. The engine's §8 memory
/// budget follows from it (the agent's default: these worlds at the larger game's reserve). Never
/// above the engine's own maximum ([`lobby_engine::cli::PUBLIC_MAX_WORLDS`]).
pub fn max_worlds(max_lobbies: Option<u32>, capacity: u32, activities: usize) -> u32 {
    let ceiling = u32::try_from(lobby_engine::cli::PUBLIC_MAX_WORLDS).unwrap_or(u32::MAX);
    let spares = u32::try_from(activities).unwrap_or(u32::MAX);
    max_lobbies
        .unwrap_or_else(|| capacity.saturating_add(spares))
        .clamp(1, ceiling)
}

/// The official activities of the served games, for the agent child: the distinct activity names
/// in the served games' order ([`fi_domain::GameRules::official_activities`]), without
/// Road Trip when no catalog is known, and the number of (game, activity) spares they make (what
/// [`max_worlds`] counts). Empty when no served game has an official activity: no engine.
pub fn activities_of(served: &[String], catalog: bool) -> (Vec<&'static str>, usize) {
    let mut names: Vec<&'static str> = Vec::new();
    let mut spares = 0;
    for game in served {
        let Some(rules) = fi_domain::GameRules::known(game) else {
            continue;
        };
        for a in rules.official_activities {
            if *a == "roadtrip" && !catalog {
                continue;
            }
            spares += 1;
            if !names.contains(a) {
                names.push(a);
            }
        }
    }
    (names, spares)
}

/// The agent's `vmId` (the one trusted agent of this server).
pub const VM_ID: &str = "local";

impl EngineArgs {
    /// The child's arguments after the program name.
    pub fn argv(&self) -> Vec<String> {
        let mut v = vec![
            "engine".to_owned(),
            "agent".to_owned(),
            format!("--server-url={}", self.server_url),
            format!("--vm-id={}", self.vm_id),
            format!("--key-file={}", self.key_file.display()),
            format!("--bind={}", self.bind),
        ];
        // Windows: no setting, the agent makes a pipe per engine start
        if cfg!(unix) {
            v.push(format!("--control={}", self.control.display()));
        }
        v.extend([
            format!("--activities={}", self.activities.join(",")),
            // No pool spares: M1's server refuses a pool PUT (400 `pool`); asking for one only logged
            // a WARN on every reopen (OD-254 M1-LIVE finding 6).
            "--pool-spares=0".to_owned(),
            format!("--max-worlds={}", self.max_worlds),
        ]);
        if self.any_http {
            v.push("--any-http=1".to_owned());
        }
        if let Some(s) = self.announce_seconds {
            v.push(format!("--announce-seconds={s}"));
        }
        if let Some(c) = &self.catalog {
            v.push(format!("--catalog={}", c.display()));
        }
        v
    }
}

/// The child's standard output and error: the server's standard error.
fn stderr_stdio() -> Stdio {
    #[cfg(unix)]
    let owned = {
        use std::os::fd::AsFd;
        std::io::stderr().as_fd().try_clone_to_owned()
    };
    #[cfg(windows)]
    let owned = {
        use std::os::windows::io::AsHandle;
        std::io::stderr().as_handle().try_clone_to_owned()
    };
    owned.map_or_else(|_| Stdio::inherit(), Stdio::from)
}

/// No console window for the agent (the server may run detached, with no console to share).
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Supervises the child until `stop` fires; then stops it.
pub async fn supervise(args: EngineArgs, stop: Arc<Notify>) {
    // Windows: one kill-on-close job for every agent this server starts, held until it returns
    // (a hard kill of the server closes it, ending the agent and its engine).
    #[cfg(windows)]
    let job = lobby_engine::job::Job::kill_on_close()
        .map_err(|e| tracing::warn!(error = %e, "no job object for the lobby engine"))
        .ok();
    let mut backoff = Duration::from_secs(1);
    loop {
        let _ = std::fs::remove_file(&args.control);
        let mut command = tokio::process::Command::new(&args.exe);
        command
            .args(args.argv())
            .stdin(Stdio::piped())
            .stdout(stderr_stdio())
            .stderr(stderr_stdio())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let spawned = command.spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(_) => {
                tracing::error!("the lobby engine could not be started");
                tokio::select! {
                    () = tokio::time::sleep(backoff) => {}
                    () = stop.notified() => return,
                }
                backoff = (backoff * 2).min(Duration::from_secs(60));
                continue;
            }
        };
        #[cfg(windows)]
        if let (Some(job), Some(pid)) = (&job, child.id())
            && let Err(e) = job.assign_pid(pid)
        {
            tracing::warn!(error = %e, "the lobby engine is not in the job object");
        }
        // the agent's stop channel: closing it stops the agent
        let stdin = child.stdin.take();
        tracing::info!(pid = child.id().unwrap_or(0), "the lobby engine started");
        let started = tokio::time::Instant::now();
        tokio::select! {
            status = child.wait() => {
                let code = status.ok().and_then(|s| s.code());
                tracing::warn!(code, "the lobby engine ended; its lobbies ended with it");
                if started.elapsed() > Duration::from_secs(120) {
                    backoff = Duration::from_secs(1);
                }
                tokio::select! {
                    () = tokio::time::sleep(backoff) => {}
                    () = stop.notified() => return,
                }
                backoff = (backoff * 2).min(Duration::from_secs(60));
            }
            () = stop.notified() => {
                terminate(&mut child, stdin).await;
                return;
            }
        }
    }
}

/// Closes the agent's standard input (it then closes its lobbies and its engine and exits), 5 s,
/// then a kill.
async fn terminate(child: &mut tokio::process::Child, stdin: Option<tokio::process::ChildStdin>) {
    drop(stdin);
    if tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// The stop closes the child's stdin and the child ends by itself (no kill): a stand-in agent
    /// that records its start, waits for EOF on stdin, then records a graceful stop.
    #[tokio::test]
    async fn a_stop_closes_the_agents_stdin_and_it_exits_by_itself() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("fi-node-engine-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("agent.sh");
        std::fs::write(
            &exe,
            format!(
                "#!/bin/sh\ntouch '{d}/started'\ncat >/dev/null\ntouch '{d}/stopped'\n",
                d = dir.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let args = EngineArgs {
            exe,
            server_url: "http://127.0.0.1:1".into(),
            vm_id: VM_ID.into(),
            any_http: false,
            announce_seconds: None,
            key_file: dir.join("agent.key"),
            bind: "127.0.0.1:1".into(),
            control: dir.join("engine.sock"),
            activities: vec!["freeroam"],
            max_worlds: 2,
            catalog: None,
        };
        let stop = Arc::new(Notify::new());
        let task = tokio::spawn(supervise(args, stop.clone()));
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while !dir.join("started").exists() {
            assert!(
                std::time::Instant::now() < until,
                "the stand-in never started"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let asked = std::time::Instant::now();
        stop.notify_one();
        task.await.unwrap();
        // well under the 5 s kill: it ended on the stdin EOF
        assert!(
            asked.elapsed() < Duration::from_secs(4),
            "{:?}",
            asked.elapsed()
        );
        assert!(dir.join("stopped").exists(), "killed, not stopped");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
