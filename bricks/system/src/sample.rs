//! One sample of the machine: the `system.machine/v1` detail. Usages and
//! rates compare two readings, so the sampler keeps the previous one.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::probe::{self, Window};
use crate::sources::{
    Disk, DiskCounters, Gpu, Interface, InterfaceCounters, Ping, Pressure, Sources, Stall, Vendor,
    Wifi,
};

/// The shortest time between two probe samples. A `refresh` between two
/// regular samples reuses the last figures, so that the probes' window keeps
/// covering 30 s; a bit under the 2 s pace, to absorb its jitter.
const PROBE_EVERY: Duration = Duration::from_millis(1750);

/// The counters of the previous reading.
struct Previous {
    at: Instant,
    disks: HashMap<String, DiskCounters>,
    interfaces: HashMap<String, InterfaceCounters>,
}

pub struct Sampler<S> {
    sources: S,
    /// `None` when `sysinfo` cannot start: the CPU and memory are absent.
    system: Option<sysinfo::System>,
    previous: Option<Previous>,
    gateway: Option<Ipv4Addr>,
    gateway_window: Window,
    internet_window: Window,
    seq: u16,
    /// When the probes last ran, and what they gave.
    probed_at: Option<Instant>,
    probes: Option<Value>,
}

impl<S: Sources + 'static> Sampler<S> {
    /// A sampler of the machine `sources` read.
    pub fn new(sources: S) -> Self {
        Self {
            sources,
            system: sysinfo::System::new().ok(),
            previous: None,
            gateway: None,
            gateway_window: Window::default(),
            internet_window: Window::default(),
            seq: 0,
            probed_at: None,
            probes: None,
        }
    }

    /// Takes a reading that publishes nothing, for the usages and rates of
    /// the next sample.
    pub fn prime(&mut self) {
        if let Some(system) = &mut self.system {
            system.refresh_cpu_usage();
        }
        self.previous = Some(self.counters().2);
    }

    fn counters(&self) -> (Vec<Disk>, Vec<Interface>, Previous) {
        let disks = self.sources.disks();
        let interfaces = self.sources.interfaces();
        let previous = Previous {
            at: Instant::now(),
            disks: disks.iter().map(|d| (d.name.clone(), d.counters)).collect(),
            interfaces: interfaces
                .iter()
                .filter_map(|i| Some((i.name.clone(), i.counters?)))
                .collect(),
        };
        (disks, interfaces, previous)
    }

    /// Reads the machine. The probes, `nvidia-smi` and the Wi-Fi link run
    /// together, so a sample takes the longest of their timeouts at most:
    /// `nvidia-smi`'s 1.5 s.
    pub async fn sample(&mut self) -> Value {
        let mut detail = Map::new();
        let sensors = self.sources.sensors();
        detail.insert("cpu".into(), self.cpu(&sensors));
        detail.insert("memory".into(), self.memory());

        let (disks, interfaces, current) = self.counters();
        let previous = self.previous.replace(current);
        let elapsed = previous
            .as_ref()
            .map(|p| self.previous.as_ref().unwrap().at.duration_since(p.at));

        let cards = self.sources.cards();
        let nvidia = S::nvidia(&cards);
        let wifi = futures::future::join_all(interfaces.iter().map(|i| async {
            match i.index {
                Some(index) if i.wifi && i.link == "up" => S::wifi(index).await,
                _ => None,
            }
        }));
        let (nvidia, wifi, probes) = tokio::join!(nvidia, wifi, self.probe());

        let gpus: Vec<Value> = cards
            .iter()
            .map(|card| gpu_entry(&self.sources.gpu(card, &sensors, nvidia.as_ref())))
            .collect();
        detail.insert("gpus".into(), Value::Array(gpus));

        let disks: Vec<Value> = disks
            .iter()
            .map(|d| {
                let before = previous.as_ref().and_then(|p| p.disks.get(&d.name));
                let temp = self.sources.disk_temp(&sensors, d);
                disk_entry(d, before.zip(elapsed), temp)
            })
            .collect();
        detail.insert("disks".into(), Value::Array(disks));
        detail.insert("filesystems".into(), self.filesystems());

        let interfaces: Vec<Value> = interfaces
            .iter()
            .zip(wifi)
            .map(|(i, wifi)| {
                let before = previous.as_ref().and_then(|p| p.interfaces.get(&i.name));
                interface_entry(i, before.zip(elapsed), wifi)
            })
            .collect();
        let mut network = Map::new();
        network.insert("interfaces".into(), Value::Array(interfaces));
        if let Some(probes) = probes {
            network.insert("probes".into(), probes);
        }
        detail.insert("network".into(), Value::Object(network));

        if let Some(pressure) = self.sources.pressure() {
            detail.insert("pressure".into(), pressure_entry(&pressure));
        }
        Value::Object(detail)
    }

    fn cpu(&mut self, sensors: &S::Sensors) -> Value {
        let mut cpu = Map::new();
        if let Some(system) = &mut self.system {
            system.refresh_cpu_usage();
            cpu.insert("usage".into(), json!(percent(system.global_cpu_usage())));
            let cores: Vec<i64> = system.cpus().iter().map(|c| percent(c.usage())).collect();
            cpu.insert("cores".into(), json!(cores));
        }
        if let Ok(load) = sysinfo::System::load_average() {
            let two = |x: f64| (x * 100.0).round() / 100.0;
            cpu.insert(
                "load".into(),
                json!([two(load.one), two(load.five), two(load.fifteen)]),
            );
        }
        if let Some(temp) = self.sources.cpu_temp(sensors) {
            cpu.insert("temp_c".into(), json!(temp));
        }
        Value::Object(cpu)
    }

    fn memory(&mut self) -> Value {
        let Some(system) = &mut self.system else {
            return json!({});
        };
        system.refresh_memory();
        json!({
            "total_mib": system.total_memory() >> 20,
            "available_mib": system.available_memory() >> 20,
            "swap_total_mib": system.total_swap() >> 20,
            "swap_used_mib": system.used_swap() >> 20,
        })
    }

    fn filesystems(&self) -> Value {
        let entries: Vec<Value> = self
            .sources
            .filesystems()
            .into_iter()
            .map(|f| json!({ "mount": f.mount, "total_mib": f.total_mib, "available_mib": f.available_mib }))
            .collect();
        Value::Array(entries)
    }

    /// The probes' figures: the last ones within [`PROBE_EVERY`] of the
    /// previous run, a new run otherwise.
    async fn probe(&mut self) -> Option<Value> {
        let now = Instant::now();
        if !probe_due(self.probed_at, now) {
            return self.probes.clone();
        }
        self.probed_at = Some(now);
        self.probes = self.run_probes().await;
        self.probes.clone()
    }

    /// Pings the gateway and the internet hosts together. `None` when the
    /// machine does not permit unprivileged ICMP.
    async fn run_probes(&mut self) -> Option<Value> {
        let gateway = self.sources.gateway();
        if gateway != self.gateway {
            self.gateway = gateway;
            self.gateway_window.clear();
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let ping = |target: Ipv4Addr| tokio::task::spawn_blocking(move || S::ping(target, seq));
        let to_gateway = gateway.map(ping);
        let to_internet: Vec<_> = probe::INTERNET.into_iter().map(ping).collect();
        let gateway_ping = match to_gateway {
            Some(task) => Some(task.await.unwrap_or(Ping::Lost)),
            None => None,
        };
        let mut internet_pings = Vec::new();
        for task in to_internet {
            internet_pings.push(task.await.unwrap_or(Ping::Lost));
        }
        if gateway_ping == Some(Ping::NotPermitted) || internet_pings.contains(&Ping::NotPermitted)
        {
            self.gateway_window.clear();
            self.internet_window.clear();
            return None;
        }
        let mut probes = Map::new();
        if let (Some(address), Some(ping)) = (gateway, gateway_ping) {
            self.gateway_window.push(fastest(&[ping]));
            let mut entry = Map::new();
            entry.insert("target".into(), json!(address.to_string()));
            entry.extend(self.gateway_window.figures());
            probes.insert("gateway".into(), Value::Object(entry));
        }
        self.internet_window.push(fastest(&internet_pings));
        let mut entry = Map::new();
        let targets: Vec<String> = probe::INTERNET.iter().map(Ipv4Addr::to_string).collect();
        entry.insert("targets".into(), json!(targets));
        entry.extend(self.internet_window.figures());
        probes.insert("internet".into(), Value::Object(entry));
        Some(Value::Object(probes))
    }
}

