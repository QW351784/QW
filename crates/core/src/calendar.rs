//! Calendar date arithmetic and month-grid logic for the dock clock panel.
//!
//! Ported from RustyFiles `rf-win/src/dock/calendar.rs` (MIT). Windows locale-name
//! lookups for arbitrary locales and system settings stay in the app; the fixed
//! Turkish/English/Spanish tables and all date/keyboard arithmetic are pure.

#![forbid(unsafe_code)]

/// The first year the panel goes to.
pub const MIN_YEAR: i32 = 1900;
/// The last year the panel goes to.
pub const MAX_YEAR: i32 = 2100;

/// The language of the built-in month and weekday name tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// Turkish names.
    Tr,
    /// English names.
    En,
    /// Spanish names.
    Es,
}

/// A day of the calendar (proleptic Gregorian).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    /// Year.
    pub year: i32,
    /// Month, 1..=12.
    pub month: u8,
    /// Day of month, 1..=31.
    pub day: u8,
}

/// Whether `year` is a Gregorian leap year.
pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Number of days in `month` of `year`; 0 for an impossible month.
pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count (the inverse of [`days_from_civil`]).
pub fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u8::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u8::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let year = i32::try_from(yoe + era * 400 + i64::from(month <= 2)).unwrap_or(1970);
    (year, month, day)
}

impl Date {
    /// The date, or `None` when the month or the day does not exist.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        ((1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month))
            .then_some(Self { year, month, day })
    }

    /// The first date of the panel range.
    pub fn first() -> Self {
        Self {
            year: MIN_YEAR,
            month: 1,
            day: 1,
        }
    }

    /// The last date of the panel range.
    pub fn last() -> Self {
        Self {
            year: MAX_YEAR,
            month: 12,
            day: 31,
        }
    }

    /// Days since 1970-01-01.
    pub fn days(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// The date `days` days after 1970-01-01.
    pub fn from_days(days: i64) -> Self {
        let (year, month, day) = civil_from_days(days);
        Self { year, month, day }
    }

    /// Weekday, 0 = Monday .. 6 = Sunday.
    pub fn weekday(self) -> u8 {
        u8::try_from((self.days() + 3).rem_euclid(7)).unwrap_or(0)
    }

    /// The date `n` days later, held inside [`MIN_YEAR`]..=[`MAX_YEAR`].
    #[must_use]
    pub fn add_days(self, n: i64) -> Self {
        Self::from_days(self.days() + n).clamped()
    }

    /// The same day `n` months later, clamped to the month length and panel years.
    #[must_use]
    pub fn add_months(self, n: i32) -> Self {
        let index = self.year * 12 + i32::from(self.month) - 1 + n;
        let (year, month) = (
            index.div_euclid(12),
            u8::try_from(index.rem_euclid(12) + 1).unwrap_or(1),
        );
        let day = self.day.min(days_in_month(year, month));
        Self { year, month, day }.clamped()
    }

    /// Held inside [`MIN_YEAR`]..=[`MAX_YEAR`].
    #[must_use]
    pub fn clamped(self) -> Self {
        if self < Self::first() {
            Self::first()
        } else if self > Self::last() {
            Self::last()
        } else {
            self
        }
    }
}

/// One day of the month grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The date of this cell.
    pub date: Date,
    /// Whether the day belongs to the displayed month.
    pub in_month: bool,
    /// Whether the day is today.
    pub today: bool,
}

/// Six rows of seven days.
pub type Grid = [[Cell; 7]; 6];

/// ISO week number of a grid row, decided by the row's Thursday.
pub fn row_iso_week(row: &[Cell; 7]) -> u8 {
    let col = (3 + 7 - row[0].date.weekday()) % 7;
    let thursday = row[usize::from(col)].date;
    let since_january = thursday.days() - days_from_civil(thursday.year, 1, 1);
    u8::try_from(since_january / 7 + 1).unwrap_or(1)
}

/// Builds a six-by-seven grid for `month`; `first_dow` is 0 Monday .. 6 Sunday.
pub fn month_grid(year: i32, month: u8, first_dow: u8, today: Option<Date>) -> Grid {
    let month = month.clamp(1, 12);
    let first = Date {
        year,
        month,
        day: 1,
    };
    let back = i64::from((first.weekday() + 7 - first_dow % 7) % 7);
    let start = first.days() - back;
    std::array::from_fn(|row| {
        std::array::from_fn(|col| {
            let date = Date::from_days(start + i64::try_from(row * 7 + col).unwrap_or(0));
            Cell {
                date,
                in_month: date.year == year && date.month == month,
                today: today == Some(date),
            }
        })
    })
}

