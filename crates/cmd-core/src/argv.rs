//! Splitting argument text: batch parameters the cmd way, program arguments the way the Microsoft
//! C runtime does it (`CommandLineToArgvW`).

use crate::parse::is_delim;

/// Splits batch parameters (`%1`, `%2`, …): delimiters outside quotes separate them and the quotes
/// stay part of the parameter.
pub fn split_batch_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for ch in text.chars() {
        if ch == '"' {
            in_quote = !in_quote;
            cur.push(ch);
        } else if !in_quote && is_delim(ch) {
            if !cur.is_empty() {
                args.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    args
}

/// Splits program arguments by the Microsoft C runtime rules: whitespace separates, quotes group
/// and are removed, `2n` backslashes before a quote become `n`, `2n+1` become `n` and a literal
/// quote, and `""` inside quotes is a literal quote.
pub fn split_program_args(text: &str) -> Vec<String> {
    split_program_args_quoted(text).into_iter().map(|(arg, _)| arg).collect()
}

/// [`split_program_args`], telling for each argument whether a quote took part in it. A quoted
/// argument is never wildcard-expanded (spec §8, "Wildcards for native programs").
pub fn split_program_args_quoted(text: &str) -> Vec<(String, bool)> {
    let c: Vec<char> = text.chars().collect();
    let mut args = Vec::new();
    let mut i = 0;
    loop {
        while i < c.len() && (c[i] == ' ' || c[i] == '\t') {
            i += 1;
        }
        if i >= c.len() {
            break;
        }
        let mut arg = String::new();
        let mut in_quote = false;
        let mut quoted = false;
        while i < c.len() {
            let ch = c[i];
            if ch == '\\' {
                let start = i;
                while i < c.len() && c[i] == '\\' {
                    i += 1;
                }
                let n = i - start;
                if i < c.len() && c[i] == '"' {
                    arg.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        arg.push('"');
                        i += 1;
                    }
                } else {
                    arg.extend(std::iter::repeat_n('\\', n));
                }
                continue;
            }
            if ch == '"' {
                quoted = true;
                if in_quote && c.get(i + 1) == Some(&'"') {
                    arg.push('"');
                    i += 2;
                    continue;
                }
                in_quote = !in_quote;
                i += 1;
                continue;
            }
            if !in_quote && (ch == ' ' || ch == '\t') {
                break;
            }
            arg.push(ch);
            i += 1;
        }
        args.push((arg, quoted));
    }
    args
}

/// Quotes one argument so [`split_program_args`] reads it back unchanged.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(ch);
                backslashes = 0;
                continue;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_parameters_keep_quotes_and_split_on_all_delimiters() {
        assert_eq!(
            split_batch_args(" one \"two three\",four;five=six"),
            ["one", "\"two three\"", "four", "five", "six"]
        );
    }

    #[test]
    fn program_arguments_follow_the_c_runtime() {
        assert_eq!(split_program_args(r#"a "b c" d\"e "f\\" g\\h"#), ["a", "b c", "d\"e", "f\\", "g\\\\h"]);
        assert_eq!(split_program_args(r#""say ""hi""""#), ["say \"hi\""]);
        assert_eq!(split_program_args(r#""" x"#), ["", "x"]);
    }

    #[test]
    fn splitting_tells_which_arguments_were_quoted() {
        // An escaped quote (`\"`) is a literal character, not quoting.
        let split = split_program_args_quoted(r#"*.md "*.md" a"*"b \"x \\"y""#);
        let flags: Vec<bool> = split.iter().map(|(_, q)| *q).collect();
        assert_eq!(flags, [false, true, true, false, true]);
        assert_eq!(split[0].0, "*.md");
        assert_eq!(split[2].0, "a*b");
    }

    #[test]
    fn quoting_round_trips() {
        for arg in ["plain", "with space", "q\"uote", "trail\\", "sp ace\\", ""] {
            assert_eq!(split_program_args(&quote_arg(arg)), [arg]);
        }
    }
}
