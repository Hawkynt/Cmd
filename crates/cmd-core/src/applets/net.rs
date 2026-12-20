//! `HOSTNAME`, `WHOAMI`, `IPCONFIG`, `NETSTAT` and `NSLOOKUP` (cmd), in cmd.exe's layout.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use super::done;
use crate::argv::split_program_args;
use crate::dns;
use crate::host::{CachedRecord, Connection, Host, Interface, InterfaceCounters, NetworkAction, NetworkInfo, Route};
use crate::interp::{Flow, Interpreter, Io};

pub fn hostname<H: Host>(me: &mut Interpreter<H>, _rest: &str, io: &Io) -> Flow {
    let name = me
        .host
        .network()
        .map(|n| n.host_name)
        .filter(|n| !n.is_empty())
        .or_else(|| me.env.get("COMPUTERNAME").map(str::to_string))
        .unwrap_or_default();
    me.outln(io, &name);
    done(me, 0)
}

pub fn whoami<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    if !rest.trim().is_empty() {
        me.errln(io, &format!("ERROR: Invalid argument/option - '{}'.", rest.trim()));
        me.errln(io, "Type \"WHOAMI /?\" for usage.");
        return done(me, 1);
    }
    let computer = me
        .env
        .get("COMPUTERNAME")
        .map(str::to_string)
        .or_else(|| me.host.network().map(|n| n.host_name))
        .unwrap_or_default();
    let user = me.env.get("USERNAME").unwrap_or("").to_string();
    me.outln(io, &format!("{}\\{}", computer.to_lowercase(), user.to_lowercase()));
    done(me, 0)
}

/// `   Label . . . . . : value`: after the label, dots on the odd columns up to column 36, then
/// ` : ` and the value - the rule every label of cmd.exe's `ipconfig` follows.
fn field(label: &str, value: &str) -> String {
    let mut line = format!("   {label}");
    while line.len() < 36 {
        line.push(if line.len() % 2 == 1 { '.' } else { ' ' });
    }
    format!("{line} : {value}").trim_end().to_string()
}

fn mask(prefix: u8) -> Ipv4Addr {
    Ipv4Addr::from(if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32)) })
}

/// The lines `IPCONFIG` (`all`: `/ALL`) prints.
pub fn ipconfig_report(net: &NetworkInfo, all: bool) -> Vec<String> {
    let mut out = vec![String::new(), "Windows IP Configuration".into(), String::new()];
    let suffix = net.domain.clone().unwrap_or_default();
    if all {
        out.push(field("Host Name", &net.host_name));
        out.push(field("Primary Dns Suffix ", ""));
        out.push(field("Node Type", "Hybrid"));
        out.push(field("IP Routing Enabled.", "No"));
        out.push(field("WINS Proxy Enabled.", "No"));
        if !suffix.is_empty() {
            out.push(field("DNS Suffix Search List.", &suffix));
        }
    }
    for i in net.interfaces.iter().filter(|i| !i.loopback) {
        out.push(String::new());
        let kind = if i.wireless { "Wireless LAN adapter" } else { "Ethernet adapter" };
        out.push(format!("{kind} {}:", i.name));
        out.push(String::new());
        let connected = i.up && (!i.ipv4.is_empty() || !i.ipv6.is_empty());
        if !connected {
            out.push(field("Media State", "Media disconnected"));
        }
        out.push(field("Connection-specific DNS suffix ", if connected { &suffix } else { "" }));
        if all {
            out.push(field("Description", &i.description));
            if let Some(m) = i.mac {
                let mac = m.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-");
                out.push(field("Physical Address.", &mac));
            }
            out.push(field("DHCP Enabled.", if i.dhcp { "Yes" } else { "No" }));
            out.push(field("Autoconfiguration Enabled", "Yes"));
        }
        if !connected {
            continue;
        }
        for (addr, _, scope) in &i.ipv6 {
            if addr.segments()[0] & 0xffc0 == 0xfe80 {
                out.push(field("Link-local IPv6 Address", &format!("{addr}%{scope}")));
            } else {
                out.push(field("IPv6 Address.", &addr.to_string()));
            }
        }
        for (addr, prefix) in &i.ipv4 {
            out.push(field("IPv4 Address.", &addr.to_string()));
            out.push(field("Subnet Mask", &mask(*prefix).to_string()));
        }
        let mut gateways = i.gateways.iter();
        out.push(field("Default Gateway", &gateways.next().map(|g| g.to_string()).unwrap_or_default()));
        for g in gateways {
            out.push(format!("{:39}{g}", ""));
        }
        if all {
            let mut servers = net.dns_servers.iter();
            out.push(field("DNS Servers", &servers.next().map(|s| s.to_string()).unwrap_or_default()));
            for s in servers {
                out.push(format!("{:39}{s}", ""));
            }
            out.push(field("NetBIOS over Tcpip.", "Enabled"));
        }
    }
    out
}

