//! Where the measures come from: one interface, [`Sources`], with a module
//! per system behind it. The sampler and the process trees only know this
//! interface and the readings it gives; they compute the usages and rates and
//! write the detail.

use std::future::Future;
use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use nowcast_types::AnchorProcess;

use crate::process::Units;

/// The machine's measures, as the system gives them. A measure the system
/// has no source for is absent from the readings, and so from the detail.
pub trait Sources: Sized {
    /// The temperature sensors at one sample: listing them reads no
    /// temperature.
    type Sensors;
    /// A graphics card, as the system lists it.
    type Card;
    /// What `nvidia-smi` said of the cards.
    type Nvidia;

    /// The sources of the running machine; an error where the system has
    /// none yet.
    fn open() -> io::Result<Self>;

    /// The units of a process tree's readings.
    fn units(&self) -> Units;

    fn sensors(&self) -> Self::Sensors;

    /// The CPU's package temperature, in whole degrees Celsius.
    fn cpu_temp(&self, sensors: &Self::Sensors) -> Option<i64>;

    /// The physical disks and their counters, by name.
    fn disks(&self) -> Vec<Disk>;

    /// A disk's temperature, in whole degrees Celsius.
    fn disk_temp(&self, sensors: &Self::Sensors, disk: &Disk) -> Option<i64>;

    /// The mounted filesystems, each once.
    fn filesystems(&self) -> Vec<Filesystem>;

    /// The physical network interfaces, by name.
    fn interfaces(&self) -> Vec<Interface>;

    /// The radio link of the Wi-Fi interface `index` to its access point,
    /// `None` when it has none.
    fn wifi(index: u32) -> impl Future<Output = Option<Wifi>>;

    /// The graphics cards, by address.
    fn cards(&self) -> Vec<Self::Card>;

    /// What `nvidia-smi` says of `cards`, when it has to run.
    fn nvidia(cards: &[Self::Card]) -> impl Future<Output = Option<Self::Nvidia>>;

    /// What `card` gives, with `nvidia` for an NVIDIA card.
    fn gpu(
        &mut self,
        card: &Self::Card,
        sensors: &Self::Sensors,
        nvidia: Option<&Self::Nvidia>,
    ) -> Gpu;

    /// The pressure stall of the CPU, memory and I/O.
    fn pressure(&self) -> Option<Pressure>;

    /// The gateway of the IPv4 default route.
    fn gateway(&self) -> Option<Ipv4Addr>;

    /// One ping to `target`, blocking for up to a second.
    fn ping(target: Ipv4Addr, seq: u16) -> Ping;

    /// The process tree of `anchor`, the anchor first; `None` when its pid
    /// is gone or names another process, its start instant not being
    /// `anchor.start`.
    fn tree(&self, anchor: AnchorProcess) -> Option<Vec<Process>>;
}

/// A disk's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskCounters {
    pub read_sectors: u64,
    pub write_sectors: u64,
    /// Milliseconds with an operation in flight.
    pub io_ticks: u64,
}

/// A physical disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub name: String,
    pub counters: DiskCounters,
    /// The real path of the disk's device, which its temperature sensor
    /// points to.
    pub device: Option<PathBuf>,
}

/// A mounted filesystem's space, in MiB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filesystem {
    pub mount: String,
    pub total_mib: u64,
    /// What an unprivileged user can still write, as `df` shows.
    pub available_mib: u64,
}

/// An interface's counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InterfaceCounters {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// Errors, both directions.
    pub errors: u64,
    /// Dropped packets, both directions.
    pub dropped: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub name: String,
    pub wifi: bool,
    /// The link's state, as the kernel names it: `up`, `down`...
    pub link: String,
    pub index: Option<u32>,
    pub counters: Option<InterfaceCounters>,
}

/// The radio link of a Wi-Fi interface to its access point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wifi {
    pub signal_dbm: Option<i64>,
    pub rx_mbit_s: Option<i64>,
    pub tx_mbit_s: Option<i64>,
}

// Only the sources build a vendor, and the Windows ones build only `Nvidia`.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    Amd,
    Nvidia,
    Intel,
    Other,
}

/// What a graphics card gives. An asleep card is `suspended` and has no
/// measures: reading them would wake it.
#[derive(Debug, Clone, PartialEq)]
pub struct Gpu {
    /// The PCI address: `0000:65:00.0`.
    pub id: String,
    pub vendor: Vendor,
    pub name: Option<String>,
    pub suspended: bool,
    pub usage: Option<i64>,
    pub temp_c: Option<i64>,
    pub vram_used_mib: Option<i64>,
    pub vram_total_mib: Option<i64>,
    pub gtt_used_mib: Option<i64>,
    pub gtt_total_mib: Option<i64>,
}

/// The share of the last 10 s during which tasks waited on a resource, in
/// whole percent: `some` of them, or `full`, all of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stall {
    pub some: Option<i64>,
    pub full: Option<i64>,
}

/// The pressure stall of each resource the system reports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pressure {
    pub cpu: Option<Stall>,
    pub memory: Option<Stall>,
    pub io: Option<Stall>,
}

/// What a ping gave.
// Only the sources answer a ping, and the Windows ones never answer
// `NotPermitted`: `IcmpSendEcho2` needs no privilege.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ping {
    Answered(Duration),
    Lost,
    /// The machine does not permit unprivileged ICMP.
    NotPermitted,
}

/// One process of a tree at one reading. Times are in the ticks of
/// [`Units`], and `start` in the unit of `anchor_start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    pub start: u64,
    /// The CPU time it took itself.
    pub own: u64,
    /// The time of the children it waited for, theirs included.
    pub reaped: u64,
    /// Its anonymous resident pages.
    pub anon_pages: u64,
}
