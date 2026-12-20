//! Dates and times as DATE, TIME, `%DATE%` and `%TIME%` show and read them (spec §6, §8): US
//! order by default, or the pattern `CMD_DATE_FORMAT` / `CMD_TIME_FORMAT` gives.

use crate::host::LocalTime;

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Spells a time by a pattern: `yyyy yy MM M dd d ddd` (weekday) and `HH H hh h mm ss cc tt`
/// (`H` without a leading zero is padded with a space, as cmd.exe's `%TIME%`). Other characters
/// stand for themselves.
pub fn format(pattern: &str, t: &LocalTime) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        let hour12 = match t.hour % 12 {
            0 => 12,
            h => h,
        };
        let piece = match (c, run) {
            ('y', 4..) => format!("{:04}", t.year),
            ('y', _) => format!("{:02}", t.year.rem_euclid(100)),
            ('M', 2..) => format!("{:02}", t.month),
            ('M', _) => t.month.to_string(),
            ('d', 3..) => DAYS[(t.weekday % 7) as usize].to_string(),
            ('d', 2) => format!("{:02}", t.day),
            ('d', _) => t.day.to_string(),
            ('H', 2..) => format!("{:02}", t.hour),
            ('H', _) => format!("{:2}", t.hour),
            ('h', 2..) => format!("{hour12:02}"),
            ('h', _) => hour12.to_string(),
            ('m', _) => format!("{:02}", t.minute),
            ('s', _) => format!("{:02}", t.second),
            ('c', _) => format!("{:02}", t.centisecond),
            ('t', _) => (if t.hour < 12 { "AM" } else { "PM" }).to_string(),
            _ => c.to_string().repeat(run),
        };
        out.push_str(&piece);
        i += run;
    }
    out
}

/// The order of day, month and year in a date the user types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateOrder {
    MonthDayYear,
    DayMonthYear,
    YearMonthDay,
}

impl DateOrder {
    /// The order a date pattern uses.
    pub fn of(pattern: &str) -> Self {
        let at = |c: char| pattern.find(c).unwrap_or(usize::MAX);
        let (d, m, y) = (at('d'), at('M'), at('y'));
        if y < m && y < d {
            DateOrder::YearMonthDay
        } else if d < m {
            DateOrder::DayMonthYear
        } else {
            DateOrder::MonthDayYear
        }
    }

    /// How the DATE prompt names the order: `mm-dd-yy`.
    pub fn hint(self) -> &'static str {
        match self {
            DateOrder::MonthDayYear => "mm-dd-yy",
            DateOrder::DayMonthYear => "dd-mm-yy",
            DateOrder::YearMonthDay => "yy-mm-dd",
        }
    }

    /// A typed date (`12-24-2026`, `12/24/26`, `24.12.2026`) on top of `now`; `None` when it is no
    /// valid date. Two-digit years of 80 and above are 19xx, as cmd.exe reads them.
    pub fn parse(self, text: &str, now: &LocalTime) -> Option<LocalTime> {
        let parts: Vec<&str> = text.trim().split(['-', '/', '.']).collect();
        if parts.len() != 3 {
            return None;
        }
        let n: Vec<i64> = parts.iter().map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
        let (month, day, year) = match self {
            DateOrder::MonthDayYear => (n[0], n[1], n[2]),
            DateOrder::DayMonthYear => (n[1], n[0], n[2]),
            DateOrder::YearMonthDay => (n[1], n[2], n[0]),
        };
        let year = match year {
            0..=79 => 2000 + year,
            80..=99 => 1900 + year,
            y => y,
        };
        if !(1980..=2099).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let (year, month, day) = (year as i32, month as u32, day as u32);
        if day < 1 || day > days_in_month(year, month) {
            return None;
        }
        Some(LocalTime { year, month, day, weekday: weekday(year, month, day), ..*now })
    }
}

/// A typed time (`10:30`, `10:30:15`, `10:30:15.25`, `10.30`) on top of `now`'s date; `None` when it
/// is no valid time.
pub fn parse_time(text: &str, now: &LocalTime) -> Option<LocalTime> {
    let text = text.trim();
    let (clock, cents) = match text.split_once(['.', ',']) {
        Some((c, f)) if c.contains(':') => (c, Some(f)),
        _ => (text, None),
    };
    let parts: Vec<&str> = clock.split([':', '.']).collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let n: Vec<u32> = parts.iter().map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let (hour, minute, second) = (n[0], n.get(1).copied().unwrap_or(0), n.get(2).copied().unwrap_or(0));
    let centisecond = match cents {
        Some(c) => c.trim().parse().ok()?,
        None => 0,
    };
    (hour < 24 && minute < 60 && second < 60 && centisecond < 100).then_some(LocalTime {
        hour,
        minute,
        second,
        centisecond,
        ..*now
    })
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 0 = Sunday (Sakamoto's method).
fn weekday(year: i32, month: u32, day: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    ((y + y / 4 - y / 100 + y / 400 + T[month as usize - 1] + day as i32).rem_euclid(7)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: LocalTime =
        LocalTime { year: 2026, month: 12, day: 20, hour: 9, minute: 32, second: 10, centisecond: 72, weekday: 0 };

    #[test]
    fn the_default_spellings_are_cmd_exes() {
        assert_eq!(format("ddd MM/dd/yyyy", &NOW), "Sun 12/20/2026");
        assert_eq!(format("H:mm:ss.cc", &NOW), " 9:32:10.72");
        assert_eq!(format("hh:mm tt", &NOW), "09:32 AM");
        assert_eq!(format("dd.MM.yyyy", &NOW), "20.12.2026");
    }

    #[test]
    fn dates_are_read_in_the_configured_order() {
        let us = DateOrder::of("MM/dd/yyyy");
        let d = us.parse("12-24-2026", &NOW).unwrap();
        assert_eq!((d.year, d.month, d.day, d.weekday), (2026, 12, 24, 4));
        assert_eq!(us.parse("13-45-2026", &NOW), None);
        assert_eq!(us.parse("2-30-2026", &NOW), None);
        let de = DateOrder::of("dd.MM.yyyy");
        assert_eq!(de.hint(), "dd-mm-yy");
        assert_eq!(de.parse("24.12.26", &NOW).map(|d| (d.month, d.day, d.year)), Some((12, 24, 2026)));
    }

    #[test]
    fn times_are_read_with_optional_parts() {
        let t = parse_time("10:30", &NOW).unwrap();
        assert_eq!((t.hour, t.minute, t.second, t.centisecond, t.day), (10, 30, 0, 0, 20));
        assert_eq!(parse_time("10:30:15.25", &NOW).map(|t| t.centisecond), Some(25));
        assert_eq!(parse_time("25:99", &NOW), None);
    }
}
