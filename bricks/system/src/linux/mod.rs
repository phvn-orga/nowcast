//! The Linux sources: `/proc` and `/sys`, `statvfs`, nl80211 for the Wi-Fi
//! link, `nvidia-smi` for an NVIDIA card, and an unprivileged ICMP socket for
//! the probes.

mod disk;
mod gpu;
mod net;
mod pressure;
mod probe;
mod process;
mod sensors;
#[cfg(test)]
mod testing;

use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use nowcast_types::AnchorProcess;

use crate::nvidia::{self, NvidiaReading};
use crate::process::Units;
use crate::sources::{Disk, Filesystem, Gpu, Interface, Ping, Pressure, Process, Sources, Wifi};

/// The machine whose `/proc` and `/sys` are under `root`.
#[derive(Debug, Clone)]
pub struct System {
    root: PathBuf,
    names: gpu::Names,
}

impl System {
    /// The machine whose `/proc` and `/sys` are under `root`.
    pub fn at(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            names: gpu::Names::default(),
        }
    }
}

impl Sources for System {
    type Sensors = Vec<sensors::Sensor>;
    type Card = gpu::Card;
    type Nvidia = HashMap<String, NvidiaReading>;

    fn open() -> io::Result<Self> {
        Ok(Self::at(Path::new("/")))
    }

    fn units(&self) -> Units {
        process::units()
    }

    fn sensors(&self) -> Self::Sensors {
        sensors::list(&self.root)
    }

    fn cpu_temp(&self, sensors: &Self::Sensors) -> Option<i64> {
        sensors::cpu(sensors)
    }

    fn disks(&self) -> Vec<Disk> {
        disk::disks(&self.root)
    }

    fn disk_temp(&self, sensors: &Self::Sensors, disk: &Disk) -> Option<i64> {
        disk.device
            .as_deref()
            .and_then(|device| sensors::of_device(sensors, device, "Composite"))
    }

    fn filesystems(&self) -> Vec<Filesystem> {
        disk::filesystems(&self.root)
    }

    fn interfaces(&self) -> Vec<Interface> {
        net::interfaces(&self.root)
    }

    fn wifi(index: u32) -> impl Future<Output = Option<Wifi>> {
        net::wifi(index)
    }

    fn cards(&self) -> Vec<Self::Card> {
        gpu::cards(&self.root)
    }

    async fn nvidia(cards: &[Self::Card]) -> Option<Self::Nvidia> {
        if gpu::wants_nvidia_smi(cards) {
            nvidia::run_nvidia_smi().await
        } else {
            None
        }
    }

    fn gpu(
        &mut self,
        card: &Self::Card,
        sensors: &Self::Sensors,
        nvidia: Option<&Self::Nvidia>,
    ) -> Gpu {
        let name = self.names.of(&self.root, card);
        gpu::reading(card, name.as_deref(), sensors, nvidia)
    }

    fn pressure(&self) -> Option<Pressure> {
        pressure::read(&self.root)
    }

    fn gateway(&self) -> Option<Ipv4Addr> {
        let route = fs::read_to_string(self.root.join("proc/net/route")).unwrap_or_default();
        probe::gateway(&route)
    }

    fn ping(target: Ipv4Addr, seq: u16) -> Ping {
        probe::ping(target, seq)
    }

    fn tree(&self, anchor: AnchorProcess) -> Option<Vec<Process>> {
        process::tree(&self.root.join("proc"), anchor)
    }
}
