//! Memory, network adapters and sockets of a Linux host, read from `/proc`, `/sys/class/net` and
//! `/etc/resolv.conf`; memory also on macOS (`sysctl`, `vm_stat`). The parsers are pure, so the
//! tests feed them text.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::Command;

use cmd_core::host::{Connection, Interface, InterfaceCounters, MemoryInfo, NetworkInfo, Route};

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
    if cfg!(any(target_os = "macos", target_os = "freebsd")) {
        return run_text("netstat", &["-an"]).lines().filter_map(parse_bsd_socket).collect();
    }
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

/// The computer's name; empty when nothing tells it.
pub fn host_name() -> String {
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
                index: read("ifindex").parse().unwrap_or(0),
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

/// Every route of `/proc/net/route`: destination, gateway and mask as little-endian hex words.
pub fn parse_routes(text: &str) -> Vec<Route> {
    let word = |s: &str| u32::from_str_radix(s, 16).ok().map(|w| Ipv4Addr::from(w.swap_bytes()));
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let gateway = word(f.get(2)?)?;
            Some(Route {
                destination: IpAddr::V4(word(f.get(1)?)?),
                prefix: u32::from(word(f.get(7)?)?).count_ones() as u8,
                gateway: (!gateway.is_unspecified()).then_some(IpAddr::V4(gateway)),
                interface: f.first()?.to_string(),
                metric: f.get(6)?.parse().ok()?,
            })
        })
        .collect()
}

/// Every route of `/proc/net/ipv6_route`: destination, its prefix, source, its prefix, next hop,
/// metric, use count, reference count, flags, adapter.
pub fn parse_ipv6_routes(text: &str) -> Vec<Route> {
    let address = |s: &str| -> Option<Ipv6Addr> {
        let bytes: Vec<u8> =
            (0..16).map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect::<Option<_>>()?;
        Some(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?))
    };
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let flags = u32::from_str_radix(f.get(8)?, 16).ok()?;
            // RTF_REJECT (0x200): the kernel's unreachable placeholders, not routes.
            if flags & 0x200 != 0 {
                return None;
            }
            let hop = address(f.get(4)?)?;
            Some(Route {
                destination: IpAddr::V6(address(f.first()?)?),
                prefix: u8::from_str_radix(f.get(1)?, 16).ok()?,
                gateway: (!hop.is_unspecified()).then_some(IpAddr::V6(hop)),
                interface: f.get(9)?.to_string(),
                metric: u32::from_str_radix(f.get(5)?, 16).ok()?,
            })
        })
        .collect()
}

/// The counters of `/proc/net/dev`: after `name:` eight receive and eight transmit columns.
pub fn parse_net_dev(text: &str) -> Vec<InterfaceCounters> {
    text.lines()
        .skip(2)
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let n: Vec<u64> = rest.split_whitespace().filter_map(|w| w.parse().ok()).collect();
            if n.len() < 16 {
                return None;
            }
            Some(InterfaceCounters {
                name: name.trim().to_string(),
                rx_bytes: n[0],
                rx_packets: n[1],
                rx_errors: n[2],
                rx_drop: n[3],
                rx_multicast: n[7],
                tx_bytes: n[8],
                tx_packets: n[9],
                tx_errors: n[10],
                tx_drop: n[11],
            })
        })
        .collect()
}

/// `/proc/net/snmp` (a header line and a value line per protocol) and `/proc/net/snmp6` (one
/// `Ip6InReceives  6265` per line) as `Protocol.Counter` pairs.
pub fn parse_snmp(snmp: &str, snmp6: &str) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = snmp.lines().collect();
    for pair in lines.chunks(2) {
        let [names, values] = pair else { continue };
        let (Some((proto, names)), Some((_, values))) = (names.split_once(':'), values.split_once(':')) else {
            continue;
        };
        for (name, value) in names.split_whitespace().zip(values.split_whitespace()) {
            if let Ok(v) = value.parse() {
                out.push((format!("{proto}.{name}"), v));
            }
        }
    }
    for line in snmp6.lines() {
        let mut words = line.split_whitespace();
        let (Some(key), Some(Ok(value))) = (words.next(), words.next().map(str::parse::<i64>)) else { continue };
        let split = ["Icmp6", "Ip6", "UdpLite6", "Udp6"].iter().find(|p| key.starts_with(**p));
        if let Some(p) = split {
            out.push((format!("{p}.{}", &key[p.len()..]), value));
        }
    }
    out
}

