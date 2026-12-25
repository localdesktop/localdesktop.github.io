//! The netlink socket that tells about the network. Android lets no app bind one, and a network of
//! its own is only played, so the socket is a Unix one that talks to itself: every request becomes
//! its answer on the way.

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::fs::read_link;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::ffi::OsStrExt;
use std::sync::OnceLock;

use crate::arch::nr;
use crate::errno::{Errno, Result};
use crate::mem;
use crate::syscall::Syscall;
use crate::tracee::Tracee;

const NETLINK_ROUTE: u64 = 0;
const SOCK_TYPE_MASK: u64 = 0xf;
/// What is in the address after the family. Taken for one of netlink, it is from number 0, which is
/// the kernel.
const NAME: &[u8] = b"\0p\0\0\0\0proot-route-";
/// `sizeof(struct sockaddr_nl)`.
const ADDRESS: usize = 12;

const ERROR: u16 = 2;
const DONE: u16 = 3;
const NEW_LINK: u16 = 16;
const GET_LINK: u16 = 18;
const NEW_ADDRESS: u16 = 20;
const GET_ADDRESS: u16 = 22;
const MULTI: u16 = 2;
/// Programs read a page at once, and an answer that doesn't fit is an error for them.
const LONGEST: usize = 4000;

#[derive(Default)]
struct Interface {
    name: Vec<u8>,
    flags: u32,
    addresses: Vec<(IpAddr, u8)>,
}

/// Whether we can't have a real one either.
fn is_hidden() -> bool {
    static HIDDEN: OnceLock<bool> = OnceLock::new();
    *HIDDEN.get_or_init(|| {
        let address = [libc::AF_NETLINK as u16, 0, 0, 0, 0, 0];
        // SAFETY: a socket of our own, and an address of that size.
        unsafe {
            let kind = libc::SOCK_RAW | libc::SOCK_CLOEXEC;
            let socket = libc::socket(libc::AF_NETLINK, kind, NETLINK_ROUTE as i32);
            let failed = libc::bind(socket, address.as_ptr().cast(), ADDRESS as u32) != 0;
            libc::close(socket);
            failed
        }
    })
}

pub fn enter(t: &Tracee, sc: &mut Syscall, offline: bool) -> Result<()> {
    if !matches!(sc.nr, nr::SOCKET | nr::BIND | nr::SENDTO) || !offline && !is_hidden() {
        return Ok(());
    }
    if sc.nr == nr::SOCKET {
        if sc.args[0] == libc::AF_NETLINK as u64 && sc.args[2] == NETLINK_ROUTE {
            sc.set_arg(0, libc::AF_UNIX as u64);
            sc.set_arg(1, sc.args[1] & !SOCK_TYPE_MASK | libc::SOCK_DGRAM as u64);
        }
        return Ok(());
    }
    let at = if sc.nr == nr::BIND { 1 } else { 4 };
    if sc.args[at] == 0 || mem::read_pod::<u16>(t.pid, sc.args[at])? != libc::AF_NETLINK as u16 {
        return Ok(());
    }
    // The same for all copies of the socket, and for no other one.
    let own = read_link(format!("/proc/{}/fd/{}", t.pid, sc.args[0] as i32)).unwrap_or_default();
    let family = (libc::AF_UNIX as u16).to_ne_bytes();
    let address = [&family, NAME, own.as_os_str().as_bytes()].concat();
    let pushed = sc.push(t.pid, &address)?;
    sc.set_arg(at, pushed);
    sc.set_arg(at + 1, address.len() as u64);
    // Nothing tells of changes, so programs that ask for them get Android's no, and do without.
    // Groups 1 and 2 may be those of udev, whose socket looks the same here.
    if sc.nr == nr::BIND && !offline && mem::read_pod::<u32>(t.pid, sc.args[1] + 8)? & !3 != 0 {
        return Err(Errno::EACCES);
    }
    if sc.nr == nr::SENDTO && sc.args[2] >= 16 {
        let request: [u32; 4] = mem::read_pod(t.pid, sc.args[1])?;
        // It may end after its header.
        let family = mem::read_pod(t.pid, sc.args[1] + 16).unwrap_or(0);
        let answer = answer(request, family, offline);
        let pushed = sc.push(t.pid, &answer)?;
        sc.set_arg(1, pushed);
        sc.set_arg(2, answer.len() as u64);
    }
    Ok(())
}

/// The program sent its request, however long the answer is.
pub fn exit(t: &Tracee, sc: &mut Syscall) {
    if sc.nr == nr::SENDTO && sc.arg(2) != sc.args[2] && t.regs.ret() >= 0 {
        sc.result = Some(sc.args[2] as i64);
    }
}

/// What a program sees of the address of such a socket.
pub fn address(shown: &[u8]) -> Option<[u8; ADDRESS]> {
    let (family, name) = shown.split_at_checked(2)?;
    let is_ours = family == (libc::AF_UNIX as u16).to_ne_bytes()
        && name.len() >= ADDRESS - 2
        && name[..ADDRESS - 2] == NAME[..ADDRESS - 2];
    let mut out = [0; ADDRESS];
    out[..2].copy_from_slice(&(libc::AF_NETLINK as u16).to_ne_bytes());
    is_ours.then_some(out)
}

