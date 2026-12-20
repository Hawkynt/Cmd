//! `PING` of a remote target through the system's ping (spec §8, "Ping"): ping.exe's switches
//! spelled for the ping that is installed (iputils, BusyBox, BSD/macOS), and its output read back
//! as events. It runs with `LC_ALL=C`, so its lines are the English ones parsed here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::net::IpAddr;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::OnceLock;

use cmd_core::host::{PingEvent, PingId, PingRequest};

/// The system ping's dialect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavour {
    /// Linux iputils; `fractional`: `-W` takes fractions of a second.
    Iputils { fractional: bool },
    /// BusyBox: `-W` in whole seconds.
    BusyBox,
    /// macOS and FreeBSD: `-W` in milliseconds, `-m` for the TTL, `ping6` for IPv6.
    Bsd,
}

/// The program and arguments that ask `flavour` for what `request` wants.
pub fn command(flavour: Flavour, request: &PingRequest) -> (String, Vec<String>) {
    let mut program = "ping".to_string();
    let mut args: Vec<String> = Vec::new();
    let seconds_up = request.timeout_ms.div_ceil(1000).max(1).to_string();
    match flavour {
        Flavour::Iputils { fractional } => {
            // -n: addresses, not names; -O: report a missing reply before the next request.
            args.extend(["-n".into(), "-O".into()]);
            if let Some(n) = request.count {
                args.extend(["-c".into(), n.to_string()]);
            }
            args.extend(["-s".into(), request.size.to_string()]);
            let wait = if fractional { fraction(request.timeout_ms) } else { seconds_up };
            args.extend(["-W".into(), wait]);
            if let Some(ttl) = request.ttl {
                args.extend(["-t".into(), ttl.to_string()]);
            }
            if request.dont_fragment {
                args.extend(["-M".into(), "do".into()]);
            }
            if request.v4 {
                args.push("-4".into());
            }
            if request.v6 {
                args.push("-6".into());
            }
        }
        Flavour::BusyBox => {
            if let Some(n) = request.count {
                args.extend(["-c".into(), n.to_string()]);
            }
            args.extend(["-s".into(), request.size.to_string(), "-W".into(), seconds_up]);
            if let Some(ttl) = request.ttl {
                args.extend(["-t".into(), ttl.to_string()]);
            }
            if request.v4 {
                args.push("-4".into());
            }
            if request.v6 {
                args.push("-6".into());
            }
        }
        Flavour::Bsd => {
            if request.v6 {
                program = "ping6".into();
            }
            args.push("-n".into());
            if let Some(n) = request.count {
                args.extend(["-c".into(), n.to_string()]);
            }
            args.extend(["-s".into(), request.size.to_string()]);
            if !request.v6 {
                args.extend(["-W".into(), request.timeout_ms.max(1).to_string()]);
                if let Some(ttl) = request.ttl {
                    args.extend(["-m".into(), ttl.to_string()]);
                }
                if request.dont_fragment {
                    args.push("-D".into());
                }
            }
        }
    }
    args.push(request.target.clone());
    (program, args)
}

