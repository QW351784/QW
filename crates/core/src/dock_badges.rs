//! Pure rules for taskbar overlay badges shown on dock icons: choosing the
//! forwarding window, keeping per-window badges, badge side sizing, and
//! pixel-exact repeat / smooth enlarging.
//!
//! Ported from RustyFiles `rf-win/src/dock/badges.rs` (MIT). Window messages,
//! tray-host forwarding, global state and the Win32 icon reader stay in the app.

#![forbid(unsafe_code)]

use std::hash::BuildHasher;
use std::sync::Arc;

/// `ITaskbarList3::SetOverlayIcon` message: `WM_USER + 79`.
pub const MSG_OVERLAY: u32 = 0x0400 + 79;
/// Share of an icon's side a badge covers.
pub const SHARE: f32 = 0.5;
/// Largest enlargement factor made for a badge picture.
pub const MAX_FACTOR: u32 = 4;
/// Largest side of a kept badge picture, in pixels.
pub const MAX_SIDE: u32 = 64;

/// A straight-alpha BGRA bitmap, four bytes per pixel, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconBitmap {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes in B, G, R, A order.
    pub bgra: Vec<u8>,
}

impl IconBitmap {
    /// A bitmap with the given pixels; `None` when the size or byte count is wrong
    /// or either side exceeds [`MAX_SIDE`].
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Option<Self> {
        if width == 0
            || height == 0
            || width > MAX_SIDE
            || height > MAX_SIDE
            || width.checked_mul(height)?.checked_mul(4)? as usize != bgra.len()
        {
            return None;
        }
        Some(Self {
            width,
            height,
            bgra,
        })
    }
}

/// One window's badge; `generation` changes with every picture set.
#[derive(Clone, Debug)]
pub struct Badge {
    /// Badge picture kept after the sender's icon handle is gone.
    pub picture: Arc<IconBitmap>,
    /// Monotonic id of the picture.
    pub generation: u64,
}

/// The window named in `TaskbandHWND`: ours while badges are wanted and we have
/// a window, otherwise Explorer's.
pub fn taskband(wanted: bool, ours: isize, explorers: isize) -> isize {
    if wanted && ours != 0 { ours } else { explorers }
}

/// Applies one overlay update to `badges`; `true` when the dock's view changed.
///
/// Windows reported dead by `alive` lose their badges first. `hwnd == 0` does
/// nothing besides that cleanup; `picture == None` removes the window's badge.
pub fn apply<S: BuildHasher>(
    badges: &mut std::collections::HashMap<isize, Badge, S>,
    hwnd: isize,
    picture: Option<IconBitmap>,
    generation: u64,
    alive: impl Fn(isize) -> bool,
) -> bool {
    let before = badges.len();
    badges.retain(|h, _| alive(*h));
    let mut changed = badges.len() != before;
    if hwnd == 0 {
        return changed;
    }
    match picture {
        Some(p) => {
            badges.insert(
                hwnd,
                Badge {
                    picture: Arc::new(p),
                    generation,
                },
            );
            changed = true;
        }
        None => changed |= badges.remove(&hwnd).is_some(),
    }
    changed
}

/// The badge of the first of `windows` that has one.
pub fn of<S: BuildHasher>(
    badges: &std::collections::HashMap<isize, Badge, S>,
    windows: &[isize],
) -> Option<Badge> {
    windows.iter().find_map(|h| badges.get(h).cloned())
}

/// How a badge whose picture is `src` px is drawn on an icon `icon_px` device px
/// wide: `(factor, side)`. The picture is the smallest enlargement at least
/// `side`, capped at `available`; invalid inputs draw at original size.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "side is clamped to 1..=available and available is small"
)]
pub fn drawn(src: u32, icon_px: f32, available: u32) -> (u32, f32) {
    if src == 0 || !icon_px.is_finite() || icon_px <= 0.0 {
        return (1, src as f32);
    }
    let side = (icon_px * SHARE).max(1.0);
    let k = ((side / src as f32).ceil() as u32).clamp(1, available.max(1));
    (k, side)
}

/// The picture with every pixel repeated `k` times across and down; `None`
/// when the result would exceed [`MAX_SIDE`].
pub fn repeated(p: &IconBitmap, k: u32) -> Option<IconBitmap> {
    let (w, h) = (p.width.checked_mul(k)?, p.height.checked_mul(k)?);
    let mut out = Vec::with_capacity((w as usize).checked_mul(h as usize)?.checked_mul(4)?);
    for y in 0..h {
        let row = ((y / k) * p.width * 4) as usize;
        for x in 0..w {
            let o = row + ((x / k) * 4) as usize;
            out.extend_from_slice(p.bgra.get(o..o + 4)?);
        }
    }
    IconBitmap::new(w, h, out)
}

