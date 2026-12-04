//! The Windows sources: the `PhysicalDisk` performance counters, `sysinfo`
//! for the filesystems and the processes' parents, a handle on each process
//! of a tree, the IP Helper API for the interfaces, the gateway and the
//! probes, and `nvidia-smi` for the NVIDIA cards SetupAPI lists. Windows has
//! no source for the load, the pressure, the Wi-Fi link, the other cards or
//! a temperature other than an NVIDIA card's: they are absent.

mod disk;
mod gpu;
mod net;
mod probe;
mod process;

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::{Future, ready};
use std::io;
use std::net::Ipv4Addr;
use std::rc::Rc;

use nowcast_types::AnchorProcess;

use crate::nvidia::{self, NvidiaReading};
use crate::process::Units;
use crate::sources::{Disk, Filesystem, Gpu, Interface, Ping, Pressure, Process, Sources, Wifi};

/// The running machine. Its clones share the disks' counters and the
/// process list.
#[derive(Clone)]
pub struct System {
    /// `None` when the performance counters cannot be opened: no disk.
    disks: Rc<Option<disk::Counters>>,
    /// The processes and their parents, kept between readings.
    processes: Rc<RefCell<sysinfo::System>>,
}

impl Sources for System {
    type Sensors = ();
    type Card = gpu::Card;
    type Nvidia = HashMap<String, NvidiaReading>;

    fn open() -> io::Result<Self> {
        let processes = sysinfo::System::new().map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Self {
            disks: Rc::new(disk::Counters::open()),
            processes: Rc::new(RefCell::new(processes)),
        })
    }

    fn units(&self) -> Units {
        process::units()
    }

    fn sensors(&self) -> Self::Sensors {}

    fn cpu_temp(&self, _sensors: &()) -> Option<i64> {
        None
    }

    fn disks(&self) -> Vec<Disk> {
        self.disks
            .as_ref()
            .as_ref()
            .map(disk::Counters::disks)
            .unwrap_or_default()
    }

    fn disk_temp(&self, _sensors: &(), _disk: &Disk) -> Option<i64> {
        None
    }

    fn filesystems(&self) -> Vec<Filesystem> {
        disk::filesystems()
    }

    fn interfaces(&self) -> Vec<Interface> {
        net::interfaces()
    }

    fn wifi(_index: u32) -> impl Future<Output = Option<Wifi>> {
        ready(None)
    }

    fn cards(&self) -> Vec<Self::Card> {
        gpu::cards()
    }

    async fn nvidia(cards: &[Self::Card]) -> Option<Self::Nvidia> {
        if cards.is_empty() {
            None
        } else {
            nvidia::run_nvidia_smi().await
        }
    }

    fn gpu(&mut self, card: &Self::Card, _sensors: &(), nvidia: Option<&Self::Nvidia>) -> Gpu {
        gpu::reading(card, nvidia)
    }

    fn pressure(&self) -> Option<Pressure> {
        None
    }

    fn gateway(&self) -> Option<Ipv4Addr> {
        probe::gateway()
    }

    fn ping(target: Ipv4Addr, seq: u16) -> Ping {
        probe::ping(target, seq)
    }

    fn tree(&self, anchor: AnchorProcess) -> Option<Vec<Process>> {
        process::tree(&self.processes, anchor)
    }
}

/// Checks `detail` against the schema at `path` among [`crate::FILES`].
#[cfg(test)]
fn assert_follows(path: &str, detail: &serde_json::Value) {
    let (_, text) = crate::FILES.iter().find(|(p, _)| *p == path).unwrap();
    let validator = jsonschema::options()
        .build(&serde_json::from_str(text).unwrap())
        .unwrap();
    let errors: Vec<String> = validator
        .iter_errors(detail)
        .map(|e| e.to_string())
        .collect();
    assert!(errors.is_empty(), "{errors:?} in {detail}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sampler;

    #[tokio::test]
    async fn a_machine_sample_on_this_machine_follows_the_schema() {
        let mut sampler = Sampler::new(System::open().unwrap());
        sampler.prime();
        tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;
        let detail = sampler.sample().await;
        println!("{detail:#}");
        assert_follows("schemas/machine-v1.json", &detail);
        assert!(detail["cpu"]["usage"].is_i64());
        assert!(detail["memory"]["total_mib"].as_i64().unwrap() > 0);
        // Windows has no source for them.
        assert!(detail["cpu"].get("load").is_none());
        assert!(detail["cpu"].get("temp_c").is_none());
        assert!(detail.get("pressure").is_none());
    }
}