/// Milliseconds as seconds with as many decimals as needed: 1500 → `1.5`, 4000 → `4`.
fn fraction(ms: u64) -> String {
    let ms = ms.max(1);
    let text = format!("{}.{:03}", ms / 1000, ms % 1000);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Reads the system ping's lines into events. Requests are told apart by `icmp_seq`, so a missing
/// reply is reported once whether the ping said so (iputils `-O`, BSD) or not (counted at the end).
#[derive(Debug, Default)]
pub struct Parser {
    started: bool,
    done: HashSet<u64>,
    /// Events for lines without a sequence number get the next free one.
    next_free: u64,
    transmitted: Option<u64>,
}

impl Parser {
    /// The events of one line of output.
    pub fn line(&mut self, line: &str) -> Vec<PingEvent> {
        let line = line.trim();
        let mut out = Vec::new();
        if let Some(rest) = line.strip_prefix("PING ") {
            if !self.started {
                if let Some(address) = between(rest, '(', ')').and_then(|a| a.parse::<IpAddr>().ok()) {
                    self.started = true;
                    out.push(PingEvent::Start { address });
                }
            }
            return out;
        }
        if let Some(n) = line.find(" packets transmitted") {
            self.transmitted = line[..n].trim().parse().ok();
            return out;
        }
        let seq = sequence(line);
        if line.contains("no answer yet") || line.starts_with("Request timeout") {
            self.event(seq, PingEvent::Timeout, &mut out);
        } else if line.contains("Time to live exceeded") {
            if let Some(from) = sender(line) {
                self.event(seq, PingEvent::TtlExpired { from }, &mut out);
            }
        } else if line.contains("Unreachable") || line.contains("unreachable") {
            if let Some(from) = sender(line) {
                self.event(seq, PingEvent::Unreachable { from }, &mut out);
            }
        } else if line.contains(" bytes from ") && line.contains("time") {
            let bytes = line.split_whitespace().next().and_then(|b| b.parse::<u32>().ok()).unwrap_or(8);
            let ttl = field(line, "ttl=").and_then(|t| t.parse().ok());
            let time_ms = field(line, "time=").and_then(|t| t.parse().ok()).unwrap_or(0.0);
            if let Some(from) = sender(line) {
                let reply = PingEvent::Reply { from, bytes: bytes.saturating_sub(8), time_ms, ttl };
                self.event(seq, reply, &mut out);
            }
        }
        out
    }

    fn event(&mut self, seq: Option<u64>, event: PingEvent, out: &mut Vec<PingEvent>) {
        let seq = seq.unwrap_or(self.next_free);
        if self.done.insert(seq) {
            self.next_free = self.next_free.max(seq + 1);
            out.push(event);
        }
    }

    /// The end of the output: a timeout for each request that got no line, or `UnknownHost` when
    /// the target never resolved.
    pub fn finish(&mut self) -> Vec<PingEvent> {
        if !self.started {
            return vec![PingEvent::UnknownHost];
        }
        let missing = self.transmitted.unwrap_or(0).saturating_sub(self.done.len() as u64);
        (0..missing).map(|_| PingEvent::Timeout).collect()
    }
}

fn between(text: &str, open: char, close: char) -> Option<&str> {
    let start = text.find(open)? + 1;
    let end = start + text[start..].find(close)?;
    Some(&text[start..end])
}

/// The value after `key` up to the next blank (`ttl=64`, `time=0.033`).
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let start = line.find(key)? + key.len();
    line[start..].split_whitespace().next()
}

fn sequence(line: &str) -> Option<u64> {
    let rest = &line[line.find("icmp_seq")? + "icmp_seq".len()..];
    let digits: String = rest.trim_start_matches(['=', ' ']).chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Who answered: `… bytes from 1.2.3.4: …`, `… from name (1.2.3.4): …`, `From 1.2.3.4 icmp_seq=…`.
fn sender(line: &str) -> Option<IpAddr> {
    let lower = line.to_ascii_lowercase();
    let rest = &line[lower.find("from ")? + 5..];
    let word = rest.split_whitespace().next()?.trim_end_matches(':');
    if let Ok(ip) = word.parse() {
        return Some(ip);
    }
    between(rest, '(', ')')?.parse().ok()
}

/// The installed ping's flavour, asked once per process.
fn flavour() -> Flavour {
    static FLAVOUR: OnceLock<Flavour> = OnceLock::new();
    *FLAVOUR.get_or_init(|| {
        if cfg!(any(target_os = "macos", target_os = "freebsd")) {
            return Flavour::Bsd;
        }
        let version = Command::new("ping").arg("-V").env("LC_ALL", "C").stdin(Stdio::null()).output();
        let text =
            version.map(|o| String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr));
        if text.as_deref().unwrap_or("").contains("iputils") {
            // Whether this iputils takes `-W 0.5`: ask it, against the loopback address.
            let fractional = Command::new("ping")
                .args(["-n", "-q", "-c", "1", "-W", "0.5", "127.0.0.1"])
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            Flavour::Iputils { fractional }
        } else {
            Flavour::BusyBox
        }
    })
}

/// A ping that is running, its output read line by line.
struct Session {
    child: Child,
    lines: BufReader<ChildStdout>,
    parser: Parser,
    pending: VecDeque<PingEvent>,
    finished: bool,
}

/// The pings an [`crate::os_host::OsHost`] runs.
#[derive(Default)]
pub struct Pings {
    sessions: HashMap<PingId, Session>,
    next: PingId,
}

impl Pings {
    pub fn start(&mut self, request: &PingRequest) -> std::io::Result<PingId> {
        let (program, args) = command(flavour(), request);
        let mut child = Command::new(program)
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no output"))?;
        self.next += 1;
        let session = Session {
            child,
            lines: BufReader::new(stdout),
            parser: Parser::default(),
            pending: VecDeque::new(),
            finished: false,
        };
        self.sessions.insert(self.next, session);
        Ok(self.next)
    }

    pub fn next(&mut self, id: PingId) -> Option<PingEvent> {
        let session = self.sessions.get_mut(&id)?;
        loop {
            if let Some(event) = session.pending.pop_front() {
                return Some(event);
            }
            if session.finished {
                let mut done = self.sessions.remove(&id)?;
                let _ = done.child.wait();
                return None;
            }
            let mut line = String::new();
            match session.lines.read_line(&mut line) {
                Ok(n) if n > 0 => session.pending.extend(session.parser.line(&line)),
                _ => {
                    session.finished = true;
                    session.pending.extend(session.parser.finish());
                }
            }
        }
    }

