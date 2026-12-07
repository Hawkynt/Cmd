//! Hands what a batch file changed back to the calling Unix shell (spec §8, "Back to the calling
//! shell"): on Windows a batch file runs inside the calling cmd.exe, so its `SET` and `CD` stay; a
//! Unix shell gets the same through a shell function that sources what `cmd` writes when it ends.

/// The syntax of the commands written for the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    /// `sh`, `bash`, `zsh`, `dash`, `ksh`.
    Posix,
    Fish,
}

impl Syntax {
    pub fn from_name(name: &str) -> Self {
        if name.eq_ignore_ascii_case("fish") { Syntax::Fish } else { Syntax::Posix }
    }
}

/// The text for `eval "$(cmd --shell-init bash)"` / `cmd --shell-init fish | source`: a shell
/// function `cmd` that runs `exe` with `CMD_ENV_EXPORT` and sources what it wrote. `None` for a
/// shell it does not know.
pub fn init_script(shell: &str, exe: &str) -> Option<String> {
    match shell.to_ascii_lowercase().as_str() {
        "bash" | "zsh" | "sh" | "dash" | "ksh" => {
            let exe = quote(exe, Syntax::Posix);
            Some(format!(
                r#"cmd() {{
  __cmd_env=$(mktemp "${{TMPDIR:-/tmp}}/cmd-env.XXXXXX") || return
  CMD_ENV_EXPORT="$__cmd_env" {exe} "$@"
  __cmd_rc=$?
  . "$__cmd_env"
  rm -f "$__cmd_env"
  unset __cmd_env
  return $__cmd_rc
}}
"#
            ))
        }
        "fish" => {
            let exe = quote(exe, Syntax::Fish);
            Some(format!(
                r#"function cmd
    set -l __cmd_env (mktemp)
    CMD_ENV_EXPORT=$__cmd_env CMD_ENV_EXPORT_SHELL=fish {exe} $argv
    set -l __cmd_rc $status
    source $__cmd_env
    rm -f $__cmd_env
    return $__cmd_rc
end
"#
            ))
        }
        _ => None,
    }
}

/// `value` as one word of the shell, in single quotes.
pub fn quote(value: &str, syntax: Syntax) -> String {
    match syntax {
        Syntax::Posix => format!("'{}'", value.replace('\'', r"'\''")),
        Syntax::Fish => format!("'{}'", value.replace('\\', r"\\").replace('\'', r"\'")),
    }
}

/// Whether a shell can hold a variable of this name.
fn shell_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The shell commands that turn the environment `before` into `after` (names compared
/// case-insensitively, as cmd does) and move from directory `cwd_before` to `cwd_after`. `value`
/// turns a variable's value into what the shell should get (`PATH` back to Unix form).
pub fn replay(
    before: &[(String, String)],
    after: &[(String, String)],
    cwd_before: &str,
    cwd_after: &str,
    syntax: Syntax,
    value: impl Fn(&str, &str) -> String,
) -> String {
    let find = |list: &[(String, String)], name: &str| {
        list.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, v)| (n.clone(), v.clone()))
    };
    let mut out = String::new();
    for (name, v) in after {
        let old = find(before, name);
        if old.as_ref().is_some_and(|(_, o)| o == v) {
            continue;
        }
        // The shell's own spelling of the name wins: `set path=…` must reach `PATH`.
        let name = old.map(|(n, _)| n).unwrap_or_else(|| name.clone());
        if !shell_name(&name) {
            continue;
        }
        let v = quote(&value(&name, v), syntax);
        out.push_str(&match syntax {
            Syntax::Posix => format!("export {name}={v}\n"),
            Syntax::Fish => format!("set -gx {name} {v}\n"),
        });
    }
    for (name, _) in before {
        if find(after, name).is_none() && shell_name(name) {
            out.push_str(&match syntax {
                Syntax::Posix => format!("unset {name}\n"),
                Syntax::Fish => format!("set -e {name}\n"),
            });
        }
    }
    if cwd_after != cwd_before {
        out.push_str(&format!("cd {}\n", quote(cwd_after, syntax)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn only_what_changed_is_replayed() {
        let before = pairs(&[("HOME", "/home/u"), ("Gone", "x"), ("PATH", "Z:\\bin"), ("Same", "1")]);
        let after = pairs(&[("HOME", "/home/u"), ("PATH", "Z:\\usr\\bin;Z:\\bin"), ("Same", "1"), ("New", "it's")]);
        let text = replay(&before, &after, "/a", "/a", Syntax::Posix, |n, v| {
            if n == "PATH" { v.replace("Z:", "").replace('\\', "/").replace(';', ":") } else { v.to_string() }
        });
        assert_eq!(text, "export PATH='/usr/bin:/bin'\nexport New='it'\\''s'\nunset Gone\n");
    }

    #[test]
    fn names_keep_the_shells_spelling_and_odd_names_are_left_out() {
        let before = pairs(&[("Path", "a")]);
        let after = pairs(&[("Path", "b"), ("spaced name", "x"), ("a-b", "y"), ("_ok1", "z")]);
        let text = replay(&before, &after, "/a", "/b", Syntax::Fish, |_, v| v.to_string());
        assert_eq!(text, "set -gx Path 'b'\nset -gx _ok1 'z'\ncd '/b'\n");
    }

    #[test]
    fn quoting_survives_the_shells_special_characters() {
        assert_eq!(quote(r"a'b\c $x", Syntax::Posix), r"'a'\''b\c $x'");
        assert_eq!(quote(r"a'b\c $x", Syntax::Fish), r"'a\'b\\c $x'");
    }

    #[test]
    fn init_scripts_exist_for_the_common_shells() {
        for shell in ["bash", "zsh", "sh", "fish"] {
            assert!(init_script(shell, "/usr/bin/cmd").unwrap().contains("CMD_ENV_EXPORT"), "{shell}");
        }
        assert_eq!(init_script("tcsh", "/usr/bin/cmd"), None);
    }
}
