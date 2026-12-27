//! Finishing a snip: cut the region out of the captured pictures, encode the
//! three clipboard formats, write them through a clipboard trait, and
//! optionally save the PNG into a folder — all over injected clipboard,
//! folder and clock arguments so tests touch neither the clipboard nor user
//! folders.
//!
//! Ported from RustyFiles `rf-app/src/snip_finish.rs` (MIT). Thread spawning,
//! the real Win32 clipboard, Pictures lookup and the local clock stay in the app.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::desktop::geom::Rect;

use super::clip::{ClipApi, Format, Written, write};
use super::encode::Formats;
use super::frame::{Part, crop_parts};
use super::save::{LocalTime, save_png};

/// What [`process`] made: the notice's facts and the PNG a Save button writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishOutcome {
    /// Size of the cut region, or `None` when nothing could be cut.
    pub size: Option<(u32, u32)>,
    /// Result of writing the clipboard formats.
    pub copied: Result<Written, String>,
    /// Result of the optional PNG save (`Some` only when a folder was given).
    pub saved: Option<Result<PathBuf, String>>,
    /// Whether a kept PNG exists for a later Save.
    pub has_png: bool,
}

/// What [`process`] made: notice facts and the kept PNG bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    /// Outcome facts for the notice.
    pub outcome: FinishOutcome,
    /// Kept PNG bytes, if a picture was made.
    pub png: Option<Arc<Vec<u8>>>,
}

impl Made {
    /// A snip that came to nothing before there was a picture: `why` goes to the log.
    #[must_use]
    pub fn failed(why: &str) -> Self {
        Self {
            outcome: FinishOutcome {
                size: None,
                copied: Err(why.to_string()),
                saved: None,
                has_png: false,
            },
            png: None,
        }
    }
}

