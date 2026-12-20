//! `NSLOOKUP` (cmd): asks a DNS server itself (RFC 1035 over UDP, through the host) and prints the
//! answer in nslookup.exe's layout — on the command line or in interactive mode.

use std::net::{IpAddr, SocketAddr};

use super::done;
use crate::argv::split_program_args;
use crate::dns::{self, Data, Record};
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};

/// What a lookup asks and of whom: nslookup.exe's `set` options.
#[derive(Clone, Debug, PartialEq)]
struct Settings {
    /// The record type; `None` is nslookup.exe's default: A and AAAA, shown as addresses.
    kind: Option<u16>,
    timeout_s: u64,
    retry: u32,
    port: u16,
    debug: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { kind: None, timeout_s: 2, retry: 1, port: 53, debug: false }
    }
}

/// The server lookups go to, with the name its PTR record gives.
struct Server {
    address: IpAddr,
    name: String,
}

/// Applies one option (`type=mx`, `timeout=5`, `debug`), as `-option` or `set option`.
/// `Err` holds nslookup.exe's complaint.
fn apply(settings: &mut Settings, option: &str) -> Result<(), String> {
    let (key, value) = match option.split_once('=') {
        Some((k, v)) => (k.to_ascii_lowercase(), Some(v)),
        None => (option.to_ascii_lowercase(), None),
    };
    let number = |v: Option<&str>| v.and_then(|v| v.trim().parse::<u64>().ok());
    match (key.as_str(), value) {
        ("type" | "ty" | "q" | "querytype" | "qt", Some(v)) => {
            let kind = dns::type_by_name(v.trim()).ok_or_else(|| format!("unknown query type: {v}"))?;
            settings.kind = Some(kind);
        }
        ("timeout" | "ti", v) => settings.timeout_s = number(v).filter(|n| *n > 0).ok_or(bad(option))?,
        ("retry" | "ret", v) => settings.retry = number(v).ok_or(bad(option))? as u32,
        ("port" | "po", v) => settings.port = number(v).and_then(|n| u16::try_from(n).ok()).ok_or(bad(option))?,
        ("debug" | "d2" | "deb", None) => settings.debug = true,
        ("nodebug" | "nod2" | "nodeb", None) => settings.debug = false,
        _ => return Err(bad(option)),
    }
    Ok(())
}

fn bad(option: &str) -> String {
    format!("*** Invalid option: {option}")
}

/// One question to the server; `None` when nothing usable came back in time.
fn ask<H: Host>(me: &mut Interpreter<H>, server: IpAddr, s: &Settings, name: &str, kind: u16) -> Option<dns::Response> {
    let id = (me.host.random() & 0xFFFF) as u16;
    let request = dns::query(id, name, kind);
    for _ in 0..=s.retry {
        if let Ok(answer) = me.host.udp_exchange(SocketAddr::new(server, s.port), &request, s.timeout_s * 1000) {
            if let Some(r) = dns::parse(&answer).filter(|r| r.id == id) {
                return Some(r);
            }
        }
    }
    None
}

fn server_for<H: Host>(me: &mut Interpreter<H>, address: IpAddr, s: &Settings) -> Server {
    let name = ask(me, address, s, &dns::reverse_name(address), dns::PTR)
        .and_then(|r| {
            r.answers.into_iter().find_map(|r| match r.data {
                Data::Name(n) if r.kind == dns::PTR => Some(n),
                _ => None,
            })
        })
        .unwrap_or_else(|| "UnKnown".into());
    Server { address, name }
}

/// The name a record is listed under, and the tab nslookup.exe puts after it.
fn owner(name: &str) -> String {
    format!("{name}\t")
}

/// A domain name as nslookup.exe shows it: the root, the empty name, is `(root)`.
fn shown(name: &str) -> &str {
    if name.is_empty() { "(root)" } else { name }
}

