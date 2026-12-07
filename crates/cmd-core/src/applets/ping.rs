//! `PING [-n count] [-w ms] [-l size] [-4] [-6] [-t] target`. Loopback targets are answered here,
//! in cmd.exe's words and pace, because `ping -n 6 127.0.0.1 >nul` is how batch files wait; every
//! other target goes to the system's ping.

use super::done;
use crate::argv::{quote_arg, split_program_args};
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};

struct Options {
    count: Option<u64>,
    forever: bool,
    size: u32,
    v4: bool,
    v6: bool,
    target: Option<String>,
}

fn parse(rest: &str) -> Result<Options, String> {
    let mut o = Options { count: None, forever: false, size: 32, v4: false, v6: false, target: None };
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
            "w" | "i" | "r" | "s" | "j" | "k" => {
                number(switch)?;
            }
            "t" => o.forever = true,
            "4" => o.v4 = true,
            "6" => o.v6 = true,
            "a" | "f" => {}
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

/// Any other target: the system ping, with the options it shares spelled its way.
fn system_ping<H: Host>(me: &mut Interpreter<H>, o: &Options, target: &str, io: &Io) -> Flow {
    let Some(program) = me.resolve("ping").filter(|p| !p.to_ascii_lowercase().ends_with(".bat")) else {
        me.outln(io, &format!("Ping request could not find host {target}. Please check the name and try again."));
        return done(me, 1);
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
