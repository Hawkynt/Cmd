//! `REG QUERY|ADD|DELETE|COPY|COMPARE|EXPORT|IMPORT|…` and `SETX` (cmd only), on the registry the host keeps (spec §7). `SETX`
//! writes `HKCU\Environment`, which later sessions start with. Texts, streams and ERRORLEVELs
//! recorded from Windows' `reg.exe` and `setx.exe`.

use std::io::Write;

use super::done;
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io, decode, decode_utf16};
use crate::registry::{Data, Hive, Key, KeyPath, REG_HEADER, REG_HEADER_ANSI, Registry, USER_ENVIRONMENT};

const DONE: &str = "The operation completed successfully.";
const CANCELED: &str = "The operation was canceled by the user.";
/// What a user without the backup privilege gets from the operations on hive files.
const NO_PRIVILEGE: &str = "ERROR: A required privilege is not held by the client.";
const OPERATIONS: [&str; 12] =
    ["QUERY", "ADD", "DELETE", "COPY", "SAVE", "LOAD", "UNLOAD", "RESTORE", "COMPARE", "EXPORT", "IMPORT", "FLAGS"];
const MISSING: &str = "ERROR: The system was unable to find the specified registry key or value.";
/// Where `SETX /M` keeps the machine's variables (the user's: [`USER_ENVIRONMENT`]).
const MACHINE_ENVIRONMENT: &str = "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";

/// The saved registry, or an empty one.
pub fn load<H: Host>(me: &Interpreter<H>) -> Registry {
    me.host.registry_load().map(|t| Registry::from_reg(&t)).unwrap_or_default()
}

fn save<H: Host>(me: &mut Interpreter<H>, io: &Io, registry: &Registry) -> bool {
    if me.host.registry_save(&registry.to_reg()).is_err() {
        me.errln(io, "ERROR: Access is denied.");
        return false;
    }
    true
}

/// The switches of a REG operation: `/v name`, `/ve`, `/t`, `/d`, `/s` (a separator for ADD, a
/// flag for QUERY), `/f`, `/va`.
#[derive(Default)]
struct Switches {
    value: Option<String>,
    all_values: bool,
    type_name: Option<String>,
    data: Option<String>,
    separator: Option<String>,
    recurse: bool,
    force: bool,
}

fn syntax_error<H: Host>(me: &mut Interpreter<H>, io: &Io, usage: &str) -> Flow {
    refuse(me, io, "ERROR: Invalid syntax.", usage)
}

/// An error about the command line, with the operation whose help explains it.
fn refuse<H: Host>(me: &mut Interpreter<H>, io: &Io, error: &str, usage: &str) -> Flow {
    fail(me, io, error);
    me.errln(io, &format!("Type \"{usage} /?\" for usage."));
    done(me, 1)
}

fn fail<H: Host>(me: &mut Interpreter<H>, io: &Io, error: &str) -> Flow {
    me.errln(io, error);
    done(me, 1)
}

fn succeed<H: Host>(me: &mut Interpreter<H>, io: &Io) -> Flow {
    me.outln(io, DONE);
    done(me, 0)
}

const BAD_KEY: &str = "ERROR: Invalid key name.";

/// `/reg:32` and `/reg:64` choose a view; there is only one.
fn is_view(arg: &str) -> bool {
    arg.eq_ignore_ascii_case("/reg:32") || arg.eq_ignore_ascii_case("/reg:64")
}

pub fn reg<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut args = split_program_args(rest);
    if args.is_empty() {
        return syntax_error(me, io, "REG");
    }
    let op = args.remove(0);
    let op_upper = op.to_ascii_uppercase();
    if !OPERATIONS.contains(&op_upper.as_str()) {
        return refuse(me, io, &format!("ERROR: Invalid Argument/Option - '{op}'."), "REG");
    }
    let usage = format!("REG {op_upper}");
    args.retain(|a| !is_view(a));
    match op_upper.as_str() {
        "IMPORT" => return import(me, io, &args),
        "EXPORT" => return export(me, io, &args),
        "COPY" => return copy(me, io, &args),
        "COMPARE" => return compare(me, io, &args),
        "SAVE" | "RESTORE" | "LOAD" | "UNLOAD" | "FLAGS" => return hive_operation(me, io, &op_upper, &args),
        _ => {}
    }
    let Some(key_text) = args.first() else { return syntax_error(me, io, &usage) };
    let Some(path) = KeyPath::parse(key_text) else { return refuse(me, io, BAD_KEY, &usage) };
    let mut sw = Switches::default();
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        let lower = arg.to_ascii_lowercase();
        match lower.as_str() {
            "/v" => sw.value = Some(rest.next().cloned().unwrap_or_default()),
            "/ve" => sw.value = Some(String::new()),
            "/va" => sw.all_values = true,
            "/t" => sw.type_name = rest.next().cloned(),
            "/d" => sw.data = rest.next().cloned(),
            "/s" if op_upper == "ADD" => sw.separator = rest.next().cloned(),
            "/s" => sw.recurse = true,
            "/f" => sw.force = true,
            _ => return syntax_error(me, io, &usage),
        }
    }
    match op_upper.as_str() {
        "QUERY" => query(me, io, &path, &sw),
        "ADD" => add(me, io, &path, &sw, &usage),
        _ => delete(me, io, &path, &sw),
    }
}

