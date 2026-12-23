# Specification

This document is authoritative: when the code and this file disagree, the code is wrong unless the
same change revises the specification. Every rule here has, or will get, a case in the conformance
corpus (`tests/corpus`). Statuses: ✅ implemented · ⚠️ partial (the gap is named) · ❌ not yet.

## 1. Scope

Two interpreters, one engine:

| Dialect | Started as | Command extensions | Delayed expansion |
| --- | --- | --- | --- |
| **cmd** | `cmd` | on (`/E:OFF` turns them off) | off (`/V:ON` or `SETLOCAL ENABLEDELAYEDEXPANSION`) |
| **COMMAND** | `command`, `command.com` (argv[0]) | off, cannot be enabled | unavailable |

COMMAND.COM is modelled as cmd with extensions off; the differences that matter to batch files —
no `SETLOCAL`, `CALL :label`, `GOTO :EOF`, `SET /A`, `SET /P`, `IF /I`, comparison operators,
`FOR` switches, `%~` modifiers, `%VAR:~n,m%` — all hang off that one switch. What the dialect
changes beyond that is taken from COMMAND.COM's own source (MS-DOS 4.0, MIT, see §10):

- `GOTO` searches from the **top** of the file, compares at most the first **8** characters of the
  label (case-insensitive) and, for a label shorter than 8, needs a blank or the line end after it in
  the file. A missing label prints `Label not found` and ends the batch file.
- A bare `ECHO` prints `ECHO is off` / `ECHO is on` (no period); an unknown command prints
  `Bad command or file name` and leaves ERRORLEVEL alone.
- Phase 2 is COMMAND.COM's: only `|`, `<`, `>`, `>>` are operators; `&`, `&&`, `||`, `(`, `)` and
  `^` are plain text (`(echo x)` is a bad command), and so is a handle number: there are no `2>`
  and `1>`, so `echo 1>x` writes `1` to `x` and `echo 2>nul` prints nothing. `IF [NOT] ERRORLEVEL n`, `IF [NOT] EXIST file`
  (files and devices; a directory does not exist) and `IF [NOT] s1==s2` with COMMAND.COM's own
  comparison (`TBATCH2.ASM`): the first string runs to a delimiter, anything up to the next `==` is
  passed over, the second string runs to a delimiter, quotes mean nothing and case counts; no ELSE,
  no `/I`, no `EQU`… (*Syntax error*). `FOR` splits its set at delimiters regardless of quotes, takes
  no switches (*Syntax error*) and no nested FOR (*FOR cannot be nested*). A line with a syntax error
  is reported and skipped; the batch file goes on. ECHO ON shows the line as read.
- `SET` stores the name in upper case, knows no `set "x=y"` quoting and clears a missing variable
  silently; there are no dynamic variables (`%ERRORLEVEL%`, `%CD%`, `%RANDOM%`, … are undefined); `CHOICE` takes MS-DOS 6's syntax (`/C[:]keys /N /S /T[:]c,nn text`).

## 2. Ubiquitous language

| Term | Meaning |
| --- | --- |
| **physical line** | One line of the batch file, without its CR/LF. |
| **logical line** | What one parse consumes: a physical line, plus the lines a caret continuation or an open block pulls in. |
| **phase** | One of the six transformation steps of a logical line (§3). |
| **block** | A parenthesized command list; may span physical lines. |
| **frame** | One running batch context: script, position, parameters, SETLOCAL base. `CALL` pushes one. |
| **parameter** | `%0`–`%9`, `%*`; shifted by `SHIFT`. |
| **FOR variable** | `%%X` in a batch file, `%X` on the command line; one letter, case-sensitive. |
| **rendering** | The text cmd prints for a parse tree under ECHO ON (§3 phase 3). |
| **OEM code page** | The single-byte page (437 or 850) a line that is not UTF-8 is read in and text for files and pipes is written in (§3 phase 0). |
| **inherited FOR variable** | A FOR variable of a calling frame, visible inside the FOR bodies of the called frame (§5.1). |
| **ERRORLEVEL** | The status variable commands set; `IF ERRORLEVEL n` means "≥ n". |
| **success code** | The status `&&` and `||` look at. For programs it equals their exit code; built-ins report it separately and often leave ERRORLEVEL alone. |
| **extensions** | The cmd-only behaviour of §1. |
| **Windows path** | `X:\dir\name.ext`: the only kind of path the interpreter (the domain) speaks. |
| **host** | The port through which the domain reaches files, programs, the console and the clock. |
| **drive map** | The host's table from drive letters to host directories, devices and disk images. |
| **medium** | A floppy, portable disk or optical disc the host found, mounted or not. |
| **drive state** | *ready* (its root can be read), *not ready* (a medium without a file system the host can reach) or *missing* (no such drive). |
| **native program** | A host executable that is not a Windows program (no `.exe`/`.com`/`.bat`/`.cmd`), found by §5.4. |
| **wildcard expansion** | Replacing an unquoted `*`/`?` argument of a native program by the names it matches (§8). |
| **applet** | A Windows or DOS console tool reimplemented because Unix has no such tool, or one of that name doing something else (§7). |

## 3. Phases

A logical line goes through these phases, in this order. The order is the reason batch files behave
the way they do, so it is reproduced exactly.

### Phase 0 — reading ✅

- Line endings are CRLF or LF; a trailing CR is removed. A UTF-8 BOM is skipped.
- A first line starting with `#!` is blanked (not removed, so line numbers stay), so a batch file
  may carry a shebang: `#!/usr/bin/env cmd`.
- A line that is not valid UTF-8 is decoded with the **OEM code page**: the page `CHCP` selected
  when that is 437 or 850, else `CMD_CODEPAGE` when set to one of them, else **437**. The
  interpreter's other defaults are US ones (the date format, `MODE CON` reporting 437) and 437 is
  COMMAND.COM's own default; a Western European user sets `CMD_CODEPAGE=850` or runs `chcp 850`. A
  valid UTF-8 line is always read as UTF-8. Bytes below 0x80 are ASCII on every page. cmd.exe reads
  each line only when it gets to it, so `CHCP` decodes the running batch files again from the next
  line on. cmd.exe under 65001 turns such bytes into U+FFFD; this reads them as 437 instead, so a
  DOS batch file still works on a UTF-8 terminal.
- `CHCP` (cmd) reports *Active code page: n*, 65001 until a page is chosen; `CHCP 437` and
  `CHCP 850` select an OEM code page, `CHCP 65001` goes back to UTF-8, any other number is an
  *Invalid code page* (ERRORLEVEL 1). While 437 or 850 is selected, text written to a file or a pipe
  is encoded in it (a character the page lacks becomes `?`), so a batch file stored in that page
  writes back the bytes it was read from; the console always gets Unicode, `>con` included
  (the terminal it opens is the console, §5.2). Recorded from cmd.exe
  (tests/corpus/codepage-850). COMMAND keeps reporting 65001 and writes UTF-8.

### Phase 1 — percent expansion ✅

Runs on each physical line **before** anything is tokenized, so an expanded `&`, `|` or `>`
separates commands. In a batch file:

- `%%` → `%`.
- `%0`–`%9` → the parameter (empty when absent); `%*` → every original parameter after `%0`,
  unaffected by `SHIFT`, leading delimiters removed.
- `%~[mods]n` → the parameter with path modifiers (§3.1).
- `%NAME%` → the variable; undefined → **removed**. A `%` without a closing `%` is removed.
- `%NAME:~start[,length]%` → substring; negative start counts from the end, negative length
  drops characters from the end, everything is clamped.
- `%NAME:old=new%` → case-insensitive replacement of every occurrence; `*old` replaces everything
  up to and including the first occurrence.

On the command line (`/C`, `/K`, the prompt) an undefined `%NAME%` stays as written, `%%` stays
`%%` and parameters do not exist.

Given `set v=a&b` · when `echo [%v%]` runs · then `[a` is printed and `b]` runs as a command.

#### 3.1 Path modifiers ✅

`f` full path · `d` drive · `p` directory with trailing `\` · `n` name · `x` extension · `s` short
name (ignored: hosts have none) · `a` attributes · `t` timestamp · `z` size · `$VAR:` the first
match on the directories listed in `VAR`. Combinations print `a t z` first, then `d p n x`, separated
by spaces. `%~0` with `f/d/p/n/x` refers to the running script itself, not to how it was invoked,
until a `SHIFT` moves `%0`.

### Phase 2 — parsing ✅

The expanded logical line becomes a tree (§4). Carets are removed here (`^x` → literal `x`); quotes
are kept in the text and protect what they enclose. A caret at the very end of a physical line joins
the next physical line (itself percent-expanded first).

The context-sensitive rules, all checked by the corpus:

- `(` opens a block only where a command starts; elsewhere it is literal (`echo (hi)`).
- `)` closes a block only while one is open; elsewhere it is literal. Inside a block an unquoted,
  unescaped `)` always closes, also in the middle of an `ECHO`.
- A digit is a handle (`2>`) only at the start of a token: `echo test1>f` writes `test1`.
- Redirections are removed from the command text but the spaces around them stay:
  `echo hi >f 2>&1` writes `hi␠␠`.
- `REM` swallows the rest of the physical line, operators included; inside a block it also
  swallows a `)` on that line, leaving the block open.
- A line whose first command character is `:` is a label (not executed, not echoed).
- The command of `IF` and `FOR` runs to the end of the line: `if 1==2 (echo a) & echo b` runs
  neither. `ELSE` is recognized only after a parenthesized `IF` command, and the `ELSE` command is
  equally greedy.
- `@` before a command hides it from ECHO ON.
- An open block at the end of the line makes the reader append the next physical line.
- A syntax error ends all batch processing (every frame), as cmd does.

### Phase 3 — echo ✅

With ECHO ON, a logical line not starting with `@` is printed after a blank line and the rendered
prompt, **as cmd re-renders its parse tree** (*rendering*). Every command is followed by a blank
(a bare word such as `echo` is not); redirections move behind the command with their handle made
explicit; the blanks between two redirections are dropped, a blank before an argument is kept
(`echo 2>f x` prints ` x`); IF comparisons get blanks around the operator; the lines of a block
are joined like `&` with a line break in place of the `&`, framed by line breaks unless its first
line is an `&` chain (cmd's `&` takes the rest of the block as its right side). Recorded from
cmd.exe with `PROMPT $G` (tests/corpus/quirks-echo-on, quirks-echo-render, quirks-echo-blocks):

| Source | Shown |
| --- | --- |
| `echo a & echo b` | `echo a   & echo b ` |
| `echo a && echo b`, `\|\|`, `\|` | `echo a   && echo b `, likewise |
| `>f1.txt echo x` | `echo x 1>f1.txt ` |
| `echo x 2>&1 >nul` | `echo x  2>&1 1>nul ` |
| `echo y>f2.txt 2>nul` | `echo y 1>f2.txt 2>nul ` |
| `echo s>nul & echo t` | `echo s  1>nul  & echo t ` |
| `(echo r) >nul` | `(echo r ) 1>nul ` |
| `if 1==1 (echo a) else (echo b)` | `if 1 == 1 (echo a )  else (echo b ) ` |
| `(` / `echo one` / `echo two` / `)` | `(` / `echo one  ` / ` echo two ` / `) ` |
| `(` / `echo a & echo b` / `echo c` / `)` | `(echo a   & echo b  ` / ` echo c ) ` |
| `for %%i in (a b) do echo %%i` | `for %i in (a b) do echo %i `, then `echo a `, `echo b ` |

COMMAND echoes the line as read.

### Phase 4 — FOR variable substitution ✅

Inside a FOR body, `%X` (written `%%X` in a batch file, phase 1 having halved it) and `%~[mods]X`
are substituted on every execution. In `%~nxf` with variable `f`, the longest modifier run that is
followed by an active variable wins. Inner loops shadow outer ones. Substituted text is never
re-parsed: an `&` in a file name stays literal.

### Phase 5 — delayed expansion ✅

With delayed expansion on, text containing `!` is expanded again: `!NAME!` (with the same
substring and replacement edits as phase 1), undefined → removed, a lone `!` removed, `^x` → `x`.
Text without `!` is left alone, carets included. The unit is the whole command, not the token: one
`!` anywhere takes the carets out of every token, quoted ones and IF operands included, and
`^!` is a literal `!`. Recorded from cmd.exe with x=1: `echo ^^^^ ^^!x!` prints `^ !x`,
`echo !x! ^^^^ "^^" ^^^^!x!` prints `1 ^ "^" ^1`, `echo ^^^^` prints `^^`, and `echo hi >!f!`
writes to the file `f` names (tests/corpus/quirks-delayed-tokens).

## 4. Phase 2 grammar

The grammar in the notation of Polypiler's `.pgram` files, so that both projects can read the same
command language. Tokens come from a character-level lexer with two pieces of state, which is where
cmd stops being context-free: the **block depth** (whether `)` and newline terminate) and the
**token start** flag (whether a digit is a handle). Quotes and carets are handled by the lexer:
`WORDCHARS` is any run of characters that are neither operators nor (at depth > 0) `)`, with `"…"`
spans and `^x` escapes inside it.

```
@start "Line"
@tokens """
AMP '&'                # not followed by '&'
AND '&&'
OR '||'
PIPE '|'               # not followed by '|'
LPAREN '('             # only where a command starts
RPAREN ')'             # only while depth > 0
NL '\n'                # only while depth > 0; otherwise the logical line ends
AT '@'
REDIR                  # [0-9]?('>'|'>>'|'<') at token start, or a lone '>' '>>' '<'
DUP                    # REDIR followed by '&' DIGIT
WORD                   # WORDCHARS
REST                   # everything to the end of the physical line (after REM or ':')
END
"""

