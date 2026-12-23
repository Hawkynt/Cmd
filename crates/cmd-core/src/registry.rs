//! The registry `REG` and `SETX` work on (spec §7): hives of keys, each key with its values in
//! the order they were created (as `REG QUERY` lists them) and its subkeys. Names compare without
//! regard to case and keep the case they were created with. It is kept as `.reg` text (*Windows
//! Registry Editor Version 5.00*, the format `regedit` exports), which the host stores.

/// The first line of a `.reg` file.
pub const REG_HEADER: &str = "Windows Registry Editor Version 5.00";
/// The first line of the older ANSI form.
pub const REG_HEADER_ANSI: &str = "REGEDIT4";

/// Where `SETX` keeps the user's variables.
pub const USER_ENVIRONMENT: &str = "HKCU\\Environment";

/// Where file classes live (`HKCR` shows them): `HKLM\SOFTWARE\Classes`.
const CLASSES: [&str; 2] = ["SOFTWARE", "Classes"];

/// The top-level keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    ClassesRoot,
    CurrentUser,
    LocalMachine,
    Users,
    CurrentConfig,
}

impl Hive {
    const ALL: [Hive; 5] = [Hive::ClassesRoot, Hive::CurrentUser, Hive::LocalMachine, Hive::Users, Hive::CurrentConfig];

    /// The full name, as `REG QUERY` prints it.
    pub fn name(self) -> &'static str {
        match self {
            Hive::ClassesRoot => "HKEY_CLASSES_ROOT",
            Hive::CurrentUser => "HKEY_CURRENT_USER",
            Hive::LocalMachine => "HKEY_LOCAL_MACHINE",
            Hive::Users => "HKEY_USERS",
            Hive::CurrentConfig => "HKEY_CURRENT_CONFIG",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Hive::ClassesRoot => "HKCR",
            Hive::CurrentUser => "HKCU",
            Hive::LocalMachine => "HKLM",
            Hive::Users => "HKU",
            Hive::CurrentConfig => "HKCC",
        }
    }

    /// The hive called `name`, short (`HKCU`) or full (`HKEY_CURRENT_USER`), any case.
    pub fn from_name(name: &str) -> Option<Hive> {
        Hive::ALL.into_iter().find(|h| name.eq_ignore_ascii_case(h.short()) || name.eq_ignore_ascii_case(h.name()))
    }
}

/// A key's path: its hive and the names below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPath {
    pub hive: Hive,
    pub names: Vec<String>,
}

impl KeyPath {
    /// `HKCU\Software\X` (also with the full hive name, a trailing `\`, or a leading `\\.\`).
    pub fn parse(text: &str) -> Option<KeyPath> {
        let text = text.strip_prefix("\\\\.\\").unwrap_or(text).trim_end_matches('\\');
        let mut parts = text.split('\\');
        let hive = Hive::from_name(parts.next()?)?;
        let names: Vec<String> = parts.map(str::to_string).collect();
        if names.iter().any(String::is_empty) {
            return None;
        }
        Some(KeyPath { hive, names })
    }

    /// The full path, as `REG QUERY` prints it.
    pub fn display(&self) -> String {
        std::iter::once(self.hive.name()).chain(self.names.iter().map(String::as_str)).collect::<Vec<_>>().join("\\")
    }

    /// The path of a subkey.
    pub fn child(&self, name: &str) -> KeyPath {
        let mut names = self.names.clone();
        names.push(name.to_string());
        KeyPath { hive: self.hive, names }
    }
}

/// A value's data and type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    Sz(String),
    ExpandSz(String),
    MultiSz(Vec<String>),
    Dword(u32),
    Qword(u64),
    Binary(Vec<u8>),
    None(Vec<u8>),
}

