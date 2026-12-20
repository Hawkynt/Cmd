//! The console's tools: `CLIP` (cmd only), `DOSKEY` and `MODE` (both). Texts, streams and
//! ERRORLEVELs recorded from Windows and from MS-DOS 6.22 in QEMU (spec §7).

use super::done;
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Dialect, Flow, Interpreter, Io};

/// `CLIP`: puts its input on the clipboard. Without a clipboard to reach the text is dropped, and
/// it still succeeds, as clip.exe always does.
pub fn clip<H: Host>(me: &mut Interpreter<H>, _rest: &str, io: &Io) -> Flow {
    let text = me.read_all(io);
    me.host.set_clipboard(&text);
    done(me, 0)
}

/// `DOSKEY [name=[text]] [/MACROS[:ALL|:exe]] [/HISTORY] [/REINSTALL] …`: keeps macros, which
/// the interactive prompt expands. COMMAND upper-cases the name and lower-cases the letter of each
/// `$` code, as MS-DOS 6.22's DOSKEY stores them.
pub fn doskey<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let dos = me.dialect == Dialect::Command;
    me.residents.doskey = true;
    let text = rest.trim_start();
    if let Some((name, value)) = text.split_once('=').filter(|(n, _)| !n.trim().is_empty() && !n.starts_with('/')) {
        let name = name.trim();
        let (name, value) =
            if dos { (name.to_ascii_uppercase(), lower_codes(value)) } else { (name.to_string(), value.to_string()) };
        let macros = &mut me.residents.macros;
        let slot = macros.iter().position(|(n, _)| n.eq_ignore_ascii_case(&name));
        match (slot, value.is_empty()) {
            (Some(i), true) => {
                macros.remove(i);
            }
            (Some(i), false) => macros[i].1 = value,
            (None, false) => macros.push((name, value)),
            (None, true) => {}
        }
        return done(me, 0);
    }
    for arg in split_program_args(text) {
        let upper = arg.to_ascii_uppercase();
        if upper == "/MACROS:ALL" && !dos {
            let lines: Vec<String> = me.residents.macros.iter().map(|(n, v)| format!("    {n}={v}")).collect();
            me.outln(io, "[cmd.exe]");
            for line in lines {
                me.outln(io, &line);
            }
            me.outln(io, "");
        } else if upper == "/MACROS" || upper == "/M" || upper.starts_with("/MACROS:") {
            let lines: Vec<String> = me.residents.macros.iter().map(|(n, v)| format!("{n}={v}")).collect();
            for line in lines {
                me.outln(io, &line);
            }
        } else if upper == "/HISTORY" || upper == "/H" {
            let history = me.host.console_history();
            // MS-DOS 6.22 lists an empty history as one empty line.
            if history.is_empty() && dos {
                me.outln(io, "");
            }
            for line in history {
                me.outln(io, &line);
            }
        }
    }
    done(me, 0)
}

/// `$T` → `$t`, …: the letter after each `$` in lower case.
fn lower_codes(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '$' {
            if let Some(next) = chars.next() {
                out.push(next.to_ascii_lowercase());
            }
        }
    }
    out
}

/// The command lines a DOSKEY macro makes of `line`, or `None` when its first word names no macro:
/// `$1`–`$9` and `$*` take the arguments, `$T` separates commands, `$G` `$L` `$B` are `>` `<` `|`,
/// `$$` is `$`.
pub fn expand_macro(macros: &[(String, String)], line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim_start();
    let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let (word, args) = (&trimmed[..end], trimmed[end..].trim_start());
    let (_, body) = macros.iter().find(|(n, _)| n.eq_ignore_ascii_case(word))?;
    let params: Vec<&str> = args.split_whitespace().collect();
    let mut lines = vec![String::new()];
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '$' {
            lines.last_mut().expect("one line").push(c);
            continue;
        }
        let current = lines.last_mut().expect("one line");
        match chars.next().map(|c| c.to_ascii_lowercase()) {
            Some('t') => lines.push(String::new()),
            Some('g') => current.push('>'),
            Some('l') => current.push('<'),
            Some('b') => current.push('|'),
            Some('$') => current.push('$'),
            Some('*') => current.push_str(args),
            Some(d @ '1'..='9') => current.push_str(params.get(d as usize - '1' as usize).copied().unwrap_or("")),
            Some(other) => {
                current.push('$');
                current.push(other);
            }
            None => current.push('$'),
        }
    }
    Some(lines)
}