/// A route table line of BSD `netstat -rn`: destination, gateway, flags, adapter. Hypothesis: the
/// layout of macOS 14's `netstat -rn` as Apple documents it (`default`, abbreviated networks such as
/// `192.168.1` or `10/8`, `link#n` for an on-link gateway); not checked against a macOS host here.
pub fn parse_bsd_route(line: &str) -> Option<Route> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let (dest, gateway, interface) = (*f.first()?, *f.get(1)?, *f.get(3)?);
    let (destination, prefix) = if dest == "default" {
        (IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)
    } else {
        let (net, bits) = match dest.split_once('/') {
            Some((n, b)) => (n, Some(b.parse::<u8>().ok()?)),
            None => (dest, None),
        };
        let parts: Vec<u8> = net.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        if parts.is_empty() || parts.len() > 4 {
            return None;
        }
        let mut octets = [0u8; 4];
        octets[..parts.len()].copy_from_slice(&parts);
        (IpAddr::V4(Ipv4Addr::from(octets)), bits.unwrap_or(8 * parts.len() as u8))
    };
    let gateway = gateway.parse::<IpAddr>().ok();
    Some(Route { destination, prefix, gateway, interface: interface.to_string(), metric: 0 })
}

/// A socket line of BSD `netstat -an`: `tcp4 0 0 192.168.1.5.52345 17.57.144.12.5223 ESTABLISHED`,
/// the port after the last dot, `*` for any. Hypothesis like [`parse_bsd_route`].
pub fn parse_bsd_socket(line: &str) -> Option<Connection> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let proto = *f.first()?;
    let udp = proto.starts_with("udp");
    if !udp && !proto.starts_with("tcp") {
        return None;
    }
    let v6 = proto.ends_with('6');
    let endpoint = |s: &str| -> Option<Option<SocketAddr>> {
        let (host, port) = s.rsplit_once('.')?;
        if port == "*" {
            return Some(None);
        }
        let port: u16 = port.parse().ok()?;
        let host = host.split('%').next()?;
        let ip = match host {
            "*" if v6 => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            "*" => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            h => h.parse().ok()?,
        };
        Some(Some(SocketAddr::new(ip, port)))
    };
    let local = endpoint(f.get(3)?)??;
    let remote = endpoint(f.get(4)?)?;
    let state = match f.get(5).copied().unwrap_or("") {
        "LISTEN" => "LISTENING",
        "SYN_RCVD" => "SYN_RECEIVED",
        other => other,
    };
    Some(Connection {
        udp,
        local,
        remote: if udp { None } else { remote },
        state: if udp { String::new() } else { state.to_string() },
        pid: None,
    })
}

