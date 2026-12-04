//! Physical network interfaces, from the IP Helper API (`GetIfTable2`):
//! their state and counters.

use std::ptr;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_IEEE80211, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows_sys::Win32::NetworkManagement::Ndis::{
    IF_OPER_STATUS, IfOperStatusDormant, IfOperStatusDown, IfOperStatusLowerLayerDown,
    IfOperStatusNotPresent, IfOperStatusTesting, IfOperStatusUp,
};

use crate::sources::{Interface, InterfaceCounters};

/// The flag of an interface backed by hardware.
const HARDWARE: u8 = 1 << 0;
/// The flag of a filter driver's view of an interface.
const FILTER: u8 = 1 << 1;

/// The physical interfaces: those backed by hardware, without the filter
/// drivers' views of them. That leaves out the loopback, the tunnels, the
/// virtual adapters and the WAN miniports.
pub fn interfaces() -> Vec<Interface> {
    let mut table: *mut MIB_IF_TABLE2 = ptr::null_mut();
    // SAFETY: `table` is a valid place for the table's address.
    if unsafe { GetIfTable2(&mut table) } != ERROR_SUCCESS {
        return Vec::new();
    }
    // SAFETY: the call succeeded: `table` holds `NumEntries` rows, until it
    // is freed below.
    let rows = unsafe {
        std::slice::from_raw_parts(
            ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    let mut interfaces: Vec<Interface> = rows
        .iter()
        .filter(|row| physical(row.InterfaceAndOperStatusFlags._bitfield))
        .map(interface)
        .collect();
    // SAFETY: the table came from `GetIfTable2`, and `rows` is not used past
    // this point.
    unsafe { FreeMibTable(table.cast()) };
    interfaces.sort_by(|a, b| a.name.cmp(&b.name));
    interfaces
}

fn physical(flags: u8) -> bool {
    flags & HARDWARE != 0 && flags & FILTER == 0
}

fn interface(row: &MIB_IF_ROW2) -> Interface {
    let len = row
        .Alias
        .iter()
        .position(|&u| u == 0)
        .unwrap_or(row.Alias.len());
    Interface {
        name: String::from_utf16_lossy(&row.Alias[..len]),
        wifi: row.Type == IF_TYPE_IEEE80211,
        link: link(row.OperStatus).into(),
        index: Some(row.InterfaceIndex),
        counters: Some(InterfaceCounters {
            rx_bytes: row.InOctets,
            tx_bytes: row.OutOctets,
            errors: row.InErrors + row.OutErrors,
            dropped: row.InDiscards + row.OutDiscards,
        }),
    }
}

/// The states by the names Linux gives them: both follow RFC 2863.
const LINKS: [(IF_OPER_STATUS, &str); 6] = [
    (IfOperStatusUp, "up"),
    (IfOperStatusDown, "down"),
    (IfOperStatusTesting, "testing"),
    (IfOperStatusDormant, "dormant"),
    (IfOperStatusNotPresent, "notpresent"),
    (IfOperStatusLowerLayerDown, "lowerlayerdown"),
];

/// The interface's state, by the name Linux gives it.
fn link(status: IF_OPER_STATUS) -> &'static str {
    LINKS
        .iter()
        .find(|(s, _)| *s == status)
        .map_or("unknown", |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hardware_interfaces_are_physical() {
        assert!(physical(HARDWARE));
        assert!(physical(HARDWARE | 1 << 2));
        assert!(!physical(HARDWARE | FILTER));
        assert!(!physical(FILTER));
        assert!(!physical(0));
    }

    #[test]
    fn states_take_linux_s_names() {
        assert_eq!(link(IfOperStatusUp), "up");
        assert_eq!(link(IfOperStatusLowerLayerDown), "lowerlayerdown");
        assert_eq!(link(IfOperStatusNotPresent), "notpresent");
        assert_eq!(link(42), "unknown");
    }

    #[test]
    fn the_interfaces_read_on_this_machine() {
        let interfaces = interfaces();
        for interface in &interfaces {
            println!("{interface:?}");
            assert!(!interface.name.is_empty());
        }
        let mut names: Vec<&str> = interfaces.iter().map(|i| i.name.as_str()).collect();
        names.dedup();
        assert_eq!(names.len(), interfaces.len(), "each interface once");
    }
}
