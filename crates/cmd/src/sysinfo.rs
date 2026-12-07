//! Memory, network adapters and sockets of a Linux host, read from `/proc`, `/sys/class/net` and
//! `/etc/resolv.conf`; memory also on macOS (`sysctl`, `vm_stat`). The parsers are pure, so the
//! tests feed them text.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::Command;

use cmd_core::host::{Connection, Interface, MemoryInfo, NetworkInfo};

/// `MemTotal` and `MemAvailable` of `/proc/meminfo`.
pub fn parse_meminfo(text: &str) -> Option<MemoryInfo> {
    let field =
        |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok());
    Some(MemoryInfo {
        total_kib: field("MemTotal:")?,
        available_kib: field("MemAvailable:").or_else(|| field("MemFree:"))?,
    })
}

pub fn memory() -> Option<MemoryInfo> {
    if cfg!(target_os = "linux") {
        return parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?);
    }
    if cfg!(target_os = "macos") {
        let run = |p: &str, a: &[&str]| {
            Command::new(p).args(a).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        let total: u64 = run("sysctl", &["-n", "hw.memsize"])?.trim().parse().ok()?;
        let vm = run("vm_stat", &[])?;
        let page: u64 = vm.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
        let pages = |key: &str| -> u64 {
            vm.lines().find_map(|l| l.strip_prefix(key)?.trim().trim_end_matches('.').parse().ok()).unwrap_or(0)
        };
        let free = (pages("Pages free:") + pages("Pages inactive:") + pages("Pages speculative:")) * page;
        return Some(MemoryInfo { total_kib: total / 1024, available_kib: free / 1024 });
    }
    None
}

/// A hex address of `/proc/net/tcp`: IPv4 as one little-endian word, IPv6 as four.
fn parse_hex_addr(text: &str) -> Option<SocketAddr> {
    let (ip, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let ip = match ip.len() {
        8 => IpAddr::V4(Ipv4Addr::from(u32::from_str_radix(ip, 16).ok()?.swap_bytes())),
        32 => {
            let mut bytes = [0u8; 16];
            for w in 0..4 {
                let word = u32::from_str_radix(&ip[w * 8..w * 8 + 8], 16).ok()?.swap_bytes();
                bytes[w * 4..w * 4 + 4].copy_from_slice(&word.to_be_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(bytes))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

/// cmd.exe's name of a TCP state number of `/proc/net/tcp`.
fn tcp_state(code: &str) -> &'static str {
    match code {
        "01" => "ESTABLISHED",
        "02" => "SYN_SENT",
        "03" => "SYN_RECEIVED",
        "04" => "FIN_WAIT_1",
        "05" => "FIN_WAIT_2",
        "06" => "TIME_WAIT",
        "07" => "CLOSED",
        "08" => "CLOSE_WAIT",
        "09" => "LAST_ACK",
        "0A" => "LISTENING",
        "0B" => "CLOSING",
        _ => "UNKNOWN",
    }
}

/// The sockets of one `/proc/net/{tcp,tcp6,udp,udp6}` table; `owner` maps a socket inode to a PID.
pub fn parse_sockets(text: &str, udp: bool, owner: &dyn Fn(u64) -> Option<u32>) -> Vec<Connection> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let local = parse_hex_addr(f.get(1)?)?;
            let remote = parse_hex_addr(f.get(2)?)?;
            let inode: u64 = f.get(9)?.parse().ok()?;
            Some(Connection {
                udp,
                local,
                remote: (!udp && remote.port() != 0).then_some(remote),
                state: if udp { String::new() } else { tcp_state(f.get(3)?).into() },
                pid: owner(inode),
            })
        })
        .collect()
}

/// Socket inode → PID, from the `socket:[n]` links in `/proc/*/fd`. Only our own processes are
/// readable without privileges; the rest have no PID.
fn socket_owners() -> std::collections::HashMap<u64, u32> {
    let mut map = std::collections::HashMap::new();
    let Ok(procs) = std::fs::read_dir("/proc") else { return map };
    for p in procs.filter_map(Result::ok) {
        let Some(pid) = p.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else { continue };
        for fd in fds.filter_map(Result::ok) {
            if let Ok(target) = std::fs::read_link(fd.path()) {
                let t = target.to_string_lossy();
                if let Some(inode) = t.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']')?.parse().ok()) {
                    map.insert(inode, pid);
                }
            }
        }
    }
    map
}

