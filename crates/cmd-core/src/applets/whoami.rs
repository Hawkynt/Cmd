//! `WHOAMI [/USER] [/GROUPS] [/PRIV] | /ALL | /LOGONID | /UPN | /FQDN` (cmd only), in the layouts
//! recorded from Windows' `whoami.exe` (spec §7); the SIDs of a Unix identity are in [`crate::sid`].

use super::done;
use crate::argv::split_program_args;
use crate::host::{Host, Identity};
use crate::interp::{Flow, Interpreter, Io};
use crate::sid;

const ENABLED: &str = "Mandatory group, Enabled by default, Enabled group";

/// The privileges of an elevated administrator, in whoami.exe's order.
const ADMINISTRATOR_PRIVILEGES: [(&str, &str); 24] = [
    ("SeIncreaseQuotaPrivilege", "Adjust memory quotas for a process"),
    ("SeSecurityPrivilege", "Manage auditing and security log"),
    ("SeTakeOwnershipPrivilege", "Take ownership of files or other objects"),
    ("SeLoadDriverPrivilege", "Load and unload device drivers"),
    ("SeSystemProfilePrivilege", "Profile system performance"),
    ("SeSystemtimePrivilege", "Change the system time"),
    ("SeProfileSingleProcessPrivilege", "Profile single process"),
    ("SeIncreaseBasePriorityPrivilege", "Increase scheduling priority"),
    ("SeCreatePagefilePrivilege", "Create a pagefile"),
    ("SeBackupPrivilege", "Back up files and directories"),
    ("SeRestorePrivilege", "Restore files and directories"),
    ("SeShutdownPrivilege", "Shut down the system"),
    ("SeDebugPrivilege", "Debug programs"),
    ("SeSystemEnvironmentPrivilege", "Modify firmware environment values"),
    ("SeChangeNotifyPrivilege", "Bypass traverse checking"),
    ("SeRemoteShutdownPrivilege", "Force shutdown from a remote system"),
    ("SeUndockPrivilege", "Remove computer from docking station"),
    ("SeManageVolumePrivilege", "Perform volume maintenance tasks"),
    ("SeImpersonatePrivilege", "Impersonate a client after authentication"),
    ("SeCreateGlobalPrivilege", "Create global objects"),
    ("SeIncreaseWorkingSetPrivilege", "Increase a process working set"),
    ("SeTimeZonePrivilege", "Change the time zone"),
    ("SeCreateSymbolicLinkPrivilege", "Create symbolic links"),
    ("SeDelegateSessionUserImpersonatePrivilege", "Obtain an impersonation token for another user in the same session"),
];

/// What a user without administrator rights has.
const USER_PRIVILEGES: [(&str, &str); 1] = [("SeChangeNotifyPrivilege", "Bypass traverse checking")];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Format {
    #[default]
    Table,
    List,
    Csv,
}

/// One part of the answer: its title, columns and rows.
struct Block {
    title: &'static str,
    columns: Vec<&'static str>,
    rows: Vec<Vec<String>>,
}

impl Block {
    fn user(name: &str, who: &Identity) -> Self {
        let rows = vec![vec![name.to_string(), sid::of_user(who.uid)]];
        Self { title: "USER INFORMATION", columns: vec!["User Name", "SID"], rows }
    }

    fn groups(who: &Identity) -> Self {
        let row = |name: &str, kind: &str, sid: &str, attributes: &str| {
            [name, kind, sid, attributes].map(str::to_string).to_vec()
        };
        let mut rows = vec![row("Everyone", "Well-known group", "S-1-1-0", ENABLED)];
        if who.elevated() {
            let owner = format!("{ENABLED}, Group owner");
            rows.push(row("BUILTIN\\Administrators", "Alias", "S-1-5-32-544", &owner));
        }
        rows.push(row("BUILTIN\\Users", "Alias", "S-1-5-32-545", ENABLED));
        rows.push(row("NT AUTHORITY\\Authenticated Users", "Well-known group", "S-1-5-11", ENABLED));
        for (gid, name) in &who.groups {
            rows.push(row(&format!("Unix Group\\{name}"), "Group", &sid::of_group(*gid), ENABLED));
        }
        let (level, sid) = if who.elevated() { ("High", sid::HIGH_LEVEL) } else { ("Medium", sid::MEDIUM_LEVEL) };
        rows.push(row(&format!("Mandatory Label\\{level} Mandatory Level"), "Label", sid, ""));
        Self { title: "GROUP INFORMATION", columns: vec!["Group Name", "Type", "SID", "Attributes"], rows }
    }

