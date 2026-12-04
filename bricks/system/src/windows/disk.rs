//! Physical disks, from the `PhysicalDisk` performance counters, and the
//! filesystems, from `sysinfo`.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::ptr;

use sysinfo::DiskRefreshKind;
use windows_sys::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetRawCounterArrayW, PdhOpenQueryW,
};

use crate::sources::{Disk, DiskCounters, Filesystem};

const MIB: u64 = 1024 * 1024;

/// The counters, named in English: their names are translated in a Windows
/// that is not in English, where the translated name is the only one
/// `PdhAddCounter` finds.
const READ: &str = r"\PhysicalDisk(*)\Disk Read Bytes/sec";
const WRITE: &str = r"\PhysicalDisk(*)\Disk Write Bytes/sec";
const IDLE: &str = r"\PhysicalDisk(*)\% Idle Time";

/// The instance that sums the others.
const TOTAL: &str = "_Total";

/// What a sector is to [`DiskCounters`].
const SECTOR: u64 = 512;

/// 100 ns intervals in a millisecond.
const PER_MS: u64 = 10_000;

/// A query on the disks' counters, read raw: bytes read and written since
/// the system started, and the idle time with its timestamp.
pub struct Counters {
    query: PDH_HQUERY,
    read: PDH_HCOUNTER,
    write: PDH_HCOUNTER,
    idle: PDH_HCOUNTER,
}

impl Counters {
    /// The query, `None` when the counters cannot be opened.
    pub fn open() -> Option<Self> {
        let mut query = ptr::null_mut();
        // SAFETY: `query` is a valid place for the handle.
        if unsafe { PdhOpenQueryW(ptr::null(), 0, &mut query) } != 0 {
            return None;
        }
        // Built first so that dropping it closes the query on an error.
        let mut counters = Self {
            query,
            read: ptr::null_mut(),
            write: ptr::null_mut(),
            idle: ptr::null_mut(),
        };
        counters.read = counters.add(READ)?;
        counters.write = counters.add(WRITE)?;
        counters.idle = counters.add(IDLE)?;
        Some(counters)
    }

    fn add(&self, path: &str) -> Option<PDH_HCOUNTER> {
        let path: Vec<u16> = path.encode_utf16().chain(iter::once(0)).collect();
        let mut counter = ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and `counter` a valid place.
        let status = unsafe { PdhAddEnglishCounterW(self.query, path.as_ptr(), 0, &mut counter) };
        (status == 0).then_some(counter)
    }

    /// The physical disks, by name: `0 C:`, the disk's number and the
    /// letters of its volumes, as the counters name it.
    pub fn disks(&self) -> Vec<Disk> {
        // SAFETY: the query is open.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return Vec::new();
        }
        disks(&raw(self.read), &raw(self.write), &raw(self.idle))
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: the query is open, and closing it frees its counters.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// The raw values of each instance of `counter`: its first and second
/// values.
fn raw(counter: PDH_HCOUNTER) -> HashMap<String, (i64, i64)> {
    let mut size = 0;
    let mut count = 0;
    // SAFETY: a null buffer asks for the size the items need.
    let status = unsafe { PdhGetRawCounterArrayW(counter, &mut size, &mut count, ptr::null_mut()) };
    if status != PDH_MORE_DATA {
        return HashMap::new();
    }
    // `u64`s, for the items' alignment; their names follow them.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    let items = buffer.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
    // SAFETY: `buffer` holds at least `size` bytes, aligned for the items.
    if unsafe { PdhGetRawCounterArrayW(counter, &mut size, &mut count, items) } != 0 {
        return HashMap::new();
    }
    // SAFETY: the call wrote `count` items at the start of `buffer`.
    let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
    items
        .iter()
        .filter(|item| {
            matches!(
                item.RawValue.CStatus,
                PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA
            )
        })
        .filter_map(|item| {
            // SAFETY: the name is a NUL-terminated string inside `buffer`.
            let name = unsafe { wide(item.szName) }?;
            Some((name, (item.RawValue.FirstValue, item.RawValue.SecondValue)))
        })
        .collect()
}

/// The NUL-terminated UTF-16 string at `text`.
///
/// # Safety
///
/// `text` is null or points to a NUL-terminated string.
unsafe fn wide(text: *const u16) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let mut len = 0;
    // SAFETY: the string ends with a NUL, within its allocation.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the `len` units before the NUL are the string.
    String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) }).ok()
}