pub fn connections() -> Vec<Connection> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let owners = socket_owners();
    let owner = |inode: u64| owners.get(&inode).copied();
    let mut all = Vec::new();
    for (file, udp) in [("tcp", false), ("tcp6", false), ("udp", true), ("udp6", true)] {
        if let Ok(text) = std::fs::read_to_string(format!("/proc/net/{file}")) {
            all.extend(parse_sockets(&text, udp, &owner));
        }
    }
    all
}

/// `nameserver` and `search`/`domain` lines of `/etc/resolv.conf`.
pub fn parse_resolv_conf(text: &str) -> (Vec<IpAddr>, Option<String>) {
    let mut servers = Vec::new();
    let mut domain = None;
    for line in text.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("nameserver") => {
                servers.extend(words.next().and_then(|w| w.split('%').next()?.parse::<IpAddr>().ok()))
            }
            Some("search" | "domain") if domain.is_none() => domain = words.next().map(str::to_string),
            _ => {}
        }
    }
    (servers, domain)
}

/// `/proc/net/if_inet6`: address, interface index, prefix length, scope, flags, name.
pub fn parse_if_inet6(text: &str) -> Vec<(String, Ipv6Addr, u8, u32)> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let hex = f.first()?;
            let bytes: Vec<u8> =
                (0..16).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)).collect::<Result<_, _>>().ok()?;
            let addr = Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?);
            let index = u32::from_str_radix(f.get(1)?, 16).ok()?;
            let prefix = u8::from_str_radix(f.get(2)?, 16).ok()?;
            Some((f.get(5)?.to_string(), addr, prefix, index))
        })
        .collect()
}

/// Default gateways per interface from `/proc/net/route` (destination 0).
pub fn parse_route(text: &str) -> Vec<(String, IpAddr)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if *f.get(1)? != "00000000" {
                return None;
            }
            let gw = u32::from_str_radix(f.get(2)?, 16).ok()?.swap_bytes();
            (gw != 0).then(|| (f[0].to_string(), IpAddr::V4(Ipv4Addr::from(gw))))
        })
        .collect()
}

