//! `SETX` (cmd only): saves a variable for later sessions, from the command line, a registry value
//! (`/K`) or a word of a text file (`/F`). Texts and ERRORLEVELs recorded from Windows' `setx.exe`
//! (spec §7).

use super::done;
use super::reg::{load, save};
use crate::argv::split_program_args;
use crate::host::Host;
use crate::interp::{Flow, Interpreter, Io, decode};
use crate::registry::{Data, KeyPath, USER_ENVIRONMENT};

/// Where `/M` keeps the machine's variables (the user's: [`USER_ENVIRONMENT`]).
const MACHINE_ENVIRONMENT: &str = "HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";

const SYNTAX: &str = "Invalid syntax.";
const NO_PATH: &str = "The system cannot find the path specified.";

/// Why nothing was saved; `usage` adds the line that names `SETX /?`.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    text: String,
    usage: bool,
}

fn refusal(text: impl Into<String>) -> Refusal {
    Refusal { text: text.into(), usage: false }
}

fn misuse(text: impl Into<String>) -> Refusal {
    Refusal { text: text.into(), usage: true }
}

/// The switches with their values; `words` are the variable's name and value.
#[derive(Debug, Default)]
struct Command {
    words: Vec<String>,
    machine: bool,
    list: bool,
    key: Option<String>,
    file: Option<String>,
    absolute: Option<String>,
    relative: Option<(String, String)>,
    delimiters: String,
    system: Option<String>,
    user: Option<String>,
}

impl Command {
    fn parse(args: Vec<String>) -> Result<Self, Refusal> {
        let mut c = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let name = arg.to_ascii_lowercase();
            let mut value =
                || args.next().ok_or_else(|| misuse(format!("Invalid syntax. Value expected for '{name}'.")));
            match name.as_str() {
                "/m" => c.machine = true,
                "/x" => c.list = true,
                "/k" => c.key = Some(value()?),
                "/f" => c.file = Some(value()?),
                "/a" => c.absolute = Some(value()?),
                "/r" => c.relative = Some((value()?, value()?)),
                "/d" => c.delimiters = value()?,
                "/s" => c.system = Some(value()?),
                "/u" => c.user = Some(value()?),
                "/p" => drop(value()?),
                // Also what looks like a switch and is none.
                _ => c.words.push(arg),
            }
        }
        c.check()?;
        Ok(c)
    }

    fn check(&self) -> Result<(), Refusal> {
        if self.words.len() > 2 {
            return Err(misuse("Invalid syntax. Default option is not allowed more than '2' time(s)."));
        }
        if self.user.is_some() && self.system.is_none() {
            return Err(refusal("Invalid syntax. Username specified without specifying system name."));
        }
        let places = usize::from(self.absolute.is_some()) + usize::from(self.relative.is_some());
        let valid = match (&self.key, &self.file) {
            (Some(_), None) => places == 0 && !self.list && self.words.len() < 2,
            (None, Some(_)) if self.list => places == 0 && self.words.is_empty(),
            (None, Some(_)) => places == 1 && self.words.len() < 2,
            (None, None) => places == 0 && !self.list && self.words.len() == 2,
            _ => false,
        };
        if !valid {
            return Err(misuse(SYNTAX));
        }
        if self.words.is_empty() && !self.list {
            return Err(refusal("The environmental variable name must be specified."));
        }
        Ok(())
    }
}

/// `row,column`, each perhaps negative.
fn coordinates(text: &str) -> Result<(i64, i64), Refusal> {
    let Some((row, column)) = text.split_once(',') else {
        return Err(refusal("Invalid Coordinates Specified."));
    };
    match (row.trim().parse(), column.trim().parse()) {
        (Ok(row), Ok(column)) => Ok((row, column)),
        _ => Err(refusal(format!("Invalid characters used as coordinates \"{text}\"."))),
    }
}

/// The words of a file, line by line: blanks and tabs always part them, `delimiters` too.
#[derive(Debug, PartialEq, Eq)]
struct Table(Vec<Vec<String>>);

impl Table {
    fn read(text: &str, delimiters: &str) -> Self {
        let parts = |c: char| c == ' ' || c == '\t' || delimiters.contains(c);
        Self(text.lines().map(|l| l.split(parts).filter(|w| !w.is_empty()).map(str::to_string).collect()).collect())
    }

