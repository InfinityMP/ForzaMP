// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! A kill-on-close Windows job object (SERVER.md §8): every process in it ends when the last
//! handle to the job closes, so a supervisor that dies, even by `TerminateProcess`, takes its
//! children with it. The node puts its engine agent in one; the agent puts its `serve` child in
//! one of its own (a nested job, Windows 8 and later), so either level ending cleans up below it.
//! A child the supervisor spawns later is in the supervisor's job too (no breakaway is allowed).
//!
//! The FFI is here, not in the node, because the node forbids `unsafe` and this crate is the one
//! that type-checks for `x86_64-pc-windows-msvc` on a machine without a C toolchain.

use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};

type Handle = *mut core::ffi::c_void;

/// `JobObjectExtendedLimitInformation` of `JOBOBJECTINFOCLASS`.
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
/// What `AssignProcessToJobObject` needs on the process handle.
const PROCESS_SET_QUOTA: u32 = 0x0100;
const PROCESS_TERMINATE: u32 = 0x0001;

/// `JOBOBJECT_BASIC_LIMIT_INFORMATION`.
#[repr(C)]
#[derive(Default)]
struct BasicLimits {
    per_process_user_time_limit: i64,
    per_job_user_time_limit: i64,
    limit_flags: u32,
    minimum_working_set_size: usize,
    maximum_working_set_size: usize,
    active_process_limit: u32,
    affinity: usize,
    priority_class: u32,
    scheduling_class: u32,
}

/// `IO_COUNTERS`.
#[repr(C)]
#[derive(Default)]
struct IoCounters {
    read_operation_count: u64,
    write_operation_count: u64,
    other_operation_count: u64,
    read_transfer_count: u64,
    write_transfer_count: u64,
    other_transfer_count: u64,
}

/// `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`.
#[repr(C)]
#[derive(Default)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: IoCounters,
    process_memory_limit: usize,
    job_memory_limit: usize,
    peak_process_memory_used: usize,
    peak_job_memory_used: usize,
}

// The Windows SDK's sizes on x64 (64 + 48 + 32): a layout slip fails the build, not the call.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ExtendedLimits>() == 144);

#[allow(unsafe_code)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *mut core::ffi::c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(
        job: Handle,
        class: i32,
        info: *const core::ffi::c_void,
        size: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
}

/// A kill-on-close job. Keep it for as long as its processes may run: dropping it closes the
/// handle and ends every process in it.
pub struct Job(OwnedHandle);

impl Job {
    /// An unnamed job with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, its handle not inheritable.
    #[allow(unsafe_code)]
    pub fn kill_on_close() -> io::Result<Job> {
        // SAFETY: null attributes (default security, handle not inherited) and a null name are
        // valid; the call returns a new handle or null.
        let raw = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a fresh, valid job handle that nothing else owns.
        let job = Job(unsafe { OwnedHandle::from_raw_handle(raw) });
        let mut info = ExtendedLimits::default();
        info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job handle is live; `info` is a correctly laid out
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION local, read only during the call.
        let ok = unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&info as *const ExtendedLimits).cast(),
                std::mem::size_of::<ExtendedLimits>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Puts a child into the job.
    #[allow(unsafe_code)]
    pub fn assign(&self, child: &std::process::Child) -> io::Result<()> {
        // SAFETY: both handles are live: the job's is owned by `self`, the process's by `child`.
        let ok = unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Puts a running process into the job by its id (tokio's `Child::id()`: while the parent
    /// holds the child's handle, the id cannot name another process).
    #[allow(unsafe_code)]
    pub fn assign_pid(&self, pid: u32) -> io::Result<()> {
        // SAFETY: plain call; the result is a new handle or null.
        let raw = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a fresh process handle that nothing else owns; closed when `process` drops.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: both handles are live and owned here.
        let ok =
            unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}
