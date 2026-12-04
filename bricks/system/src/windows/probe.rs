//! The gateway, from the routing table (`GetIpForwardTable2`) and the
//! interfaces' metrics (`GetIpInterfaceTable`), and ICMP probes through
//! `IcmpSendEcho2`, which needs no privilege.

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::ptr;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIpForwardTable2, GetIpInterfaceTable, ICMP_ECHO_REPLY, IP_SUCCESS,
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2, MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2,
    MIB_IPINTERFACE_ROW, MIB_IPINTERFACE_TABLE,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;

use crate::sources::Ping;

/// How long a ping waits for its reply.
const TIMEOUT: Duration = Duration::from_secs(1);

/// The gateway of the IPv4 default route Windows uses: the one with the
/// lowest metric, its interface's included.
pub fn gateway() -> Option<Ipv4Addr> {
    let mut table: *mut MIB_IPFORWARD_TABLE2 = ptr::null_mut();
    // SAFETY: `table` is a valid place for the table's address.
    if unsafe { GetIpForwardTable2(AF_INET, &mut table) } != ERROR_SUCCESS {
        return None;
    }
    // SAFETY: the call succeeded: `table` holds `NumEntries` rows, until it
    // is freed below.
    let rows = unsafe {
        std::slice::from_raw_parts(
            ptr::addr_of!((*table).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    let interfaces = interface_metrics();
    // Windows ranks a route by its metric plus its interface's: a route on
    // an interface that is not connected is not used.
    let routes: Vec<Route> = rows
        .iter()
        .filter_map(|row| {
            Some(Route {
                prefix_length: row.DestinationPrefix.PrefixLength,
                // SAFETY: an IPv4 table's next hops are IPv4 addresses, kept
                // in network order.
                next_hop: Ipv4Addr::from(
                    unsafe { row.NextHop.Ipv4.sin_addr.S_un.S_addr }.to_ne_bytes(),
                ),
                metric: row
                    .Metric
                    .saturating_add(*interfaces.get(&row.InterfaceIndex)?),
            })
        })
        .collect();
    // SAFETY: the table came from `GetIpForwardTable2`, and `rows` is not
    // used past this point.
    unsafe { FreeMibTable(table.cast()) };
    default_gateway(&routes)
}

/// The metric of each connected IPv4 interface, by index.
fn interface_metrics() -> HashMap<u32, u32> {
    let mut table: *mut MIB_IPINTERFACE_TABLE = ptr::null_mut();
    // SAFETY: `table` is a valid place for the table's address.
    if unsafe { GetIpInterfaceTable(AF_INET, &mut table) } != ERROR_SUCCESS {
        return HashMap::new();
    }
    // SAFETY: the call succeeded: `table` holds `NumEntries` rows, until it
    // is freed below.
    let rows = unsafe {
        std::slice::from_raw_parts(
            ptr::addr_of!((*table).Table).cast::<MIB_IPINTERFACE_ROW>(),
            (*table).NumEntries as usize,
        )
    };
    let metrics = rows
        .iter()
        .filter(|row| row.Connected)
        .map(|row| (row.InterfaceIndex, row.Metric))
        .collect();
    // SAFETY: the table came from `GetIpInterfaceTable`, and `rows` is not
    // used past this point.
    unsafe { FreeMibTable(table.cast()) };
    metrics
}

/// A route of the routing table.
struct Route {
    prefix_length: u8,
    next_hop: Ipv4Addr,
    metric: u32,
}

/// The next hop of the default route with the lowest metric: a default
/// route without a next hop leads to no gateway.
fn default_gateway(routes: &[Route]) -> Option<Ipv4Addr> {
    routes
        .iter()
        .filter(|r| r.prefix_length == 0 && !r.next_hop.is_unspecified())
        .min_by_key(|r| r.metric)
        .map(|r| r.next_hop)
}

/// One ping to `target`, blocking for up to [`TIMEOUT`]. Windows numbers
/// the request itself: `seq` goes in its data.
pub fn ping(target: Ipv4Addr, seq: u16) -> Ping {
    // SAFETY: no argument.
    let handle = unsafe { IcmpCreateFile() };
    if handle == INVALID_HANDLE_VALUE {
        return Ping::Lost;
    }
    let request = seq.to_be_bytes();
    // A reply, its data and room for an ICMP error and an `IO_STATUS_BLOCK`,
    // in `u64`s for the reply's alignment.
    let mut reply = [0u64; 32];
    let address = u32::from_ne_bytes(target.octets());
    let sent = Instant::now();
    // SAFETY: `request` and `reply` outlive the call, which is synchronous
    // without an event or an APC routine.
    let replies = unsafe {
        IcmpSendEcho2(
            handle,
            ptr::null_mut(),
            None,
            ptr::null(),
            address,
            request.as_ptr().cast(),
            request.len() as u16,
            ptr::null(),
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            TIMEOUT.as_millis() as u32,
        )
    };
    let rtt = sent.elapsed();
    // SAFETY: `handle` came from `IcmpCreateFile`.
    unsafe { IcmpCloseHandle(handle) };
    if replies == 0 {
        return Ping::Lost;
    }
    // SAFETY: a reply was written at the start of `reply`.
    let reply = unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() };
    if reply.Status == IP_SUCCESS && reply.Address == address {
        Ping::Answered(rtt)
    } else {
        Ping::Lost
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(prefix_length: u8, next_hop: [u8; 4], metric: u32) -> Route {
        Route {
            prefix_length,
            next_hop: Ipv4Addr::from(next_hop),
            metric,
        }
    }

    #[test]
    fn the_gateway_is_the_default_route_s_with_the_lowest_metric() {
        let routes = [
            route(24, [192, 168, 1, 254], 0),
            route(0, [0, 0, 0, 0], 0),
            route(0, [10, 0, 0, 1], 50),
            route(0, [192, 168, 1, 1], 25),
        ];
        assert_eq!(
            default_gateway(&routes),
            Some(Ipv4Addr::new(192, 168, 1, 1))
        );
        assert_eq!(default_gateway(&routes[..2]), None);
    }

    #[test]
    fn the_loopback_answers_a_ping() {
        match ping(Ipv4Addr::LOCALHOST, 1) {
            Ping::Answered(rtt) => assert!(rtt < TIMEOUT),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unrouted_address_is_lost() {
        // TEST-NET-1, reserved for documentation: nothing answers.
        assert_eq!(ping(Ipv4Addr::new(192, 0, 2, 1), 1), Ping::Lost);
    }

    #[test]
    fn the_gateway_reads_on_this_machine() {
        println!("{:?}", gateway());
    }
}