/// The lines nslookup.exe prints for one record of an answer (`-type=` other than the default).
pub fn record_lines(r: &Record) -> Vec<String> {
    match &r.data {
        Data::Address(IpAddr::V4(a)) => vec![format!("{}internet address = {a}", owner(&r.name))],
        Data::Address(IpAddr::V6(a)) => vec![format!("{}AAAA IPv6 address = {a}", owner(&r.name))],
        Data::Name(n) if r.kind == dns::NS => vec![format!("{}nameserver = {}", owner(&r.name), shown(n))],
        Data::Name(n) if r.kind == dns::CNAME => vec![format!("{}canonical name = {}", owner(&r.name), shown(n))],
        Data::Name(n) => vec![format!("{}name = {}", owner(&r.name), shown(n))],
        Data::Mx { preference, exchange } => {
            vec![format!("{}MX preference = {preference}, mail exchanger = {}", owner(&r.name), shown(exchange))]
        }
        Data::Txt(strings) => {
            let mut out = vec![format!("{}text =", owner(&r.name)), String::new()];
            out.extend(strings.iter().map(|t| format!("\t\"{t}\"")));
            out
        }
        Data::Soa { mname, rname, serial, refresh, retry, expire, minimum } => vec![
            r.name.clone(),
            format!("\tprimary name server = {}", shown(mname)),
            format!("\tresponsible mail addr = {rname}"),
            format!("\tserial  = {serial}"),
            format!("\trefresh = {refresh} ({})", duration(*refresh)),
            format!("\tretry   = {retry} ({})", duration(*retry)),
            format!("\texpire  = {expire} ({})", duration(*expire)),
            format!("\tdefault TTL = {minimum} ({})", duration(*minimum)),
        ],
        Data::Srv { priority, weight, port, target } => vec![
            format!("{}SRV service location:", owner(&r.name)),
            format!("\t  priority       = {priority}"),
            format!("\t  weight         = {weight}"),
            format!("\t  port           = {port}"),
            format!("\t  svr hostname   = {}", shown(target)),
        ],
        Data::Other => vec![format!("{}unknown type {} record", owner(&r.name), r.kind)],
    }
}

/// `3600` → `1 hour`, `86400` → `1 day`, `900` → `15 mins`: the largest unit that divides.
pub fn duration(seconds: u32) -> String {
    let units = [(86_400, "day"), (3_600, "hour"), (60, "min"), (1, "sec")];
    let parts: Vec<String> = {
        let mut rest = seconds;
        let mut parts = Vec::new();
        for (size, unit) in units {
            if rest >= size {
                let n = rest / size;
                rest %= size;
                parts.push(format!("{n} {unit}{}", if n == 1 { "" } else { "s" }));
            }
        }
        parts
    };
    if parts.is_empty() { "0 secs".into() } else { parts.join(" ") }
}

/// Looks `target` up and prints the result; returns whether an answer came.
fn lookup<H: Host>(me: &mut Interpreter<H>, io: &Io, server: &Server, s: &Settings, target: &str) -> bool {
    me.outln(io, &format!("Server:  {}", server.name));
    me.outln(io, &format!("Address:  {}", server.address));
    me.outln(io, "");
    let reverse = target.parse::<IpAddr>().ok();
    let questions: Vec<(String, u16)> = match (s.kind, reverse) {
        (Some(dns::PTR) | None, Some(ip)) => vec![(dns::reverse_name(ip), dns::PTR)],
        (None, None) => vec![(target.to_string(), dns::AAAA), (target.to_string(), dns::A)],
        (Some(kind), _) => vec![(target.to_string(), kind)],
    };
    // A and AAAA answers are listed as addresses, every other type record by record.
    let as_addresses = matches!(s.kind, None | Some(dns::A) | Some(dns::AAAA));
    let mut answers: Vec<Record> = Vec::new();
    let mut additional: Vec<Record> = Vec::new();
    let mut authority: Vec<Record> = Vec::new();
    let (mut authoritative, mut nxdomain, mut answered) = (true, false, false);
    for (name, kind) in &questions {
        if let Some(r) = ask(me, server.address, s, name, *kind) {
            answered = true;
            authoritative &= r.authoritative;
            nxdomain |= r.rcode == dns::NXDOMAIN;
            answers.extend(r.answers);
            authority.extend(r.authority);
            additional.extend(r.additional);
        }
    }
    if !answered {
        me.errln(io, &format!("*** Request to {} timed-out", server.name));
        return false;
    }
    if nxdomain {
        me.errln(io, &format!("*** {} can't find {target}: Non-existent domain", server.name));
        return false;
    }
    if answers.is_empty() && as_addresses {
        me.errln(io, &format!("*** {} can't find {target}: Non-existent domain", server.name));
        return false;
    }
    if !authoritative {
        // nslookup.exe writes this one line to stderr.
        me.errln(io, "Non-authoritative answer:");
    }
    if as_addresses {
        default_answer(me, io, target, reverse, &answers);
        me.outln(io, "");
    } else {
        for r in answers.iter().chain(&authority).chain(&additional) {
            for line in record_lines(r) {
                me.outln(io, &line);
            }
        }
    }
    true
}

