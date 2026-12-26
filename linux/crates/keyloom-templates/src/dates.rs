//! Gregorian calendar arithmetic and ICU date patterns (the parts of Foundation's `Calendar`, `DateFormatter` and
//! `ISO8601DateFormatter` that `{date}` and `{time}` use).
//!
//! Time zone names (`z`, `zzzz`, `v`) follow ICU for UTC, US zones in `en_US` and India in `en_IN`; elsewhere they
//! fall back to the localized GMT format (`GMT+5:30`, `GMT+05:30`), as ICU does for zones without a name in the
//! locale. Years beyond ±262,000 are out of range (Foundation goes further).

use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset,
    TimeZone, Timelike, Utc,
};
use chrono_tz::{OffsetName, Tz};

use crate::compiler::{Component, DateShift, parse_time_zone};
use crate::locale::Locale;

/// The system time zone: `TZ`, else `/etc/localtime` (a link into the zoneinfo database), else `/etc/timezone`,
/// else UTC.
pub fn current_time_zone() -> Tz {
    let from_tz = std::env::var("TZ")
        .ok()
        .map(|v| v.trim_start_matches(':').to_string());
    let from_link = std::fs::read_link("/etc/localtime").ok().and_then(|p| {
        let s = p.to_string_lossy().into_owned();
        s.split_once("zoneinfo/").map(|(_, name)| name.to_string())
    });
    let from_file = std::fs::read_to_string("/etc/timezone")
        .ok()
        .map(|s| s.trim().to_string());
    [from_tz, from_link, from_file]
        .into_iter()
        .flatten()
        .find_map(|id| parse_time_zone(&id))
        .unwrap_or(Tz::UTC)
}

/// A Gregorian calendar in a time zone, with the locale's week rules.
pub(crate) struct Calendar {
    pub(crate) zone: Tz,
    /// 1 (Sunday) … 7.
    first_weekday: u32,
    min_days: u32,
}

/// 1 (Sunday) … 7.
fn weekday_number(d: NaiveDate) -> u32 {
    d.weekday().num_days_from_sunday() + 1
}

impl Calendar {
    pub(crate) fn new(zone: Tz, locale: &Locale) -> Self {
        Calendar {
            zone,
            first_weekday: locale.first_weekday(),
            min_days: locale.minimum_days_in_first_week(),
        }
    }

    pub(crate) fn local(&self, date: DateTime<Utc>) -> NaiveDateTime {
        date.with_timezone(&self.zone).naive_local()
    }

    /// The instant of a wall-clock time. A time skipped by a DST change moves forward by the gap; a repeated one is
    /// the earlier instant, unless `not_after` asks for the latest one not after it.
    fn instant(
        &self,
        local: NaiveDateTime,
        not_after: Option<DateTime<Utc>>,
    ) -> Option<DateTime<Utc>> {
        match self.zone.from_local_datetime(&local) {
            LocalResult::Single(d) => Some(d.with_timezone(&Utc)),
            LocalResult::Ambiguous(a, b) => {
                let (a, b) = (a.with_timezone(&Utc), b.with_timezone(&Utc));
                let (early, late) = if a <= b { (a, b) } else { (b, a) };
                Some(match not_after {
                    Some(limit) if late <= limit => late,
                    _ => early,
                })
            }
            LocalResult::None => {
                // Interpret with the offset in force before the gap.
                let before = local.checked_sub_signed(Duration::days(1))?;
                let offset = self
                    .zone
                    .from_local_datetime(&before)
                    .earliest()?
                    .offset()
                    .fix();
                Some(DateTime::from_naive_utc_and_offset(
                    local.checked_sub_signed(Duration::seconds(offset.local_minus_utc() as i64))?,
                    Utc,
                ))
            }
        }
    }

    fn start_of_week(&self, d: NaiveDate) -> Option<NaiveDate> {
        let back = (weekday_number(d) + 7 - self.first_weekday) % 7;
        d.checked_sub_signed(Duration::days(back as i64))
    }

    /// Start of the period containing `date`, as a wall-clock time.
    fn period_start(&self, component: Component, local: NaiveDateTime) -> Option<NaiveDateTime> {
        let d = local.date();
        let midnight = NaiveTime::MIN;
        Some(match component {
            Component::Year => NaiveDate::from_ymd_opt(d.year(), 1, 1)?.and_time(midnight),
            Component::Month => NaiveDate::from_ymd_opt(d.year(), d.month(), 1)?.and_time(midnight),
            Component::WeekOfYear => self.start_of_week(d)?.and_time(midnight),
            Component::Day => d.and_time(midnight),
            Component::Hour | Component::Minute => d.and_hms_opt(local.hour(), 0, 0)?,
        })
    }

