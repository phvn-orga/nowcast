//! The Windows side of launching a brick: not written yet. Every launch is
//! an error, so a group has no value.
//!
//! The group holds a private `Never` rather than being an empty enum: an
//! empty type would make the code after a successful `of` unreachable, and
//! the compiler warn about it.

use std::io;

use nowcast_platform::unsupported;
use nowcast_types::BrickName;
use tokio::process::{Child, Command};

use crate::system::BrickGroup;

/// No value: what makes a group impossible to build.
enum Never {}

/// A brick's job object. None exists until launching is written.
pub(crate) struct Group(Never);

fn none() -> io::Error {
    unsupported("launching a brick")
}

impl BrickGroup for Group {
    fn command(_program: &str) -> io::Result<Command> {
        Err(none())
    }

    fn of(_child: &Child) -> io::Result<Self> {
        Err(none())
    }

    fn terminate(&self, _brick: &BrickName) {
        match self.0 {}
    }

    fn kill(&self, _brick: &BrickName) {
        match self.0 {}
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use nowcast_conformance::probe;
    use nowcast_traits::BrickLauncher;

    use crate::ProcessLauncher;

    #[test]
    fn launching_a_brick_is_not_supported_yet() {
        let declaration = probe::declaration(vec!["tool".into()], std::env::temp_dir());
        let error = ProcessLauncher
            .launch(&declaration)
            .err()
            .expect("a brick was launched");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
}
