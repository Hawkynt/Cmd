//! `ROBOCOPY source destination [file …] [options]`: copies what is new or changed and reports
//! the result as robocopy's exit-code bit mask (1 copied, 2 extras, 8 failures, 16 fatal).

use super::done;
use super::xcopy::ensure_dir;
use crate::argv::split_program_args;
use crate::builtins::grouped;
use crate::host::{DirEntry, Host};
use crate::interp::{Flow, Interpreter, Io};
use crate::winpath;

#[derive(Default)]
struct Options {
    patterns: Vec<String>,
    exclude_files: Vec<String>,
    exclude_dirs: Vec<String>,
    subdirs: bool,
    empty_dirs: bool,
    purge: bool,
    move_files: bool,
    move_dirs: bool,
    list: bool,
    no_job_header: bool,
    no_job_summary: bool,
    no_file_list: bool,
    no_dir_list: bool,
}

#[derive(Default)]
struct Stats {
    dirs: [u64; 6],
    files: [u64; 6],
    bytes: [u64; 6],
}

// Columns of the summary.
const TOTAL: usize = 0;
const COPIED: usize = 1;
const SKIPPED: usize = 2;
const FAILED: usize = 4;
const EXTRAS: usize = 5;

fn parse(args: &[String]) -> Result<(String, String, Options), String> {
    let mut o = Options::default();
    let mut positional = Vec::new();
    let mut list: Option<&str> = None;
    for (n, a) in args.iter().enumerate() {
        let Some(switch) = a.strip_prefix('/') else {
            match list {
                Some("XF") => o.exclude_files.push(a.clone()),
                Some("XD") => o.exclude_dirs.push(a.clone()),
                _ => positional.push(a.clone()),
            }
            continue;
        };
        list = None;
        let upper = switch.to_ascii_uppercase();
        let name = upper.split(':').next().unwrap_or("");
        match name {
            "S" => o.subdirs = true,
            "E" => {
                o.subdirs = true;
                o.empty_dirs = true
            }
            "MIR" => {
                o.subdirs = true;
                o.empty_dirs = true;
                o.purge = true
            }
            "PURGE" => o.purge = true,
            "MOV" => o.move_files = true,
            "MOVE" => {
                o.move_files = true;
                o.move_dirs = true
            }
            "L" => o.list = true,
            "NJH" => o.no_job_header = true,
            "NJS" => o.no_job_summary = true,
            "NFL" => o.no_file_list = true,
            "NDL" => o.no_dir_list = true,
            "XF" => list = Some("XF"),
            "XD" => list = Some("XD"),
            // Retries, threads, restartable and backup modes, logging and copy flags change nothing
            // in what ends up at the destination here.
            "R" | "W" | "MT" | "Z" | "B" | "ZB" | "J" | "NP" | "NS" | "NC" | "FP" | "TEE" | "LOG" | "LOG+"
            | "UNILOG" | "UNILOG+" | "COPY" | "DCOPY" | "COPYALL" | "SEC" | "BYTES" | "ETA" | "V" | "X" | "XX"
            | "NDCOPY" => {}
            _ => return Err(format!("ERROR : Invalid Parameter #{} : \"{a}\"", n + 1)),
        }
    }
    let mut positional = positional.into_iter();
    let (Some(src), Some(dst)) = (positional.next(), positional.next()) else {
        return Err("ERROR : No Destination Directory Specified.".into());
    };
    o.patterns = positional.collect();
    if o.patterns.is_empty() {
        o.patterns.push("*.*".into());
    }
    Ok((src, dst, o))
}

fn sorted<H: Host>(me: &Interpreter<H>, dir: &str) -> Vec<DirEntry> {
    let mut entries = me.host.read_dir(dir).unwrap_or_default();
    entries.sort_by_key(|e| e.name.to_lowercase());
    entries
}

fn remove_tree<H: Host>(me: &mut Interpreter<H>, dir: &str) {
    for e in sorted(me, dir) {
        let path = winpath::join(dir, &e.name);
        if e.info.is_dir {
            remove_tree(me, &path);
        } else {
            let _ = me.host.remove_file(&path);
        }
    }
    let _ = me.host.remove_dir(dir);
}

