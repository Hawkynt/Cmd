//! `cmd`: the command line of cmd.exe, plus `cmd script.bat args…` for running a batch file
//! directly. Started as `command` (or `command.com`) it behaves like COMMAND.COM.

mod console;
mod desktop;
mod dosattrib;
mod download;
mod drives;
mod formatting;
#[cfg(not(windows))]
mod glob;
#[cfg(unix)]
mod identity;
mod interrupt;
mod keys;
// The Windows console edits lines itself.
#[cfg(unix)]
mod lineedit;
mod media;
mod mkfs;
#[cfg(unix)]
mod netaction;
mod os_host;
mod os_version;
#[cfg(unix)]
mod ping;
mod processes;
mod shellenv;
mod sysinfo;
#[cfg(not(windows))]
mod unc;
mod update;
mod volumes;

use std::path::Path;

use cmd_core::argv::quote_arg;
use cmd_core::{Dialect, Environment, Interpreter, Options};

use drives::DriveMap;
use os_host::OsHost;

const HELP: &str = "Starts a new instance of the command interpreter.

CMD [/C | /K] [/Q] [/D] [/P] [/E:ON | /E:OFF] [/V:ON | /V:OFF] [command]
CMD script.bat [arguments]
CMD --shell-init bash|zsh|sh|fish
CMD --update [--channel stable|nightly] [--force] [--no-link]
CMD --update-from-source [--no-link]

/C      Carries out the command specified by string and then terminates
/K      Carries out the command specified by string but remains
/Q      Turns echo off
/D      Ignored (there is no AutoRun)
/P      Boots like MS-DOS 6: CONFIG.SYS (menu, SET lines) and AUTOEXEC.BAT from C:\\
        (or the CONFIG.SYS named by CMD_CONFIG), then the prompt
/E:ON   Enable command extensions (default for cmd)
/E:OFF  Disable command extensions (default for command)
/V:ON   Enable delayed environment variable expansion using ! as delimiter
/V:OFF  Disable delayed environment expansion (default)
--shell-init  Prints a shell function `cmd` for the startup file of a Unix shell, so that what a
        batch file SETs and where it CDs stays in the calling shell, as on Windows:
        eval \"$(cmd --shell-init bash)\"   or   cmd --shell-init fish | source
--update  Installs the newest release from GitHub over this cmd when it is newer (update.sh)
--update-from-source  Clones the repository, builds it and installs it over this cmd (install.sh)

Drive letters map to host directories: Z: is / unless CMD_DRIVES says otherwise
(e.g. CMD_DRIVES=\"C=/home/me/c;D=/mnt/data\"). Windows programs (.exe) are run
through CMD_EXE_RUNNER when it is set (e.g. CMD_EXE_RUNNER=wine).";

enum Mode {
    Interactive,
    Run(String),
    Keep(String),
    Script(String, String),
    /// `/P`: boot like MS-DOS 6 (`CONFIG.SYS`, `AUTOEXEC.BAT`, the prompt).
    Boot,
}

fn main() {
    // Every CALL nests a frame on the native stack; give the interpreter room for cmd's own limit.
    let worker = std::thread::Builder::new().stack_size(256 << 20).spawn(run).expect("interpreter thread");
    std::process::exit(worker.join().unwrap_or(255));
}

/// How a parent cmd hands this interpreter its raw command line on a host whose processes get split
/// arguments (see `OsHost::start`): `cmd --raw-args "<line>"`.
pub const RAW_ARGS: &str = "--raw-args";

/// On Windows a process gets its command line as one string, which cmd.exe reads as written (a
/// trailing blank of `/c echo x ` included): everything after the program name.
#[cfg(windows)]
fn windows_command_line() -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCommandLineW() -> *const u16;
    }
    // SAFETY: GetCommandLineW returns the process's NUL-terminated command line, which stays valid
    // and unchanged for the life of the process; it is read up to its terminator only.
    let line = unsafe {
        let p = GetCommandLineW();
        if p.is_null() {
            return None;
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    };
    // The program name ends at its closing quote, or unquoted at the first blank.
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.find('"').map_or("", |i| &quoted[i + 1..]),
        None => line.find([' ', '\t']).map_or("", |i| &line[i..]),
    };
    Some(rest.to_string())
}

