//! How much each internet connection has carried, asked to the kernel the way `ss -ti` does.
//!
//! No permissions are needed. Only TCP keeps this count: what goes over UDP (part of the video of a
//! browser, some games) is missing from the processes, but not from the total of the interface.

use std::collections::HashMap;
use std::mem::size_of;

const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const NLM_F_REQUEST_DUMP: u16 = 0x301;
const INET_DIAG_INFO: u16 = 2;
/// `struct inet_diag_msg`: address, ports, counters, owner and, at the end, the inode.
const MSG_LEN: usize = 72;
/// Offsets in `struct tcp_info`, fixed since Linux 4.1.
const BYTES_ACKED: usize = 120;
const BYTES_RECEIVED: usize = 128;

/// Bytes sent and received so far by every TCP connection with another machine, by socket inode.
pub fn tcp_traffic() -> HashMap<u64, u64> {
    let mut traffic = HashMap::new();
    for family in [libc::AF_INET as u8, libc::AF_INET6 as u8] {
        dump(family, &mut traffic);
    }
    traffic
}

struct Socket(i32);

impl Drop for Socket {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

fn dump(family: u8, traffic: &mut HashMap<u64, u64>) -> Option<()> {
    let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_SOCK_DIAG) };
    if fd < 0 {
        return None;
    }
    let socket = Socket(fd);
    // The answer is immediate; this only guards against waiting forever
    let limit = libc::timeval { tv_sec: 0, tv_usec: 300_000 };
    unsafe {
        libc::setsockopt(
            socket.0,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&raw const limit).cast(),
            size_of::<libc::timeval>() as u32,
        );
    }

    // nlmsghdr (16 bytes) + inet_diag_req_v2 (56 bytes)
    let mut ask = [0u8; 72];
    ask[0..4].copy_from_slice(&72u32.to_ne_bytes());
    ask[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    ask[6..8].copy_from_slice(&NLM_F_REQUEST_DUMP.to_ne_bytes());
    ask[16] = family;
    ask[17] = libc::IPPROTO_TCP as u8;
    ask[18] = 1 << (INET_DIAG_INFO - 1);
    ask[20..24].copy_from_slice(&u32::MAX.to_ne_bytes());
    if unsafe { libc::send(socket.0, ask.as_ptr().cast(), ask.len(), 0) } < 0 {
        return None;
    }

    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = unsafe { libc::recv(socket.0, buffer.as_mut_ptr().cast(), buffer.len(), 0) };
        let mut rest = buffer.get(..usize::try_from(n).ok()?)?;
        if rest.is_empty() {
            return None;
        }
        while rest.len() >= 16 {
            let len = u32_at(rest, 0)? as usize;
            let kind = u16_at(rest, 4)?;
            if kind == NLMSG_DONE {
                return Some(());
            }
            if kind == NLMSG_ERROR || len < 16 {
                return None;
            }
            if let Some((inode, bytes)) = rest.get(16..len).and_then(parse_connection) {
                traffic.insert(inode, bytes);
            }
            rest = rest.get(align(len)..).unwrap_or(&[]);
        }
    }
}

/// Inode and bytes of a connection; `None` for the ones that never leave this computer.
fn parse_connection(msg: &[u8]) -> Option<(u64, u64)> {
    let peer = msg.get(24..40)?;
    let local = match msg[0] as i32 {
        libc::AF_INET => peer[0] == 127 || peer[..4] == [0; 4],
        _ => peer[..12] == [0; 12] && (peer[12] == 0) || peer[..13] == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 127],
    };
    let inode = u32_at(msg, 68)? as u64;
    if local || inode == 0 {
        return None;
    }
    let mut attributes = msg.get(MSG_LEN..)?;
    while attributes.len() >= 4 {
        let len = u16_at(attributes, 0)? as usize;
        if len < 4 {
            return None;
        }
        if u16_at(attributes, 2)? == INET_DIAG_INFO {
            let info = attributes.get(4..len)?;
            return Some((inode, u64_at(info, BYTES_ACKED)? + u64_at(info, BYTES_RECEIVED)?));
        }
        attributes = attributes.get(align(len)..)?;
    }
    None
}

fn align(len: usize) -> usize {
    (len + 3) & !3
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_ne_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(family: i32, peer: [u8; 16]) -> Vec<u8> {
        let mut msg = vec![0u8; MSG_LEN + 4 + 136];
        msg[0] = family as u8;
        msg[24..40].copy_from_slice(&peer);
        msg[68..72].copy_from_slice(&77u32.to_ne_bytes());
        msg[72..74].copy_from_slice(&140u16.to_ne_bytes());
        msg[74..76].copy_from_slice(&INET_DIAG_INFO.to_ne_bytes());
        msg[76 + BYTES_ACKED..][..8].copy_from_slice(&1000u64.to_ne_bytes());
        msg[76 + BYTES_RECEIVED..][..8].copy_from_slice(&500u64.to_ne_bytes());
        msg
    }

    #[test]
    fn only_connections_with_other_machines() {
        let v4 = |ip: [u8; 4]| {
            let mut peer = [0; 16];
            peer[..4].copy_from_slice(&ip);
            parse_connection(&connection(libc::AF_INET, peer))
        };
        assert_eq!(v4([1, 1, 1, 1]), Some((77, 1500)));
        assert_eq!(v4([127, 0, 0, 1]), None);
        assert_eq!(v4([0, 0, 0, 0]), None);

        let v6 = |peer| parse_connection(&connection(libc::AF_INET6, peer));
        assert_eq!(v6([0x26, 6, 0x47, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]), Some((77, 1500)));
        assert_eq!(v6([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]), None);
        assert_eq!(v6([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 127, 0, 0, 1]), None);
        assert_eq!(v6([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 8, 8, 8, 8]), Some((77, 1500)));
        assert!(parse_connection(&[2; 30]).is_none());
    }
}
