//! The Linux processes: each held by a pidfd, read from `/proc`.
//!
//! Linux 6.5 or later (`SO_PEERPIDFD`).

mod process;

pub(crate) use process::Process;
