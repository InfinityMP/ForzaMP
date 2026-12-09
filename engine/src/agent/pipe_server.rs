// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The agent's end of the engine's Windows control channel (README "Run", contract §3.1): the
//! agent is the engine's launcher here, so it creates `\\.\pipe\fi-ds-<32 hex>` (one instance,
//! duplex, byte mode, remote clients rejected, the default security descriptor: full control for
//! the creator, SYSTEM and administrators, read only for others, so no other user can write to
//! it) and a 64-hex secret per engine start, passes both to `serve` (`--control pipe:<name>`,
//! `FI_DS_CONTROL_SECRET`), and waits up to the engine's own 5 s for it to connect. The engine
//! checks the secret in the controller's `hello`; the agent checks the client is its own child
//! (`GetNamedPipeClientProcessId`) when Windows can tell.
//!
//! The pipe handle is synchronous, and Windows serialises a synchronous handle's I/O: a blocked
//! read would stall every write. So one thread does both directions, as the engine's own client
//! does (`control::pipe`): it writes what is queued, reads only what `PeekNamedPipe` says is
//! there, and sleeps 1 to 10 ms when idle.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

type Handle = *mut core::ffi::c_void;

const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
/// `PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT` are all 0.
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
const BUFFER: u32 = 64 * 1024;
const ERROR_PIPE_CONNECTED: i32 = 535;
const ERROR_BROKEN_PIPE: i32 = 109;
const ERROR_NO_DATA: i32 = 232;
const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
const FILE_TYPE_PIPE: u32 = 3;

#[allow(unsafe_code)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer: u32,
        in_buffer: u32,
        default_timeout: u32,
        attributes: *mut core::ffi::c_void,
    ) -> Handle;
    fn ConnectNamedPipe(pipe: Handle, overlapped: *mut core::ffi::c_void) -> i32;
    fn GetNamedPipeClientProcessId(pipe: Handle, pid: *mut u32) -> i32;
    fn PeekNamedPipe(
        pipe: Handle,
        buffer: *mut core::ffi::c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
    fn GetFileType(file: Handle) -> u32;
}

/// A created pipe no client has connected to yet.
pub struct Listening {
    file: File,
    name: String,
    secret: String,
}

fn random_hex(n: usize) -> io::Result<String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|_| io::Error::other("no randomness"))?;
    Ok(super::sign::hex(&b))
}

/// Creates a fresh pipe with a random name, and its secret.
#[allow(unsafe_code)]
pub fn create() -> io::Result<Listening> {
    let name = format!(r"\\.\pipe\fi-ds-{}", random_hex(16)?);
    let secret = random_hex(32)?;
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a live, NUL-terminated UTF-16 string for the call's duration; null
    // attributes are the default security descriptor and a handle that is not inherited (the
    // engine child must not get the server end).
    let raw = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER,
            BUFFER,
            0,
            std::ptr::null_mut(),
        )
    };
    // INVALID_HANDLE_VALUE
    if raw as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh, valid pipe handle that nothing else owns.
    let file = File::from(unsafe { OwnedHandle::from_raw_handle(raw) });
    Ok(Listening { file, name, secret })
}

