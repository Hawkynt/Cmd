//! The memory-resident programs an MS-DOS `AUTOEXEC.BAT` loads: `SHARE`, `NLSFUNC`, `KEYB`,
//! `APPEND`, `SMARTDRV`, `MSCDEX` (COMMAND only). There is no memory to stay resident in, so each
//! remembers that it was loaded and what it was told, and answers as MS-DOS 6.22 does — messages,
//! streams and ERRORLEVELs recorded from MS-DOS 6.22 in QEMU (spec §7); `MSCDEX`'s success texts come
//! from the message table in `MSCDEX.EXE` 2.23, as no CD-ROM driver could be loaded there.

use super::done;
use crate::argv::split_program_args;
use crate::host::{DriveKind, Host};
use crate::interp::{Flow, Interpreter, Io};

/// What the resident programs were told, for the session.
#[derive(Clone, Debug, Default)]
pub struct Residents {
    pub share: bool,
    pub nlsfunc: bool,
    /// `SMARTDRV` loaded, and whether hard disks cache writes (`/X` turns it off).
    pub smartdrv: Option<bool>,
    pub mscdex: bool,
    /// `APPEND` loaded, its data path and switches.
    pub append: Option<AppendState>,
    /// `KEYB`: keyboard code and code page.
    pub keyboard: Option<(String, u32)>,
    /// `DOSKEY` loaded (COMMAND) and its macros, in definition order.
    pub doskey: bool,
    pub macros: Vec<(String, String)>,
    /// The console size `MODE` set, in columns and lines.
    pub console: Option<(u16, u16)>,
}

/// What `APPEND` was told: the data path and how far it reaches.
#[derive(Clone, Debug)]
pub struct AppendState {
    /// The data path, upper case, `;`-separated (`None`: *No Append*).
    pub path: Option<String>,
    /// `/X:ON`: APPEND answers find-first too, so program lookup, COPY's sources and FC's first
    /// file search the data path (`Interpreter::resolve_for_finding`).
    pub extended: bool,
    /// `/PATH:ON` (the default): names with a drive or folder are looked for too.
    pub with_paths: bool,
}

impl Default for AppendState {
    fn default() -> Self {
        AppendState { path: None, extended: false, with_paths: true }
    }
}

impl AppendState {
    /// The data path's folders, when there is a path.
    pub fn folders(&self) -> Vec<&str> {
        self.path
            .as_deref()
            .map(|p| p.split(';').map(str::trim).filter(|d| !d.is_empty()).collect())
            .unwrap_or_default()
    }
}

/// The keyboard codes MS-DOS 6.22's `KEYB` accepts (tried one by one in MS-DOS 6.22).
const KEYBOARD_CODES: [&str; 23] = [
    "US", "FR", "GR", "IT", "SP", "UK", "PO", "SG", "SF", "DK", "BE", "NL", "NO", "LA", "SV", "SU", "CF", "BR", "CZ",
    "SL", "PL", "HU", "YU",
];

/// The code page MS-DOS 6.22 runs with unless told otherwise.
const DEFAULT_CODE_PAGE: u32 = 437;

/// `SHARE`: loads once; again it answers *SHARE already installed* (ERRORLEVEL 255).
pub fn share<H: Host>(me: &mut Interpreter<H>, _rest: &str, io: &Io) -> Flow {
    if std::mem::replace(&mut me.residents.share, true) {
        me.errln(io, "SHARE already installed");
        return done(me, 255);
    }
    done(me, 0)
}

/// `NLSFUNC`: loads once; again it answers *NLSFUNC already installed* (ERRORLEVEL 80).
pub fn nlsfunc<H: Host>(me: &mut Interpreter<H>, _rest: &str, io: &Io) -> Flow {
    if std::mem::replace(&mut me.residents.nlsfunc, true) {
        me.errln(io, "NLSFUNC already installed");
        return done(me, 80);
    }
    done(me, 0)
}

