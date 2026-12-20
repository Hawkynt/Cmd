//! The three expansion phases of cmd (see `docs/SPEC.md`, "Phases"):
//!
//! - phase 1, [`percent`]: `%VAR%`, `%1`, `%~dp0`, `%*` — on the raw physical line, before anything
//!   is tokenized, so an expanded `&` still separates commands;
//! - phase 4, [`for_vars`]: `%%X` / `%X` of the active FOR loops, after parsing;
//! - phase 5, [`delayed`]: `!VAR!`, when delayed expansion is on.

/// What the expansion phases read: variables, batch parameters and the `~` path modifiers.
pub trait Expander {
    /// An environment or dynamic variable.
    fn var(&self, name: &str) -> Option<String>;
    /// Batch parameter `%n` after SHIFT; `None` outside a batch file.
    fn arg(&self, n: usize) -> Option<String>;
    /// `%*`: every original parameter after `%0`, unaffected by SHIFT.
    fn all_args(&self) -> String;
    /// Applies `~` modifiers (`f d p n x s a t z $VAR:`) to batch parameter `n`.
    fn modify_arg(&self, n: usize, mods: &str) -> String;
    /// Applies `~` modifiers to a FOR variable's value.
    fn modify(&self, mods: &str, value: &str) -> String;
    /// Command extensions enabled (substring and substitution need them).
    fn extensions(&self) -> bool {
        true
    }
}

const MODIFIERS: &str = "fdpnxsatz";

/// Phase 1: percent expansion of one physical line. `batch` selects batch-file rules: `%%` becomes
/// `%`, parameters expand, and an undefined `%VAR%` or a lone `%` vanishes. On the command line an
/// undefined variable is left as written.
pub fn percent(line: &str, batch: bool, x: &dyn Expander) -> String {
    percent_checked(line, batch, x).unwrap_or_else(|e| e.text)
}

/// A `%~` that names no parameter: cmd.exe reports it and stops the batch file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidTilde {
    /// The offending text, from `%~` to the next blank.
    pub usage: String,
    /// The line with the bad `%~` left out, for callers that carry on.
    pub text: String,
}

impl std::fmt::Display for InvalidTilde {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "The following usage of the path operator in batch-parameter\nsubstitution is invalid: {}\n\n\nFor valid formats type CALL /? or FOR /?\nThe syntax of the command is incorrect.",
            self.usage
        )
    }
}

