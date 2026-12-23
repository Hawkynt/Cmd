//! `ROBOCOPY source destination [file …] [options]`: copies what is new or changed, logs the job in
//! robocopy.exe's layout and reports the result as its exit-code bit mask (1 copied, 2 extras, 8
//! failures, 16 fatal). Layouts recorded from Windows' `robocopy.exe` (spec §7).

use std::io::Write;

use super::done;
use super::xcopy::ensure_dir;
use crate::argv::split_program_args;
use crate::builtins::grouped;
use crate::host::{DirEntry, FileInfo, Host, HostFile, LocalTime};
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

/// How the files are read; robocopy's switches change nothing here but are shown in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Restartable,
    Backup,
    RestartableOrBackup,
}

/// `/LOG:`: where the log goes besides or instead of the output.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LogFile {
    path: String,
    append: bool,
    /// `/UNILOG:`: UTF-16.
    unicode: bool,
}

#[derive(Debug)]
struct Options {
    patterns: Vec<String>,
    exclude_files: Vec<String>,
    exclude_dirs: Vec<String>,
    subdirs: bool,
    empty_dirs: bool,
    purge: bool,
    mirror: bool,
    move_files: bool,
    move_dirs: bool,
    list: bool,
    no_job_header: bool,
    no_job_summary: bool,
    no_file_list: bool,
    no_dir_list: bool,
    no_progress: bool,
    no_sizes: bool,
    no_classes: bool,
    full_paths: bool,
    times: bool,
    all_bytes: bool,
    verbose: bool,
    report_extras: bool,
    tee: bool,
    log: Option<LogFile>,
    mode: Option<Mode>,
    unbuffered: bool,
    eta: bool,
    threads: Option<u32>,
    /// `/FFT`: times within two seconds are the same.
    fat_times: bool,
    dst: bool,
    include_same: bool,
    include_tweaked: bool,
    exclude_older: bool,
    exclude_newer: bool,
    exclude_changed: bool,
    exclude_lonely: bool,
    exclude_extra: bool,
    exclude_junctions: bool,
    copy_flags: String,
    copy_all: bool,
    dir_copy_flags: String,
    retries: u32,
    wait: u32,
    quit: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            patterns: Vec::new(),
            exclude_files: Vec::new(),
            exclude_dirs: Vec::new(),
            subdirs: false,
            empty_dirs: false,
            purge: false,
            mirror: false,
            move_files: false,
            move_dirs: false,
            list: false,
            no_job_header: false,
            no_job_summary: false,
            no_file_list: false,
            no_dir_list: false,
            no_progress: false,
            no_sizes: false,
            no_classes: false,
            full_paths: false,
            times: false,
            all_bytes: false,
            verbose: false,
            report_extras: false,
            tee: false,
            log: None,
            mode: None,
            unbuffered: false,
            eta: false,
            threads: None,
            fat_times: false,
            dst: false,
            include_same: false,
            include_tweaked: false,
            exclude_older: false,
            exclude_newer: false,
            exclude_changed: false,
            exclude_lonely: false,
            exclude_extra: false,
            exclude_junctions: false,
            copy_flags: "DAT".into(),
            copy_all: false,
            dir_copy_flags: "DA".into(),
            retries: 1_000_000,
            wait: 30,
            quit: false,
        }
    }
}