struct Job<'a> {
    o: &'a Options,
    src: String,
    dst: String,
    stats: Stats,
}

impl Options {
    fn wanted_file(&self, name: &str) -> bool {
        self.patterns.iter().any(|p| winpath::wildcard_match(p, name))
            && !self.exclude_files.iter().any(|p| winpath::wildcard_match(p, name))
    }

    fn wanted_dir(&self, name: &str) -> bool {
        !self.exclude_dirs.iter().any(|p| winpath::wildcard_match(p, name))
    }
}

impl Job<'_> {
    fn dir<H: Host>(&mut self, me: &mut Interpreter<H>, rel: &str, io: &Io) {
        let o = self.o;
        let sdir = if rel.is_empty() { self.src.clone() } else { winpath::join(&self.src, rel) };
        let ddir = if rel.is_empty() { self.dst.clone() } else { winpath::join(&self.dst, rel) };
        let from = sorted(me, &sdir);
        let to = sorted(me, &ddir);
        let exists = me.host.metadata(&ddir).is_some();
        self.stats.dirs[TOTAL] += 1;
        if exists {
            self.stats.dirs[SKIPPED] += 1;
        } else {
            self.stats.dirs[COPIED] += 1;
        }
        // The destination itself, and with /E every directory, exist even when nothing is copied.
        if !o.list && (rel.is_empty() || o.empty_dirs) {
            ensure_dir(me, &ddir);
        }
        let wanted: Vec<&DirEntry> = from.iter().filter(|e| !e.info.is_dir && o.wanted_file(&e.name)).collect();
        if !o.no_dir_list {
            let label = if exists { "" } else { "New Dir" };
            me.outln(io, &format!("\t{label:>10}{:>10}\t{sdir}\\", wanted.len()));
        }
        let find = |list: &[DirEntry], name: &str, dir: bool| -> Option<DirEntry> {
            list.iter().find(|e| e.info.is_dir == dir && e.name.eq_ignore_ascii_case(name)).cloned()
        };
        for e in wanted {
            self.stats.files[TOTAL] += 1;
            self.stats.bytes[TOTAL] += e.info.size;
            let class = match find(&to, &e.name, false) {
                None => "New File",
                Some(d) if d.info.size == e.info.size && d.info.modified == e.info.modified => {
                    self.stats.files[SKIPPED] += 1;
                    self.stats.bytes[SKIPPED] += e.info.size;
                    continue;
                }
                Some(d) if e.info.modified > d.info.modified => "Newer",
                Some(d) if e.info.modified < d.info.modified => "Older",
                Some(_) => "Changed",
            };
            if !o.no_file_list {
                me.outln(io, &format!("\t    {class:<10}\t\t{:>10}\t{}", e.info.size, e.name));
            }
            if !o.list {
                ensure_dir(me, &ddir);
                let from = winpath::join(&sdir, &e.name);
                if me.host.copy_file(&from, &winpath::join(&ddir, &e.name)).is_err() {
                    self.stats.files[FAILED] += 1;
                    self.stats.bytes[FAILED] += e.info.size;
                    me.outln(io, &format!("ERROR : copying {from}"));
                    continue;
                }
                if o.move_files {
                    let _ = me.host.remove_file(&from);
                }
            }
            self.stats.files[COPIED] += 1;
            self.stats.bytes[COPIED] += e.info.size;
        }
        for d in to.iter().filter(|d| !d.info.is_dir && o.wanted_file(&d.name)) {
            if find(&from, &d.name, false).is_some() {
                continue;
            }
            self.stats.files[EXTRAS] += 1;
            self.stats.bytes[EXTRAS] += d.info.size;
            if !o.no_file_list {
                me.outln(io, &format!("\t\t*EXTRA File\t\t{:>10}\t{}", d.info.size, d.name));
            }
            if o.purge && !o.list {
                let _ = me.host.remove_file(&winpath::join(&ddir, &d.name));
            }
        }
        if !o.subdirs {
            return;
        }
        for d in to.iter().filter(|d| d.info.is_dir && o.wanted_dir(&d.name)) {
            if find(&from, &d.name, true).is_some() {
                continue;
            }
            self.stats.dirs[EXTRAS] += 1;
            let path = winpath::join(&ddir, &d.name);
            if !o.no_dir_list {
                me.outln(io, &format!("\t*EXTRA Dir        -1\t{path}\\"));
            }
            if o.purge && !o.list {
                remove_tree(me, &path);
            }
        }
        for s in from.iter().filter(|s| s.info.is_dir && o.wanted_dir(&s.name)) {
            let child = if rel.is_empty() { s.name.clone() } else { winpath::join(rel, &s.name) };
            self.dir(me, &child, io);
            if o.move_dirs && !o.list {
                let _ = me.host.remove_dir(&winpath::join(&self.src, &child));
            }
        }
    }
}