impl Data {
    /// The type's name (`REG_SZ`, …).
    pub fn type_name(&self) -> &'static str {
        match self {
            Data::Sz(_) => "REG_SZ",
            Data::ExpandSz(_) => "REG_EXPAND_SZ",
            Data::MultiSz(_) => "REG_MULTI_SZ",
            Data::Dword(_) => "REG_DWORD",
            Data::Qword(_) => "REG_QWORD",
            Data::Binary(_) => "REG_BINARY",
            Data::None(_) => "REG_NONE",
        }
    }

    /// The data as `REG QUERY` shows it: strings as they are, numbers as `0x2a`, bytes as
    /// upper-case hex, the strings of a `REG_MULTI_SZ` joined by `\0`.
    pub fn display(&self) -> String {
        match self {
            Data::Sz(s) | Data::ExpandSz(s) => s.clone(),
            Data::MultiSz(list) => list.join("\\0"),
            Data::Dword(n) => format!("0x{n:x}"),
            Data::Qword(n) => format!("0x{n:x}"),
            Data::Binary(b) | Data::None(b) => b.iter().map(|x| format!("{x:02X}")).collect(),
        }
    }

    /// The data a `REG ADD /t type /d data [/s separator]` gives; `None` when `data` does not suit
    /// the type or the type is unknown.
    pub fn parse(type_name: &str, data: &str, separator: &str) -> Option<Data> {
        Some(match type_name.to_ascii_uppercase().as_str() {
            "REG_SZ" => Data::Sz(data.to_string()),
            "REG_EXPAND_SZ" => Data::ExpandSz(data.to_string()),
            "REG_MULTI_SZ" if data.is_empty() => Data::MultiSz(Vec::new()),
            "REG_MULTI_SZ" => Data::MultiSz(data.split(separator).map(str::to_string).collect()),
            "REG_DWORD" | "REG_DWORD_LITTLE_ENDIAN" => Data::Dword(parse_number(data)? as u32),
            "REG_QWORD" => Data::Qword(parse_number(data)?),
            "REG_BINARY" => Data::Binary(parse_hex(data)?),
            // Kept as an empty string with its end.
            "REG_NONE" if data.is_empty() => Data::None(vec![0, 0]),
            "REG_NONE" => Data::None(parse_hex(data)?),
            _ => return None,
        })
    }
}

/// A decimal or `0x` hexadecimal number; an empty one is 0.
fn parse_number(text: &str) -> Option<u64> {
    let t = text.trim();
    if t.is_empty() {
        return Some(0);
    }
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => t.parse().ok(),
    }
}

/// Bytes from hex digits, two per byte.
fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let t = text.trim();
    if !t.len().is_multiple_of(2) {
        return None;
    }
    (0..t.len()).step_by(2).map(|i| u8::from_str_radix(t.get(i..i + 2)?, 16).ok()).collect()
}

/// A key: its values in creation order (the default value has the empty name) and its subkeys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    pub values: Vec<(String, Data)>,
    pub subkeys: Vec<Key>,
}

impl Key {
    fn named(name: &str) -> Key {
        Key { name: name.to_string(), ..Key::default() }
    }

    fn sub(&self, name: &str) -> Option<&Key> {
        self.subkeys.iter().find(|k| k.name.eq_ignore_ascii_case(name))
    }

    fn sub_mut(&mut self, name: &str) -> Option<&mut Key> {
        self.subkeys.iter_mut().find(|k| k.name.eq_ignore_ascii_case(name))
    }

    /// The value called `name` (`""`: the default value).
    pub fn value(&self, name: &str) -> Option<&Data> {
        self.values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, d)| d)
    }

    /// Sets a value; an existing one keeps its place.
    pub fn set_value(&mut self, name: &str, data: Data) {
        match self.values.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some(slot) => slot.1 = data,
            None => self.values.push((name.to_string(), data)),
        }
    }

    /// Removes a value; false when there was none.
    pub fn remove_value(&mut self, name: &str) -> bool {
        let before = self.values.len();
        self.values.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.values.len() != before
    }
}

/// The whole registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    roots: Vec<(Hive, Key)>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry { roots: Hive::ALL.into_iter().map(|h| (h, Key::named(h.name()))).collect() }
    }
}