impl Options {
    /// One switch, without its slash; false when robocopy has none of that name.
    fn apply(&mut self, switch: &str) -> bool {
        let (name, value) = switch.split_once(':').map_or((switch, None), |(n, v)| (n, Some(v)));
        let number = |old: u32| value.and_then(|v| v.parse().ok()).unwrap_or(old);
        let name = name.to_ascii_uppercase();
        match name.as_str() {
            "S" => self.subdirs = true,
            "E" => (self.subdirs, self.empty_dirs) = (true, true),
            "MIR" => (self.subdirs, self.empty_dirs, self.purge, self.mirror) = (true, true, true, true),
            "PURGE" => self.purge = true,
            "MOV" => self.move_files = true,
            "MOVE" => (self.move_files, self.move_dirs) = (true, true),
            "L" => self.list = true,
            "NJH" => self.no_job_header = true,
            "NJS" => self.no_job_summary = true,
            "NFL" => self.no_file_list = true,
            "NDL" => self.no_dir_list = true,
            "NP" => self.no_progress = true,
            "NS" => self.no_sizes = true,
            "NC" => self.no_classes = true,
            "FP" => self.full_paths = true,
            "TS" => self.times = true,
            "BYTES" => self.all_bytes = true,
            "V" => self.verbose = true,
            "X" => self.report_extras = true,
            "TEE" => self.tee = true,
            "LOG" | "LOG+" | "UNILOG" | "UNILOG+" => match value.filter(|v| !v.is_empty()) {
                Some(path) => {
                    let (append, unicode) = (name.ends_with('+'), name.starts_with("UNI"));
                    self.log = Some(LogFile { path: path.to_string(), append, unicode });
                }
                None => return false,
            },
            "Z" => self.mode = Some(Mode::Restartable),
            "B" => self.mode = Some(Mode::Backup),
            "ZB" => self.mode = Some(Mode::RestartableOrBackup),
            "J" => self.unbuffered = true,
            "ETA" => self.eta = true,
            "MT" => self.threads = Some(number(8)),
            "FFT" => self.fat_times = true,
            "DST" => self.dst = true,
            "IS" => self.include_same = true,
            "IT" => self.include_tweaked = true,
            "XO" => self.exclude_older = true,
            "XN" => self.exclude_newer = true,
            "XC" => self.exclude_changed = true,
            "XL" => self.exclude_lonely = true,
            "XX" => self.exclude_extra = true,
            "XJ" => self.exclude_junctions = true,
            "COPY" => self.copy_flags = value.unwrap_or("").to_ascii_uppercase(),
            "SEC" => self.copy_flags = "DATS".into(),
            "COPYALL" => self.copy_all = true,
            "DCOPY" => self.dir_copy_flags = value.unwrap_or("").to_ascii_uppercase(),
            "NDCOPY" => {}
            "R" => self.retries = number(self.retries),
            "W" => self.wait = number(self.wait),
            "QUIT" => self.quit = true,
            _ => return false,
        }
        true
    }

    /// The header's *Options :* line, in robocopy's order.
    fn describe(&self) -> String {
        let mut words: Vec<String> = Vec::new();
        if self.patterns.iter().any(|p| p == "*.*") {
            words.push("*.*".into());
        }
        let mut flag = |on: bool, text: &str| {
            if on {
                words.push(text.to_string());
            }
        };
        flag(self.fat_times, "/FFT");
        flag(self.dst, "/DST");
        flag(self.verbose, "/V");
        flag(self.report_extras, "/X");
        flag(self.times, "/TS");
        flag(self.full_paths, "/FP");
        flag(self.all_bytes, "/BYTES");
        flag(self.no_sizes, "/NS");
        flag(self.no_classes, "/NC");
        flag(self.no_dir_list, "/NDL");
        flag(self.no_file_list, "/NFL");
        flag(self.tee, "/TEE");
        flag(self.no_job_summary, "/NJS");
        flag(self.list, "/L");
        flag(self.subdirs, "/S");
        flag(self.empty_dirs, "/E");
        if self.copy_all {
            flag(true, "/COPYALL");
        } else {
            flag(true, &format!("/DCOPY:{}", self.dir_copy_flags));
            flag(true, &format!("/COPY:{}", self.copy_flags));
        }
        flag(self.move_files && !self.move_dirs, "/MOV");
        flag(self.move_dirs, "/MOVE");
        flag(self.purge, "/PURGE");
        flag(self.mirror, "/MIR");
        flag(self.mode == Some(Mode::Restartable), "/Z");
        flag(self.mode == Some(Mode::Backup), "/B");
        flag(self.mode == Some(Mode::RestartableOrBackup), "/ZB");
        flag(self.unbuffered, "/J");
        flag(self.no_progress, "/NP");
        flag(self.eta, "/ETA");
        flag(self.threads.is_some(), &format!("/MT:{}", self.threads.unwrap_or(0)));
        flag(self.include_same, "/IS");
        flag(self.include_tweaked, "/IT");
        flag(self.exclude_older, "/XO");
        flag(self.exclude_newer, "/XN");
        flag(self.exclude_changed, "/XC");
        flag(self.exclude_lonely, "/XL");
        flag(self.exclude_extra, "/XX");
        flag(self.exclude_junctions, "/XJ");
        flag(true, &format!("/R:{}", self.retries));
        flag(true, &format!("/W:{}", self.wait));
        words.join(" ")
    }

    fn matches_pattern(&self, name: &str) -> bool {
        self.patterns.iter().any(|p| winpath::wildcard_match(p, name))
    }

    fn excludes_file(&self, name: &str) -> bool {
        self.exclude_files.iter().any(|p| winpath::wildcard_match(p, name))
    }

    fn excludes_dir(&self, name: &str) -> bool {
        self.exclude_dirs.iter().any(|p| winpath::wildcard_match(p, name))
    }