/// Windows' first day of week as 0..=6; other text is Monday.
pub fn parse_first_dow(text: &str) -> u8 {
    text.trim()
        .parse::<u8>()
        .ok()
        .filter(|n| *n <= 6)
        .unwrap_or(0)
}

/// Weekday numbers of the columns when a week starts on `first_dow`.
pub fn column_weekdays(first_dow: u8) -> [u8; 7] {
    std::array::from_fn(|i| (first_dow % 7 + u8::try_from(i).unwrap_or(0)) % 7)
}

const MONTHS_TR: [&str; 12] = [
    "Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim",
    "Kasım", "Aralık",
];
const MONTHS_EN: [&str; 12] = [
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
const DAYS_TR: [&str; 7] = [
    "Pazartesi",
    "Salı",
    "Çarşamba",
    "Perşembe",
    "Cuma",
    "Cumartesi",
    "Pazar",
];
const DAYS_EN: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const DAYS_SHORT_TR: [&str; 7] = ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"];
const DAYS_SHORT_EN: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const MONTHS_ES: [&str; 12] = [
    "Enero",
    "Febrero",
    "Marzo",
    "Abril",
    "Mayo",
    "Junio",
    "Julio",
    "Agosto",
    "Septiembre",
    "Octubre",
    "Noviembre",
    "Diciembre",
];
const DAYS_ES: [&str; 7] = [
    "Lunes",
    "Martes",
    "Miércoles",
    "Jueves",
    "Viernes",
    "Sábado",
    "Domingo",
];
const DAYS_SHORT_ES: [&str; 7] = ["Lu", "Ma", "Mi", "Ju", "Vi", "Sá", "Do"];

/// A month's name (1 January .. 12 December); an impossible number gives an empty name.
pub fn month_name(month: u8, lang: Lang) -> &'static str {
    let table = match lang {
        Lang::Tr => &MONTHS_TR,
        Lang::Es => &MONTHS_ES,
        Lang::En => &MONTHS_EN,
    };
    table
        .get(usize::from(month).wrapping_sub(1))
        .copied()
        .unwrap_or("")
}

/// A weekday's name (0 Monday .. 6 Sunday).
pub fn day_name(weekday: u8, lang: Lang) -> &'static str {
    let table = match lang {
        Lang::Tr => &DAYS_TR,
        Lang::Es => &DAYS_ES,
        Lang::En => &DAYS_EN,
    };
    table.get(usize::from(weekday)).copied().unwrap_or("")
}

/// A weekday's short head (0 Monday .. 6 Sunday).
pub fn day_short(weekday: u8, lang: Lang) -> &'static str {
    let table = match lang {
        Lang::Tr => &DAYS_SHORT_TR,
        Lang::Es => &DAYS_SHORT_ES,
        Lang::En => &DAYS_SHORT_EN,
    };
    table.get(usize::from(weekday)).copied().unwrap_or("")
}

/// The title over the grid, e.g. `Kasım 2026` or `November 2026`.
pub fn month_title(year: i32, month: u8, lang: Lang) -> String {
    format!("{} {}", month_name(month, lang), year)
}

/// Long date text for the panel heading.
pub fn long_date(d: Date, lang: Lang) -> String {
    match lang {
        Lang::Tr => format!(
            "{} {} {} {}",
            d.day,
            month_name(d.month, lang),
            d.year,
            day_name(d.weekday(), lang)
        ),
        Lang::En => format!(
            "{}, {} {}, {}",
            day_name(d.weekday(), lang),
            month_name(d.month, lang),
            d.day,
            d.year
        ),
        Lang::Es => format!(
            "{}, {} de {} de {}",
            day_name(d.weekday(), lang),
            d.day,
            month_name(d.month, lang).to_lowercase(),
            d.year
        ),
    }
}

/// Keys the calendar grid answers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Previous day.
    Left,
    /// Next day.
    Right,
    /// Previous week.
    Up,
    /// Next week.
    Down,
    /// Previous month.
    PageUp,
    /// Next month.
    PageDown,
    /// Jump to today.
    Home,
}

impl Key {
    /// Parses a lowercase key name such as `pagedown`; unknown names return `None`.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            "pageup" => Self::PageUp,
            "pagedown" => Self::PageDown,
            "home" => Self::Home,
            _ => return None,
        })
    }
}