/// `IPCONFIG /DISPLAYDNS`'s lines for the resolver cache, record by record.
pub fn displaydns_report(records: &[CachedRecord]) -> Vec<String> {
    let mut out = vec![String::new(), "Windows IP Configuration".into(), String::new()];
    let label = |name: &str, value: &str| {
        let mut line = format!("    {name} ");
        while line.len() < 26 {
            line.push(if line.len() % 2 == 0 { '.' } else { ' ' });
        }
        format!("{line}: {value}")
    };
    let mut last: Option<&str> = None;
    for r in records {
        if last != Some(r.name.as_str()) {
            out.push(format!("    {}", r.name));
            out.push(format!("    {}", "-".repeat(40)));
            last = Some(r.name.as_str());
        }
        let (number, title) = match r.kind.to_ascii_uppercase().as_str() {
            "A" => (1, "A (Host) Record"),
            "NS" => (2, "NS Record"),
            "CNAME" => (5, "CNAME Record"),
            "SOA" => (6, "SOA Record"),
            "PTR" => (12, "PTR Record"),
            "MX" => (15, "MX Record"),
            "TXT" => (16, "TXT Record"),
            "AAAA" => (28, "AAAA Record"),
            "SRV" => (33, "SRV Record"),
            _ => (0, "Record"),
        };
        out.push(label("Record Name", &r.name));
        out.push(label("Record Type", &number.to_string()));
        out.push(label("Time To Live", &r.ttl.map(|t| t.to_string()).unwrap_or_else(|| "0".into())));
        let length = match number {
            1 => 4,
            28 => 16,
            _ => 8,
        };
        out.push(label("Data Length", &length.to_string()));
        out.push(label("Section", "Answer"));
        out.push(label(title, &r.data));
        out.push(String::new());
        out.push(String::new());
    }
    out
}

pub fn ipconfig<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let option = args.first().map(|a| a.to_ascii_lowercase());
    let adapter = args.get(1).cloned();
    let action = match option.as_deref() {
        Some("/flushdns") => Some(NetworkAction::FlushDns),
        Some("/release" | "/release6") => Some(NetworkAction::Release(adapter)),
        Some("/renew" | "/renew6") => Some(NetworkAction::Renew(adapter)),
        _ => None,
    };
    let header = |me: &mut Interpreter<H>| {
        me.outln(io, "");
        me.outln(io, "Windows IP Configuration");
        me.outln(io, "");
    };
    if let Some(action) = action {
        header(me);
        let result = me.host.network_action(&action);
        let flush = action == NetworkAction::FlushDns;
        return match result {
            Ok(()) if flush => {
                me.outln(io, "Successfully flushed the DNS Resolver Cache.");
                done(me, 0)
            }
            Ok(()) => {
                let net = me.host.network().unwrap_or_default();
                for line in ipconfig_report(&net, false).into_iter().skip(3) {
                    me.outln(io, &line);
                }
                done(me, 0)
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                me.errln(io, "The requested operation requires elevation.");
                done(me, 1)
            }
            Err(e) if flush => {
                me.errln(io, &format!("Could not flush the DNS Resolver Cache: {}", reason(&e)));
                done(me, 1)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                me.errln(io, "The operation failed as no adapter is in the state permissible for this operation.");
                done(me, 1)
            }
            Err(e) => {
                let verb = if matches!(action, NetworkAction::Renew(_)) { "renewing" } else { "releasing" };
                me.errln(io, &format!("An error occurred while {verb} interface: {}", reason(&e)));
                done(me, 1)
            }
        };
    }
    if option.as_deref() == Some("/displaydns") {
        let Some(records) = me.host.dns_cache() else {
            header(me);
            me.errln(io, "Could not display the DNS Resolver Cache.");
            return done(me, 1);
        };
        for line in displaydns_report(&records) {
            me.outln(io, &line);
        }
        return done(me, 0);
    }
    let all = args.iter().any(|a| a.eq_ignore_ascii_case("/all"));
    let net = me.host.network().unwrap_or_default();
    for line in ipconfig_report(&net, all) {
        me.outln(io, &line);
    }
    done(me, 0)
}

/// A host error as the Windows message for it reads.
fn reason(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::Unsupported => "The request is not supported.".into(),
        io::ErrorKind::NotFound => "The system cannot find the file specified.".into(),
        _ => format!("{e}."),
    }
}

fn endpoint(addr: &SocketAddr) -> String {
    match addr {
        SocketAddr::V4(a) => format!("{}:{}", a.ip(), a.port()),
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
    }
}

/// The lines `NETSTAT` prints for these sockets; `bound` (`-q`) adds the TCP sockets that are bound
/// but neither listening nor connected, as `BOUND`.
pub fn netstat_report(
    connections: &[Connection],
    all: bool,
    bound: bool,
    pids: bool,
    proto: Option<&str>,
) -> Vec<String> {
    let mut out = vec![String::new(), "Active Connections".into(), String::new()];
    let header = "  Proto  Local Address          Foreign Address        State";
    out.push(if pids { format!("{header}           PID") } else { header.into() });
    let mut rows: Vec<&Connection> = connections
        .iter()
        .filter(|c| bound || c.udp || c.state != "CLOSED")
        .filter(|c| all || (!c.udp && c.state != "LISTENING"))
        .filter(|c| {
            let name = match (c.udp, c.local.is_ipv6()) {
                (false, false) => "TCP",
                (false, true) => "TCPV6",
                (true, false) => "UDP",
                (true, true) => "UDPV6",
            };
            proto.is_none_or(|p| {
                p.eq_ignore_ascii_case(name) || (p.eq_ignore_ascii_case(&name[..3]) && !c.local.is_ipv6())
            })
        })
        .collect();
    // netstat.exe lists the bound sockets after the others of their family.
    rows.sort_by_key(|c| (c.udp, c.local.is_ipv6(), c.state == "CLOSED", c.local.ip(), c.local.port()));
    for c in rows {
        let unspecified = |a: &SocketAddr| if a.is_ipv6() { "[::]:0".to_string() } else { "0.0.0.0:0".to_string() };
        let remote = match (&c.remote, c.udp) {
            (_, true) => "*:*".to_string(),
            (Some(r), false) => endpoint(r),
            (None, false) => unspecified(&c.local),
        };
        let state = if c.state == "CLOSED" { "BOUND" } else { c.state.as_str() };
        let mut line =
            format!("  {:<7}{:<23}{:<23}{}", if c.udp { "UDP" } else { "TCP" }, endpoint(&c.local), remote, state);
        if pids {
            line = format!(
                "  {:<7}{:<23}{:<23}{:<16}{}",
                if c.udp { "UDP" } else { "TCP" },
                endpoint(&c.local),
                remote,
                state,
                c.pid.unwrap_or(0)
            );
        }
        // A UDP line keeps the blanks of its empty state column, as netstat.exe writes it.
        out.push(line);
    }
    out
}

