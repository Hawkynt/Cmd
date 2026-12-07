//! `HOSTNAME`, `WHOAMI`, `IPCONFIG`, `NETSTAT` and `NSLOOKUP` (cmd), in cmd.exe's layout.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use super::done;
use crate::argv::split_program_args;
use crate::dns;
use crate::host::{Connection, Host, NetworkInfo};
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

pub fn ipconfig<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let all = args.iter().any(|a| a.eq_ignore_ascii_case("/all"));
    if args
        .iter()
        .any(|a| ["/release", "/renew", "/flushdns", "/release6", "/renew6"].iter().any(|s| a.eq_ignore_ascii_case(s)))
    {
        me.outln(io, "");
        me.outln(io, "Windows IP Configuration");
        me.outln(io, "");
        me.errln(io, "The requested operation requires elevation.");
        return done(me, 1);
    }
    let net = me.host.network().unwrap_or_default();
    for line in ipconfig_report(&net, all) {
        me.outln(io, &line);
    }
    done(me, 0)
}

fn endpoint(addr: &SocketAddr) -> String {
    match addr {
        SocketAddr::V4(a) => format!("{}:{}", a.ip(), a.port()),
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
    }
}

/// The lines `NETSTAT` prints for these sockets.
pub fn netstat_report(connections: &[Connection], all: bool, pids: bool, proto: Option<&str>) -> Vec<String> {
    let mut out = vec![String::new(), "Active Connections".into(), String::new()];
    let header = "  Proto  Local Address          Foreign Address        State";
    out.push(if pids { format!("{header}           PID") } else { header.into() });
    let mut rows: Vec<&Connection> = connections
        .iter()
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
    rows.sort_by_key(|c| (c.udp, c.local.is_ipv6(), c.local.ip(), c.local.port()));
    for c in rows {
        let unspecified = |a: &SocketAddr| if a.is_ipv6() { "[::]:0".to_string() } else { "0.0.0.0:0".to_string() };
        let remote = match (&c.remote, c.udp) {
            (_, true) => "*:*".to_string(),
            (Some(r), false) => endpoint(r),
            (None, false) => unspecified(&c.local),
        };
        let mut line =
            format!("  {:<7}{:<23}{:<23}{}", if c.udp { "UDP" } else { "TCP" }, endpoint(&c.local), remote, c.state);
        if pids {
            line = format!(
                "  {:<7}{:<23}{:<23}{:<16}{}",
                if c.udp { "UDP" } else { "TCP" },
                endpoint(&c.local),
                remote,
                c.state,
                c.pid.unwrap_or(0)
            );
        }
        out.push(line.trim_end().to_string());
    }
    out
}

pub fn netstat<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let (mut all, mut pids, mut proto) = (false, false, None);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].trim_start_matches(['-', '/']).to_ascii_lowercase();
        if a == "p" {
            proto = args.get(i + 1).cloned();
            i += 2;
            continue;
        }
        for c in a.chars() {
            match c {
                'a' => all = true,
                'o' => pids = true,
                'n' => {}
                _ => {
                    me.errln(io, &format!("Unsupported option - {}", args[i]));
                    return done(me, 1);
                }
            }
        }
        i += 1;
    }
    let connections = me.host.connections();
    for line in netstat_report(&connections, all, pids, proto.as_deref()) {
        me.outln(io, &line);
    }
    done(me, 0)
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
    use crate::host::Interface;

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
        let plain = netstat_report(&conns, false, false, None);
        assert_eq!(plain[3], "  Proto  Local Address          Foreign Address        State");
        assert_eq!(plain[4], "  TCP    127.0.0.1:5000         127.0.0.1:41000        ESTABLISHED");
        assert_eq!(plain.len(), 5);
        let all = netstat_report(&conns, true, true, None);
        assert_eq!(all[4], "  TCP    0.0.0.0:22             0.0.0.0:0              LISTENING       42");
        assert_eq!(all[6], "  TCP    [::]:80                [::]:0                 LISTENING       42");
        assert_eq!(all[7], "  UDP    0.0.0.0:5353           *:*                                    42");
        assert_eq!(netstat_report(&conns, true, false, Some("udp")).len(), 5);
    }
}
