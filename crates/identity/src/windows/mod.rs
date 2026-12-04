//! The Windows processes: each held by a process handle, read through it.
//!
//! Windows 10 1803 or later (`AF_UNIX`).

mod process;

pub(crate) use process::Process;