const RULE: &str = "===========================================================================";

/// `ROUTE PRINT` and `NETSTAT -r`: the interface list, then the IPv4 and IPv6 route tables.
pub fn route_report(net: &NetworkInfo, routes: &[Route], v4: bool, v6: bool) -> Vec<String> {
    let mut out = vec![RULE.to_string(), "Interface List".into()];
    let mut interfaces: Vec<&Interface> = net.interfaces.iter().collect();
    interfaces.sort_by_key(|i| (i.loopback, i.index));
    for i in interfaces {
        let mac = match i.mac {
            Some(m) => format!("{} ......", m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")),
            None => ".".repeat(24),
        };
        out.push(format!("{:3}...{mac}{}", i.index, i.description));
    }
    out.push(RULE.into());
    let index_of = |name: &str| net.interfaces.iter().find(|i| i.name == name);
    let mut sorted: Vec<&Route> = routes.iter().collect();
    sorted.sort_by_key(|r| (r.destination, r.prefix, r.metric));
    if v4 {
        out.extend(["".into(), "IPv4 Route Table".into(), RULE.into(), "Active Routes:".into()]);
        out.push("Network Destination        Netmask          Gateway       Interface  Metric".into());
        for r in sorted.iter().filter(|r| r.destination.is_ipv4()) {
            let gateway = r.gateway.map(|g| g.to_string()).unwrap_or_else(|| "On-link ".into());
            let interface = index_of(&r.interface)
                .and_then(|i| i.ipv4.first())
                .map(|(a, _)| a.to_string())
                .unwrap_or_else(|| r.interface.clone());
            out.push(format!(
                "{:>17}{:>17}{gateway:>17}{interface:>17}{:>7}",
                r.destination.to_string(),
                mask(r.prefix).to_string(),
                r.metric
            ));
        }
        out.extend([RULE.into(), "Persistent Routes:".into(), "  None".into()]);
    }
    if v6 {
        out.extend(["".into(), "IPv6 Route Table".into(), RULE.into(), "Active Routes:".into()]);
        out.push(" If Metric Network Destination      Gateway".into());
        for r in sorted.iter().filter(|r| r.destination.is_ipv6()) {
            let index = index_of(&r.interface).map(|i| i.index).unwrap_or(0);
            let destination = format!("{}/{}", r.destination, r.prefix);
            let gateway = r.gateway.map(|g| g.to_string()).unwrap_or_else(|| "On-link".into());
            if destination.len() < 25 {
                out.push(format!("{index:3} {:6} {destination:<25}{gateway}", r.metric));
            } else {
                out.push(format!("{index:3} {:6} {destination}", r.metric));
                out.push(format!("{:36}{gateway}", ""));
            }
        }
        out.extend([RULE.into(), "Persistent Routes:".into(), "  None".into()]);
    }
    out
}

/// `NETSTAT -e`: the received and sent traffic of all adapters together.
pub fn interface_statistics(counters: &[InterfaceCounters]) -> Vec<String> {
    let sum = |f: fn(&InterfaceCounters) -> u64| counters.iter().map(f).sum::<u64>();
    let (rx_multicast, rx_packets) = (sum(|c| c.rx_multicast), sum(|c| c.rx_packets));
    let row = |label: &str, received: u64, sent: u64| format!("{label:<18}{received:>17}{sent:>16}");
    vec![
        "Interface Statistics".into(),
        String::new(),
        "                           Received            Sent".into(),
        String::new(),
        row("Bytes", sum(|c| c.rx_bytes), sum(|c| c.tx_bytes)),
        row("Unicast packets", rx_packets.saturating_sub(rx_multicast), sum(|c| c.tx_packets)),
        row("Non-unicast packets", rx_multicast, 0),
        row("Discards", sum(|c| c.rx_drop), sum(|c| c.tx_drop)),
        row("Errors", sum(|c| c.rx_errors), sum(|c| c.tx_errors)),
        format!("{:<18}{:>17}", "Unknown protocols", 0),
    ]
}

/// The protocols of `NETSTAT -s` in netstat.exe's order: `-p` name, title, (label, counter) rows.
/// A counter the host does not keep is 0.
const IP_ROWS: [(&str, &str); 17] = [
    ("Packets Received", "InReceives"),
    ("Received Header Errors", "InHdrErrors"),
    ("Received Address Errors", "InAddrErrors"),
    ("Datagrams Forwarded", "ForwDatagrams"),
    ("Unknown Protocols Received", "InUnknownProtos"),
    ("Received Packets Discarded", "InDiscards"),
    ("Received Packets Delivered", "InDelivers"),
    ("Output Requests", "OutRequests"),
    ("Routing Discards", "RoutingDiscards"),
    ("Discarded Output Packets", "OutDiscards"),
    ("Output Packet No Route", "OutNoRoutes"),
    ("Reassembly Required", "ReasmReqds"),
    ("Reassembly Successful", "ReasmOKs"),
    ("Reassembly Failures", "ReasmFails"),
    ("Datagrams Successfully Fragmented", "FragOKs"),
    ("Datagrams Failing Fragmentation", "FragFails"),
    ("Fragments Created", "FragCreates"),
];

const ICMP4_ROWS: [(&str, &str, &str); 15] = [
    ("Messages", "Icmp.InMsgs", "Icmp.OutMsgs"),
    ("Errors", "Icmp.InErrors", "Icmp.OutErrors"),
    ("Destination Unreachable", "Icmp.InDestUnreachs", "Icmp.OutDestUnreachs"),
    ("Time Exceeded", "Icmp.InTimeExcds", "Icmp.OutTimeExcds"),
    ("Parameter Problems", "Icmp.InParmProbs", "Icmp.OutParmProbs"),
    ("Source Quenches", "Icmp.InSrcQuenchs", "Icmp.OutSrcQuenchs"),
    ("Redirects", "Icmp.InRedirects", "Icmp.OutRedirects"),
    ("Echo Replies", "Icmp.InEchoReps", "Icmp.OutEchoReps"),
    ("Echos", "Icmp.InEchos", "Icmp.OutEchos"),
    ("Timestamps", "Icmp.InTimestamps", "Icmp.OutTimestamps"),
    ("Timestamp Replies", "Icmp.InTimestampReps", "Icmp.OutTimestampReps"),
    ("Address Masks", "Icmp.InAddrMasks", "Icmp.OutAddrMasks"),
    ("Address Mask Replies", "Icmp.InAddrMaskReps", "Icmp.OutAddrMaskReps"),
    ("Router Solicitations", "IcmpMsg.InType10", "IcmpMsg.OutType10"),
    ("Router Advertisements", "IcmpMsg.InType9", "IcmpMsg.OutType9"),
];

const ICMP6_ROWS: [(&str, &str, &str); 17] = [
    ("Messages", "Icmp6.InMsgs", "Icmp6.OutMsgs"),
    ("Errors", "Icmp6.InErrors", "Icmp6.OutErrors"),
    ("Destination Unreachable", "Icmp6.InDestUnreachs", "Icmp6.OutDestUnreachs"),
    ("Packet Too Big", "Icmp6.InPktTooBigs", "Icmp6.OutPktTooBigs"),
    ("Time Exceeded", "Icmp6.InTimeExcds", "Icmp6.OutTimeExcds"),
    ("Parameter Problems", "Icmp6.InParmProblems", "Icmp6.OutParmProblems"),
    ("Echos", "Icmp6.InEchos", "Icmp6.OutEchos"),
    ("Echo Replies", "Icmp6.InEchoReplies", "Icmp6.OutEchoReplies"),
    ("MLD Queries", "Icmp6.InGroupMembQueries", "Icmp6.OutGroupMembQueries"),
    ("MLD Reports", "Icmp6.InGroupMembResponses", "Icmp6.OutGroupMembResponses"),
    ("MLD Dones", "Icmp6.InGroupMembReductions", "Icmp6.OutGroupMembReductions"),
    ("Router Solicitations", "Icmp6.InRouterSolicits", "Icmp6.OutRouterSolicits"),
    ("Router Advertisements", "Icmp6.InRouterAdvertisements", "Icmp6.OutRouterAdvertisements"),
    ("Neighbor Solicitations", "Icmp6.InNeighborSolicits", "Icmp6.OutNeighborSolicits"),
    ("Neighbor Advertisements", "Icmp6.InNeighborAdvertisements", "Icmp6.OutNeighborAdvertisements"),
    ("Redirects", "Icmp6.InRedirects", "Icmp6.OutRedirects"),
    ("Router Renumberings", "Icmp6.InRouterRenumberings", "Icmp6.OutRouterRenumberings"),
];

const TCP_ROWS: [(&str, &str); 8] = [
    ("Active Opens", "ActiveOpens"),
    ("Passive Opens", "PassiveOpens"),
    ("Failed Connection Attempts", "AttemptFails"),
    ("Reset Connections", "EstabResets"),
    ("Current Connections", "CurrEstab"),
    ("Segments Received", "InSegs"),
    ("Segments Sent", "OutSegs"),
    ("Segments Retransmitted", "RetransSegs"),
];

const UDP_ROWS: [(&str, &str); 4] = [
    ("Datagrams Received", "InDatagrams"),
    ("No Ports", "NoPorts"),
    ("Receive Errors", "InErrors"),
    ("Datagrams Sent", "OutDatagrams"),
];

/// The `-p` names of `NETSTAT -s`, in the order netstat.exe prints them.
const STATISTICS: [&str; 8] = ["IP", "IPv6", "ICMP", "ICMPv6", "TCP", "TCPv6", "UDP", "UDPv6"];

/// `NETSTAT -s [-p proto]`: the counters per protocol. Counters are named as the SNMP MIBs name
/// them (`Ip.InReceives`, `Ip6.InReceives`); TCP has one set for both families on hosts that keep
/// only one (Linux), shown under IPv4 — its IPv6 set is then empty.
pub fn protocol_statistics(counters: &[(String, i64)], proto: Option<&str>) -> Vec<String> {
    let get = |key: &str| counters.iter().find(|(k, _)| k == key).map(|(_, v)| *v).unwrap_or(0);
    let mut out = Vec::new();
    for name in STATISTICS.iter().filter(|n| proto.is_none_or(|p| p.eq_ignore_ascii_case(n))) {
        let (title, lines): (&str, Vec<String>) = match *name {
            "IP" | "IPv6" => {
                let prefix = if *name == "IP" { "Ip" } else { "Ip6" };
                let lines = IP_ROWS
                    .iter()
                    .map(|(label, key)| {
                        let key = match (*key, prefix) {
                            ("ForwDatagrams", "Ip6") => "OutForwDatagrams".to_string(),
                            (k, _) => k.to_string(),
                        };
                        format!("  {label:<35}= {}", get(&format!("{prefix}.{key}")))
                    })
                    .collect();
                (if *name == "IP" { "IPv4 Statistics" } else { "IPv6 Statistics" }, lines)
            }
            "ICMP" | "ICMPv6" => {
                let rows: &[(&str, &str, &str)] = if *name == "ICMP" { &ICMP4_ROWS } else { &ICMP6_ROWS };
                let mut lines = vec!["                            Received    Sent".to_string()];
                lines.extend(rows.iter().map(|(label, i, o)| format!("  {label:<26}{:<12}{:<10}", get(i), get(o))));
                (if *name == "ICMP" { "ICMPv4 Statistics" } else { "ICMPv6 Statistics" }, lines)
            }
            "TCP" | "TCPv6" => {
                let shared = *name == "TCP";
                let lines = TCP_ROWS
                    .iter()
                    .map(|(label, key)| {
                        let value = if shared { get(&format!("Tcp.{key}")) } else { get(&format!("Tcp6.{key}")) };
                        format!("  {label:<36}= {value}")
                    })
                    .collect();
                (if shared { "TCP Statistics for IPv4" } else { "TCP Statistics for IPv6" }, lines)
            }
            _ => {
                let prefix = if *name == "UDP" { "Udp" } else { "Udp6" };
                let lines = UDP_ROWS
                    .iter()
                    .map(|(label, key)| format!("  {label:<22}= {}", get(&format!("{prefix}.{key}"))))
                    .collect();
                (if *name == "UDP" { "UDP Statistics for IPv4" } else { "UDP Statistics for IPv6" }, lines)
            }
        };
        out.extend([String::new(), title.to_string(), String::new()]);
        out.extend(lines);
    }
    out
}

/// `NETSTAT -x`'s NetworkDirect table: no host here has NetworkDirect, so it is always empty.
fn network_direct() -> Vec<String> {
    vec![
        String::new(),
        "Active NetworkDirect Connections, Listeners, SharedEndpoints".into(),
        String::new(),
        "  Mode   IfIndex Type           Local Address          Foreign Address        PID".into(),
        String::new(),
    ]
}

/// What `NETSTAT` was asked for.
#[derive(Default)]
struct NetstatOptions {
    all: bool,
    bound: bool,
    pids: bool,
    routes: bool,
    ethernet: bool,
    statistics: bool,
    network_direct: bool,
    proto: Option<String>,
    interval: Option<u64>,
}

fn netstat_options(args: &[String]) -> Result<NetstatOptions, String> {
    let mut o = NetstatOptions::default();
    let mut i = 0;
    while i < args.len() {
        if let Ok(seconds) = args[i].parse::<u64>() {
            o.interval = Some(seconds.max(1));
            i += 1;
            continue;
        }
        let a = args[i].trim_start_matches(['-', '/']).to_ascii_lowercase();
        if a == "p" {
            o.proto = args.get(i + 1).cloned();
            i += 2;
            continue;
        }
        for c in a.chars() {
            match c {
                'a' => o.all = true,
                'q' => o.bound = true,
                'o' => o.pids = true,
                'r' => o.routes = true,
                'e' => o.ethernet = true,
                's' => o.statistics = true,
                'x' => o.network_direct = true,
                // Addresses are never resolved, names of programs and offload states not known.
                'n' | 'f' | 'b' | 't' | 'y' => {}
                _ => return Err(args[i].clone()),
            }
        }
        i += 1;
    }
    Ok(o)
}

/// One round of `NETSTAT`'s output.
fn netstat_round<H: Host>(me: &mut Interpreter<H>, o: &NetstatOptions) -> Vec<String> {
    let mut out = Vec::new();
    if o.network_direct && !o.all && !o.bound {
        return network_direct();
    }
    if o.ethernet {
        out.extend(interface_statistics(&me.host.interface_counters()));
    }
    if o.routes {
        let net = me.host.network().unwrap_or_default();
        out.extend(route_report(&net, &me.host.routes(), true, true));
        return out;
    }
    if o.statistics {
        out.extend(protocol_statistics(&me.host.protocol_counters(), o.proto.as_deref()));
        let connections = o
            .proto
            .as_deref()
            .is_some_and(|p| ["tcp", "tcpv6", "udp", "udpv6"].contains(&p.to_ascii_lowercase().as_str()));
        if !connections {
            return out;
        }
    } else if o.ethernet {
        return out;
    }
    let connections = me.host.connections();
    out.extend(netstat_report(&connections, o.all || o.bound, o.bound, o.pids, o.proto.as_deref()));
    if o.bound {
        out.extend(network_direct());
    }
    out
}

pub fn netstat<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let options = match netstat_options(&args) {
        Ok(o) => o,
        Err(bad) => {
            me.errln(io, &format!("Unsupported option - {bad}"));
            return done(me, 1);
        }
    };
    loop {
        for line in netstat_round(me, &options) {
            me.outln(io, &line);
        }
        let Some(seconds) = options.interval else { break };
        if me.output_closed() {
            break;
        }
        me.host.sleep(seconds * 1000);
        if me.output_closed() {
            break;
        }
    }
    done(me, 0)
}