fn run_text(program: &str, args: &[&str]) -> String {
    Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

pub fn routes() -> Vec<Route> {
    if cfg!(target_os = "linux") {
        let mut all = parse_routes(&std::fs::read_to_string("/proc/net/route").unwrap_or_default());
        all.extend(parse_ipv6_routes(&std::fs::read_to_string("/proc/net/ipv6_route").unwrap_or_default()));
        return all;
    }
    if cfg!(any(target_os = "macos", target_os = "freebsd")) {
        return run_text("netstat", &["-rn", "-f", "inet"]).lines().filter_map(parse_bsd_route).collect();
    }
    Vec::new()
}

pub fn interface_counters() -> Vec<InterfaceCounters> {
    if cfg!(target_os = "linux") {
        return parse_net_dev(&std::fs::read_to_string("/proc/net/dev").unwrap_or_default());
    }
    Vec::new()
}

pub fn protocol_counters() -> Vec<(String, i64)> {
    if cfg!(target_os = "linux") {
        let read = |f: &str| std::fs::read_to_string(f).unwrap_or_default();
        return parse_snmp(&read("/proc/net/snmp"), &read("/proc/net/snmp6"));
    }
    Vec::new()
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

    #[test]
    fn route_tables() {
        // Captured from this Linux host.
        let v4 = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
                  wlp148s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
                  wlp148s0\t0001A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        let r = parse_routes(v4);
        assert_eq!(
            r[0],
            Route {
                destination: "0.0.0.0".parse().unwrap(),
                prefix: 0,
                gateway: Some("192.168.1.1".parse().unwrap()),
                interface: "wlp148s0".into(),
                metric: 600
            }
        );
        assert_eq!((r[1].destination, r[1].prefix, r[1].gateway), ("192.168.1.0".parse().unwrap(), 24, None));
        let v6 = "fe800000000000000000000000000000 40 00000000000000000000000000000000 00 00000000000000000000000000000000 00000400 00000001 00000000 00000001 wlp148s0\n\
                  00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200       lo\n\
                  00000000000000000000000000000001 80 00000000000000000000000000000000 00 00000000000000000000000000000000 00000000 00000012 00000000 80200001       lo\n";
        let r6 = parse_ipv6_routes(v6);
        assert_eq!(r6.len(), 2);
        assert_eq!((r6[0].destination, r6[0].prefix, r6[0].metric), ("fe80::".parse().unwrap(), 64, 1024));
        assert_eq!((r6[1].destination, r6[1].prefix, r6[1].interface.as_str()), ("::1".parse().unwrap(), 128, "lo"));
    }

    #[test]
    fn interface_and_protocol_counters() {
        let dev = "Inter-|   Receive                                                |  Transmit\n \
                   face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
                   wlp148s0: 7867397832 9037790    0   23    0     0          0         0 3195376690 4037674    0    2    0     0       0          0\n";
        let c = &parse_net_dev(dev)[0];
        assert_eq!((c.name.as_str(), c.rx_bytes, c.rx_packets, c.rx_drop), ("wlp148s0", 7867397832, 9037790, 23));
        assert_eq!((c.tx_bytes, c.tx_packets, c.tx_drop), (3195376690, 4037674, 2));
        let snmp = "Ip: Forwarding DefaultTTL InReceives\nIp: 2 64 5868121\nTcp: RtoAlgorithm MaxConn ActiveOpens\nTcp: 1 -1 33425\n";
        let six = "Ip6InReceives                   \t6265\nIcmp6InMsgs 3\nUdp6InDatagrams 9\nUdpLite6InDatagrams 0\n";
        let all = parse_snmp(snmp, six);
        let get = |k: &str| all.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
        assert_eq!(get("Ip.InReceives"), Some(5868121));
        assert_eq!(get("Tcp.MaxConn"), Some(-1));
        assert_eq!(get("Ip6.InReceives"), Some(6265));
        assert_eq!(get("Icmp6.InMsgs"), Some(3));
        assert_eq!(get("Udp6.InDatagrams"), Some(9));
        assert_eq!(get("UdpLite6.InDatagrams"), Some(0));
    }

    #[test]
    fn bsd_netstat_lines() {
        let r = parse_bsd_route("default            192.168.1.1        UGScg                 en0       ").unwrap();
        assert_eq!(
            (r.destination, r.prefix, r.gateway),
            ("0.0.0.0".parse().unwrap(), 0, Some("192.168.1.1".parse().unwrap()))
        );
        let net = parse_bsd_route("192.168.1          link#6             UCS                   en0      !").unwrap();
        assert_eq!((net.destination, net.prefix, net.gateway), ("192.168.1.0".parse().unwrap(), 24, None));
        assert_eq!(parse_bsd_route("10/8 link#1 UCS lo0").unwrap().prefix, 8);
        assert_eq!(parse_bsd_route("Destination        Gateway            Flags"), None);
        let tcp =
            parse_bsd_socket("tcp4       0      0  192.168.1.5.52345      17.57.144.12.5223      ESTABLISHED").unwrap();
        assert_eq!(tcp.local, "192.168.1.5:52345".parse().unwrap());
        assert_eq!(tcp.remote, Some("17.57.144.12:5223".parse().unwrap()));
        let listen =
            parse_bsd_socket("tcp46      0      0  *.5000                 *.*                    LISTEN").unwrap();
        assert_eq!(
            (listen.local, listen.remote, listen.state.as_str()),
            ("[::]:5000".parse().unwrap(), None, "LISTENING")
        );
        let udp = parse_bsd_socket("udp4       0      0  *.5353                 *.*").unwrap();
        assert!(udp.udp && udp.state.is_empty());
        assert_eq!(
            parse_bsd_socket("Proto Recv-Q Send-Q  Local Address          Foreign Address        (state)"),
            None
        );
    }
}
