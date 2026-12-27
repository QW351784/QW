//! Pure formatting for the dock's clock: time/date patterns, locale names,
//! and the delay until the next minute.
//!
//! Ported from RustyFiles `rf-win/src/dock/clock.rs` (MIT). Reading Windows
//! locale formats, the system clock and additional time zones stays in the app.

#![forbid(unsafe_code)]

/// A moment of local time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockTime {
    /// Gregorian year.
    pub year: u16,
    /// Month, 1..=12.
    pub month: u8,
    /// Day of month, 1..=31.
    pub day: u8,
    /// Hour, 0..=23.
    pub hour: u8,
    /// Minute, 0..=59.
    pub minute: u8,
    /// Second, 0..=59.
    pub second: u8,
    /// Millisecond, 0..=999.
    pub millisecond: u16,
}

/// The two lines under each other in the island (time above, date below).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockLines {
    /// Formatted time line.
    pub time: String,
    /// Formatted date line.
    pub date: String,
}

/// A locale's clock formats plus its before/after-noon words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockFormats {
    /// Time pattern, e.g. `HH:mm`.
    pub time: String,
    /// Date pattern, e.g. `dd.MM.yyyy`.
    pub date: String,
    /// Morning marker.
    pub am: String,
    /// Afternoon/evening marker.
    pub pm: String,
}

impl Default for ClockFormats {
    /// What a machine without readable locale data shows: 24-hour time and day-first date.
    fn default() -> Self {
        Self {
            time: "HH:mm".into(),
            date: "dd.MM.yyyy".into(),
            am: "AM".into(),
            pm: "PM".into(),
        }
    }
}

/// Locale day-of-week and month names (Monday first, January first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleNames {
    /// Full weekday names, Monday..Sunday.
    pub days_full: [String; 7],
    /// Short weekday names, Monday..Sunday.
    pub days_short: [String; 7],
    /// Full month names, January..December.
    pub months_full: [String; 12],
    /// Short month names, January..December.
    pub months_short: [String; 12],
}

impl Default for LocaleNames {
    fn default() -> Self {
        Self {
            days_full: [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ]
            .map(String::from),
            days_short: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(String::from),
            months_full: [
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
            ]
            .map(String::from),
            months_short: [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ]
            .map(String::from),
        }
    }
}

/// Day of week for a Gregorian date, 0 = Monday .. 6 = Sunday (Sakamoto's algorithm).
pub fn weekday_mon0(year: u16, month: u8, day: u8) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = usize::from(month.clamp(1, 12));
    let d = i32::from(day.clamp(1, 31));
    let mut y = i32::from(year);
    if m < 3 {
        y -= 1;
    }
    let sun0 = (y + y / 4 - y / 100 + y / 400 + T[m - 1] + d).rem_euclid(7);
    usize::try_from((sun0 + 6) % 7).unwrap_or(0)
}

/// Fills a Windows time or date pattern without locale names; see [`format_pattern_named`].
pub fn format_pattern(pattern: &str, t: &ClockTime, am: &str, pm: &str) -> String {
    format_pattern_named(pattern, t, am, pm, None)
}

