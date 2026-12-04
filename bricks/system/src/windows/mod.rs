//! The Windows sources: not written yet. Opening them is an error, so the
//! brick stops at its start, and [`System`] has no value.
//!
//! It holds a private `Never` rather than being an empty enum: an empty type
//! would make the code after a successful `open` unreachable, and the
//! compiler warn about it.

use std::future::{Future, ready};
use std::io;
use std::net::Ipv4Addr;

use nowcast_platform::unsupported;
use nowcast_types::AnchorProcess;

use crate::process::Units;
use crate::sources::{Disk, Filesystem, Gpu, Interface, Ping, Pressure, Process, Sources, Wifi};

/// No value: what makes [`System`] impossible to build.
#[derive(Debug, Clone)]
enum Never {}

/// The machine. None exists until the Windows sources are written.
#[derive(Debug, Clone)]
pub struct System(Never);

impl Sources for System {
    type Sensors = ();
    type Card = ();
    type Nvidia = ();

    fn open() -> io::Result<Self> {
        Err(unsupported("measuring the system"))
    }

    fn units(&self) -> Units {
        match self.0 {}
    }

    fn sensors(&self) -> Self::Sensors {
        match self.0 {}
    }

    fn cpu_temp(&self, _sensors: &()) -> Option<i64> {
        match self.0 {}
    }

    fn disks(&self) -> Vec<Disk> {
        match self.0 {}
    }

    fn disk_temp(&self, _sensors: &(), _disk: &Disk) -> Option<i64> {
        match self.0 {}
    }

    fn filesystems(&self) -> Vec<Filesystem> {
        match self.0 {}
    }

    fn interfaces(&self) -> Vec<Interface> {
        match self.0 {}
    }

    fn wifi(_index: u32) -> impl Future<Output = Option<Wifi>> {
        ready(None)
    }

    fn cards(&self) -> Vec<()> {
        match self.0 {}
    }

    fn nvidia(_cards: &[()]) -> impl Future<Output = Option<()>> {
        ready(None)
    }

    fn gpu(&mut self, _card: &(), _sensors: &(), _nvidia: Option<&()>) -> Gpu {
        match self.0 {}
    }

    fn pressure(&self) -> Option<Pressure> {
        match self.0 {}
    }

    fn gateway(&self) -> Option<Ipv4Addr> {
        match self.0 {}
    }

    fn ping(_target: Ipv4Addr, _seq: u16) -> Ping {
        Ping::NotPermitted
    }

    fn tree(&self, _anchor: AnchorProcess) -> Option<Vec<Process>> {
        match self.0 {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sources_are_not_supported_yet() {
        let error = System::open().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "measuring the system is not supported on Windows yet"
        );
    }
}