/// `MODE [device] [settings]`.
pub fn mode<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    match me.dialect {
        Dialect::Command => mode_dos(me, io, &args),
        Dialect::Cmd => mode_cmd(me, io, &args),
    }
}

/// The console's size as `MODE` reports it: what `MODE` set, the terminal's, or 80 × 25.
fn console_size<H: Host>(me: &Interpreter<H>) -> (u16, u16) {
    me.residents.console.or_else(|| me.host.console_size()).unwrap_or((80, 25))
}

/// Sets the console's size and asks the terminal to follow.
fn resize<H: Host>(me: &mut Interpreter<H>, columns: u16, lines: u16) {
    me.residents.console = Some((columns, lines));
    me.host.console_resize(columns, lines);
}

/// `name=value` settings, as (upper-case name, value).
fn settings(args: &[String]) -> Vec<(String, String)> {
    args.iter().filter_map(|a| a.split_once('=').map(|(n, v)| (n.to_ascii_uppercase(), v.to_string()))).collect()
}

/// MS-DOS 6.22's MODE, as with ANSI.SYS loaded: a terminal can take any size. There are no serial
/// ports: `COMn` is an illegal device name, and the status list leaves them out.
fn mode_dos<H: Host>(me: &mut Interpreter<H>, io: &Io, args: &[String]) -> Flow {
    let Some(device) = args.first() else {
        for lpt in 1..=3 {
            dos_lpt_status(me, io, lpt);
        }
        dos_con_status(me, io);
        return done(me, 0);
    };
    let upper = device.trim_end_matches(':').to_ascii_uppercase();
    match upper.as_str() {
        "CON" if args.len() == 1 => {
            dos_con_status(me, io);
            done(me, 1)
        }
        "CON" => {
            let rest = &args[1..];
            if rest.iter().any(|a| a.eq_ignore_ascii_case("cp") || a.eq_ignore_ascii_case("codepage")) {
                if rest.iter().any(|a| a.to_ascii_uppercase().starts_with("SEL")) {
                    me.outln(io, "Device error during select");
                } else {
                    me.outln(io, "");
                    me.outln(io, "Code page operation not supported on this device");
                }
                return done(me, 1);
            }
            let (mut columns, mut lines) = console_size(me);
            for arg in rest.iter().filter(|a| a.contains('=')) {
                let (name, value) = arg.split_once('=').expect("has =");
                let n: Option<u16> = value.parse().ok();
                match (name.to_ascii_uppercase().as_str(), n) {
                    ("COLS", Some(c @ (40 | 80))) => columns = c,
                    ("LINES", Some(l @ (25 | 43 | 50))) => lines = l,
                    ("RATE" | "DELAY", Some(_)) => {}
                    _ => {
                        me.outln(io, "");
                        me.outln(io, &format!("Invalid parameter - {arg}"));
                        return done(me, 1);
                    }
                }
            }
            if !settings(rest).iter().any(|(n, _)| n == "COLS" || n == "LINES") {
                return done(me, 0);
            }
            resize(me, columns, lines);
            done(me, 0)
        }
        // A display mode resets the console to 25 lines.
        "CO80" | "BW80" | "80" | "CO40" | "BW40" | "40" => {
            resize(me, if upper.ends_with("40") { 40 } else { 80 }, 25);
            done(me, 0)
        }
        "MONO" => {
            me.outln(io, "");
            me.outln(io, "Function not supported on this computer - MONO");
            done(me, 1)
        }
        lpt if lpt.len() == 4 && lpt.starts_with("LPT") && ('1'..='3').contains(&lpt.as_bytes()[3].into()) => {
            let n = u32::from(lpt.as_bytes()[3] - b'0');
            me.outln(io, "");
            me.outln(io, &format!("LPT{n}: not rerouted"));
            if n == 1 {
                me.outln(io, "");
                me.outln(io, "No retry on parallel printer time-out");
            }
            done(me, 0)
        }
        com if com.len() == 4 && com.starts_with("COM") && ('1'..='4').contains(&com.as_bytes()[3].into()) => {
            me.outln(io, "");
            me.outln(io, &format!("Illegal device name - {com}"));
            done(me, 1)
        }
        _ => {
            me.outln(io, "");
            me.outln(io, &format!("Invalid parameter - {device}"));
            done(me, 1)
        }
    }
}

