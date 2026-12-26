//! USB drives that were force-stopped and left the active drive list: kept in memory so the sidebar
//! can show a greyed row with a Reconnect button until the drive is brought back or appears in the
//! active list again.
//!
//! Ported from RustyFiles `rf-app/src/stopped_drives.rs` (MIT). GPUI global storage and the
//! Windows device re-enable helper stay in the app; this module owns the state rules.

#![forbid(unsafe_code)]

/// A USB drive that was force-stopped: its letter and label for the sidebar row, and the USB
/// parent's device instance id needed to enable it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoppedDrive {
    /// Drive letter, kept upper case.
    pub letter: char,
    /// Volume label shown in the sidebar.
    pub label: String,
    /// Device instance id of the USB parent to re-enable.
    pub device_id: String,
}

/// The stopped drives in the order they were stopped, and which letter is being reconnected right
/// now (one at a time).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoppedDrives {
    /// Stopped drives, in the order they were stopped.
    pub drives: Vec<StoppedDrive>,
    /// Letter currently being reconnected, if any.
    pub busy: Option<char>,
}

impl StoppedDrives {
    /// An empty stopped-drive list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a stopped drive, replacing any existing entry with the same letter while keeping the
    /// original position. Letters are normalized to upper case.
    pub fn add_drive(&mut self, mut drive: StoppedDrive) {
        drive.letter = drive.letter.to_ascii_uppercase();
        if let Some(existing) = self.drives.iter_mut().find(|d| d.letter == drive.letter) {
            *existing = drive;
        } else {
            self.drives.push(drive);
        }
    }

    /// Removes the stopped drive of `letter`, clearing `busy` when it was that letter.
    pub fn remove_letter(&mut self, letter: char) -> Option<StoppedDrive> {
        let letter = letter.to_ascii_uppercase();
        let ix = self.drives.iter().position(|d| d.letter == letter)?;
        let removed = self.drives.remove(ix);
        if self.busy == Some(letter) {
            self.busy = None;
        }
        Some(removed)
    }

    /// Drops every stopped drive whose letter is among `active` (the drive is back in the active
    /// list: replugged or reconnected), and clears `busy` when its drive is no longer stopped.
    pub fn retain_present_letters(&mut self, active: &[char]) {
        let active: Vec<char> = active.iter().map(char::to_ascii_uppercase).collect();
        let before = self.drives.len();
        self.drives.retain(|d| !active.contains(&d.letter));
        if self.drives.len() != before
            && self
                .busy
                .is_some_and(|l| !self.drives.iter().any(|d| d.letter == l))
        {
            self.busy = None;
        }
    }

    /// Sets or clears the drive letter being reconnected; stored upper case.
    pub fn set_busy_letter(&mut self, busy: Option<char>) {
        self.busy = busy.map(|l| l.to_ascii_uppercase());
    }

    /// Whether `letter` is currently in the stopped list (case-insensitive).
    #[must_use]
    pub fn is_stopped_letter(&self, letter: char) -> bool {
        let letter = letter.to_ascii_uppercase();
        self.drives.iter().any(|d| d.letter == letter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(letter: char, label: &str) -> StoppedDrive {
        StoppedDrive {
            letter,
            label: label.to_string(),
            device_id: format!("USB\\VID_1\\{letter}"),
        }
    }

    #[test]
    fn adding_a_letter_twice_replaces_it_and_keeps_the_order() {
        let mut s = StoppedDrives::default();
        s.add_drive(drive('E', "ONE"));
        s.add_drive(drive('F', "TWO"));
        s.add_drive(StoppedDrive {
            letter: 'e',
            label: "NEW".into(),
            device_id: "USB\\VID_2\\E".into(),
        });
        assert_eq!(
            s.drives,
            vec![
                StoppedDrive {
                    letter: 'E',
                    label: "NEW".into(),
                    device_id: "USB\\VID_2\\E".into()
                },
                drive('F', "TWO")
            ]
        );
        assert!(s.is_stopped_letter('E'));
        assert!(!s.is_stopped_letter('G'));
        assert!(s.is_stopped_letter('e'));
    }

    #[test]
    fn an_active_drive_clears_its_stopped_entry_and_busy_state() {
        let mut s = StoppedDrives::default();
        s.add_drive(drive('E', "ONE"));
        s.add_drive(drive('F', "TWO"));
        s.set_busy_letter(Some('e'));
        assert_eq!(s.busy, Some('E'));
        // an unrelated active letter leaves the stopped list and busy alone
        s.retain_present_letters(&['C']);
        assert_eq!(s.drives.len(), 2);
        assert_eq!(s.busy, Some('E'));
        // E is active again: its stopped row goes and busy is cleared
        s.retain_present_letters(&['C', 'e']);
        assert_eq!(s.drives, vec![drive('F', "TWO")]);
        assert_eq!(s.busy, None);
    }

    #[test]
    fn removing_a_drive_clears_busy_only_for_that_letter() {
        let mut s = StoppedDrives::default();
        s.add_drive(drive('E', "ONE"));
        s.add_drive(drive('F', "TWO"));
        s.set_busy_letter(Some('E'));
        assert!(s.remove_letter('G').is_none());
        assert_eq!(s.busy, Some('E'));
        assert_eq!(s.remove_letter('E'), Some(drive('E', "ONE")));
        assert_eq!(s.busy, None);
        s.set_busy_letter(Some('F'));
        assert_eq!(s.remove_letter('f'), Some(drive('F', "TWO")));
        assert!(s.drives.is_empty());
        assert_eq!(s.busy, None);
    }

    #[test]
    fn busy_can_be_set_and_cleared() {
        let mut s = StoppedDrives::default();
        s.set_busy_letter(Some('z'));
        assert_eq!(s.busy, Some('Z'));
        s.set_busy_letter(None);
        assert_eq!(s.busy, None);
        assert_eq!(s, StoppedDrives::new());
    }
}
