//! The desktop around the interpreter (spec §8, "Documents and windows"): opening a document,
//! folder or URL with its associated program, and finding a terminal emulator for `START`'s new
//! window.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

/// Opens a file, folder or URL with the program the desktop associates with it.
pub fn open(target: &OsStr, cwd: &Path) -> io::Result<()> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/c", "start", ""]).arg(target);
        c
    } else {
        let mut c = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
        c.arg(target);
        c
    };
    let status = cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    if status.success() { Ok(()) } else { Err(io::Error::other("no associated program")) }
}

/// The command line that runs a program in a new terminal window titled `title`, the program and
/// its arguments to be appended; `None` when there is no window to be had (no display, or no
/// terminal emulator).
///
/// `CMD_TERMINAL` names the emulator and the words that make it run a command (`kitty -e`);
/// `{title}` in it stands for the title. Otherwise the first available of `x-terminal-emulator`,
/// `gnome-terminal`, `konsole` and `xterm`, with a display only. Windows opens its own windows.
#[cfg(not(windows))]
pub fn terminal(
    cmd_terminal: Option<&str>,
    has_display: bool,
    available: impl Fn(&str) -> bool,
    title: &str,
) -> Option<Vec<String>> {
    if let Some(words) = cmd_terminal.filter(|t| !t.trim().is_empty()) {
        return Some(words.split_whitespace().map(|w| w.replace("{title}", title)).collect());
    }
    if !has_display {
        return None;
    }
    let candidates: [(&str, Vec<&str>); 4] = [
        ("x-terminal-emulator", vec!["-T", title, "-e"]),
        ("gnome-terminal", vec!["--title", title, "--"]),
        ("konsole", vec!["-p", "tabtitle", "-e"]),
        ("xterm", vec!["-T", title, "-e"]),
    ];
    candidates.into_iter().find(|(name, _)| available(name)).map(|(name, args)| {
        let mut line = vec![name.to_string()];
        line.extend(args.into_iter().map(str::to_string));
        if name == "konsole" {
            line[2] = format!("tabtitle={title}");
        }
        line
    })
}

/// Whether a program of that name is on the host's `PATH`.
#[cfg(not(windows))]
pub fn on_path(name: &str, path: Option<&str>) -> bool {
    path.unwrap_or("").split(':').filter(|d| !d.is_empty()).any(|d| Path::new(d).join(name).is_file())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn cmd_terminal_wins_and_takes_the_title() {
        let line = terminal(Some("kitty --title {title} -e"), false, |_| true, "Build");
        assert_eq!(line, Some(vec!["kitty".into(), "--title".into(), "Build".into(), "-e".into()]));
    }

    #[test]
    fn without_a_display_there_is_no_window() {
        assert_eq!(terminal(None, false, |_| true, "x"), None);
    }

    #[test]
    fn the_first_available_emulator_is_taken() {
        let line = terminal(None, true, |n| n == "gnome-terminal" || n == "xterm", "T");
        assert_eq!(line, Some(vec!["gnome-terminal".into(), "--title".into(), "T".into(), "--".into()]));
        assert_eq!(terminal(None, true, |_| false, "T"), None);
    }
}