/// `ROUTE PRINT [-4|-6]` (cmd): the route tables as `NETSTAT -r` shows them. Changing a route needs
/// the privilege nobody running a batch file has.
pub fn route<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let words: Vec<String> = args.iter().filter(|a| !a.starts_with('-')).map(|a| a.to_ascii_lowercase()).collect();
    let flags: Vec<String> = args.iter().filter(|a| a.starts_with('-')).map(|a| a.to_ascii_lowercase()).collect();
    match words.first().map(String::as_str) {
        Some("print") => {
            let (v4, v6) = match (flags.iter().any(|f| f == "-4"), flags.iter().any(|f| f == "-6")) {
                (true, false) => (true, false),
                (false, true) => (false, true),
                _ => (true, true),
            };
            let net = me.host.network().unwrap_or_default();
            let routes = me.host.routes();
            for line in route_report(&net, &routes, v4, v6) {
                me.outln(io, &line);
            }
            done(me, 0)
        }
        Some("add" | "delete" | "change") => {
            me.errln(io, "The requested operation requires elevation.");
            done(me, 1)
        }
        _ => {
            me.errln(io, "ROUTE: only PRINT is available here; ADD, DELETE and CHANGE need elevation.");
            done(me, 1)
        }
    }
}

/// One DNS question to `server`; `None` when nothing (usable) came back.
fn ask<H: Host>(me: &mut Interpreter<H>, server: IpAddr, name: &str, kind: u16) -> Option<dns::Response> {
    let id = (me.host.random() & 0xFFFF) as u16;
    let request = dns::query(id, name, kind);
    for _ in 0..2 {
        if let Ok(answer) = me.host.udp_exchange(SocketAddr::new(server, 53), &request, 2000) {
            if let Some(r) = dns::parse(&answer).filter(|r| r.id == id) {
                return Some(r);
            }
        }
    }
    None
}

