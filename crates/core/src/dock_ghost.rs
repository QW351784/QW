//! Pure pixel and placement rules for a carried dock icon preview: straight-alpha BGRA to premultiplied u32 pixels and
//! pointer-centred window placement. The layered Win32 window itself stays in the application layer.

#![forbid(unsafe_code)]
#![allow(
    clippy::cast_possible_truncation,
    reason = "ported upstream pure dock helpers"
)]
#![allow(
    clippy::cast_possible_wrap,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
/// The biggest picture taken, a side in px: an icon, never a screenful.
pub const MAX_SIDE: u32 = 512;

/// Straight-alpha BGRA bytes as the premultiplied pixels a layered window wants. `None` when the bytes are not `w` x `h` pixels.
pub fn premultiplied(bgra: &[u8], w: u32, h: u32) -> Option<Vec<u32>> {
    if w == 0 || h == 0 || bgra.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    Some(
        bgra.as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let a = u32::from(p[3]);
                let mul = |c: u8| (u32::from(c) * a + 127) / 255;
                (a << 24) | (mul(p[2]) << 16) | (mul(p[1]) << 8) | mul(p[0])
            })
            .collect(),
    )
}

/// The window's top left corner for a picture centred on the pointer.
pub fn corner(at: (i32, i32), w: u32, h: u32) -> (i32, i32) {
    (at.0 - (w / 2) as i32, at.1 - (h / 2) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colours_are_multiplied_by_their_alpha_and_a_wrong_size_is_refused() {
        let bgra = [200u8, 100, 50, 255, 255, 255, 255, 128, 90, 90, 90, 0];
        let px = premultiplied(&bgra, 3, 1).unwrap();
        assert_eq!(
            px[0], 0xFF_32_64_C8,
            "opaque: as it is (A R G B from B G R A)"
        );
        assert_eq!(px[1], 0x80_80_80_80, "half: every colour halved");
        assert_eq!(px[2], 0, "transparent: nothing left of its colour");
        assert!(premultiplied(&bgra, 2, 2).is_none());
        assert!(premultiplied(&[], 0, 0).is_none());
    }

    #[test]
    fn the_picture_is_centred_on_the_pointer() {
        assert_eq!(corner((100, 200), 48, 48), (76, 176));
        assert_eq!(
            corner((10, 10), 64, 32),
            (-22, -6),
            "it may hang over the screen's edge"
        );
    }
}