/// The steps of finishing a snip.
///
/// `save_dir`: `Some` writes the PNG there too (the setting that saves every
/// snip); `stem` is the localized prefix of the saved file name.
pub fn process(
    parts: &[Part<'_>],
    region: Rect,
    save_dir: Option<&Path>,
    clip: &mut dyn ClipApi,
    now: &LocalTime,
    stem: &str,
) -> Made {
    let Some(frame) = crop_parts(parts, region) else {
        return Made {
            outcome: FinishOutcome {
                size: None,
                copied: Err("the region could not be cut".into()),
                saved: None,
                has_png: false,
            },
            png: None,
        };
    };
    let size = (frame.width, frame.height);
    let formats = Formats::of(&frame);
    drop(frame);
    let copied = write(clip, &formats);
    let png = (!formats.png.is_empty()).then(|| Arc::new(formats.png.clone()));
    let saved = match (save_dir, &png) {
        (Some(dir), Some(png)) => {
            Some(save_png(dir, png, stem, now).map_err(|e| format!("{}: {e}", dir.display())))
        }
        _ => None,
    };
    Made {
        outcome: FinishOutcome {
            size: Some(size),
            copied,
            saved,
            has_png: png.is_some(),
        },
        png,
    }
}

/// A clipboard that could not even be made: every step says why.
#[derive(Clone, Debug)]
pub struct NoClipboard(pub String);

impl ClipApi for NoClipboard {
    fn open(&mut self) -> Result<(), String> {
        Err(self.0.clone())
    }
    fn empty(&mut self) -> Result<(), String> {
        Err(self.0.clone())
    }
    fn set(&mut self, _: Format, _: &[u8]) -> Result<(), String> {
        Err(self.0.clone())
    }
    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snip::frame::Frame;

    /// A fake clipboard that keeps what it is given.
    #[derive(Default)]
    struct Fake {
        stored: Vec<(Format, Vec<u8>)>,
        fail_open: bool,
    }
    impl ClipApi for Fake {
        fn open(&mut self) -> Result<(), String> {
            if self.fail_open {
                Err("busy".into())
            } else {
                Ok(())
            }
        }
        fn empty(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn set(&mut self, f: Format, b: &[u8]) -> Result<(), String> {
            self.stored.push((f, b.to_vec()));
            Ok(())
        }
        fn close(&mut self) {}
    }

    const NOW: LocalTime = LocalTime {
        year: 2026,
        month: 11,
        day: 13,
        hour: 3,
        minute: 4,
        second: 5,
    };
    const STEM: &str = "Ekran alıntısı";

    /// A frame whose pixel at (x, y) says where it is.
    fn marked(w: u32, h: u32, tag: u8) -> Frame {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                v.extend_from_slice(&[x as u8, y as u8, tag, 255]);
            }
        }
        Frame {
            width: w,
            height: h,
            bgra: v,
        }
    }

    fn two_monitors<'a>(a: &'a Frame, b: &'a Frame) -> Vec<Part<'a>> {
        vec![
            Part {
                rect: Rect::new(0, 0, 200, 100),
                width: 200,
                height: 100,
                bgra: &a.bgra,
            },
            Part {
                rect: Rect::new(-120, -50, 0, 250),
                width: 120,
                height: 300,
                bgra: &b.bgra,
            },
        ]
    }

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("qw-snip-finish-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_snip_that_failed_before_a_picture_exists_says_so_and_offers_nothing() {
        let m = Made::failed("BitBlt failed");
        assert_eq!(m.outcome.size, None);
        assert!(m.outcome.copied.is_err() && !m.outcome.has_png && m.png.is_none());
    }

    #[test]
    fn a_region_across_two_monitors_reaches_the_clipboard_in_all_three_formats_and_decodes_to_the_pixels()
     {
        let (a, b) = (marked(200, 100, 1), marked(120, 300, 2));
        let parts = two_monitors(&a, &b);
        let region = Rect::new(-20, 0, 30, 40);
        let mut clip = Fake::default();
        let made = process(&parts, region, None, &mut clip, &NOW, STEM);
        assert_eq!(made.outcome.size, Some((50, 40)));
        assert!(matches!(made.outcome.copied, Ok(Written::All)));
        assert_eq!(made.outcome.saved, None);
        assert_eq!(
            clip.stored.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
            [Format::Png, Format::DibV5, Format::Dib]
        );
        let png = &clip.stored[0].1;
        let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .unwrap()
            .to_rgb8();
        assert_eq!((img.width(), img.height()), (50, 40));
        assert_eq!(img.get_pixel(0, 0).0, [2, 50, 100]);
        assert_eq!(img.get_pixel(20, 0).0, [1, 0, 0]);
        assert_eq!(img.get_pixel(49, 39).0, [1, 39, 29]);
        assert_eq!(
            i32::from_le_bytes(clip.stored[2].1[4..8].try_into().unwrap()),
            50
        );
        assert_eq!(made.png.as_deref(), Some(png));
    }

    #[test]
    fn with_the_setting_on_the_png_is_written_too_and_with_it_off_nothing_is_written() {
        let (a, b) = (marked(200, 100, 1), marked(120, 300, 2));
        let parts = two_monitors(&a, &b);
        let s = Scratch::new("auto");
        let dir = s.0.join("Screenshots");
        let made = process(
            &parts,
            Rect::new(10, 10, 60, 40),
            Some(&dir),
            &mut Fake::default(),
            &NOW,
            STEM,
        );
        let path = made.outcome.saved.clone().unwrap().unwrap();
        assert_eq!(path, dir.join("Ekran alıntısı 2026-11-13 030405.png"));
        assert_eq!(std::fs::read(&path).unwrap(), **made.png.as_ref().unwrap());
        assert_eq!(
            process(
                &parts,
                Rect::new(10, 10, 60, 40),
                None,
                &mut Fake::default(),
                &NOW,
                STEM
            )
            .outcome
            .saved,
            None
        );
    }

    #[test]
    fn a_clipboard_that_is_busy_still_leaves_the_file_and_the_kept_png() {
        let (a, b) = (marked(200, 100, 1), marked(120, 300, 2));
        let parts = two_monitors(&a, &b);
        let s = Scratch::new("busy");
        let mut clip = Fake {
            fail_open: true,
            ..Default::default()
        };
        let made = process(
            &parts,
            Rect::new(10, 10, 60, 40),
            Some(&s.0),
            &mut clip,
            &NOW,
            STEM,
        );
        assert!(made.outcome.copied.is_err());
        assert!(matches!(made.outcome.saved, Some(Ok(_))));
        assert!(made.png.is_some() && made.outcome.has_png);
        assert!(clip.stored.is_empty());
    }

    #[test]
    fn a_failed_save_is_reported_and_does_not_undo_the_copy() {
        let (a, b) = (marked(200, 100, 1), marked(120, 300, 2));
        let parts = two_monitors(&a, &b);
        let s = Scratch::new("blocked");
        std::fs::create_dir_all(&s.0).unwrap();
        let file = s.0.join("not-a-folder");
        std::fs::write(&file, b"x").unwrap();
        let made = process(
            &parts,
            Rect::new(10, 10, 60, 40),
            Some(&file),
            &mut Fake::default(),
            &NOW,
            STEM,
        );
        assert!(matches!(made.outcome.copied, Ok(Written::All)));
        assert!(matches!(made.outcome.saved, Some(Err(_))));
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn a_region_that_cannot_be_cut_touches_neither_the_clipboard_nor_the_disk() {
        let (a, b) = (marked(200, 100, 1), marked(120, 300, 2));
        let parts = two_monitors(&a, &b);
        let s = Scratch::new("nothing");
        let mut clip = Fake::default();
        let made = process(
            &parts,
            Rect::new(5, 5, 5, 50),
            Some(&s.0),
            &mut clip,
            &NOW,
            STEM,
        );
        assert_eq!(made.outcome.size, None);
        assert!(made.png.is_none() && clip.stored.is_empty() && !s.0.exists());
        let short = [Part {
            rect: Rect::new(0, 0, 10, 10),
            width: 10,
            height: 10,
            bgra: &[0; 12],
        }];
        assert_eq!(
            process(&short, Rect::new(0, 0, 5, 5), None, &mut clip, &NOW, STEM)
                .outcome
                .size,
            None
        );
    }

    #[test]
    fn a_clipboard_that_could_not_be_made_says_why_on_every_step() {
        let mut n = NoClipboard("no window".into());
        assert_eq!(n.open(), Err("no window".into()));
        let f = Frame {
            width: 1,
            height: 1,
            bgra: vec![1, 2, 3, 255],
        };
        let e = write(&mut n, &Formats::of(&f)).unwrap_err();
        assert!(e.contains("no window"), "{e}");
    }
}