impl Registry {
    fn root(&self, hive: Hive) -> &Key {
        &self.roots.iter().find(|(h, _)| *h == hive).expect("every hive").1
    }

    fn root_mut(&mut self, hive: Hive) -> &mut Key {
        &mut self.roots.iter_mut().find(|(h, _)| *h == hive).expect("every hive").1
    }

    /// Where a key really lives: `HKCR` is a view of `HKLM\SOFTWARE\Classes`, where `ASSOC` and
    /// `FTYPE` write as they do on Windows.
    fn stored(path: &KeyPath) -> KeyPath {
        match path.hive {
            Hive::ClassesRoot => KeyPath {
                hive: Hive::LocalMachine,
                names: CLASSES.iter().map(|n| n.to_string()).chain(path.names.iter().cloned()).collect(),
            },
            _ => path.clone(),
        }
    }

    /// The key at `path`.
    pub fn key(&self, path: &KeyPath) -> Option<&Key> {
        let path = Self::stored(path);
        path.names.iter().try_fold(self.root(path.hive), |k, n| k.sub(n))
    }

    /// The key at `path`, for changing it.
    pub fn key_mut(&mut self, path: &KeyPath) -> Option<&mut Key> {
        let path = Self::stored(path);
        path.names.iter().try_fold(self.root_mut(path.hive), |k, n| k.sub_mut(n))
    }

    /// The key at `path`, created with its parents when missing; true in the second field when it
    /// was created.
    pub fn create_key(&mut self, path: &KeyPath) -> (&mut Key, bool) {
        let path = &Self::stored(path);
        let mut created = false;
        let mut key = self.root_mut(path.hive);
        for name in &path.names {
            if key.sub(name).is_none() {
                // Windows lists subkeys by name, whatever the order they were made in.
                let upper = name.to_uppercase();
                let at = key.subkeys.partition_point(|k| k.name.to_uppercase() < upper);
                key.subkeys.insert(at, Key::named(name));
                created = true;
            }
            key = key.sub_mut(name).expect("just made");
        }
        (key, created)
    }

    /// Removes the key at `path` with everything below it; false when there was none. A hive
    /// cannot be removed.
    pub fn remove_key(&mut self, path: &KeyPath) -> bool {
        let path = &Self::stored(path);
        let Some((last, parents)) = path.names.split_last() else { return false };
        let parent = KeyPath { hive: path.hive, names: parents.to_vec() };
        let Some(key) = self.key_mut(&parent) else { return false };
        let before = key.subkeys.len();
        key.subkeys.retain(|k| !k.name.eq_ignore_ascii_case(last));
        key.subkeys.len() != before
    }

    /// The registry as `.reg` text.
    pub fn to_reg(&self) -> String {
        let mut out = format!("{REG_HEADER}\r\n");
        for (hive, root) in &self.roots {
            for key in &root.subkeys {
                write_key(&mut out, &KeyPath { hive: *hive, names: vec![key.name.clone()] }, key);
            }
        }
        out
    }

    /// The key at `path` with everything below it as `.reg` text, as `REG EXPORT` writes it.
    pub fn export(&self, path: &KeyPath) -> Option<String> {
        let mut out = format!("{REG_HEADER}\r\n");
        write_key(&mut out, path, self.key(path)?);
        out.push_str("\r\n");
        Some(out)
    }

    /// Reads `.reg` text; lines it cannot use are passed over.
    pub fn from_reg(text: &str) -> Registry {
        let mut registry = Registry::default();
        registry.merge_reg(text);
        registry
    }

