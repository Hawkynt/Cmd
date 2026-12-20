# Cmd

[![License](https://img.shields.io/github/license/Hawkynt/Cmd)](https://github.com/Hawkynt/Cmd/blob/main/LICENSE)
[![Language](https://img.shields.io/github/languages/top/Hawkynt/Cmd?color=8957D5)](https://github.com/Hawkynt/Cmd)

[![CI](https://github.com/Hawkynt/Cmd/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Hawkynt/Cmd/actions/workflows/ci.yml)
![Last Commit](https://img.shields.io/github/last-commit/Hawkynt/Cmd?branch=main)
![Activity](https://img.shields.io/github/commit-activity/m/Hawkynt/Cmd)

[![Stars](https://img.shields.io/github/stars/Hawkynt/Cmd?color=FFD700)](https://github.com/Hawkynt/Cmd/stargazers)
[![Forks](https://img.shields.io/github/forks/Hawkynt/Cmd?color=008080)](https://github.com/Hawkynt/Cmd/network/members)
[![Issues](https://img.shields.io/github/issues/Hawkynt/Cmd)](https://github.com/Hawkynt/Cmd/issues)
![Code Size](https://img.shields.io/github/languages/code-size/Hawkynt/Cmd?color=4CAF50)
![Repo Size](https://img.shields.io/github/repo-size/Hawkynt/Cmd?color=FF9800)

[![Release](https://img.shields.io/github/v/release/Hawkynt/Cmd)](https://github.com/Hawkynt/Cmd/releases/latest)
[![Nightly](https://img.shields.io/github/v/release/Hawkynt/Cmd?include_prereleases&sort=date&filter=nightly-*&label=nightly&color=FF9800)](https://github.com/Hawkynt/Cmd/releases)
[![Downloads](https://img.shields.io/github/downloads/Hawkynt/Cmd/total)](https://github.com/Hawkynt/Cmd/releases)

> Run Windows batch files on Linux and macOS, unchanged: a reimplementation of cmd.exe and
> COMMAND.COM that reproduces their parsing quirks, so the `.bat` your build, installer or toolchain
> ships with simply works — no Wine, no rewrite into shell.

![cmd running docs/demo.bat in a Linux terminal: delayed expansion, FOR /L, FOR /F and VER](docs/hero.svg)

## 🧭 Vision

A batch file is a program written against one interpreter, and that interpreter's oddities are part
of the language: percent signs expand before a line is even split, a `)` inside a block ends it, an
`IF` swallows everything after it on the line. Cmd claims that whole language — cmd.exe with and
without command extensions, and the COMMAND.COM dialect beneath it — and behaves the way the
original does, not the way it is usually described. What it does not reproduce yet is written down in
[`docs/SPEC.md`](docs/SPEC.md) and tracked there, rule by rule.

Around the language sits the other half of the problem: a batch file assumes Windows. Cmd maps drive
letters onto the host filesystem (`C:` is your home directory, `Z:` the root, `A:`/`B:`/`D:` a mounted
floppy, USB stick or SD card, and disc), finds files regardless of case, translates `PATH` and path
arguments for native programs, and provides the handful of Windows console tools (`find`, `findstr`,
`sort`, `timeout`, `where`, `more`) whose names mean something else on Unix.

## ✨ Features

- **The real parsing model** — the six phases of cmd, in cmd's order: percent expansion before
  tokenizing, carets, quotes, blocks, greedy `IF`/`FOR` bodies, FOR variables, delayed expansion.
- **Control flow** — `GOTO` (also into and out of blocks), `CALL :label`, `CALL file.bat`, batch
  chaining, `SHIFT`, `SETLOCAL`/`ENDLOCAL`, `EXIT /B`, `ERRORLEVEL` and `&&`/`||`.
- **`SET /A`** with all operators and 32-bit wrap-around, `SET /P`, substring and replacement edits.
- **All `FOR` forms** — plain, `/D`, `/R`, `/L` and `/F` with `tokens`, `delims`, `skip`, `eol`,
  `usebackq`, files, strings and command output.
- **Redirection and streaming pipes** — `>`, `>>`, `<`, `2>&1`, `NUL`; each side of a pipe runs
  isolated, as in cmd, and programs on either side stream (`yes | head -n 2` ends at once).
- **The file commands** — `DIR`, `COPY`, `MOVE`, `REN`, `DEL`, `MD`, `RD`, `TYPE`, `CD`, `PUSHD`,
  `MKLINK`, plus `XCOPY` and `ROBOCOPY`.
- **The Windows tools batch files lean on** — `FIND`, `FINDSTR`, `SORT`, `MORE`, `WHERE`,
  `TIMEOUT`, `CHOICE`, `ATTRIB`, `FC`, `TREE`, `TASKLIST`, `TASKKILL`, `FORFILES`, `REPLACE`,
  `MODE`, `DOSKEY`, `CLIP`, `CERTUTIL` (hashes and Base64), `REG` and `SETX` on a registry of
  their own, and `PING`, whose loopback answers keep the `ping -n 6 127.0.0.1 >nul` wait at five
  seconds.
- **A real shell** — run `cmd` (or `command`) without a script for an interactive prompt with the
  Windows console's line editing, history, Tab completion, DOSKEY macros and a `PROMPT` that may
  colour itself with ANSI sequences (`prompt $E[32m$P$E[0m$G`).
- **Network tools** — `HOSTNAME`, `WHOAMI`, `IPCONFIG`, `NETSTAT` and `NSLOOKUP` (its own DNS
  client), in cmd.exe's layout.
- **Drives and media** — `SUBST`, `MOUNTVOL`, `LABEL`, `VOL`; `FORMAT` makes any file system the
  host has an `mkfs.*` tool for on a USB stick, SD card, floppy or disk image; `SYS` makes one
  bootable with `syslinux`.
- **Linux-ready** — drive letters, case-insensitive paths, `#!/usr/bin/env cmd` shebangs, argument
  translation for native programs, `CMD_EXE_RUNNER=wine` for the odd `.exe`.
- **COMMAND.COM** — start it as `command` and extensions are off, as in DOS; `MEM`, `JOIN`,
  `DELTREE`, `LH` and the resident programs an `AUTOEXEC.BAT` loads (`SMARTDRV`, `MSCDEX`, `KEYB`,
  `SHARE`, `NLSFUNC`, `APPEND`) are there, checked against MS-DOS 6.22 itself, and `command /p` boots from `CONFIG.SYS` with its startup menu
  (`MENUITEM`, `SUBMENU`, `MENUDEFAULT`, `INCLUDE`, `%CONFIG%`) into `AUTOEXEC.BAT`.

## 🧩 Support matrix

The full rule-by-rule list is [`docs/SPEC.md`](docs/SPEC.md); this is the summary.

| Area | Status | Notes | Reference |
| --- | :---: | --- | --- |
| [Percent expansion](https://ss64.com/nt/syntax-args.html) (`%VAR%`, `%~dp0`, `%VAR:~n,m%`) | ✅ | | [cmd](https://learn.microsoft.com/windows-server/administration/windows-commands/cmd) |
| [Delayed expansion](https://ss64.com/nt/delayedexpansion.html) (`!VAR!`) | ⚠️ | per command rather than per token | [setlocal](https://learn.microsoft.com/windows-server/administration/windows-commands/setlocal) |
| Blocks, `IF`, `FOR`, `GOTO`, `CALL` | ✅ | | [for](https://learn.microsoft.com/windows-server/administration/windows-commands/for) |
| Redirection | ✅ | | [redirection](https://learn.microsoft.com/previous-versions/windows/it-pro/windows-xp/bb490982(v=technet.10)) |
| Pipes | ⚠️ | programs stream; two internal sides run one after the other | |
| Internal commands | ⚠️ | `DIR` and `COPY` partial; `ASSOC`/`FTYPE` last for the session | [commands](https://learn.microsoft.com/windows-server/administration/windows-commands/windows-commands) |
| Applets (`find`, `findstr`, `sort`, `more`, `where`, `timeout`, `choice`, `xcopy`, `robocopy`, `attrib`, `fc`, `tree`, `tasklist`, `taskkill`, `ping`, `forfiles`, `replace`, `mode`, `doskey`, `clip`, `certutil`, `reg`, `setx`) | ⚠️ | common switches | |
| Interactive prompt | ✅ | console keys, history, Tab completion, DOSKEY macros, ANSI `PROMPT` | [doskey](https://learn.microsoft.com/windows-server/administration/windows-commands/doskey) |
| Network tools (`hostname`, `whoami`, `ipconfig`, `netstat`, `nslookup`) | ⚠️ | Linux reads `/proc` and `/sys`; `nslookup` is non-interactive | [ipconfig](https://learn.microsoft.com/windows-server/administration/windows-commands/ipconfig) |
| Media (`format`, `sys`, `label`, `vol`, `subst`, `join`, `mountvol`) | ⚠️ | removable media and disk images only; `SUBST`/`JOIN` last for the session | [format](https://learn.microsoft.com/windows-server/administration/windows-commands/format) |
| COMMAND.COM (`mem`, `deltree`, `lh`, `smartdrv`, `mscdex`, `keyb`, `share`, `nlsfunc`, `append`, `CONFIG.SYS` menu) | ⚠️ | `MEM` shows a fixed DOS memory layout; `APPEND` does not redirect file lookups | |
| ECHO ON command echo | ⚠️ | shows the expanded line, not cmd's re-rendering | |
| OEM code pages | — | input is UTF-8 or Latin-1 | |

`✅` full · `⚠️` partial, explained in the row · `—` unsupported.

## 📦 Installation

Download the archive for your platform from the
[latest release](https://github.com/Hawkynt/Cmd/releases/latest) (or a
[nightly](https://github.com/Hawkynt/Cmd/releases)) and put `cmd` on your `PATH`. Linux, macOS
and Windows on x86-64 are built; any platform Rust supports can build it from source:

```bash
cargo install --git https://github.com/Hawkynt/Cmd cmd
```

For the COMMAND.COM dialect, link or copy the binary as `command`.

On Linux and macOS two scripts do this for you. Each installs `cmd` and a `command` link into
`~/.local/bin` (`--bin-dir DIR` to change it):

```bash
./install.sh                                   # build this checkout and install it
curl -fsSL https://raw.githubusercontent.com/Hawkynt/Cmd/main/update.sh | sh   # newest release
```

Once installed, `cmd` keeps itself current: `cmd --update` installs the newest release when it is
newer (`--channel nightly` for nightlies, `--force` to reinstall), and `cmd --update-from-source`
clones the repository, builds it and installs that. Both work in a temporary folder under
`~/.cache/cmd` that they remove again.

## 🚀 Quick start

```bash
cat > hello.bat <<'EOF'
@echo off
setlocal enabledelayedexpansion
for /l %%i in (1,1,3) do (
  set /a square=%%i*%%i
  echo %%i squared is !square!
)
EOF
cmd hello.bat
```

```text
1 squared is 1
2 squared is 4
3 squared is 9
```

`cmd /c "echo %OS% & ver"` runs one command line, `cmd` alone opens the prompt, and a batch file
starting with `#!/usr/bin/env cmd` runs directly once it is executable.

On Windows a batch file runs inside the calling cmd.exe, so what it `SET`s and where it `CD`s stays.
To get that in a Unix shell, add `eval "$(cmd --shell-init bash)"` (or `zsh`, `sh`; fish:
`cmd --shell-init fish | source`) to its startup file; `cmd setvars.bat` then changes the shell.

## ⚙️ Configuration

| Variable | Effect |
| --- | --- |
| `CMD_DRIVES` | Extra or replaced drive letters: `C=/home/me/c;E=/mnt/data`. By default `C:` is `$HOME`, `Z:` is `/`, `A:`/`B:`/`D:` the first mounted floppy, portable disk and optical disc. |
| `CMD_EXE_RUNNER` | Program that runs Windows `.exe`/`.com` files, e.g. `wine`. |
| `CMD_CONFIG` | The `CONFIG.SYS` that `/P` boots from (default `C:\CONFIG.SYS`, `AUTOEXEC.BAT` beside it). |
| `CMD_SYS_SOURCE` | The folder whose files `SYS X:` copies onto the medium. |
| `CMD_REGISTRY` | The `.reg` file `REG` and `SETX` keep the registry in (default `~/.config/cmd/registry.reg`). |
| `CMD_CLIPBOARD` | A file that receives what `CLIP` copies, instead of the desktop clipboard. |
| `CMD_ENV_EXPORT` | File that receives the shell commands replaying a batch file's `SET`/`CD` (set by `--shell-init`). |

Switches follow cmd: `/C`, `/K`, `/Q`, `/E:ON|OFF`, `/V:ON|OFF`, plus `/P` to boot like MS-DOS 6.

## 🏗️ Architecture

Two crates. `cmd-core` is the domain — the phases, the parser, the interpreter, the built-ins and
the applets — and depends on nothing but the standard library; it reaches files, programs, the
console and the clock only through the `Host` trait, and speaks only Windows paths. `cmd` is the
binary: it parses the command line and implements `Host` for the real operating system, which is
where drive letters become directories and case-insensitive lookup happens. The in-memory host in
`crates/cmd-core/tests` shows the domain running without any OS at all.

## ⚠️ Limitations

- When both sides of a pipe are internal (built-ins, applets, blocks), the left side runs to the end
  before the right side starts; any program in a pipe streams.
- Exit statuses above 255 are truncated by Unix (`9009` arrives as `49`).
- Console colors, `TITLE` outside a terminal and `PAUSE`'s single-key wait are approximations.
- The `.bat`/`.cmd` difference in when built-ins clear `ERRORLEVEL` is not modelled.

## 🛠️ Building

```bash
cargo build --release
cargo test                       # the fast tier: unit tests and the conformance corpus
cargo test -- --include-ignored  # everything, including the Wine oracle (needs wine)
```

## 🤝 Contributing

Behaviour changes start in [`docs/SPEC.md`](docs/SPEC.md) and a corpus case in `tests/corpus`; see
[`CONTRIBUTING.md`](CONTRIBUTING.md) and [`AGENTS.md`](AGENTS.md).

## 🆘 Getting Help

Open an [issue](https://github.com/Hawkynt/Cmd/issues) with the smallest batch file that behaves
differently from cmd.exe, what cmd.exe prints, and what Cmd prints.

## ❤️ Support

If this project saves you time or money, consider supporting its development:

[![GitHub Sponsors](https://img.shields.io/badge/GitHub-Sponsor-EA4AAA?logo=githubsponsors)](https://github.com/sponsors/Hawkynt)
[![PayPal](https://img.shields.io/badge/PayPal-Donate-00457C?logo=paypal)](https://www.paypal.me/hawkynt)

## 📜 License

Licensed under LGPL-3.0-or-later — see [LICENSE](LICENSE).