    /// Several threads list the files with their paths and no folders.
    fn lists_dirs(&self) -> bool {
        !self.no_dir_list && self.threads.is_none()
    }

    /// The line of a folder: its class, the number of its files (-1 when it was not looked into).
    fn dir_line(&self, class: &str, files: i64, path: &str) -> String {
        let class = if self.no_classes { String::new() } else { format!("{class:<12}") };
        // Without sizes the count goes too, unless other columns keep it.
        let count = if self.no_sizes && !self.no_classes { String::new() } else { format!("{files:>8}") };
        format!("\t{class}{count}\t{path}\\")
    }

    /// The line of a file, without the progress that follows it.
    fn file_line(&self, class: &str, info: &FileInfo, name: &str) -> String {
        let class = if self.no_classes { "  ".to_string() } else { format!("{class:<14}") };
        let mut size = match self.no_sizes && !self.times && !self.all_bytes {
            true => String::new(),
            false if self.all_bytes => format!("{:>8}", info.size),
            false => format!("{:>8}", file_size(info.size)),
        };
        if self.times {
            size.push_str(&format!(" {}", stamp(&info.modified.unwrap_or_default())));
        }
        format!("\t{class}\t\t{size}\t{name}")
    }
}

/// The command line, as far as it could be read.
#[derive(Debug, Default)]
struct Command {
    source: Option<String>,
    destination: Option<String>,
    options: Options,
    error: Option<String>,
}

impl Command {
    fn parse(args: &[String]) -> Self {
        let mut command = Self::default();
        let mut positional = Vec::new();
        let mut list = None;
        for (n, arg) in args.iter().enumerate() {
            let o = &mut command.options;
            match arg.strip_prefix('/') {
                None => match list {
                    Some("XF") => o.exclude_files.push(arg.clone()),
                    Some(_) => o.exclude_dirs.push(arg.clone()),
                    None => positional.push(arg.clone()),
                },
                Some(s) if s.eq_ignore_ascii_case("XF") => list = Some("XF"),
                Some(s) if s.eq_ignore_ascii_case("XD") => list = Some("XD"),
                Some(switch) => {
                    list = None;
                    if !o.apply(switch) {
                        command.error = Some(invalid_parameter(n, arg));
                        break;
                    }
                }
            }
        }
        let mut positional = positional.into_iter();
        (command.source, command.destination) = (positional.next(), positional.next());
        if command.error.is_none() {
            command.options.patterns = positional.collect();
            if command.options.patterns.is_empty() {
                command.options.patterns.push("*.*".into());
            }
            if command.destination.is_none() {
                command.error = Some("ERROR : No Destination Directory Specified.".into());
            }
        }
        command
    }
}

fn invalid_parameter(index: usize, arg: &str) -> String {
    format!("ERROR : Invalid Parameter #{} : \"{arg}\"", index + 1)
}

/// Where the job's lines go: the output, a log file, or with `/TEE` both.
struct Log {
    file: Option<Box<dyn HostFile>>,
    unicode: bool,
    console: bool,
}

impl Log {
    fn line<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, text: &str) {
        if self.console {
            me.outln(io, text);
        }
        if let Some(file) = &mut self.file {
            let text = format!("{text}{}", me.host.newline());
            let _ = match self.unicode {
                true => file.write_all(&text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()),
                false => file.write_all(text.as_bytes()),
            };
        }
    }
}

/// `Wednesday, December 23, 2026 8:42:24 PM`.
fn long_time(t: &LocalTime) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let day = DAYS[t.weekday as usize % 7];
    let month = MONTHS[(t.month.max(1) as usize - 1) % 12];
    let hour = if t.hour.is_multiple_of(12) { 12 } else { t.hour % 12 };
    let half = if t.hour < 12 { "AM" } else { "PM" };
    format!("{day}, {month} {}, {} {hour}:{:02}:{:02} {half}", t.day, t.year, t.minute, t.second)
}