Line:        AT? Seq END
Seq:         AndOr (AMP AndOr)* AMP?
AndOr:       Pipeline ((AND | OR) Pipeline)*
Pipeline:    Command (PIPE Command)*
Command:     AT* ( Block | If | For | Rem | Label | Simple | <empty> )

Block:       LPAREN (NL* Seq)* NL* RPAREN Redirection*
Simple:      (WORD | Redirection)+                 # the text keeps its spaces, minus redirections
Redirection: REDIR WORD | DUP
Rem:         'rem' REST
Label:       ':' REST

If:          'if' IfFlag* Condition Body
IfFlag:      '/i' | 'not'
Condition:   'exist' Operand | 'defined' Operand | 'errorlevel' Operand | 'cmdextversion' Operand
           | Operand '==' Operand
           | Operand ('equ' | 'neq' | 'lss' | 'leq' | 'gtr' | 'geq') Operand
Operand:     WORD                                  # quotes kept; the left one also ends at '=='
Body:        Block 'else' Seq                      # IF only
           | Block Seq-continuation                # the block is the first command of the Seq
           | Seq

For:         'for' ForSwitch* '%' VAR 'in' LPAREN SetText RPAREN 'do' Body
ForSwitch:   '/d' | '/l' | '/r' Root? | '/f' Options?
```

Keywords are matched case-insensitively and only as whole words. The tree types are in
`crates/cmd-core/src/ast.rs`; the parser is `crates/cmd-core/src/parse.rs`.

## 5. Execution

### 5.1 Frames and control flow ✅

- `GOTO label` searches from the line after the current one to the end, then from the top. Labels
  compare case-insensitively up to the first delimiter. A missing label ends all batch processing.
- An interrupt answered with Y ends all batch processing (§8).
- `GOTO :EOF` and `EXIT /B [n]` leave the current frame; `EXIT [n]` ends the interpreter. Without
  `n`, the code is the current ERRORLEVEL.
- `CALL :label args` pushes a frame on the same script (`%0` is `:label`); `CALL file.bat args`
  pushes one on another script. A batch file named without `CALL` **replaces** the running one.
- A frame's lines run against the streams of the line that started it: `call x.bat >log 2>&1`,
  `call :sub >log` and `call x.bat <input` send all that the frame prints (ECHO ON's echoed
  commands included) to the redirection, or read from it, and a redirection on a line inside the
  frame still applies on top (recorded from cmd.exe, corpus case `call-redirect`). COMMAND.COM
  keeps the caller's streams instead: the redirection on a `CALL` or on a line naming a batch file
  only creates the file (recorded from MS-DOS 6.22, corpus-command case `call`).
- A batch file named without `CALL` from a called frame returns to that frame's caller when it
  ends. Named on a redirected line, it runs against that redirection, and when it ends all batch
  processing ends: no caller resumes (recorded from cmd.exe, corpus case `call-chain`; Wine returns
  to the caller). COMMAND.COM returns to the caller either way.
- `CALL command` percent-expands its text a second time (`call echo %%x%%`), starts from
  ERRORLEVEL 0, and runs the command. `(call )` sets ERRORLEVEL 0, `(call)` sets 1.
- The FOR variables active at a `CALL` stay defined in the called frame, but only inside a FOR
  body of that frame (*inherited FOR variables*): there `%%a` of the caller is substituted
  (phase 4), the callee's own variables shadowing it; outside any FOR body of the callee they are
  plain text (`echo %%a` prints `%a`). This carries through every level of nesting, works for a
  called batch file as for a label, and path modifiers apply (`%%~nxa`).
- `SETLOCAL` saves environment, current directories, extensions and delayed expansion (32 levels
  per frame); `ENDLOCAL` restores; a frame's leftover levels are restored when it ends.
  `endlocal & set x=%x%` works because phase 1 ran before `ENDLOCAL`.

### 5.2 Redirection and pipes ✅

- `>`, `>>`, `<`, `n>`, `n>&m` are applied left to right. `NUL` discards, `CON` is the console: output sent to it reaches the terminal even while the
  interpreter's own stdout is redirected (`/dev/tty` on Unix, `CONOUT$` on Windows), and goes to
  stdout only when there is no terminal.
  An unopenable target reports *The system cannot find the path specified.* and skips the command.
- Each side of `a | b` runs as a child interpreter: changes to variables or the current directory
  do not survive it. ERRORLEVEL afterwards is the right side's.
- **Pipes stream.** A side that is a program runs at the same time as the other side, joined by an
  OS pipe. When the right side is a program it starts first and the left side, whatever it is,
  writes into it as it runs. When only the left side is a program, the right side reads its output
  as it is produced. In a chain of programs (`a | b | c`) all of them run at once. `FIND`,
  `FINDSTR` and `MORE` read their input line by line, so their output appears as the input arrives
  (`SORT` needs all of it first, as on Windows).
- An internal **left** side (built-in, applet, block, batch file) runs, as cmd.exe runs it, in a
  child interpreter — this interpreter started again with `/d /c` and the side's text, `/E:OFF`
  when extensions are off — whatever the right side is, and the right side runs here, so both run
  at once and the output streams. The child gets the environment, the current directory and the side
  re-rendered from its tree: a simple command as written, trailing blanks included; inside a
  compound command every command trimmed, the lines of a block joined by ` & ` and the block
  framed as `( … )`; the active FOR variables are filled in
  (phase 4) and a simple command also passes through phase 5 here, while a block, IF or FOR
  reaches the child with its `!var!` untouched. The child runs with delayed expansion off and,
  the text being a new command line, phases 1 and 2 run again. Recorded from cmd.exe:
  `echo x| more` prints `x`, `echo x | more` and `(echo x) | more` print `x `;
  `(echo a& echo b) | more` prints `a ` and `b `;
  `echo a^&b | more` prints `a` and reports `'b'` as unknown, `echo a^^^&b | more` prints `a&b `;
  `echo %%path%% | more` prints the expanded PATH; `(echo !v!) | more` prints `!v! ` while
  `echo !v! | more` prints the value; `CALL :label | more` finds no label (*Invalid attempt to
  call batch label outside of batch script.*, ERRORLEVEL 1). A side that names an unknown command
  stays in this interpreter, so that it can end the batch file with 255 (§5.3). COMMAND runs the
  sides one after the other, as COMMAND.COM did through a temporary file, and so does a host that
  cannot start a child.
- When the reading side has gone, the left side reports *The process tried to write to a
  nonexistent pipe.* once and stops. cmd keeps running it (an endless producer would never end); a
  Unix shell ends it, and so does this.

### 5.3 ERRORLEVEL ✅

Programs set ERRORLEVEL to their exit code. Built-ins set it to 1 on failure. On success `MD`,
`CD`, `TYPE`, `COPY`, `DEL`, `REN`, `MOVE`, `RD`, `DIR`, `VOL`, `CHCP`, `MKLINK`, `DATE`, `TIME`,
`SETLOCAL`, `PUSHD`, `POPD`, `VERIFY`, `VER` and `CALL command` reset it to 0 (after the command:
what CALL runs still sees the caller's ERRORLEVEL, recorded from cmd.exe and MS-DOS 6.22), while `ECHO`, `IF`,
`FOR`, `SHIFT`, `GOTO`, `TITLE`, `CLS`, `COLOR`, `BREAK`, `REM`, `PATH`, `PROMPT`, `SET`, `SET /A`,
`SET /P`, `ENDLOCAL`, `ASSOC` and `CALL :label` leave it alone (recorded from cmd.exe); `EXIT /B n` sets it. `SET /A` errors set the message's id
(*Divide by zero error.* 1073750993 and so on). An unknown command sets 9009; a missing `GOTO` label
sets 1 and ends the batch file. A batch file that runs off its end makes `cmd /c x.bat` return its
**last command's** code, not ERRORLEVEL (a final `ECHO` returns 0); a syntax error or an invalid `%~`
ends it with 255, and so does an unknown command in a pipe (cmd.exe runs pipe stages in child
processes). `cmd /c unknown` returns 1 although ERRORLEVEL is 9009 inside. In a `.cmd` file (not a `.bat`) `SET`, `PATH`, `PROMPT`, `ASSOC`,
`FTYPE`, `DPATH` and `APPEND` set ERRORLEVEL to 0 on success. In COMMAND no internal command
changes ERRORLEVEL, whether it fails or succeeds (recorded from MS-DOS 6.22: `COPY`, `DEL`, `DIR`
and `TYPE` keep a FIND's 1 through their own errors); only `CALL`, `FOR` and `IF` pass on what the
commands they run set. On Unix a process exit status keeps only the low 8 bits (9009 → 49).

### 5.4 Program lookup ✅

A name with a path is resolved against the current directories; otherwise the current directory,
then (COMMAND, `APPEND /X:ON`) every folder of APPEND's data path (§6), then every `PATH` entry. In each place: the name itself when it has an extension, then the name
with each `PATHEXT` extension, then (non-Windows) a native executable without extension, then for a
missing `name.exe` or `name.com` a native `name`. `.bat`/`.cmd` run in this interpreter. Programs
get their arguments split by the Microsoft C runtime rules; on Windows the raw command line is
passed instead, and so it is to this interpreter itself on any host (`cmd /c echo "a"` keeps its
quotes; §8).

An applet (§7) runs unless the lookup found a Windows program (`.exe`, `.com`, `.bat`, `.cmd`) of
that name — so on Windows the real `fc.exe` wins — except under COMMAND, where the DOS applet always
wins (Windows' `choice.exe` does not take `/T:c,nn`). `cmd`/`command` not on `PATH` is this
interpreter (`COMSPEC`). A tool named by a path that does not exist (`C:\DOS\SMARTDRV.EXE` in an
`AUTOEXEC.BAT`, `%SystemRoot%\System32\xcopy.exe`) is the applet of that file name.

A program that cannot be started is reported as cmd.exe reports it, never with the host's error
number, and ERRORLEVEL is the Windows error code: a file without execute permission *Access is
denied.* (5, inferred from the codes below rather than recorded); a file that is no program of this
machine *This version of path is not compatible with the version of Windows you're running. Check
your computer's system information and then contact the software publisher.* (216, recorded); a
program that has gone *'x' is not recognized as an internal or external command, / operable program
or batch file.* (9009).

## 6. Commands

**Usage help.** Every internal command and every applet answers `/?` as its first argument with
its usage instead of running; a built-in leaves ERRORLEVEL alone, a tool sets it to 0; `/?` after another argument is an ordinary argument
(`echo x /?` prints `x /?`). `IF /?`, `FOR /?` and `REM /?` count too. `HELP` lists the commands of
the dialect with a one-line summary each, `HELP x` equals `x /?` (both ERRORLEVEL 1, as help.exe), and a name without help reports
*This command is not supported by the help utility.  Try "x /?".* on stdout (ERRORLEVEL 0). The texts are
this implementation's own, written in cmd.exe's layout — a one-sentence summary, the syntax, then
one entry per parameter or switch — and describe what this implementation does; COMMAND prints
the same entries in a narrower column. They are not Microsoft's: no script matches on help
output, and copying several hundred lines of Microsoft's prose is not ours to do. `SMARTDRV /?`
keeps MS-DOS's own behaviour (§7).

| Command | Status | Notes |
| --- | :---: | --- |
| `ECHO` | ✅ | `echo.` `echo:` `echo(` `echo/` print the rest; a bare `ECHO` prints the state. |
| `SET` | ✅ | `name=value` (trailing spaces kept), `"name=value"rest`, prefix listing, `/A`, `/P`. |
| `SETLOCAL`, `ENDLOCAL` | ✅ | |
| `IF` | ✅ | `==` compares strings; `EQU`… compare numbers (decimal, `0x`, octal) when both sides are numbers. |
| `FOR` | ✅ | Plain, `/D`, `/R`, `/L`, `/F` (`eol skip delims tokens usebackq`, strings, files, command output). |
| `GOTO`, `CALL`, `SHIFT`, `EXIT` | ✅ | `SHIFT /n`. |
| `REM`, `::` | ✅ | |
| `CD`/`CHDIR`, `PUSHD`, `POPD`, `X:` | ✅ | One current directory per drive. A missing drive reports *The system cannot find the drive specified.*, a drive that is not ready *The device is not ready.* (ERRORLEVEL 1); COMMAND reports both as DOS did, *Invalid drive specification* and the critical-error prompt *Not ready reading drive A* / *Abort, Retry, Fail?* (`R` tries again, `A` and `F` give up). `PUSHD \\server\share[\dir]` puts the share on the first free letter counting down from `Y:` (cmd.exe starts at `Z:`, which is the host's root here) and changes to it; the `POPD` that leaves it takes the letter off again. An unreachable share reports *The network name cannot be found.*; `CD` of a UNC path prints the path as written in single quotes, then *CMD does not support UNC paths as current directories.* (ERRORLEVEL 1 both). |
| `MD`/`MKDIR`, `RD`/`RMDIR` | ✅ | `MD` creates intermediate directories; `RD /S /Q`. |
| `DEL`/`ERASE` | ✅ | `/S /Q /F /P /A[[:]attributes]`; asks before `*` (*path\*, Are you sure (Y/N)?*, the answer echoed). Without `/A` hidden and system files are left alone; `/A` alone takes every file, `/A:attributes` those with (`-`: without) each of `R H S A I L`. `/P` asks *path, Delete (Y/N)?* for each file and deletes only on `Y`; the answer comes from the console, or from the first character of a line of redirected input. A read-only file is deleted only with `/F`; without it DEL names the file on stdout and reports *Access is denied.* on stderr, leaving ERRORLEVEL alone. *Could Not Find path* only when no file matches the pattern at all; a miss does not set ERRORLEVEL. COMMAND, as MS-DOS 6.22: one name and `/P` only (another switch: *Invalid switch -  /x*, as typed); hidden and system files are left alone; a folder or `*.*` first asks *All files in directory will be deleted!* and *Are you sure (Y/N)?* on stdout, the key echoed and the line ended only after `Y` (after `N` a carriage return alone); on the console *Required parameter missing*, *Too many parameters - x*, *File not found*, *Path not found* and, per read-only file, *Access denied*. |
| `COPY` | ✅ | Files, wildcards, `a+b` concatenation (also `a + b`). `/A` and `/B` apply to the file they follow and every later file up to the next switch; before any file they set the mode of all. An ASCII source is read up to its first Ctrl+Z (0x1A); an ASCII destination gets one Ctrl+Z appended; a binary copy is byte-exact. A single-file copy defaults to binary; a concatenation (`+`, or several matches copied to one file) defaults to ASCII for sources and destination, and lists each source's name before *n file(s) copied.* More than one destination is *The syntax of the command is incorrect.* (on stdout, as cmd.exe prints it). COMMAND, as MS-DOS 6.22: the count reads *n file(s) copied* without a period; wildcard and folder sources and every source of a concatenation are listed with their folder as typed, in upper case (`SUB\A.TXT`); `a+b` without a destination joins into `a`; a missing source of a concatenation is passed over (all missing: *0 file(s) copied*). On the console: *Required parameter missing*, *Too many parameters*, *File not found - NAME* (a `*` widened to `?`s as in an FCB: `NOSUCH??.TXT`) and *File cannot be copied onto itself*, each followed by *0 file(s) copied*, and *Path not found* for a missing destination folder, with no count. |
| `MOVE`, `REN`/`RENAME` | ✅ | Wildcard renames (`*.txt *.bak`). |
| `TYPE` | ✅ | A file that starts with the UTF-16 mark is shown as text (cmd). COMMAND, as MS-DOS 6.22: one file, read as text up to its first Ctrl+Z; on the console *Required parameter missing*, *Too many parameters - x* (as typed), *Invalid filename or file not found* (a wildcard), *Access denied  - X* (a folder; two blanks), *Path not found - X* and *File not found - X* (upper case). |
| `DIR` | ✅ | `/B`, `/S`, `/A[[:]attributes]` (the filter DEL uses: without `/A` hidden and system files are left out), `/O[[:]order]` (`N` name, `E` extension, `S` size, `D` date, `G` folders first, `-` reversing the next letter; `/O` alone is `/OGN`), `/W` (names in columns as wide as the longest name plus two, as many as the console's width holds, 80 without one, folders as `[name]`), `/P` (on the console, *Press any key to continue . . .* after each screenful). A listing of every name in a folder below a root starts with `.` and `..`. The long and wide formats end with *n Dir(s)  free bytes free* when the host knows the volume. `DIRCMD`'s switches are read before the command line's; `/-X` turns a switch off again, and each `/O` adds its keys after those already given (recorded: `DIRCMD=/O-N` with `dir /ON` still lists by `-N`). Equal keys keep the order cmd.exe's C runtime gives a list of up to eight entries (the greatest remaining entry moved to the end, repeatedly); longer lists sort stably, which may order ties differently. COMMAND prints as MS-DOS 6.22's DIR (recorded): upper-case names in 8.3 columns (`NAME     EXT          1,234 mm-dd-yy  hh:mma`, folders ` <DIR>        `), the summary *n file(s)  bytes* counting folders, *bytes free* below it, `/W` with five cells a row and folders in brackets, `/S` closing with *Total files listed:*; it accepts the switches `/P /W /A /O /S /B /L /C`, and answers *Invalid switch -  /x*, *Parameter format not correct - x* for an unknown `/O` key, *Path not found* and *File not found* (`/B` says nothing when nothing matches). VOL prints the same three heading lines. |
| `PROMPT` | ✅ | cmd: `$P $G $L $B $Q $S $_ $$ $N $D $T $V $E $H $A $C $F $+ $M`; `$E` is ESC, so ANSI sequences colour the prompt. `$H` erases with BS SPACE BS; an unknown code ends the prompt (`a$xb` shows `a`). COMMAND knows MS-DOS 6.22's `$Q $$ $T $D $P $V $N $G $L $B $_ $E $H` only and shows nothing for any other code. A bare `PROMPT` restores `$P$G` (COMMAND: removes the variable, and the prompt is the drive and `>`). With ECHO ON a batch file shows the prompt before each command. Recorded from cmd.exe and MS-DOS 6.22. |
| `PATH`, `TITLE`, `VER`, `VOL`, `CHCP`, `VERIFY`, `BREAK`, `CLS`, `COLOR`, `PAUSE` | ✅ | `VER` names the host's operating system in cmd's shape, `<system> [Version <version>]` (COMMAND: `<system> Version <version>`): `Arch Linux [Version 7.3.7-arch1]`, `macOS 15.1 [Version 24.1.0]`, on Windows its own `ver`. `COLOR` is accepted and ignored; `CHCP` reports 65001. |
| `DATE`, `TIME` | ✅ | `/T` prints the date as `Sun 12/20/2026 ` (with the trailing space) and the time as `09:32 AM`. Alone they show *The current date is: Sun 12/20/2026 * / *The current time is:  9:32:10.72* and ask *Enter the new date: (mm-dd-yy) * / *Enter the new time: *, reading a line from the console or redirected input (after which a newline is written); an empty line keeps the clock, the end of input ends with ERRORLEVEL 1. A value on the command line or typed is checked; an invalid one prints *The system cannot accept the date entered.* / *…time entered.* on stdout and asks again. A valid one goes to the host's clock; without the privilege *A required privilege is not held by the client.* (ERRORLEVEL 1). Dates read as month-day-year (`-`, `/` or `.` between, two-digit years 80–99 as 19xx), in the order `CMD_DATE_FORMAT` gives when set; times as `h[:mm[:ss[.cc]]]`. COMMAND uses MS-DOS's texts (`COMMAND.SKL` 1031–1037): *Current date is Sun 12-20-2026*, *Enter new date (mm-dd-yy): *, *Current time is 9:32:10.72a*, *Enter new time: *, *Invalid date* / *Invalid time*; the padding of the time is not yet checked against MS-DOS 6.22. |
| `START` | ✅ | `START ["title"] [/D path] [/B] [/WAIT] [other switches] target [args]` runs the program without waiting (`/WAIT` waits) in the folder `/D` names (`/Dpath` too; a missing one: *The current directory is invalid.*, ERRORLEVEL 9084 as recorded). `cmd`/`command` not on `PATH` is this interpreter, as in §5.4. A URL (a scheme of two or more letters), a folder, or a file with neither a `PATHEXT`/Windows program extension nor the host's executable permission is opened with the desktop's associated program instead (§8); a target that does not exist reports *The system cannot find the file x.* (ERRORLEVEL 1). Without `/B` the program asks for a window of its own titled with the title (default: the target); the switches `/MIN /MAX /LOW … /AFFINITY /NODE` are accepted and ignored. |
| `ASSOC`, `FTYPE` | ✅ | List all, show one, set (`.ext=type`, `type=command`), delete (`.ext=`). Seeded with cmd's own types (`.bat=batfile`, `batfile="%1" %*`, …). Changes are kept in the registry (§8) where Windows keeps them, `HKLM\SOFTWARE\Classes\.ext` (default value, `REG_SZ`) and `HKLM\SOFTWARE\Classes\type\shell\open\command` (default value, `REG_EXPAND_SZ`), so they last and `REG QUERY HKCR\.ext` agrees; the registry overrides the seeded ones. A file whose extension is neither in `PATHEXT` nor a Windows program's, that is not executable on the host, and whose association has an open command runs that command: `%1`/`%L` become the file's full path, `%*` the arguments with their leading separator (`[%*]` gives `[ a b]`), `%2`…`%9` single arguments. An unknown extension reports *File association not found for extension .x* (ERRORLEVEL 1), an unknown type *File type 'x' not found or no open command associated with it.* (ERRORLEVEL 2). |
| `MKLINK` | ✅ | Symbolic link to a file, `/D` to a directory, `/H` hard link, `/J` junction (a directory symlink on Unix). Reports *symbolic link created for l <<===>> t*, *Hardlink created for …*, *Junction created for …*. A relative target stays relative. An existing link name reports *Cannot create a file when that file already exists.*; a missing argument or unknown switch *The syntax of the command is incorrect.* Both set ERRORLEVEL 1. |
| `LH`, `LOADHIGH` | ✅ | COMMAND only: runs the rest of the line; there is no upper memory to load into. `/L:` and `/S` are skipped. |
| `DPATH` | ✅ | `PATH`'s twin for `%DPATH%`: shows it, sets it, clears it with `DPATH ;`. Nothing on Unix searches it. |

Dynamic variables: `%CD%`, `%__CD__%`, `%DATE%`, `%TIME%`, `%RANDOM%`, `%ERRORLEVEL%`,
`%CMDEXTVERSION%`, `%CMDCMDLINE%`, `%HIGHESTNUMANODENUMBER%`. A defined variable of the same name
hides them.

## 7. Applets

On Windows these are separate programs; batch files call them by name. On Unix the same names are
missing or different programs (`find`, `sort`, `timeout`, `hostname`), so when called by their
Windows name (with or without `.exe`/`.com`) the applet runs, unless a real
`.exe`/`.com`/`.bat`/`.cmd` of that name is found. Some exist in one dialect only, as on the real
systems: **COMMAND only** `MEM`, `JOIN`, `DELTREE`, `SHARE`, `NLSFUNC`, `KEYB`, `APPEND`,
`SMARTDRV`, `MSCDEX`; **cmd only** `MOUNTVOL`, `NETSTAT`, `ROUTE`, `NSLOOKUP`, `IPCONFIG`, `HOSTNAME`,
`WHOAMI`, `TASKKILL`, `ROBOCOPY`, `TASKLIST`, `WHERE`, `TIMEOUT`, `FINDSTR`, `PING`, `FORFILES`,
`CLIP`, `SETX`, `REG`, `CERTUTIL`. In the
other dialect the name falls through to program lookup like any unknown command.

| Applet | Status | Notes |
| --- | :---: | --- |
| `FIND` | ✅ | `/V /C /N /I`, files or stdin. An empty string matches no line, so `FIND /V ""` passes every line. |
| `FINDSTR` | ⚠️ | `/I /V /L /R /B /E /X /N /M /C:` (letters may run together, `-` works as `/`); regex `. * ^ $ [..] [^..] \< \> \x`. `/S` searches the folder of each file argument and every folder below, files and folders in one name order; `/G:file` reads the search strings from a file, one a line (every file argument is then a file to search), `/F:file` the names of the files to search, before those on the command line and without wildcards; `/G:/` and `/F:/` read standard input. A line is headed by its file's name — the folder as typed, the name as on disk — unless one file was named in full. Complaints go to stderr behind *FINDSTR: *: after the results *Cannot open x* for a missing file (ERRORLEVEL 1 unless something matched; under `/S` a miss is silent) and *x ignored* for an unknown switch; instead of them, with ERRORLEVEL 2, *Bad command line*, *Argument missing after /g*, *Cannot read strings from x*, *Cannot read file list from x*, *No search strings*. ⚠️ `/O`, `/P`, `/A:` and `/D:` are accepted without effect. |
| `SORT` | ⚠️ | Case-insensitive. `/R` (`/REVERSE`) reverses; `/+n` compares from column n on (1-based; a line that is shorter counts as empty there), then by the whole line; up to 8 lines are ordered by exchange as the C library's `qsort` does, so lines that compare equal may change places. `/C` (`/CASE`) puts a small letter before its capital, `/UNIQUE` keeps the first of equal lines, `/O file` (`/OUTPUT`) writes to a file, which may be the input; `/L C`, `/M n`, `/REC n` and `/T folder` are accepted. Complaints go to stderr with an empty line after them, ERRORLEVEL 1: *Sort position must be greater than zero.*, *Invalid switch.*, *Invalid locale.*, *Input file specified two times.*; a missing file is *nofile.txtThe system cannot find the file specified.*, without a blank. ⚠️ The order is that of `/L C`: Windows' locale puts punctuation in another place. `/U` is not supported. |
| `MORE` | ✅ | When its output is the console of a terminal, stops after each screenful (console height − 1 rows; a line longer than the width counts as several) with `-- More --` and waits for a key: Space shows the next page, Enter the next line, `Q` ends, `F` goes on to the next file, `P n` shows the next n lines, `S n` skips n lines (both read `Lines: ` up to Enter), `=` shows the line number as `-- More [Line: n] --`. The prompt is erased with spaces before output continues. When the console has no more keys the rest goes out unpaged. Output that is not the console passes through unchanged. COMMAND, as MS-DOS 6.22: an empty line comes first, and MORE reads standard input only; any argument is *Too many arguments in command line* (stderr, ERRORLEVEL 1). |
| `WHERE` | ✅ | Each pattern in the current directory and the folders of `PATH`; `$VAR:pattern` in the folders a variable lists, `folder;folder:pattern` in the ones named. A pattern stands for itself and for itself with each extension of `PATHEXT`. `/R dir` searches a folder and everything below it: a folder's files by name (once for every pattern they match), then its subfolders. `/Q` prints nothing, `/F` puts the names in double quotes, `/T` puts size (10 wide), date and time before them (`12/23/2026    8:42:27 PM`; an hour of two digits is a hypothesis). ERRORLEVEL 0 when anything was found, then *INFO: Could not find "x".* for each pattern without a match; 1 with *INFO: Could not find files for the given pattern(s).*; 2 for errors: *ERROR: The system cannot find the file specified.* (no such folder), *Invalid directory specified.*, *Invalid syntax. …* and *Invalid argument or option - '/z'.* with a line that names `WHERE /?`, *"$env:pattern" cannot be used with /R.* All of them go to stderr. Alone it prints its usage (2). |
| `TIMEOUT` | ✅ | `/T n` or `n` (−1…99999), `/NOBREAK`. Prints `Waiting for n seconds, press a key to continue ...` (`/NOBREAK`: `press CTRL+C to quit ...`) after an empty line and counts down in place, right-aligned in the width of n; a key ends it early, except under `/NOBREAK`. `-1` prints `Press any key to continue ...` and waits for a key. Input that is not a terminal is refused with *ERROR: Input redirection is not supported, exiting the process immediately.* and ERRORLEVEL 1. |
| `CHOICE` | ✅ | `/C` choices (default `YN`), `/N`, `/CS`, `/T n /D c`, `/M text`. Prints `text [Y,N]?` and the key taken. On a Unix terminal a key is read without Enter; redirected input is read character by character, skipping characters that are not choices (at an interactive console with a beep, which never goes into the output; Wine writes a BEL into it). ERRORLEVEL is the 1-based index of the choice, 255 on a bad switch or at end of input. |
| `XCOPY` | ✅ | `/S /E /T /I /Q /F /L /Y /-Y /C /H` and the switches below; prints each source path and `n File(s) copied` (`/L`: `n File(s)`; `/T`: nothing). `/T` makes the folders that hold files, with `/E` the empty ones too. `/D` takes the files that are newer than the destination's or missing there, `/D:m-d-y` (also `/`, also a two-digit year) those changed on or after the day; `/A` those with the archive attribute, `/M` the same and clears it at the source (not with `/L`); `/U` those the destination already has (shown with their full path, no folder is created); `/EXCLUDE:list[+list]…` leaves out every file whose full path holds a line of the lists as a plain substring, whatever the case (`\sub\` leaves out a folder and does not create it; blanks at the end of a line and empty lines are ignored). `/R` overwrites read-only files, otherwise *Access denied* ends the copy (ERRORLEVEL 4, no count) or with `/C` skips the file. The copy has the archive attribute and is read-only only with `/K`. `/P` asks *x (Y/N)?* for each file, `/W` waits for a key first (*Press any key when ready to begin copying file(s)*). `/V /Z /J /N /O /X /B /G /COMPRESS /NOCLONE /SPARSE` are accepted without effect. Asks *Overwrite x (Yes/No/All)?* unless `/Y` or `COPYCMD=/Y` (with `/L` too), and *Does x specify a file name or directory name on the target (F = file, D = directory)?* for a new target without `/I`. ERRORLEVEL 0, also when nothing was selected (`0 File(s) copied`) or no file in an existing folder matches a wildcard (*File not found - \*.zip*); 2 when the input ends at a question about the target; 4 for *File not found - x*, *Can't read file: x*, *Invalid switch - /x*, *Invalid parameter - /x*, *Invalid number of parameters*, *Cannot perform a cyclic copy* and *File cannot be copied onto itself*. |
| `ROBOCOPY` | ✅ | `src dst [file …]`. Copies files that are new or differ in size or time. What is copied: `/S /E /MIR /PURGE /MOV /MOVE /XF /XD`, `/XO /XN /XC /XL /XX` (leave out older, newer, changed, lonely, extra files), `/IS` (same files too), `/FFT` (two seconds make no difference), `/L` lists only. What is logged: `/NJH /NJS /NFL /NDL /NP /NS /NC /FP /TS /BYTES /V /X`, `/LOG:file`, `/UNILOG:file` (UTF-16; `+` appends) instead of the output, with `/TEE` besides it. The job header holds the start, source, destination, files, exclusions and every option in robocopy's order; each folder a line with its class (`New Dir`, `*EXTRA Dir`) and number of files; each file its class (`New File`, `Newer`, `Older`, `Changed`, `Same`, `*EXTRA File`; under `/V` the skipped ones too: `same`, `newer`, `older`, `changed`, `lonely`, `named`), size and name, then the progress *100%* unless `/NP`. The summary has the rows *Dirs*, *Files*, *Bytes*, *Times* in the columns *Total Copied Skipped Mismatch FAILED Extras*, two *Speed* lines when bytes were copied, and *Ended*. Sizes in the list are bytes below 1 MiB, then `1.4 m`, `2.0 g`; sums have `k` from 1 KiB on, `m` with two and `g` with three decimals; all are cut, not rounded. The exit code is robocopy's bit mask: 1 copied, 2 extra files at the destination, 8 failures, 16 fatal: a missing source, *ERROR : Invalid Parameter #3 : "/x"* or *ERROR : No Destination Directory Specified.*, both with the short usage. Left out on purpose: `/R` and `/W` are shown, a failed copy is not repeated; `/MT /Z /B /ZB /J /ETA /IT /COPY: /DCOPY: /SEC /COPYALL /DST /XJ` change the log only; selection by age, size, depth or attribute (`/MAXAGE`, `/MAX`, `/LEV`, `/A` …), job files and monitoring are invalid parameters. |
| `TASKLIST` | ✅ | cmd only. `/FO TABLE|LIST|CSV`, `/NH`; `/V` adds status, user (`computer\user`), CPU time and window title, `/SVC` shows services, `/M [module]` the loaded modules (Linux: the shared objects of `/proc/<pid>/maps`) or only the processes with a matching one; the three exclude each other. `/FI "property op value"`, several allowed: `PID`, `SESSION`, `MEMUSAGE` (KiB) and `CPUTIME` (`h:m:s`) with `eq ne gt lt ge le`; `IMAGENAME` (with or without `.exe`), `SESSIONNAME`, `STATUS` (`RUNNING`, `NOT RESPONDING`, `UNKNOWN`), `USERNAME` (with or without the computer), `WINDOWTITLE`, `SERVICES` and `MODULES` with `eq ne` and a trailing `*`. Anything else is *ERROR: The search filter cannot be recognized.* (1). No match prints *INFO: No tasks are running which match the specified criteria.* (0). ⚠️ Window titles and services are always `N/A`, `/APPS` finds nothing, there is no `/S`. Sessions: §8. |
| `SUBST` | ✅ | `SUBST` lists `X:\: => C:\path`; `SUBST X: path` maps a drive letter onto a directory for the session; `SUBST X: /D` removes it. A letter in use or not substituted reports *Invalid parameter - X:*, a missing directory *Path not found - path*, a wrong argument count *Incorrect number of parameters - arg*; all ERRORLEVEL 1. |
| `JOIN` | ✅ | COMMAND only. `JOIN` lists `A: => C:\FLOPPY`; `JOIN A: C:\FLOPPY` makes drive A appear as that directory, which must be empty or absent (it is created), and A: itself becomes *Invalid drive specification*; `JOIN A: /D` undoes it. Errors: *Directory not empty*, *Invalid parameter*. |
| `MOUNTVOL` | ✅ | cmd only. Lists every mounted volume as `\\?\Volume{guid}\` with its mount points as drive paths (`*** NO MOUNT POINTS ***` for an unmounted medium); `X: /L` prints the volume of a drive; `X: /D` removes the drive letter; `X: /P` unmounts the medium and removes the letter; `X: \\?\Volume{guid}\` gives a volume a letter (mounting it if needed). The GUID is the file system UUID in GUID form (a FAT/exFAT serial is spread over the first group, the rest zero). `X: /S` gives the EFI system partition a letter (§8); a letter in use is *The directory is not empty.* `/R` removes the letters of volumes that are gone; `/N` and `/E` switch the mounting of media by use off and on, for later sessions too. These print nothing. Any other single argument, and more than two, list the volumes as without arguments; a wrong switch behind a drive or an argument behind `/R`, `/N` or `/E` is *The parameter is incorrect.* (stderr, ERRORLEVEL 1), a missing right *Access is denied.* |
| `LABEL` | ⚠️ | `LABEL [X:]` shows *Volume in drive X is LABEL* (*has no label*) and *Volume Serial Number is XXXX-XXXX*, then asks *Volume label (11 characters, ENTER for none)?* (32 for NTFS); `LABEL [X:]name` sets it. Linux sets labels with `fatlabel`, `exfatlabel`, `ntfslabel` or `e2label` and needs write access to the device: otherwise *Access is denied.* (ERRORLEVEL 1). `VOL` shows the same label and serial. |
| `ATTRIB` | ✅ | `ATTRIB [+R|-R] [+A|-A] [+S|-S] [+H|-H] [path] [/S [/D]]`; lists as `A  SHR` flags in Wine's columns (path at column 13). Attributes live where Wine and Samba keep them, the `user.DOSATTRIB` extended attribute (`0x` + hex; Linux and macOS); without it a file is `A`, read-only when it has no write permission, hidden when its name starts with a dot. `+R`/`-R` also change the write permission. A miss reports *File not found - path*. |
| `TREE` | ✅ | `TREE [path] [/F] [/A]`: *Folder PATH listing for volume LABEL* (or *Folder PATH listing*), *Volume serial number is XXXX-XXXX*, the start as `C:.` (no path given) or the upper-cased full path, then `├───`/`└───`/`│   ` lines (`/A`: `+---`, `\---`, `|   `). Files with `/F`, followed by a separator line that keeps its trailing blanks (`|   |   `). Without subfolders: *No subfolders exist*. COMMAND: *Directory PATH listing for Volume LABEL*, *Volume Serial Number is*. An invalid path: *Invalid path - PATH*. |
| `FC` | ✅ | Line comparison ported from Wine's `fc` (LGPL): *Comparing files a and B*, then for each difference `***** name` blocks with one matching line of context before and after, closed by `*****` and a blank line; *FC: no differences encountered*. `/B` compares bytes (`00000004: 41 42`, *FC: a longer than b*), `/C` ignores case, `/N` numbers lines, `/W` compresses blanks. ERRORLEVEL 0 equal, 1 different, 2 a file could not be opened (*FC: cannot open X - No such file or folder* and a blank line on stderr, after the header). The header names the first file with its folder as given and its name as spelled on disk (`fc A.TXT b` → *a.txt*), the second in upper case. COMMAND, as MS-DOS 6.22's FC.EXE: the first file is found, so a wildcard compares each match with the second (*File(s) not found : X* when none); both names in upper case; lines only one file has at its end come without a context line before them; one more empty line follows a report; *FC: cannot open X - No such file or directory* (and an empty line) and *FC: Insufficient number of filespecs* go to stdout; ERRORLEVEL is 1 only for the latter, 0 otherwise. |
| `MEM` | ⚠️ | COMMAND only. MS-DOS 6.22's table (*Memory Type / Total = Used + Free*): conventional memory is a fixed 640K with 21K used, upper 0K, reserved 384K, and Extended (XMS) is the host's RAM above the first megabyte, capped at 65,535K as XMS 2.0 counted it (Linux `MemTotal`/`MemAvailable`, macOS `hw.memsize` and `vm_stat`); then *Total under 1 MB*, *Largest executable program size*, *MS-DOS is resident in the high memory area.* `/C`, `/D`, `/F`, `/M`, `/P` print the same table. |
| `DELTREE` | ✅ | COMMAND only. `DELTREE [/Y] path…` (wildcards allowed) asks *Delete directory "x" and all its subdirectories? [yn]* or *Delete file "x"? [yn]* unless `/Y`, then prints *Deleting x...*. |
| `HOSTNAME` | ✅ | cmd only. The host's name as the system spells it. |
| `WHOAMI` | ✅ | cmd only. `computername\username`, lower case. `/USER`, `/GROUPS` and `/PRIV`, alone or together, and `/ALL` print *USER INFORMATION* (*User Name*, *SID*), *GROUP INFORMATION* (*Group Name*, *Type*, *SID*, *Attributes*) and *PRIVILEGES INFORMATION* (*Privilege Name*, *Description*, *State*) as `/FO TABLE` (every column padded), `LIST` (an empty line between items) or `CSV` (no title); `/NH` leaves out title and headings and is refused for a list. An empty line parts the blocks, one more ends `/ALL`. The SIDs are those of §8, so `whoami /groups | find "S-1-16-12288"` finds an elevated user: root, who also has *BUILTIN\Administrators* and an administrator's 24 privileges, all enabled; others have `SeChangeNotifyPrivilege`. `/LOGONID` prints `S-1-5-5-0-session`; `/UPN` and `/FQDN` say that the user is not a domain user (ERRORLEVEL 1). An unknown switch: *ERROR: Invalid argument/option - '/x'.* + *Type "WHOAMI /?" for usage.* (ERRORLEVEL 1). |
| `IPCONFIG` | ⚠️ | cmd only. *Windows IP Configuration*, then per adapter (`Ethernet adapter name:`, `Wireless LAN adapter name:` for `wl*`) its DNS suffix, link-local IPv6, IPv6, IPv4 address, subnet mask and default gateway in cmd.exe's dotted layout; a down adapter shows *Media State . . . . . . . . . . . : Media disconnected*. `/ALL` adds description, physical address (`AA-BB-CC-DD-EE-FF`), DHCP and DNS servers. Linux reads `/sys/class/net`, `/proc/net/{if_inet6,route,ipv6_route}` and `/etc/resolv.conf`. `/FLUSHDNS`, `/RELEASE [adapter]`, `/RENEW [adapter]` (`/RELEASE6`, `/RENEW6` alike; the adapter name may hold `*`) ask the host (§8, *Network actions*) after the *Windows IP Configuration* header: *Successfully flushed the DNS Resolver Cache.* (ERRORLEVEL 0; a host with no caching resolver has nothing to flush and succeeds too), after a release or renewal the adapters as plain `IPCONFIG` shows them. Without the privilege: *The requested operation requires elevation.*; no adapter matching: *The operation failed as no adapter is in the state permissible for this operation.*; another failure: *Could not flush the DNS Resolver Cache: reason* or *An error occurred while releasing/renewing interface: reason*; ERRORLEVEL 1 for each. `/DISPLAYDNS` lists the resolver cache: per name the name, 40 dashes, then *Record Name*, *Record Type* (the number), *Time To Live*, *Data Length*, *Section* and *A (Host) Record* (*AAAA Record*, *CNAME Record*, …) in the dotted layout ending at column 26, each record followed by two blank lines; a host that cannot show its cache: *Could not display the DNS Resolver Cache.*, ERRORLEVEL 1. ⚠️ Only the header and success texts were recorded from ipconfig.exe; the record layout of `/DISPLAYDNS` follows Windows' documentation and is not checked against a recording. |
| `NETSTAT` | ✅ | cmd only. *Active Connections* and the `Proto  Local Address  Foreign Address  State` table; `-a` adds listening and UDP endpoints (a UDP line keeps the blanks of its empty state column), `-n` is implied (addresses are never resolved), `-o` adds the owning PID, `-p TCP|UDP|TCPv6|UDPv6` filters; `-q` adds the TCP sockets that are bound but neither listening nor connected (`BOUND`, after the others of their family) and ends with the NetworkDirect table that `-x` shows alone (*Active NetworkDirect Connections, Listeners, SharedEndpoints* and its column header, always empty); `-f`, `-b`, `-t`, `-y` are accepted. `-r` is `ROUTE PRINT`. `-e`: *Interface Statistics*, the *Received*/*Sent* header and the rows *Bytes*, *Unicast packets*, *Non-unicast packets*, *Discards*, *Errors* (received right-aligned at column 35, sent in 16 more) and *Unknown protocols*, summed over all adapters. `-s`: per protocol a blank line, its title, a blank line and its counters — *IPv4 Statistics* and *IPv6 Statistics* (`  label` to column 37, `= n`), *ICMPv4*/*ICMPv6 Statistics* (a *Received    Sent* table), *TCP Statistics for IPv4*/*IPv6* and *UDP Statistics for IPv4*/*IPv6*; `-p IP|IPv6|ICMP|ICMPv6|TCP|TCPv6|UDP|UDPv6` shows one, and for TCP and UDP the connections of that protocol follow. A number `n` repeats the output every n seconds until the output goes away. Linux reads `/proc/net/{tcp,tcp6,udp,udp6}`, `/proc/net/dev`, `/proc/net/snmp` and `/proc/net/snmp6`; macOS and FreeBSD parse `netstat -an` and `netstat -rn` (hypothesis: macOS 14's layout, not checked on a macOS host) and have no counters. States use cmd.exe's names (`LISTENING`, `ESTABLISHED`, `TIME_WAIT`, …). ⚠️ Linux keeps one set of TCP counters for both families: it is shown under IPv4, the IPv6 set is 0; counters Linux does not keep (*Routing Discards*, *Unknown protocols* of `-e`, sent *Non-unicast packets*) are 0. An unknown option prints *Unsupported option - x* (netstat.exe's own reaction was not recorded). Ctrl+C at the prompt does not stop an interval yet (spec §8, *The prompt*). |
| `ROUTE` | ⚠️ | cmd only. `ROUTE PRINT [-4|-6]`, also `NETSTAT -r`: a rule of 75 `=`, *Interface List* with one line per adapter (index right-aligned in 3, `...`, the MAC as `00 0d 3a eb 1e 0d ......` or 27 dots for none, the description), a rule; then *IPv4 Route Table*: a rule, *Active Routes:*, the `Network Destination  Netmask  Gateway  Interface  Metric` columns (17, 17, 17, 17 and 7 wide, right-aligned; *On-link* for no gateway; the interface as its first IPv4 address), a rule, *Persistent Routes:* and *  None*; then *IPv6 Route Table* in the same frame with ` If Metric Network Destination      Gateway` rows (a destination of 25 characters or more puts the gateway on a line of its own, indented 36). Routes are sorted by destination. Linux reads `/proc/net/route` and `/proc/net/ipv6_route` (the main table: the local and broadcast routes Windows lists are not there); the metric is the host's. `ADD`, `DELETE`, `CHANGE`: *The requested operation requires elevation.*, ERRORLEVEL 1. ⚠️ No other subcommand, and no usage text. |
| `NSLOOKUP` | ✅ | cmd only. `NSLOOKUP [-option …] [name | -] [server]` asks the DNS server itself (UDP, RFC 1035; the first `nameserver` of `/etc/resolv.conf` unless given): *Server:  name* (*UnKnown* when the server has no PTR record), *Address:  ip*, a blank line, then the answer. *Non-authoritative answer:* unless the answer is authoritative — written to **stderr**, as nslookup.exe does. Without `-type=` (and for `A`, `AAAA`) the answer is *Name:    name*, *Address:  ip* or *Addresses:  ip* with each further one on a line of its own after a tab and two blanks, *Aliases:  cname*, and a blank line; an IP address is looked up in reverse. `-type=`/`-q=`/`-querytype=` `NS`, `CNAME`, `SOA`, `PTR`, `MX`, `TXT`, `SRV`, `ANY` list the records of the answer (then those of the authority and additional sections), each under its owner name and a tab: *MX preference = 10, mail exchanger = x*, *nameserver = x*, *canonical name = x*, *name = x*, *text =*, a blank line and *\t"string"* per string, *SOA*'s *primary name server*, *responsible mail addr*, *serial*, *refresh*, *retry*, *expire* and *default TTL* (seconds and, in brackets, days, hours, mins and secs: *10000 (2 hours 46 mins 40 secs)*), *SRV service location:* with *priority*, *weight*, *port*, *svr hostname*; the root name is *(root)*; no blank line follows. An unknown type: *unknown query type: x* on stderr after the answer, and the default lookup. `-timeout=s` (2), `-retry=n` (1), `-port=n` (53), `-[no]debug` (accepted). A name that does not exist: *\*\*\* server can't find name: Non-existent domain* on stderr; no answer: *\*\*\* Request to server timed-out*. ERRORLEVEL is 0 either way, as with nslookup.exe. **Interactive mode** (no name, or `-`): *Default Server:  name*, *Address:  ip*, a blank line, then a `> ` prompt before each command read from stdin: a name (and optionally a server) to look up, `set type=`/`q=`/`querytype=`/`timeout=`/`retry=`/`port=`/`[no]debug`/`all`, `server x`/`lserver x`, `help`/`?`, `exit`; the end of input ends it too. ⚠️ Not recorded from nslookup.exe: the text for an invalid option (*\*\*\* Invalid option: x* here) and the ERRORLEVEL after a timeout. |
| `TASKKILL` | ✅ | cmd only. `/PID n` or `/IM name` (with or without `.exe`, `*` wildcard), several allowed; `/F` kills (SIGKILL) and reports *SUCCESS: The process with PID n has been terminated.* (with `/IM`: *The process "x" with PID n has been terminated.*), without `/F` asks to end (SIGTERM): *SUCCESS: Sent termination signal to the process with PID n.* `/T` takes the children too. A miss: *ERROR: The process "x" not found.* ERRORLEVEL 0, or 128 when nothing matched. |
| `FORMAT` | ⚠️ | `FORMAT X: [/FS:name] [/V:label] [/Q] [/F:size] [/A:size] [/Y]`. Only a removable medium (A:, B:) or a disk image drive can be formatted: anything else reports *Cannot format a drive that is not a removable medium or a disk image.* (ERRORLEVEL 4). It asks *Insert new disk for drive X:* / *and press ENTER when ready...* (COMMAND: *Insert new diskette*), unmounts the medium, writes zeros unless `/Q` (*N percent completed.*), makes the file system - `/FS:` takes every file system the host has an `mkfs.*` tool for: `FAT` (FAT12/16, `mkfs.fat`), `FAT32` (`mkfs.fat -F 32`), `EXFAT`, `NTFS`, and any other by its tool's name (`EXT4`, `BTRFS`, `XFS`, `F2FS`, …), with the label and force switches each tool takes; an unknown name reports *The X file system is not supported.*; without `/FS:` a floppy gets FAT, up to 32 GB FAT32, above that exFAT - asks for the label unless `/V:`, remounts it and prints cmd.exe's summary (*Format complete.*, total and available space, bytes per allocation unit, allocation units, bits per FAT entry, *Volume Serial Number is*) read back from the new boot sector; COMMAND prints MS-DOS 6.22's and asks *Format another (Y/N)?*. The serial comes from the date and time, as DOS made it. `/F:` (160, 180, 320, 360, 720, 1.2, 1.44, 2.88) creates or resizes a floppy image. A device we may not write is formatted through udisks (polkit) instead; failing both: *Access is denied.* ERRORLEVEL 0 done, 4 failed, 5 the user answered N. ⚠️ No bad-sector scan. |
| `SYS` | ⚠️ | `SYS [source] X:` makes a removable medium or disk image bootable with the host's `syslinux` (the medium is unmounted for it and remounted), then copies the system files from `source` or `CMD_SYS_SOURCE` to its root and prints *System transferred*. No `syslinux`: *SYS: syslinux is not installed.*; any other failure *SYS: x*; ERRORLEVEL 1. |
| `PING` | ✅ | `-n count`, `-t`, `-w ms`, `-l size`, `-i ttl`, `-f`, `-4`, `-6` (`-a` accepted). Loopback targets (`127.x.x.x`, `::1`, `localhost`, the computer name) are answered in-process in cmd.exe's format with one second between echoes, so `ping -n 6 127.0.0.1 >nul` waits five seconds as on Windows. Any other target goes to the host's ping (§8, *Ping*), and its replies are printed in ping.exe's format: a blank line, *Pinging name [address] with N bytes of data:* (*Pinging address with …* for an address), one line per echo — *Reply from a: bytes=N time=Tms TTL=t* (*time<1ms* under a millisecond; an IPv6 reply has no `bytes=` and no `TTL=`), *Request timed out.*, *Reply from a: Destination host unreachable.*, *Reply from a: TTL expired in transit.* — then *Ping statistics for address:*, *    Packets: Sent = s, Received = r, Lost = l (p% loss),* and, when an echo came back with a time, *Approximate round trip times in milli-seconds:* and *    Minimum = …ms, Maximum = …ms, Average = …ms*. An unknown name: *Ping request could not find host name. Please check the name and try again.* ERRORLEVEL is 0 when any *Reply from* line was printed (an unreachable or TTL-expired reply counts, as with ping.exe), else 1. |
| `FORFILES` | ✅ | cmd only. `/P path` (default `.`), `/M mask` (default `*`, folders too), `/S`, `/C command` (default `cmd /c echo @file`), `/D [+|-]{MM/dd/yyyy|days}` (`+`: modified on or after, `-`: on or before; days count from today). Runs the command as a program in the folder of each match, in name order (`/S`: a folder's matches, then its subfolders'), after one empty line. `@file @fname @ext @path @relpath` are quoted, `@isdir` is `TRUE`/`FALSE`, `@fsize` bytes, `@fdate`/`@ftime` US formats; `0xHH` is that character. ERRORLEVEL 0 whatever the commands return. Errors (stderr, ERRORLEVEL 1): *ERROR: Files of type "mask" not found. * (trailing blank), *ERROR: The specified directory does not exist.*, *ERROR: No files found with the specified search criteria.*, *ERROR: Invalid argument/option - 'x'.* + *Type "FORFILES /?" for usage.* `/D` dates and `@fdate` follow the date format of §8 (US by default, as on the runner the cases were recorded on). |
| `CLIP` | ✅ | cmd only. Puts its input on the clipboard (§8). Always ERRORLEVEL 0. |
| `REG` | ✅ | cmd only. `QUERY key [/v name | /ve] [/s]`, `ADD key [/v name | /ve] [/t type] [/s sep] [/d data] [/f]`, `DELETE key [/v name | /ve | /va] [/f]` on the registry of §8; keys `HKCR HKCU HKLM HKU HKCC` short or long. QUERY prints an empty line, then the key's full name and its values as `    name    TYPE    data` (`(Default)` for the default value, numbers as `0x2a`, bytes as hex) and an empty line when it has values, then its subkeys' full names (`/s`: every key below with its values); `/v` shows the one value framed by empty lines — and prints both empty lines when the value is missing. Values keep their creation order. ADD without `/v` gives the key an empty default value; success prints *The operation completed successfully.* A missing key or value: *ERROR: The system was unable to find the specified registry key or value.* (stderr, ERRORLEVEL 1); an unknown operation *ERROR: Invalid Argument/Option - 'x'.* + *Type "REG /?" for usage.* Without `/f` ADD asks *Value x exists, overwrite(Yes/No)?*, DELETE *Delete the registry value x (Yes/No)?*, *Delete all values under the registry key x (Yes/No)?* or *Permanently delete the registry key x (Yes/No)?*: the first letter of a line answers, anything but yes and no asks again, no gives *The operation was canceled by the user.* (ERRORLEVEL 0, for values deleted 1); a value to delete is looked for after the question. `EXPORT key file [/y]` writes the subtree as UTF-16 `.reg` text with its mark, long hex lists wrapped, subkeys by name, asking *File x already exists. Overwrite (Yes/No)?*; `IMPORT file` merges a `.reg` file, UTF-16 or bytes, version 5.00 or `REGEDIT4`, with its deletions (`[-key]`, `"name"=-`). `COPY key1 key2 [/s] [/f]` copies values, with `/s` subkeys, asking *Value x exists. Overwrite (Yes/No/All)?* for each that exists; what only the target has stays. `COMPARE key1 key2 [/v name | /ve] [/s] [/oa | /od | /os | /on]` lists `< Value: key  name TYPE data`, `>` and `=` lines (`Key:` lines with `/s`): what both have, then what only the first, then what only the second has; an empty line, *Result Compared:  Identical* or *Different* and the success line follow; ERRORLEVEL 0 identical, 2 different, 1 an error. `SAVE`, `RESTORE`, `LOAD`, `UNLOAD` (binary hive files) and `FLAGS` are left out on purpose: they check their arguments and say *ERROR: A required privilege is not held by the client.* (ERRORLEVEL 1), as to a user without administrator rights. `/reg:32` and `/reg:64` are accepted. |
| `SETX` | ✅ | cmd only. `SETX name value [/M]` saves the variable in `HKCU\Environment` (`/M`: `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`), `REG_EXPAND_SZ` when the value holds `%`, and prints an empty line and *SUCCESS: Specified value was saved.*; the running session keeps its own value, later sessions start with it (§8). `/K key\value` takes a registry value (`key\`: the default one) and prints *Extracted value: "x".* first: numbers in decimal, `REG_MULTI_SZ` joined by `;`, `REG_EXPAND_SZ` as it is; other types are refused, a missing value is *The system cannot find the path specified.* `/F file` takes a word of a text file, *Extracted value: x.*: `/A row,column` counts from 0, `/R row,column string` from the first word equal to the string in any case (negative numbers go back); blanks and tabs part words, `/D` adds characters; `/X` lists `(row,column word)`. `/S system` other than this computer's name, `localhost` or `127.0.0.1` is *The specified network name is no longer available.*; `/U` and `/P` have no use for the local computer and print a warning. Errors begin with *ERROR: *, go to stderr and leave ERRORLEVEL 1; one about the command line is followed by *Type "SETX /?" for usage.* |
| `CERTUTIL` | ✅ | cmd only. `-hashfile file [MD2|MD4|MD5|SHA1|SHA256|SHA384|SHA512]` (default SHA1) prints *SHA1 hash of file:* and the lower-case hex digest. `-encode in out` writes Base64 in 64-character lines between `-----BEGIN CERTIFICATE-----` and `-----END CERTIFICATE-----` (CRLF), `-decode in out` reverses it, with or without those lines and padding. `-encodehex in out [type]` writes by `CRYPT_STRING_*` number: 11 (the default) address, a tab, 16 bytes in two groups of eight and their characters; 10 without the characters, 5 without the address, 4 and 8 the bytes alone, 12 one string; 0, 3 and 9 Base64 as a certificate, request or CRL, 1, 6 and 7 Base64 alone, 13 its URL form, 2 the bytes unchanged; `0x40000000` added leaves out line ends, `0x80000000` ends lines in LF. `-decodehex in out` reads all the hexadecimal ones. These print *Input Length = n* and *Output Length = n*; `-f` overwrites. `-urlcache [-split] -f url [file]` downloads through the host (§8): *\*\*\*\*  Online  \*\*\*\**, with `-split` the size in hex, and writes the file, under `-split` else the URL's last part, else a dump to the output; nothing is cached, so `-f` changes nothing and `url delete` deletes 0 entries. Success ends with *CertUtil: -verb command completed successfully.*, failure with *CertUtil: -verb command FAILED: 0x80070002 (WIN32: 2 ERROR_FILE_NOT_FOUND)* and *CertUtil: The system cannot find the file specified.*, the HRESULT as ERRORLEVEL (-2147024894), after *DecodeFile returned …* or *EncodeToFile returned …* when a conversion's input or output is at fault: an existing output -2147024816, bad or empty data -2147024883, an unknown algorithm -805305819, HTTP 404 -2145844844. A wrong number of arguments (*Expected at least 2 args, received 0* + *CertUtil: Missing argument*) and *CertUtil: Unknown arg: -x* are followed by a usage in our own words, ERRORLEVEL 1. Without a verb certutil dumps a certificate, which is left out like every other verb; alone it reports success. Hypotheses: up to which size `-split` shows no progress, and the texts of HTTP errors other than 404. |
| `MODE` | ✅ | cmd: `MODE CON[:]` (and `MODE` alone, there being no serial ports) shows a blank line, *Status for device CON:* underlined with dashes, then lines, columns, keyboard rate and delay and code page (`CHCP`'s, 65001) and a blank line, ERRORLEVEL 0; `COLS= LINES=` resize the terminal (§8), `RATE= DELAY=` are accepted; anything else prints *Invalid parameter - x* (ERRORLEVEL -1). COMMAND, as MS-DOS 6.22 with ANSI.SYS: `MODE CON` shows *Columns=* and *Lines=* (ERRORLEVEL 1, *Code page operation not supported on this device*); `COLS=` takes 40 or 80 and `LINES=` 25, 43 or 50, other values are an *Invalid parameter*; `CO80`, `BW80`, `80`, `CO40`, `BW40`, `40` set the width and 25 lines; `MONO` is *Function not supported on this computer*; `CP SELECT=` a *Device error during select*; `LPTn` is *not rerouted*; there are no serial ports (`COMn`: *Illegal device name*); `MODE` alone lists LPT1–3 and CON. |
| `DOSKEY` | ✅ | `name=text` defines a macro (`name=` removes it), `/MACROS` lists `name=text`, cmd's `/MACROS:ALL` lists them under `[cmd.exe]` indented, `/HISTORY` lists what was typed at the prompt (COMMAND: an empty history is one empty line); other switches are accepted. COMMAND stores the name in upper case and the letter of each `$` code in lower case. Macros apply to lines typed at the interactive prompt only, never in a batch file: `$1`–`$9`, `$*` the arguments, `$T` separates commands, `$G $L $B` are `> < |`, `$$` is `$`. |
| `REPLACE` | ✅ | `REPLACE source [destination] [/A] [/P] [/R] [/S] [/U] [/W]` copies the source's files over those of the same name in the destination (`/S`: anywhere below it, walked in name order), or with `/A` adds those it lacks; `/U` only older ones, `/R` read-only ones too, `/P` asks, `/W` waits for a key. cmd prints *Replacing path* (*Adding path*) per file and nothing else; after an error *Invalid switch - x*, *Invalid parameter combination* (`/A` with `/S` or `/U`), *Source path required* (ERRORLEVEL 11) or *Path not found - path* (3) on stderr it prints *No files replaced* (*added*); a source matching nothing is silent, ERRORLEVEL 0. COMMAND upper-cases paths, puts an empty line before each line, ends with *n file(s) replaced* (*added*, *No files replaced*), reports *No files found - path* (ERRORLEVEL 2) and *Invalid switch - x* with two trailing blanks. |
| `SHARE`, `NLSFUNC` | ✅ | COMMAND only. Load silently; again: *SHARE already installed* (ERRORLEVEL 255), *NLSFUNC already installed* (80), on stderr. |
| `KEYB` | ✅ | COMMAND only. `KEYB xx[,cp[,file]]` takes MS-DOS 6.22's codes (`US FR GR IT SP UK PO SG SF DK BE NL NO LA SV SU CF BR CZ SL PL HU YU`); another is an *Invalid keyboard code specified* (ERRORLEVEL 1). Alone it reports *KEYB has not been installed* or *Current keyboard code: GR  code page: 437*, then *Active code page not available from CON device*. |
| `APPEND` | ✅ | COMMAND only. The first call loads it; `APPEND path;path` sets the data path (upper-cased), `APPEND ;` clears it, alone it shows *APPEND=path* or *No Append* (stderr). `/E` after loading: *Invalid switch -  /e*. While it has a data path, a file **opened** for reading that is not found as named is looked for in each data-path folder in turn, by its file name: `TYPE`, `FIND`, `FINDSTR`, `SORT`, `MORE`, `<` redirection, `FOR /F` files and `FC`'s second file. Writes never go through it, wildcards are not looked up, and a name whose folder does not exist is not retried (*Path not found*). `/PATH:OFF` leaves names that contain a drive or folder alone (`/PATH:ON`, the default, looks them up too). A file that is **found** (DOS's find-first) uses the data path only with `/X:ON` (or `/X`): `COPY`'s sources, `FC`'s first file, and the program lookup (§5.4), which searches the data path after the current folder and before `PATH`. `DIR` and `DEL` never use it. `/X:OFF` and `/PATH:` may be given again later. Native programs don't see the data path: DOS hooked the file system for them, which a host process can't do. Recorded from MS-DOS 6.22 (corpus case `append`). |
| `SMARTDRV` | ✅ | COMMAND only. The first call loads the cache silently (`/X`: no write caching); every later call prints MS-DOS 6.22's *Disk Caching Status* table — `A:` and `B:`, then the hard disks — and sets ERRORLEVEL 1. `/S`, `/C`, `/R`, `/?` before loading print its help (ERRORLEVEL 1). |
| `MSCDEX` | ✅ | COMMAND only. Without `/D:` its usage line (ERRORLEVEL 87). `/D:driver` gives each optical drive of the host as *Drive D: = Driver NAME unit n* under the *MSCDEX Version 2.23* banner (texts from `MSCDEX.EXE`'s message table); without one *Device driver not found: 'NAME'.* and *No valid CDROM device drivers selected* (ERRORLEVEL 5); again: *MSCDEX Version 2.23 already started*. |

## 8. The host on Unix

- **Drives.** `C:` is the home directory and `Z:` is `/`. `A:` is the first mounted floppy, `B:` the
  first mounted portable disk (USB stick or disk, SD card, any device the kernel marks removable) and
  `D:` the first mounted optical disc; "first" by device name (`sdb` before `sdc`), at the first mount
  point of the device's partitions. An unmounted or absent medium has no drive. A removable disk of at
  most 2.88 MB is a floppy (a USB floppy drive looks like any other disk). Linux reads `/sys/block`
  and `/proc/mounts`; macOS reads `mount` and calls a `cd9660`/`udf`/`cddafs` volume optical and a
  FAT/exFAT volume under `/Volumes` portable (hypothesis: no internal volume is FAT); other systems
  get `C:` and `Z:` only. `CMD_DRIVES="C=/home/me/c;E=/mnt/data"` adds or replaces drives; an entry
  naming a regular file (`A=~/floppy.img`), or a file that does not exist yet with an image extension
  (`.img`, `.ima`, `.vfd`, `.flp`, `.dsk`, `.iso`, for `FORMAT /F:` to create), is a **disk image drive**. A host path is shown with the
  drive of the longest matching root, so the home directory is `C:\`.
- **Media that are not mounted.** A medium the host found but nobody mounted (a USB stick just
  plugged in, a floppy or disc in its drive) still gets its letter, in the state *not ready*. The
  first use of the drive mounts it with `udisksctl mount` (no password prompt), as Windows shows an
  inserted medium without asking; a disk image is attached with `udisksctl loop-setup` first. When
  that fails — an empty drive, no udisks, no permission — the drive stays *not ready*.
- **EFI system partition and automount.** `MOUNTVOL X: /S` looks for the partition whose type is
  `C12A7328-F81F-11D2-BA4B-00A0C93EC93B` (`lsblk -o PARTTYPE`), takes its mount point or mounts it as
  any medium. `MOUNTVOL /N` and `/E` set `NoAutoMount` (`REG_DWORD`) under
  `HKLM\SYSTEM\CurrentControlSet\Services\mountmgr`, which every session reads when it starts; while it
  is 1, a medium that is not mounted is a drive that is not ready.
- **SUBST and JOIN** change the drive map for the session only; nothing outside the interpreter sees
  them. (On Windows, which resolves drive letters itself, COMMAND's `SUBST` makes a system
  substitution, as `subst.exe` does.)
- **Case.** A path component that does not exist with its exact spelling is matched
  case-insensitively, so `CALL Lib\Helper.BAT` finds `lib/helper.bat`.
- **Environment.** `PATH` is shown in Windows form (`Z:\usr\bin;…`) and handed back to programs in
  Unix form. Missing Windows variables are filled in: `COMSPEC`, `PATHEXT`, `PROMPT`,
  `TEMP`/`TMP`, `USERPROFILE` (`C:\`), `HOMEDRIVE`/`HOMEPATH` (`C:`/`\`), `USERNAME`, `COMPUTERNAME` (`HOSTNAME`'s
  name in upper case), and `OS` as `uname -s` names the system (`Linux`, `Darwin`, `FreeBSD`). Deliberate: a script that
  tests `"%OS%"=="Windows_NT"` takes its non-NT branch.
- **Back to the calling shell.** On Windows a batch file runs inside the calling cmd.exe, so what it
  `SET`s and where it `CD`s stays after it ends. A Unix shell gets the same with
  `eval "$(cmd --shell-init bash)"` (also `zsh`, `sh`; fish: `cmd --shell-init fish | source`) in its
  startup file: that defines a shell function `cmd` which runs the real binary with
  `CMD_ENV_EXPORT=<file>` and then sources the file. With `CMD_ENV_EXPORT` set, `cmd` writes there,
  when it ends, the shell commands that replay what changed against the environment it started
  with: `export NAME='value'` for a variable set or changed, `unset NAME` for one removed (fish:
  `set -gx` / `set -e`), and `cd 'dir'` when the current directory moved. `PATH` goes back in Unix
  form; a drive path in a value stays as it is. Names a shell cannot hold (`spaced name`, `a-b`) and
  the variables `cmd` filled in itself (above) are left out unless the batch file changed them.
  `CMD_ENV_EXPORT_SHELL=fish` selects the fish syntax.
- **Version.** Linux: `PRETTY_NAME` of `/etc/os-release` (else `NAME VERSION`, else `Linux`) and the
  kernel release; macOS: `sw_vers` product name and version and the Darwin release; other Unix:
  `uname -s` and `uname -r`.
- **Arguments.** This interpreter, started from itself, gets its command line as written
  (`cmd --raw-args "<line>"`): `/C`, `/K` or a script take the rest of the line verbatim, as cmd.exe
  takes it, so quotes and backslashes survive. For a native program, an argument that is an absolute path on a mapped drive is
  translated to the host path; a relative one containing `\` is translated when it names something
  that exists. Everything else is passed unchanged.
- **Documents and windows.** `START` opens a document, folder or URL with `xdg-open` (Linux),
  `open` (macOS) or Windows' own `start`; a failure reports *No application is associated with the
  specified file for this operation.* A program started without `/B` gets a terminal window of its
  own on Unix: `CMD_TERMINAL` names the emulator and the words that make it run a command
  (`kitty --title {title} -e`, `{title}` standing for the title); otherwise, when `DISPLAY` or
  `WAYLAND_DISPLAY` is set, the first of `x-terminal-emulator -T title -e`, `gnome-terminal
  --title title --`, `konsole -p tabtitle=title -e` and `xterm -T title -e` found on `PATH`. With no
  display and no `CMD_TERMINAL`, or no emulator, it runs in this terminal as with `/B`. `/WAIT`
  waits for the emulator, and some (gnome-terminal) return before the program ends. On Windows the
  program shares this console.
- **Dates and times.** `%DATE%`, `%TIME%`, `DATE`, `TIME`, `$D`/`$T` in `PROMPT`, DIR's date column
  and FORFILES' `@fdate` and `/D` use cmd.exe's US format by default (`Sun 12/20/2026`,
  ` 9:32:10.72`), whatever the host's locale, so a script reads the same everywhere.
  `CMD_DATE_FORMAT` (`dd.MM.yyyy`) and `CMD_TIME_FORMAT` (`HH:mm:ss`) change it everywhere at once:
  `yyyy yy MM M dd d` and `ddd` for the weekday, `HH H hh h mm ss cc tt` (`H` padded with a space);
  DIR and `@fdate` leave the weekday out, and dates are typed in the pattern's order of day, month
  and year. The clock is set with `clock_settime` (Unix, needs the privilege); on Windows the
  host does not set it yet.
- **UNC paths.** `\\server\share\…` is a path like any other: `DIR`, `TYPE`, redirections and
  `PUSHD` reach it. On Windows the system resolves it; on Unix the share's folder is, in this order,
  the one `CMD_UNC` names (`CMD_UNC=\\server\share=/mnt/share;…`, compared case-insensitively),
  the mount point of a CIFS mount of `//server/share`, or GVFS's
  `/run/user/<uid>/gvfs/smb-share:server=…,share=…`, which `gio mount smb://server/share` is asked
  to create when it is missing (without a terminal, so a share that needs a password is
  unreachable rather than asking). A share found is remembered for the session, and so is one
  `gio` could not mount. `..` stops at the share as it stops at a drive's root.
- **Wildcards for native programs.** A Windows program expands `*` and `?` in its own arguments; a
  Unix program expects the shell to. So when the host starts a *native program* (not a batch file,
  applet, built-in, or a `.exe`/`.com` run through `CMD_EXE_RUNNER`), an argument that holds `*` or
  `?` in its last path component, was not quoted on the command line, and matches at least one entry
  is replaced by its matches. The matches are sorted case-insensitively and keep the argument's own
  spelling: a relative pattern gives relative names (with the directories as they are spelled on
  disk), a drive path gives host paths, a Unix path (`/etc/*.conf`) stays one. An argument with no
  match is passed unchanged. Names starting with `.` match only a pattern that starts with `.`.
  Matching is case-insensitive and follows cmd's wildcard rules (`*.*` matches every name), as for
  every path (*Case*). `CMD_GLOB=0` turns the expansion off. Windows hosts never expand: the
  program's runtime does.
- **Windows programs.** A `.exe`/`.com` is started through `CMD_EXE_RUNNER` (e.g. `wine`) when that
  variable is set; otherwise it is reported as not runnable.
- **Line endings.** Output uses LF; on Windows CRLF.
- **Pipes and children.** The host provides OS pipes and starts programs without waiting for them,
  so both sides of a pipe run concurrently (§5.2).
- **Links and processes.** `MKLINK` makes POSIX symbolic or hard links; `TASKLIST` reads `/proc`
  (Linux) or `ps` (macOS); `TASKKILL` sends SIGTERM or SIGKILL. Hypothesis, as Windows has no
  counterpart to a Unix session: a process without a controlling terminal is in session 0,
  *Services*; one on a terminal below `sshd` in a remote session, `RDP-Tcp#<id>`; any other on a
  terminal in *Console*; `<id>` is the Unix session id (macOS: always *Console* 1 on a terminal).
  *Status* is `Running` for a process that runs or waits, `Unknown` for a stopped one or a zombie.
- **The prompt.** Typed at a terminal, a line is edited with the Windows console's keys: ← → Home
  End Ctrl+← Ctrl+→ move, Backspace Del erase, Insert toggles overwrite, Esc clears the line, ↑ ↓
  PgUp PgDn walk the history (`DOSKEY /HISTORY`), F1 and F3 copy from the last command, Tab and
  Shift+Tab complete file names in turn (quoted when they hold a blank), Ctrl+C cancels the line,
  Ctrl+D or Ctrl+Z ends the session. Ctrl+C while a program runs stops the program, not the shell.
- **Interrupting a batch file.** Ctrl+C while a batch file runs ends the program in the foreground
  (if any) and, before the next command, asks `Terminate batch job (Y/N)? ` (the terminal has
  already shown `^C` in front of it, as cmd.exe's console does). `Y` ends every batch frame (as a
  missing label does, §5.1) and returns to the prompt or ends `cmd /c`; `N` goes on with the next
  command; any other key asks again (hypothesis, SS64's description; the console question cannot be
  recorded by the corpus). The question goes to the console, never to a redirected stdout, and
  ERRORLEVEL is left as it was. COMMAND asks MS-DOS's `Terminate batch job (Y/N)?` on a new line
  (message 224 of `COMMAND.SKL`, MS-DOS 4.0). Outside a batch file Ctrl+C ends the rest of the
  command line (a `FOR` loop typed at the prompt stops). Under `cmd /c` and `cmd script.bat` a
  second Ctrl+C before the first was answered ends the interpreter at once (exit code 130), so a
  long-running built-in can always be stopped.
- **Ping.** `PING` to a target that is not loopback runs the host's `ping` with `LC_ALL=C`, one
  echo per line, and reads its lines back as events; the flags are translated per implementation
  (found once: `ping -V` naming *iputils*, else BusyBox; macOS and FreeBSD are BSD):

  | ping.exe | iputils | BusyBox | BSD (macOS) |
  |---|---|---|---|
  | `-n N` / `-t` | `-c N` / none | `-c N` / none | `-c N` / none |
  | `-l size` | `-s size` | `-s size` | `-s size` |
  | `-w ms` | `-W s` (fractions when the installed ping takes them, else rounded up) | `-W s` (rounded up) | `-W ms` (IPv4) |
  | `-i ttl` | `-t ttl` | `-t ttl` | `-m ttl` (IPv4) |
  | `-f` | `-M do` | — | `-D` (IPv4) |
  | `-4` / `-6` | `-4` / `-6` | `-4` / `-6` | `ping` / `ping6` |

  iputils also gets `-n -O` (numeric, and a line for each echo without an answer); every echo the
  host's ping counted as sent but never reported on becomes *Request timed out.* A reply's `bytes=`
  is the ICMP payload (the host's count less the 8-byte ICMP header). Where the host has no `ping`
  that can be started, its own output is passed through and its exit code kept.
- **Network actions.** `IPCONFIG /FLUSHDNS` asks systemd-resolved (`resolvectl flush-caches`) when
  it runs, else nscd (`nscd -i hosts`); macOS runs `dscacheutil -flushcache` and sends SIGHUP to
  mDNSResponder. With neither running there is no cache, and flushing succeeds. `/RELEASE` and
  `/RENEW` act on every adapter but the loopback whose name matches, through whichever manages the
  addresses: NetworkManager when it runs (`nmcli device disconnect|connect name`), else
  systemd-networkd (`networkctl down|reconfigure name`), else `dhclient -r name` / `dhclient name`.
  A tool's refusal that names a missing privilege (*permission denied*, *not authorized*, *access
  denied*, …) is the elevation message. `/DISPLAYDNS` reads `resolvectl show-cache` (hypothesis: its
  lines read `name IN TYPE data`; not checked against a running systemd-resolved); without
  systemd-resolved the host cannot show its cache. The tests never run these tools: the plans are
  pure and checked on their own.
- **Downloads.** `CERTUTIL -urlcache` runs the host's `curl`, else `wget`, for `http:`, `https:` and
  `ftp:` URLs, following redirections. Their exit codes and the HTTP status become certutil's errors:
  an unknown host is `0x80072ee7`, no connection `0x80072efd`, a status from 400 on `0x80190000`
  plus the status; with neither tool the request is not supported (`0x80070032`).
- **Identity.** `WHOAMI` maps Unix accounts to SIDs as Samba does: user *n* is `S-1-22-1-n`, group *n*
  `S-1-22-2-n` (*Unix Group\name*), which can be undone and collides with nothing Windows issues. The
  effective user and all its groups count. Everyone is in *Everyone* (`S-1-1-0`), *BUILTIN\Users*
  (`S-1-5-32-545`) and *NT AUTHORITY\Authenticated Users* (`S-1-5-11`); root stands for an elevated
  administrator (`S-1-5-32-544`, mandatory level *High* `S-1-16-12288`), everybody else has *Medium*
  (`S-1-16-8192`). The logon SID ends in the session id (`getsid`). On a Windows host the switches are
  not supported.
- **Registry.** `REG`, `SETX`, `ASSOC` and `FTYPE` keep the registry as `.reg` text (*Windows Registry Editor Version
  5.00*) in `CMD_REGISTRY`, else `registry.reg` in `$XDG_CONFIG_HOME/cmd` (`~/.config/cmd`). A new
  session starts with the variables saved in `HKCU\Environment` that its environment lacks
  (`%VAR%` in a `REG_EXPAND_SZ` resolved), as a new process on Windows gets them. `HKCR` is a view of
  `HKLM\SOFTWARE\Classes`, as on Windows for keys the user has not overridden.
- **Console.** `MODE CON COLS= LINES=` asks the terminal to resize (`CSI 8 ; lines ; columns t`);
  `MODE CON` reports the terminal's size, 80 × 25 when there is none. `CLIP` writes to the file
  `CMD_CLIPBOARD` names when set, else uses `pbcopy` (macOS), `wl-copy` (Wayland), `xclip` or `xsel`
  (X11), and failing those the terminal's clipboard escape (OSC 52) on `/dev/tty`.
- **Installing and updating.** Two scripts in the repository root install the binary on a Unix
  host; both need only a POSIX `sh`.
  - `install.sh [--bin-dir DIR] [--no-link]` builds the checkout it lives in
    (`cargo build --release --locked -p cmd`) and installs `cmd` into `DIR` (default
    `$CMD_BIN_DIR`, else `~/.local/bin`), with a symbolic link `command` beside it for the COMMAND
    dialect (`--no-link` leaves it out). It records what it installed in `DIR/.cmd-release`:
    `tag=source-<short commit>` and `date=<commit date as YYYYMMDD>`.
  - `update.sh [--bin-dir DIR] [--channel stable|nightly] [--force] [--no-link]` downloads the
    release package for this host (`cmd-linux-x64.tar.gz`, `cmd-macos-arm64.tar.gz`,
    `cmd-macos-x64.tar.gz`) and installs it the same way, recording the release's tag and date.
    `stable` (the default) takes the newest release that is not a prerelease, or the newest nightly
    while there is none; `nightly` takes the newest release of any kind. The date is the one in
    the tag (`vYYYYMMDD`, `nightly-YYYYMMDD`): only a release **newer** than the recorded date is
    installed (*cmd is up to date (tag).*), unless `--force`. The downloaded binary must answer
    `--version` before it replaces anything. A host without a package (*No release package for
    os-arch; build it with cmd --update-from-source.*) and a failed download end with exit code 1.
    It downloads with `curl`, else `wget`, and works in a folder under `$XDG_CACHE_HOME/cmd`
    (`~/.cache/cmd`), removed when it ends. `CMD_RELEASES_API`, `CMD_DOWNLOAD_URL` and
    `CMD_PLATFORM` (`linux-x64`, …) override where it looks and what it takes.
  - Both replace the binary atomically (a copy beside it, then a rename), so a running `cmd` can
    replace itself.
  - `cmd --update [options]` fetches `update.sh` from the repository's `main` branch
    (`CMD_UPDATE_SCRIPT_URL` overrides) into a new folder under `$XDG_CACHE_HOME/cmd`, runs it with
    `--bin-dir` set to the folder of the running binary and the given options, and removes the folder
    again, also on failure. `cmd --update-from-source [options]` does the same with a shallow
    `git clone` of the repository (`CMD_REPO_URL` overrides) and its `install.sh`. The exit code is
    the script's; a missing `curl`/`wget` or `git` reports *cmd: x is not installed.* (exit 1). On
    Windows both report *cmd: --update is only available on Unix hosts.* (exit 1).
- **Startup files.** `command /p` (and `cmd /p`) emulates booting MS-DOS 6: it reads `CONFIG.SYS` from
  `C:\` (or `CMD_CONFIG`). With a `[MENU]` block it shows *Startup Menu*, numbered `MENUITEM=block[,text]`
  entries and `SUBMENU=block[,text]` entries (which open that block's own menu), *Enter a choice:*
  with the `MENUDEFAULT=block[,seconds]` choice preselected and *Time remaining: n* counting down;
  Enter takes the highlighted choice. `%CONFIG%` becomes the chosen block's name. Every `[COMMON]`
  block and the chosen block run in file order, following `INCLUDE=block`; their `SET name=value`
  lines set variables, every other directive (`DEVICE=`, `FILES=`, `DOS=`, `SHELL=`, `MENUCOLOR=`, …) is
  accepted and ignored. Then `AUTOEXEC.BAT` in the same directory runs, and the prompt opens. A missing
  `CONFIG.SYS` skips straight to `AUTOEXEC.BAT`.

## 9. Conformance corpus

`tests/corpus/name.bat` runs in a fresh copy of the corpus directory; stdout must equal `name.out`
byte for byte (CRLF normalized) and the exit status `name.exit` (0 when absent). Files starting with
`_` are helpers, not cases. The corpus is language-neutral on purpose: any implementation of cmd
— this one, Polypiler's batch frontend, the real cmd.exe — can be run against it.

The **ground truth** is Windows' own cmd.exe: on Windows, `cargo test -- --ignored` runs every case
under `%SystemRoot%\System32\cmd.exe /d /c` too, and with `CORPUS_RECORD=<folder>` writes what it
printed there as `name.out`/`name.exit` — that is how a new case gets recorded (CI keeps the folder
as the `cmd-exe-corpus` artifact). A case may also be a `.cmd` file, which cmd.exe treats slightly
differently from a `.bat` (§5.3).

The **oracle** that runs anywhere is Wine's `cmd` (LGPL-2.1-or-later): `cargo test -- --ignored` runs
every case under `wine cmd /c` as well. Where Wine is known to differ from cmd.exe, the case says so in a
`:: wine-differs: <what>` line and is skipped by the oracle; the recorded output is cmd.exe's. Where
only older Wine versions are wrong, the case says `:: wine-min: <major> (<what>)` and the oracle skips
it on a Wine older than that.

`tests/corpus-command/name.bat` is the COMMAND.COM corpus: each case runs as `TEST.BAT` (so `%0`
agrees) under `command /c TEST.BAT` beside the `_*.bat` helpers, and stdout must equal `name.out`,
**recorded from MS-DOS 6.22** with ANSI.SYS loaded (the oracle adds it to `CONFIG.SYS`). In both
corpora carriage returns before a line feed are ignored: some tools end lines with CR CR LF
(MSCDEX; reg.exe for some messages). Its oracle boots MS-DOS in QEMU: with `CMD_DOS_IMAGE` naming a raw
hard-disk image with MS-DOS installed (not shipped — it is Microsoft's software; MS-DOS 6.22's
Virtual PC disk converted with `qemu-img convert -O raw`) and `CMD_QEMU` or `qemu-system-i386` on the
path, `cargo test -- --ignored` copies each case in with mtools, lets `AUTOEXEC.BAT` run it and reads
the output back; `CORPUS_RECORD` keeps what MS-DOS printed. CI has no image, so it runs only the
recorded comparison.

The `polypiler-*.bat` cases are Polypiler's batch fixtures (`tests/fixtures/batch`, same author,
LGPL-3.0-or-later), taken over unchanged apart from a `wine-differs` line where needed.

## 10. Sources

Following the sourcing ladder of `AGENTS.md`:

1. **Wine `programs/cmd`** (LGPL-2.1-or-later, compatible): used as the executable oracle for the
   corpus. No code was taken over; where its behaviour differs from cmd.exe, cmd.exe wins (§9).
   Wine's `fc` comparison (longest common subsequence, one line of context each side) is ported to
   Rust with attribution; Wine's `attrib` gives the flag columns and the `user.DOSATTRIB` format.
   **Microsoft's MS-DOS 4.0 source** (`github.com/microsoft/MS-DOS`, MIT, compatible): COMMAND.COM's
   `GOTO` label search (`TBATCH2.ASM`) and its message texts (`COMMAND.SKL`) give the COMMAND
   dialect's rules of §1; no code was taken over (it is 8086 assembly).
   **MS-DOS 6.22 itself**, booted in QEMU, is the ground truth for the COMMAND dialect (§9),
   tools included (`MODE`, `REPLACE`, `DOSKEY`, `KEYB`, `SMARTDRV`, …); `MSCDEX`'s success texts come
   from the message table in its `MSCDEX.EXE` 2.23, as no CD-ROM driver could be loaded there.
   Howard Hinnant's `days_from_civil` (public domain) counts days for `FORFILES /D`.
   **The Unicode Consortium's mapping files** `MAPPINGS/VENDORS/MICSFT/PC/CP437.TXT` and
   `CP850.TXT` give the OEM code page tables of phase 0 (§3), copied exactly.
   **Windows' own cmd.exe** is the ground truth: CI runs the whole corpus under it on
   `windows-latest` and keeps what it printed (§9).
2. ReactOS and FreeDOS command interpreters (GPL): not consulted.
3. Microsoft's command reference (`learn.microsoft.com/windows-server/administration/windows-commands`)
   for the documented syntax of every command and switch; the MS-DOS 6.22 help (`HELP.COM`) and
   *MS-DOS 6 User's Guide* for `MEM`, `JOIN`, `DELTREE`, `FORMAT`, `SYS` and the `CONFIG.SYS` menu
   directives; RFC 1035 for the DNS messages of `NSLOOKUP`; RFC 1319 (MD2), RFC 1320 (MD4), RFC 1321 (MD5), FIPS 180-4 (SHA-1, SHA-2) and RFC
   4648 (Base64) for `CERTUTIL`, written from the normative text — the RustCrypto crates (rung 1)
   would add dependencies to `cmd-core`, which takes none — with the round constants generated from
   their definitions and checked against the standards' test vectors; the `.reg` export format as
   `regedit` writes it for the registry file; Microsoft's FAT specification
   (*FAT: General Overview of On-Disk Format*) for reading back the boot sector after `FORMAT`;
   MS-DTYP §2.4.2.4 (*Well-Known SID Structures*) and Samba's documentation of its *Unix User* and
   *Unix Group* SIDs (`S-1-22-1`, `S-1-22-2`; Samba wiki, *Identity Mapping*) for `WHOAMI`;
   proc(5), os-release(5) and the Linux sysfs ABI for the host side.
4. The phase model of §3 follows the analysis by Dave Benham and Jan Erik ("jeb") on Stack Overflow,
   *How does the Windows Command Interpreter (CMD.EXE) parse scripts?*, and SS64's command pages,
   each checked against Wine before being relied on.

The message texts (*The system cannot find the path specified.* and friends) are copied exactly:
scripts match on them.