/// Phase 1 like [`percent`], but an invalid `%~` in a batch file is an error.
pub fn percent_checked(line: &str, batch: bool, x: &dyn Expander) -> Result<String, InvalidTilde> {
    let c: Vec<char> = line.chars().collect();
    let mut invalid: Option<String> = None;
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] != '%' {
            out.push(c[i]);
            i += 1;
            continue;
        }
        let next = c.get(i + 1).copied();
        if batch {
            match next {
                Some('%') => {
                    out.push('%');
                    i += 2;
                    continue;
                }
                Some('*') => {
                    out.push_str(&x.all_args());
                    i += 2;
                    continue;
                }
                Some(d) if d.is_ascii_digit() => {
                    out.push_str(&x.arg(d as usize - '0' as usize).unwrap_or_default());
                    i += 2;
                    continue;
                }
                Some('~') if x.extensions() => {
                    let mut j = i + 2;
                    let mut mods = String::new();
                    while j < c.len() {
                        if MODIFIERS.contains(c[j].to_ascii_lowercase()) {
                            mods.push(c[j].to_ascii_lowercase());
                            j += 1;
                        } else if c[j] == '$' {
                            match c[j..].iter().position(|&ch| ch == ':') {
                                Some(k) => {
                                    mods.extend(&c[j..j + k + 1]);
                                    j += k + 1;
                                }
                                None => break,
                            }
                        } else {
                            break;
                        }
                    }
                    if let Some(d) = c.get(j).filter(|d| d.is_ascii_digit()) {
                        out.push_str(&x.modify_arg(*d as usize - '0' as usize, &mods));
                        i = j + 1;
                        continue;
                    }
                    if invalid.is_none() {
                        let end = c[i..].iter().position(|ch| ch.is_whitespace()).map_or(c.len(), |k| i + k);
                        invalid = Some(c[i..end].iter().collect());
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        // %NAME% or %NAME:edit%
        let close = c[i + 1..].iter().position(|&ch| ch == '%').map(|k| i + 1 + k);
        let Some(close) = close else {
            if !batch {
                out.push('%');
            }
            i += 1;
            continue;
        };
        if close == i + 1 {
            // "%%" on the command line: nothing to expand, keep the first and look again.
            out.push('%');
            i += 1;
            continue;
        }
        let spec: String = c[i + 1..close].iter().collect();
        // In a batch file an undefined `%VAR:…%` loses only `%VAR:`; the scan goes on after the colon
        // (`%e:a=b%` with e undefined leaves `a=b` and a `%` that may open the next variable).
        if batch && x.extensions() {
            if let Some(colon) = spec.find(':') {
                if x.var(&spec[..colon]).is_none() {
                    i += 1 + colon + 1;
                    continue;
                }
            }
        }
        match expand_spec(&spec, x) {
            Some(v) => {
                out.push_str(&v);
                i = close + 1;
            }
            None if batch => {
                i = close + 1;
            }
            None => {
                // Undefined on the command line: keep the opening % and continue after it, so
                // the closing % may still open a later variable.
                out.push('%');
                i += 1;
            }
        }
    }
    match invalid {
        Some(usage) => Err(InvalidTilde { usage, text: out }),
        None => Ok(out),
    }
}

/// Looks up `NAME` or `NAME:~n,m` / `NAME:old=new`.
fn expand_spec(spec: &str, x: &dyn Expander) -> Option<String> {
    if x.extensions() {
        if let Some(colon) = spec.find(':') {
            let (name, edit) = (&spec[..colon], &spec[colon + 1..]);
            if let Some(value) = x.var(name) {
                if let Some(edited) = edit_value(&value, edit) {
                    return Some(edited);
                }
            } else if edit.starts_with('~') || edit.contains('=') {
                return None;
            }
        }
    }
    x.var(spec)
}

/// Applies a `~start,length` substring or an `old=new` substitution; `None` when `edit` is neither.
pub fn edit_value(value: &str, edit: &str) -> Option<String> {
    if let Some(range) = edit.strip_prefix('~') {
        let chars: Vec<char> = value.chars().collect();
        let len = chars.len() as i64;
        let mut parts = range.splitn(2, ',');
        let start: i64 = parse_int(parts.next().unwrap_or("0"))?;
        let length = match parts.next() {
            Some(l) => Some(parse_int(l)?),
            None => None,
        };
        let start = if start < 0 { (len + start).max(0) } else { start.min(len) };
        let end = match length {
            None => len,
            Some(l) if l >= 0 => (start + l).min(len),
            Some(l) => (len + l).max(start),
        };
        return Some(chars[start as usize..end.max(start) as usize].iter().collect());
    }
    let eq = edit.find('=')?;
    let (search, replacement) = (&edit[..eq], &edit[eq + 1..]);
    if search.is_empty() {
        return Some(value.to_string());
    }
    if let Some(search) = search.strip_prefix('*') {
        return Some(match find_ci(value, search, 0) {
            Some(pos) if !search.is_empty() => format!("{replacement}{}", &value[pos + search.len()..]),
            _ if search.is_empty() => replacement.to_string(),
            _ => value.to_string(),
        });
    }
    let mut out = String::new();
    let mut from = 0;
    while let Some(pos) = find_ci(value, search, from) {
        out.push_str(&value[from..pos]);
        out.push_str(replacement);
        from = pos + search.len();
    }
    out.push_str(&value[from..]);
    Some(out)
}

fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return Some(0);
    }
    s.parse().ok()
}

/// Byte offset of the first case-insensitive occurrence of `needle` at or after `from`.
fn find_ci(hay: &str, needle: &str, from: usize) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    let lower_needle: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    hay[from..].char_indices().map(|(i, _)| from + i).find(|&start| {
        let mut it = hay[start..].chars().flat_map(char::to_lowercase);
        lower_needle.iter().all(|n| it.next() == Some(*n))
    })
}