/// Where a key moves the selected day, held inside the panel years.
pub fn key_target(chosen: Date, key: Key, today: Date) -> Date {
    match key {
        Key::Left => chosen.add_days(-1),
        Key::Right => chosen.add_days(1),
        Key::Up => chosen.add_days(-7),
        Key::Down => chosen.add_days(7),
        Key::PageUp => chosen.add_months(-1),
        Key::PageDown => chosen.add_months(1),
        Key::Home => today.clamped(),
    }
}

/// Adds seconds to a short Windows time pattern, preserving its 12/24-hour clock.
pub fn with_seconds(pattern: &str) -> String {
    if pattern.contains('s') {
        return pattern.to_string();
    }
    let Some(at) = pattern.find("mm") else {
        return "HH:mm:ss".to_string();
    };
    let sep: String = pattern[..at]
        .chars()
        .rev()
        .take_while(|c| !c.is_alphabetic())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let sep = if sep.is_empty() { ":" } else { sep.as_str() };
    let end = at + 2;
    format!("{}{sep}ss{}", &pattern[..end], &pattern[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u8, day: u8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn leap_years_follow_the_gregorian_rule() {
        for (y, leap) in [
            (1900, false),
            (1904, true),
            (2000, true),
            (2024, true),
            (2026, false),
            (2028, true),
            (2100, false),
        ] {
            assert_eq!(is_leap(y), leap, "{y}");
            assert_eq!(days_in_month(y, 2), if leap { 29 } else { 28 }, "{y}");
        }
        assert_eq!(
            [1, 3, 4, 6, 11, 12].map(|m| days_in_month(2026, m)),
            [31, 31, 30, 30, 30, 31]
        );
        assert_eq!(days_in_month(2026, 0), 0);
        assert_eq!(days_in_month(2026, 13), 0);
    }

    #[test]
    fn dates_that_do_not_exist_are_refused() {
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(2026, 2, 29).is_none());
        assert!(Date::new(1900, 2, 29).is_none());
        assert!(Date::new(2026, 4, 31).is_none());
        assert!(Date::new(2026, 0, 1).is_none());
        assert!(Date::new(2026, 12, 0).is_none());
    }

    #[test]
    fn the_day_count_and_the_weekday_are_exact_across_the_whole_range() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(d(1970, 1, 1).weekday(), 3);
        assert_eq!(d(1900, 1, 1).weekday(), 0);
        assert_eq!(d(2000, 1, 1).weekday(), 5);
        assert_eq!(d(2026, 11, 12).weekday(), 3);
        assert_eq!(d(2100, 12, 31).weekday(), 4);
        assert_eq!(d(2024, 2, 29).weekday(), 3);
        let (mut day, mut wd) = (Date::first().days(), Date::first().weekday());
        let end = Date::last().days();
        while day <= end {
            let date = Date::from_days(day);
            assert_eq!(date.days(), day);
            assert_eq!(date.weekday(), wd);
            assert_eq!(Date::new(date.year, date.month, date.day), Some(date));
            day += 1;
            wd = (wd + 1) % 7;
        }
    }

    #[test]
    fn days_and_months_are_added_and_held_inside_the_panels_years() {
        assert_eq!(d(2026, 11, 30).add_days(1), d(2026, 12, 1));
        assert_eq!(d(2026, 1, 1).add_days(-1), d(2025, 12, 31));
        assert_eq!(d(2024, 2, 28).add_days(1), d(2024, 2, 29));
        assert_eq!(d(2026, 2, 28).add_days(1), d(2026, 3, 1));
        assert_eq!(d(2026, 3, 31).add_months(1), d(2026, 4, 30));
        assert_eq!(d(2024, 1, 31).add_months(1), d(2024, 2, 29));
        assert_eq!(d(2026, 12, 15).add_months(1), d(2027, 1, 15));
        assert_eq!(d(2026, 1, 15).add_months(-1), d(2025, 12, 15));
        assert_eq!(d(2026, 11, 12).add_months(-23), d(2024, 12, 12));
        assert_eq!(d(1900, 1, 1).add_days(-1), d(1900, 1, 1));
        assert_eq!(d(1900, 1, 20).add_months(-1), d(1900, 1, 1));
        assert_eq!(d(2100, 12, 31).add_days(1), d(2100, 12, 31));
        assert_eq!(d(2100, 12, 5).add_months(1), d(2100, 12, 31));
    }

    #[test]
    fn a_grid_is_six_rows_of_seven_starting_on_the_first_day_of_the_week() {
        let g = month_grid(2026, 11, 0, None);
        assert_eq!(g[0][0].date, d(2026, 10, 26));
        assert!(!g[0][0].in_month);
        assert_eq!(g[0][6].date, d(2026, 11, 1));
        assert!(g[0][6].in_month);
        let g = month_grid(2026, 11, 6, None);
        assert_eq!(g[0][0].date, d(2026, 11, 1));
        assert!(g[0][0].in_month);
        assert_eq!(g[5][6].date, d(2026, 12, 12));
        for first in 0..7 {
            let g = month_grid(2026, 2, first, None);
            let flat: Vec<Date> = g.iter().flatten().map(|c| c.date).collect();
            assert_eq!(flat.len(), 42);
            assert!(
                flat.windows(2).all(|w| w[1].days() == w[0].days() + 1),
                "first day {first}"
            );
            for (i, wd) in column_weekdays(first).into_iter().enumerate() {
                assert_eq!(g[0][i].date.weekday(), wd, "first day {first}, column {i}");
            }
            assert_eq!(g.iter().flatten().filter(|c| c.in_month).count(), 28);
        }
    }

    #[test]
    fn leap_february_and_the_month_lengths_show_in_the_grid() {
        let in_month = |y, m| {
            month_grid(y, m, 0, None)
                .iter()
                .flatten()
                .filter(|c| c.in_month)
                .count()
        };
        assert_eq!(in_month(2024, 2), 29);
        assert_eq!(in_month(2023, 2), 28);
        assert_eq!(in_month(1900, 2), 28);
        assert_eq!(in_month(2000, 2), 29);
        assert_eq!(in_month(2100, 2), 28);
        for m in 1..=12 {
            assert_eq!(
                in_month(2026, m),
                usize::from(days_in_month(2026, m)),
                "month {m}"
            );
        }
    }

    #[test]
    fn iso_weeks_follow_the_rows_thursday_across_new_year() {
        let weeks = |y, m, start| month_grid(y, m, start, None).each_ref().map(row_iso_week);
        assert_eq!(weeks(2026, 12, 0), [49, 50, 51, 52, 53, 1]);
        assert_eq!(weeks(2027, 1, 6), [53, 1, 2, 3, 4, 5]);
        assert_eq!(weeks(2024, 12, 0), [48, 49, 50, 51, 52, 1]);
        for start in 0..7 {
            let grid = month_grid(2021, 1, start, None);
            let row = grid
                .iter()
                .find(|row| row.iter().any(|c| c.date == d(2021, 1, 7)))
                .unwrap();
            assert_eq!(row_iso_week(row), 1, "first day {start}");
        }
    }

    #[test]
    fn the_grid_marks_today_once_and_only_in_its_own_cell() {
        let today = d(2026, 11, 12);
        let g = month_grid(2026, 11, 0, Some(today));
        let marked: Vec<&Cell> = g.iter().flatten().filter(|c| c.today).collect();
        assert_eq!(marked.len(), 1);
        assert_eq!(marked[0].date, today);
        assert!(marked[0].in_month);
        let g = month_grid(2026, 10, 0, Some(d(2026, 11, 3)));
        assert_eq!(g.iter().flatten().filter(|c| c.today).count(), 1);
        assert!(!g.iter().flatten().find(|c| c.today).unwrap().in_month);
        assert_eq!(
            month_grid(2025, 3, 0, Some(today))
                .iter()
                .flatten()
                .filter(|c| c.today)
                .count(),
            0
        );
        assert_eq!(
            month_grid(2026, 11, 0, None)
                .iter()
                .flatten()
                .filter(|c| c.today)
                .count(),
            0
        );
    }

    #[test]
    fn the_ends_of_the_range_make_a_grid_with_dimmed_days_outside_the_years() {
        let g = month_grid(1900, 1, 0, None);
        assert_eq!(g[0][0].date, d(1900, 1, 1));
        let g = month_grid(1900, 1, 6, None);
        assert_eq!(g[0][0].date, d(1899, 12, 31));
        assert!(!g[0][0].in_month);
        let g = month_grid(2100, 12, 0, None);
        assert_eq!(g.iter().flatten().filter(|c| c.in_month).count(), 31);
        assert_eq!(g[5][6].date.year, 2101);
        assert_eq!(month_grid(2026, 0, 0, None)[1][0].date.year, 2026);
    }

    #[test]
    fn the_first_day_of_the_week_is_read_as_windows_writes_it() {
        assert_eq!(parse_first_dow("0"), 0);
        assert_eq!(parse_first_dow("6"), 6);
        assert_eq!(parse_first_dow(" 3 "), 3);
        assert_eq!(parse_first_dow("7"), 0);
        assert_eq!(parse_first_dow(""), 0);
        assert_eq!(parse_first_dow("x"), 0);
        for first in 0..7 {
            let heads = column_weekdays(first);
            assert_eq!(heads[0], first);
            let mut sorted = heads;
            sorted.sort_unstable();
            assert_eq!(sorted, [0, 1, 2, 3, 4, 5, 6]);
        }
        assert_eq!(column_weekdays(0), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(column_weekdays(6), [6, 0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_names_are_turkish_english_or_spanish() {
        assert_eq!(month_name(11, Lang::Tr), "Kasım");
        assert_eq!(month_name(11, Lang::En), "November");
        assert_eq!(month_name(1, Lang::Tr), "Ocak");
        assert_eq!(month_name(8, Lang::Tr), "Ağustos");
        assert_eq!(month_name(0, Lang::En), "");
        assert_eq!(month_name(13, Lang::Tr), "");
        assert_eq!(day_name(0, Lang::Tr), "Pazartesi");
        assert_eq!(day_name(6, Lang::Tr), "Pazar");
        assert_eq!(day_name(3, Lang::En), "Thursday");
        assert_eq!(day_name(7, Lang::En), "");
        assert_eq!(day_short(0, Lang::Tr), "Pt");
        assert_eq!(day_short(2, Lang::Tr), "Ça");
        assert_eq!(day_short(6, Lang::En), "Su");
        for lang in [Lang::Tr, Lang::En, Lang::Es] {
            for m in 1..=12 {
                assert!(!month_name(m, lang).is_empty());
            }
            for w in 0..7 {
                assert!(!day_name(w, lang).is_empty() && !day_short(w, lang).is_empty());
            }
        }
        assert_eq!(month_title(2026, 11, Lang::Tr), "Kasım 2026");
        assert_eq!(month_title(2026, 11, Lang::En), "November 2026");
        assert_eq!(
            long_date(d(2026, 11, 12), Lang::Tr),
            "12 Kasım 2026 Perşembe"
        );
        assert_eq!(
            long_date(d(2026, 11, 12), Lang::En),
            "Thursday, November 12, 2026"
        );
        assert_eq!(
            long_date(d(2024, 2, 29), Lang::En),
            "Thursday, February 29, 2024"
        );
        assert_eq!(
            long_date(d(2026, 12, 6), Lang::Es),
            "Domingo, 6 de diciembre de 2026"
        );
        assert_eq!(month_title(2026, 12, Lang::Es), "Diciembre 2026");
        assert_eq!(day_short(6, Lang::Es), "Do");
    }

    #[test]
    fn the_keys_move_a_day_a_week_a_month_or_to_today() {
        let today = d(2026, 11, 12);
        let at = |from, key| key_target(from, key, today);
        let c = d(2026, 3, 31);
        assert_eq!(at(c, Key::Left), d(2026, 3, 30));
        assert_eq!(at(c, Key::Right), d(2026, 4, 1));
        assert_eq!(at(c, Key::Up), d(2026, 3, 24));
        assert_eq!(at(c, Key::Down), d(2026, 4, 7));
        assert_eq!(at(c, Key::PageDown), d(2026, 4, 30));
        assert_eq!(at(c, Key::PageUp), d(2026, 2, 28));
        assert_eq!(at(c, Key::Home), today);
        assert_eq!(at(d(1900, 1, 1), Key::Left), d(1900, 1, 1));
        assert_eq!(at(d(2100, 12, 31), Key::Right), d(2100, 12, 31));
        assert_eq!(at(d(2100, 12, 31), Key::PageDown), d(2100, 12, 31));
        assert_eq!(Key::from_name("pagedown"), Some(Key::PageDown));
        assert_eq!(Key::from_name("home"), Some(Key::Home));
        assert_eq!(Key::from_name("enter"), None);
    }

    #[test]
    fn seconds_are_added_to_a_short_pattern_keeping_its_clock() {
        assert_eq!(with_seconds("H:mm"), "H:mm:ss");
        assert_eq!(with_seconds("HH:mm"), "HH:mm:ss");
        assert_eq!(with_seconds("h:mm tt"), "h:mm:ss tt");
        assert_eq!(with_seconds("tt h:mm"), "tt h:mm:ss");
        assert_eq!(with_seconds("HH.mm"), "HH.mm.ss");
        assert_eq!(with_seconds("HH:mm:ss"), "HH:mm:ss");
        assert_eq!(with_seconds("h:mm:ss tt"), "h:mm:ss tt");
        assert_eq!(with_seconds(""), "HH:mm:ss");
        assert_eq!(with_seconds("H"), "HH:mm:ss");
    }
}