    fn add_local(local: NaiveDateTime, component: Component, value: i64) -> Option<NaiveDateTime> {
        match component {
            Component::Year | Component::Month => {
                let months = if component == Component::Year {
                    value.checked_mul(12)?
                } else {
                    value
                };
                let m = chrono::Months::new(u32::try_from(months.unsigned_abs()).ok()?);
                if months >= 0 {
                    local.checked_add_months(m)
                } else {
                    local.checked_sub_months(m)
                }
            }
            Component::WeekOfYear => {
                local.checked_add_signed(Duration::try_days(value.checked_mul(7)?)?)
            }
            Component::Day => local.checked_add_signed(Duration::try_days(value)?),
            Component::Hour => local.checked_add_signed(Duration::try_hours(value)?),
            Component::Minute => local.checked_add_signed(Duration::try_minutes(value)?),
        }
    }

    /// `Calendar.date(byAdding:value:to:)`: years, months, weeks and days keep the wall-clock time (months clamp the
    /// day: Jan 31 + 1 month = Feb 28); hours and minutes are elapsed time.
    fn adding(
        &self,
        component: Component,
        value: i64,
        date: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        match component {
            Component::Hour => date.checked_add_signed(Duration::try_hours(value)?),
            Component::Minute => date.checked_add_signed(Duration::try_minutes(value)?),
            _ => self.instant(Self::add_local(self.local(date), component, value)?, None),
        }
    }

    pub(crate) fn apply(&self, shift: DateShift, date: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let result = match shift {
            DateShift::Add(component, value) => self.adding(component, value, date),
            DateShift::Start(component) => {
                let start = self.period_start(component, self.local(date))?;
                self.instant(start, Some(date))
            }
            DateShift::End(component) => {
                // the last second of the period
                let start = self.period_start(component, self.local(date))?;
                let next = Self::add_local(
                    start,
                    if component == Component::WeekOfYear {
                        Component::WeekOfYear
                    } else {
                        component
                    },
                    1,
                )?;
                let end = if component == Component::Hour {
                    self.instant(start, Some(date))?
                        .checked_add_signed(Duration::hours(1))?
                } else {
                    self.instant(next, None)?
                };
                end.checked_sub_signed(Duration::seconds(1))
            }
            DateShift::Weekday(target, next) => {
                // Whole days, so the time of day is kept (and DST doesn't shift it).
                let today = weekday_number(self.local(date).date());
                let days = if next {
                    let d = (target + 7 - today) % 7;
                    if d == 0 { 7 } else { d as i64 }
                } else {
                    let d = (today + 7 - target) % 7;
                    -(if d == 0 { 7 } else { d as i64 })
                };
                self.adding(Component::Day, days, date)
            }
        }?;
        // Foundation's range; chrono's is wider but formatting needs a four-digit-ish year.
        (result.year().abs() < 262_000).then_some(result)
    }

    /// Week of the year and the year it belongs to (`w`, `Y`).
    fn week_of_year(&self, d: NaiveDate) -> (u32, i32) {
        let first_week_start = |year: i32| -> Option<NaiveDate> {
            let jan1 = NaiveDate::from_ymd_opt(year, 1, 1)?;
            let rel = (weekday_number(jan1) + 7 - self.first_weekday) % 7;
            let mut start = jan1.checked_sub_signed(Duration::days(rel as i64))?;
            if 7 - rel < self.min_days {
                start = start.checked_add_signed(Duration::days(7))?;
            }
            Some(start)
        };
        let mut year = d.year();
        let (Some(this), Some(next)) = (first_week_start(year), first_week_start(year + 1)) else {
            return (1, year);
        };
        let start = if d < this {
            year -= 1;
            first_week_start(year).unwrap_or(this)
        } else if d >= next {
            year += 1;
            next
        } else {
            this
        };
        (((d - start).num_days() / 7 + 1) as u32, year)
    }