/// Phase 4: substitutes the active FOR variables (`%X`, `%~nxX`). `vars` is searched from the end,
/// so an inner loop's variable shadows an outer one with the same letter. Variables are
/// case-sensitive.
pub fn for_vars(text: &str, vars: &[(char, String)], x: &dyn Expander) -> String {
    if vars.is_empty() || !text.contains('%') {
        return text.to_string();
    }
    let lookup = |ch: char| vars.iter().rev().find(|(v, _)| *v == ch).map(|(_, value)| value.as_str());
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] != '%' || i + 1 >= c.len() {
            out.push(c[i]);
            i += 1;
            continue;
        }
        if c[i + 1] == '~' {
            // Collect the modifier run, then take the longest prefix of it that is followed by a
            // FOR variable: in %~nxf with variable f the run is "nxf" and the variable its last letter.
            let mut tokens: Vec<(usize, usize)> = Vec::new(); // (start, end) char ranges of each modifier
            let mut j = i + 2;
            while j < c.len() {
                if MODIFIERS.contains(c[j].to_ascii_lowercase()) {
                    tokens.push((j, j + 1));
                    j += 1;
                } else if c[j] == '$' {
                    match c[j..].iter().position(|&ch| ch == ':') {
                        Some(k) => {
                            tokens.push((j, j + k + 1));
                            j += k + 1;
                        }
                        None => break,
                    }
                } else {
                    break;
                }
            }
            let mut matched = false;
            for k in (0..=tokens.len()).rev() {
                let var_at = if k == tokens.len() { j } else { tokens[k].0 };
                if let Some(value) = c.get(var_at).and_then(|&ch| lookup(ch)) {
                    let mods: String = c[i + 2..var_at].iter().map(|ch| ch.to_ascii_lowercase()).collect();
                    out.push_str(&x.modify(&mods, value));
                    i = var_at + 1;
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
            // `%~` itself may be the FOR variable (`for %%~ in (t)`).
            if let Some(value) = lookup('~') {
                out.push_str(value);
                i += 2;
                continue;
            }
        } else if let Some(value) = lookup(c[i + 1]) {
            out.push_str(value);
            i += 2;
            continue;
        }
        out.push('%');
        i += 1;
    }
    out
}