fn dos_heading<H: Host>(me: &mut Interpreter<H>, io: &Io, device: &str) {
    let title = format!("Status for device {device}:");
    me.outln(io, "");
    me.outln(io, &title);
    me.outln(io, &"-".repeat(title.len()));
}

fn dos_con_status<H: Host>(me: &mut Interpreter<H>, io: &Io) {
    let (columns, lines) = console_size(me);
    dos_heading(me, io, "CON");
    me.outln(io, &format!("Columns={columns}"));
    me.outln(io, &format!("Lines={lines}"));
    me.outln(io, "");
    me.outln(io, "Code page operation not supported on this device");
}

fn dos_lpt_status<H: Host>(me: &mut Interpreter<H>, io: &Io, n: u32) {
    dos_heading(me, io, &format!("LPT{n}"));
    me.outln(io, &format!("LPT{n}: not rerouted"));
    if n == 1 {
        me.outln(io, "Retry=NONE");
        me.outln(io, "");
        me.outln(io, "Code page operation not supported on this device");
    }
}

/// Windows' mode.com for the console: `MODE CON[:] [COLS=c] [LINES=n] [RATE=r DELAY=d]` sets,
/// anything else it does not know is an invalid parameter (ERRORLEVEL -1).
fn mode_cmd<H: Host>(me: &mut Interpreter<H>, io: &Io, args: &[String]) -> Flow {
    let device = args.first().map(|d| d.trim_end_matches(':').to_ascii_uppercase());
    match device.as_deref() {
        None | Some("CON") if args.len() <= 1 => {
            let (columns, lines) = console_size(me);
            let title = "Status for device CON:";
            me.outln(io, "");
            me.outln(io, title);
            me.outln(io, &"-".repeat(title.len()));
            me.outln(io, &format!("    Lines:          {lines}"));
            me.outln(io, &format!("    Columns:        {columns}"));
            me.outln(io, "    Keyboard rate:  31");
            me.outln(io, "    Keyboard delay: 1");
            let code_page = me.active_code_page();
            me.outln(io, &format!("    Code page:      {code_page}"));
            me.outln(io, "");
            done(me, 0)
        }
        Some("CON") => {
            let (mut columns, mut lines) = console_size(me);
            let mut sized = false;
            for arg in &args[1..] {
                let parsed = arg.split_once('=').map(|(n, v)| (n.to_ascii_uppercase(), v.parse::<u16>().ok()));
                match parsed {
                    Some((n, Some(c))) if n == "COLS" && c > 0 => (columns, sized) = (c, true),
                    Some((n, Some(l))) if n == "LINES" && l > 0 => (lines, sized) = (l, true),
                    Some((n, Some(_))) if n == "RATE" || n == "DELAY" => {}
                    _ => {
                        me.outln(io, &format!("Invalid parameter - {arg}"));
                        return done(me, -1);
                    }
                }
            }
            if sized {
                resize(me, columns, lines);
            }
            done(me, 0)
        }
        _ => {
            me.outln(io, &format!("Invalid parameter - {}", args[0]));
            done(me, -1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn macros() -> Vec<(String, String)> {
        vec![("ls".into(), "dir /b $*".into()), ("two".into(), "echo $1 $T echo $2$Gout$$".into())]
    }

    #[test]
    fn macros_take_arguments_and_split_commands() {
        assert_eq!(expand_macro(&macros(), "LS *.txt  x"), Some(vec!["dir /b *.txt  x".to_string()]));
        assert_eq!(expand_macro(&macros(), "two a b"), Some(vec!["echo a ".to_string(), " echo b>out$".to_string()]));
        assert_eq!(expand_macro(&macros(), "dir"), None);
    }

    #[test]
    fn dos_stores_codes_in_lower_case() {
        assert_eq!(lower_codes("echo one $T echo two $G$$"), "echo one $t echo two $g$$");
    }
}
