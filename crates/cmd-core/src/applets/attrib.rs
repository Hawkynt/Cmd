//! `ATTRIB [+R|-R] [+A|-A] [+S|-S] [+H|-H] [path] [/S [/D]]`. The listing follows Wine's `attrib`
//! (LGPL-2.1-or-later): eight flag columns - `A` 0, `S` 1, `H` 4, `R` 5 - then five blanks and the
//! full path.

use super::done;
use crate::argv::split_program_args;
use crate::host::{Attributes, DirEntry, Host};
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

/// The flag columns of one entry.
pub fn flags(info: &crate::host::FileInfo) -> String {
    let mut f = [b' '; 8];
    if info.archive {
        f[0] = b'A';
    }
    if info.system {
        f[1] = b'S';
    }
    if info.hidden {
        f[4] = b'H';
    }
    if info.readonly {
        f[5] = b'R';
    }
    String::from_utf8_lossy(&f).into_owned()
}

#[derive(Default)]
struct Change {
    set: Attributes,
    clear: Attributes,
}

impl Change {
    fn is_empty(&self) -> bool {
        self.set == Attributes::default() && self.clear == Attributes::default()
    }
    fn apply(&self, info: &crate::host::FileInfo) -> Attributes {
        let pick = |now: bool, set: bool, clear: bool| (now || set) && !clear;
        Attributes {
            readonly: pick(info.readonly, self.set.readonly, self.clear.readonly),
            hidden: pick(info.hidden, self.set.hidden, self.clear.hidden),
            system: pick(info.system, self.set.system, self.clear.system),
            archive: pick(info.archive, self.set.archive, self.clear.archive),
        }
    }
}

pub fn attrib<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut change = Change::default();
    let (mut recurse, mut dirs) = (false, false);
    let mut specs = Vec::new();
    for arg in split_program_args(rest) {
        let mut chars = arg.chars();
        match (chars.next(), chars.next().map(|c| c.to_ascii_uppercase()), chars.next()) {
            (Some(sign @ ('+' | '-')), Some(letter @ ('R' | 'A' | 'S' | 'H')), None) => {
                let target = if sign == '+' { &mut change.set } else { &mut change.clear };
                match letter {
                    'R' => target.readonly = true,
                    'A' => target.archive = true,
                    'S' => target.system = true,
                    _ => target.hidden = true,
                }
            }
            (Some('/'), Some('S'), None) => recurse = true,
            (Some('/'), Some('D'), None) => dirs = true,
            _ => specs.push(arg),
        }
    }
    if specs.is_empty() {
        specs.push("*".into());
    }
    let mut code = 0;
    for spec in specs {
        let full = me.abs(&spec);
        let (dir, pattern) = match me.host.metadata(&full) {
            Some(m) if m.is_dir && !recurse => (winpath::parent(&full), winpath::file_name(&full).to_string()),
            Some(m) if m.is_dir => (full.clone(), "*".to_string()),
            _ => (winpath::parent(&full), winpath::file_name(&full).to_string()),
        };
        let mut found = false;
        walk(me, &dir, &pattern, recurse, dirs, &change, io, &mut found);
        if !found {
            me.errln(io, &format!("File not found - {full}"));
            code = 1;
        }
    }
    done(me, code)
}

#[allow(clippy::too_many_arguments)]
fn walk<H: Host>(
    me: &mut Interpreter<H>,
    dir: &str,
    pattern: &str,
    recurse: bool,
    dirs: bool,
    change: &Change,
    io: &Io,
    found: &mut bool,
) {
    let mut entries: Vec<DirEntry> = me.host.read_dir(dir).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    for e in &entries {
        // A directory takes part when /D asks for it, or when it is named without wildcards.
        let skip_dir = e.info.is_dir && !dirs && winpath::has_wildcard(pattern);
        if skip_dir || !winpath::wildcard_match(pattern, &e.name) {
            continue;
        }
        *found = true;
        let path = winpath::join(dir, &e.name);
        if change.is_empty() {
            me.outln(io, &format!("{}     {path}", flags(&e.info)));
        } else if me.host.set_attributes(&path, change.apply(&e.info)).is_err() {
            me.errln(io, &format!("Access denied - {path}"));
        }
    }
    if recurse {
        for e in entries.iter().filter(|e| e.info.is_dir) {
            walk(me, &winpath::join(dir, &e.name), pattern, recurse, dirs, change, io, found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::FileInfo;

    #[test]
    fn flags_take_wines_columns() {
        let info = FileInfo { archive: true, readonly: true, ..Default::default() };
        assert_eq!(flags(&info), "A    R  ");
        let info = FileInfo { system: true, hidden: true, ..Default::default() };
        assert_eq!(flags(&info), " S  H   ");
    }
}