/// `2026/12/23 20:42:36`.
fn stamp(t: &LocalTime) -> String {
    format!("{}/{:02}/{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// `bytes` in a unit with some decimals; robocopy cuts, it does not round.
fn scaled(bytes: u64, unit: u64, decimals: u32) -> String {
    let scale = 10u64.pow(decimals);
    let fraction = (u128::from(bytes % unit) * u128::from(scale) / u128::from(unit)) as u64;
    format!("{}.{fraction:0width$}", bytes / unit, width = decimals as usize)
}

/// A file's size in the list: bytes below 1 MiB, then `1.4 m`, `2.0 g`.
fn file_size(bytes: u64) -> String {
    match bytes {
        0..MIB => bytes.to_string(),
        MIB..GIB => format!("{} m", scaled(bytes, MIB, 1)),
        _ => format!("{} g", scaled(bytes, GIB, 1)),
    }
}

/// A sum of sizes in the summary: `19.5 k`, `1.43 m`, `2.128 g`.
fn sum_size(bytes: u64) -> String {
    match bytes {
        0..KIB => bytes.to_string(),
        KIB..MIB => format!("{} k", scaled(bytes, KIB, 1)),
        MIB..GIB => format!("{} m", scaled(bytes, MIB, 2)),
        _ => format!("{} g", scaled(bytes, GIB, 3)),
    }
}

/// Centiseconds from `start` to `end`, at most a day apart.
fn elapsed(start: &LocalTime, end: &LocalTime) -> u64 {
    const DAY: u64 = 24 * 360_000;
    let of = |t: &LocalTime| {
        (u64::from(t.hour) * 3600 + u64::from(t.minute) * 60 + u64::from(t.second)) * 100 + u64::from(t.centisecond)
    };
    (of(end) + DAY - of(start)) % DAY
}

/// `0:01:05`.
fn duration(centiseconds: u64) -> String {
    let s = centiseconds / 100;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// One row of the summary.
#[derive(Default)]
struct Tally {
    total: u64,
    copied: u64,
    skipped: u64,
    failed: u64,
    extras: u64,
}

impl Tally {
    /// The columns; mismatches (a file where a folder is, or the reverse) are not told apart.
    fn columns(&self, show: impl Fn(u64) -> String) -> [String; 6] {
        [self.total, self.copied, self.skipped, 0, self.failed, self.extras].map(show)
    }
}

/// The summary's rows; a column is ten wide, or as wide as its longest entry and a blank.
fn table(rows: &[(&str, [String; 6])]) -> Vec<String> {
    let width = |column: usize| rows.iter().map(|(_, cells)| cells[column].len() + 1).max().unwrap_or(0).max(10);
    let line = |(label, cells): &(&str, [String; 6])| {
        let cells = cells.iter().enumerate().map(|(n, cell)| format!("{cell:>0$}", width(n)));
        format!("{label:>10}{}", cells.collect::<String>())
    };
    rows.iter().map(line).collect()
}

/// What robocopy says after a wrong command line.
const USAGE: &str = "
       Simple Usage :: ROBOCOPY source destination /MIR

             source :: Source Directory (drive:\\path or \\\\server\\share\\path).
        destination :: Destination Dir  (drive:\\path or \\\\server\\share\\path).
               /MIR :: Mirror a complete directory tree.

    For more usage information run ROBOCOPY /?

                                                          
****  /MIR can DELETE files as well as copy them !";

/// What a source file is to the destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    New,
    Newer,
    Older,
    Changed,
    Same,
}

impl Class {
    fn of(source: &FileInfo, target: Option<&FileInfo>, fat_times: bool) -> Self {
        let Some(target) = target else { return Class::New };
        let (a, b) = (&source.modified, &target.modified);
        let same_time = a == b
            || fat_times
                && matches!((a, b), (Some(a), Some(b))
                    if (a.year, a.month, a.day) == (b.year, b.month, b.day)
                        && elapsed(a, b).min(elapsed(b, a)) <= 200);
        match a.cmp(b) {
            _ if same_time && source.size == target.size => Class::Same,
            _ if same_time => Class::Changed,
            std::cmp::Ordering::Greater => Class::Newer,
            _ => Class::Older,
        }
    }

    /// The name of a file that is copied.
    fn copied(self) -> &'static str {
        match self {
            Class::New => "    New File",
            Class::Newer => "    Newer",
            Class::Older => "    Older",
            Class::Changed => "    Changed",
            Class::Same => "    Same",
        }
    }

    /// The name `/V` gives a file that is not.
    fn skipped(self) -> &'static str {
        match self {
            Class::New => "        lonely",
            Class::Newer => "         newer",
            Class::Older => "         older",
            Class::Changed => "       changed",
            Class::Same => "          same",
        }
    }
}

fn sorted<H: Host>(me: &Interpreter<H>, dir: &str) -> Vec<DirEntry> {
    let mut entries = me.host.read_dir(dir).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    entries
}

fn find<'a>(list: &'a [DirEntry], name: &str, dir: bool) -> Option<&'a DirEntry> {
    list.iter().find(|e| e.info.is_dir == dir && e.name.eq_ignore_ascii_case(name))
}

struct Job {
    options: Options,
    source: String,
    destination: String,
    log: Log,
    dirs: Tally,
    files: Tally,
    bytes: Tally,
}

