//! The terminal and the clipboard, for `MODE CON` and `CLIP` (spec §8).

use std::io::{self, IsTerminal, Write};
use std::process::{Command, Stdio};

/// The terminal's size in columns and lines, when standard output is one.
pub fn size() -> Option<(u16, u16)> {
    #[cfg(unix)]
    {
        if !io::stdout().is_terminal() {
            return None;
        }
        // SAFETY: TIOCGWINSZ fills a winsize the call owns.
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
        (rc == 0 && ws.ws_col > 0 && ws.ws_row > 0).then_some((ws.ws_col, ws.ws_row))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Asks the terminal to take a size (the xterm window operation `CSI 8 ; lines ; columns t`).
pub fn resize(columns: u16, lines: u16) -> bool {
    let mut out = io::stdout();
    if !out.is_terminal() {
        return false;
    }
    write!(out, "\x1b[8;{lines};{columns}t").and_then(|()| out.flush()).is_ok()
}

/// Puts text on the clipboard: into the file `CMD_CLIPBOARD` names when set (tests), else `pbcopy`
/// on macOS, `wl-copy` under Wayland, `xclip` or `xsel` under X11, and failing those the terminal's
/// own clipboard through OSC 52.
pub fn set_clipboard(text: &str) -> bool {
    if let Some(file) = std::env::var_os("CMD_CLIPBOARD") {
        return std::fs::write(file, text).is_ok();
    }
    let mut tools: Vec<(&str, &[&str])> = Vec::new();
    if cfg!(target_os = "macos") {
        tools.push(("pbcopy", &[]));
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        tools.push(("wl-copy", &[]));
    }
    if std::env::var_os("DISPLAY").is_some() {
        tools.push(("xclip", &["-selection", "clipboard"]));
        tools.push(("xsel", &["--clipboard", "--input"]));
    }
    for (tool, args) in tools {
        if pipe_into(tool, args, text) {
            return true;
        }
    }
    osc52(text)
}

fn pipe_into(tool: &str, args: &[&str], text: &str) -> bool {
    let Ok(mut child) =
        Command::new(tool).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    else {
        return false;
    };
    let written = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
    child.wait().is_ok_and(|s| s.success()) && written
}

/// The clipboard escape most terminal emulators honour, written to the controlling terminal so it
/// never ends up in redirected output.
fn osc52(text: &str) -> bool {
    #[cfg(unix)]
    {
        let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty") else { return false };
        let sequence = format!("\x1b]52;c;{}\x07", cmd_core::digest::base64_encode(text.as_bytes()));
        tty.write_all(sequence.as_bytes()).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = text;
        false
    }
}