    /// Merges `.reg` text into the registry, deletions included (`[-HKEY…\key]`, `"name"=-`); lines
    /// it cannot use are passed over. The strings of a `REGEDIT4` file are ANSI in its hex lists too.
    pub fn merge_reg(&mut self, text: &str) {
        let ansi = text.lines().find(|l| !l.trim().is_empty()).is_some_and(|l| l.trim() == REG_HEADER_ANSI);
        let mut current: Option<KeyPath> = None;
        let mut pending = String::new();
        for raw in text.lines() {
            let line = raw.trim_end_matches('\r');
            // A hex list may go on over lines ending in `\`.
            if let Some(more) = line.strip_suffix('\\').filter(|_| !line.trim_start().starts_with('[')) {
                pending.push_str(more.trim_start());
                continue;
            }
            let line = std::mem::take(&mut pending) + line.trim_start();
            if let Some(path) = line.strip_prefix('[').and_then(|l| l.trim_end().strip_suffix(']')) {
                if let Some(removed) = path.strip_prefix('-') {
                    current = None;
                    if let Some(p) = KeyPath::parse(removed) {
                        self.remove_key(&p);
                    }
                    continue;
                }
                current = KeyPath::parse(path);
                if let Some(p) = &current {
                    self.create_key(p);
                }
            } else if let (Some(path), Some((name, change))) = (&current, parse_reg_value(&line, ansi)) {
                let key = self.create_key(path).0;
                match change {
                    Some(data) => key.set_value(&name, data),
                    None => {
                        key.remove_value(&name);
                    }
                }
            }
        }
    }
}

fn write_key(out: &mut String, path: &KeyPath, key: &Key) {
    out.push_str(&format!("\r\n[{}]\r\n", path.display()));
    for (name, data) in &key.values {
        let name = if name.is_empty() { "@".to_string() } else { quote_reg(name) };
        out.push_str(&wrap_hex(&format!("{name}={}", reg_data(data)), data));
        out.push_str("\r\n");
    }
    for sub in &key.subkeys {
        write_key(out, &path.child(&sub.name), sub);
    }
}

/// A hex list goes on over lines ending in `\`: one ends once it is longer than 76 characters.
fn wrap_hex(line: &str, data: &Data) -> String {
    if matches!(data, Data::Sz(_) | Data::Dword(_)) {
        return line.to_string();
    }
    // The name may hold commas of its own; the list starts at the last `:`.
    let (head, list) = line.split_at(line.rfind(':').map_or(0, |i| i + 1));
    let (mut out, mut column) = (head.to_string(), head.encode_utf16().count());
    let mut bytes = list.split(',').peekable();
    while let Some(byte) = bytes.next() {
        out.push_str(byte);
        if bytes.peek().is_none() {
            break;
        }
        out.push(',');
        column += byte.len() + 1;
        if column > 76 {
            out.push_str("\\\r\n  ");
            column = 2;
        }
    }
    out
}

