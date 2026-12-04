//! The Windows types.

use std::os::windows::io::BorrowedSocket;

pub type PeerSocket<'a> = BorrowedSocket<'a>;
