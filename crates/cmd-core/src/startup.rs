//! Booting MS-DOS 6 (`command /p`): `CONFIG.SYS` with its startup menu (`[MENU]`, `MENUITEM`,
//! `SUBMENU`, `MENUDEFAULT`, `INCLUDE`, `[COMMON]`), which sets `%CONFIG%` and the `SET` lines of the
//! chosen configuration, then `AUTOEXEC.BAT`, then the prompt. After the *MS-DOS 6 User's Guide*,
//! chapter "Configuring Your System" (multiple configurations).

use crate::host::{Host, Key};
use crate::interp::Interpreter;
use crate::winpath;

/// A `[name]` block of `CONFIG.SYS`; lines before the first header form an unnamed common block.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Block {
    /// Upper case; empty for the lines before the first header.
    name: String,
    lines: Vec<String>,
}

/// A parsed `CONFIG.SYS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigSys {
    blocks: Vec<Block>,
}

/// One entry of a startup menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub block: String,
    pub text: String,
    /// `SUBMENU=`: choosing it opens that block's own menu.
    pub submenu: bool,
}

/// A menu block's entries and default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub items: Vec<MenuItem>,
    /// Index of the `MENUDEFAULT` entry (the first otherwise).
    pub default: usize,
    /// `MENUDEFAULT`'s seconds before the default is taken.
    pub timeout: Option<u32>,
}

/// `name=value` of a directive line (the name upper case, both trimmed); `None` for comments.
fn directive(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with(';') || t.to_ascii_uppercase().starts_with("REM ") || t.eq_ignore_ascii_case("rem")
    {
        return None;
    }
    // `SET` has no `=` right after the keyword: `SET NAME=value`.
    if let Some(rest) = t.get(..4).filter(|k| k.eq_ignore_ascii_case("SET ")).map(|_| &t[4..]) {
        return Some(("SET".into(), rest.trim().to_string()));
    }
    let (name, value) = t.split_once('=')?;
    Some((name.trim().to_ascii_uppercase(), value.trim().to_string()))
}

