//! Windows' socket tables (what netstat shows): is a UDP port bound, and where a TCP port listens. A bind test cannot
//! tell on Windows: CS2's server allows address reuse, so a second bind of its port succeeds even exclusively (fresh
//! Windows 11 VM, 2026-12-22). And CS2 opens its RCON port on the PC's network address, not on 127.0.0.1.

use std::net::Ipv4Addr;

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedUdpTable(table: *mut u32, size: *mut u32, order: i32, af: u32, class: u32, reserved: u32) -> u32;
    fn GetExtendedTcpTable(table: *mut u32, size: *mut u32, order: i32, af: u32, class: u32, reserved: u32) -> u32;
}

const AF_INET: u32 = 2;
const UDP_TABLE_OWNER_PID: u32 = 1;
const TCP_TABLE_OWNER_PID_LISTENER: u32 = 3;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// The IPv4 table's rows, each `width` words: UDP (address, port, pid), TCP (state, address, port, remote address,
/// remote port, pid).
fn rows(tcp: bool) -> Vec<Vec<u32>> {
    let (class, width) = if tcp { (TCP_TABLE_OWNER_PID_LISTENER, 6) } else { (UDP_TABLE_OWNER_PID, 3) };
    let get = |buf: *mut u32, size: *mut u32| unsafe {
        // SAFETY: `buf` holds `*size` bytes (or is null with size 0, to ask for the size).
        if tcp { GetExtendedTcpTable(buf, size, 0, AF_INET, class, 0) } else { GetExtendedUdpTable(buf, size, 0, AF_INET, class, 0) }
    };
    let mut size = 0u32;
    let mut buf: Vec<u32> = Vec::new();
    for _ in 0..4 {
        let r = get(if buf.is_empty() { std::ptr::null_mut() } else { buf.as_mut_ptr() }, &mut size);
        if r == ERROR_INSUFFICIENT_BUFFER || (r == 0 && buf.is_empty() && size > 0) {
            buf = vec![0; (size as usize).div_ceil(4) + width];
            size = (buf.len() * 4) as u32;
            continue;
        }
        if r != 0 || buf.is_empty() {
            return Vec::new();
        }
        let n = (buf[0] as usize).min((buf.len() - 1) / width);
        return buf[1..1 + n * width].chunks(width).map(<[u32]>::to_vec).collect();
    }
    Vec::new()
}

fn port_of(word: u32) -> u16 {
    u16::from_be((word & 0xffff) as u16)
}

/// Is UDP `port` bound by any program?
pub fn udp_bound(port: u16) -> bool {
    rows(false).iter().any(|r| port_of(r[1]) == port)
}

/// Where a program listens on TCP `port`: its address (127.0.0.1 for "every address").
pub fn tcp_listener(port: u16) -> Option<Ipv4Addr> {
    rows(true).iter().find(|r| port_of(r[2]) == port).map(|r| {
        let a = Ipv4Addr::from(r[1].to_ne_bytes());
        if a.is_unspecified() { Ipv4Addr::LOCALHOST } else { a }
    })
}