fn quote_reg(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn hex_list(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(",")
}

fn utf16z(strings: &[&str]) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::new();
    for s in strings {
        bytes.extend(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    bytes
}

fn reg_data(data: &Data) -> String {
    match data {
        Data::Sz(s) => quote_reg(s),
        Data::Dword(n) => format!("dword:{n:08x}"),
        Data::Binary(b) => format!("hex:{}", hex_list(b)),
        Data::None(b) => format!("hex(0):{}", hex_list(b)),
        Data::ExpandSz(s) => format!("hex(2):{}", hex_list(&utf16z(&[s]))),
        Data::MultiSz(list) => {
            let mut items: Vec<&str> = list.iter().map(String::as_str).collect();
            items.push("");
            format!("hex(7):{}", hex_list(&utf16z(&items)))
        }
        Data::Qword(n) => format!("hex(b):{}", hex_list(&n.to_le_bytes())),
    }
}

/// One `"name"=data` or `@=data` line; `None` as the data deletes the value (`"name"=-`).
fn parse_reg_value(line: &str, ansi: bool) -> Option<(String, Option<Data>)> {
    let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
        (String::new(), rest)
    } else {
        let (name, len) = read_quoted(line)?;
        (name, &line[len..])
    };
    let data = rest.trim_start().strip_prefix('=')?.trim_start();
    if data.trim_end() == "-" {
        return Some((name, None));
    }
    let data = if data.starts_with('"') {
        Data::Sz(read_quoted(data)?.0)
    } else if let Some(hex) = data.strip_prefix("dword:") {
        Data::Dword(u32::from_str_radix(hex.trim(), 16).ok()?)
    } else {
        let (kind, list) = data.split_once(':')?;
        let bytes: Vec<u8> = if list.trim().is_empty() {
            Vec::new()
        } else {
            list.split(',').map(|b| u8::from_str_radix(b.trim(), 16).ok()).collect::<Option<_>>()?
        };
        let strings = || {
            if ansi {
                return crate::interp::decode(&bytes).split('\0').map(str::to_string).collect::<Vec<_>>();
            }
            let units: Vec<u16> =
                bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
            String::from_utf16_lossy(&units).split('\0').map(str::to_string).collect::<Vec<_>>()
        };
        match kind {
            "hex" => Data::Binary(bytes),
            "hex(0)" => Data::None(bytes),
            "hex(2)" => Data::ExpandSz(strings().into_iter().next().unwrap_or_default()),
            "hex(7)" => {
                let mut list = strings();
                while list.last().is_some_and(String::is_empty) {
                    list.pop();
                }
                Data::MultiSz(list)
            }
            "hex(b)" => Data::Qword(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?)),
            _ => return None,
        }
    };
    Some((name, Some(data)))
}

/// A `"…"` string with `\\` and `\"` escapes at the start of `text`, and how many bytes it took.
fn read_quoted(text: &str) -> Option<(String, usize)> {
    let mut chars = text.char_indices();
    if chars.next()?.1 != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?.1),
            '"' => return Some((out, i + 1)),
            _ => out.push(c),
        }
    }
    None
}

/// Where `MOUNTVOL /N` and `/E` keep whether media are mounted by themselves.
const MOUNT_MANAGER: &str = "HKLM\\SYSTEM\\CurrentControlSet\\Services\\mountmgr";
const NO_AUTOMOUNT: &str = "NoAutoMount";

/// Whether using a drive mounts its medium: yes, until `MOUNTVOL /N`.
pub fn automount(registry: &Registry) -> bool {
    let path = KeyPath::parse(MOUNT_MANAGER).expect("a valid key");
    !matches!(registry.key(&path).and_then(|k| k.value(NO_AUTOMOUNT)), Some(Data::Dword(n)) if *n != 0)
}

/// Keeps what [`automount`] answers from now on.
pub fn set_automount(registry: &mut Registry, on: bool) {
    let path = KeyPath::parse(MOUNT_MANAGER).expect("a valid key");
    registry.create_key(&path).0.set_value(NO_AUTOMOUNT, Data::Dword(u32::from(!on)));
}

/// The variables `SETX` saved for the user, `%VAR%` in expandable ones resolved with `lookup`:
/// what a new session starts with.
pub fn saved_environment(registry: &Registry, lookup: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let path = KeyPath::parse(USER_ENVIRONMENT).expect("a valid key");
    let Some(key) = registry.key(&path) else { return Vec::new() };
    key.values
        .iter()
        .filter(|(name, _)| !name.is_empty())
        .filter_map(|(name, data)| match data {
            Data::Sz(v) => Some((name.clone(), v.clone())),
            Data::ExpandSz(v) => Some((name.clone(), expand_references(v, &lookup))),
            _ => None,
        })
        .collect()
}

