//! `PING [-n count] [-w ms] [-l size] [-i ttl] [-f] [-4] [-6] [-t] target`. Loopback targets are
//! answered here, in cmd.exe's words and pace, because `ping -n 6 127.0.0.1 >nul` is how batch files
//! wait; every other target goes to the host's ping, whose answers are printed in ping.exe's words
//! (so `find "TTL="` finds a reply, as on Windows).

use super::done;
use crate::argv::{quote_arg, split_program_args};
use crate::host::{Host, PingEvent, PingRequest};
use crate::interp::{Flow, Interpreter, Io};

struct Options {
    count: Option<u64>,
    forever: bool,
    size: u32,
    /// `-w`: milliseconds to wait for each reply (ping.exe's default 4000).
    timeout_ms: u64,
    ttl: Option<u8>,
    dont_fragment: bool,
    v4: bool,
    v6: bool,
    target: Option<String>,
}

fn parse(rest: &str) -> Result<Options, String> {
    let mut o = Options {
        count: None,
        forever: false,
        size: 32,
        timeout_ms: 4000,
        ttl: None,
        dont_fragment: false,
        v4: false,
        v6: false,
        target: None,
    };
    let args = split_program_args(rest);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let Some(switch) = a.strip_prefix('-').or_else(|| a.strip_prefix('/')) else {
            o.target = Some(a);
            continue;
        };
        let mut number = |what: &str| -> Result<u64, String> {
            it.next().and_then(|v| v.parse().ok()).ok_or_else(|| format!("Value must be supplied for option -{what}."))
        };
        match switch.to_ascii_lowercase().as_str() {
            "n" => o.count = Some(number("n")?.max(1)),
            "l" => o.size = number("l")?.min(65500) as u32,
            "w" => o.timeout_ms = number("w")?,
            "i" => o.ttl = Some(number("i")?.clamp(1, 255) as u8),
            "r" | "s" | "j" | "k" => {
                number(switch)?;
            }
            "t" => o.forever = true,
            "4" => o.v4 = true,
            "6" => o.v6 = true,
            "f" => o.dont_fragment = true,
            "a" => {}
            _ => return Err(format!("Bad option {a}.")),
        }
    }
    Ok(o)
}

/// The address a loopback target answers from, if it is one.
fn loopback(target: &str, computer: &str, v4: bool, v6: bool) -> Option<(String, bool)> {
    let lower = target.to_ascii_lowercase();
    let is_v4_loop =
        lower.starts_with("127.") && lower.split('.').count() == 4 && lower.split('.').all(|p| p.parse::<u8>().is_ok());
    if is_v4_loop {
        return Some((lower, false));
    }
    if lower == "::1" {
        return Some((lower, true));
    }
    if lower == "localhost" || (!computer.is_empty() && lower == computer.to_ascii_lowercase()) {
        // Windows resolves its own name to ::1 first.
        return Some(if v4 && !v6 { ("127.0.0.1".into(), false) } else { ("::1".into(), true) });
    }
    None
}

pub(super) fn ping<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let o = match parse(rest) {
        Ok(o) => o,
        Err(e) => {
            me.outln(io, &e);
            return done(me, 1);
        }
    };
    let Some(target) = o.target.clone() else {
        me.outln(io, "IP address must be specified.");
        return done(me, 1);
    };
    let computer = me.env.get("COMPUTERNAME").unwrap_or("").to_string();
    let Some((address, v6)) = loopback(&target, &computer, o.v4, o.v6) else {
        return system_ping(me, &o, &target, io);
    };
    let shown = if address == target.to_ascii_lowercase() {
        format!("{address} with {} bytes of data:", o.size)
    } else {
        let name = if computer.is_empty() { target.clone() } else { computer.clone() };
        format!("{name} [{address}] with {} bytes of data:", o.size)
    };
    me.outln(io, "");
    me.outln(io, &format!("Pinging {shown}"));
    let count = o.count.unwrap_or(4);
    let mut sent = 0u64;
    while o.forever || sent < count {
        if sent > 0 {
            me.host.sleep(1000);
        }
        if me.output_closed() {
            break;
        }
        let reply = if v6 {
            format!("Reply from {address}: time<1ms")
        } else {
            format!("Reply from {address}: bytes={} time<1ms TTL=128", o.size)
        };
        me.outln(io, &reply);
        sent += 1;
    }
    me.outln(io, "");
    me.outln(io, &format!("Ping statistics for {address}:"));
    me.outln(io, &format!("    Packets: Sent = {sent}, Received = {sent}, Lost = 0 (0% loss),"));
    me.outln(io, "Approximate round trip times in milli-seconds:");
    me.outln(io, "    Minimum = 0ms, Maximum = 0ms, Average = 0ms");
    done(me, 0)
}

