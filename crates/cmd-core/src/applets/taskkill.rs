//! `TASKKILL [/F] [/T] /PID n | /IM name …` (cmd): ends processes by number or image name.

use super::done;
use crate::argv::split_program_args;
use crate::host::{Host, ProcessInfo};
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

/// A process found for a `/PID` or `/IM`, with the image name it was asked for by.
type Found = (u32, Option<String>);

/// Whether an image name (`notepad.exe`, `note*`) names a process (`notepad`).
fn matches(image: &str, process: &str) -> bool {
    let image = image.to_ascii_lowercase();
    let process = process.to_ascii_lowercase();
    let bare = image.strip_suffix(".exe").unwrap_or(&image);
    winpath::wildcard_match(&image, &process)
        || winpath::wildcard_match(bare, &process)
        || winpath::wildcard_match(&image, &format!("{process}.exe"))
}

/// A process and all its descendants, the descendants first.
fn with_children(pid: u32, all: &[ProcessInfo]) -> Vec<(u32, Option<u32>)> {
    let mut out = Vec::new();
    for child in all.iter().filter(|p| p.parent == pid && p.pid != pid) {
        for (p, parent) in with_children(child.pid, all) {
            out.push((p, parent.or(Some(pid))));
        }
    }
    out.push((pid, None));
    out
}

pub fn taskkill<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let (mut force, mut tree) = (false, false);
    let (mut pids, mut images) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        match args[i].to_ascii_uppercase().as_str() {
            "/F" => force = true,
            "/T" => tree = true,
            "/PID" | "/IM" if i + 1 < args.len() => {
                let list = if args[i].eq_ignore_ascii_case("/PID") { &mut pids } else { &mut images };
                list.push(args[i + 1].clone());
                i += 1;
            }
            _ => {
                me.errln(io, &format!("ERROR: Invalid argument/option - '{}'.", args[i]));
                me.errln(io, "Type \"TASKKILL /?\" for usage.");
                return done(me, 1);
            }
        }
        i += 1;
    }
    if pids.is_empty() && images.is_empty() {
        me.errln(io, "ERROR: Invalid syntax. Neither /FI nor /PID nor /IM were specified.");
        me.errln(io, "Type \"TASKKILL /?\" for usage.");
        return done(me, 1);
    }
    let all = me.host.processes();
    let mut code = 0;
    // (what was asked for, pids found with their image names)
    let mut targets: Vec<(String, Vec<Found>)> = Vec::new();
    for p in &pids {
        let found = p.parse::<u32>().ok().filter(|n| all.iter().any(|x| x.pid == *n));
        targets.push((p.clone(), found.map(|n| vec![(n, None)]).unwrap_or_default()));
    }
    for image in &images {
        let found: Vec<Found> =
            all.iter().filter(|p| matches(image, &p.name)).map(|p| (p.pid, Some(image.clone()))).collect();
        targets.push((image.clone(), found));
    }
    for (asked, found) in targets {
        if found.is_empty() {
            me.errln(io, &format!("ERROR: The process \"{asked}\" not found."));
            code = 128;
            continue;
        }
        for (pid, image) in found {
            let victims = if tree { with_children(pid, &all) } else { vec![(pid, None)] };
            for (victim, parent) in victims {
                let who = match (&image, parent) {
                    (_, Some(parent)) => format!("with PID {victim} (child process of PID {parent})"),
                    (Some(name), None) => format!("\"{name}\" with PID {victim}"),
                    (None, None) => format!("with PID {victim}"),
                };
                match me.host.kill(victim, force) {
                    Ok(()) if force => me.outln(io, &format!("SUCCESS: The process {who} has been terminated.")),
                    Ok(()) => me.outln(io, &format!("SUCCESS: Sent termination signal to the process {who}.")),
                    Err(_) => {
                        me.errln(io, &format!("ERROR: The process {who} could not be terminated."));
                        me.errln(io, "Reason: Access is denied.");
                        code = code.max(1);
                    }
                }
            }
        }
    }
    done(me, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_names_match_with_or_without_exe() {
        assert!(matches("notepad.exe", "notepad"));
        assert!(matches("NOTEPAD", "notepad"));
        assert!(matches("note*", "notepad"));
        assert!(!matches("calc.exe", "notepad"));
    }

    #[test]
    fn a_tree_ends_the_children_first() {
        let p = |pid, parent| ProcessInfo { name: "x".into(), pid, parent, ..ProcessInfo::default() };
        let all = [p(1, 0), p(2, 1), p(3, 2), p(4, 1), p(5, 9)];
        assert_eq!(with_children(1, &all), vec![(3, Some(2)), (2, Some(1)), (4, Some(1)), (1, None)]);
    }
}
