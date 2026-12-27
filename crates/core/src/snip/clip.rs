//! Clipboard write ordering for the snip result: `PNG` (registered format), `CF_DIBV5` and
//! `CF_DIB`, in that preference order, over the small [`ClipApi`] trait. The Win32 clipboard
//! implementation stays in the app; tests drive the order and every failure path with a fake API.
//!
//! Ported from RustyFiles `rf-win/src/snip/clip.rs` (MIT).

use super::encode::Formats;

/// A clipboard format this module writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// The registered format named `PNG`.
    Png,
    /// `CF_DIBV5`.
    DibV5,
    /// `CF_DIB`.
    Dib,
}

/// What the clipboard is asked to do. Every step may fail; the message is for the log.
pub trait ClipApi {
    /// Opens the clipboard for writing, retrying while another program holds it.
    fn open(&mut self) -> Result<(), String>;
    /// Empties the clipboard before the new formats are placed.
    fn empty(&mut self) -> Result<(), String>;
    /// Places one rendered format on the open clipboard.
    fn set(&mut self, format: Format, bytes: &[u8]) -> Result<(), String>;
    /// Closes the clipboard, whether or not the write succeeded.
    fn close(&mut self);
}

/// How a write went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
    /// Every format is on the clipboard.
    All,
    /// Some formats are there and some were refused: the picture can still be pasted by
    /// programs that read the formats present. Lists the formats that failed.
    Partly(Vec<Format>),
}

/// Writes the encoded picture as PNG, DIBV5 and DIB in that order.
///
/// The clipboard is closed whenever it was opened. An error leaves the previous clipboard
/// content in place only if opening failed; a failure after `empty` has already replaced it.
/// Returns an error if the picture is incomplete, opening or emptying fails, or all three
/// formats are refused.
pub fn write(api: &mut dyn ClipApi, f: &Formats) -> Result<Written, String> {
    if !f.is_complete() {
        return Err("the picture could not be encoded".to_string());
    }
    api.open()
        .map_err(|e| format!("the clipboard could not be opened: {e}"))?;
    let result = (|| {
        api.empty()
            .map_err(|e| format!("the clipboard could not be emptied: {e}"))?;
        let mut failed = Vec::new();
        for (format, bytes) in [
            (Format::Png, &f.png),
            (Format::DibV5, &f.dibv5),
            (Format::Dib, &f.dib),
        ] {
            if let Err(e) = api.set(format, bytes) {
                log::warn!("snip: {format:?} was not put on the clipboard: {e}");
                failed.push(format);
            }
        }
        match failed.len() {
            0 => Ok(Written::All),
            3 => Err("no format could be put on the clipboard".to_string()),
            _ => Ok(Written::Partly(failed)),
        }
    })();
    api.close();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snip::encode::Formats;
    use crate::snip::frame::Frame;

    /// Records the calls; fails the steps it is told to.
    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        fail_open: bool,
        fail_empty: bool,
        fail: Vec<Format>,
        stored: Vec<(Format, Vec<u8>)>,
        is_open: bool,
    }

    impl ClipApi for Fake {
        fn open(&mut self) -> Result<(), String> {
            self.calls.push("open".into());
            if self.fail_open {
                return Err("busy".into());
            }
            self.is_open = true;
            Ok(())
        }

        fn empty(&mut self) -> Result<(), String> {
            self.calls.push("empty".into());
            if self.fail_empty {
                Err("denied".into())
            } else {
                Ok(())
            }
        }

        fn set(&mut self, format: Format, bytes: &[u8]) -> Result<(), String> {
            self.calls.push(format!("set {format:?}"));
            assert!(self.is_open, "a format was set on a closed clipboard");
            if self.fail.contains(&format) {
                return Err("refused".into());
            }
            self.stored.push((format, bytes.to_vec()));
            Ok(())
        }

        fn close(&mut self) {
            self.calls.push("close".into());
            self.is_open = false;
        }
    }

    fn formats() -> Formats {
        let f = Frame {
            width: 2,
            height: 2,
            bgra: (0..16).map(|i| i as u8 * 10).collect(),
        };
        Formats::of(&f)
    }

    #[test]
    fn the_calls_are_open_empty_png_dibv5_dib_close_in_that_order() {
        let mut api = Fake::default();
        let fm = formats();
        assert_eq!(write(&mut api, &fm), Ok(Written::All));
        assert_eq!(
            api.calls,
            ["open", "empty", "set Png", "set DibV5", "set Dib", "close"]
        );
        // each format got its own bytes, whole
        assert_eq!(api.stored[0], (Format::Png, fm.png.clone()));
        assert_eq!(api.stored[1], (Format::DibV5, fm.dibv5.clone()));
        assert_eq!(api.stored[2], (Format::Dib, fm.dib.clone()));
    }

    #[test]
    fn a_clipboard_that_cannot_be_opened_is_an_error_before_anything_is_emptied() {
        let mut api = Fake {
            fail_open: true,
            ..Default::default()
        };
        let e = write(&mut api, &formats()).unwrap_err();
        assert!(
            e.contains("could not be opened") && e.contains("busy"),
            "{e}"
        );
        assert_eq!(
            api.calls,
            ["open"],
            "the old content was not touched, and there is nothing to close"
        );
    }

    #[test]
    fn a_clipboard_that_cannot_be_emptied_is_closed_again() {
        let mut api = Fake {
            fail_empty: true,
            ..Default::default()
        };
        assert!(write(&mut api, &formats()).is_err());
        assert_eq!(api.calls, ["open", "empty", "close"]);
    }

    #[test]
    fn one_refused_format_leaves_the_others_and_says_which() {
        let mut api = Fake {
            fail: vec![Format::Png],
            ..Default::default()
        };
        assert_eq!(
            write(&mut api, &formats()),
            Ok(Written::Partly(vec![Format::Png]))
        );
        assert_eq!(api.stored.len(), 2);
        assert_eq!(api.calls.last().map(String::as_str), Some("close"));
    }

    #[test]
    fn when_every_format_is_refused_it_is_an_error_and_the_clipboard_is_closed() {
        let mut api = Fake {
            fail: vec![Format::Png, Format::DibV5, Format::Dib],
            ..Default::default()
        };
        assert!(write(&mut api, &formats()).is_err());
        assert_eq!(api.calls.last().map(String::as_str), Some("close"));
        assert!(!api.is_open);
    }

    #[test]
    fn nothing_is_opened_for_a_picture_that_was_not_made() {
        let mut api = Fake::default();
        assert!(write(&mut api, &Formats::default()).is_err());
        assert!(
            api.calls.is_empty(),
            "the clipboard is not touched for nothing"
        );
    }
}