/// `EXPORT key file [/y]`: the subtree as UTF-16 `.reg` text.
fn export<H: Host>(me: &mut Interpreter<H>, io: &Io, args: &[String]) -> Flow {
    const USAGE: &str = "REG EXPORT";
    let (key, file, overwrite) = match args {
        [key, file] => (key, file, false),
        [key, file, yes] if yes.eq_ignore_ascii_case("/y") => (key, file, true),
        _ => return syntax_error(me, io, USAGE),
    };
    let Some(path) = KeyPath::parse(key) else { return refuse(me, io, BAD_KEY, USAGE) };
    let Some(text) = load(me).export(&path) else { return fail(me, io, MISSING) };
    let to = me.abs(file);
    if !overwrite
        && me.host.metadata(&to).is_some()
        && ask(me, io, &format!("File {file} already exists. Overwrite (Yes/No)?"), "YN") != Some('Y')
    {
        me.outln(io, CANCELED);
        return done(me, 0);
    }
    let bytes: Vec<u8> = std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    let written = me.host.create_file(&to, false).and_then(|mut f| f.write_all(&bytes));
    if written.is_err() {
        return fail(me, io, "ERROR: Unable to write to the file. There may be a disk or file system error.");
    }
    succeed(me, io)
}

/// `.reg` text in either of its encodings: UTF-16 with its mark, or bytes.
fn reg_text(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xff, 0xfe]) {
        Some(wide) => decode_utf16(wide),
        None => decode(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)),
    }
}

/// `IMPORT file`: merges a `.reg` file.
fn import<H: Host>(me: &mut Interpreter<H>, io: &Io, args: &[String]) -> Flow {
    let [file] = args else { return syntax_error(me, io, "REG IMPORT") };
    let Ok(bytes) = me.host.read_file(&me.abs(file)) else {
        return fail(me, io, "ERROR: Error opening the file. There may be a disk or file system error.");
    };
    let text = reg_text(&bytes);
    if !text.lines().next().is_some_and(|l| [REG_HEADER, REG_HEADER_ANSI].contains(&l.trim_end())) {
        return fail(me, io, "ERROR: The specified file is not a registry file. You can import only registry files.");
    }
    let mut registry = load(me);
    registry.merge_reg(&text);
    if save(me, io, &registry) { succeed(me, io) } else { done(me, 1) }
}

/// The two keys COPY and COMPARE start with, or the refusal.
fn two_keys<H: Host>(
    me: &mut Interpreter<H>,
    io: &Io,
    args: &[String],
    usage: &str,
) -> Result<(KeyPath, KeyPath), Flow> {
    let [from, to, ..] = args else { return Err(syntax_error(me, io, usage)) };
    match (KeyPath::parse(from), KeyPath::parse(to)) {
        (Some(from), Some(to)) => Ok((from, to)),
        _ => Err(refuse(me, io, BAD_KEY, usage)),
    }
}

fn same_key(a: &KeyPath, b: &KeyPath) -> bool {
    a.display().eq_ignore_ascii_case(&b.display())
}