impl ConfigSys {
    pub fn parse(text: &str) -> Self {
        let mut blocks = vec![Block { name: String::new(), lines: Vec::new() }];
        for line in text.lines() {
            let t = line.trim();
            if let Some(name) = t.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
                blocks.push(Block { name: name.trim().to_ascii_uppercase(), lines: Vec::new() });
            } else if let Some(last) = blocks.last_mut() {
                last.lines.push(line.to_string());
            }
        }
        Self { blocks }
    }

    fn block(&self, name: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.name.eq_ignore_ascii_case(name))
    }

    /// The menu of a block (`MENU` for the main one); `None` when it has no entries.
    pub fn menu(&self, name: &str) -> Option<Menu> {
        let block = self.block(name)?;
        let mut menu = Menu { items: Vec::new(), default: 0, timeout: None };
        let mut default_block = None;
        for (key, value) in block.lines.iter().filter_map(|l| directive(l)) {
            let (target, text) = match value.split_once(',') {
                Some((b, t)) => (b.trim().to_string(), t.trim().to_string()),
                None => (value.clone(), value.clone()),
            };
            match key.as_str() {
                "MENUITEM" | "SUBMENU" => menu.items.push(MenuItem { block: target, text, submenu: key == "SUBMENU" }),
                "MENUDEFAULT" => {
                    default_block = Some(target);
                    menu.timeout = value.split_once(',').and_then(|(_, s)| s.trim().parse().ok());
                }
                _ => {}
            }
        }
        if let Some(d) = default_block {
            menu.default = menu.items.iter().position(|i| i.block.eq_ignore_ascii_case(&d)).unwrap_or(0);
        }
        (!menu.items.is_empty()).then_some(menu)
    }

    /// The `SET` lines that run for a chosen configuration (`None`: no menu), in file order: the
    /// unnamed and `[COMMON]` blocks and the chosen one, each following its `INCLUDE=` lines.
    pub fn settings(&self, chosen: Option<&str>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for block in &self.blocks {
            let runs = block.name.is_empty()
                || block.name == "COMMON"
                || chosen.is_some_and(|c| c.eq_ignore_ascii_case(&block.name));
            if runs {
                self.run_block(block, &mut out, &mut vec![block.name.clone()]);
            }
        }
        out
    }

    fn run_block(&self, block: &Block, out: &mut Vec<(String, String)>, seen: &mut Vec<String>) {
        for (key, value) in block.lines.iter().filter_map(|l| directive(l)) {
            match key.as_str() {
                "SET" => {
                    if let Some((name, v)) = value.split_once('=') {
                        out.push((name.trim().to_string(), v.to_string()));
                    }
                }
                "INCLUDE" => {
                    let name = value.to_ascii_uppercase();
                    if seen.contains(&name) {
                        continue;
                    }
                    if let Some(included) = self.block(&name) {
                        seen.push(name);
                        self.run_block(included, out, seen);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The menu screen of MS-DOS 6.22, without the prompt line.
pub fn render(menu: &Menu) -> Vec<String> {
    let title = "MS-DOS 6.22 Startup Menu";
    let mut out =
        vec![String::new(), format!("   {title}"), format!("   {}", "═".repeat(title.chars().count())), String::new()];
    for (i, item) in menu.items.iter().enumerate() {
        out.push(format!("   {}. {}", i + 1, item.text));
    }
    out.push(String::new());
    out
}

impl<H: Host> Interpreter<H> {
    fn say(&mut self, text: &str) {
        self.host.console_write(false, text.as_bytes());
    }

    /// Lets the user pick an entry of a menu: digits move the choice, Enter takes it, and the
    /// default is taken when `MENUDEFAULT`'s time runs out or the input ends.
    fn choose(&mut self, menu: &Menu) -> usize {
        let nl = self.host.newline();
        for line in render(menu) {
            self.say(&format!("{line}{nl}"));
        }
        let mut current = menu.default;
        if !self.host.is_interactive() {
            loop {
                self.say(&format!("   Enter a choice: {}{nl}", current + 1));
                let Some(line) = self.host.console_read_line() else { return current };
                match line.trim().parse::<usize>() {
                    _ if line.trim().is_empty() => return current,
                    Ok(n) if (1..=menu.items.len()).contains(&n) => return n - 1,
                    _ => {}
                }
            }
        }
        let mut remaining = menu.timeout;
        loop {
            let countdown = remaining.map(|s| format!("{:>27}Time remaining: {s:<3}", "")).unwrap_or_default();
            self.say(&format!("\r   Enter a choice: {}{countdown}", current + 1));
            match self.host.console_read_key(remaining.map(|_| 1000)) {
                Key::Pressed('\r' | '\n') | Key::End => break,
                Key::Pressed(c) => {
                    if remaining.take().is_some() {
                        self.say(&format!("\r{:70}", ""));
                    }
                    if let Some(n) = c.to_digit(10).map(|n| n as usize).filter(|n| (1..=menu.items.len()).contains(n)) {
                        current = n - 1;
                    }
                }
                Key::TimedOut => match remaining {
                    Some(s) if s > 1 => remaining = Some(s - 1),
                    _ => break,
                },
            }
        }
        self.say(nl);
        current
    }

    /// Boots like MS-DOS 6 from `config` (a Windows path of `CONFIG.SYS`): menu, `%CONFIG%`, `SET`
    /// lines, then `AUTOEXEC.BAT` beside it, then the prompt. Returns the prompt's exit code.
    pub fn boot(&mut self, config: &str) -> i32 {
        let config = self.abs(config);
        let text = self.host.read_file(&config).map(|b| crate::interp::decode(&b)).ok();
        if let Some(text) = text {
            let sys = ConfigSys::parse(&text);
            let mut chosen = None;
            let mut menu_name = "MENU".to_string();
            let mut visited = Vec::new();
            while let Some(menu) = sys.menu(&menu_name) {
                if visited.contains(&menu_name) {
                    break;
                }
                visited.push(menu_name.clone());
                let item = menu.items[self.choose(&menu)].clone();
                if item.submenu {
                    menu_name = item.block.to_ascii_uppercase();
                } else {
                    chosen = Some(item.block);
                    break;
                }
            }
            if let Some(c) = &chosen {
                self.env.set("CONFIG", c);
            }
            for (name, value) in sys.settings(chosen.as_deref()) {
                self.env.set(&name, &value);
            }
        }
        let autoexec = winpath::join(&winpath::parent(&config), "AUTOEXEC.BAT");
        if self.host.metadata(&autoexec).is_some_and(|m| !m.is_dir) {
            self.run_batch(&autoexec, &autoexec, "");
            if let Some(code) = self.exit_requested() {
                return code;
            }
        }
        self.repl()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\
DOS=HIGH
[menu]
menuitem=Normal, Normal start
menuitem=Games
submenu=More, Other choices
menudefault=Games, 5
menucolor=7,1

[common]
SET TEMP=C:\\TEMP

[Normal]
DEVICE=C:\\DOS\\HIMEM.SYS
set MODE=normal

[Games]
include=sound
SET MODE=games

[sound]
SET BLASTER=A220 I5 D1 T4

[More]
menuitem=Normal
";

    #[test]
    fn the_menu_has_its_entries_and_default() {
        let sys = ConfigSys::parse(CONFIG);
        let menu = sys.menu("MENU").unwrap();
        assert_eq!(menu.items.len(), 3);
        assert_eq!(menu.items[0], MenuItem { block: "Normal".into(), text: "Normal start".into(), submenu: false });
        assert_eq!(menu.items[1].text, "Games");
        assert!(menu.items[2].submenu);
        assert_eq!((menu.default, menu.timeout), (1, Some(5)));
        assert_eq!(sys.menu("More").unwrap().items[0].block, "Normal");
        assert_eq!(sys.menu("Games"), None);
        assert_eq!(render(&menu)[5], "   2. Games");
    }

    #[test]
    fn settings_follow_common_the_chosen_block_and_includes() {
        let sys = ConfigSys::parse(CONFIG);
        let pairs = |c| sys.settings(c).into_iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>();
        assert_eq!(pairs(Some("games")), ["TEMP=C:\\TEMP", "BLASTER=A220 I5 D1 T4", "MODE=games"]);
        assert_eq!(pairs(Some("Normal")), ["TEMP=C:\\TEMP", "MODE=normal"]);
        assert_eq!(pairs(None), ["TEMP=C:\\TEMP"]);
    }
}
