//! The interactive prompt's line editor on a Unix terminal, with the keys of the Windows console
//! (spec §8): ← → Home End Ctrl+← Ctrl+→ move, Backspace Del erase, Insert toggles overwrite, Esc
//! clears the line, ↑ ↓ PgUp PgDn walk the history, F1 and F3 copy from the last command, Tab and
//! Shift+Tab complete file names in turn, Ctrl+C cancels the line, Ctrl+D or Ctrl+Z ends input.
//! It redraws with relative cursor moves, so a prompt with ANSI sequences in it does not matter.

use std::io::{self, Write};

/// A key as the editor sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
    Up,
    Down,
    PageUp,
    PageDown,
    Insert,
    Escape,
    Tab,
    BackTab,
    F1,
    F3,
    Cancel,
    Eof,
    Ignored,
}

/// The text being edited and the cursor in it, in characters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub chars: Vec<char>,
    pub cursor: usize,
}

impl Line {
    fn of(text: &str) -> Line {
        let chars: Vec<char> = text.chars().collect();
        Line { cursor: chars.len(), chars }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
}

/// Where completing the word at the cursor stands: the word's start and the matches being cycled.
#[derive(Clone, Debug)]
struct Completion {
    start: usize,
    matches: Vec<String>,
    index: usize,
}

/// The editor's state across lines: the history and the overwrite mode.
#[derive(Default)]
pub struct Editor {
    pub history: Vec<String>,
    overwrite: bool,
}

/// What a key did to the line.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    Done(String),
    Cancelled,
    Eof,
}

/// One line being edited: the editor, the line, where in the history it is, and the completion.
pub struct Session<'a> {
    editor: &'a mut Editor,
    pub line: Line,
    history_at: usize,
    completion: Option<Completion>,
}

impl<'a> Session<'a> {
    pub fn new(editor: &'a mut Editor) -> Self {
        let history_at = editor.history.len();
        Session { editor, line: Line::default(), history_at, completion: None }
    }

    /// Applies a key; `complete` lists the names a word can become (`word*`), in order.
    pub fn key(&mut self, key: Key, complete: &dyn Fn(&str) -> Vec<String>) -> Outcome {
        if !matches!(key, Key::Tab | Key::BackTab) {
            self.completion = None;
        }
        let line = &mut self.line;
        match key {
            Key::Char(c) => {
                if self.editor.overwrite && line.cursor < line.chars.len() {
                    line.chars[line.cursor] = c;
                } else {
                    line.chars.insert(line.cursor, c);
                }
                line.cursor += 1;
            }
            Key::Enter => {
                let text = line.text();
                if !text.trim().is_empty() && self.editor.history.last() != Some(&text) {
                    self.editor.history.push(text.clone());
                }
                return Outcome::Done(text);
            }
            Key::Backspace if line.cursor > 0 => {
                line.cursor -= 1;
                line.chars.remove(line.cursor);
            }
            Key::Delete if line.cursor < line.chars.len() => {
                line.chars.remove(line.cursor);
            }
            Key::Left => line.cursor = line.cursor.saturating_sub(1),
            Key::Right if line.cursor < line.chars.len() => line.cursor += 1,
            // F1 at the end of the line copies the next character of the last command.
            Key::Right | Key::F1 => {
                if let Some(c) = self.editor.history.last().and_then(|l| l.chars().nth(line.cursor)) {
                    line.chars.push(c);
                    line.cursor += 1;
                }
            }
            Key::F3 => {
                if let Some(last) = self.editor.history.last() {
                    line.chars.extend(last.chars().skip(line.chars.len()));
                    line.cursor = line.chars.len();
                }
            }
            Key::WordLeft => {
                while line.cursor > 0 && line.chars[line.cursor - 1] == ' ' {
                    line.cursor -= 1;
                }
                while line.cursor > 0 && line.chars[line.cursor - 1] != ' ' {
                    line.cursor -= 1;
                }
            }
            Key::WordRight => {
                while line.cursor < line.chars.len() && line.chars[line.cursor] != ' ' {
                    line.cursor += 1;
                }
                while line.cursor < line.chars.len() && line.chars[line.cursor] == ' ' {
                    line.cursor += 1;
                }
            }
            Key::Home => line.cursor = 0,
            Key::End => line.cursor = line.chars.len(),
            Key::Escape => *line = Line::default(),
            Key::Insert => self.editor.overwrite = !self.editor.overwrite,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let len = self.editor.history.len();
                if len == 0 {
                    return Outcome::Continue;
                }
                self.history_at = match key {
                    Key::Up => self.history_at.saturating_sub(1),
                    Key::Down => (self.history_at + 1).min(len - 1),
                    Key::PageUp => 0,
                    _ => len - 1,
                };
                *line = Line::of(&self.editor.history[self.history_at]);
            }
            Key::Tab | Key::BackTab => self.complete(key == Key::BackTab, complete),
            Key::Cancel => return Outcome::Cancelled,
            Key::Eof if line.chars.is_empty() => return Outcome::Eof,
            _ => {}
        }
        Outcome::Continue
    }

    /// Replaces the word before the cursor with the next (or previous) name it can become, quoted
    /// when it holds a blank; the text after the cursor goes, as in the Windows console.
    fn complete(&mut self, back: bool, complete: &dyn Fn(&str) -> Vec<String>) {
        let line = &mut self.line;
        let state = match self.completion.take() {
            Some(mut c) if !c.matches.is_empty() => {
                let n = c.matches.len();
                c.index = if back { (c.index + n - 1) % n } else { (c.index + 1) % n };
                c
            }
            _ => {
                let start = word_start(&line.chars[..line.cursor]);
                let word: String = line.chars[start..line.cursor].iter().filter(|&&c| c != '"').collect();
                let matches = complete(&word);
                if matches.is_empty() {
                    return;
                }
                let index = if back { matches.len() - 1 } else { 0 };
                Completion { start, matches, index }
            }
        };
        let name = &state.matches[state.index];
        let text = if name.contains(' ') { format!("\"{name}\"") } else { name.clone() };
        line.chars.truncate(state.start);
        line.chars.extend(text.chars());
        line.cursor = line.chars.len();
        self.completion = Some(state);
    }
}