/// `COPY key1 key2 [/s] [/f]`: the values, with `/s` the subkeys too; what only the target has stays.
fn copy<H: Host>(me: &mut Interpreter<H>, io: &Io, args: &[String]) -> Flow {
    const USAGE: &str = "REG COPY";
    let (recurse, mut force) = (has(args, "/s"), has(args, "/f"));
    if args.iter().skip(2).any(|a| !["/s", "/f"].contains(&a.to_ascii_lowercase().as_str())) {
        return syntax_error(me, io, USAGE);
    }
    let (from, to) = match two_keys(me, io, args, USAGE) {
        Ok(keys) => keys,
        Err(flow) => return flow,
    };
    if same_key(&from, &to) {
        return refuse(me, io, "ERROR: The registry entry cannot be copied onto itself.", USAGE);
    }
    let mut registry = load(me);
    // A copy into the source's own subtree takes the source as it was.
    let Some(source) = registry.key(&from).cloned() else { return fail(me, io, MISSING) };
    let mut pending = vec![(from, to, source)];
    while let Some((from, to, source)) = pending.pop() {
        registry.create_key(&to);
        for (name, data) in &source.values {
            if !force && registry.key(&to).is_some_and(|k| k.value(name).is_some()) {
                let value = from.names.iter().chain([name]).cloned().collect::<Vec<_>>().join("\\");
                match ask(me, io, &format!("Value {value} exists. Overwrite (Yes/No/All)? "), "YNA") {
                    Some('Y') => {}
                    Some('A') => force = true,
                    _ => continue,
                }
            }
            registry.create_key(&to).0.set_value(name, data.clone());
        }
        if recurse {
            let below = source.subkeys.into_iter().rev();
            pending.extend(below.map(|sub| (from.child(&sub.name), to.child(&sub.name), sub)));
        }
    }
    if save(me, io, &registry) { succeed(me, io) } else { done(me, 1) }
}

fn has(args: &[String], switch: &str) -> bool {
    args.iter().any(|a| a.eq_ignore_ascii_case(switch))
}

/// What COMPARE lists.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Show {
    same: bool,
    different: bool,
}

/// `COMPARE key1 key2 [/v name | /ve] [/s] [/oa | /od | /os | /on]`: ERRORLEVEL 2 on a difference.
fn compare<H: Host>(me: &mut Interpreter<H>, io: &Io, args: &[String]) -> Flow {
    const USAGE: &str = "REG COMPARE";
    let (mut value, mut recurse, mut show) = (None, false, None);
    let mut rest = args.iter().skip(2);
    while let Some(arg) = rest.next() {
        let mut output = |same, different| show.replace(Show { same, different }).is_none();
        let valid = match arg.to_ascii_lowercase().as_str() {
            "/v" => {
                value = rest.next().cloned();
                value.is_some()
            }
            "/ve" => {
                value = Some(String::new());
                true
            }
            "/s" => {
                recurse = true;
                true
            }
            "/oa" => output(true, true),
            "/od" => output(false, true),
            "/os" => output(true, false),
            "/on" => output(false, false),
            _ => false,
        };
        if !valid {
            return syntax_error(me, io, USAGE);
        }
    }
    let (left, right) = match two_keys(me, io, args, USAGE) {
        Ok(keys) => keys,
        Err(flow) => return flow,
    };
    if same_key(&left, &right) {
        return fail(me, io, "ERROR: The registry entry is being compared with itself.");
    }
    let registry = load(me);
    let (Some(mut a), Some(mut b)) = (registry.key(&left).cloned(), registry.key(&right).cloned()) else {
        return fail(me, io, MISSING);
    };
    if let Some(name) = &value {
        if a.value(name).is_none() || b.value(name).is_none() {
            return fail(me, io, MISSING);
        }
        for key in [&mut a, &mut b] {
            key.values.retain(|(n, _)| n.eq_ignore_ascii_case(name));
        }
    }
    let show = show.unwrap_or(Show { same: false, different: true });
    let mut lines = Vec::new();
    let identical = compare_keys((&left, &a), (&right, &b), recurse, show, &mut lines);
    for line in lines {
        me.outln(io, &line);
    }
    me.outln(io, "");
    me.outln(io, if identical { "Result Compared:  Identical" } else { "Result Compared:  Different" });
    me.outln(io, DONE);
    done(me, if identical { 0 } else { 2 })
}

