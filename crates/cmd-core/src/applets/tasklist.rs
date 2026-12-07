//! `TASKLIST [/FO TABLE|LIST|CSV] [/NH] [/FI "filter"]...`: the host's processes in Windows'
//! layout. Filters: `IMAGENAME eq|ne name` (with or without `.exe`, a trailing `*` matches a
//! prefix) and `PID eq|ne n`.

use super::done;
use crate::argv::split_program_args;
use crate::builtins::grouped;
use crate::host::{Host, ProcessInfo};
use crate::interp::{Flow, Interpreter, Io};

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Table,
    List,
    Csv,
}

enum Filter {
    Image { name: String, equal: bool },
    Pid { pid: u32, equal: bool },
}

impl Filter {
    fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split_whitespace().collect();
        let [field, op, value @ ..] = parts.as_slice() else { return None };
        let equal = match op.to_ascii_lowercase().as_str() {
            "eq" => true,
            "ne" => false,
            _ => return None,
        };
        let value = value.join(" ");
        match field.to_ascii_uppercase().as_str() {
            "IMAGENAME" if !value.is_empty() => Some(Filter::Image { name: value.to_lowercase(), equal }),
            "PID" => Some(Filter::Pid { pid: value.parse().ok()?, equal }),
            _ => None,
        }
    }

    fn accepts(&self, p: &ProcessInfo) -> bool {
        match self {
            Filter::Image { name, equal } => {
                let own = p.name.to_lowercase();
                let with_exe = format!("{own}.exe");
                let hit = match name.strip_suffix('*') {
                    Some(prefix) => own.starts_with(prefix),
                    None => *name == own || *name == with_exe,
                };
                hit == *equal
            }
            Filter::Pid { pid, equal } => (p.pid == *pid) == *equal,
        }
    }
}

pub(super) fn tasklist<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut format = Format::Table;
    let mut header = true;
    let mut filters = Vec::new();
    let args = split_program_args(rest);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.to_ascii_uppercase().as_str() {
            "/NH" => header = false,
            "/FO" => {
                format = match it.next().map(|f| f.to_ascii_uppercase()).as_deref() {
                    Some("TABLE") => Format::Table,
                    Some("LIST") => Format::List,
                    Some("CSV") => Format::Csv,
                    _ => return invalid(me, io, "ERROR: Invalid argument/option - '/FO'."),
                }
            }
            "/FI" => match it.next().as_deref().and_then(Filter::parse) {
                Some(f) => filters.push(f),
                None => return invalid(me, io, "ERROR: The search filter cannot be recognized."),
            },
            // Remote systems and the extra columns are not available here.
            "/V" | "/SVC" | "/APPS" | "/M" => {}
            _ => return invalid(me, io, &format!("ERROR: Invalid argument/option - '{a}'.")),
        }
    }
    let mut processes: Vec<ProcessInfo> =
        me.host.processes().into_iter().filter(|p| filters.iter().all(|f| f.accepts(p))).collect();
    processes.sort_by_key(|p| p.pid);
    if processes.is_empty() {
        me.outln(io, "INFO: No tasks are running which match the specified criteria.");
        return done(me, 0);
    }
    let memory = |p: &ProcessInfo| format!("{} K", grouped(p.memory_kib));
    match format {
        Format::Table => {
            me.outln(io, "");
            if header {
                me.outln(io, "Image Name                     PID Session Name        Session#    Mem Usage");
                me.outln(io, "========================= ======== ================ =========== ============");
            }
            for p in &processes {
                let name: String = p.name.chars().take(25).collect();
                me.outln(io, &format!("{name:<25} {:>8} {:<16} {:>11} {:>12}", p.pid, "Console", 1, memory(p)));
            }
        }
        Format::Csv => {
            if header {
                me.outln(io, "\"Image Name\",\"PID\",\"Session Name\",\"Session#\",\"Mem Usage\"");
            }
            for p in &processes {
                me.outln(io, &format!("\"{}\",\"{}\",\"Console\",\"1\",\"{}\"", p.name, p.pid, memory(p)));
            }
        }
        Format::List => {
            for p in &processes {
                me.outln(io, "");
                me.outln(io, &format!("Image Name:   {}", p.name));
                me.outln(io, &format!("PID:          {}", p.pid));
                me.outln(io, "Session Name: Console");
                me.outln(io, "Session#:     1");
                me.outln(io, &format!("Mem Usage:    {}", memory(p)));
            }
        }
    }
    done(me, 0)
}

fn invalid<H: Host>(me: &mut Interpreter<H>, io: &Io, message: &str) -> Flow {
    me.errln(io, message);
    me.errln(io, "Type \"TASKLIST /?\" for usage.");
    done(me, 1)
}
