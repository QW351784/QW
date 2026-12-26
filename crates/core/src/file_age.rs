//! The short text of the age column: how long ago an item last changed
//! (`"<1 min"`, `"5 min"`, `"3 h"`, `"2 d"`, `"6 mo"`, `"1 y"`).
//!
//! Ported from RustyFiles `rf-app/src/folder_view/file_age.rs` (MIT).

#![forbid(unsafe_code)]

/// The label for an age in whole minutes. Units are the same in every language.
pub fn label(minutes: u64) -> String {
    const HOUR: u64 = 60;
    const DAY: u64 = 24 * HOUR;
    const MONTH: u64 = 30 * DAY;
    const YEAR: u64 = 365 * DAY;
    match minutes {
        0 => "<1 min".into(),
        m if m < HOUR => format!("{m} min"),
        m if m < DAY => format!("{} h", m / HOUR),
        m if m < 2 * MONTH => format!("{} d", m / DAY),
        // Months up to two years: "1 y" would stand for anything from twelve to twenty-three months.
        m if m < 2 * YEAR => format!("{} mo", m / MONTH),
        m => format!("{} y", m / YEAR),
    }
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn the_label_changes_unit_at_the_boundaries() {
        assert_eq!(label(0), "<1 min");
        assert_eq!(label(59), "59 min");
        assert_eq!(label(60), "1 h");
        assert_eq!(label(24 * 60), "1 d");
        assert_eq!(label(59 * 24 * 60), "59 d");
        assert_eq!(label(60 * 24 * 60), "2 mo");
        assert_eq!(label(365 * 24 * 60), "12 mo");
        assert_eq!(label(2 * 365 * 24 * 60), "2 y");
    }
}