/// Lists how two keys differ (`<` the first's, `>` the second's, `=` both); true when they do not.
fn compare_keys(
    (left, a): (&KeyPath, &Key),
    (right, b): (&KeyPath, &Key),
    recurse: bool,
    show: Show,
    lines: &mut Vec<String>,
) -> bool {
    let mut identical = true;
    let mut different = |lines: &mut Vec<String>, line: String| {
        identical = false;
        if show.different {
            lines.push(line);
        }
    };
    let value = |mark: char, path: &KeyPath, name: &str, data: &Data| {
        let name = if name.is_empty() { "(Default)" } else { name };
        format!("{mark} Value: {}  {name} {} {}", path.display(), data.type_name(), data.display())
    };
    // What both have comes first, then what only the one or the other has.
    for (name, data) in &a.values {
        match b.value(name) {
            Some(other) if other != data => {
                different(lines, value('<', left, name, data));
                different(lines, value('>', right, name, other));
            }
            Some(_) if show.same => lines.push(value('=', left, name, data)),
            _ => {}
        }
    }
    for (name, data) in a.values.iter().filter(|(name, _)| b.value(name).is_none()) {
        different(lines, value('<', left, name, data));
    }
    for (name, data) in b.values.iter().filter(|(name, _)| a.value(name).is_none()) {
        different(lines, value('>', right, name, data));
    }
    if !recurse {
        return identical;
    }
    let find = |list: &[Key], name: &str| list.iter().position(|k| k.name.eq_ignore_ascii_case(name));
    for sub in &a.subkeys {
        let path = left.child(&sub.name);
        match find(&b.subkeys, &sub.name) {
            Some(n) => {
                if show.same {
                    lines.push(format!("= Key: {}", path.display()));
                }
                let other = &b.subkeys[n];
                identical &= compare_keys((&path, sub), (&right.child(&other.name), other), true, show, lines);
            }
            None => {
                identical = false;
                if show.different {
                    lines.push(format!("< Key: {}", path.display()));
                }
            }
        }
    }
    for sub in b.subkeys.iter().filter(|sub| find(&a.subkeys, &sub.name).is_none()) {
        identical = false;
        if show.different {
            lines.push(format!("> Key: {}", right.child(&sub.name).display()));
        }
    }
    identical
}

/// `SAVE`, `RESTORE`, `LOAD`, `UNLOAD` work on binary hive files and `FLAGS` on the virtualization
/// of old programs: they answer as they answer a user without the privilege.
fn hive_operation<H: Host>(me: &mut Interpreter<H>, io: &Io, op: &str, args: &[String]) -> Flow {
    let usage = format!("REG {op}");
    let enough = if op == "UNLOAD" { 1 } else { 2 };
    if args.len() < enough {
        return syntax_error(me, io, &usage);
    }
    let Some(path) = KeyPath::parse(&args[0]) else { return refuse(me, io, BAD_KEY, &usage) };
    match op {
        "LOAD" | "UNLOAD" if !matches!(path.hive, Hive::LocalMachine | Hive::Users) => {
            refuse(me, io, "ERROR: The root key must be HKLM or HKU for LOAD/UNLOAD.", &usage)
        }
        "SAVE" | "RESTORE" if load(me).key(&path).is_none() => fail(me, io, MISSING),
        "FLAGS" => {
            let software = path.hive == Hive::LocalMachine
                && path.names.first().is_some_and(|n| n.eq_ignore_ascii_case("Software"));
            if !software {
                let error = "ERROR: This operation can only be performed on subkeys of HKLM\\Software.";
                return refuse(me, io, error, &usage);
            }
            fail(me, io, NO_PRIVILEGE)
        }
        _ => fail(me, io, NO_PRIVILEGE),
    }
}

/// `    name    TYPE    data`, the default value shown as `(Default)`.
fn value_line(name: &str, data: &Data) -> String {
    let name = if name.is_empty() { "(Default)" } else { name };
    format!("    {name}    {}    {}", data.type_name(), data.display())
}

fn query<H: Host>(me: &mut Interpreter<H>, io: &Io, path: &KeyPath, sw: &Switches) -> Flow {
    let registry = load(me);
    let Some(key) = registry.key(path) else {
        me.errln(io, MISSING);
        return done(me, 1);
    };
    me.outln(io, "");
    if let Some(name) = &sw.value {
        // reg.exe frames the answer with empty lines even when there is none.
        let found = key.value(name).cloned();
        if let Some(data) = &found {
            me.outln(io, &path.display());
            me.outln(io, &value_line(name, data));
        }
        me.outln(io, "");
        if found.is_none() {
            me.errln(io, MISSING);
            return done(me, 1);
        }
        return done(me, 0);
    }
    if sw.recurse {
        show_tree(me, io, path, key);
    } else {
        show_values(me, io, path, key);
        for sub in &key.subkeys {
            me.outln(io, &path.child(&sub.name).display());
        }
    }
    done(me, 0)
}

/// A key's header and values followed by an empty line, when it has values.
fn show_values<H: Host>(me: &mut Interpreter<H>, io: &Io, path: &KeyPath, key: &Key) {
    if key.values.is_empty() {
        return;
    }
    me.outln(io, &path.display());
    for (name, data) in &key.values {
        me.outln(io, &value_line(name, data));
    }
    me.outln(io, "");
}

/// `/S`: every key below, each with its values.
fn show_tree<H: Host>(me: &mut Interpreter<H>, io: &Io, path: &KeyPath, key: &Key) {
    show_values(me, io, path, key);
    for sub in &key.subkeys {
        let child = path.child(&sub.name);
        if sub.values.is_empty() {
            me.outln(io, &child.display());
        }
        show_tree(me, io, &child, sub);
    }
}