/// Where the word ending at the end of `before` starts: after the last blank outside quotes.
fn word_start(before: &[char]) -> usize {
    let mut quoted = false;
    let mut start = 0;
    for (i, &c) in before.iter().enumerate() {
        match c {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => start = i + 1,
            _ => {}
        }
    }
    start
}

/// The key a terminal's bytes stand for, and how many bytes it took; `None` when more are needed.
pub fn decode(bytes: &[u8]) -> Option<(Key, usize)> {
    let first = *bytes.first()?;
    let key = match first {
        b'\r' | b'\n' => Key::Enter,
        0x7f | 0x08 => Key::Backspace,
        b'\t' => Key::Tab,
        0x03 => Key::Cancel,
        0x04 | 0x1a => Key::Eof,
        0x01 => Key::Home,
        0x05 => Key::End,
        0x1b => return decode_escape(bytes),
        c if c < 0x20 => Key::Ignored,
        _ => {
            let len = match first {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            if bytes.len() < len {
                return None;
            }
            let c = std::str::from_utf8(&bytes[..len]).ok().and_then(|s| s.chars().next()).unwrap_or('?');
            return Some((Key::Char(c), len));
        }
    };
    Some((key, 1))
}

/// `ESC [ …` and `ESC O …` sequences; a lone ESC is Escape.
fn decode_escape(bytes: &[u8]) -> Option<(Key, usize)> {
    match bytes.get(1) {
        None => Some((Key::Escape, 1)),
        Some(b'O') => {
            let key = match bytes.get(2)? {
                b'H' => Key::Home,
                b'F' => Key::End,
                b'P' => Key::F1,
                b'R' => Key::F3,
                _ => Key::Ignored,
            };
            Some((key, 3))
        }
        Some(b'[') => {
            // Parameters, then one final byte.
            let end = bytes[2..].iter().position(|b| (0x40..=0x7e).contains(b))? + 2;
            let params = std::str::from_utf8(&bytes[2..end]).unwrap_or("");
            let ctrl = params.ends_with(";5");
            let key = match (bytes[end], params.split(';').next().unwrap_or("")) {
                (b'A', _) => Key::Up,
                (b'B', _) => Key::Down,
                (b'C', _) if ctrl => Key::WordRight,
                (b'D', _) if ctrl => Key::WordLeft,
                (b'C', _) => Key::Right,
                (b'D', _) => Key::Left,
                (b'H', _) => Key::Home,
                (b'F', _) => Key::End,
                (b'Z', _) => Key::BackTab,
                (b'~', "1" | "7") => Key::Home,
                (b'~', "4" | "8") => Key::End,
                (b'~', "2") => Key::Insert,
                (b'~', "3") => Key::Delete,
                (b'~', "5") => Key::PageUp,
                (b'~', "6") => Key::PageDown,
                (b'~', "11") => Key::F1,
                (b'~', "13") => Key::F3,
                _ => Key::Ignored,
            };
            Some((key, end + 1))
        }
        Some(_) => Some((Key::Escape, 1)),
    }
}

/// Redraws the line after a key: back to where the line starts, the text, erase the rest, then the
/// cursor where it belongs.
fn redraw(out: &mut impl Write, old_cursor: usize, line: &Line) -> io::Result<()> {
    let mut seq = String::new();
    if old_cursor > 0 {
        seq.push_str(&format!("\x1b[{old_cursor}D"));
    }
    seq.extend(line.chars.iter());
    seq.push_str("\x1b[K");
    let back = line.chars.len() - line.cursor;
    if back > 0 {
        seq.push_str(&format!("\x1b[{back}D"));
    }
    out.write_all(seq.as_bytes())?;
    out.flush()
}

/// Reads a line from the terminal with the editor; `None` at the end of input.
#[cfg(unix)]
pub fn read_line(editor: &mut Editor, complete: &dyn Fn(&str) -> Vec<String>) -> Option<String> {
    let _raw = RawMode::enter()?;
    let mut out = io::stdout();
    let mut session = Session::new(editor);
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let mut byte = [0u8; 64];
        // SAFETY: reads into a buffer the call owns.
        let n = unsafe { libc::read(libc::STDIN_FILENO, byte.as_mut_ptr().cast(), byte.len()) };
        if n <= 0 {
            return None;
        }
        pending.extend_from_slice(&byte[..n as usize]);
        while let Some((key, used)) = decode(&pending) {
            pending.drain(..used);
            let old_cursor = session.line.cursor;
            match session.key(key, complete) {
                Outcome::Continue => {
                    let _ = redraw(&mut out, old_cursor, &session.line);
                }
                Outcome::Done(text) => {
                    let _ = out.write_all(b"\n").and_then(|()| out.flush());
                    return Some(text);
                }
                Outcome::Cancelled => {
                    let _ = out.write_all(b"^C\n").and_then(|()| out.flush());
                    return Some(String::new());
                }
                Outcome::Eof => {
                    let _ = out.write_all(b"\n").and_then(|()| out.flush());
                    return None;
                }
            }
        }
    }
}