/// The disks from their raw values by instance: the bytes read, the bytes
/// written, and the idle time with its timestamp, both in 100 ns. The time
/// a disk was not idle is the time it had an operation in flight.
fn disks(
    read: &HashMap<String, (i64, i64)>,
    write: &HashMap<String, (i64, i64)>,
    idle: &HashMap<String, (i64, i64)>,
) -> Vec<Disk> {
    let count = |value: i64| u64::try_from(value).unwrap_or(0);
    let mut disks: Vec<Disk> = read
        .iter()
        .filter(|(name, _)| *name != TOTAL)
        .filter_map(|(name, &(read, _))| {
            let &(written, _) = write.get(name)?;
            let &(idle, stamp) = idle.get(name)?;
            Some(Disk {
                name: name.clone(),
                counters: DiskCounters {
                    read_sectors: count(read) / SECTOR,
                    write_sectors: count(written) / SECTOR,
                    io_ticks: count(stamp).saturating_sub(count(idle)) / PER_MS,
                },
                device: None,
            })
        })
        .collect();
    disks.sort_by(|a, b| a.name.cmp(&b.name));
    disks
}

/// The fixed and removable volumes, each at its mount point once, with
/// their space.
pub fn filesystems() -> Vec<Filesystem> {
    let Ok(volumes) = sysinfo::Disks::new_with_refreshed_list_specifics(
        DiskRefreshKind::nothing().with_storage(),
    ) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut filesystems: Vec<Filesystem> = volumes
        .iter()
        .filter_map(|volume| {
            let mount = volume.mount_point().to_string_lossy().into_owned();
            seen.insert(mount.clone()).then(|| Filesystem {
                mount,
                total_mib: volume.total_space() / MIB,
                available_mib: volume.available_space() / MIB,
            })
        })
        .collect();
    filesystems.sort_by(|a, b| a.mount.cmp(&b.mount));
    filesystems
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    fn values(entries: &[(&str, i64, i64)]) -> HashMap<String, (i64, i64)> {
        entries
            .iter()
            .map(|&(name, first, second)| (name.to_owned(), (first, second)))
            .collect()
    }

    #[test]
    fn disks_come_from_the_raw_counters_without_the_total() {
        let read = values(&[("1 D:", 5120, 0), ("0 C:", 1024, 0), ("_Total", 6144, 0)]);
        let write = values(&[("0 C:", 2048, 0), ("1 D:", 0, 0), ("_Total", 2048, 0)]);
        // Idle 3 s out of 5 s since the start: 2 s busy.
        let idle = values(&[
            ("0 C:", 30_000_000, 50_000_000),
            ("1 D:", 50_000_000, 50_000_000),
        ]);
        let disks = disks(&read, &write, &idle);
        let names: Vec<&str> = disks.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["0 C:", "1 D:"]);
        assert_eq!(
            disks[0].counters,
            DiskCounters {
                read_sectors: 2,
                write_sectors: 4,
                io_ticks: 2000,
            }
        );
        assert_eq!(disks[1].counters.io_ticks, 0);
    }

    #[test]
    fn a_disk_missing_from_a_counter_is_left_out() {
        let read = values(&[("0 C:", 0, 0)]);
        assert!(disks(&read, &values(&[]), &values(&[("0 C:", 0, 0)])).is_empty());
    }

    #[test]
    fn the_counters_read_on_this_machine() {
        let counters = Counters::open().expect("the PhysicalDisk counters open");
        let before = counters.disks();
        assert!(!before.is_empty(), "a physical disk");
        let at = Instant::now();
        thread::sleep(Duration::from_millis(500));
        let after = counters.disks();
        let elapsed = at.elapsed();
        for disk in &after {
            let Some(old) = before.iter().find(|d| d.name == disk.name) else {
                continue;
            };
            let busy_ms = disk.counters.io_ticks.saturating_sub(old.counters.io_ticks);
            let read = disk.counters.read_sectors - old.counters.read_sectors;
            let written = disk.counters.write_sectors - old.counters.write_sectors;
            println!(
                "{}: {busy_ms} ms busy in {elapsed:?}, {read} and {written} sectors",
                disk.name
            );
            assert!(busy_ms as u128 <= elapsed.as_millis() + 50, "{disk:?}");
        }
    }

    #[test]
    fn the_filesystems_hold_the_system_drive() {
        let filesystems = filesystems();
        let system = std::env::var("SystemDrive").unwrap() + "\\";
        let drive = filesystems
            .iter()
            .find(|f| f.mount.eq_ignore_ascii_case(&system))
            .unwrap_or_else(|| panic!("{system} in {filesystems:?}"));
        assert!(drive.total_mib > 0);
        assert!(drive.available_mib <= drive.total_mib);
        println!("{filesystems:?}");
    }
}
