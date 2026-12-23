//! Usage help: what `command /?` and `HELP command` print (spec §6, "Usage help").
//!
//! The texts are this implementation's own, in cmd.exe's layout (a one-sentence summary, the
//! syntax, one entry per switch) and describing what this implementation does. COMMAND prints the
//! same entries in MS-DOS's narrower layout.

use crate::interp::Dialect;

/// The usage of one command.
struct Usage {
    /// The command and its other names.
    names: &'static [&'static str],
    summary: &'static str,
    syntax: &'static [&'static str],
    /// The parameters and switches, with what each does.
    entries: &'static [(&'static str, &'static str)],
}

/// Whether the arguments of a command ask for its usage: the first of them is `/?`.
pub fn asks_for_help(rest: &str) -> bool {
    let rest = rest.trim_start_matches(crate::parse::is_delim);
    rest.strip_prefix("/?").is_some_and(|after| after.chars().next().is_none_or(crate::parse::is_delim))
}

/// The usage text of `name` in a dialect, lines ending in `\n`; `None` when there is none.
pub fn text(name: &str, dialect: Dialect) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    let stem = upper.strip_suffix(".EXE").or_else(|| upper.strip_suffix(".COM")).unwrap_or(&upper);
    let usage = USAGES.iter().find(|u| u.names.contains(&stem))?;
    Some(render(usage, dialect))
}

/// `HELP` alone: every command with its summary.
pub fn index(dialect: Dialect, known: impl Fn(&str) -> bool) -> String {
    let mut lines: Vec<(&str, &str)> =
        USAGES.iter().flat_map(|u| u.names.iter().map(move |n| (*n, u.summary))).filter(|(n, _)| known(n)).collect();
    lines.sort_by_key(|(n, _)| *n);
    let mut out = String::new();
    if dialect == Dialect::Cmd {
        out.push_str("For more information on a specific command, type HELP command-name\n");
    } else {
        out.push_str("For more information on a specific command, type HELP command-name or command /?\n");
    }
    for (name, summary) in lines {
        out.push_str(&format!("{name:<14} {}\n", wrap(summary, 15, 79).trim_start()));
    }
    if dialect == Dialect::Cmd {
        out.push_str("\nFor more information on tools see the command-line reference in the online help.\n");
    }
    out
}

/// The names of every command that has a usage text.
pub fn names() -> impl Iterator<Item = &'static str> {
    USAGES.iter().flat_map(|u| u.names.iter().copied())
}

fn render(u: &Usage, dialect: Dialect) -> String {
    let (indent, column) = match dialect {
        Dialect::Cmd => (2, 14),
        Dialect::Command => (2, 10),
    };
    let mut out = String::new();
    out.push_str(&wrap(u.summary, 0, 79));
    out.push('\n');
    for line in u.syntax {
        // A long syntax goes on below the command name.
        let hang = line.find(' ').map_or(0, |i| i + 1);
        let body = wrap(line, hang, 79);
        out.push_str(&body[hang..]);
    }
    if !u.entries.is_empty() {
        out.push('\n');
    }
    for (key, what) in u.entries {
        let lead = format!("{}{key}", " ".repeat(indent));
        if lead.len() + 1 > column {
            out.push_str(&lead);
            out.push('\n');
            out.push_str(&wrap(what, column, 79));
        } else {
            let body = wrap(what, column, 79);
            out.push_str(&lead);
            out.push_str(&body[lead.len()..]);
        }
    }
    out
}