/// The picture `k` times larger, resized smoothly with Catmull-Rom and
/// premultiplied alpha so edges keep their colour; `None` when too large.
pub fn enlarged(p: &IconBitmap, k: u32) -> Option<IconBitmap> {
    if k <= 1 {
        return repeated(p, 1);
    }
    let (w, h) = (p.width.checked_mul(k)?, p.height.checked_mul(k)?);
    let mut pre = p.bgra.clone();
    for px in pre.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        for c in &mut px[..3] {
            let v = (u32::from(*c) * a + 127) / 255;
            *c = u8::try_from(v).unwrap_or(u8::MAX);
        }
    }
    let src = image::RgbaImage::from_raw(p.width, p.height, pre)?;
    let mut out =
        image::imageops::resize(&src, w, h, image::imageops::FilterType::CatmullRom).into_raw();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a == 0 {
            px[..3].fill(0);
        } else {
            for c in &mut px[..3] {
                let v = (u32::from(*c) * 255 + a / 2).checked_div(a).unwrap_or(255);
                *c = u8::try_from(v.min(255)).unwrap_or(u8::MAX);
            }
        }
    }
    IconBitmap::new(w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fast::Map as HashMap;

    fn pic() -> IconBitmap {
        IconBitmap::new(1, 1, vec![0, 0, 255, 255]).unwrap()
    }

    #[test]
    fn the_taskband_is_ours_only_while_badges_are_wanted_and_we_have_a_window() {
        assert_eq!(taskband(true, 7, 9), 7);
        assert_eq!(taskband(false, 7, 9), 9);
        assert_eq!(taskband(true, 0, 9), 9);
        assert_eq!(taskband(true, 7, 0), 7);
        assert_eq!(taskband(false, 7, 0), 0);
    }

    #[test]
    fn a_badge_comes_changes_and_goes_with_its_window() {
        let mut b = HashMap::default();
        let all = |_: isize| true;
        assert!(apply(&mut b, 10, Some(pic()), 1, all));
        assert!(apply(&mut b, 10, Some(pic()), 2, all));
        assert_eq!(b[&10].generation, 2);
        assert!(apply(&mut b, 10, None, 3, all));
        assert!(!apply(&mut b, 10, None, 4, all));
        assert!(!apply(&mut b, 0, Some(pic()), 5, all));
        assert!(b.is_empty());
        assert!(of(&b, &[10]).is_none());
        apply(&mut b, 10, Some(pic()), 6, all);
        assert_eq!(of(&b, &[0, 10]).map(|x| x.generation), Some(6));
    }

    #[test]
    fn a_badge_follows_the_icons_size_and_picks_the_picture_just_above_it() {
        assert_eq!(drawn(16, 44.0, 4), (2, 22.0));
        let mut last = 0.0;
        for icon in [44.0f32, 45.0, 50.0, 60.0, 68.2] {
            let (k, side) = drawn(16, icon, 4);
            assert!(
                side > last && (side - icon * SHARE).abs() < 0.001,
                "{icon}: {side}"
            );
            assert!(
                (k * 16) as f32 >= side && ((k - 1) * 16) as f32 <= side,
                "{icon}: {k}"
            );
            last = side;
        }
        assert_eq!(drawn(16, 102.0, 4).0, 4);
        assert_eq!(drawn(16, 200.0, 4), (4, 100.0));
        assert_eq!(drawn(32, 37.0, 4), (1, 18.5));
    }

    #[test]
    fn a_badge_with_no_size_to_go_by_is_drawn_as_it_is() {
        assert_eq!(drawn(16, 0.0, 4), (1, 16.0));
        assert_eq!(drawn(16, f32::NAN, 4), (1, 16.0));
        assert_eq!(drawn(0, 44.0, 4), (1, 0.0));
    }

    #[test]
    fn an_enlarged_badge_is_smooth_not_blocks_and_keeps_its_colour_and_see_through_corners() {
        let (red, none) = ([0u8, 0, 255, 255], [0u8, 0, 0, 0]);
        let p = IconBitmap::new(4, 1, [red, red, none, none].concat()).unwrap();
        let e = enlarged(&p, 2).unwrap();
        assert_eq!((e.width, e.height), (8, 2));
        let px = |x: usize| e.bgra[x * 4..x * 4 + 4].to_vec();
        assert_eq!(px(0), red.to_vec());
        assert_eq!(px(7)[3], 0);
        let alphas: Vec<u8> = (0..8).map(|x| px(x)[3]).collect();
        assert!(alphas.windows(2).all(|w| w[0] >= w[1]), "{alphas:?}");
        assert!(alphas.iter().any(|a| *a > 0 && *a < 255), "{alphas:?}");
        for x in 0..8 {
            if px(x)[3] > 40 {
                assert!(px(x)[2] > 200 && px(x)[0] < 40, "x {x}: {:?}", px(x));
            }
        }
        assert_eq!(enlarged(&p, 1).unwrap().bgra, p.bgra);
        let big = IconBitmap::new(16, 16, vec![0; 16 * 16 * 4]).unwrap();
        assert!(enlarged(&big, 5).is_none());
    }

    #[test]
    fn repeating_pixels_keeps_their_colours_and_places() {
        let (a, b, c, d) = (
            [1, 2, 3, 255],
            [4, 5, 6, 128],
            [7, 8, 9, 0],
            [10, 11, 12, 255],
        );
        let p = IconBitmap::new(2, 2, [a, b, c, d].concat()).unwrap();
        let r = repeated(&p, 2).unwrap();
        assert_eq!((r.width, r.height), (4, 4));
        let px = |x: usize, y: usize| r.bgra[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].to_vec();
        assert_eq!(
            (px(0, 0), px(1, 1), px(2, 0), px(3, 1)),
            (a.to_vec(), a.to_vec(), b.to_vec(), b.to_vec())
        );
        assert_eq!(
            (px(0, 2), px(1, 3), px(2, 2), px(3, 3)),
            (c.to_vec(), c.to_vec(), d.to_vec(), d.to_vec())
        );
        assert_eq!(repeated(&p, 1).unwrap().bgra, p.bgra);
        let big = IconBitmap::new(16, 16, vec![0; 16 * 16 * 4]).unwrap();
        assert!(repeated(&big, 4).is_some());
        assert!(repeated(&big, 5).is_none());
    }

    #[test]
    fn a_closed_windows_badge_goes_with_the_next_message() {
        let mut b = HashMap::default();
        apply(&mut b, 10, Some(pic()), 1, |_| true);
        assert!(apply(&mut b, 20, None, 2, |h| h != 10));
        assert!(b.is_empty());
    }
}