/// Fills a Windows time or date pattern.
///
/// Understood: `d dd` (day), `M MM` (month number), `y yy yyyy` (year),
/// `h hh` (12-hour clock), `H HH` (24-hour clock), `m mm`, `s ss`, `t tt`
/// and `'quoted text'`. With `names`, `ddd`/`dddd` and `MMM`/`MMMM` resolve
/// weekday and month names; without them those tokens fall back to numbers.
pub fn format_pattern_named(
    pattern: &str,
    t: &ClockTime,
    am: &str,
    pm: &str,
    names: Option<&LocaleNames>,
) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            continue;
        }
        if !matches!(c, 'd' | 'M' | 'y' | 'h' | 'H' | 'm' | 's' | 't') {
            out.push(c);
            i += 1;
            continue;
        }
        let mut n = 1;
        while chars.get(i + n) == Some(&c) {
            n += 1;
        }
        let hour12 = if t.hour.is_multiple_of(12) {
            12
        } else {
            t.hour % 12
        };
        let two = |v: u32| format!("{v:02}");
        match c {
            'd' => match (n, names) {
                (1, _) => out.push_str(&t.day.to_string()),
                (3, Some(ln)) => out.push_str(&ln.days_short[weekday_mon0(t.year, t.month, t.day)]),
                (4.., Some(ln)) => {
                    out.push_str(&ln.days_full[weekday_mon0(t.year, t.month, t.day)]);
                }
                _ => out.push_str(&two(u32::from(t.day))),
            },
            'M' => match (n, names) {
                (1, _) => out.push_str(&t.month.to_string()),
                (3, Some(ln)) => {
                    out.push_str(&ln.months_short[usize::from(t.month.clamp(1, 12)) - 1]);
                }
                (4.., Some(ln)) => {
                    out.push_str(&ln.months_full[usize::from(t.month.clamp(1, 12)) - 1]);
                }
                _ => out.push_str(&two(u32::from(t.month))),
            },
            'y' => match n {
                1 => out.push_str(&(t.year % 100).to_string()),
                2 => out.push_str(&two(u32::from(t.year % 100))),
                _ => {
                    let mut y = t.year.to_string();
                    while y.len() < 4 {
                        y.insert(0, '0');
                    }
                    out.push_str(&y);
                }
            },
            'h' => out.push_str(&if n == 1 {
                hour12.to_string()
            } else {
                two(u32::from(hour12))
            }),
            'H' => out.push_str(&if n == 1 {
                t.hour.to_string()
            } else {
                two(u32::from(t.hour))
            }),
            'm' => out.push_str(&if n == 1 {
                t.minute.to_string()
            } else {
                two(u32::from(t.minute))
            }),
            's' => out.push_str(&if n == 1 {
                t.second.to_string()
            } else {
                two(u32::from(t.second))
            }),
            't' => {
                let word = if t.hour < 12 { am } else { pm };
                if n == 1 {
                    out.extend(word.chars().next());
                } else {
                    out.push_str(word);
                }
            }
            _ => {}
        }
        i += n;
    }
    out
}

/// The two formatted lines for a moment and a locale's formats.
pub fn lines(t: &ClockTime, f: &ClockFormats) -> ClockLines {
    ClockLines {
        time: format_pattern(&f.time, t, &f.am, &f.pm),
        date: format_pattern(&f.date, t, &f.am, &f.pm),
    }
}

