// Dates and numbers as the user's settings write them (RelativeTime.swift,
// AbbreviatedTime.swift, and GitKit's formatNumber). The settings are the
// UI thread's, so the lists that draw a time per row read them directly.

use std::cell::Cell;
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use serde::{Deserialize, Serialize};

/// The date patterns, as stored and shown.
pub const DATE_FORMATS: [&str; 16] = [
    "MMM d, yyyy", "MMMM do, yyyy", "MM/dd/yyyy", "dd/MM/yyyy", "dd-MM-yyyy", "dd.MM.yyyy", "yyyy/MM/dd", "yyyy-MM-dd",
    "yyyy.MM.dd", "MM/dd/yy", "dd/MM/yy", "dd-MM-yy", "dd.MM.yy", "yy/MM/dd", "yy-MM-dd", "yy.MM.dd",
];

pub const TIME_FORMATS: [&str; 8] = ["HH:mm:ss", "HH.mm.ss", "HH:mm", "HH.mm", "h:mm:ss aaa", "h.mm.ss aaa", "h:mm aaa", "h.mm aaa"];

/// The regions that write times with a.m. and p.m.
const TWELVE_HOUR_REGIONS: [&str; 13] = ["GB", "IE", "US", "CA", "AU", "NZ", "ZA", "IN", "PK", "BD", "PH", "MX", "CO"];

/// The separator between thousands, and before decimals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberFormat {
    pub thousands: Option<char>,
    pub decimal: char,
}

impl NumberFormat {
    pub const ALL: [Self; 6] = [
        Self { thousands: None, decimal: '.' },
        Self { thousands: None, decimal: ',' },
        Self { thousands: Some(','), decimal: '.' },
        Self { thousands: Some('.'), decimal: ',' },
        Self { thousands: Some(' '), decimal: '.' },
        Self { thousands: Some(' '), decimal: ',' },
    ];

    /// The nearest of the formats to Windows' separators.
    fn nearest(thousands: &str, decimal: &str) -> Self {
        let decimal = if decimal == "," { ',' } else { '.' };
        let thousands = match thousands {
            "" => None,
            "," | "\u{66C}" => Some(','),
            "." => Some('.'),
            _ => Some(' '),
        };
        Self { thousands: if thousands == Some(decimal) { Some(' ') } else { thousands }, decimal }
    }

    /// A number written with Rust's own digits, as the format has it.
    fn apply(self, digits: &str) -> String {
        let (sign, digits) = digits.strip_prefix('-').map_or(("", digits), |rest| ("-", rest));
        let (whole, fraction) = digits.split_once('.').map_or((digits, None), |(w, f)| (w, Some(f)));
        let mut text = String::from(sign);
        for (ix, digit) in whole.chars().enumerate() {
            if ix > 0 && (whole.len() - ix) % 3 == 0 {
                text.extend(self.thousands);
            }
            text.push(digit);
        }
        if let Some(fraction) = fraction {
            text.push(self.decimal);
            text.push_str(fraction);
        }
        text
    }

    pub fn example(self) -> String {
        self.apply("1234567.89")
    }
}

/// How dates and numbers are written.
#[derive(Clone, Copy, Debug)]
pub struct Formatting {
    pub prefers_absolute_dates: bool,
    pub date: &'static str,
    pub time: &'static str,
    pub number: NumberFormat,
}

thread_local! {
    static CURRENT: Cell<Option<Formatting>> = const { Cell::new(None) };
}

pub fn set_current(formatting: Formatting) {
    CURRENT.set(Some(formatting));
}

fn current() -> Formatting {
    CURRENT.get().unwrap_or_else(|| {
        let formatting = Formatting { prefers_absolute_dates: false, date: DATE_FORMATS[0], time: default_time_format(), number: default_number_format() };
        CURRENT.set(Some(formatting));
        formatting
    })
}

fn region_setting(name: &str) -> Option<String> {
    windows_registry::CURRENT_USER.open("Control Panel\\International").ok()?.get_string(name).ok()
}

pub fn default_time_format() -> &'static str {
    let region = region_setting("LocaleName").and_then(|name| name.rsplit_once('-').map(|(_, region)| region.to_string()));
    if region.is_none_or(|r| TWELVE_HOUR_REGIONS.contains(&r.as_str())) { "h:mm aaa" } else { "HH:mm" }
}

pub fn default_number_format() -> NumberFormat {
    NumberFormat::nearest(&region_setting("sThousand").unwrap_or(",".into()), &region_setting("sDecimal").unwrap_or(".".into()))
}