/// The terminal in raw mode for as long as this lives.
#[cfg(unix)]
struct RawMode(libc::termios);

#[cfg(unix)]
impl RawMode {
    fn enter() -> Option<RawMode> {
        // SAFETY: plain termios calls on stdin with initialised structures.
        unsafe {
            let mut old: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut old) != 0 {
                return None;
            }
            let mut raw = old;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
            raw.c_iflag &= !(libc::IXON | libc::ICRNL);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            (libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) == 0).then_some(RawMode(old))
        }
    }
}

#[cfg(unix)]
impl Drop for RawMode {
    fn drop(&mut self) {
        // SAFETY: restores the attributes read in `enter`.
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Vec<String> {
        Vec::new()
    }

    fn typed(session: &mut Session, text: &str) {
        for c in text.chars() {
            session.key(Key::Char(c), &none);
        }
    }

    #[test]
    fn editing_moves_inserts_and_erases() {
        let mut editor = Editor::default();
        let mut s = Session::new(&mut editor);
        typed(&mut s, "echo hlo");
        s.key(Key::Left, &none);
        s.key(Key::Left, &none);
        typed(&mut s, "el");
        assert_eq!(s.line.text(), "echo hello");
        s.key(Key::Home, &none);
        s.key(Key::Delete, &none);
        s.key(Key::WordRight, &none);
        assert_eq!((s.line.text().as_str(), s.line.cursor), ("cho hello", 4));
        s.key(Key::End, &none);
        s.key(Key::Backspace, &none);
        assert_eq!(s.key(Key::Enter, &none), Outcome::Done("cho hell".into()));
        assert_eq!(editor.history, vec!["cho hell".to_string()]);
    }

    #[test]
    fn history_walks_and_f3_copies_the_rest() {
        let mut editor = Editor { history: vec!["dir".into(), "echo one".into()], overwrite: false };
        let mut s = Session::new(&mut editor);
        s.key(Key::Up, &none);
        assert_eq!(s.line.text(), "echo one");
        s.key(Key::Up, &none);
        s.key(Key::Up, &none);
        assert_eq!(s.line.text(), "dir");
        s.key(Key::Down, &none);
        assert_eq!(s.line.text(), "echo one");
        s.key(Key::Escape, &none);
        typed(&mut s, "ec");
        s.key(Key::F3, &none);
        assert_eq!(s.line.text(), "echo one");
        assert_eq!(s.key(Key::Cancel, &none), Outcome::Cancelled);
    }

    #[test]
    fn tab_cycles_through_matches_and_quotes_blanks() {
        let names = |w: &str| -> Vec<String> {
            ["alpha.txt", "a b.txt", "beta"].iter().filter(|n| n.starts_with(w)).map(|n| n.to_string()).collect()
        };
        let mut editor = Editor::default();
        let mut s = Session::new(&mut editor);
        typed(&mut s, "type a");
        s.key(Key::Tab, &names);
        assert_eq!(s.line.text(), "type alpha.txt");
        s.key(Key::Tab, &names);
        assert_eq!(s.line.text(), "type \"a b.txt\"");
        s.key(Key::BackTab, &names);
        assert_eq!(s.line.text(), "type alpha.txt");
    }

    #[test]
    fn terminal_bytes_decode_to_keys() {
        assert_eq!(decode(b"\x1b[A"), Some((Key::Up, 3)));
        assert_eq!(decode(b"\x1b[1;5D"), Some((Key::WordLeft, 6)));
        assert_eq!(decode(b"\x1b[3~x"), Some((Key::Delete, 4)));
        assert_eq!(decode(b"\x1bOR"), Some((Key::F3, 3)));
        assert_eq!(decode(b"\x1b"), Some((Key::Escape, 1)));
        assert_eq!(decode(b"\x1b[1"), None);
        assert_eq!(decode("ä".as_bytes()), Some((Key::Char('ä'), 2)));
        assert_eq!(decode(&"ä".as_bytes()[..1]), None);
        assert_eq!(decode(b"\x7f"), Some((Key::Backspace, 1)));
    }
}
