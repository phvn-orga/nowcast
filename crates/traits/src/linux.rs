//! The Linux types.

use std::os::fd::BorrowedFd;

pub type PeerSocket<'a> = BorrowedFd<'a>;