/// Phase 5: delayed expansion of `!VAR!`. Only text containing a `!` is touched; there a caret
/// escapes the next character and an undefined variable or a lone `!` vanishes.
pub fn delayed(text: &str, x: &dyn Expander) -> String {
    if !text.contains('!') {
        return text.to_string();
    }
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '^' => {
                if let Some(&next) = c.get(i + 1) {
                    out.push(next);
                }
                i += 2;
            }
            '!' => match c[i + 1..].iter().position(|&ch| ch == '!') {
                Some(k) => {
                    let spec: String = c[i + 1..i + 1 + k].iter().collect();
                    if !spec.is_empty() {
                        out.push_str(&expand_spec(&spec, x).unwrap_or_default());
                    }
                    i += k + 2;
                }
                // An unpaired `!` vanishes on its own; the text after it stays.
                None => i += 1,
            },
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake {
        vars: HashMap<String, String>,
        args: Vec<String>,
    }

    impl Expander for Fake {
        fn var(&self, name: &str) -> Option<String> {
            self.vars.get(&name.to_uppercase()).cloned()
        }
        fn arg(&self, n: usize) -> Option<String> {
            Some(self.args.get(n).cloned().unwrap_or_default())
        }
        fn all_args(&self) -> String {
            self.args[1..].join(" ")
        }
        fn modify_arg(&self, n: usize, mods: &str) -> String {
            self.modify(mods, &self.args[n])
        }
        fn modify(&self, mods: &str, value: &str) -> String {
            let v = value.trim_matches('"');
            match mods {
                "" => v.to_string(),
                "n" => crate::winpath::split_ext(v).0.to_string(),
                "x" => crate::winpath::split_ext(v).1.to_string(),
                "nx" => v.to_string(),
                other => format!("<{other}:{v}>"),
            }
        }
    }

    fn fake() -> Fake {
        Fake {
            vars: HashMap::from([
                ("NAME".into(), "World".into()),
                ("STR".into(), "Hello World".into()),
                ("AMP".into(), "a&b".into()),
            ]),
            args: vec!["script.bat".into(), "one".into(), "\"two three\"".into()],
        }
    }

    #[test]
    fn variables_and_parameters_expand_in_a_batch_file() {
        let f = fake();
        assert_eq!(percent("Hi %name%!", true, &f), "Hi World!");
        assert_eq!(percent("%1 %~2 [%*]", true, &f), "one two three [one \"two three\"]");
        assert_eq!(percent("100%%", true, &f), "100%");
        assert_eq!(percent("%undefined%end", true, &f), "end");
        assert_eq!(percent("50% off", true, &f), "50 off");
        assert_eq!(percent("[%amp%]", true, &f), "[a&b]");
        assert_eq!(percent("[%e:a=b%] [%e:~1%]", true, &f), "[a=be:~1]");
        assert_eq!(percent_checked("a [%~] b", true, &f).unwrap_err().usage, "%~]");
    }

    #[test]
    fn the_command_line_keeps_what_it_cannot_expand() {
        let f = fake();
        assert_eq!(percent("%undefined% %name%", false, &f), "%undefined% World");
        assert_eq!(percent("100%%", false, &f), "100%%");
        assert_eq!(percent("%1", false, &f), "%1");
    }

    #[test]
    fn substring_and_substitution() {
        let f = fake();
        assert_eq!(percent("%str:~0,5%", true, &f), "Hello");
        assert_eq!(percent("%str:~-5%", true, &f), "World");
        assert_eq!(percent("%str:~6,-2%", true, &f), "Wor");
        assert_eq!(percent("%str:~20%", true, &f), "");
        assert_eq!(percent("%str:world=There%", true, &f), "Hello There");
        assert_eq!(percent("%str:*o=%", true, &f), " World");
        assert_eq!(percent("%str: =%", true, &f), "HelloWorld");
        // cmd.exe drops only `%nope:` of an undefined variable; the rest stays.
        assert_eq!(percent("%nope:~1%", true, &f), "~1");
    }

    #[test]
    fn modifiers_on_parameters() {
        let f = fake();
        assert_eq!(percent("%~n0|%~x0|%~nx0", true, &f), "script|.bat|script.bat");
    }

    #[test]
    fn for_variables_with_and_without_modifiers() {
        let f = fake();
        let vars = vec![('f', "file.txt".to_string()), ('x', "inner".to_string())];
        assert_eq!(for_vars("%f %~nf %~xf %~nxf", &vars, &f), "file.txt file .txt file.txt");
        assert_eq!(for_vars("%x %y 100%", &vars, &f), "inner %y 100%");
        let shadowed = vec![('a', "outer".to_string()), ('a', "inner".to_string())];
        assert_eq!(for_vars("%a", &shadowed, &f), "inner");
        assert_eq!(for_vars("%A", &shadowed, &f), "%A");
    }

    #[test]
    fn delayed_expansion() {
        let f = fake();
        assert_eq!(delayed("!name! and !str:~0,5!", &f), "World and Hello");
        assert_eq!(delayed("hi^! !nope!x", &f), "hi! x");
        assert_eq!(delayed("no bang ^here", &f), "no bang ^here");
        assert_eq!(delayed("lone ! bang", &f), "lone  bang");
    }

    #[test]
    fn delayed_expansion_works_on_the_whole_command_not_per_token() {
        // Recorded from cmd.exe (tests/corpus/quirks-delayed-tokens): one `!` anywhere takes the
        // carets out of every token, quoted ones included.
        let f = fake();
        assert_eq!(delayed("^^ !name!", &f), "^ World");
        assert_eq!(delayed("!name! ^^ \"^^\" ^^", &f), "World ^ \"^\" ^");
        assert_eq!(delayed("^^!name! ^^", &f), "^World ^");
        assert_eq!(delayed("^!name!", &f), "!name");
    }
}