/// A whole number with its thousands apart.
pub fn count(value: usize) -> String {
    current().number.apply(&value.to_string())
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

/// A time in one of the patterns above, or a piece of one.
fn format(time: &Zoned, pattern: &str) -> String {
    let month = MONTHS[time.month() as usize - 1];
    let hour = time.hour();
    let mut text = String::new();
    let mut rest = pattern;
    while !rest.is_empty() {
        let letter = rest.chars().next().unwrap_or_default();
        let run = if rest.starts_with("do") { 2 } else { rest.chars().take_while(|c| *c == letter).count() * letter.len_utf8() };
        text += &match &rest[..run] {
            "yyyy" => format!("{:04}", time.year()),
            "yy" => format!("{:02}", time.year().rem_euclid(100)),
            "MMMM" => month.to_string(),
            "MMM" => month[..3].to_string(),
            "MM" => format!("{:02}", time.month()),
            "dd" => format!("{:02}", time.day()),
            "do" => ordinal(time.day()),
            "d" => time.day().to_string(),
            "HH" => format!("{hour:02}"),
            "h" => ((hour + 11) % 12 + 1).to_string(),
            "mm" => format!("{:02}", time.minute()),
            "ss" => format!("{:02}", time.second()),
            "aaa" => if hour < 12 { "am" } else { "pm" }.to_string(),
            other => other.to_string(),
        };
        rest = &rest[run..];
    }
    text
}

fn ordinal(number: i8) -> String {
    let suffix = match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{number}{suffix}")
}

fn local(seconds: i64) -> Zoned {
    Timestamp::from_second(seconds).unwrap_or_default().to_zoned(TimeZone::system())
}

/// October 19, 2017 at 2:30:45 in the afternoon, in a pattern.
pub fn example(pattern: &str) -> String {
    let time = jiff::civil::date(2017, 10, 19).at(14, 30, 45, 0).to_zoned(TimeZone::UTC).unwrap_or_default();
    format(&time, pattern)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The date and time in full.
pub fn full(seconds: i64) -> String {
    let (time, formatting) = (local(seconds), current());
    format!("{} {}", format(&time, formatting.date), format(&time, formatting.time))
}

/// The day alone.
pub fn day(seconds: i64) -> String {
    format(&local(seconds), current().date)
}

/// History's time column: "2h" today, then "Nov 23", then the year.
pub fn short_time(seconds: i64) -> String {
    short(seconds, now(), &TimeZone::system(), &current())
}

fn short(seconds: i64, now: i64, zone: &TimeZone, formatting: &Formatting) -> String {
    let elapsed = now - seconds;
    if !formatting.prefers_absolute_dates && elapsed > -60 {
        match elapsed {
            e if e < 60 => return "now".into(),
            e if e < 3600 => return format!("{}m", e / 60),
            e if e < 86_400 => return format!("{}h", e / 3600),
            _ => {}
        }
    }
    let at = |s: i64| Timestamp::from_second(s).unwrap_or_default().to_zoned(zone.clone());
    let time = at(seconds);
    if elapsed >= 183 * 86_400 && time.year() != at(now).year() {
        return format(&time, "yyyy");
    }
    format(&time, if formatting.date.starts_with("dd") { "d MMM" } else { "MMM d" })
}

/// "2 hours ago", or the date where the user prefers one.
pub fn relative_time(seconds: i64) -> String {
    let elapsed = now() - seconds;
    if current().prefers_absolute_dates || elapsed < -60 {
        return full(seconds);
    }
    relative(elapsed.max(0))
}

fn relative(elapsed: i64) -> String {
    if elapsed < 60 {
        return "just now".into();
    }
    let round = |value: i64, by: i64| (value as f64 / by as f64).round() as i64;
    let minutes = round(elapsed, 60);
    let hours = round(minutes, 60);
    let days = round(hours, 24);
    let months = round(days, 30);
    match () {
        _ if minutes < 45 => match minutes {
            1 => "1 minute ago".into(),
            n => format!("{n} minutes ago"),
        },
        _ if hours < 24 => match hours.max(1) {
            1 => "1 hour ago".into(),
            n => format!("{n} hours ago"),
        },
        _ if days < 30 => match days {
            1 => "yesterday".into(),
            n => format!("{n} days ago"),
        },
        _ if months < 18 => match months {
            1 => "last month".into(),
            n => format!("{n} months ago"),
        },
        _ => match round(months, 12) {
            1 => "last year".into(),
            n => format!("{n} years ago"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_group_by_thousands() {
        let format = |thousands, decimal| NumberFormat { thousands, decimal };
        assert_eq!(format(Some(','), '.').apply("1234567.89"), "1,234,567.89");
        assert_eq!(format(Some('.'), ',').apply("-1000"), "-1.000");
        assert_eq!(format(Some(','), '.').apply("999"), "999");
        assert_eq!(format(None, ',').apply("1000.5"), "1000,5");
        assert_eq!(NumberFormat::nearest(",", ","), format(Some(' '), ','));
    }

    #[test]
    fn midnight_and_noon_are_twelve() {
        let at = |hour| jiff::civil::date(2026, 3, 22).at(hour, 5, 9, 0).to_zoned(TimeZone::UTC).unwrap();
        assert_eq!(super::format(&at(0), "h:mm aaa"), "12:05 am");
        assert_eq!(super::format(&at(12), "h.mm.ss aaa"), "12.05.09 pm");
        assert_eq!(super::format(&at(0), "MMMM do, yyyy"), "March 22nd, 2026");
        assert_eq!([1, 11, 12, 13, 21].map(ordinal), ["1st", "11th", "12th", "13th", "21st"]);
    }

    #[test]
    fn the_time_column_shows_the_year_only_for_old_commits() {
        let formatting = Formatting { prefers_absolute_dates: false, date: DATE_FORMATS[0], time: "HH:mm", number: NumberFormat::ALL[0] };
        let at = |y, m, d| jiff::civil::date(y, m, d).at(12, 0, 0, 0).to_zoned(TimeZone::UTC).unwrap().timestamp().as_second();
        let now = at(2026, 3, 1);
        let short = |then| short(then, now, &TimeZone::UTC, &formatting);
        assert_eq!(short(now - 7200), "2h");
        // Another year, but less than six months ago.
        assert_eq!(short(at(2025, 12, 30)), "Dec 30");
        assert_eq!(short(at(2025, 2, 1)), "2025");
        let absolute = Formatting { prefers_absolute_dates: true, date: "dd/MM/yyyy", ..formatting };
        assert_eq!(super::short(now - 7200, now, &TimeZone::UTC, &absolute), "1 Mar");
    }
}
