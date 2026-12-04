//! `nvidia-smi`, installed with NVIDIA's driver: the same query on every
//! system, its cards named by their PCI address.

use std::collections::HashMap;
use std::time::Duration;

/// How long `nvidia-smi` has to answer.
const NVIDIA_SMI_TIMEOUT: Duration = Duration::from_millis(1500);

/// What `nvidia-smi` says of one card. A value it cannot give is `None`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct NvidiaReading {
    pub name: Option<String>,
    pub usage: Option<i64>,
    pub vram_used_mib: Option<i64>,
    pub vram_total_mib: Option<i64>,
    pub temp_c: Option<i64>,
}

/// The query `nvidia-smi` answers, in this order.
pub const NVIDIA_QUERY: &str =
    "pci.bus_id,name,utilization.gpu,memory.used,memory.total,temperature.gpu";

/// Parses `nvidia-smi --query-gpu=<NVIDIA_QUERY> --format=csv,noheader,nounits`,
/// by card address in sysfs's form.
pub fn parse_nvidia_smi(output: &str) -> HashMap<String, NvidiaReading> {
    let mut readings = HashMap::new();
    for line in output.lines() {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        let [bus, name, usage, used, total, temp] = fields[..] else {
            continue;
        };
        let Some(id) = pci_address(bus) else {
            continue;
        };
        let number = |s: &str| s.parse::<f64>().ok().map(|n| n.round() as i64);
        readings.insert(
            id,
            NvidiaReading {
                name: (!name.is_empty() && !name.starts_with('[')).then(|| name.to_owned()),
                usage: number(usage),
                vram_used_mib: number(used),
                vram_total_mib: number(total),
                temp_c: number(temp),
            },
        );
    }
    readings
}

/// `00000000:01:00.0`, as NVIDIA writes it, in sysfs's form: `0000:01:00.0`.
fn pci_address(bus: &str) -> Option<String> {
    let (domain, rest) = bus.split_once(':')?;
    let domain = u32::from_str_radix(domain, 16).ok()?;
    let (bus, rest) = rest.split_once(':')?;
    let (device, function) = rest.split_once('.')?;
    Some(format!(
        "{domain:04x}:{:02x}:{:02x}.{:x}",
        u8::from_str_radix(bus, 16).ok()?,
        u8::from_str_radix(device, 16).ok()?,
        u8::from_str_radix(function, 16).ok()?,
    ))
}

/// Runs `nvidia-smi` from the service's `PATH`. `None` when it is missing,
/// fails or takes too long.
pub async fn run_nvidia_smi() -> Option<HashMap<String, NvidiaReading>> {
    let child = tokio::process::Command::new("nvidia-smi")
        .arg(format!("--query-gpu={NVIDIA_QUERY}"))
        .arg("--format=csv,noheader,nounits")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(NVIDIA_SMI_TIMEOUT, child)
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| parse_nvidia_smi(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_smi_output_maps_to_sysfs_addresses() {
        let output = "00000000:01:00.0, NVIDIA GeForce RTX 4090, 12, 1024, 24564, 41\n\
                      00000000:02:00.0, [N/A], [N/A], [Not Supported], 8192, 39\n\
                      garbage\n";
        let readings = parse_nvidia_smi(output);
        assert_eq!(
            readings["0000:01:00.0"],
            NvidiaReading {
                name: Some("NVIDIA GeForce RTX 4090".into()),
                usage: Some(12),
                vram_used_mib: Some(1024),
                vram_total_mib: Some(24564),
                temp_c: Some(41),
            }
        );
        assert_eq!(
            readings["0000:02:00.0"],
            NvidiaReading {
                name: None,
                usage: None,
                vram_used_mib: None,
                vram_total_mib: Some(8192),
                temp_c: Some(39),
            }
        );
        assert_eq!(readings.len(), 2);
    }
}