    /// Week of the month (`W`), ICU's rule: week 0 when the month starts with a short week.
    fn week_of_month(&self, d: NaiveDate) -> u32 {
        let dom = d.day() as i64;
        let rel = ((weekday_number(d) + 7 - self.first_weekday) % 7) as i64;
        let period_start = (rel - dom + 1).rem_euclid(7);
        let mut week = (dom + period_start - 1) / 7;
        if 7 - period_start >= self.min_days as i64 {
            week += 1;
        }
        week as u32
    }

    fn local_weekday(&self, d: NaiveDate) -> u32 {
        (weekday_number(d) + 7 - self.first_weekday) % 7 + 1
    }
}

/// `ISO8601DateFormatter` with `.withFullDate` (`2026-01-31`) or `.withInternetDateTime` (`2026-01-31T10:15:00Z`,
/// `…T15:45:00+05:30`).
pub(crate) fn iso8601(date: DateTime<Utc>, zone: Tz, time: bool) -> String {
    let local = date.with_timezone(&zone);
    if !time {
        return local.format("%Y-%m-%d").to_string();
    }
    let offset = local.offset().fix().local_minus_utc();
    let tz = if offset == 0 {
        "Z".to_string()
    } else {
        offset_string(offset, true, true, false)
    };
    format!("{}{tz}", local.format("%Y-%m-%dT%H:%M:%S"))
}

/// `+05:30` / `+0530` / `+05` (seconds only when present and `seconds`).
fn offset_string(offset: i32, colon: bool, minutes_always: bool, seconds: bool) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let a = offset.unsigned_abs();
    let (h, m, s) = (a / 3600, a % 3600 / 60, a % 60);
    let sep = if colon { ":" } else { "" };
    let mut out = format!("{sign}{h:02}");
    if minutes_always || m != 0 || (seconds && s != 0) {
        out.push_str(&format!("{sep}{m:02}"));
    }
    if seconds && s != 0 {
        out.push_str(&format!("{sep}{s:02}"));
    }
    out
}

/// Localized GMT format: `GMT+5:30` (short) or `GMT+05:30` (long); `GMT` at zero.
fn gmt(offset: i32, long: bool) -> String {
    if offset == 0 {
        return "GMT".to_string();
    }
    let sign = if offset < 0 { '-' } else { '+' };
    let a = offset.unsigned_abs();
    let (h, m) = (a / 3600, a % 3600 / 60);
    match (long, m) {
        (true, _) => format!("GMT{sign}{h:02}:{m:02}"),
        (false, 0) => format!("GMT{sign}{h}"),
        (false, _) => format!("GMT{sign}{h}:{m:02}"),
    }
}

/// The zone's identifier as Foundation reports it: `TimeZone(identifier: "UTC")` resolves to its GMT zone, so "UTC"
/// prints as "GMT" (`VV`, `z`, `v`); "Etc/UTC" stays itself.
fn zone_id(zone: Tz) -> &'static str {
    match zone.name() {
        "UTC" => "GMT",
        id => id,
    }
}

fn zone_name(zone: Tz, at: DateTime<Utc>, locale: &Locale, long: bool) -> String {
    let local = at.with_timezone(&zone);
    let offset = local.offset().fix().local_minus_utc();
    let id = zone.name();
    if id == "UTC" {
        return if long { "Greenwich Mean Time" } else { "GMT" }.to_string();
    }
    if matches!(
        id,
        "Etc/UTC" | "Etc/UCT" | "UCT" | "Universal" | "Zulu" | "Etc/Universal" | "Etc/Zulu"
    ) {
        return if long {
            "Coordinated Universal Time".to_string()
        } else {
            "UTC".to_string()
        };
    }
    if locale.language() == "en" {
        let abbreviation = local.offset().abbreviation().unwrap_or("");
        let us = locale.identifier().contains("US") || !locale.identifier().contains('_');
        let us_zone =
            id.starts_with("America/") || id.starts_with("US/") || id == "Pacific/Honolulu";
        let names: Option<(&str, &str)> = match abbreviation {
            "PST" => Some(("PST", "Pacific Standard Time")),
            "PDT" => Some(("PDT", "Pacific Daylight Time")),
            "MST" => Some(("MST", "Mountain Standard Time")),
            "MDT" => Some(("MDT", "Mountain Daylight Time")),
            "CST" => Some(("CST", "Central Standard Time")),
            "CDT" => Some(("CDT", "Central Daylight Time")),
            "EST" => Some(("EST", "Eastern Standard Time")),
            "EDT" => Some(("EDT", "Eastern Daylight Time")),
            "AKST" => Some(("AKST", "Alaska Standard Time")),
            "AKDT" => Some(("AKDT", "Alaska Daylight Time")),
            "HST" => Some(("HST", "Hawaii-Aleutian Standard Time")),
            _ => None,
        };
        if let Some((short, full)) = names.filter(|_| us && us_zone) {
            return if long {
                full.to_string()
            } else {
                short.to_string()
            };
        }
        if id == "Asia/Kolkata" || id == "Asia/Calcutta" {
            if long {
                return "India Standard Time".to_string();
            }
            if locale.identifier().ends_with("_IN") {
                return "IST".to_string();
            }
        }
    }
    gmt(offset, long)
}