fn ptr_name(response: &dns::Response) -> Option<String> {
    response.answers.iter().find_map(|r| match &r.data {
        dns::Data::Name(n) if r.kind == dns::PTR => Some(n.clone()),
        _ => None,
    })
}

pub fn nslookup<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args: Vec<String> = split_program_args(rest).into_iter().filter(|a| !a.starts_with('-')).collect();
    let Some(target) = args.first().cloned() else {
        me.errln(io, "*** Interactive mode is not supported.");
        return done(me, 1);
    };
    let net = me.host.network().unwrap_or_default();
    let server = match args.get(1) {
        Some(s) => s.parse::<IpAddr>().ok(),
        None => net.dns_servers.first().copied(),
    };
    let Some(server) = server else {
        me.errln(io, "*** Can't find server address.");
        return done(me, 1);
    };
    let server_name = ask(me, server, &dns::reverse_name(server), dns::PTR)
        .as_ref()
        .and_then(ptr_name)
        .unwrap_or_else(|| "UnKnown".into());
    me.outln(io, &format!("Server:  {server_name}"));
    me.outln(io, &format!("Address:  {server}"));
    me.outln(io, "");

    let questions: Vec<(String, u16)> = match target.parse::<IpAddr>() {
        Ok(ip) => vec![(dns::reverse_name(ip), dns::PTR)],
        Err(_) => vec![(target.clone(), dns::AAAA), (target.clone(), dns::A)],
    };
    let mut answers = Vec::new();
    let (mut authoritative, mut nxdomain, mut answered) = (true, false, false);
    for (name, kind) in &questions {
        if let Some(r) = ask(me, server, name, *kind) {
            answered = true;
            authoritative &= r.authoritative;
            nxdomain |= r.rcode == dns::NXDOMAIN;
            answers.extend(r.answers);
        }
    }
    if !answered {
        me.errln(io, &format!("*** Request to {server_name} timed-out"));
        return done(me, 1);
    }
    if nxdomain || answers.is_empty() {
        me.errln(io, &format!("*** {server_name} can't find {target}: Non-existent domain"));
        return done(me, 1);
    }
    if !authoritative {
        me.outln(io, "Non-authoritative answer:");
    }
    if let Ok(ip) = target.parse::<IpAddr>() {
        let name = answers.iter().find_map(|r| match &r.data {
            dns::Data::Name(n) if r.kind == dns::PTR => Some(n.clone()),
            _ => None,
        });
        me.outln(io, &format!("Name:    {}", name.unwrap_or_default()));
        me.outln(io, &format!("Address:  {ip}"));
        me.outln(io, "");
        return done(me, 0);
    }
    let mut aliases: Vec<String> = Vec::new();
    let mut canonical = target.trim_end_matches('.').to_string();
    for r in &answers {
        if let dns::Data::Name(n) = &r.data {
            if r.kind == dns::CNAME && r.name.eq_ignore_ascii_case(&canonical) {
                if !aliases.iter().any(|a| a.eq_ignore_ascii_case(&r.name)) {
                    aliases.push(r.name.clone());
                }
                canonical = n.clone();
            }
        }
    }
    let mut addresses: Vec<IpAddr> = Vec::new();
    for r in &answers {
        if let dns::Data::Address(a) = r.data {
            if !addresses.contains(&a) {
                addresses.push(a);
            }
        }
    }
    me.outln(io, &format!("Name:    {canonical}"));
    match addresses.as_slice() {
        [] => {}
        [one] => me.outln(io, &format!("Address:  {one}")),
        [first, others @ ..] => {
            me.outln(io, &format!("Addresses:  {first}"));
            for a in others {
                me.outln(io, &format!("          {a}"));
            }
        }
    }
    if let [first, others @ ..] = aliases.as_slice() {
        me.outln(io, &format!("Aliases:  {first}"));
        for a in others {
            me.outln(io, &format!("          {a}"));
        }
    }
    me.outln(io, "");
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipconfig_fields_line_up_at_column_36() {
        assert_eq!(field("IPv4 Address.", "10.0.0.2"), "   IPv4 Address. . . . . . . . . . . : 10.0.0.2");
        assert_eq!(field("Subnet Mask", "255.0.0.0"), "   Subnet Mask . . . . . . . . . . . : 255.0.0.0");
        assert_eq!(field("Default Gateway", "10.0.0.1"), "   Default Gateway . . . . . . . . . : 10.0.0.1");
        assert_eq!(field("Link-local IPv6 Address", "fe80::1%2"), "   Link-local IPv6 Address . . . . . : fe80::1%2");
        assert_eq!(field("Connection-specific DNS suffix ", ""), "   Connection-specific DNS suffix  . :");
        assert_eq!(
            field("Media State", "Media disconnected"),
            "   Media State . . . . . . . . . . . : Media disconnected"
        );
        assert_eq!(field("Physical Address.", "00-11"), "   Physical Address. . . . . . . . . : 00-11");
    }

    #[test]
    fn ipconfig_shows_adapters_and_skips_loopback() {
        let net = NetworkInfo {
            host_name: "box".into(),
            domain: Some("home".into()),
            dns_servers: vec!["10.0.0.1".parse().unwrap()],
            interfaces: vec![
                Interface { name: "lo".into(), loopback: true, up: true, ..Default::default() },
                Interface {
                    name: "eth0".into(),
                    up: true,
                    ipv4: vec![("10.0.0.2".parse().unwrap(), 24)],
                    ipv6: vec![("fe80::1".parse().unwrap(), 64, 2)],
                    gateways: vec!["10.0.0.1".parse().unwrap()],
                    ..Default::default()
                },
                Interface { name: "wlan0".into(), wireless: true, ..Default::default() },
            ],
        };
        let lines = ipconfig_report(&net, false);
        assert_eq!(
            lines,
            vec![
                "",
                "Windows IP Configuration",
                "",
                "",
                "Ethernet adapter eth0:",
                "",
                "   Connection-specific DNS suffix  . : home",
                "   Link-local IPv6 Address . . . . . : fe80::1%2",
                "   IPv4 Address. . . . . . . . . . . : 10.0.0.2",
                "   Subnet Mask . . . . . . . . . . . : 255.255.255.0",
                "   Default Gateway . . . . . . . . . : 10.0.0.1",
                "",
                "Wireless LAN adapter wlan0:",
                "",
                "   Media State . . . . . . . . . . . : Media disconnected",
                "   Connection-specific DNS suffix  . :",
            ]
        );
    }

    #[test]
    fn netstat_lists_connections_in_cmds_columns() {
        let c = |udp, local: &str, remote: Option<&str>, state: &str| Connection {
            udp,
            local: local.parse().unwrap(),
            remote: remote.map(|r| r.parse().unwrap()),
            state: state.into(),
            pid: Some(42),
        };
        let conns = [
            c(false, "127.0.0.1:5000", Some("127.0.0.1:41000"), "ESTABLISHED"),
            c(false, "0.0.0.0:22", None, "LISTENING"),
            c(true, "0.0.0.0:5353", None, ""),
            c(false, "[::]:80", None, "LISTENING"),
        ];
        let plain = netstat_report(&conns, false, false, false, None);
        assert_eq!(plain[3], "  Proto  Local Address          Foreign Address        State");
        assert_eq!(plain[4], "  TCP    127.0.0.1:5000         127.0.0.1:41000        ESTABLISHED");
        assert_eq!(plain.len(), 5);
        let all = netstat_report(&conns, true, false, true, None);
        assert_eq!(all[4], "  TCP    0.0.0.0:22             0.0.0.0:0              LISTENING       42");
        assert_eq!(all[6], "  TCP    [::]:80                [::]:0                 LISTENING       42");
        assert_eq!(all[7], "  UDP    0.0.0.0:5353           *:*                                    42");
        assert_eq!(netstat_report(&conns, true, false, false, Some("udp")).len(), 5);
    }

    // The rows below are netstat.exe's own, recorded on Windows Server 2025 (zzprobe-net).
    #[test]
    fn route_tables_in_route_prints_columns() {
        let net = NetworkInfo {
            interfaces: vec![
                Interface {
                    name: "eth0".into(),
                    index: 14,
                    description: "Microsoft Hyper-V Network Adapter #3".into(),
                    mac: Some([0x00, 0x0d, 0x3a, 0xeb, 0x1e, 0x0d]),
                    ipv4: vec![("10.1.0.119".parse().unwrap(), 20)],
                    ..Default::default()
                },
                Interface {
                    name: "lo".into(),
                    index: 1,
                    description: "Software Loopback Interface 1".into(),
                    loopback: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let route = |d: &str, prefix, gateway: Option<&str>, interface: &str, metric| Route {
            destination: d.parse().unwrap(),
            prefix,
            gateway: gateway.map(|g| g.parse().unwrap()),
            interface: interface.into(),
            metric,
        };
        let routes = [
            route("10.1.0.0", 20, None, "eth0", 261),
            route("0.0.0.0", 0, Some("10.1.0.1"), "eth0", 6),
            route("::1", 128, None, "lo", 331),
            route("fe80::2307:12bf:2674:770a", 128, None, "eth0", 261),
        ];
        let lines = route_report(&net, &routes, true, true);
        let rule = "=".repeat(75);
        let expected = [
            rule.as_str(),
            "Interface List",
            " 14...00 0d 3a eb 1e 0d ......Microsoft Hyper-V Network Adapter #3",
            "  1...........................Software Loopback Interface 1",
            &rule,
            "",
            "IPv4 Route Table",
            &rule,
            "Active Routes:",
            "Network Destination        Netmask          Gateway       Interface  Metric",
            "          0.0.0.0          0.0.0.0         10.1.0.1       10.1.0.119      6",
            "         10.1.0.0    255.255.240.0         On-link        10.1.0.119    261",
            &rule,
            "Persistent Routes:",
            "  None",
            "",
            "IPv6 Route Table",
            &rule,
            "Active Routes:",
            " If Metric Network Destination      Gateway",
            "  1    331 ::1/128                  On-link",
            " 14    261 fe80::2307:12bf:2674:770a/128",
            "                                    On-link",
            &rule,
            "Persistent Routes:",
            "  None",
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn interface_and_protocol_statistics_in_netstats_columns() {
        let counters = [InterfaceCounters {
            name: "eth0".into(),
            rx_bytes: 35873754,
            rx_packets: 20614,
            tx_bytes: 13357291,
            tx_packets: 17597,
            ..Default::default()
        }];
        let e = interface_statistics(&counters);
        assert_eq!(e[2], "                           Received            Sent");
        assert_eq!(e[4], "Bytes                      35873754        13357291");
        assert_eq!(e[5], "Unicast packets               20614           17597");
        assert_eq!(e[9], "Unknown protocols                 0");

        let snmp = [
            ("Ip.InReceives".to_string(), 3540),
            ("Icmp.InMsgs".to_string(), 24),
            ("Icmp.OutMsgs".to_string(), 29),
            ("Tcp.ActiveOpens".to_string(), 217),
            ("Udp.InDatagrams".to_string(), 266),
        ];
        let s = protocol_statistics(&snmp, None);
        assert_eq!(&s[..4], ["", "IPv4 Statistics", "", "  Packets Received                   = 3540"]);
        assert!(s.contains(&"  Datagrams Successfully Fragmented  = 0".to_string()));
        assert!(s.contains(&"                            Received    Sent".to_string()));
        assert!(s.contains(&"  Messages                  24          29        ".to_string()));
        assert!(s.contains(&"  Active Opens                        = 217".to_string()));
        assert!(s.contains(&"  Datagrams Received    = 266".to_string()));
        let titles: Vec<&String> =
            s.iter().filter(|l| l.ends_with("Statistics") || l.contains("Statistics for")).collect();
        assert_eq!(
            titles,
            [
                "IPv4 Statistics",
                "IPv6 Statistics",
                "ICMPv4 Statistics",
                "ICMPv6 Statistics",
                "TCP Statistics for IPv4",
                "TCP Statistics for IPv6",
                "UDP Statistics for IPv4",
                "UDP Statistics for IPv6"
            ]
        );
        let tcp = protocol_statistics(&snmp, Some("tcp"));
        assert_eq!(&tcp[..4], ["", "TCP Statistics for IPv4", "", "  Active Opens                        = 217"]);
        assert_eq!(tcp.len(), 11);
    }

    #[test]
    fn netstat_options_and_bound_sockets() {
        let args = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let o = netstat_options(&args("-s -p tcp 5")).unwrap();
        assert!(o.statistics);
        assert_eq!((o.proto.as_deref(), o.interval), (Some("tcp"), Some(5)));
        assert!(netstat_options(&args("-rn")).unwrap().routes);
        assert!(netstat_options(&args("-z")).is_err());
        let bound = Connection {
            udp: false,
            local: "0.0.0.0:49684".parse().unwrap(),
            remote: None,
            state: "CLOSED".into(),
            pid: None,
        };
        assert_eq!(netstat_report(std::slice::from_ref(&bound), true, false, false, None).len(), 4);
        let q = netstat_report(&[bound], true, true, false, None);
        assert_eq!(q[4], "  TCP    0.0.0.0:49684          0.0.0.0:0              BOUND");
    }
}