/// Milliseconds until the minute changes (at least 1 ms).
pub fn ms_until_next_minute(t: &ClockTime) -> u32 {
    let into = u32::from(t.second) * 1000 + u32::from(t.millisecond);
    (60_000 - into.min(59_999)).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u8, m: u8) -> ClockTime {
        ClockTime {
            year: 2026,
            month: 11,
            day: 12,
            hour: h,
            minute: m,
            second: 7,
            millisecond: 250,
        }
    }

    fn tr() -> ClockFormats {
        ClockFormats {
            time: "HH:mm".into(),
            date: "dd.MM.yyyy".into(),
            am: "ÖÖ".into(),
            pm: "ÖS".into(),
        }
    }

    fn us() -> ClockFormats {
        ClockFormats {
            time: "h:mm tt".into(),
            date: "M/d/yyyy".into(),
            am: "AM".into(),
            pm: "PM".into(),
        }
    }

    #[test]
    fn a_12_hour_clock_keeps_its_am_pm_with_the_seconds() {
        let t = ClockTime {
            year: 2026,
            month: 11,
            day: 12,
            hour: 14,
            minute: 5,
            second: 7,
            millisecond: 0,
        };
        let f = ClockFormats {
            time: crate::calendar::with_seconds(&us().time),
            ..us()
        };
        assert_eq!(lines(&t, &f).time, "2:05:07 PM");
    }

    #[test]
    fn turkish_formats() {
        let l = lines(&at(14, 5), &tr());
        assert_eq!(l.time, "14:05");
        assert_eq!(l.date, "12.11.2026");
        assert_eq!(lines(&at(0, 9), &tr()).time, "00:09");
    }

    #[test]
    fn us_formats_use_the_12_hour_clock() {
        assert_eq!(lines(&at(14, 5), &us()).time, "2:05 PM");
        assert_eq!(lines(&at(14, 5), &us()).date, "11/12/2026");
        assert_eq!(lines(&at(0, 30), &us()).time, "12:30 AM");
        assert_eq!(lines(&at(12, 0), &us()).time, "12:00 PM");
        assert_eq!(lines(&at(9, 0), &us()).time, "9:00 AM");
    }

    #[test]
    fn other_patterns() {
        let t = at(7, 3);
        assert_eq!(format_pattern("yyyy-MM-dd", &t, "AM", "PM"), "2026-11-12");
        assert_eq!(format_pattern("d.M.yy", &t, "AM", "PM"), "12.11.26");
        assert_eq!(format_pattern("hh:mm t", &t, "AM", "PM"), "07:03 A");
        assert_eq!(format_pattern("H.mm.ss", &t, "AM", "PM"), "7.03.07");
        assert_eq!(
            format_pattern("HH 'saat' mm 'dk'", &t, "AM", "PM"),
            "07 saat 03 dk"
        );
        assert_eq!(format_pattern("'it''s' H", &t, "AM", "PM"), "it's 7");
        assert_eq!(format_pattern("d MMM yyyy", &t, "AM", "PM"), "12 11 2026");
        assert_eq!(format_pattern("", &t, "AM", "PM"), "");
        assert_eq!(
            format_pattern("dd/MM/yyyy", &ClockTime { year: 987, ..t }, "AM", "PM"),
            "12/11/0987"
        );
    }

    #[test]
    fn next_change_is_at_the_next_minute() {
        assert_eq!(ms_until_next_minute(&at(1, 1)), 60_000 - 7_250);
        let end = ClockTime {
            second: 59,
            millisecond: 999,
            ..at(1, 1)
        };
        assert_eq!(ms_until_next_minute(&end), 1);
        let start = ClockTime {
            second: 0,
            millisecond: 0,
            ..at(1, 1)
        };
        assert_eq!(ms_until_next_minute(&start), 60_000);
    }

    #[test]
    fn the_defaults_are_sane() {
        let l = lines(&at(8, 8), &ClockFormats::default());
        assert_eq!((l.time.as_str(), l.date.as_str()), ("08:08", "12.11.2026"));
    }

    #[test]
    fn named_patterns_resolve_weekday_and_month_names() {
        let names = LocaleNames::default();
        let t = at(14, 5);
        assert_eq!(weekday_mon0(2026, 11, 12), 3);
        assert_eq!(weekday_mon0(2026, 12, 9), 2);
        assert_eq!(weekday_mon0(2024, 2, 29), 3);
        let dec9 = ClockTime {
            year: 2026,
            month: 12,
            day: 9,
            ..t
        };
        assert_eq!(
            format_pattern_named("ddd, MMMM d, yyyy", &dec9, "AM", "PM", Some(&names)),
            "Wed, December 9, 2026"
        );
        assert_eq!(
            format_pattern_named("ddd, d MMM yyyy", &t, "AM", "PM", Some(&names)),
            "Thu, 12 Nov 2026"
        );
        assert_eq!(
            format_pattern_named("dddd, MMMM dd", &t, "AM", "PM", Some(&names)),
            "Thursday, November 12"
        );
        assert_eq!(
            format_pattern_named("'ddd' MMM", &t, "AM", "PM", Some(&names)),
            "ddd Nov"
        );
    }
}
