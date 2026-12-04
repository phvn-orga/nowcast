//! A process tree: the processes and their parents from `sysinfo`, then,
//! through a handle on each process of the tree, its creation time and CPU
//! time (`GetProcessTimes`) and its private working set
//! (`GetProcessMemoryInfo`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use nowcast_types::AnchorProcess;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
use windows_sys::Win32::Foundation::{FALSE, FILETIME};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::process::Units;
use crate::sources::Process;

/// The units of a tree's readings: times in 100 ns, as Windows counts them,
/// and memory in bytes.
pub fn units() -> Units {
    // SAFETY: no pointer; 0 on an error.
    let cpus = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    Units {
        ticks_per_second: 10_000_000,
        page_size: 1,
        cpus: u64::from(cpus.max(1)),
    }
}

/// What a handle on a process reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    /// In 100 ns since 1601-01-01 UTC: the unit of `anchor_start`.
    created: u64,
    /// Kernel and user time, in 100 ns.
    cpu: u64,
    /// The private working set, in bytes: its private pages in memory, the
    /// counterpart of Linux's anonymous resident pages.
    private: u64,
}

/// The tree of `anchor`, the anchor first; `None` when its pid is gone or
/// names another process. `processes` is the process list kept between
/// readings.
pub fn tree(processes: &RefCell<sysinfo::System>, anchor: AnchorProcess) -> Option<Vec<Process>> {
    let root = read(anchor.pid).filter(|r| r.created == anchor.start)?;
    let children = {
        let mut processes = processes.borrow_mut();
        processes.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, process) in processes.processes() {
            if let Some(parent) = process.parent() {
                children
                    .entry(parent.as_u32())
                    .or_default()
                    .push(pid.as_u32());
            }
        }
        children
    };
    Some(walk(anchor.pid, root, children, read))
}

/// `pid` and its descendants, breadth first, each read by `read`. A child
/// created before its parent is not its child: Windows keeps the pid of a
/// process's parent once the parent is gone, and a younger process may have
/// taken that pid since.
fn walk(
    pid: u32,
    root: Reading,
    mut children: HashMap<u32, Vec<u32>>,
    read: impl Fn(u32) -> Option<Reading>,
) -> Vec<Process> {
    let process = |pid, ppid, r: Reading| Process {
        pid,
        ppid,
        start: r.created,
        own: r.cpu,
        // Windows keeps no time of the children a process waited for.
        reaped: 0,
        anon_pages: r.private,
    };
    let mut tree = vec![process(pid, 0, root)];
    let mut i = 0;
    while let Some(&parent) = tree.get(i) {
        for child in children.remove(&parent.pid).unwrap_or_default() {
            if let Some(r) = read(child).filter(|r| r.created >= parent.start) {
                tree.push(process(child, parent.pid, r));
            }
        }
        i += 1;
    }
    tree
}

/// Reads the process that has `pid` now; `None` once it is gone, or when it
/// cannot be opened.
fn read(pid: u32) -> Option<Reading> {
    // SAFETY: no pointer; a null result is checked below.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: `raw` is a handle just opened, which nothing else owns.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: the handle is open with the right to query; the four places
    // are valid.
    if unsafe { GetProcessTimes(handle.as_raw_handle(), created, exited, kernel, user) } == FALSE {
        return None;
    }
    let ticks = |t: &FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // A process that exited stays open while a handle holds it, as the
    // service holds an anchor: it is gone all the same.
    if ticks(&times[1]) != 0 {
        return None;
    }
    let mut memory = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: `memory` is as large as its `cb` says.
    let private = unsafe {
        GetProcessMemoryInfo(
            handle.as_raw_handle(),
            (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
            memory.cb,
        )
    } != FALSE;
    Some(Reading {
        created: ticks(&times[0]),
        cpu: ticks(&times[2]) + ticks(&times[3]),
        private: if private {
            memory.PrivateWorkingSetSize as u64
        } else {
            0
        },
    })
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::process::Tracker;
    use crate::sources::Sources;
    use crate::sys::System;

    fn reading(created: u64) -> Reading {
        Reading {
            created,
            cpu: created * 10,
            private: 4096,
        }
    }

    #[test]
    fn the_tree_holds_the_descendants_and_no_older_process() {
        // 10 started 11, which started 12; 13 is older than 10: it names as
        // parent an earlier process that had pid 10.
        let created = HashMap::from([(11, 200), (12, 300), (13, 50), (20, 400)]);
        let children = HashMap::from([(10, vec![11, 13]), (11, vec![12]), (1, vec![10, 20])]);
        let tree = walk(10, reading(100), children, |pid| {
            created.get(&pid).copied().map(reading)
        });
        let pids: Vec<(u32, u32)> = tree.iter().map(|p| (p.pid, p.ppid)).collect();
        assert_eq!(pids, [(10, 0), (11, 10), (12, 11)]);
        assert_eq!(tree[2].start, 300);
        assert_eq!(tree[2].own, 3000);
        assert_eq!(tree[2].anon_pages, 4096);
    }

    #[test]
    fn a_child_gone_before_its_reading_is_left_out() {
        let children = HashMap::from([(10, vec![11])]);
        let tree = walk(10, reading(100), children, |_| None);
        assert_eq!(tree.len(), 1);
    }

    fn me() -> AnchorProcess {
        let pid = std::process::id();
        AnchorProcess {
            pid,
            start: read(pid).unwrap().created,
        }
    }

    #[test]
    fn this_process_and_its_child_read_for_real() {
        let mut child = Command::new("cmd")
            .args(["/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let system = System::open().unwrap();
        let mut tracker = Tracker::new(system.clone(), me(), system.units());
        let t0 = Instant::now();
        assert_eq!(tracker.read(t0), None);
        let detail = tracker.read(t0 + Duration::from_millis(200)).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        println!("{detail}");
        crate::sys::assert_follows("schemas/process-v1.json", &detail);
        assert!(detail["processes"].as_u64().unwrap() >= 2, "{detail}");
        assert!(detail["memory"]["anon_mib"].as_u64().unwrap() >= 1);
        let usage = detail["cpu"]["usage"].as_f64().unwrap();
        let one_core = detail["cpu"]["usage_one_core"].as_f64().unwrap();
        assert!(usage <= one_core);
    }

    #[test]
    fn a_pid_naming_another_process_gives_nothing() {
        let system = System::open().unwrap();
        let other = AnchorProcess {
            start: me().start + 1,
            ..me()
        };
        assert_eq!(system.tree(other), None);
        assert!(system.tree(me()).is_some());
    }

    #[test]
    fn a_process_that_exited_reads_as_gone_while_a_handle_holds_it() {
        let mut child = Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        // `child` keeps its handle open until it is dropped.
        child.wait().unwrap();
        assert_eq!(read(child.id()), None);
    }

    #[test]
    fn the_units_count_the_online_cores() {
        let units = units();
        assert!(units.cpus >= 1);
        assert_eq!(units.ticks_per_second, 10_000_000);
    }
}