    fn privileges(who: &Identity) -> Self {
        let list: &[_] = if who.elevated() { &ADMINISTRATOR_PRIVILEGES } else { &USER_PRIVILEGES };
        let rows = list.iter().map(|(name, text)| [*name, *text, "Enabled"].map(str::to_string).to_vec()).collect();
        Self { title: "PRIVILEGES INFORMATION", columns: vec!["Privilege Name", "Description", "State"], rows }
    }

    fn lines(&self, format: Format, no_header: bool) -> Vec<String> {
        let csv = |cells: Vec<&str>| cells.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
        let cells = |row: &Vec<String>| csv(row.iter().map(String::as_str).collect());
        let mut lines = Vec::new();
        if format == Format::Csv {
            if !no_header {
                lines.push(csv(self.columns.clone()));
            }
            lines.extend(self.rows.iter().map(cells));
            return lines;
        }
        if !no_header {
            lines.extend([String::new(), self.title.into(), "-".repeat(self.title.len()), String::new()]);
        }
        if format == Format::List {
            let width = self.columns.iter().map(|c| c.len()).max().unwrap_or(0) + 1;
            for (n, row) in self.rows.iter().enumerate() {
                if n > 0 {
                    lines.push(String::new());
                }
                let item = |(column, cell): (&&str, &String)| format!("{:<width$} {cell}", format!("{column}:"));
                lines.extend(self.columns.iter().zip(row).map(item));
            }
            return lines;
        }
        let width = |n: usize| {
            let cells = self.rows.iter().map(|r| r[n].chars().count());
            cells.chain([self.columns[n].len()]).max().unwrap_or(0)
        };
        let widths: Vec<usize> = (0..self.columns.len()).map(width).collect();
        let line = |cells: Vec<&str>| {
            cells.iter().zip(&widths).map(|(cell, w)| format!("{cell:<w$}")).collect::<Vec<_>>().join(" ")
        };
        if !no_header {
            lines.push(line(self.columns.clone()));
            lines.push(widths.iter().map(|w| "=".repeat(*w)).collect::<Vec<_>>().join(" "));
        }
        lines.extend(self.rows.iter().map(|r| line(r.iter().map(String::as_str).collect())));
        lines
    }
}

/// The switches that were given, each at most once.
#[derive(Debug, Default)]
struct Options {
    given: Vec<String>,
    format: Option<Format>,
}

impl Options {
    fn has(&self, name: &str) -> bool {
        self.given.iter().any(|g| g == name)
    }

    fn parse(args: Vec<String>) -> Result<Self, String> {
        const SWITCHES: [&str; 10] = ["user", "groups", "priv", "all", "logonid", "upn", "fqdn", "claims", "nh", "fo"];
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let name = arg.strip_prefix(['/', '-']).unwrap_or("").to_ascii_lowercase();
            if !SWITCHES.contains(&name.as_str()) {
                return Err(format!("Invalid argument/option - '{arg}'."));
            }
            if options.has(&name) {
                return Err(format!("Invalid syntax. '/{name}' option is not allowed more than '1' time(s)."));
            }
            if name == "fo" {
                let value = args.next().ok_or("Invalid syntax. Value expected for '/fo'.")?;
                options.format = Some(match value.to_ascii_lowercase().as_str() {
                    "table" => Format::Table,
                    "list" => Format::List,
                    "csv" => Format::Csv,
                    _ => return Err(format!("Invalid syntax. '{value}' value is not allowed for '/fo' option.")),
                });
            }
            options.given.push(name);
        }
        options.check()?;
        Ok(options)
    }

    fn check(&self) -> Result<(), String> {
        let count = |names: &[&str]| names.iter().filter(|n| self.has(n)).count();
        let parts = count(&["user", "groups", "priv", "claims"]);
        let alone = count(&["logonid", "upn", "fqdn"]);
        let invalid = alone > 0 && self.given.len() > 1
            || self.has("all") && parts > 0
            || self.format.is_some() && parts == 0 && !self.has("all");
        if invalid {
            // The blank before the line's end is whoami.exe's.
            return Err("Invalid syntax. ".into());
        }
        if self.has("nh") && self.format == Some(Format::List) {
            return Err("/NH switch cannot be used with the LIST format.".into());
        }
        Ok(())
    }
}

/// `computer\user`, in lower case.
fn account<H: Host>(me: &Interpreter<H>, who: Option<&Identity>) -> String {
    let computer = me
        .env
        .get("COMPUTERNAME")
        .map(str::to_string)
        .or_else(|| me.host.network().map(|n| n.host_name))
        .unwrap_or_default();
    let user = who.map_or_else(|| me.env.get("USERNAME").unwrap_or("").to_string(), |w| w.user.clone());
    format!("{}\\{}", computer.to_lowercase(), user.to_lowercase())
}