    fn word(&self, row: i64, column: i64) -> Option<&str> {
        let row = self.0.get(usize::try_from(row).ok()?)?;
        row.get(usize::try_from(column).ok()?).map(String::as_str)
    }

    /// `/A`: counted from the file's start.
    fn at(&self, place: &str) -> Result<&str, Refusal> {
        let (row, column) = coordinates(place)?;
        if row < 0 || column < 0 {
            return Err(refusal("Absolute coordinates cannot be negative."));
        }
        self.word(row, column).ok_or_else(|| refusal(format!("Coordinates ({row},{column}) do not exist.")))
    }

    /// `/R`: counted from the first word equal to `text`, whatever its case.
    fn from(&self, place: &str, text: &str) -> Result<&str, Refusal> {
        let (row, column) = coordinates(place)?;
        let found = self.0.iter().enumerate().find_map(|(r, words)| {
            words.iter().position(|w| w.eq_ignore_ascii_case(text)).map(|c| (r as i64, c as i64))
        });
        found
            .and_then(|(r, c)| self.word(r + row, c + column))
            .ok_or_else(|| refusal(format!("Coordinates ({row},{column}) do not exist or specified text not found.")))
    }

    /// `/X`: `(row,column word)` for every word, a line for each of the file's.
    fn listing(&self) -> Vec<String> {
        let line = |(r, words): (usize, &Vec<String>)| {
            words.iter().enumerate().map(|(c, w)| format!("({r},{c} {w})")).collect::<String>()
        };
        self.0.iter().enumerate().map(line).collect()
    }
}

/// What a value from the command line or a file is saved as.
fn string_data(value: &str) -> Data {
    if value.contains('%') { Data::ExpandSz(value.into()) } else { Data::Sz(value.into()) }
}

/// The value at `path`, whose last part names it (nothing: the default value).
fn registry_value<H: Host>(me: &Interpreter<H>, path: &str) -> Result<Data, Refusal> {
    let (key, name) = path.rsplit_once('\\').unwrap_or((path, ""));
    let hive = key.split('\\').next().unwrap_or("").to_ascii_uppercase();
    if !["HKLM", "HKEY_LOCAL_MACHINE", "HKCU", "HKEY_CURRENT_USER"].contains(&hive.as_str()) {
        return Err(refusal(
            "Invalid Hive specified. Valid values are HKEY_LOCAL_MACHINE(or HKLM) or HKEY_CURRENT_USER(or HKCU).",
        ));
    }
    let registry = load(me);
    let value = KeyPath::parse(key).and_then(|p| registry.key(&p)?.value(name).cloned());
    match value.ok_or_else(|| refusal(NO_PATH))? {
        Data::Dword(n) => Ok(Data::Sz(n.to_string())),
        Data::MultiSz(list) => Ok(Data::Sz(list.join(";"))),
        data @ (Data::Sz(_) | Data::ExpandSz(_)) => Ok(data),
        _ => Err(refusal("Only REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_MULTI_SZ are supported.")),
    }
}

/// `SETX name value|/K key\value|/F file … [/M]`: the running session keeps its own value.
pub fn setx<H: Host>(me: &mut Interpreter<H>, rest: &str, io: &Io) -> Flow {
    let result = Command::parse(split_program_args(rest)).and_then(|command| run(me, io, &command));
    let Err(refusal) = result else { return done(me, 0) };
    me.errln(io, &format!("ERROR: {}", refusal.text));
    if refusal.usage {
        me.errln(io, "Type \"SETX /?\" for usage.");
    }
    done(me, 1)
}

/// True for the names of this computer: only its registry is within reach.
fn is_local<H: Host>(me: &Interpreter<H>, system: &str) -> bool {
    let name = system.trim_start_matches('\\');
    let own = me.env.get("COMPUTERNAME").is_some_and(|own| own.eq_ignore_ascii_case(name));
    own || name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1"
}