/// `%NAME%` replaced by the variable's value; unknown ones stay.
fn expand_references(text: &str, lookup: &impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match lookup(name) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&rest[start..start + end + 2]),
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_variables_expand_references() {
        let mut r = Registry::default();
        let key = r.create_key(&KeyPath::parse(USER_ENVIRONMENT).unwrap()).0;
        key.set_value("PLAIN", Data::Sz("%HOME%".into()));
        key.set_value("EXP", Data::ExpandSz("%HOME%\\bin;%NOPE%;50%".into()));
        key.set_value("NUM", Data::Dword(1));
        let lookup = |n: &str| (n == "HOME").then(|| "C:\\".to_string());
        assert_eq!(
            saved_environment(&r, lookup),
            vec![("PLAIN".into(), "%HOME%".into()), ("EXP".into(), "C:\\\\bin;%NOPE%;50%".into())]
        );
    }

    fn path(text: &str) -> KeyPath {
        KeyPath::parse(text).unwrap()
    }

    #[test]
    fn paths_take_short_and_full_hive_names() {
        assert_eq!(path("hkcu\\Software\\X"), path("HKEY_CURRENT_USER\\Software\\X\\"));
        assert_eq!(path("HKLM\\A").display(), "HKEY_LOCAL_MACHINE\\A");
        assert!(KeyPath::parse("HKXX\\A").is_none());
        assert!(KeyPath::parse("HKCU\\A\\\\B").is_none());
    }

    #[test]
    fn values_keep_their_creation_order_and_names_ignore_case() {
        let mut r = Registry::default();
        let (key, created) = r.create_key(&path("HKCU\\Software\\X"));
        assert!(created);
        key.set_value("Name", Data::Sz("a".into()));
        key.set_value("", Data::Sz("default".into()));
        key.set_value("NAME", Data::Sz("b".into()));
        let key = r.key(&path("hkcu\\software\\x")).unwrap();
        assert_eq!(key.values, vec![("Name".into(), Data::Sz("b".into())), ("".into(), Data::Sz("default".into()))]);
        assert!(!r.create_key(&path("HKCU\\Software\\X")).1);
    }

    #[test]
    fn keys_are_removed_with_everything_below() {
        let mut r = Registry::default();
        r.create_key(&path("HKCU\\A\\B\\C"));
        assert!(r.remove_key(&path("HKCU\\A\\B")));
        assert!(r.key(&path("HKCU\\A")).is_some());
        assert!(r.key(&path("HKCU\\A\\B")).is_none());
        assert!(!r.remove_key(&path("HKCU\\A\\B")));
        assert!(!r.remove_key(&path("HKCU")));
    }

    #[test]
    fn data_shows_and_parses_as_reg_does() {
        assert_eq!(Data::parse("REG_DWORD", "42", "\\0").unwrap().display(), "0x2a");
        assert_eq!(Data::parse("reg_dword", "0x10", "\\0").unwrap(), Data::Dword(16));
        assert_eq!(Data::parse("REG_BINARY", "0aFF", "\\0").unwrap().display(), "0AFF");
        assert_eq!(Data::parse("REG_MULTI_SZ", "a\\0b", "\\0").unwrap().display(), "a\\0b");
        assert_eq!(Data::parse("REG_MULTI_SZ", "a#b", "#").unwrap(), Data::MultiSz(vec!["a".into(), "b".into()]));
        assert_eq!(Data::parse("REG_DWORD", "x", "\\0"), None);
        assert_eq!(Data::parse("REG_FOO", "", "\\0"), None);
    }

    #[test]
    fn reg_text_round_trips_every_type() {
        let mut r = Registry::default();
        let key = r.create_key(&path("HKCU\\Software\\Odd \"name\"")).0;
        for (name, data) in [
            ("", Data::Sz("quote \" back \\ slash".into())),
            ("sz", Data::Sz(String::new())),
            ("expand", Data::ExpandSz("%PATH%;x".into())),
            ("multi", Data::MultiSz(vec!["one".into(), "two".into()])),
            ("dword", Data::Dword(0xdeadbeef)),
            ("qword", Data::Qword(1 << 40)),
            ("binary", Data::Binary(vec![1, 2, 255])),
            ("none", Data::None(Vec::new())),
        ] {
            key.set_value(name, data);
        }
        r.create_key(&path("HKLM\\Empty\\Key"));
        let text = r.to_reg();
        assert!(text.starts_with("Windows Registry Editor Version 5.00\r\n"));
        assert!(text.contains("\"dword\"=dword:deadbeef\r\n"));
        assert_eq!(Registry::from_reg(&text), r);
    }

    #[test]
    fn merging_adds_changes_and_deletes() {
        let mut r = Registry::default();
        let key = r.create_key(&path("HKCU\\T")).0;
        key.set_value("keep", Data::Sz("k".into()));
        key.set_value("old", Data::Sz("o".into()));
        r.create_key(&path("HKCU\\T\\Gone\\Deep"));
        r.merge_reg(
            "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\T]\r\n; note\r\n\"old\"=-\r\n\
             \"new\"=dword:0000002a\r\n\r\n[-HKEY_CURRENT_USER\\T\\Gone]\r\n\"lost\"=\"no key is open\"\r\n",
        );
        let key = r.key(&path("HKCU\\T")).unwrap();
        assert_eq!(key.values, vec![("keep".into(), Data::Sz("k".into())), ("new".into(), Data::Dword(42))]);
        assert!(key.subkeys.is_empty());
    }

    #[test]
    fn an_exported_key_imports_as_the_same_tree() {
        let mut r = Registry::default();
        let key = r.create_key(&path("HKCU\\T")).0;
        key.set_value("", Data::Sz("a \\ q".into()));
        key.set_value("a,b:c", Data::Binary((0..60).collect()));
        key.set_value("ex", Data::ExpandSz("%PATH%;abc".into()));
        key.set_value("no", Data::parse("REG_NONE", "", "\\0").unwrap());
        r.create_key(&path("HKCU\\T\\Zsub\\deep")).0.set_value("d", Data::Qword(7));
        r.create_key(&path("HKCU\\T\\Asub"));
        let text = r.export(&path("HKCU\\T")).unwrap();
        assert_eq!(Registry::from_reg(&text), r);
        assert!(text.find("Asub").unwrap() < text.find("Zsub").unwrap());
        assert!(text.ends_with("\"d\"=hex(b):07,00,00,00,00,00,00,00\r\n\r\n"));
        assert_eq!(r.export(&path("HKCU\\Other")), None);
    }

    #[test]
    fn long_hex_lists_are_wrapped_as_reg_exe_wraps_them() {
        let mut r = Registry::default();
        r.create_key(&path("HKCU\\T")).0.set_value("bin", Data::Binary((0..0x26).collect()));
        assert!(r.export(&path("HKCU\\T")).unwrap().contains(
            "\"bin\"=hex:00,01,02,03,04,05,06,07,08,09,0a,0b,0c,0d,0e,0f,10,11,12,13,14,15,16,\\\r\n  \
             17,18,19,1a,1b,1c,1d,1e,1f,20,21,22,23,24,25\r\n"
        ));
    }

    #[test]
    fn regedit4_hex_strings_are_ansi() {
        let r = Registry::from_reg("REGEDIT4\r\n\r\n[HKEY_CURRENT_USER\\X]\r\n\"e\"=hex(2):25,41,25,00\r\n");
        assert_eq!(r.key(&path("HKCU\\X")).unwrap().value("e"), Some(&Data::ExpandSz("%A%".into())));
    }

    #[test]
    fn continued_hex_lines_are_joined() {
        let text =
            "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\X]\r\n\"b\"=hex:01,\\\r\n  02,03\r\n";
        let r = Registry::from_reg(text);
        assert_eq!(r.key(&path("HKCU\\X")).unwrap().value("b"), Some(&Data::Binary(vec![1, 2, 3])));
    }

    #[test]
    fn automounting_is_on_until_it_is_switched_off() {
        let mut r = Registry::default();
        assert!(automount(&r));
        set_automount(&mut r, false);
        assert!(!automount(&r));
        assert!(r.to_reg().contains("\\Services\\mountmgr]\r\n\"NoAutoMount\"=dword:00000001"));
        set_automount(&mut r, true);
        assert!(automount(&r));
    }
}