/// Whether the probes run again, the last run being at `last`.
fn probe_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= PROBE_EVERY)
}

fn percent(usage: f32) -> i64 {
    f64::from(usage).round().clamp(0.0, 100.0) as i64
}

/// The fastest answer among `pings`, `None` when none answered.
fn fastest(pings: &[Ping]) -> Option<Duration> {
    pings
        .iter()
        .filter_map(|p| match p {
            Ping::Answered(rtt) => Some(*rtt),
            _ => None,
        })
        .min()
}

/// `bytes` over `elapsed`, in whole KiB/s.
fn kib_s(bytes: u64, elapsed: Duration) -> i64 {
    (bytes as f64 / 1024.0 / elapsed.as_secs_f64()).round() as i64
}

/// A disk's entry. Rates need the previous counters and the time since.
fn disk_entry(disk: &Disk, before: Option<(&DiskCounters, Duration)>, temp: Option<i64>) -> Value {
    let mut entry = Map::new();
    entry.insert("name".into(), json!(disk.name));
    if let Some((before, elapsed)) = before.filter(|(_, e)| !e.is_zero()) {
        let now = &disk.counters;
        let sectors = |now: u64, then: u64| now.saturating_sub(then) * 512;
        entry.insert(
            "read_kib_s".into(),
            json!(kib_s(
                sectors(now.read_sectors, before.read_sectors),
                elapsed
            )),
        );
        entry.insert(
            "write_kib_s".into(),
            json!(kib_s(
                sectors(now.write_sectors, before.write_sectors),
                elapsed
            )),
        );
        let busy_ms = now.io_ticks.saturating_sub(before.io_ticks) as f64;
        let busy = (busy_ms / elapsed.as_secs_f64() / 10.0).round().min(100.0) as i64;
        entry.insert("busy".into(), json!(busy));
    }
    if let Some(temp) = temp {
        entry.insert("temp_c".into(), json!(temp));
    }
    Value::Object(entry)
}