/// `text` as lines no wider than `width`, each indented by `indent` spaces.
fn wrap(text: &str, indent: usize, width: usize) -> String {
    let mut out = String::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && indent + line.len() + 1 + word.len() > width {
            out.push_str(&format!("{}{line}\n", " ".repeat(indent)));
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    out.push_str(&format!("{}{line}\n", " ".repeat(indent)));
    out
}

static USAGES: &[Usage] = &[
    // --------------------------------------------------------------- internal commands
    Usage {
        names: &["ASSOC"],
        summary: "Shows or changes which file type an extension belongs to.",
        syntax: &["ASSOC [.ext[=[fileType]]]"],
        entries: &[
            (".ext", "The extension to show or change."),
            ("fileType", "The file type the extension belongs to; leave it out to remove the association."),
        ],
    },
    Usage {
        names: &["BREAK"],
        summary: "Turns extended CTRL+C checking on or off. It is kept only for compatibility.",
        syntax: &["BREAK [ON | OFF]"],
        entries: &[],
    },
    Usage {
        names: &["CALL"],
        summary: "Runs another batch file, or a label in this one, and comes back afterwards.",
        syntax: &["CALL [drive:][path]filename [batch-parameters]", "CALL :label [arguments]"],
        entries: &[
            ("filename", "The batch file to run."),
            ("batch-parameters", "The arguments it gets as %1 to %9 and %*."),
            (":label", "Runs this batch file from the label up to its end or EXIT /B, as if it were another one."),
        ],
    },
    Usage {
        names: &["CD", "CHDIR"],
        summary: "Shows the current folder or changes to another.",
        syntax: &["CD [/D] [drive:][path]", "CD [..]", "CD drive:"],
        entries: &[
            ("/D", "Changes the current drive as well."),
            ("..", "Goes up to the parent folder."),
            ("drive:", "Shows the current folder of that drive."),
        ],
    },
    Usage {
        names: &["CHCP"],
        summary: "Shows or sets the active code page.",
        syntax: &["CHCP [nnn]"],
        entries: &[("nnn", "The code page to use.")],
    },
    Usage { names: &["CLS"], summary: "Clears the screen.", syntax: &["CLS"], entries: &[] },
    Usage {
        names: &["COLOR"],
        summary: "Sets the console's background and text colours.",
        syntax: &["COLOR [bf]"],
        entries: &[(
            "bf",
            "Two hex digits, background then text: 0 black, 1 blue, 2 green, 3 aqua, 4 red, 5 purple, 6 yellow, 7 white, 8 gray, 9-F the light ones. COLOR alone restores the defaults.",
        )],
    },
    Usage {
        names: &["COPY"],
        summary: "Copies one or more files to another place, or joins them into one.",
        syntax: &["COPY [/Y | /-Y] source[+source2...] [destination]"],
        entries: &[
            ("source", "The file or files to copy; wildcards allowed."),
            ("+", "Joins the files into the destination."),
            ("destination", "The folder or file name for the copies."),
            ("/Y", "Overwrites without asking."),
            ("/-Y", "Asks before overwriting."),
        ],
    },
    Usage {
        names: &["DATE"],
        summary: "Shows the date.",
        syntax: &["DATE [/T]"],
        entries: &[("/T", "Shows the date without asking for a new one.")],
    },
    Usage {
        names: &["DEL", "ERASE"],
        summary: "Deletes one or more files.",
        syntax: &["DEL [/S] [/Q] names"],
        entries: &[
            ("names", "The files to delete; wildcards allowed. A folder means every file in it."),
            ("/S", "Deletes matching files in every subfolder too."),
            ("/Q", "Does not ask before deleting with a wildcard."),
        ],
    },
    Usage {
        names: &["DIR"],
        summary: "Lists the files and subfolders of a folder.",
        syntax: &["DIR [drive:][path][filename] [/A[[:]attributes]] [/B] [/S]"],
        entries: &[
            ("[drive:][path][filename]", "What to list; wildcards allowed."),
            ("/A", "Lists files with these attributes: D folders, -D anything but folders."),
            ("/B", "Lists bare names, without heading or summary."),
            ("/S", "Lists the matching files of every subfolder too."),
        ],
    },
    Usage {
        names: &["DPATH"],
        summary: "Shows or sets the data search path.",
        syntax: &["DPATH [[drive:]path[;...]]", "DPATH ;"],
        entries: &[(";", "Clears the data search path.")],
    },
    Usage {
        names: &["ECHO"],
        summary: "Shows a message, or turns the echoing of commands on or off.",
        syntax: &["ECHO [ON | OFF]", "ECHO [message]"],
        entries: &[("message", "The text to show. ECHO alone shows whether echoing is on; ECHO. shows an empty line.")],
    },
    Usage {
        names: &["ENDLOCAL"],
        summary: "Ends the environment changes that SETLOCAL started in a batch file.",
        syntax: &["ENDLOCAL"],
        entries: &[],
    },
    Usage {
        names: &["EXIT"],
        summary: "Leaves the command interpreter, or the batch file with /B.",
        syntax: &["EXIT [/B] [exitCode]"],
        entries: &[
            ("/B", "Leaves only the running batch file."),
            ("exitCode", "The exit code to give back, which also becomes ERRORLEVEL with /B."),
        ],
    },
    Usage {
        names: &["FOR"],
        summary: "Runs a command once for each item of a set.",
        syntax: &[
            "FOR %variable IN (set) DO command [parameters]",
            "FOR /D %variable IN (set) DO command",
            "FOR /R [[drive:]path] %variable IN (set) DO command",
            "FOR /L %variable IN (start,step,end) DO command",
            "FOR /F [\"options\"] %variable IN (file-set | \"string\" | 'command') DO command",
        ],
        entries: &[
            ("%variable", "A letter that names the item. Use %%variable in a batch file."),
            ("(set)", "Files, wildcards or words."),
            ("/D", "Matches folders instead of files."),
            ("/R", "Walks the folder tree from the path (default: the current folder)."),
            ("/L", "Counts from start to end in steps of step."),
            (
                "/F",
                "Splits lines of files, a string or a command's output into tokens. Options: eol=c, skip=n, delims=xxx, tokens=x,y,m-n, usebackq.",
            ),
        ],
    },
    Usage {
        names: &["FTYPE"],
        summary: "Shows or changes the command that opens a file type.",
        syntax: &["FTYPE [fileType[=[openCommandString]]]"],
        entries: &[
            ("fileType", "The file type to show or change."),
            ("openCommandString", "The command that opens it; %1 is the file, %* its arguments."),
        ],
    },
    Usage {
        names: &["GOTO"],
        summary: "Goes on with the line after a label in a batch file.",
        syntax: &["GOTO label", "GOTO :EOF"],
        entries: &[
            ("label", "The label, a line starting with a colon."),
            (":EOF", "Goes to the end of the batch file."),
        ],
    },
    Usage {
        names: &["IF"],
        summary: "Runs a command only when a condition holds.",
        syntax: &[
            "IF [NOT] ERRORLEVEL number command",
            "IF [NOT] string1==string2 command",
            "IF [NOT] EXIST filename command",
            "IF [/I] string1 compare-op string2 command",
            "IF DEFINED variable command",
            "IF condition (command) ELSE (command)",
        ],
        entries: &[
            ("NOT", "Runs the command when the condition does not hold."),
            ("ERRORLEVEL number", "Holds when the last exit code is number or more."),
            ("string1==string2", "Holds when the strings are equal."),
            ("EXIST filename", "Holds when the file exists."),
            ("compare-op", "EQU, NEQ, LSS, LEQ, GTR or GEQ; numbers compare as numbers."),
            ("/I", "Compares strings without regard to case."),
            ("DEFINED variable", "Holds when the variable is set."),
        ],
    },
    Usage {
        names: &["MD", "MKDIR"],
        summary: "Creates a folder, and the folders above it that are missing.",
        syntax: &["MD [drive:]path"],
        entries: &[],
    },
    Usage {
        names: &["MKLINK"],
        summary: "Creates a symbolic link, hard link or junction.",
        syntax: &["MKLINK [[/D] | [/H] | [/J]] link target"],
        entries: &[
            ("/D", "Links to a folder."),
            ("/H", "Creates a hard link."),
            ("/J", "Creates a folder junction."),
            ("link", "The name of the new link."),
            ("target", "What the link points to."),
        ],
    },
    Usage {
        names: &["MOVE"],
        summary: "Moves files, or renames files and folders.",
        syntax: &["MOVE [/Y | /-Y] source destination"],
        entries: &[
            ("source", "The files to move; wildcards allowed."),
            ("destination", "The folder to move them to, or the new name."),
            ("/Y", "Overwrites without asking."),
            ("/-Y", "Asks before overwriting."),
        ],
    },
    Usage {
        names: &["PATH"],
        summary: "Shows or sets the search path for programs.",
        syntax: &["PATH [[drive:]path[;...][;%PATH%]]", "PATH ;"],
        entries: &[(";", "Clears the search path: only the current folder is searched.")],
    },
    Usage {
        names: &["PAUSE"],
        summary: "Stops a batch file until a key is pressed.",
        syntax: &["PAUSE"],
        entries: &[],
    },
    Usage {
        names: &["POPD"],
        summary: "Returns to the folder PUSHD saved, and takes off a drive PUSHD made for a share.",
        syntax: &["POPD"],
        entries: &[],
    },
    Usage {
        names: &["PROMPT"],
        summary: "Changes the command prompt.",
        syntax: &["PROMPT [text]"],
        entries: &[(
            "text",
            "The new prompt: plain characters and codes, $P path, $G >, $L <, $B |, $Q =, $S space, $_ new line, $$ $, $D date, $T time, $N drive, $V version, $E escape, $H backspace, $+ PUSHD depth.",
        )],
    },
    Usage {
        names: &["PUSHD"],
        summary: "Saves the current folder for POPD, then changes to another. A share (\\\\server\\share) gets a drive letter of its own.",
        syntax: &["PUSHD [path | ..]"],
        entries: &[("path", "The folder to change to. PUSHD alone lists the saved folders.")],
    },
    Usage {
        names: &["RD", "RMDIR"],
        summary: "Removes a folder.",
        syntax: &["RD [/S] [/Q] [drive:]path"],
        entries: &[
            ("/S", "Removes everything in the folder as well."),
            ("/Q", "Does not ask before /S removes a tree."),
        ],
    },
    Usage { names: &["REM"], summary: "Marks a comment in a batch file.", syntax: &["REM [comment]"], entries: &[] },
    Usage {
        names: &["REN", "RENAME"],
        summary: "Renames files or a folder.",
        syntax: &["REN [drive:][path]filename1 filename2"],
        entries: &[("filename2", "The new name; wildcards take the matching parts of the old one.")],
    },
    Usage {
        names: &["SET"],
        summary: "Shows, sets or removes environment variables.",
        syntax: &["SET [variable=[string]]", "SET /A expression", "SET /P variable=[promptString]"],
        entries: &[
            ("variable", "The name of the variable. SET with a prefix lists the variables starting with it."),
            ("string", "The value; leave it out to remove the variable."),
            (
                "/A",
                "Evaluates an arithmetic expression: ( ) ! ~ - * / % + - << >> & ^ | = *= /= %= += -= &= ^= |= <<= >>= and commas.",
            ),
            ("/P", "Asks for the value with the prompt."),
        ],
    },
    Usage {
        names: &["SETLOCAL"],
        summary: "Starts keeping environment changes local to a batch file, until ENDLOCAL or its end.",
        syntax: &["SETLOCAL [ENABLEEXTENSIONS | DISABLEEXTENSIONS] [ENABLEDELAYEDEXPANSION | DISABLEDELAYEDEXPANSION]"],
        entries: &[
            ("ENABLEEXTENSIONS", "Turns command extensions on until ENDLOCAL."),
            ("ENABLEDELAYEDEXPANSION", "Expands !variable! when a line runs, not when it is read."),
        ],
    },
    Usage {
        names: &["SHIFT"],
        summary: "Shifts the batch parameters down by one.",
        syntax: &["SHIFT [/n]"],
        entries: &[("/n", "Starts at the nth parameter; those before it stay.")],
    },
    Usage {
        names: &["START"],
        summary: "Starts a program or opens a document, without waiting for it.",
        syntax: &[
            "START [\"title\"] [/D path] [/B] [/WAIT] [/MIN | /MAX] [command/program | document | URL] [parameters]",
        ],
        entries: &[
            ("\"title\"", "The title of a new window."),
            ("/D path", "The folder the program starts in."),
            ("/B", "Runs it in this console, without a new window."),
            ("/WAIT", "Waits for it to end."),
            ("document", "A file or URL opens with the program it belongs to."),
        ],
    },
    Usage {
        names: &["TIME"],
        summary: "Shows the time.",
        syntax: &["TIME [/T]"],
        entries: &[("/T", "Shows the time without asking for a new one.")],
    },
    Usage {
        names: &["TITLE"],
        summary: "Sets the window title of the console.",
        syntax: &["TITLE [string]"],
        entries: &[],
    },
    Usage {
        names: &["TYPE"],
        summary: "Shows the contents of text files.",
        syntax: &["TYPE [drive:][path]filename"],
        entries: &[],
    },
    Usage {
        names: &["VER"],
        summary: "Shows the operating system's name and version.",
        syntax: &["VER"],
        entries: &[],
    },
    Usage {
        names: &["VERIFY"],
        summary: "Shows or sets whether written files are verified. It is kept only for compatibility.",
        syntax: &["VERIFY [ON | OFF]"],
        entries: &[],
    },
    Usage {
        names: &["VOL"],
        summary: "Shows the label and serial number of a drive.",
        syntax: &["VOL [drive:]"],
        entries: &[],
    },
    Usage {
        names: &["LH", "LOADHIGH"],
        summary: "Runs a program; there is no upper memory to load it into.",
        syntax: &["LH [/L:region] [/S] [drive:][path]filename [parameters]"],
        entries: &[],
    },
    // --------------------------------------------------------------- tools
    Usage {
        names: &["APPEND"],
        summary: "Sets the folders where programs look for data files.",
        syntax: &["APPEND [[drive:]path[;...]]", "APPEND ;"],
        entries: &[(";", "Clears the data path.")],
    },
    Usage {
        names: &["ATTRIB"],
        summary: "Shows or changes file attributes.",
        syntax: &["ATTRIB [+R | -R] [+A | -A] [+S | -S] [+H | -H] [drive:][path][filename] [/S [/D]]"],
        entries: &[
            ("+ -", "Sets or clears an attribute."),
            ("R A S H", "Read-only, archive, system, hidden."),
            ("/S", "Works on matching files in every subfolder too."),
            ("/D", "Works on folders as well."),
        ],
    },
    Usage {
        names: &["CERTUTIL"],
        summary: "Hashes files, converts them to and from Base64 or hexadecimal, and downloads them.",
        syntax: &[
            "CERTUTIL -hashfile file [MD2 | MD4 | MD5 | SHA1 | SHA256 | SHA384 | SHA512]",
            "CERTUTIL [-f] -encode in out",
            "CERTUTIL [-f] -decode in out",
            "CERTUTIL [-f] -encodehex in out [type]",
            "CERTUTIL [-f] -decodehex in out",
            "CERTUTIL -urlcache [-split] -f url [file]",
        ],
        entries: &[
            ("-f", "Overwrites the output file."),
            ("type", "4: bytes only, 5: with characters, 10: with addresses, 11: with both, 12: one string."),
            ("-split", "Names the downloaded file after the URL when no file is given."),
        ],
    },
    Usage {
        names: &["CHOICE"],
        summary: "Asks the user to pick one of a set of keys and sets ERRORLEVEL to its position.",
        syntax: &["CHOICE [/C choices] [/N] [/CS] [/T timeout /D choice] [/M text]"],
        entries: &[
            ("/C choices", "The keys to choose from (default YN)."),
            ("/N", "Does not show the keys after the text."),
            ("/CS", "Tells upper and lower case apart."),
            ("/T timeout", "Seconds to wait before taking the /D choice."),
            ("/M text", "The question to show."),
        ],
    },
    Usage {
        names: &["CLIP"],
        summary: "Puts its input on the clipboard.",
        syntax: &["command | CLIP", "CLIP < filename"],
        entries: &[],
    },
    Usage {
        names: &["DELTREE"],
        summary: "Deletes folders with everything in them, and files.",
        syntax: &["DELTREE [/Y] [drive:]path [[drive:]path[...]]"],
        entries: &[("/Y", "Does not ask before deleting.")],
    },
    Usage {
        names: &["DOSKEY"],
        summary: "Defines command macros and shows the command history.",
        syntax: &["DOSKEY [/MACROS[:ALL]] [/HISTORY] [macroname=[text]]"],
        entries: &[
            ("/MACROS", "Lists the macros."),
            ("/HISTORY", "Lists the commands typed so far."),
            (
                "macroname=text",
                "Defines a macro; $1-$9 and $* are its arguments, $T separates commands. An empty text removes it.",
            ),
        ],
    },
    Usage {
        names: &["FC"],
        summary: "Compares two files and shows how they differ.",
        syntax: &["FC [/B] [/C] [/N] [/W] file1 file2"],
        entries: &[
            ("/B", "Compares bytes."),
            ("/C", "Ignores case."),
            ("/N", "Shows line numbers."),
            ("/W", "Treats runs of spaces and tabs as one."),
        ],
    },
    Usage {
        names: &["FIND"],
        summary: "Finds lines containing a string in files or in its input.",
        syntax: &["FIND [/V] [/C] [/N] [/I] \"string\" [[drive:][path]filename[ ...]]"],
        entries: &[
            ("/V", "Shows the lines without the string."),
            ("/C", "Shows only how many lines match."),
            ("/N", "Shows line numbers."),
            ("/I", "Ignores case."),
        ],
    },
    Usage {
        names: &["FINDSTR"],
        summary: "Finds strings or regular expressions in files or in its input.",
        syntax: &[
            "FINDSTR [/B] [/E] [/L | /R] [/S] [/I] [/X] [/V] [/N] [/M] [/F:file] [/G:file] [/C:string] [strings]",
            "        [[drive:][path]filename[ ...]]",
        ],
        entries: &[
            ("/B /E", "Matches at the beginning or end of a line."),
            ("/L /R", "Takes the strings literally, or as regular expressions."),
            ("/I", "Ignores case."),
            ("/X", "Matches whole lines only."),
            ("/V", "Shows the lines that do not match."),
            ("/N", "Shows line numbers."),
            ("/M", "Shows only the names of matching files."),
            ("/S", "Searches the folders below too."),
            ("/F:file", "Reads the names of the files to search from a file (/: the input)."),
            ("/G:file", "Reads the search strings from a file, one a line (/: the input)."),
            ("/C:string", "Searches for the string as it stands, spaces included."),
            (
                "regular expressions",
                ". any character, * repeat, ^ $ line start and end, [class] [^class], \\< \\> word start and end, \\x escape.",
            ),
        ],
    },
    Usage {
        names: &["FORFILES"],
        summary: "Runs a command for each file that matches.",
        syntax: &["FORFILES [/P path] [/M mask] [/S] [/C command] [/D [+ | -]{MM/dd/yyyy | dd}]"],
        entries: &[
            ("/P path", "The folder to start in (default: the current one)."),
            ("/M mask", "The names to match (default *)."),
            ("/S", "Goes into subfolders too."),
            (
                "/C command",
                "The command to run (default \"cmd /c echo @file\"); @file @fname @ext @path @relpath @isdir @fsize @fdate @ftime describe the match.",
            ),
            ("/D", "Files changed on or after (+) or on or before (-) a date, or that many days ago."),
        ],
    },
    Usage {
        names: &["FORMAT"],
        summary: "Formats a removable disk or disk image.",
        syntax: &["FORMAT drive: [/FS:filesystem] [/V:label] [/Q] [/F:size] [/A:size] [/Y]"],
        entries: &[
            ("/FS", "The file system: FAT, FAT32, exFAT or NTFS."),
            ("/V", "The volume label."),
            ("/Q", "Quick format."),
            ("/F /A", "The capacity and cluster size."),
            ("/Y", "Does not ask before formatting."),
        ],
    },
    Usage {
        names: &["HELP"],
        summary: "Shows help for commands.",
        syntax: &["HELP [command]"],
        entries: &[("command", "Shows the same help as command /?.")],
    },
    Usage { names: &["HOSTNAME"], summary: "Shows the computer's name.", syntax: &["HOSTNAME"], entries: &[] },
    Usage {
        names: &["IPCONFIG"],
        summary: "Shows the network adapters and their addresses.",
        syntax: &["IPCONFIG [/ALL]"],
        entries: &[("/ALL", "Shows everything known about each adapter.")],
    },
    Usage {
        names: &["JOIN"],
        summary: "Makes a drive appear as a folder of another drive.",
        syntax: &["JOIN [drive1: [drive2:]path]", "JOIN drive1: /D"],
        entries: &[("/D", "Undoes the join.")],
    },
    Usage {
        names: &["KEYB"],
        summary: "Selects the keyboard layout.",
        syntax: &["KEYB [xx[,[yyy][,[drive:][path]file]]]"],
        entries: &[("xx", "The two-letter keyboard code."), ("yyy", "The code page.")],
    },
    Usage {
        names: &["LABEL"],
        summary: "Shows or changes the label of a drive.",
        syntax: &["LABEL [drive:][label]"],
        entries: &[],
    },
    Usage {
        names: &["MEM"],
        summary: "Shows how memory is used.",
        syntax: &["MEM [/CLASSIFY | /DEBUG | /FREE | /MODULE name] [/PAGE]"],
        entries: &[],
    },
    Usage {
        names: &["MODE"],
        summary: "Shows or configures the console.",
        syntax: &["MODE CON[:] [COLS=c] [LINES=n]", "MODE CON[:] [RATE=r DELAY=d]"],
        entries: &[
            ("COLS LINES", "The width and height of the console."),
            ("RATE DELAY", "The keyboard repeat rate and delay."),
        ],
    },
    Usage {
        names: &["MORE"],
        summary: "Shows its input or files one screen at a time.",
        syntax: &["command | MORE", "MORE < filename", "MORE files"],
        entries: &[(
            "keys",
            "Space: next page; Enter: next line; Q: quit; F: next file; P n: next n lines; S n: skip n lines; =: line number.",
        )],
    },
    Usage {
        names: &["MOUNTVOL"],
        summary: "Lists, creates and removes volume mount points.",
        syntax: &["MOUNTVOL [drive: [/L | /D | /P | /S]]", "MOUNTVOL drive: volumename", "MOUNTVOL /R | /N | /E"],
        entries: &[
            ("/L", "Shows the volume of the drive."),
            ("/D", "Removes the drive letter."),
            ("/P", "Removes the drive letter and unmounts the volume."),
            ("/S", "Gives the EFI system partition the drive letter."),
            ("/R", "Removes the letters of volumes that are gone."),
            ("/N /E", "Media are no longer mounted when they are used, or are again."),
        ],
    },
    Usage {
        names: &["MSCDEX"],
        summary: "Gives CD-ROM drives drive letters.",
        syntax: &["MSCDEX /D:driver [/D:driver2 ...] [/E] [/K] [/S] [/V] [/L:letter] [/M:buffers]"],
        entries: &[("/D:driver", "The CD-ROM device driver's name.")],
    },
    Usage {
        names: &["NETSTAT"],
        summary: "Shows network connections.",
        syntax: &["NETSTAT [-a] [-n] [-o] [-p proto]"],
        entries: &[
            ("-a", "Shows listening ports and UDP endpoints too."),
            ("-n", "Shows addresses as numbers."),
            ("-o", "Shows the owning process ID."),
            ("-p proto", "Shows only TCP, UDP, TCPv6 or UDPv6."),
        ],
    },
    Usage {
        names: &["NLSFUNC"],
        summary: "Loads country-specific information.",
        syntax: &["NLSFUNC [[drive:][path]filename]"],
        entries: &[],
    },
    Usage {
        names: &["NSLOOKUP"],
        summary: "Asks a DNS server for a name or address.",
        syntax: &["NSLOOKUP name [server]"],
        entries: &[("server", "The DNS server to ask (default: the system's).")],
    },
    Usage {
        names: &["PING"],
        summary: "Checks whether another computer answers on the network.",
        syntax: &["PING [-n count] [-w timeout] [-l size] [-4] [-6] target"],
        entries: &[
            ("-n count", "How many echo requests to send (default 4)."),
            ("-w timeout", "Milliseconds to wait for each answer."),
            ("-l size", "Bytes to send in each request."),
            ("-4 -6", "Uses IPv4 or IPv6."),
        ],
    },
    Usage {
        names: &["REG"],
        summary: "Reads and changes the registry.",
        syntax: &[
            "REG QUERY keyname [/v valuename | /ve] [/s]",
            "REG ADD keyname [/v valuename | /ve] [/t type] [/s separator] [/d data] [/f]",
            "REG DELETE keyname [/v valuename | /ve | /va] [/f]",
            "REG COPY keyname1 keyname2 [/s] [/f]",
            "REG COMPARE keyname1 keyname2 [/v valuename | /ve] [/s] [/oa | /od | /os | /on]",
            "REG EXPORT keyname filename [/y]",
            "REG IMPORT filename",
        ],
        entries: &[
            ("keyname", "HKCR, HKCU, HKLM, HKU or HKCC followed by the subkey."),
            ("/v /ve /va", "One named value, the default value, all values."),
            ("/t", "REG_SZ, REG_EXPAND_SZ, REG_MULTI_SZ, REG_DWORD, REG_QWORD or REG_BINARY."),
            ("/s", "Goes into subkeys; ADD: the separator of REG_MULTI_SZ items."),
            ("/f", "Does not ask before overwriting or deleting."),
            ("/y", "Overwrites an existing file without asking."),
            ("/oa /od /os /on", "Lists everything, the differences (default), what is the same, nothing."),
        ],
    },
    Usage {
        names: &["REPLACE"],
        summary: "Replaces files with newer ones, or adds those that are missing.",
        syntax: &["REPLACE [drive1:][path1]filename [drive2:][path2] [/A] [/P] [/R] [/S] [/U] [/W]"],
        entries: &[
            ("/A", "Adds the files the destination lacks."),
            ("/P", "Asks before each file."),
            ("/R", "Replaces read-only files too."),
            ("/S", "Replaces in every subfolder of the destination."),
            ("/U", "Replaces only older files."),
            ("/W", "Waits for a key first."),
        ],
    },
    Usage {
        names: &["ROBOCOPY"],
        summary: "Copies folder trees, copying only what changed.",
        syntax: &["ROBOCOPY source destination [file [file]...] [options]"],
        entries: &[
            ("/S /E", "Copies subfolders, without or with empty ones."),
            ("/MIR", "Mirrors the tree: /E plus /PURGE."),
            ("/PURGE", "Deletes what the source no longer has."),
            ("/MOV /MOVE", "Moves files, or files and folders."),
            ("/L", "Only lists what would be done."),
            ("/XF /XD", "Leaves out these files or folders."),
            ("/XO /XN /XC /XL /XX", "Leaves out older, newer, changed, new or extra files."),
            ("/IS", "Copies files that are the same too."),
            ("/FFT", "Takes times within two seconds as the same."),
            ("/NJH /NJS /NFL /NDL /NP", "Leaves out the header, summary, file list, folder list, progress."),
            ("/NS /NC", "Leaves out the sizes or the classes."),
            ("/V /TS /FP /BYTES", "Lists skipped files, times, full paths, sizes in bytes."),
            ("/LOG:file /UNILOG:file", "Writes the log to a file (LOG+ and UNILOG+ append)."),
            ("/TEE", "Writes the log to the screen as well."),
        ],
    },
    Usage {
        names: &["SETX"],
        summary: "Saves an environment variable for later sessions.",
        syntax: &[
            "SETX variable value [/M]",
            "SETX variable /K key\\valuename [/M]",
            "SETX variable /F file { /A row,column | /R row,column string } [/D characters] [/M]",
            "SETX /F file /X [/D characters]",
        ],
        entries: &[
            ("/M", "Saves it for all users."),
            ("/K", "Takes the value from the registry (HKLM or HKCU)."),
            ("/F", "Takes a word of a text file."),
            ("/A", "The word's line and place, both counted from 0."),
            ("/R", "The same, counted from the first word equal to string."),
            ("/X", "Lists the file's words with their places."),
            ("/D", "More characters that part words, besides blanks and tabs."),
            ("/S system", "Only this computer can be named."),
        ],
    },
    Usage {
        names: &["SHARE"],
        summary: "Loads file sharing and locking support.",
        syntax: &["SHARE [/F:space] [/L:locks]"],
        entries: &[],
    },
    Usage {
        names: &["SMARTDRV"],
        summary: "Loads or shows the disk cache.",
        syntax: &["SMARTDRV [/X] [/S] [/C] [/R]"],
        entries: &[
            ("/X", "No write caching."),
            ("/S", "Shows the cache's status."),
            ("/C", "Writes cached data to disk."),
            ("/R", "Clears the cache."),
        ],
    },
    Usage {
        names: &["SORT"],
        summary: "Sorts its input or a file and writes the result.",
        syntax: &["SORT [/R] [/+n] [/C] [/UNIQUE] [[drive:][path]filename] [/O [drive:][path]filename]"],
        entries: &[
            ("/R", "Sorts in reverse order."),
            ("/+n", "Compares the lines from their n-th character on."),
            ("/C", "Tells small from capital letters."),
            ("/UNIQUE", "Writes equal lines once."),
            ("/O", "Writes the result to a file, which may be the one read."),
        ],
    },
    Usage {
        names: &["SUBST"],
        summary: "Gives a folder a drive letter of its own.",
        syntax: &["SUBST [drive1: [drive2:]path]", "SUBST drive1: /D"],
        entries: &[("/D", "Removes the drive letter."), ("SUBST alone", "Lists the drive letters it made.")],
    },
    Usage {
        names: &["SYS"],
        summary: "Makes a disk bootable and copies the system files to it.",
        syntax: &["SYS [drive1:][path] drive2:"],
        entries: &[],
    },
    Usage {
        names: &["TASKKILL"],
        summary: "Ends processes by ID or image name.",
        syntax: &["TASKKILL [/F] { /PID processid | /IM imagename } [...]"],
        entries: &[
            ("/F", "Kills the process instead of asking it to end."),
            ("/PID", "The process ID."),
            ("/IM", "The image name; * matches any characters."),
        ],
    },
    Usage {
        names: &["TASKLIST"],
        summary: "Lists the running processes.",
        syntax: &["TASKLIST [/V | /SVC | /M [module]] [/FO TABLE | LIST | CSV] [/NH]", "         [/FI filter]..."],
        entries: &[
            ("/FO", "The output format."),
            ("/NH", "Leaves out the column headers."),
            ("/V", "Adds status, user name, CPU time and window title."),
            ("/SVC", "Shows the services in each process."),
            ("/M", "Shows the loaded modules, or who uses the one given."),
            ("/FI", "Shows only what matches: \"IMAGENAME eq name\"; also"),
            ("", "SESSIONNAME, STATUS, USERNAME, WINDOWTITLE, SERVICES,"),
            ("", "MODULES (eq, ne) and PID, SESSION, MEMUSAGE, CPUTIME"),
            ("", "(eq, ne, gt, lt, ge, le). A trailing * matches any rest."),
        ],
    },
    Usage {
        names: &["TIMEOUT"],
        summary: "Waits a number of seconds, or until a key is pressed.",
        syntax: &["TIMEOUT [/T] timeout [/NOBREAK]"],
        entries: &[
            ("/T timeout", "Seconds to wait, -1 to 99999; -1 waits for a key."),
            ("/NOBREAK", "Ignores keys; only CTRL+C ends the wait."),
        ],
    },
    Usage {
        names: &["TREE"],
        summary: "Draws the folder structure of a drive or path.",
        syntax: &["TREE [drive:][path] [/F] [/A]"],
        entries: &[("/F", "Lists the files of each folder too."), ("/A", "Draws with ASCII characters.")],
    },
    Usage {
        names: &["WHERE"],
        summary: "Shows where files matching a pattern are, in the current folder and the PATH.",
        syntax: &["WHERE [/R dir] [/Q] [/F] [/T] pattern [...]"],
        entries: &[
            ("/R dir", "Searches the folder and everything below it instead."),
            ("/Q", "Shows nothing; ERRORLEVEL tells whether there was a match."),
            ("/F", "Shows the names in double quotes."),
            ("/T", "Shows size, date and time too."),
            ("pattern", "A name or wildcard, which also matches with the PATHEXT extensions."),
            ("$var:pattern", "Searches the folders the variable lists."),
            ("path:pattern", "Searches the folders named, separated by semicolons."),
        ],
    },
    Usage {
        names: &["WHOAMI"],
        summary: "Shows the current user as computer\\user, with its SID, groups and privileges.",
        syntax: &[
            "WHOAMI",
            "WHOAMI { [/USER] [/GROUPS] [/PRIV] | /ALL } [/FO format] [/NH]",
            "WHOAMI /LOGONID | /UPN | /FQDN",
        ],
        entries: &[
            ("/USER /GROUPS /PRIV", "Shows the user's SID, the groups, the privileges."),
            ("/ALL", "Shows all three."),
            ("/FO", "TABLE, LIST or CSV."),
            ("/NH", "Leaves out the headings of a table or of CSV."),
            ("/LOGONID", "Shows the SID of the session."),
            ("/UPN /FQDN", "Name a domain account, which there is none of."),
        ],
    },
    Usage {
        names: &["XCOPY"],
        summary: "Copies files and folder trees.",
        syntax: &[
            "XCOPY source [destination] [/A | /M] [/D[:m-d-y]] [/U] [/EXCLUDE:list[+list]...] [/S [/E]]",
            "      [/T] [/I] [/Q] [/F] [/L] [/P] [/W] [/Y | /-Y] [/C] [/H] [/R] [/K]",
        ],
        entries: &[
            ("/A /M", "Copies only files with the archive attribute; /M then clears it at the source."),
            ("/D:m-d-y", "Copies files changed on or after the day; without one, files newer than the destination's."),
            ("/U", "Copies only files the destination already has."),
            ("/EXCLUDE:list", "Leaves out files whose full path holds one of the lines of the list files."),
            ("/S /E", "Copies subfolders, without or with empty ones."),
            ("/I", "Takes a new destination to be a folder."),
            ("/Q /F", "Shows no names, or full source and destination names."),
            ("/L", "Only lists what would be copied."),
            ("/P /W", "Asks for each file, or waits for a key before the first."),
            ("/Y /-Y", "Overwrites without asking, or asks."),
            ("/C", "Goes on after errors."),
            ("/H", "Copies hidden and system files too."),
            ("/R /K", "Overwrites read-only files, or keeps the read-only attribute of the source."),
            ("/T", "Creates only the folder structure."),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every applet name `applets::lookup` answers to, in either dialect.
    const APPLETS: &[&str] = &[
        "append", "attrib", "certutil", "choice", "clip", "deltree", "doskey", "fc", "find", "findstr", "forfiles",
        "format", "help", "hostname", "ipconfig", "join", "keyb", "label", "lh", "loadhigh", "mem", "mode", "more",
        "mountvol", "mscdex", "netstat", "nlsfunc", "nslookup", "ping", "reg", "replace", "robocopy", "setx", "share",
        "smartdrv", "sort", "subst", "sys", "taskkill", "tasklist", "timeout", "tree", "where", "whoami", "xcopy",
    ];

    #[test]
    fn every_command_has_usage_help() {
        let builtins = crate::builtins::names();
        for name in builtins.iter().chain(APPLETS) {
            for dialect in [Dialect::Cmd, Dialect::Command] {
                let text = text(name, dialect).unwrap_or_else(|| panic!("no help for {name}"));
                assert!(text.lines().count() >= 3, "{name}");
                assert!(text.lines().all(|l| l.chars().count() <= 79 || !l.contains(' ')), "{name}: {text}");
            }
        }
    }

    #[test]
    fn only_a_leading_slash_question_mark_asks_for_help() {
        assert!(asks_for_help(" /?"));
        assert!(asks_for_help("/? x"));
        assert!(!asks_for_help(" x /?"));
        assert!(!asks_for_help("/?x"));
        assert!(!asks_for_help(".\\/?"));
    }

    #[test]
    fn command_uses_the_narrower_layout() {
        let cmd = text("find", Dialect::Cmd).unwrap();
        let dos = text("find", Dialect::Command).unwrap();
        assert!(cmd.contains("\n  /V          Shows"));
        assert!(dos.contains("\n  /V      Shows"));
    }
}