/// `KEYB [xx[,[cp][,[path]file]]]`: without arguments reports the keyboard, otherwise sets it.
pub fn keyb<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let spec = split_program_args(rest).into_iter().find(|a| !a.starts_with('/'));
    let Some(spec) = spec else {
        match me.residents.keyboard.clone() {
            None => me.outln(io, "KEYB has not been installed"),
            Some((code, page)) => me.outln(io, &format!("Current keyboard code: {code}  code page: {page}")),
        }
        me.outln(io, "Active code page not available from CON device");
        return done(me, 0);
    };
    let mut parts = spec.split(',');
    let code = parts.next().unwrap_or_default().to_ascii_uppercase();
    if !KEYBOARD_CODES.contains(&code.as_str()) {
        me.outln(io, "Invalid keyboard code specified");
        return done(me, 1);
    }
    let page = parts.next().and_then(|p| p.trim().parse().ok()).unwrap_or(DEFAULT_CODE_PAGE);
    me.residents.keyboard = Some((code, page));
    done(me, 0)
}

/// `APPEND [path[;path…] | ;] [/X[:ON|:OFF]] [/PATH:ON|OFF] [/E]`: the data path, which files
/// opened for reading are looked for in (spec §6, `Interpreter::resolve_for_reading`). The first
/// call loads it (`/E` only then); without a path or switch it shows *APPEND=…* or *No Append*.
pub fn append<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let loading = me.residents.append.is_none();
    let mut path = None;
    let (mut extended, mut with_paths) = (None, None);
    for arg in split_program_args(rest) {
        let upper = arg.to_ascii_uppercase();
        match upper.as_str() {
            "/E" if !loading => {
                me.errln(io, &format!("Invalid switch -  {arg}"));
                return done(me, 1);
            }
            "/X" | "/X:ON" => extended = Some(true),
            "/X:OFF" => extended = Some(false),
            "/PATH:ON" => with_paths = Some(true),
            "/PATH:OFF" => with_paths = Some(false),
            _ if !arg.starts_with('/') => path = Some(upper),
            _ => {}
        }
    }
    let switched = extended.is_some() || with_paths.is_some();
    let current = me.residents.append.get_or_insert_with(AppendState::default);
    current.extended = extended.unwrap_or(current.extended);
    current.with_paths = with_paths.unwrap_or(current.with_paths);
    match path {
        Some(p) if p == ";" => current.path = None,
        Some(p) => current.path = Some(p),
        None if loading || switched => {}
        // The path goes to stdout, *No Append* to the console (recorded from MS-DOS 6.22).
        None => match current.path.clone() {
            Some(p) => me.outln(io, &format!("APPEND={p}")),
            None => me.errln(io, "No Append"),
        },
    }
    done(me, 0)
}

/// `SMARTDRV [/X] [drive[+|-]…] [/S] …`: the first call loads the cache silently (`/X`: no write
/// caching); after that every call prints the cache status and sets ERRORLEVEL 1, as MS-DOS 6.22's
/// does. Asked for status (`/S`, `/C`, `/R`, `/?`) before it is loaded, it prints its help.
pub fn smartdrv<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args: Vec<String> = split_program_args(rest).into_iter().map(|a| a.to_ascii_uppercase()).collect();
    let no_write = args.iter().any(|a| a == "/X");
    let Some(write) = me.residents.smartdrv else {
        if args.iter().any(|a| ["/S", "/C", "/R", "/?"].contains(&a.as_str())) {
            for line in SMARTDRV_HELP {
                me.outln(io, line);
            }
            return done(me, 1);
        }
        me.residents.smartdrv = Some(!no_write);
        return done(me, 0);
    };
    let write = write && !no_write;
    me.residents.smartdrv = Some(write);
    for line in [
        "Microsoft SMARTDrive Disk Cache version 5.01",
        "Copyright 1991,1993 Microsoft Corp.",
        "",
        "Cache size:  2,097,152 bytes",
        "Cache size while running Windows:  2,097,152 bytes",
        "",
        "            Disk Caching Status",
        "drive   read cache   write cache   buffering",
        "--------------------------------------------",
    ] {
        me.outln(io, line);
    }
    // MS-DOS always has A: and B:; the hard disks follow.
    let disks: Vec<char> = me
        .host
        .drives()
        .into_iter()
        .filter(|d| d.letter > 'B' && matches!(d.kind, DriveKind::Fixed | DriveKind::Image))
        .map(|d| d.letter)
        .collect();
    for letter in ['A', 'B'] {
        me.outln(io, &format!("  {letter}:       yes           no           no"));
    }
    let write = if write { "yes" } else { "no " };
    for letter in disks {
        me.outln(io, &format!("  {letter}:       yes           {write}          no"));
    }
    for line in ["Write behind data will be committed before command prompt returns.", "", ""] {
        me.outln(io, line);
    }
    me.outln(io, "For help, type \"Smartdrv /?\".");
    done(me, 1)
}