/// An interface's entry. Rates and counts need the previous counters.
fn interface_entry(
    interface: &Interface,
    before: Option<(&InterfaceCounters, Duration)>,
    wifi: Option<Wifi>,
) -> Value {
    let mut entry = Map::new();
    entry.insert("name".into(), json!(interface.name));
    let kind = if interface.wifi { "wifi" } else { "ethernet" };
    entry.insert("kind".into(), json!(kind));
    entry.insert("link".into(), json!(interface.link));
    if let (Some(now), Some((before, elapsed))) =
        (interface.counters, before.filter(|(_, e)| !e.is_zero()))
    {
        entry.insert(
            "rx_kib_s".into(),
            json!(kib_s(now.rx_bytes.saturating_sub(before.rx_bytes), elapsed)),
        );
        entry.insert(
            "tx_kib_s".into(),
            json!(kib_s(now.tx_bytes.saturating_sub(before.tx_bytes), elapsed)),
        );
        entry.insert(
            "errors".into(),
            json!(now.errors.saturating_sub(before.errors)),
        );
        entry.insert(
            "dropped".into(),
            json!(now.dropped.saturating_sub(before.dropped)),
        );
    }
    if let Some(wifi) = wifi {
        let mut link = Map::new();
        for (key, value) in [
            ("signal_dbm", wifi.signal_dbm),
            ("rx_mbit_s", wifi.rx_mbit_s),
            ("tx_mbit_s", wifi.tx_mbit_s),
        ] {
            if let Some(value) = value {
                link.insert(key.into(), json!(value));
            }
        }
        entry.insert("wifi".into(), Value::Object(link));
    }
    Value::Object(entry)
}

/// A card's entry. An asleep card is marked `suspended` and has no
/// measures.
pub(crate) fn gpu_entry(gpu: &Gpu) -> Value {
    let mut entry = Map::new();
    entry.insert("id".into(), json!(gpu.id));
    let vendor = match gpu.vendor {
        Vendor::Amd => "amd",
        Vendor::Nvidia => "nvidia",
        Vendor::Intel => "intel",
        Vendor::Other => "other",
    };
    entry.insert("vendor".into(), json!(vendor));
    if let Some(name) = &gpu.name {
        entry.insert("name".into(), json!(name));
    }
    if gpu.suspended {
        entry.insert("suspended".into(), json!(true));
        return Value::Object(entry);
    }
    for (key, value) in [
        ("usage", gpu.usage),
        ("temp_c", gpu.temp_c),
        ("vram_used_mib", gpu.vram_used_mib),
        ("vram_total_mib", gpu.vram_total_mib),
        ("gtt_used_mib", gpu.gtt_used_mib),
        ("gtt_total_mib", gpu.gtt_total_mib),
    ] {
        if let Some(value) = value {
            entry.insert(key.into(), json!(value));
        }
    }
    Value::Object(entry)
}

