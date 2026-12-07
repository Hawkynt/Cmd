//! `CHOICE [/C choices] [/N] [/CS] [/T seconds /D choice] [/M text]`: waits for one key out of a
//! set and reports its position as ERRORLEVEL.

use std::collections::VecDeque;

use super::done;
use crate::argv::split_program_args;
use crate::host::{Host, Key, Source};
use crate::interp::{Flow, Interpreter, Io};

struct Options {
    choices: Vec<char>,
    prompt: bool,
    case_sensitive: bool,
    timeout: Option<u64>,
    default: Option<char>,
    message: Option<String>,
}

fn parse(rest: &str) -> Option<Options> {
    let mut o = Options {
        choices: vec!['Y', 'N'],
        prompt: true,
        case_sensitive: false,
        timeout: None,
        default: None,
        message: None,
    };
    let args = split_program_args(rest);
    let mut it = args.into_iter();
    // A switch's value follows a colon or comes as the next argument.
    let value = |inline: &str, it: &mut std::vec::IntoIter<String>| -> Option<String> {
        match inline.strip_prefix(':') {
            Some(v) => Some(v.to_string()),
            None if inline.is_empty() => it.next(),
            None => None,
        }
    };
    while let Some(a) = it.next() {
        let switch = a.strip_prefix('/').or_else(|| a.strip_prefix('-'))?;
        if switch.eq_ignore_ascii_case("CS") {
            o.case_sensitive = true;
            continue;
        }
        let name = switch.chars().next()?.to_ascii_uppercase();
        let inline = &switch[name.len_utf8()..];
        match name {
            'N' if inline.is_empty() => o.prompt = false,
            'C' => o.choices = value(inline, &mut it)?.chars().collect(),
            'T' => o.timeout = Some(value(inline, &mut it)?.parse().ok().filter(|t| *t <= 9999)?),
            'D' => {
                let v = value(inline, &mut it)?;
                let mut chars = v.chars();
                o.default = Some(chars.next()?);
                if chars.next().is_some() {
                    return None;
                }
            }
            'M' => o.message = Some(value(inline, &mut it)?),
            _ => return None,
        }
    }
    if !o.case_sensitive {
        o.choices = o.choices.iter().map(|c| c.to_ascii_uppercase()).collect();
    }
    let same = |a: char, b: char| if o.case_sensitive { a == b } else { a.eq_ignore_ascii_case(&b) };
    let duplicates = o.choices.iter().enumerate().any(|(i, a)| o.choices[..i].iter().any(|b| same(*a, *b)));
    if o.choices.is_empty() || duplicates || o.timeout.is_some() != o.default.is_some() {
        return None;
    }
    if let Some(d) = o.default {
        if !o.choices.iter().any(|c| same(*c, d)) {
            return None;
        }
    }
    Some(o)
}

/// MS-DOS 6's syntax: `CHOICE [/C[:]keys] [/N] [/S] [/T[:]c,nn] [text]` (`/S` case-sensitive,
/// `/T` the default key and its seconds, the text as plain words).
fn parse_dos(rest: &str) -> Option<Options> {
    let mut o = Options {
        choices: vec!['Y', 'N'],
        prompt: true,
        case_sensitive: false,
        timeout: None,
        default: None,
        message: None,
    };
    let mut words = Vec::new();
    for a in split_program_args(rest) {
        let Some(switch) = a.strip_prefix('/') else {
            words.push(a);
            continue;
        };
        let name = switch.chars().next()?.to_ascii_uppercase();
        let value = switch[name.len_utf8()..].strip_prefix(':').unwrap_or(&switch[name.len_utf8()..]);
        match name {
            'N' => o.prompt = false,
            'S' => o.case_sensitive = true,
            'C' => o.choices = value.chars().collect(),
            'T' => {
                let (key, secs) = value.split_once(',')?;
                o.default = Some(key.trim().chars().next()?);
                o.timeout = Some(secs.trim().parse().ok().filter(|t| *t <= 99)?);
            }
            _ => return None,
        }
    }
    if !words.is_empty() {
        o.message = Some(words.join(" "));
    }
    if !o.case_sensitive {
        o.choices = o.choices.iter().map(|c| c.to_ascii_uppercase()).collect();
    }
    (!o.choices.is_empty()).then_some(o)
}

pub(super) fn choice<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let dos = me.dialect == crate::interp::Dialect::Command;
    let parsed = if dos { parse_dos(rest) } else { parse(rest) };
    let Some(o) = parsed else {
        me.errln(io, "ERROR: Invalid syntax. Type \"CHOICE /?\" for usage.");
        return done(me, 255);
    };
    let mut prompt = o.message.clone().unwrap_or_default();
    if o.prompt {
        if !prompt.is_empty() {
            prompt.push(' ');
        }
        let list: Vec<String> = o.choices.iter().map(char::to_string).collect();
        prompt.push_str(&format!("[{}]?", list.join(",")));
    }
    me.out(io, &prompt);
    let index_of =
        |c: char| o.choices.iter().position(|x| if o.case_sensitive { *x == c } else { x.eq_ignore_ascii_case(&c) });
    let take = |me: &mut Interpreter<H>, i: usize| {
        me.outln(io, &o.choices[i].to_string());
        done(me, i as i32 + 1)
    };
    let fallback = o.default.and_then(index_of);
    if o.timeout == Some(0) {
        if let Some(i) = fallback {
            return take(me, i);
        }
    }
    let mut pending: VecDeque<char> = VecDeque::new();
    let mut file_read = false;
    loop {
        let key = match &io.stdin {
            Source::Console => me.host.console_read_key(o.timeout.map(|t| t * 1000)),
            // Redirected input is read character by character; a file is read once.
            Source::File(_) => {
                if pending.is_empty() && !file_read {
                    file_read = true;
                    pending.extend(me.read_all(io).chars());
                }
                pending.pop_front().map_or(Key::End, Key::Pressed)
            }
            _ => {
                if pending.is_empty() {
                    if let Some(line) = me.read_line(io) {
                        pending.extend(line.chars());
                        pending.push_back('\n');
                    }
                }
                pending.pop_front().map_or(Key::End, Key::Pressed)
            }
        };
        match key {
            Key::Pressed(c) => match index_of(c) {
                Some(i) => return take(me, i),
                // A key that is not a choice is refused with a beep at the console, as on Windows;
                // the beep never goes into the output stream.
                None if matches!(io.stdin, Source::Console) && me.host.is_interactive() => {
                    me.host.console_write(true, b"\x07")
                }
                None => {}
            },
            Key::TimedOut | Key::End => {
                return match fallback {
                    Some(i) if o.timeout.is_some() => take(me, i),
                    _ => done(me, 255),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn switches_take_their_value_after_a_colon_or_as_the_next_argument() {
        let o = parse("/c:abc /n /t 5 /d b /m \"Go on\"").unwrap();
        assert_eq!(o.choices, vec!['A', 'B', 'C']);
        assert!(!o.prompt);
        assert_eq!((o.timeout, o.default, o.message.as_deref()), (Some(5), Some('b'), Some("Go on")));
        let cs = parse("/cs /c yY").unwrap();
        assert_eq!(cs.choices, vec!['y', 'Y']);
    }

    #[test]
    fn inconsistent_switches_are_rejected() {
        assert!(parse("/c aa").is_none());
        assert!(parse("/t 5").is_none());
        assert!(parse("/c yn /t 5 /d x").is_none());
        assert!(parse("/q").is_none());
    }
}
