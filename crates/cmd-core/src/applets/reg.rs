//! `REG QUERY|ADD|DELETE` and `SETX` (cmd only), on the registry the host keeps (spec §7). `SETX`
//! writes `HKCU\Environment`, which later sessions start with. Texts, streams and ERRORLEVELs
//! recorded from Windows' `reg.exe` and `setx.exe`.

use super::{ask_yes_no, done};
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io};
use crate::registry::{Data, Key, KeyPath, Registry, USER_ENVIRONMENT};

const DONE: &str = "The operation completed successfully.";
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
    me.errln(io, "ERROR: Invalid syntax.");
    me.errln(io, &format!("Type \"{usage} /?\" for usage."));
    done(me, 1)
}

pub fn reg<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let Some(op) = args.first() else { return syntax_error(me, io, "REG") };
    let op_upper = op.to_ascii_uppercase();
    if !["QUERY", "ADD", "DELETE"].contains(&op_upper.as_str()) {
        me.errln(io, &format!("ERROR: Invalid Argument/Option - '{op}'."));
        me.errln(io, "Type \"REG /?\" for usage.");
        return done(me, 1);
    }
    let usage = format!("REG {op_upper}");
    let Some(key_text) = args.get(1) else { return syntax_error(me, io, &usage) };
    let Some(path) = KeyPath::parse(key_text) else {
        me.errln(io, "ERROR: Invalid key name.");
        me.errln(io, &format!("Type \"{usage} /?\" for usage."));
        return done(me, 1);
    };
    let mut sw = Switches::default();
    let mut rest = args[2..].iter();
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
        me.errln(io, "ERROR: Invalid key name.");
        me.errln(io, &format!("Type \"{usage} /?\" for usage."));
        return done(me, 1);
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
    if exists && sw.value.is_some() && !sw.force {
        let shown = if name.is_empty() { "(Default)" } else { &name };
        if !ask_yes_no_words(me, io, &format!("Value {shown} exists, overwrite(Yes/No)? ")) {
            me.outln(io, "The operation was canceled by the user.");
            return done(me, 0);
        }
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
    if let Some(name) = &sw.value {
        if key.value(name).is_none() {
            me.errln(io, MISSING);
            return done(me, 1);
        }
        let shown = if name.is_empty() { "(Default)" } else { name };
        if !sw.force && !ask_yes_no_words(me, io, &format!("Delete the registry value {shown} (Yes/No)? ")) {
            me.outln(io, "The operation was canceled by the user.");
            return done(me, 0);
        }
        registry.key_mut(path).expect("found above").remove_value(name);
    } else if sw.all_values {
        if !sw.force && !ask_yes_no_words(me, io, "Delete all values under the registry key (Yes/No)? ") {
            me.outln(io, "The operation was canceled by the user.");
            return done(me, 0);
        }
        registry.key_mut(path).expect("found above").values.clear();
    } else {
        if path.names.is_empty() {
            me.errln(io, "ERROR: Invalid key name.");
            me.errln(io, "Type \"REG DELETE /?\" for usage.");
            return done(me, 1);
        }
        let question = format!("Permanently delete the registry key {} (Yes/No)? ", path.display());
        if !sw.force && !ask_yes_no_words(me, io, &question) {
            me.outln(io, "The operation was canceled by the user.");
            return done(me, 0);
        }
        registry.remove_key(path);
    }
    if !save(me, io, &registry) {
        return done(me, 1);
    }
    me.outln(io, DONE);
    done(me, 0)
}

/// reg.exe's `(Yes/No)?`: a line whose first letter decides.
fn ask_yes_no_words<H: Host>(me: &mut Interpreter<H>, io: &Io, question: &str) -> bool {
    if matches!(io.stdin, crate::host::Source::Console) {
        return ask_yes_no(me, io, question);
    }
    me.out(io, question);
    let answer = me.read_line(io).unwrap_or_default();
    me.outln(io, "");
    answer.trim_start().starts_with(['y', 'Y'])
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