pub fn whoami<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let options = match Options::parse(split_program_args(rest)) {
        Ok(options) => options,
        Err(error) => {
            me.errln(io, &format!("ERROR: {error}"));
            me.errln(io, "Type \"WHOAMI /?\" for usage.");
            return done(me, 1);
        }
    };
    // A Unix account is never in a domain.
    for (name, lines) in [
        (
            "upn",
            [
                "ERROR: Unable to get User Principal Name (UPN) as the current logged-on user",
                "       is not a domain user.",
            ],
        ),
        (
            "fqdn",
            [
                "ERROR: Unable to get Fully Qualified Distinguished Name (FQDN) as the current",
                "       logged-on user is not a domain user.",
            ],
        ),
    ] {
        if options.has(name) {
            lines.iter().for_each(|line| me.errln(io, line));
            return done(me, 1);
        }
    }
    let who = me.host.identity();
    let name = account(me, who.as_ref());
    if options.given.is_empty() {
        me.outln(io, &name);
        return done(me, 0);
    }
    let Some(who) = who else {
        me.errln(io, "ERROR: The request is not supported.");
        return done(me, 1);
    };
    if options.has("logonid") {
        me.outln(io, &sid::of_logon(who.session));
        return done(me, 0);
    }
    let all = options.has("all");
    let mut blocks = Vec::new();
    if all || options.has("user") {
        blocks.push(Block::user(&name, &who));
    }
    if all || options.has("groups") {
        blocks.push(Block::groups(&who));
    }
    if all || options.has("priv") {
        blocks.push(Block::privileges(&who));
    }
    for (n, block) in blocks.iter().enumerate() {
        if n > 0 {
            me.outln(io, "");
        }
        for line in block.lines(options.format.unwrap_or_default(), options.has("nh")) {
            me.outln(io, &line);
        }
    }
    if all {
        me.outln(io, "");
    }
    done(me, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alice() -> Identity {
        Identity { uid: 1000, user: "alice".into(), groups: vec![(100, "users".into())], session: 7 }
    }

    fn root() -> Identity {
        Identity { user: "root".into(), groups: vec![(0, "root".into())], ..Identity::default() }
    }

    fn error(line: &str) -> String {
        Options::parse(split_program_args(line)).unwrap_err()
    }

    #[test]
    fn a_table_pads_every_column() {
        assert_eq!(
            Block::user("box\\alice2", &alice()).lines(Format::Table, false),
            [
                "",
                "USER INFORMATION",
                "----------------",
                "",
                "User Name  SID          ",
                "========== =============",
                "box\\alice2 S-1-22-1-1000",
            ]
        );
    }

    #[test]
    fn lists_align_their_labels_and_csv_quotes_everything() {
        let block = Block::privileges(&alice());
        assert_eq!(
            block.lines(Format::List, false)[4..],
            [
                "Privilege Name: SeChangeNotifyPrivilege",
                "Description:    Bypass traverse checking",
                "State:          Enabled",
            ]
        );
        assert_eq!(block.lines(Format::Csv, false)[0], "\"Privilege Name\",\"Description\",\"State\"");
        let user = Block::user("box\\alice", &alice());
        assert_eq!(user.lines(Format::Csv, true), ["\"box\\alice\",\"S-1-22-1-1000\""]);
    }

    #[test]
    fn the_mandatory_level_tells_an_elevated_user() {
        let has = |who: &Identity, sid: &str| Block::groups(who).rows.iter().any(|r| r[2] == sid);
        assert!(has(&root(), "S-1-16-12288") && has(&root(), "S-1-5-32-544"));
        assert!(has(&alice(), "S-1-16-8192") && has(&alice(), "S-1-22-2-100"));
        assert!(!has(&alice(), "S-1-16-12288") && !has(&alice(), "S-1-5-32-544"));
        assert_eq!((Block::privileges(&root()).rows.len(), Block::privileges(&alice()).rows.len()), (24, 1));
    }

    #[test]
    fn switches_that_do_not_go_together_are_refused() {
        for line in ["/all /user", "/logonid /user", "/upn /fo csv", "/fo csv"] {
            assert_eq!(error(line), "Invalid syntax. ", "{line}");
        }
        assert_eq!(error("/user /user"), "Invalid syntax. '/user' option is not allowed more than '1' time(s).");
        assert_eq!(error("/user /fo xml"), "Invalid syntax. 'xml' value is not allowed for '/fo' option.");
        assert_eq!(error("/user /fo"), "Invalid syntax. Value expected for '/fo'.");
        assert_eq!(error("/user /fo list /nh"), "/NH switch cannot be used with the LIST format.");
        assert_eq!(error("bogus"), "Invalid argument/option - 'bogus'.");
    }
}