impl Job {
    fn file_name(&self, dir: &str, name: &str) -> String {
        if self.options.full_paths || !self.options.lists_dirs() { winpath::join(dir, name) } else { name.to_string() }
    }

    fn list_dir<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, class: &str, files: i64, path: &str) {
        if self.options.lists_dirs() {
            let line = self.options.dir_line(class, files, path);
            self.log.line(me, io, &line);
        }
    }

    fn list_file<H: Host>(
        &mut self,
        me: &mut Interpreter<H>,
        io: &Io,
        class: &str,
        dir: &str,
        e: &DirEntry,
        end: &str,
    ) {
        if !self.options.no_file_list {
            let line = self.options.file_line(class, &e.info, &self.file_name(dir, &e.name));
            self.log.line(me, io, &format!("{line}{end}"));
        }
    }

    /// A file only the destination has.
    fn extra_file<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, dir: &str, e: &DirEntry) {
        self.files.extras += 1;
        self.bytes.extras += e.info.size;
        if !self.options.exclude_extra {
            self.list_file(me, io, "  *EXTRA File", dir, e, "");
            if self.options.purge && !self.options.list {
                let _ = me.host.remove_file(&winpath::join(dir, &e.name));
            }
        }
    }

    /// A folder only the destination has; its content counts when it is to go.
    fn extra_dir<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, path: &str) {
        self.dirs.extras += 1;
        if self.options.exclude_extra {
            return;
        }
        self.list_dir(me, io, "*EXTRA Dir", -1, path);
        if !self.options.purge {
            return;
        }
        let entries = sorted(me, path);
        for e in entries.iter().filter(|e| !e.info.is_dir) {
            self.extra_file(me, io, path, e);
        }
        for e in entries.iter().filter(|e| e.info.is_dir) {
            self.extra_dir(me, io, &winpath::join(path, &e.name));
        }
        if !self.options.list {
            let _ = me.host.remove_dir(path);
        }
    }

    fn dir<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, rel: &str) {
        let at = |root: &str| if rel.is_empty() { root.to_string() } else { winpath::join(root, rel) };
        let (sdir, ddir) = (at(&self.source), at(&self.destination));
        let (from, to) = (sorted(me, &sdir), sorted(me, &ddir));
        let exists = me.host.metadata(&ddir).is_some();
        self.dirs.total += 1;
        *(if exists { &mut self.dirs.skipped } else { &mut self.dirs.copied }) += 1;
        // The destination itself, and with /E every directory, exist even when nothing is copied.
        if !self.options.list && (rel.is_empty() || self.options.empty_dirs) {
            ensure_dir(me, &ddir);
        }
        let files: Vec<&DirEntry> =
            from.iter().filter(|e| !e.info.is_dir && self.options.matches_pattern(&e.name)).collect();
        self.list_dir(me, io, if exists { "" } else { "  New Dir" }, files.len() as i64, &sdir);
        for d in to.iter().filter(|d| d.info.is_dir) {
            if !self.options.excludes_dir(&d.name) && find(&from, &d.name, true).is_none() {
                self.extra_dir(me, io, &winpath::join(&ddir, &d.name));
            }
        }
        for d in to.iter().filter(|d| !d.info.is_dir) {
            let concerns = self.options.matches_pattern(&d.name) && !self.options.excludes_file(&d.name);
            if concerns && find(&from, &d.name, false).is_none() {
                self.extra_file(me, io, &ddir, d);
            }
        }
        for e in files {
            self.file(me, io, &sdir, &ddir, e, find(&to, &e.name, false).map(|t| &t.info));
        }
        if self.options.subdirs {
            for s in from.iter().filter(|s| s.info.is_dir) {
                let child = if rel.is_empty() { s.name.clone() } else { winpath::join(rel, &s.name) };
                if self.options.excludes_dir(&s.name) {
                    self.dirs.total += 1;
                    self.dirs.skipped += 1;
                    if self.options.verbose {
                        self.list_dir(me, io, "       named", -1, &winpath::join(&self.source.clone(), &child));
                    }
                    continue;
                }
                self.dir(me, io, &child);
            }
        }
        if self.options.move_dirs && !self.options.list {
            let _ = me.host.remove_dir(&sdir);
        }
    }

    fn file<H: Host>(
        &mut self,
        me: &mut Interpreter<H>,
        io: &Io,
        sdir: &str,
        ddir: &str,
        e: &DirEntry,
        target: Option<&FileInfo>,
    ) {
        let o = &self.options;
        self.files.total += 1;
        self.bytes.total += e.info.size;
        let class = Class::of(&e.info, target, o.fat_times);
        let skip = match class {
            _ if o.excludes_file(&e.name) => Some("         named"),
            Class::Same if !o.include_same => Some(class.skipped()),
            Class::New if o.exclude_lonely => Some(class.skipped()),
            Class::Newer if o.exclude_newer => Some(class.skipped()),
            Class::Older if o.exclude_older => Some(class.skipped()),
            Class::Changed if o.exclude_changed => Some(class.skipped()),
            _ => None,
        };
        if let Some(why) = skip {
            self.files.skipped += 1;
            self.bytes.skipped += e.info.size;
            if o.verbose {
                self.list_file(me, io, why, sdir, e, "");
            }
            return;
        }
        let from = winpath::join(sdir, &e.name);
        let copied = o.list || {
            ensure_dir(me, ddir);
            me.host.copy_file(&from, &winpath::join(ddir, &e.name)).is_ok()
        };
        // The progress overwrites the start of the line on a console.
        let end = if copied && !o.list && !o.no_progress { "\r100%  " } else { "" };
        self.list_file(me, io, class.copied(), sdir, e, end);
        if !copied {
            self.files.failed += 1;
            self.bytes.failed += e.info.size;
            let now = stamp(&me.host.now());
            self.log.line(me, io, &format!("{now} ERROR 5 (0x00000005) Copying File {from}"));
            self.log.line(me, io, "Access is denied.");
            self.log.line(me, io, "");
            return;
        }
        if self.options.move_files && !self.options.list {
            let _ = me.host.remove_file(&from);
        }
        self.files.copied += 1;
        self.bytes.copied += e.info.size;
    }

    fn header<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, runs: bool, complete: bool) {
        // A folder that is not known has a dash, as both have when the job does not run.
        let rule = "-".repeat(79);
        let mark = |path: &str| if runs && !path.is_empty() { ':' } else { '-' };
        let folder = |path: &str| if path.is_empty() { String::new() } else { format!("{path}\\") };
        let o = &self.options;
        let mut lines = vec![
            String::new(),
            rule.clone(),
            "   ROBOCOPY     ::     Robust File Copy for Windows                              ".into(),
            rule,
            String::new(),
            format!("  Started : {}", long_time(&me.host.now())),
            format!("   Source {} {}", mark(&self.source), folder(&self.source)),
            format!("     Dest {} {}", mark(&self.destination), folder(&self.destination)),
            String::new(),
        ];
        let mut list = |label: &str, items: &[String]| {
            for (n, item) in items.iter().enumerate() {
                lines.push(if n == 0 { format!("{label} : {item}") } else { format!("\t    {item}") });
            }
            lines.push("\t    ".into());
        };
        if complete {
            list("    Files", &o.patterns);
            if !o.exclude_files.is_empty() {
                list("Exc Files", &o.exclude_files);
            }
            if !o.exclude_dirs.is_empty() {
                list(" Exc Dirs", &o.exclude_dirs);
            }
        } else {
            lines.push("    Files : ".into());
        }
        if self.source.is_empty() {
            // Without any folder the usage follows at once.
            lines.truncate(6);
            return lines.iter().for_each(|line| self.log.line(me, io, line));
        }
        lines.extend([format!("  Options : {} ", o.describe()), String::new(), "-".repeat(78)]);
        for line in lines {
            self.log.line(me, io, &line);
        }
    }

    fn summary<H: Host>(&mut self, me: &mut Interpreter<H>, io: &Io, started: &LocalTime) {
        let ended = me.host.now();
        let time = elapsed(started, &ended);
        let all_bytes = self.options.all_bytes;
        let bytes = |n: u64| if all_bytes { n.to_string() } else { sum_size(n) };
        let copying = if self.bytes.copied > 0 { time } else { 0 };
        let mut lines = vec![String::new(), "-".repeat(78), String::new()];
        lines.extend(table(&[
            ("", ["Total", "Copied", "Skipped", "Mismatch", "FAILED", "Extras"].map(String::from)),
            ("Dirs :", self.dirs.columns(|n| n.to_string())),
            ("Files :", self.files.columns(|n| n.to_string())),
            ("Bytes :", self.bytes.columns(bytes)),
            ("Times :", [duration(time), duration(copying), String::new(), String::new(), duration(0), duration(0)]),
        ]));
        // A copy too quick to measure has no speed; the progress alone takes long enough.
        if self.bytes.copied > 0 && !self.options.list && (time > 0 || !self.options.no_progress) {
            let per_second = self.bytes.copied as f64 * 100.0 / time.max(1) as f64;
            let per_minute = per_second * 60.0 / MIB as f64;
            let whole =
                format!("{}{}", grouped(per_minute as u64), &format!("{:.3}", per_minute.fract().min(0.999))[1..]);
            lines.extend([
                String::new(),
                String::new(),
                format!("   Speed :{:>20} Bytes/sec.", grouped(per_second as u64)),
                format!("   Speed :{whole:>20} MegaBytes/min."),
            ]);
        }
        lines.extend([format!("   Ended : {}", long_time(&ended)), String::new()]);
        for line in lines {
            self.log.line(me, io, &line);
        }
    }

    fn code(&self) -> i32 {
        let extras = self.files.extras + self.dirs.extras > 0;
        i32::from(self.files.copied > 0) | i32::from(extras) << 1 | i32::from(self.files.failed > 0) << 3
    }
}