pub(super) fn robocopy<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let (src, dst, o) = match parse(&split_program_args(rest)) {
        Ok(parsed) => parsed,
        Err(e) => {
            me.outln(io, "");
            me.outln(io, &e);
            return done(me, 16);
        }
    };
    let src = me.abs(&src);
    let dst = me.abs(&dst);
    let started = format!("{} {}", me.date_string(), me.time_string());
    if !o.no_job_header {
        let rule = "-".repeat(79);
        me.outln(io, "");
        me.outln(io, &rule);
        me.outln(io, "   ROBOCOPY     ::     Robust File Copy for Windows");
        me.outln(io, &rule);
        me.outln(io, "");
        me.outln(io, &format!("  Started : {started}"));
        me.outln(io, &format!("   Source : {src}\\"));
        me.outln(io, &format!("     Dest : {dst}\\"));
        me.outln(io, "");
        me.outln(io, &format!("    Files : {}", o.patterns.join(" ")));
        me.outln(io, "");
        me.outln(io, &rule);
        me.outln(io, "");
    }
    if !me.host.metadata(&src).is_some_and(|m| m.is_dir) {
        me.outln(io, &format!("ERROR 2 (0x00000002) Accessing Source Directory {src}\\"));
        me.outln(io, "The system cannot find the file specified.");
        return done(me, 16);
    }
    let mut job = Job { o: &o, src, dst, stats: Stats::default() };
    job.dir(me, "", io);
    let s = job.stats;
    if !o.no_job_summary {
        let row = |label: &str, v: &[u64; 6]| {
            format!("{label} : {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}", v[0], v[1], v[2], v[3], v[4], v[5])
        };
        me.outln(io, "");
        me.outln(io, &"-".repeat(78));
        me.outln(io, "");
        me.outln(io, "               Total    Copied   Skipped  Mismatch    FAILED    Extras");
        me.outln(io, &row("    Dirs", &s.dirs));
        me.outln(io, &row("   Files", &s.files));
        me.outln(io, &format!("   Bytes : {:>9} {:>9}", grouped(s.bytes[TOTAL]), grouped(s.bytes[COPIED])));
        me.outln(io, &format!("   Ended : {} {}", me.date_string(), me.time_string()));
    }
    let extras = s.files[EXTRAS] + s.dirs[EXTRAS];
    let code = i32::from(s.files[COPIED] > 0) | i32::from(extras > 0) << 1 | i32::from(s.files[FAILED] > 0) << 3;
    done(me, code)
}

#[cfg(test)]
mod tests {
    use super::parse;

    fn args(s: &str) -> Vec<String> {
        s.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn exclusion_lists_run_until_the_next_switch() {
        let (src, dst, o) = parse(&args("a b *.txt /XF x.txt y.txt /S /XD tmp")).unwrap();
        assert_eq!((src.as_str(), dst.as_str()), ("a", "b"));
        assert_eq!(o.patterns, vec!["*.txt"]);
        assert_eq!(o.exclude_files, vec!["x.txt", "y.txt"]);
        assert_eq!(o.exclude_dirs, vec!["tmp"]);
        assert!(o.subdirs);
    }

    #[test]
    fn mirror_implies_empty_directories_and_purge() {
        let (_, _, o) = parse(&args("a b /MIR /R:0 /W:0")).unwrap();
        assert!(o.subdirs && o.empty_dirs && o.purge);
        assert!(parse(&args("a")).is_err());
        assert!(parse(&args("a b /BOGUS")).is_err());
    }
}