/// The `pressure` object: each resource the system reports, with the figures
/// it has.
pub(crate) fn pressure_entry(pressure: &Pressure) -> Value {
    let stall = |stall: &Stall| {
        let mut figures = Map::new();
        for (key, value) in [("some", stall.some), ("full", stall.full)] {
            if let Some(value) = value {
                figures.insert(key.into(), json!(value));
            }
        }
        Value::Object(figures)
    };
    let mut entry = Map::new();
    for (resource, figures) in [
        ("cpu", &pressure.cpu),
        ("memory", &pressure.memory),
        ("io", &pressure.io),
    ] {
        if let Some(figures) = figures {
            entry.insert(resource.into(), stall(figures));
        }
    }
    Value::Object(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(read: u64, write: u64, ticks: u64) -> Disk {
        Disk {
            name: "nvme0n1".into(),
            counters: DiskCounters {
                read_sectors: read,
                write_sectors: write,
                io_ticks: ticks,
            },
            device: None,
        }
    }

    #[test]
    fn disk_rates_and_busy_time_cover_the_last_sample() {
        let before = disk(0, 1000, 100).counters;
        // 4096 sectors read, 2048 written, 50 ms busy, over 2 s.
        let entry = disk_entry(
            &disk(4096, 3048, 150),
            Some((&before, Duration::from_secs(2))),
            Some(25),
        );
        assert_eq!(
            entry,
            json!({ "name": "nvme0n1", "read_kib_s": 1024, "write_kib_s": 512, "busy": 3, "temp_c": 25 })
        );
    }

    #[test]
    fn a_disk_seen_for_the_first_time_has_no_rates() {
        assert_eq!(
            disk_entry(&disk(1, 2, 3), None, None),
            json!({ "name": "nvme0n1" })
        );
    }

    #[test]
    fn interface_rates_counts_and_wifi() {
        let interface = Interface {
            name: "wlp99s0".into(),
            wifi: true,
            link: "up".into(),
            index: Some(3),
            counters: Some(InterfaceCounters {
                rx_bytes: 2048 * 2 + 100,
                tx_bytes: 1024 + 100,
                errors: 5,
                dropped: 1,
            }),
        };
        let before = InterfaceCounters {
            rx_bytes: 100,
            tx_bytes: 100,
            errors: 5,
            dropped: 0,
        };
        let wifi = Wifi {
            signal_dbm: Some(-37),
            rx_mbit_s: None,
            tx_mbit_s: Some(287),
        };
        assert_eq!(
            interface_entry(
                &interface,
                Some((&before, Duration::from_secs(2))),
                Some(wifi)
            ),
            json!({
                "name": "wlp99s0", "kind": "wifi", "link": "up",
                "rx_kib_s": 2, "tx_kib_s": 1, "errors": 0, "dropped": 1,
                "wifi": { "signal_dbm": -37, "tx_mbit_s": 287 }
            })
        );
    }

    #[test]
    fn a_counter_that_went_back_reads_as_zero() {
        let interface = Interface {
            name: "eno1".into(),
            wifi: false,
            link: "down".into(),
            index: None,
            counters: Some(InterfaceCounters::default()),
        };
        let before = InterfaceCounters {
            rx_bytes: 5000,
            tx_bytes: 5000,
            errors: 3,
            dropped: 3,
        };
        assert_eq!(
            interface_entry(&interface, Some((&before, Duration::from_secs(2))), None),
            json!({
                "name": "eno1", "kind": "ethernet", "link": "down",
                "rx_kib_s": 0, "tx_kib_s": 0, "errors": 0, "dropped": 0
            })
        );
    }

    #[test]
    fn a_refresh_between_two_samples_does_not_probe() {
        let start = Instant::now();
        assert!(probe_due(None, start));
        // A refresh 1 s after a sample, then the next sample on its pace.
        assert!(!probe_due(Some(start), start + Duration::from_secs(1)));
        assert!(probe_due(Some(start), start + Duration::from_millis(1990)));
        assert!(probe_due(Some(start), start + Duration::from_secs(3)));
    }

    #[test]
    fn the_fastest_answer_counts() {
        let fast = Duration::from_millis(8);
        assert_eq!(
            fastest(&[
                Ping::Answered(Duration::from_millis(21)),
                Ping::Answered(fast)
            ]),
            Some(fast)
        );
        assert_eq!(fastest(&[Ping::Lost, Ping::Answered(fast)]), Some(fast));
        assert_eq!(fastest(&[Ping::Lost, Ping::Lost]), None);
    }
}
