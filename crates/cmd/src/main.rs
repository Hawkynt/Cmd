//! `cmd`: the command line of cmd.exe, plus `cmd script.bat args…` for running a batch file
//! directly. Started as `command` (or `command.com`) it behaves like COMMAND.COM.

mod dosattrib;
mod drives;
mod formatting;
mod keys;
mod media;
mod mkfs;
mod os_host;
mod os_version;
mod processes;
mod shellenv;
mod sysinfo;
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

fn run() -> i32 {
    let argv: Vec<String> = std::env::args().collect();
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
        let rest = || join_args(&argv[i + 1..]);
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
            "--VERSION" => {
                println!("cmd {}", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            _ if upper.starts_with("/C") && upper.len() > 2 => {
                // `/Cecho hi`
                let mut cmd = a[2..].to_string();
                if i + 1 < argv.len() {
                    cmd.push(' ');
                    cmd.push_str(&rest());
                }
                mode = Mode::Run(cmd);
                break;
            }
            _ if a.starts_with('/') && a.len() <= 6 && !Path::new(a).exists() => {} // /D /A /U /S /T:fg …
            _ => {
                mode = Mode::Script(a.clone(), join_args(&argv[i + 1..]));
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
    let host = OsHost::new(drives);
    let mut interp = Interpreter::new(host, env, &cwd, options);

    match mode {
        Mode::Run(line) => interp.run_line(&strip_outer_quotes(&line)),
        Mode::Keep(line) => {
            interp.run_line(&strip_outer_quotes(&line));
            match interp.exit_requested() {
                Some(code) => code,
                None => interp.repl(),
            }
        }
        Mode::Script(path, args) => {
            let host_path = std::path::absolute(&path).unwrap_or_else(|_| path.clone().into());
            let win = interp.host.drives.to_windows(&host_path);
            let before = snapshot(&interp);
            let code = interp.run_batch(&win, &path, &format!(" {args}"));
            export_environment(&interp, before);
            code
        }
        Mode::Boot => {
            let config = match std::env::var_os("CMD_CONFIG") {
                Some(path) => {
                    interp.host.drives.to_windows(&std::path::absolute(&path).unwrap_or_else(|_| path.into()))
                }
                None => "C:\\CONFIG.SYS".to_string(),
            };
            interp.boot(&config)
        }
        Mode::Interactive => {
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
    if let Ok(host) = std::fs::read_to_string("/etc/hostname") {
        defaults.push(("COMPUTERNAME", host.trim().to_uppercase()));
    }
    for (k, v) in defaults {
        if env.get(k).is_none() {
            env.set(k, &v);
        }
    }
    env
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