pub(super) fn robocopy<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let args = split_program_args(rest);
    let mut command = Command::parse(&args);
    let mut log = Log { file: None, unicode: false, console: true };
    if let Some(to) = &command.options.log {
        let path = me.abs(&to.path);
        let fresh = !to.append || me.host.metadata(&path).is_none();
        me.outln(io, "");
        match me.host.create_file(&path, to.append) {
            Ok(mut file) => {
                if to.unicode && fresh {
                    let _ = file.write_all(&[0xff, 0xfe]);
                }
                me.outln(io, &format!(" Log File : {path}"));
                log = Log { file: Some(file), unicode: to.unicode, console: command.options.tee };
            }
            Err(_) => {
                let now = stamp(&me.host.now());
                me.outln(io, &format!("{now} ERROR 3 (0x00000003) Opening Log File {path}"));
                me.outln(io, "The system cannot find the path specified.");
                let index = args.iter().position(|a| a.ends_with(&to.path)).unwrap_or(0);
                command.error = Some(invalid_parameter(index, &args[index]));
                command.options.patterns.clear();
            }
        }
    }
    let folder = |path: &Option<String>| path.as_ref().map(|p| me.abs(p)).unwrap_or_default();
    let (source, destination) = (folder(&command.source), folder(&command.destination));
    let (error, options) = (command.error, command.options);
    let (complete, quit) = (!options.patterns.is_empty(), options.quit);
    let started = me.host.now();
    let mut job = Job {
        options,
        source,
        destination,
        log,
        dirs: Tally::default(),
        files: Tally::default(),
        bytes: Tally::default(),
    };
    if !job.options.no_job_header {
        // Only a wrong switch keeps robocopy from settling on the folders.
        let runs = error.is_none() || complete && job.destination.is_empty();
        job.header(me, io, runs && !quit, complete);
    }
    let nothing_named = job.source.is_empty();
    if !nothing_named {
        job.log.line(me, io, "");
    }
    if let Some(error) = error {
        if !nothing_named {
            job.log.line(me, io, &error);
        }
        for line in USAGE.lines().skip(usize::from(nothing_named)) {
            job.log.line(me, io, line);
        }
        return done(me, 16);
    }
    if quit {
        job.log.line(me, io, " Quitting : /QUIT Specified on Command Line.");
        return done(me, 0);
    }
    let refused = match me.host.metadata(&job.source) {
        Some(m) if m.is_dir => None,
        Some(_) => Some(("267 (0x0000010B)", "The directory name is invalid.")),
        None => Some(("2 (0x00000002)", "The system cannot find the file specified.")),
    };
    if let Some((error, text)) = refused {
        let now = stamp(&me.host.now());
        job.log.line(me, io, &format!("{now} ERROR {error} Accessing Source Directory {}\\", job.source));
        job.log.line(me, io, text);
        return done(me, 16);
    }
    job.dir(me, io, "");
    if !job.options.no_job_summary {
        job.summary(me, io, &started);
    }
    done(me, job.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(text: &str) -> Command {
        Command::parse(&split_program_args(text))
    }

    #[test]
    fn exclusion_lists_run_until_the_next_switch() {
        let c = command("a b *.txt /XF x.txt y.txt /S /XD tmp");
        assert_eq!((c.source.as_deref(), c.destination.as_deref()), (Some("a"), Some("b")));
        assert_eq!(c.options.patterns, ["*.txt"]);
        assert_eq!(c.options.exclude_files, ["x.txt", "y.txt"]);
        assert_eq!(c.options.exclude_dirs, ["tmp"]);
        assert!(c.options.subdirs);
    }

    #[test]
    fn wrong_command_lines_name_the_parameter() {
        assert_eq!(command("a").error.unwrap(), "ERROR : No Destination Directory Specified.");
        assert_eq!(command("a b /BOGUS").error.unwrap(), "ERROR : Invalid Parameter #3 : \"/BOGUS\"");
        assert!(command("a b /R:x").error.is_none());
    }

    #[test]
    fn the_header_shows_the_options_in_robocopys_order() {
        let shown = |text: &str| command(text).options.describe();
        assert_eq!(shown("a b"), "*.* /DCOPY:DA /COPY:DAT /R:1000000 /W:30");
        assert_eq!(shown("a b /r:2 /w:5 /mir /l /v"), "*.* /V /L /S /E /DCOPY:DA /COPY:DAT /PURGE /MIR /R:2 /W:5");
        assert_eq!(shown("a b *.txt /np /s"), "/S /DCOPY:DA /COPY:DAT /NP /R:1000000 /W:30");
        assert_eq!(shown("a b /e /copyall"), "*.* /S /E /COPYALL /R:1000000 /W:30");
        assert_eq!(shown("a b /e /mt:4 /z"), "*.* /S /E /DCOPY:DA /COPY:DAT /Z /MT:4 /R:1000000 /W:30");
        assert_eq!(
            shown("a b /zb /r:3 /w:4 /eta /fp /ns /nc /ts /x /v /bytes /xx /xl /xj /fft /dst /njs /l"),
            "*.* /FFT /DST /V /X /TS /FP /BYTES /NS /NC /NJS /L /DCOPY:DA /COPY:DAT /ZB /ETA /XL /XX /XJ /R:3 /W:4"
        );
    }

    #[test]
    fn lines_keep_robocopys_columns() {
        let o = Options::default();
        assert_eq!(o.dir_line("  New Dir", 2, "C:\\src"), "\t  New Dir          2\tC:\\src\\");
        assert_eq!(o.dir_line("", 0, "C:\\src"), "\t                   0\tC:\\src\\");
        assert_eq!(o.dir_line("*EXTRA Dir", -1, "C:\\x"), "\t*EXTRA Dir        -1\tC:\\x\\");
        let info = FileInfo { size: 1_500_000, ..FileInfo::default() };
        assert_eq!(o.file_line("    New File", &info, "a.bin"), "\t    New File  \t\t   1.4 m\ta.bin");
        let bare = Options { no_sizes: true, no_classes: true, ..Options::default() };
        assert_eq!(bare.file_line("    New File", &info, "a.bin"), "\t  \t\t\ta.bin");
        let bare = Options { no_sizes: true, ..Options::default() };
        assert_eq!(bare.dir_line("  New Dir", 2, "C:\\src"), "\t  New Dir   \tC:\\src\\");
    }

    #[test]
    fn sizes_have_units_from_a_mebibyte_on() {
        assert_eq!((file_size(1_048_575), file_size(1_048_576)), ("1048575".into(), "1.0 m".into()));
        assert_eq!((file_size(123_456_789), file_size(2_147_483_648)), ("117.7 m".into(), "2.0 g".into()));
        assert_eq!((sum_size(1023), sum_size(2000)), ("1023".into(), "1.9 k".into()));
        assert_eq!((sum_size(1_048_575), sum_size(500_000)), ("1023.9 k".into(), "488.2 k".into()));
        assert_eq!((sum_size(1_500_000), sum_size(2_285_000_000)), ("1.43 m".into(), "2.128 g".into()));
    }

    #[test]
    fn a_long_sum_widens_its_column() {
        let cells = |first: &str| [first, "1", "0", "0", "0", "0"].map(String::from);
        let rows = table(&[("", cells("Total")), ("Bytes :", cells("2285125394"))]);
        assert_eq!(rows[1], "   Bytes : 2285125394         1         0         0         0         0");
        assert_eq!(rows[0], "                Total         1         0         0         0         0");
        assert_eq!(
            table(&[("Dirs :", cells("1"))])[0],
            "    Dirs :         1         1         0         0         0         0"
        );
    }

    #[test]
    fn times_are_long_in_the_header_and_short_in_the_list() {
        let t =
            LocalTime { year: 2026, month: 12, day: 23, hour: 20, minute: 42, second: 4, centisecond: 0, weekday: 3 };
        assert_eq!(long_time(&t), "Wednesday, December 23, 2026 8:42:04 PM");
        assert_eq!(long_time(&LocalTime { hour: 0, ..t }), "Wednesday, December 23, 2026 12:42:04 AM");
        assert_eq!(stamp(&t), "2026/12/23 20:42:04");
        assert_eq!(duration(elapsed(&t, &LocalTime { hour: 21, second: 9, ..t })), "1:00:05");
    }
}