/// What ping.exe prints for one echo request, and whether it counts as received.
fn event_line(event: &PingEvent) -> Option<(String, bool)> {
    Some(match event {
        PingEvent::Reply { from, bytes, time_ms, ttl } => {
            let time = if *time_ms < 1.0 { "<1ms".to_string() } else { format!("={}ms", *time_ms as u64) };
            match (from.is_ipv6(), ttl) {
                (false, Some(ttl)) => (format!("Reply from {from}: bytes={bytes} time{time} TTL={ttl}"), true),
                _ => (format!("Reply from {from}: time{time}"), true),
            }
        }
        PingEvent::Timeout => ("Request timed out.".into(), false),
        PingEvent::Unreachable { from } => (format!("Reply from {from}: Destination host unreachable."), true),
        PingEvent::TtlExpired { from } => (format!("Reply from {from}: TTL expired in transit."), true),
        PingEvent::Start { .. } | PingEvent::UnknownHost => return None,
    })
}

/// Any other target: the host's ping, its answers in ping.exe's words.
fn system_ping<H: Host>(me: &mut Interpreter<H>, o: &Options, target: &str, io: &Io) -> Flow {
    let request = PingRequest {
        target: target.to_string(),
        count: if o.forever { None } else { Some(o.count.unwrap_or(4)) },
        size: o.size,
        timeout_ms: o.timeout_ms,
        ttl: o.ttl,
        dont_fragment: o.dont_fragment,
        v4: o.v4,
        v6: o.v6,
    };
    let id = match me.host.ping_start(&request) {
        Ok(id) => id,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => return spawn_system_ping(me, o, target, io),
        Err(_) => return unknown_host(me, target, io),
    };
    let (mut address, mut sent, mut received) = (None, 0u64, 0u64);
    let mut times: Vec<u64> = Vec::new();
    while let Some(event) = me.host.ping_next(id) {
        match &event {
            PingEvent::UnknownHost => {
                me.host.ping_stop(id);
                return unknown_host(me, target, io);
            }
            PingEvent::Start { address: a } => {
                address = Some(*a);
                let shown =
                    if a.to_string().eq_ignore_ascii_case(target) { a.to_string() } else { format!("{target} [{a}]") };
                me.outln(io, "");
                me.outln(io, &format!("Pinging {shown} with {} bytes of data:", o.size));
            }
            _ => {
                let Some((line, counts)) = event_line(&event) else { continue };
                sent += 1;
                if counts {
                    received += 1;
                }
                if let PingEvent::Reply { time_ms, .. } = event {
                    times.push(time_ms as u64);
                }
                me.outln(io, &line);
            }
        }
        if me.output_closed() {
            me.host.ping_stop(id);
            break;
        }
    }
    let Some(address) = address else { return unknown_host(me, target, io) };
    me.outln(io, "");
    me.outln(io, &format!("Ping statistics for {address}:"));
    let lost = sent - received;
    let percent = (lost * 100).checked_div(sent).unwrap_or(0);
    me.outln(io, &format!("    Packets: Sent = {sent}, Received = {received}, Lost = {lost} ({percent}% loss),"));
    if !times.is_empty() {
        let (min, max) = (times.iter().min().copied().unwrap_or(0), times.iter().max().copied().unwrap_or(0));
        let average = times.iter().sum::<u64>() / times.len() as u64;
        me.outln(io, "Approximate round trip times in milli-seconds:");
        me.outln(io, &format!("    Minimum = {min}ms, Maximum = {max}ms, Average = {average}ms"));
    }
    done(me, if received > 0 { 0 } else { 1 })
}

fn unknown_host<H: Host>(me: &mut Interpreter<H>, target: &str, io: &Io) -> Flow {
    me.outln(io, &format!("Ping request could not find host {target}. Please check the name and try again."));
    done(me, 1)
}

/// A host without its own ping support: run the system ping as it is.
fn spawn_system_ping<H: Host>(me: &mut Interpreter<H>, o: &Options, target: &str, io: &Io) -> Flow {
    let Some(program) = me.resolve("ping").filter(|p| !p.to_ascii_lowercase().ends_with(".bat")) else {
        return unknown_host(me, target, io);
    };
    let mut args: Vec<String> = Vec::new();
    if !o.forever {
        args.extend(["-c".to_string(), o.count.unwrap_or(4).to_string()]);
    }
    args.extend(["-s".to_string(), o.size.to_string()]);
    if o.v4 {
        args.push("-4".into());
    }
    if o.v6 {
        args.push("-6".into());
    }
    args.push(target.to_string());
    let line: Vec<String> = args.iter().map(|a| quote_arg(a)).collect();
    me.spawn(&program, &line.join(" "), io, true)
}

#[cfg(test)]
mod tests {
    use super::{loopback, parse};

    #[test]
    fn loopback_targets() {
        assert_eq!(loopback("127.0.0.1", "", false, false), Some(("127.0.0.1".into(), false)));
        assert_eq!(loopback("127.1.2.3", "", false, false), Some(("127.1.2.3".into(), false)));
        assert_eq!(loopback("LOCALHOST", "", false, false), Some(("::1".into(), true)));
        assert_eq!(loopback("box", "BOX", true, false), Some(("127.0.0.1".into(), false)));
        assert_eq!(loopback("127.0.0", "", false, false), None);
        assert_eq!(loopback("example.org", "BOX", false, false), None);
    }

    #[test]
    fn options() {
        let o = parse("-n 6 -w 1000 127.0.0.1").unwrap();
        assert_eq!((o.count, o.target.as_deref()), (Some(6), Some("127.0.0.1")));
        assert!(parse("-n").is_err());
        assert!(parse("-z host").is_err());
    }
}
