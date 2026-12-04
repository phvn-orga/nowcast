//! ICMP probes, through an unprivileged ICMP socket (`SOCK_DGRAM`,
//! `IPPROTO_ICMP`), which `net.ipv4.ping_group_range` permits; systemd opens
//! it to every group.

use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

use crate::sources::Ping;

/// How long a ping waits for its reply.
pub const TIMEOUT: Duration = Duration::from_secs(1);

/// The gateway of the IPv4 default route, from `/proc/net/route`.
pub fn gateway(route: &str) -> Option<Ipv4Addr> {
    // RTF_UP | RTF_GATEWAY.
    const FLAGS: u32 = 0x1 | 0x2;
    route.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (destination, gateway, flags) = (fields.get(1)?, fields.get(2)?, fields.get(3)?);
        let flags = u32::from_str_radix(flags, 16).ok()?;
        if *destination != "00000000" || flags & FLAGS != FLAGS {
            return None;
        }
        let gateway = u32::from_str_radix(gateway, 16).ok()?;
        // The kernel writes the address in its own byte order.
        Some(Ipv4Addr::from(gateway.to_ne_bytes()))
    })
}

/// One ping to `target`, blocking for up to [`TIMEOUT`].
pub fn ping(target: Ipv4Addr, seq: u16) -> Ping {
    let socket = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4)) {
        Ok(socket) => socket,
        Err(e) if matches!(e.raw_os_error(), Some(libc::EACCES | libc::EPERM)) => {
            return Ping::NotPermitted;
        }
        Err(_) => return Ping::Lost,
    };
    match exchange(&socket, target, seq) {
        Ok(Some(rtt)) => Ping::Answered(rtt),
        Ok(None) | Err(_) => Ping::Lost,
    }
}

/// Sends an echo request and waits for its reply. The kernel fills in the
/// identifier and the checksum, and hands this socket only its own replies.
fn exchange(socket: &Socket, target: Ipv4Addr, seq: u16) -> io::Result<Option<Duration>> {
    let deadline = Instant::now() + TIMEOUT;
    let [hi, lo] = seq.to_be_bytes();
    let request = [8, 0, 0, 0, 0, 0, hi, lo];
    let sent = Instant::now();
    socket.send_to(&request, &SocketAddrV4::new(target, 0).into())?;
    let mut reply = [0u8; 64];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        socket.set_read_timeout(Some(left))?;
        let n = match (&*socket).read(&mut reply) {
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        // An echo reply to this request.
        if n >= 8 && reply[0] == 0 && reply[6..8] == [hi, lo] {
            return Ok(Some(sent.elapsed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gateway_is_the_default_route_s() {
        let route = "\
Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0
wlp99s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0
";
        assert_eq!(gateway(route), Some(Ipv4Addr::new(192, 168, 1, 1)));
        let no_default = "Iface\tDestination\tGateway\tFlags\n\
                          docker0\t000011AC\t00000000\t0001\n";
        assert_eq!(gateway(no_default), None);
    }
}