fn run<H: Host>(me: &mut Interpreter<H>, io: &Io, command: &Command) -> Result<(), Refusal> {
    if let Some(system) = &command.system {
        if !is_local(me, system) {
            return Err(refusal("The specified network name is no longer available."));
        }
        if command.user.is_some() {
            me.outln(io, "");
            me.errln(io, "WARNING: User credentials cannot be used for local connections.");
        }
    }
    let table = match &command.file {
        Some(file) => {
            let data = me.host.read_file(&me.abs(file));
            let data = data.map_err(|_| refusal(format!("Cannot open text file \"{file}\".")))?;
            Some(Table::read(&decode(&data), &command.delimiters))
        }
        None => None,
    };
    let data = match &table {
        Some(table) if command.list => {
            me.outln(io, "");
            for line in table.listing() {
                me.outln(io, &line);
            }
            return Ok(());
        }
        Some(table) => {
            let word = match (&command.absolute, &command.relative) {
                (Some(place), _) => table.at(place)?,
                (None, Some((place, text))) => table.from(place, text)?,
                (None, None) => return Err(misuse(SYNTAX)),
            };
            me.outln(io, "");
            me.outln(io, &format!("Extracted value: {word}."));
            me.outln(io, "");
            string_data(word)
        }
        None => match &command.key {
            Some(path) => {
                let data = registry_value(me, path)?;
                me.outln(io, "");
                me.outln(io, &format!("Extracted value: \"{}\".", data.display()));
                data
            }
            None => {
                me.outln(io, "");
                string_data(&command.words[1])
            }
        },
    };
    let path = if command.machine { MACHINE_ENVIRONMENT } else { USER_ENVIRONMENT };
    let mut registry = load(me);
    registry.create_key(&KeyPath::parse(path).expect("a valid key")).0.set_value(&command.words[0], data);
    if !save(me, &registry) {
        return Err(refusal("Access to the registry path is denied."));
    }
    me.outln(io, "SUCCESS: Specified value was saved.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "name value\r\nport 8080\r\n\r\na,b;c=d\ttab  two spaces\r\n  lead port 99\r\n";

    fn error(line: &str) -> String {
        Command::parse(split_program_args(line)).unwrap_err().text
    }

    #[test]
    fn words_are_listed_with_their_places() {
        let lines = Table::read(FILE, "").listing();
        assert_eq!(lines[..3], ["(0,0 name)(0,1 value)", "(1,0 port)(1,1 8080)", ""]);
        assert_eq!(lines[3], "(3,0 a,b;c=d)(3,1 tab)(3,2 two)(3,3 spaces)");
        assert_eq!(Table::read(FILE, ",;").listing()[3], "(3,0 a)(3,1 b)(3,2 c=d)(3,3 tab)(3,4 two)(3,5 spaces)");
    }

    #[test]
    fn a_word_is_found_by_place_or_beside_another() {
        let table = Table::read(FILE, "");
        assert_eq!(table.at("1,1").unwrap(), "8080");
        assert_eq!(table.from("0,1", "PORT").unwrap(), "8080");
        assert_eq!(table.from("-1,1", "port").unwrap(), "value");
        assert_eq!(table.at("2,0").unwrap_err().text, "Coordinates (2,0) do not exist.");
        assert_eq!(table.at("-1,0").unwrap_err().text, "Absolute coordinates cannot be negative.");
        assert_eq!(table.at("x,y").unwrap_err().text, "Invalid characters used as coordinates \"x,y\".");
        assert_eq!(table.at("1").unwrap_err().text, "Invalid Coordinates Specified.");
        assert!(table.from("0,1", "por").unwrap_err().text.ends_with("or specified text not found."));
    }

    #[test]
    fn sources_do_not_mix() {
        for line in ["X 1 /k HKCU\\A\\B", "X /f f.txt", "/f f.txt", "X /f f.txt /x", "X /a 1,1", "X", ""] {
            assert_eq!(error(line), SYNTAX, "{line}");
        }
        assert_eq!(error("X /k"), "Invalid syntax. Value expected for '/k'.");
        assert_eq!(error("A B /z"), "Invalid syntax. Default option is not allowed more than '2' time(s).");
        assert_eq!(error("/k HKCU\\A\\B"), "The environmental variable name must be specified.");
        assert_eq!(error("A 1 /u x"), "Invalid syntax. Username specified without specifying system name.");
    }
}