/// The default lookup's layout: `Name:`, `Address:`/`Addresses:` and `Aliases:`.
fn default_answer<H: Host>(
    me: &mut Interpreter<H>,
    io: &Io,
    target: &str,
    reverse: Option<IpAddr>,
    answers: &[Record],
) {
    if let Some(ip) = reverse {
        let name = answers.iter().find_map(|r| match &r.data {
            Data::Name(n) if r.kind == dns::PTR => Some(n.clone()),
            _ => None,
        });
        me.outln(io, &format!("Name:    {}", name.unwrap_or_default()));
        me.outln(io, &format!("Address:  {ip}"));
        return;
    }
    let mut aliases: Vec<String> = Vec::new();
    let mut canonical = target.trim_end_matches('.').to_string();
    for r in answers {
        if let Data::Name(n) = &r.data {
            if r.kind == dns::CNAME && r.name.eq_ignore_ascii_case(&canonical) {
                if !aliases.iter().any(|a| a.eq_ignore_ascii_case(&r.name)) {
                    aliases.push(r.name.clone());
                }
                canonical = n.clone();
            }
        }
    }
    let mut addresses: Vec<IpAddr> = Vec::new();
    for r in answers {
        if let Data::Address(a) = r.data {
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
                me.outln(io, &format!("\t  {a}"));
            }
        }
    }
    if let [first, others @ ..] = aliases.as_slice() {
        me.outln(io, &format!("Aliases:  {first}"));
        for a in others {
            me.outln(io, &format!("\t  {a}"));
        }
    }
}

/// Interactive mode: `> ` prompts, commands until `exit` or the end of input.
fn interactive<H: Host>(me: &mut Interpreter<H>, io: &Io, mut server: Server, mut s: Settings) -> Flow {
    me.outln(io, &format!("Default Server:  {}", server.name));
    me.outln(io, &format!("Address:  {}", server.address));
    me.outln(io, "");
    // A redirected file is read whole; a pipe or the console line by line, as it comes.
    let mut file: Option<std::vec::IntoIter<String>> =
        (!me.stdin_streams(io)).then(|| me.read_all(io).lines().map(str::to_string).collect::<Vec<_>>().into_iter());
    loop {
        me.out(io, "> ");
        let next = match file.as_mut() {
            Some(lines) => lines.next(),
            None => me.read_line(io),
        };
        let Some(line) = next else { break };
        if me.output_closed() {
            break;
        }
        let words: Vec<String> = split_program_args(&line);
        let Some(first) = words.first() else { continue };
        match first.to_ascii_lowercase().as_str() {
            "exit" => break,
            "set" => {
                let option = words.get(1).map(String::as_str).unwrap_or("");
                if option.eq_ignore_ascii_case("all") {
                    show_settings(me, io, &server, &s);
                } else if let Err(e) = apply(&mut s, option) {
                    me.errln(io, &e);
                }
            }
            "server" | "lserver" => {
                if let Some(name) = words.get(1) {
                    match resolve_server(me, name, &s, &server) {
                        Some(next) => {
                            server = next;
                            me.outln(io, &format!("Default Server:  {}", server.name));
                            me.outln(io, &format!("Address:  {}", server.address));
                            me.outln(io, "");
                        }
                        None => me.errln(io, &format!("*** Can't find address for server {name}: Non-existent domain")),
                    }
                }
            }
            "help" | "?" => {
                for l in HELP {
                    me.outln(io, l);
                }
            }
            _ => {
                let other = match words.get(1) {
                    Some(name) => resolve_server(me, name, &s, &server),
                    None => None,
                };
                lookup(me, io, other.as_ref().unwrap_or(&server), &s, first);
            }
        }
    }
    done(me, 0)
}