impl Listening {
    /// `\\.\pipe\fi-ds-<32 hex>`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The 64-hex secret `serve` gets in `FI_DS_CONTROL_SECRET` and the `hello` carries.
    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// Waits for the engine (`client`, its pid) to connect, until `deadline` or until `alive`
    /// says it ended. `ConnectNamedPipe` blocks on a helper thread; giving up connects to the
    /// pipe from here to release it.
    #[allow(unsafe_code)]
    pub fn accept(
        self,
        deadline: Instant,
        alive: &mut dyn FnMut() -> bool,
        client: Option<u32>,
    ) -> Option<File> {
        let raw = self.file.as_raw_handle() as usize;
        let (tx, rx) = mpsc::channel::<bool>();
        let waiter = std::thread::Builder::new()
            .name("agent-pipe-accept".into())
            .spawn(move || {
                // SAFETY: the handle stays open until this thread has reported (`accept` waits
                // for the report, or leaks the handle when none comes).
                let ok = unsafe { ConnectNamedPipe(raw as Handle, std::ptr::null_mut()) } != 0
                    || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED);
                let _ = tx.send(ok);
            });
        if waiter.is_err() {
            return None;
        }
        let connected = loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(ok) => break ok,
                Err(mpsc::RecvTimeoutError::Disconnected) => break false,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline && alive() => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // release the blocked wait with a connection of our own, then drop both
                    let me = OpenOptions::new().read(true).write(true).open(&self.name);
                    if rx.recv_timeout(Duration::from_secs(1)).is_err() {
                        // the thread may still use the handle: never close it under it
                        std::mem::forget(self.file);
                        return None;
                    }
                    drop(me);
                    return None;
                }
            }
        };
        if !connected {
            return None;
        }
        let mut pid = 0u32;
        // SAFETY: the pipe handle is live; `pid` is a local the call writes.
        let known = unsafe { GetNamedPipeClientProcessId(self.file.as_raw_handle(), &mut pid) };
        if known != 0 && client.is_some_and(|c| c != pid) {
            return None;
        }
        Some(self.file)
    }
}

#[allow(unsafe_code)]
fn available(file: &File) -> io::Result<u32> {
    let mut avail: u32 = 0;
    // SAFETY: the handle is the live pipe handle owned by `file`; a null buffer of size 0 only
    // queries the byte count, written to a local.
    let ok = unsafe {
        PeekNamedPipe(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut avail,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(avail)
    }
}

fn is_eof(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_BROKEN_PIPE) | Some(ERROR_NO_DATA) | Some(ERROR_PIPE_NOT_CONNECTED)
    )
}

/// The pipe's one I/O thread: writes `lines`, hands each complete line read (at most `max`
/// bytes) to `line`; ends at EOF, an error, `closed` (after writing what is queued) or when
/// `line` returns false.
pub fn run(
    mut file: File,
    lines: Receiver<Vec<u8>>,
    closed: Arc<AtomicBool>,
    max: usize,
    line: &mut dyn FnMut(&[u8]) -> bool,
) {
    let mut chunk = vec![0u8; 16 * 1024];
    let mut buf: Vec<u8> = Vec::new();
    let mut idle_ms = 1u64;
    'run: loop {
        let mut busy = false;
        loop {
            match lines.try_recv() {
                Ok(bytes) => {
                    busy = true;
                    if file.write_all(&bytes).is_err() {
                        break 'run;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'run,
            }
        }
        if closed.load(Ordering::Acquire) {
            while let Ok(bytes) = lines.try_recv() {
                if file.write_all(&bytes).is_err() {
                    break;
                }
            }
            let _ = file.flush();
            break;
        }
        match available(&file) {
            Ok(0) => {}
            Ok(n) => {
                busy = true;
                let want = (n as usize).min(chunk.len());
                match file.read(&mut chunk[..want]) {
                    Ok(0) => break,
                    Ok(got) => {
                        buf.extend_from_slice(&chunk[..got]);
                        while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                            let rest = buf.split_off(end + 1);
                            let whole = std::mem::replace(&mut buf, rest);
                            if whole.len() > max + 1 || !line(&whole) {
                                break 'run;
                            }
                        }
                        if buf.len() > max {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            Err(e) if is_eof(&e) => break,
            Err(_) => break,
        }
        if busy {
            idle_ms = 1;
        } else {
            std::thread::sleep(Duration::from_millis(idle_ms));
            idle_ms = (idle_ms * 2).min(10);
        }
    }
}

/// Whether the agent's standard input is a pipe (the node's stop channel; a console or `NUL`
/// is not).
#[allow(unsafe_code)]
pub fn stdin_is_pipe() -> bool {
    let handle = std::io::stdin().as_raw_handle();
    if handle.is_null() {
        return false;
    }
    // SAFETY: GetFileType only queries the handle, which the kernel validates.
    unsafe { GetFileType(handle) == FILE_TYPE_PIPE }
}