/// `SMARTDRV`'s help, as MS-DOS 6.22 prints it.
const SMARTDRV_HELP: [&str; 22] = [
    "",
    "Installs and configures the SMARTDrive disk-caching utility.",
    "",
    "SMARTDRV [/X] [[drive[+|-]]...] [/U] [/C | /R] [/F | /N] [/L] [/V | /Q | /S]",
    "         [InitCacheSize [WinCacheSize]] [/E:ElementSize] [/B:BufferSize]",
    "",
    "/X              Disables write-behind caching for all drives.",
    "drive           Sets caching options on specific drive(s). The specified",
    "                drive(s) will have write-caching disabled unless you add +.",
    "+               Enables write-behind caching for the specified drive.",
    "-               Disables all caching for the specified drive.",
    "/U              Do not load CD-ROM caching module.",
    "/C              Writes all information currently in write-cache to hard disk. ",
    "/R              Clears the cache and restarts SMARTDrive.",
    "/F              Writes cached data before command prompt returns (default).",
    "/N              Doesn't write cached data before command prompt returns.",
    "/L              Prevents SMARTDrive from loading itself into upper memory.",
    "/V              Displays SMARTDrive status messages when loading.",
    "/Q              Does not display status information.",
    "/S              Displays additional information about SMARTDrive's status.",
    "InitCacheSize   Specifies XMS memory (KB) for the cache.",
    "WinCacheSize    Specifies XMS memory (KB) for the cache with Windows.",
];

/// `MSCDEX /D:driver [/L:letter] …`: the CD-ROM extensions. The optical drives the host maps are
/// its CD-ROM drives; without one, the driver is *not found*, as on a PC without a CD-ROM driver.
pub fn mscdex<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let driver = args.iter().find_map(|a| {
        let upper = a.to_ascii_uppercase();
        upper.strip_prefix("/D:").map(str::to_string)
    });
    let Some(driver) = driver else {
        me.outln(io, "usage: MSCDEX [/E/K/S/V] [/D:<driver> ... ] [/L:<letter>] [/M:<buffers>]");
        return done(me, 87);
    };
    if me.residents.mscdex {
        me.outln(io, "MSCDEX Version 2.23 already started");
        return done(me, 1);
    }
    let optical: Vec<char> =
        me.host.drives().into_iter().filter(|d| d.kind == DriveKind::Optical).map(|d| d.letter).collect();
    if optical.is_empty() {
        me.outln(io, &format!("Device driver not found: '{driver}'."));
        me.outln(io, "No valid CDROM device drivers selected");
        return done(me, 5);
    }
    me.residents.mscdex = true;
    me.outln(io, "MSCDEX Version 2.23");
    me.outln(io, "Copyright (C) Microsoft Corp. 1986-1993. All rights reserved.");
    for (unit, letter) in optical.into_iter().enumerate() {
        me.outln(io, &format!("\tDrive {letter}: = Driver {driver} unit {unit}"));
    }
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_keyboard_code_is_two_letters_and_unique() {
        let mut codes = KEYBOARD_CODES.to_vec();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), KEYBOARD_CODES.len());
        assert!(KEYBOARD_CODES.iter().all(|c| c.len() == 2));
    }
}