#[cfg(unix)]
fn ipv4_addresses() -> Vec<(String, Ipv4Addr, u8)> {
    let mut out = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list`, which is walked read-only and freed once.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return out;
        }
        let mut cur = list;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let addr = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
                let prefix = if ifa.ifa_netmask.is_null() {
                    0
                } else {
                    let mask = &*(ifa.ifa_netmask as *const libc::sockaddr_in);
                    u32::from_be(mask.sin_addr.s_addr).count_ones() as u8
                };
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                out.push((name, ip, prefix));
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    out
}

#[cfg(not(unix))]
fn ipv4_addresses() -> Vec<(String, Ipv4Addr, u8)> {
    Vec::new()
}

fn host_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .unwrap_or_default()
}

pub fn network() -> Option<NetworkInfo> {
    if cfg!(windows) {
        return None;
    }
    let (dns_servers, domain) = parse_resolv_conf(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default());
    let v4 = ipv4_addresses();
    let v6 = parse_if_inet6(&std::fs::read_to_string("/proc/net/if_inet6").unwrap_or_default());
    let routes = parse_route(&std::fs::read_to_string("/proc/net/route").unwrap_or_default());
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/net")
        .map(|d| d.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    if names.is_empty() {
        names = v4.iter().map(|(n, _, _)| n.clone()).collect();
        names.dedup();
    }
    names.sort();
    let interfaces = names
        .into_iter()
        .map(|name| {
            let sys = std::path::Path::new("/sys/class/net").join(&name);
            let read = |f: &str| std::fs::read_to_string(sys.join(f)).unwrap_or_default().trim().to_string();
            let mac = {
                let parts: Vec<u8> =
                    read("address").split(':').filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
                <[u8; 6]>::try_from(parts).ok().filter(|m| m.iter().any(|b| *b != 0))
            };
            let wireless = sys.join("wireless").exists() || name.starts_with("wl");
            let description = {
                let uevent = std::fs::read_to_string(sys.join("device/uevent")).unwrap_or_default();
                uevent
                    .lines()
                    .find_map(|l| l.strip_prefix("DRIVER="))
                    .map(str::to_string)
                    .unwrap_or_else(|| name.clone())
            };
            Interface {
                description,
                mac,
                up: matches!(read("operstate").as_str(), "up" | "unknown"),
                wireless,
                loopback: name == "lo" || read("type") == "772",
                ipv4: v4.iter().filter(|(n, _, _)| *n == name).map(|(_, a, p)| (*a, *p)).collect(),
                ipv6: v6.iter().filter(|(n, _, _, _)| *n == name).map(|(_, a, p, i)| (*a, *p, *i)).collect(),
                gateways: routes.iter().filter(|(n, _)| *n == name).map(|(_, g)| *g).collect(),
                dhcp: true,
                name,
            }
        })
        .collect();
    Some(NetworkInfo { host_name: host_name(), domain, dns_servers, interfaces })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_gives_total_and_available() {
        let m = parse_meminfo("MemTotal:       16384000 kB\nMemFree:  100 kB\nMemAvailable:   8000000 kB\n").unwrap();
        assert_eq!((m.total_kib, m.available_kib), (16_384_000, 8_000_000));
    }

    #[test]
    fn proc_net_tables_read_as_connections() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
                   0: 0100007F:1388 0100007F:A028 01 00000000:00000000 00:00000000 00000000  1000        0 4242 1\n\
                   1: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 17 1\n";
        let owner = |inode| (inode == 4242).then_some(99);
        let c = parse_sockets(tcp, false, &owner);
        assert_eq!(c[0].local, "127.0.0.1:5000".parse().unwrap());
        assert_eq!(c[0].remote, Some("127.0.0.1:41000".parse().unwrap()));
        assert_eq!((c[0].state.as_str(), c[0].pid), ("ESTABLISHED", Some(99)));
        assert_eq!((c[1].state.as_str(), c[1].remote, c[1].pid), ("LISTENING", None, None));
        let tcp6 = "header\n 0: 00000000000000000000000001000000:0050 00000000000000000000000000000000:0000 0A 0:0 0:0 0 0 0 7 1\n";
        assert_eq!(parse_sockets(tcp6, false, &owner)[0].local, "[::1]:80".parse().unwrap());
    }

    #[test]
    fn resolver_routes_and_ipv6_addresses() {
        let (servers, domain) =
            parse_resolv_conf("# x\nnameserver 10.0.0.1\nnameserver fe80::1%eth0\nsearch home lan\n");
        assert_eq!(servers, vec!["10.0.0.1".parse::<IpAddr>().unwrap(), "fe80::1".parse().unwrap()]);
        assert_eq!(domain.as_deref(), Some("home"));
        let routes = parse_route("Iface\tDestination\tGateway\neth0\t00000000\t0100000A\neth0\t0000000A\t00000000\n");
        assert_eq!(routes, vec![("eth0".into(), "10.0.0.1".parse().unwrap())]);
        let v6 = parse_if_inet6("fe800000000000000000000000000001 02 40 20 80 eth0\n");
        assert_eq!(v6, vec![("eth0".into(), "fe80::1".parse().unwrap(), 64, 2)]);
    }
}