fn pad(n: i64, width: usize) -> String {
    if n < 0 {
        format!("-{:0width$}", -n, width = width)
    } else {
        format!("{n:0width$}")
    }
}

/// Formats with an ICU pattern (`yyyy-MM-dd`, `EEEE d MMMM`, `HH:mm`), or the medium date / short time style when the
/// pattern is empty. Text in single quotes is literal (`''` is a quote); other non-letters are literal too.
pub(crate) fn format(
    date: DateTime<Utc>,
    calendar: &Calendar,
    locale: &Locale,
    pattern: &str,
    time: bool,
) -> String {
    let symbols = locale.date_symbols();
    let pattern = if pattern.is_empty() {
        if time {
            symbols.short_time
        } else {
            symbols.medium_date
        }
    } else {
        pattern
    };
    let local = calendar.local(date);
    let d = local.date();
    let offset = date
        .with_timezone(&calendar.zone)
        .offset()
        .fix()
        .local_minus_utc();
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        let mut n = 1;
        while chars.get(i + n) == Some(&c) {
            n += 1;
        }
        i += n;
        let month0 = d.month0() as usize;
        let wd0 = d.weekday().num_days_from_sunday() as usize;
        let hour = local.hour() as i64;
        let field = match c {
            'G' => match n {
                1..=3 => symbols.eras_abbr[usize::from(d.year() > 0)].to_string(),
                4 => symbols.eras_wide[usize::from(d.year() > 0)].to_string(),
                _ => if d.year() > 0 { "A" } else { "B" }.to_string(),
            },
            'y' | 'Y' | 'u' => {
                let year = match c {
                    'Y' => calendar.week_of_year(d).1 as i64,
                    'u' => d.year() as i64,
                    _ => {
                        if d.year() > 0 {
                            d.year() as i64
                        } else {
                            1 - d.year() as i64
                        }
                    }
                };
                if n == 2 {
                    pad(year.rem_euclid(100), 2)
                } else {
                    pad(year, n)
                }
            }
            'Q' | 'q' => {
                let q = month0 / 3;
                match n {
                    1 | 2 => pad(q as i64 + 1, n),
                    3 => symbols.quarters_abbr[q].to_string(),
                    4 => symbols.quarters_wide[q].to_string(),
                    _ => (q + 1).to_string(),
                }
            }
            'M' | 'L' => match n {
                1 | 2 => pad(month0 as i64 + 1, n),
                3 if c == 'L' => symbols.months_abbr_standalone[month0].to_string(),
                3 => symbols.months_abbr[month0].to_string(),
                4 => symbols.months_wide[month0].to_string(),
                _ => symbols.months_narrow[month0].to_string(),
            },
            'w' => pad(calendar.week_of_year(d).0 as i64, n.min(2)),
            'W' => calendar.week_of_month(d).to_string(),
            'd' => pad(d.day() as i64, n.min(2)),
            'D' => pad(d.ordinal() as i64, n.min(3)),
            'F' => ((d.day() - 1) / 7 + 1).to_string(),
            'g' => pad(d.num_days_from_ce() as i64 + 1_721_425, n),
            'E' => weekday_name(symbols, wd0, n.max(3), false),
            'e' | 'c' => match n {
                1 | 2 => pad(calendar.local_weekday(d) as i64, n),
                _ => weekday_name(symbols, wd0, n, c == 'c'),
            },
            'a' | 'b' | 'B' => symbols.am_pm[usize::from(hour >= 12)].to_string(),
            'h' => pad(if hour % 12 == 0 { 12 } else { hour % 12 }, n.min(2)),
            'H' => pad(hour, n.min(2)),
            'K' => pad(hour % 12, n.min(2)),
            'k' => pad(if hour == 0 { 24 } else { hour }, n.min(2)),
            'm' => pad(local.minute() as i64, n.min(2)),
            's' => pad(local.second() as i64, n.min(2)),
            'S' => {
                // ICU keeps milliseconds: SSSS pads with zeros.
                let ms = format!("{:03}", local.nanosecond().min(999_999_999) / 1_000_000);
                if n <= 3 {
                    ms[..n].to_string()
                } else {
                    ms + &"0".repeat(n - 3)
                }
            }
            'A' => pad(
                (local.num_seconds_from_midnight() as i64) * 1000
                    + (local.nanosecond() / 1_000_000) as i64,
                n,
            ),
            'z' => zone_name(calendar.zone, date, locale, n >= 4),
            'Z' => match n {
                1..=3 => offset_string(offset, false, true, false),
                4 => gmt(offset, true),
                _ => {
                    if offset == 0 {
                        "Z".to_string()
                    } else {
                        offset_string(offset, true, true, true)
                    }
                }
            },
            'O' => gmt(offset, n >= 4),
            'v' => zone_name(calendar.zone, date, locale, n >= 4),
            'V' => match n {
                2 => zone_id(calendar.zone).to_string(),
                _ => gmt(offset, true),
            },
            'X' | 'x' => {
                if c == 'X' && offset == 0 {
                    "Z".to_string()
                } else {
                    match n {
                        1 => offset_string(offset, false, false, false),
                        2 => offset_string(offset, false, true, false),
                        3 => offset_string(offset, true, true, false),
                        4 => offset_string(offset, false, true, true),
                        _ => offset_string(offset, true, true, true),
                    }
                }
            }
            // Letters ICU doesn't define are kept as they are.
            _ => c.to_string().repeat(n),
        };
        out.push_str(&field);
    }
    out
}