fn answer([_, kind, ids @ ..]: [u32; 4], family: u8, offline: bool) -> Vec<u8> {
    let kind = kind as u16;
    let mut out = Vec::new();
    if !matches!(kind, GET_LINK | GET_ADDRESS) {
        // A network of its own is up already. Nobody may change the other one.
        let error = if offline { 0 } else { -libc::EPERM };
        let body = [error.to_ne_bytes().as_slice(), &[0; 16]].concat();
        message(&mut out, ERROR, 0, ids, &body, &[]);
        return out;
    }
    for (index, it) in interfaces(offline) {
        let mut name = it.name.clone();
        name.push(0);
        if kind == GET_LINK && out.len() < LONGEST - 100 {
            let is_loopback = it.flags & libc::IFF_LOOPBACK as u32 != 0;
            let hardware: u16 = if is_loopback { 772 } else { 1 };
            let mut body = vec![0, 0];
            body.extend(hardware.to_ne_bytes());
            body.extend([index, it.flags, 0].map(u32::to_ne_bytes).concat());
            // Android keeps the real hardware address to itself.
            let attributes: &[(u16, &[u8])] = &[(3, &name), (1, &[0; 6])];
            message(&mut out, NEW_LINK, MULTI, ids, &body, attributes);
        }
        for (ip, prefix) in it.addresses.iter().filter(|_| kind == GET_ADDRESS) {
            let (own, bytes) = match ip {
                IpAddr::V4(ip) => (libc::AF_INET as u8, ip.octets().to_vec()),
                IpAddr::V6(ip) => (libc::AF_INET6 as u8, ip.octets().to_vec()),
            };
            if ![0, own].contains(&family) || out.len() > LONGEST - 100 {
                continue;
            }
            let scope = match ip {
                IpAddr::V6(ip) if ip.segments()[0] & 0xffc0 == 0xfe80 => 253,
                _ if ip.is_loopback() => 254,
                _ => 0,
            };
            let mut body = vec![own, *prefix, 0, scope];
            body.extend(index.to_ne_bytes());
            let hosts = u32::MAX.checked_shr((*prefix).into()).unwrap_or(0);
            let hosts = hosts.to_be_bytes();
            let broadcast: Vec<u8> = bytes.iter().zip(hosts).map(|(a, b)| a | b).collect();
            let attributes: &[(u16, &[u8])] =
                &[(1, &bytes), (2, &bytes), (3, &name), (4, &broadcast)];
            let attributes = match ip {
                IpAddr::V6(_) => &attributes[..1],
                _ if it.flags & libc::IFF_BROADCAST as u32 == 0 => &attributes[..3],
                _ => attributes,
            };
            message(&mut out, NEW_ADDRESS, MULTI, ids, &body, attributes);
        }
    }
    message(&mut out, DONE, MULTI, ids, &[0; 4], &[]);
    out
}

/// `ids`: the numbers of the request and of its sender, who looks for them.
fn message(
    out: &mut Vec<u8>,
    kind: u16,
    flags: u16,
    ids: [u32; 2],
    body: &[u8],
    attributes: &[(u16, &[u8])],
) {
    let start = out.len();
    out.extend([0; 4]);
    out.extend([kind, flags].map(u16::to_ne_bytes).concat());
    out.extend(ids.map(u32::to_ne_bytes).concat());
    out.extend(body);
    for (kind, data) in attributes {
        out.extend(
            [4 + data.len() as u16, *kind]
                .map(u16::to_ne_bytes)
                .concat(),
        );
        out.extend(*data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let len = (out.len() - start) as u32;
    out[start..start + 4].copy_from_slice(&len.to_ne_bytes());
}

/// By their number.
fn interfaces(offline: bool) -> BTreeMap<u32, Interface> {
    if offline {
        let loopback = Interface {
            name: b"lo".to_vec(),
            flags: (libc::IFF_UP | libc::IFF_LOOPBACK | libc::IFF_RUNNING) as u32,
            addresses: vec![
                (Ipv4Addr::LOCALHOST.into(), 8),
                (Ipv6Addr::LOCALHOST.into(), 128),
            ],
        };
        return [(1, loopback)].into();
    }
    let mut all = BTreeMap::<u32, Interface>::new();
    let mut first = std::ptr::null_mut();
    // SAFETY: the list is valid until it is freed, and each address is as long as its family says.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 {
            return all;
        }
        let mut next = first;
        while let Some(it) = next.as_ref() {
            next = it.ifa_next;
            let index = libc::if_nametoindex(it.ifa_name);
            if index == 0 {
                continue;
            }
            let interface = all.entry(index).or_default();
            interface.name = CStr::from_ptr(it.ifa_name).to_bytes().to_vec();
            interface.flags = it.ifa_flags;
            if let Some(ip) = ip(it.ifa_addr) {
                let bits = |ip| match ip {
                    IpAddr::V4(ip) => u32::from(ip).count_ones(),
                    IpAddr::V6(ip) => u128::from(ip).count_ones(),
                };
                let prefix = self::ip(it.ifa_netmask).map_or(0, bits);
                interface.addresses.push((ip, prefix as u8));
            }
        }
        libc::freeifaddrs(first);
    }
    all
}

/// # Safety
/// `address` is null or valid.
unsafe fn ip(address: *const libc::sockaddr) -> Option<IpAddr> {
    match i32::from(address.as_ref()?.sa_family) {
        libc::AF_INET => {
            let it = &*address.cast::<libc::sockaddr_in>();
            Some(Ipv4Addr::from(it.sin_addr.s_addr.to_ne_bytes()).into())
        }
        libc::AF_INET6 => {
            let it = &*address.cast::<libc::sockaddr_in6>();
            Some(Ipv6Addr::from(it.sin6_addr.s6_addr).into())
        }
        _ => None,
    }
}