const HELP: &[&str] = &[
    "Commands:   (identifiers are shown in uppercase, [] means optional)",
    "NAME            - print info about the host/domain NAME using default server",
    "NAME1 NAME2     - as above, but use NAME2 as server",
    "help or ?       - print info on common commands",
    "set OPTION      - set an option",
    "    all                 - print options, current server and host",
    "    [no]debug           - print debugging information",
    "    timeout=X           - set initial time-out interval for replies",
    "    type=X              - set query type (ex. A,AAAA,A+AAAA,ANY,CNAME,MX,NS,PTR,SOA,SRV)",
    "    querytype=X         - same as type",
    "    port=X              - use TCP/UDP port X",
    "    retry=X             - set number of retries to X",
    "server NAME     - set default server to NAME, using current default server",
    "lserver NAME    - set default server to NAME, using initial server",
    "exit            - exit the program",
];

fn show_settings<H: Host>(me: &mut Interpreter<H>, io: &Io, server: &Server, s: &Settings) {
    me.outln(io, &format!("Default Server:  {}", server.name));
    me.outln(io, &format!("Address:  {}", server.address));
    me.outln(io, "");
    me.outln(io, "Set options:");
    me.outln(io, &format!("  {}debug", if s.debug { "" } else { "no" }));
    me.outln(io, &format!("  timeout = {}", s.timeout_s));
    me.outln(io, &format!("  retry = {}", s.retry));
    me.outln(io, &format!("  port = {}", s.port));
    let kind = s.kind.map(dns::type_name).unwrap_or("A+AAAA");
    me.outln(io, &format!("  type = {kind}"));
}

/// A server given by address or by name (looked up through `via`).
fn resolve_server<H: Host>(me: &mut Interpreter<H>, name: &str, s: &Settings, via: &Server) -> Option<Server> {
    let address = match name.parse::<IpAddr>() {
        Ok(a) => a,
        Err(_) => ask(me, via.address, s, name, dns::A)?.answers.into_iter().find_map(|r| match r.data {
            Data::Address(a) => Some(a),
            _ => None,
        })?,
    };
    Some(server_for(me, address, s))
}

pub fn nslookup<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut settings = Settings::default();
    let mut words = Vec::new();
    // nslookup.exe's complaints about its options reach stderr after the lookup's own lines.
    let mut complaints = Vec::new();
    for a in split_program_args(rest) {
        match a.strip_prefix('-').filter(|o| !o.is_empty()) {
            Some(option) => {
                if let Err(e) = apply(&mut settings, option) {
                    complaints.push(e);
                }
            }
            None => words.push(a),
        }
    }
    let net = me.host.network().unwrap_or_default();
    let given = words.get(1).cloned();
    let address = match &given {
        Some(name) => match name.parse::<IpAddr>() {
            Ok(a) => Some(a),
            Err(_) => net.dns_servers.first().copied().and_then(|via| {
                let via = Server { address: via, name: String::new() };
                resolve_server(me, name, &settings, &via).map(|s| s.address)
            }),
        },
        None => net.dns_servers.first().copied(),
    };
    let Some(address) = address else {
        me.errln(io, "*** Can't find server address.");
        return done(me, 1);
    };
    let server = server_for(me, address, &settings);
    let flow = match words.first().map(String::as_str) {
        None | Some("-") => interactive(me, io, server, settings),
        Some(target) => {
            let target = target.to_string();
            lookup(me, io, &server, &settings, &target);
            // nslookup.exe ends with 0 whether or not it found the name.
            done(me, 0)
        }
    };
    for c in complaints {
        me.errln(io, &c);
    }
    flow
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_as_nslookup_exe_takes_them() {
        let mut s = Settings::default();
        apply(&mut s, "type=MX").unwrap();
        assert_eq!(s.kind, Some(dns::MX));
        apply(&mut s, "q=txt").unwrap();
        assert_eq!(s.kind, Some(dns::TXT));
        apply(&mut s, "querytype=srv").unwrap();
        assert_eq!(s.kind, Some(dns::SRV));
        apply(&mut s, "timeout=5").unwrap();
        apply(&mut s, "retry=3").unwrap();
        apply(&mut s, "port=5353").unwrap();
        apply(&mut s, "debug").unwrap();
        assert_eq!((s.timeout_s, s.retry, s.port, s.debug), (5, 3, 5353, true));
        assert!(apply(&mut s, "type=bogus").is_err());
        assert!(apply(&mut s, "port=99999").is_err());
    }

    #[test]
    fn durations_in_the_largest_units() {
        assert_eq!(duration(900), "15 mins");
        assert_eq!(duration(3600), "1 hour");
        assert_eq!(duration(86400), "1 day");
        assert_eq!(duration(604800), "7 days");
        assert_eq!(duration(3660), "1 hour 1 min");
    }
}
