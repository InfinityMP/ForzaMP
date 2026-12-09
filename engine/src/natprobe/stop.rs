// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! Ctrl+C for the NAT test: the first press only sets a flag, so every loop ends at its next
//! check and the UPnP test mapping is still removed on the way out; a second press ends the
//! process the usual way. Installed by the CLI only (never by the library calls the tests use).

use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

/// Whether Ctrl+C was pressed.
pub fn requested() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Installs the handler (best effort).
pub fn install() {
    sys::install();
}

#[cfg(unix)]
mod sys {
    use std::ffi::c_int;
    use std::sync::atomic::Ordering;

    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;
    const SIG_DFL: usize = 0;

    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn signal(sig: c_int, handler: usize) -> usize;
    }

    #[allow(unsafe_code)]
    extern "C" fn on_signal(sig: c_int) {
        super::STOP.store(true, Ordering::Relaxed);
        // SAFETY: signal(2) is async-signal-safe; the next press gets the default action.
        unsafe {
            signal(sig, SIG_DFL);
        }
    }

    #[allow(unsafe_code)]
    pub fn install() {
        // SAFETY: the handler only stores an atomic and calls signal(2), both async-signal-safe.
        unsafe {
            signal(SIGINT, on_signal as extern "C" fn(c_int) as usize);
            signal(SIGTERM, on_signal as extern "C" fn(c_int) as usize);
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::sync::atomic::Ordering;

    #[allow(unsafe_code)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    /// Runs on a thread of its own (Windows makes one per event): TRUE keeps the process alive
    /// the first time, FALSE lets the default handler end it on the second press.
    #[allow(unsafe_code)]
    unsafe extern "system" fn on_ctrl(_event: u32) -> i32 {
        i32::from(!super::STOP.swap(true, Ordering::Relaxed))
    }

    #[allow(unsafe_code)]
    pub fn install() {
        // SAFETY: registers a handler that only touches an atomic.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    pub fn install() {}
}