    pub fn stop(&mut self, id: PingId) {
        if let Some(mut session) = self.sessions.remove(&id) {
            let _ = session.child.kill();
            let _ = session.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(count: Option<u64>, timeout_ms: u64, ttl: Option<u8>) -> PingRequest {
        PingRequest { target: "host".into(), count, size: 32, timeout_ms, ttl, ..Default::default() }
    }

    #[test]
    fn switches_per_flavour() {
        let r = request(Some(2), 1500, Some(5));
        let line = |f| {
            let (p, a) = command(f, &r);
            format!("{p} {}", a.join(" "))
        };
        assert_eq!(line(Flavour::Iputils { fractional: true }), "ping -n -O -c 2 -s 32 -W 1.5 -t 5 host");
        assert_eq!(line(Flavour::Iputils { fractional: false }), "ping -n -O -c 2 -s 32 -W 2 -t 5 host");
        assert_eq!(line(Flavour::BusyBox), "ping -c 2 -s 32 -W 2 -t 5 host");
        assert_eq!(line(Flavour::Bsd), "ping -n -c 2 -s 32 -W 1500 -m 5 host");
        let forever = PingRequest { dont_fragment: true, v6: true, ..request(None, 4000, None) };
        assert_eq!(
            command(Flavour::Iputils { fractional: true }, &forever).1.join(" "),
            "-n -O -s 32 -W 4 -M do -6 host"
        );
        assert_eq!(
            command(Flavour::Bsd, &forever),
            ("ping6".into(), vec!["-n".into(), "-s".into(), "32".into(), "host".into()])
        );
        assert_eq!(fraction(500), "0.5");
        assert_eq!(fraction(250), "0.25");
    }

    fn events(text: &str) -> Vec<PingEvent> {
        let mut p = Parser::default();
        let mut all: Vec<PingEvent> = text.lines().flat_map(|l| p.line(l)).collect();
        all.extend(p.finish());
        all
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn iputils_replies_and_timeouts() {
        // Captured from iputils 20250605 with LC_ALL=C.
        let ok = "PING example.com (104.20.23.154) 56(84) bytes of data.\n\
                  64 bytes from 104.20.23.154: icmp_seq=1 ttl=55 time=12.5 ms\n\n\
                  --- example.com ping statistics ---\n\
                  1 packets transmitted, 1 received, 0% packet loss, time 0ms\n";
        assert_eq!(
            events(ok),
            vec![
                PingEvent::Start { address: ip("104.20.23.154") },
                PingEvent::Reply { from: ip("104.20.23.154"), bytes: 56, time_ms: 12.5, ttl: Some(55) },
            ]
        );
        let lost = "PING 192.0.2.1 (192.0.2.1) 56(84) bytes of data.\n\
                    no answer yet for icmp_seq=1\n\n\
                    --- 192.0.2.1 ping statistics ---\n\
                    2 packets transmitted, 0 received, 100% packet loss, time 1034ms\n";
        assert_eq!(
            events(lost),
            vec![PingEvent::Start { address: ip("192.0.2.1") }, PingEvent::Timeout, PingEvent::Timeout]
        );
        let ttl = "PING 8.8.8.8 (8.8.8.8) 56(84) bytes of data.\n\
                   From 192.168.1.1 icmp_seq=1 Time to live exceeded\n\n\
                   1 packets transmitted, 0 received, +1 errors, 100% packet loss, time 0ms\n";
        assert_eq!(events(ttl)[1], PingEvent::TtlExpired { from: ip("192.168.1.1") });
        let v6 = "PING localhost (::1) 56 data bytes\n64 bytes from localhost (::1): icmp_seq=1 ttl=64 time=0.029 ms\n\
                  1 packets transmitted, 1 received, 0% packet loss, time 0ms\n";
        assert_eq!(events(v6)[1], PingEvent::Reply { from: ip("::1"), bytes: 56, time_ms: 0.029, ttl: Some(64) });
        assert_eq!(events("ping: nosuch.invalid: Name or service not known\n"), vec![PingEvent::UnknownHost]);
    }

    #[test]
    fn bsd_timeouts_and_unreachable() {
        let text = "PING 10.0.0.9 (10.0.0.9): 32 data bytes\n\
                    Request timeout for icmp_seq 0\n\
                    92 bytes from 10.0.0.1: Destination Host Unreachable\n\n\
                    --- 10.0.0.9 ping statistics ---\n\
                    3 packets transmitted, 0 packets received, 100.0% packet loss\n";
        assert_eq!(
            events(text),
            vec![
                PingEvent::Start { address: ip("10.0.0.9") },
                PingEvent::Timeout,
                PingEvent::Unreachable { from: ip("10.0.0.1") },
                PingEvent::Timeout,
            ]
        );
    }
}