/// Elsewhere a process gets split arguments; a parent cmd passes the raw line with [`RAW_ARGS`].
#[cfg(not(windows))]
fn windows_command_line() -> Option<String> {
    None
}

/// The words of a raw command line (quotes group and are dropped) with where each ends in it.
fn raw_words(line: &str) -> Vec<(String, usize, usize)> {
    let mut words = Vec::new();
    let mut chars = line.char_indices().peekable();
    loop {
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        let Some(&(start, _)) = chars.peek() else { break };
        let (mut word, mut quoted, mut end) = (String::new(), false, line.len());
        while let Some(&(i, c)) = chars.peek() {
            if c.is_whitespace() && !quoted {
                end = i;
                break;
            }
            chars.next();
            if c == '"' {
                quoted = !quoted;
            } else {
                word.push(c);
            }
        }
        words.push((word, start, end));
    }
    words
}

fn run() -> i32 {
    let mut argv: Vec<String> = std::env::args().collect();
    // With a raw command line the switches come from its words, and /C, /K or a script take the rest
    // of the line exactly as written, as cmd.exe takes it.
    let mut raw: Option<(String, Vec<(usize, usize)>)> = None;
    let line = if argv.len() == 3 && argv[1] == RAW_ARGS { argv.pop() } else { windows_command_line() };
    if let Some(line) = line {
        argv.truncate(1);
        let words = raw_words(&line);
        argv.extend(words.iter().map(|(w, _, _)| w.clone()));
        let spans = std::iter::once((0, 0)).chain(words.iter().map(|&(_, s, e)| (s, e))).collect();
        raw = Some((line, spans));
    }
    // The text after argument `i`, and argument `i` itself from byte `skip` on.
    let tail = |argv: &[String], i: usize| match &raw {
        Some((line, spans)) => line[spans[i].1..].trim_start().to_string(),
        None => join_args(&argv[i + 1..]),
    };
    let from = |argv: &[String], i: usize, skip: usize| match &raw {
        Some((line, spans)) => line[spans[i].0 + skip..].to_string(),
        None => {
            let mut text = argv[i][skip..].to_string();
            if i + 1 < argv.len() {
                text.push(' ');
                text.push_str(&join_args(&argv[i + 1..]));
            }
            text
        }
    };
    let name = argv
        .first()
        .map(|a| Path::new(a).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default())
        .unwrap_or_default();
    let mut options = Options {
        dialect: if name == "command" { Dialect::Command } else { Dialect::Cmd },
        command_line: argv.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" "),
        ..Options::default()
    };
    options.extensions = options.dialect == Dialect::Cmd;

    let mut mode = Mode::Interactive;
    let mut i = 1;
    while i < argv.len() {
        let a = &argv[i];
        let upper = a.to_uppercase();
        let rest = || tail(&argv, i);
        match upper.as_str() {
            "/C" | "-C" => {
                mode = Mode::Run(rest());
                break;
            }
            "/K" => {
                mode = Mode::Keep(rest());
                break;
            }
            "/Q" => options.echo = false,
            "/P" => mode = Mode::Boot,
            "/E:ON" | "/X" => options.extensions = true,
            "/E:OFF" | "/Y" => options.extensions = false,
            "/V:ON" => options.delayed = true,
            "/V:OFF" => options.delayed = false,
            "/?" | "-H" | "--HELP" => {
                println!("{HELP}");
                return 0;
            }
            "--SHELL-INIT" => {
                let shell = argv.get(i + 1).map(String::as_str).unwrap_or("sh");
                let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or("cmd".into());
                return match shellenv::init_script(shell, &exe) {
                    Some(text) => {
                        print!("{text}");
                        0
                    }
                    None => {
                        eprintln!("cmd: no shell integration for {shell} (bash, zsh, sh, fish)");
                        1
                    }
                };
            }
            "--UPDATE" => return update::run(update::Source::Release, &argv[i + 1..]),
            "--UPDATE-FROM-SOURCE" => return update::run(update::Source::Repository, &argv[i + 1..]),
            "--VERSION" => {
                println!("cmd {}", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            _ if upper.starts_with("/C") && upper.len() > 2 => {
                // `/Cecho hi`
                mode = Mode::Run(from(&argv, i, 2));
                break;
            }
            _ if a.starts_with('/') && a.len() <= 6 && !Path::new(a).exists() => {} // /D /A /U /S /T:fg …
            _ => {
                mode = Mode::Script(a.clone(), tail(&argv, i));
                break;
            }
        }
        i += 1;
    }

    let home = if cfg!(windows) { None } else { std::env::var_os("HOME").map(std::path::PathBuf::from) };
    let media = if cfg!(windows) { Default::default() } else { media::detect_media() };
    // Windows has real drive letters: nothing to mount there.
    let mounter: Box<dyn media::Mounter> =
        if cfg!(windows) { Box::new(media::Nothing) } else { Box::new(media::System) };
    let drives = DriveMap::new(home.as_deref(), &media, std::env::var("CMD_DRIVES").ok().as_deref(), mounter);
    let cwd = std::env::current_dir().map(|p| drives.to_windows(&p)).unwrap_or_else(|_| "Z:\\".into());
    let env = initial_environment(&drives);
    let mut host = OsHost::new(drives);
    if let Some(registry) = saved_registry() {
        cmd_core::Host::set_automount(&mut host, cmd_core::registry::automount(&registry));
    }
    let mut interp = Interpreter::new(host, env, &cwd, options);

    match mode {
        Mode::Run(line) => {
            interrupt::install(true);
            interp.run_line(&strip_outer_quotes(&line))
        }
        Mode::Keep(line) => {
            interrupt::install(false);
            interp.run_line(&strip_outer_quotes(&line));
            match interp.exit_requested() {
                Some(code) => code,
                None => interp.repl(),
            }
        }
        Mode::Script(path, args) => {
            interrupt::install(true);
            let host_path = std::path::absolute(&path).unwrap_or_else(|_| path.clone().into());
            let win = interp.host.drives.to_windows(&host_path);
            let before = snapshot(&interp);
            let code = interp.run_batch(&win, &path, &format!(" {args}"));
            export_environment(&interp, before);
            code
        }
        Mode::Boot => {
            interrupt::install(false);
            let config = match std::env::var_os("CMD_CONFIG") {
                Some(path) => {
                    interp.host.drives.to_windows(&std::path::absolute(&path).unwrap_or_else(|_| path.into()))
                }
                None => "C:\\CONFIG.SYS".to_string(),
            };
            interp.boot(&config)
        }
        Mode::Interactive => {
            interrupt::install(false);
            if interp.host_is_interactive() {
                println!("{}\n(c) Hawkynt. Licensed under LGPL-3.0-or-later.", interp.version_banner());
            }
            interp.repl()
        }
    }
}

type Snapshot = (Vec<(String, String)>, String);

/// The environment and current directory, to see later what a batch file changed.
fn snapshot(interp: &Interpreter<OsHost>) -> Snapshot {
    let env = interp.env.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
    (env, interp.cwd().to_string())
}

/// With `CMD_ENV_EXPORT` set, writes the shell commands that replay what the batch file changed
/// (spec §8, "Back to the calling shell").
fn export_environment(interp: &Interpreter<OsHost>, before: Snapshot) {
    let Some(file) = std::env::var_os("CMD_ENV_EXPORT") else { return };
    let syntax = shellenv::Syntax::from_name(&std::env::var("CMD_ENV_EXPORT_SHELL").unwrap_or_default());
    let drives = &interp.host.drives;
    let host = |win: &str| drives.to_host(win).map(|p| p.to_string_lossy().into_owned());
    let (env, cwd) = snapshot(interp);
    let (cwd_before, cwd_after) = (host(&before.1).unwrap_or_default(), host(&cwd).unwrap_or_default());
    let text = shellenv::replay(&before.0, &env, &cwd_before, &cwd_after, syntax, |name, value| {
        if cfg!(windows) || !name.eq_ignore_ascii_case("PATH") {
            return value.to_string();
        }
        let dirs: Vec<String> =
            value.split(';').filter(|d| !d.is_empty()).map(|d| host(d).unwrap_or_else(|| d.to_string())).collect();
        dirs.join(":")
    });
    if let Err(e) = std::fs::write(&file, text) {
        eprintln!("cmd: cannot write CMD_ENV_EXPORT: {e}");
    }
}

/// Rejoins arguments the shell split, quoting those that need it.
fn join_args(args: &[String]) -> String {
    if args.len() == 1 {
        return args[0].clone();
    }
    args.iter()
        .map(|a| if a.contains([' ', '\t']) { format!("\"{a}\"") } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `/C "echo a & echo b"`: one pair of quotes around the whole command goes, as with cmd's `/S`.
fn strip_outer_quotes(line: &str) -> String {
    let t = line.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') && !t[1..t.len() - 1].contains('"') {
        return t[1..t.len() - 1].to_string();
    }
    line.to_string()
}

/// The process environment, with the variables batch files expect from Windows.
fn initial_environment(drives: &DriveMap) -> Environment {
    let mut env = Environment::from_pairs(std::env::vars());
    if cfg!(windows) {
        return env;
    }
    let win = |p: &str| drives.to_windows(Path::new(p));
    if let Some(path) = env.get("PATH").map(str::to_string) {
        let converted: Vec<String> = path.split(':').filter(|d| !d.is_empty()).map(win).collect();
        env.set("PATH", &converted.join(";"));
    }
    let home = env.get("HOME").map(str::to_string);
    let tmp = env.get("TMPDIR").map(str::to_string).unwrap_or_else(|| "/tmp".into());
    let user = env.get("USER").map(str::to_string);
    let mut defaults: Vec<(&str, String)> = vec![
        ("OS", os_version::os_variable()),
        ("TEMP", win(&tmp)),
        ("TMP", win(&tmp)),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD".into()),
        ("PROMPT", "$P$G".into()),
    ];
    if let Ok(exe) = std::env::current_exe() {
        defaults.push(("COMSPEC", win(&exe.to_string_lossy())));
    }
    if let Some(h) = &home {
        let w = win(h);
        defaults.push(("USERPROFILE", w.clone()));
        defaults.push(("HOMEDRIVE", w[..2].to_string()));
        defaults.push(("HOMEPATH", w[2..].to_string()));
    }
    if let Some(u) = user {
        defaults.push(("USERNAME", u));
    }
    if env.get("COMPUTERNAME").is_none() {
        // macOS has no /etc/hostname; this asks the system there.
        let host = sysinfo::host_name();
        if !host.is_empty() {
            defaults.push(("COMPUTERNAME", host.to_uppercase()));
        }
    }
    for (k, v) in defaults {
        if env.get(k).is_none() {
            env.set(k, &v);
        }
    }
    // What SETX saved reaches a new session, as a new process on Windows gets it from the
    // registry; what the inherited environment already has wins, so a child keeps its parent's.
    if let Some(registry) = saved_registry() {
        let saved = cmd_core::registry::saved_environment(&registry, |n| env.get(n).map(str::to_string));
        for (k, v) in saved {
            if env.get(&k).is_none() {
                env.set(&k, &v);
            }
        }
    }
    env
}

/// The registry earlier sessions left.
fn saved_registry() -> Option<cmd_core::registry::Registry> {
    let text = std::fs::read_to_string(os_host::registry_file()?).ok()?;
    Some(cmd_core::registry::Registry::from_reg(&text))
}

trait Banner {
    fn host_is_interactive(&self) -> bool;
    fn version_banner(&self) -> String;
}

impl Banner for Interpreter<OsHost> {
    fn host_is_interactive(&self) -> bool {
        cmd_core::Host::is_interactive(&self.host)
    }
    fn version_banner(&self) -> String {
        format!("Cmd [Version {}]", env!("CARGO_PKG_VERSION"))
    }
}