fn weekday_name(
    symbols: &crate::locale::DateSymbols,
    wd0: usize,
    n: usize,
    standalone: bool,
) -> String {
    match n {
        4 => symbols.weekdays_wide[wd0],
        5 => symbols.weekdays_narrow[wd0],
        6 => symbols.weekdays_short[wd0],
        _ if standalone => symbols.weekdays_abbr_standalone[wd0],
        _ => symbols.weekdays_abbr[wd0],
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn fmt(date: &str, zone: &str, locale: &str, pattern: &str) -> String {
        let locale = Locale::new(locale);
        let calendar = Calendar::new(parse_time_zone(zone).unwrap(), &locale);
        format(at(date), &calendar, &locale, pattern, false)
    }

    #[test]
    fn patterns() {
        let t = "2026-01-31T10:15:00Z";
        assert_eq!(
            fmt(t, "UTC", "en_US", "EEEE, d MMMM y"),
            "Saturday, 31 January 2026"
        );
        assert_eq!(
            fmt(t, "UTC", "en_US", "EEE MMM d ''yy 'at' h:mm a"),
            "Sat Jan 31 '26 at 10:15 AM"
        );
        assert_eq!(
            fmt(t, "UTC", "en_US", "yyyy-MM-dd'T'HH:mm:ss.SSSXXX"),
            "2026-01-31T10:15:00.000Z"
        );
        assert_eq!(
            fmt(t, "Asia/Kolkata", "en_US", "HH:mm ZZZZZ z O zzzz"),
            "15:45 +05:30 GMT+5:30 GMT+5:30 India Standard Time"
        );
        assert_eq!(fmt(t, "Asia/Kolkata", "en_IN", "z"), "IST");
        assert_eq!(
            fmt(t, "America/New_York", "en_US", "h:mm a z"),
            "5:15 AM EST"
        );
        // Foundation resolves "UTC" to GMT; "Etc/UTC" keeps its own names.
        assert_eq!(
            fmt(t, "UTC", "en_US", "z Z VV zzzz"),
            "GMT +0000 GMT Greenwich Mean Time"
        );
        assert_eq!(
            fmt(t, "Etc/UTC", "en_US", "z VV zzzz"),
            "UTC Etc/UTC Coordinated Universal Time"
        );
        assert_eq!(
            fmt(t, "UTC", "en_US", "QQQ QQQQ D w W e c G"),
            "Q1 1st quarter 31 5 5 7 7 AD"
        );
        assert_eq!(
            fmt(t, "UTC", "de_DE", "EEEE, d. MMMM y | EEE | LLL | MMM"),
            "Samstag, 31. Januar 2026 | Sa. | Jan | Jan."
        );
        assert_eq!(fmt(t, "UTC", "de_DE", "w e"), "5 6"); // ISO week; Monday is day 1
        assert_eq!(
            fmt("2027-01-01T12:00:00Z", "UTC", "de_DE", "w Y"),
            "53 2026"
        );
        assert_eq!(fmt("2027-01-01T12:00:00Z", "UTC", "en_US", "w Y"), "1 2027");
        assert_eq!(
            fmt(t, "UTC", "fr_FR", "EEEE d MMMM y"),
            "samedi 31 janvier 2026"
        );
        assert_eq!(
            fmt(t, "UTC", "es_ES", "EEEE d 'de' MMMM"),
            "sábado 31 de enero"
        );
        assert_eq!(
            fmt("2026-01-31T00:05:00Z", "UTC", "en_US", "h K k H"),
            "12 0 24 0"
        );
    }

    #[test]
    fn styles() {
        let t = "2026-01-31T10:15:00Z";
        let style = |locale: &str, time: bool| {
            let locale = Locale::new(locale);
            let calendar = Calendar::new(Tz::UTC, &locale);
            format(at(t), &calendar, &locale, "", time)
        };
        assert_eq!(style("en_US", false), "Jan 31, 2026");
        assert_eq!(style("en_US", true), "10:15\u{202F}AM");
        assert_eq!(style("en_GB", false), "31 Jan 2026");
        assert_eq!(style("en_GB", true), "10:15");
        assert_eq!(style("en_IN", true), "10:15\u{202F}AM");
        assert_eq!(style("en_AU", true), "10:15\u{202F}am");
        assert_eq!(style("de_DE", false), "31.01.2026");
        assert_eq!(style("fr_FR", false), "31 janv. 2026");
        assert_eq!(style("es_ES", false), "31 ene 2026");
        assert_eq!(style("it_IT", false), "31 gen 2026");
        assert_eq!(style("pt_BR", false), "31 de jan. de 2026");
        assert_eq!(style("nl_NL", false), "31 jan 2026");
        assert_eq!(style("ja_JP", false), "Jan 31, 2026"); // documented fallback
    }

    #[test]
    fn iso() {
        let t = at("2026-01-31T10:15:00Z");
        assert_eq!(iso8601(t, Tz::UTC, true), "2026-01-31T10:15:00Z");
        assert_eq!(
            iso8601(t, parse_time_zone("Asia/Kolkata").unwrap(), true),
            "2026-01-31T15:45:00+05:30"
        );
        assert_eq!(
            iso8601(t, parse_time_zone("America/St_Johns").unwrap(), true),
            "2026-01-31T06:45:00-03:30"
        );
        assert_eq!(iso8601(t, Tz::UTC, false), "2026-01-31");
    }

    #[test]
    fn calendar_across_dst() {
        let ny = parse_time_zone("America/New_York").unwrap();
        let cal = Calendar::new(ny, &Locale::new("en_US"));
        // 2026-03-08 is the spring-forward day in New York: +1d keeps 10:15 local.
        let before = at("2026-03-07T15:15:00Z"); // 10:15 EST
        let next = cal
            .apply(DateShift::Add(Component::Day, 1), before)
            .unwrap();
        assert_eq!(
            cal.local(next).format("%Y-%m-%d %H:%M").to_string(),
            "2026-03-08 10:15"
        );
        assert_eq!(next, at("2026-03-08T14:15:00Z"));
        // +24h is elapsed time.
        let later = cal
            .apply(DateShift::Add(Component::Hour, 24), before)
            .unwrap();
        assert_eq!(cal.local(later).format("%H:%M").to_string(), "11:15");
        // The day of the change has 23 hours: its last second is 23:59:59 local.
        let end = cal.apply(DateShift::End(Component::Day), next).unwrap();
        assert_eq!(cal.local(end).format("%H:%M:%S").to_string(), "23:59:59");
        // A wall time skipped by the change moves forward by the gap.
        let early = at("2026-03-07T07:30:00Z"); // 02:30 EST
        let skipped = cal.apply(DateShift::Add(Component::Day, 1), early).unwrap();
        assert_eq!(cal.local(skipped).format("%H:%M").to_string(), "03:30");
    }

    #[test]
    fn current_zone_falls_back_to_a_valid_zone() {
        let _ = current_time_zone();
    }
}
