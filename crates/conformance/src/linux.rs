//! The running process as Linux identifies it.

use nowcast_types::AnchorProcess;

/// This process, as the anchor of the harness's subscriptions: a live process
/// a brick can measure, its start read from `/proc` in clock ticks since boot.
pub(crate) fn this_process() -> AnchorProcess {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("/proc/self/stat");
    let fields: Vec<&str> = stat[stat.rfind(')').expect("a stat line") + 2..]
        .split_ascii_whitespace()
        .collect();
    AnchorProcess {
        pid: std::process::id(),
        // Field 22, the third after the name being field 3.
        start: fields[19].parse().expect("a start time"),
    }
}