fn add<H: Host>(me: &mut Interpreter<H>, io: &Io, path: &KeyPath, sw: &Switches, usage: &str) -> Flow {
    if path.names.is_empty() {
        return refuse(me, io, BAD_KEY, usage);
    }
    let type_name = sw.type_name.clone().unwrap_or_else(|| "REG_SZ".into());
    let separator = sw.separator.clone().unwrap_or_else(|| "\\0".into());
    let Some(data) = Data::parse(&type_name, sw.data.as_deref().unwrap_or(""), &separator) else {
        return syntax_error(me, io, usage);
    };
    let mut registry = load(me);
    // Without /v or /ve the key gets an empty default value.
    let name = sw.value.clone().unwrap_or_default();
    let exists = registry.key(path).is_some_and(|k| k.value(&name).is_some());
    if exists && !sw.force && !agrees(me, io, &format!("Value {name} exists, overwrite(Yes/No)? ")) {
        me.outln(io, CANCELED);
        return done(me, 0);
    }
    registry.create_key(path).0.set_value(&name, data);
    if !save(me, io, &registry) {
        return done(me, 1);
    }
    me.outln(io, DONE);
    done(me, 0)
}

fn delete<H: Host>(me: &mut Interpreter<H>, io: &Io, path: &KeyPath, sw: &Switches) -> Flow {
    let mut registry = load(me);
    let Some(key) = registry.key(path) else {
        me.errln(io, MISSING);
        return done(me, 1);
    };
    // Only a refused key is no error.
    let cancel = |me: &mut Interpreter<H>, code: i32| {
        me.outln(io, CANCELED);
        done(me, code)
    };
    if let Some(name) = &sw.value {
        let shown = if name.is_empty() { "(Default)" } else { name };
        // The question comes before the look whether there is such a value.
        let exists = key.value(name).is_some();
        if !sw.force && !agrees(me, io, &format!("Delete the registry value {shown} (Yes/No)? ")) {
            return cancel(me, 1);
        }
        if !exists {
            return fail(me, io, MISSING);
        }
        registry.key_mut(path).expect("found above").remove_value(name);
    } else if sw.all_values {
        let question = format!("Delete all values under the registry key {} (Yes/No)? ", path.display());
        if !sw.force && !agrees(me, io, &question) {
            return cancel(me, 1);
        }
        registry.key_mut(path).expect("found above").values.clear();
    } else {
        if path.names.is_empty() {
            return refuse(me, io, BAD_KEY, "REG DELETE");
        }
        let question = format!("Permanently delete the registry key {} (Yes/No)? ", path.display());
        if !sw.force && !agrees(me, io, &question) {
            return cancel(me, 0);
        }
        registry.remove_key(path);
    }
    if save(me, io, &registry) { succeed(me, io) } else { done(me, 1) }
}

fn agrees<H: Host>(me: &mut Interpreter<H>, io: &Io, question: &str) -> bool {
    ask(me, io, question, "YN") == Some('Y')
}

/// Asks until a line starts with one of `choices`; `None` at the end of input. The answer is not
/// echoed, so without a console the next text follows the question.
fn ask<H: Host>(me: &mut Interpreter<H>, io: &Io, question: &str, choices: &str) -> Option<char> {
    loop {
        me.out(io, question);
        let line = me.read_line(io)?;
        let answer = line.chars().next().map(|c| c.to_ascii_uppercase());
        if let Some(c) = answer.filter(|c| choices.contains(*c)) {
            return Some(c);
        }
    }
}

/// `SETX name value [/M]`: saves a variable for later sessions; the current one keeps its own.
pub fn setx<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let mut machine = false;
    let mut words = Vec::new();
    for arg in split_program_args(rest) {
        if arg.eq_ignore_ascii_case("/m") {
            machine = true;
        } else {
            words.push(arg);
        }
    }
    let [name, value] = words.as_slice() else {
        me.errln(io, "ERROR: Invalid syntax.");
        me.errln(io, "Type \"SETX /?\" for usage.");
        return done(me, 1);
    };
    let path = KeyPath::parse(if machine { MACHINE_ENVIRONMENT } else { USER_ENVIRONMENT }).expect("a valid key");
    let data = if value.contains('%') { Data::ExpandSz(value.clone()) } else { Data::Sz(value.clone()) };
    let mut registry = load(me);
    registry.create_key(&path).0.set_value(name, data);
    if !save(me, io, &registry) {
        return done(me, 1);
    }
    me.outln(io, "");
    me.outln(io, "SUCCESS: Specified value was saved.");
    done(me, 0)
}
