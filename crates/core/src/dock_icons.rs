//! Pure dock icon helpers: request-size ladder, WGRA→RGBA swap and alpha-aware square fitting/resampling.
//! Shell icon extraction, window icons and COM stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::float_cmp,
    clippy::too_many_lines,
    reason = "ported upstream pure dock helpers"
)]
#![allow(
    clippy::cast_possible_wrap,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
/// Straight-alpha BGRA bitmap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bgra {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// What to ask the shell for when `px` is wanted: the next size up of the sizes icons are usually drawn in, so the shell hands back
/// a frame that is sharper than needed and our own resampling brings it down (a frame scaled UP by the shell is always soft).
pub fn request_size(px: u32) -> u32 {
    [32u32, 48, 64, 96, 128, 256]
        .into_iter()
        .find(|&s| s >= px)
        .unwrap_or(256)
}

/// The bitmap as RGBA bytes (what image libraries and some GPU upload paths want).
pub fn to_rgba(b: &Bgra) -> Vec<u8> {
    let mut v = b.data.clone();
    for p in v.as_chunks_mut::<4>().0.iter_mut() {
        p.swap(0, 2);
    }
    v
}

/// Scales `img` to fit into a `px` x `px` square, centred on transparent pixels. Downscaling averages the covered source pixels
/// (area weighting), upscaling interpolates; colours are weighted by their alpha, so the edge of an icon does not pick up the dark
/// fringe that transparent black pixels would give it.
pub fn fit_square(img: &Bgra, px: u32) -> Bgra {
    if img.width == px && img.height == px && img.data.len() == (px * px * 4) as usize {
        return img.clone();
    }
    let mut out = Bgra {
        width: px,
        height: px,
        data: vec![0; (px * px * 4) as usize],
    };
    if img.width == 0 || img.height == 0 || img.data.len() < (img.width * img.height * 4) as usize {
        return out;
    }
    let k = px as f32 / img.width.max(img.height) as f32;
    let dw = ((img.width as f32 * k).round() as u32).clamp(1, px);
    let dh = ((img.height as f32 * k).round() as u32).clamp(1, px);
    let scaled = resample(img, dw, dh);
    let (ox, oy) = ((px - dw) / 2, (px - dh) / 2);
    for y in 0..dh {
        let from = (y * dw * 4) as usize;
        let to = (((y + oy) * px + ox) * 4) as usize;
        out.data[to..to + (dw * 4) as usize]
            .copy_from_slice(&scaled[from..from + (dw * 4) as usize]);
    }
    out
}

fn resample(src: &Bgra, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh) = (src.width as usize, src.height as usize);
    // premultiplied floats
    let pre: Vec<[f32; 4]> = src
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .take(sw * sh)
        .map(|p| {
            let a = f32::from(p[3]) / 255.0;
            [
                f32::from(p[0]) * a,
                f32::from(p[1]) * a,
                f32::from(p[2]) * a,
                a * 255.0,
            ]
        })
        .collect();
    let at = |x: isize, y: isize| {
        pre[y.clamp(0, sh as isize - 1) as usize * sw + x.clamp(0, sw as isize - 1) as usize]
    };
    let (fx, fy) = (sw as f32 / dw as f32, sh as f32 / dh as f32);
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for dy in 0..dh as usize {
        for dx in 0..dw as usize {
            let mut acc = [0f32; 4];
            if fx > 1.0 || fy > 1.0 {
                // average of the footprint, edge pixels weighted by how much of them is covered
                let (x0, x1) = (dx as f32 * fx, (dx + 1) as f32 * fx);
                let (y0, y1) = (dy as f32 * fy, (dy + 1) as f32 * fy);
                let mut wsum = 0.0;
                let mut y = y0.floor() as isize;
                while (y as f32) < y1 && (y as usize) < sh {
                    let wy = (y1.min(y as f32 + 1.0) - y0.max(y as f32)).max(0.0);
                    let mut x = x0.floor() as isize;
                    while (x as f32) < x1 && (x as usize) < sw {
                        let wx = (x1.min(x as f32 + 1.0) - x0.max(x as f32)).max(0.0);
                        let w = wx * wy;
                        let p = at(x, y);
                        for c in 0..4 {
                            acc[c] += p[c] * w;
                        }
                        wsum += w;
                        x += 1;
                    }
                    y += 1;
                }
                if wsum > 0.0 {
                    for a in &mut acc {
                        *a /= wsum;
                    }
                }
            } else {
                // bilinear at the centre of the destination pixel
                let (cx, cy) = ((dx as f32 + 0.5) * fx - 0.5, (dy as f32 + 0.5) * fy - 0.5);
                let (x0, y0) = (cx.floor(), cy.floor());
                let (tx, ty) = (cx - x0, cy - y0);
                let (x0, y0) = (x0 as isize, y0 as isize);
                let (p00, p10, p01, p11) = (
                    at(x0, y0),
                    at(x0 + 1, y0),
                    at(x0, y0 + 1),
                    at(x0 + 1, y0 + 1),
                );
                for c in 0..4 {
                    acc[c] = (p00[c] * (1.0 - tx) + p10[c] * tx) * (1.0 - ty)
                        + (p01[c] * (1.0 - tx) + p11[c] * tx) * ty;
                }
            }
            let a = acc[3];
            let o = (dy * dw as usize + dx) * 4;
            if a > 0.0 {
                let un = 255.0 / a;
                out[o] = (acc[0] * un).round().clamp(0.0, 255.0) as u8;
                out[o + 1] = (acc[1] * un).round().clamp(0.0, 255.0) as u8;
                out[o + 2] = (acc[2] * un).round().clamp(0.0, 255.0) as u8;
                out[o + 3] = a.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Bgra {
        Bgra {
            width: w,
            height: h,
            data: bgra
                .iter()
                .copied()
                .cycle()
                .take((w * h * 4) as usize)
                .collect(),
        }
    }

    fn at(b: &Bgra, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * b.width + x) * 4) as usize;
        [b.data[i], b.data[i + 1], b.data[i + 2], b.data[i + 3]]
    }

    #[test]
    fn request_sizes_are_the_next_size_up() {
        assert_eq!(request_size(16), 32);
        assert_eq!(request_size(44), 48);
        assert_eq!(request_size(56), 64);
        assert_eq!(request_size(84), 96);
        assert_eq!(request_size(500), 256);
    }

    #[test]
    fn the_exact_size_comes_back_unchanged() {
        let b = solid(44, 44, [10, 20, 30, 255]);
        let f = fit_square(&b, 44);
        assert_eq!((f.width, f.height), (44, 44));
        assert_eq!(f.data, b.data);
    }

    #[test]
    fn scaling_keeps_a_solid_colour_and_its_alpha() {
        for (from, to) in [(64u32, 44u32), (256, 44), (48, 44), (32, 44), (44, 84)] {
            let f = fit_square(&solid(from, from, [10, 200, 90, 255]), to);
            assert_eq!((f.width, f.height), (to, to));
            for (x, y) in [(0, 0), (to / 2, to / 2), (to - 1, to - 1)] {
                assert_eq!(
                    at(&f, x, y),
                    [10, 200, 90, 255],
                    "{from} -> {to} at {x},{y}"
                );
            }
            let t = fit_square(&solid(from, from, [40, 60, 80, 128]), to);
            let p = at(&t, to / 2, to / 2);
            assert_eq!(p[3], 128);
            assert!(
                (i32::from(p[0]) - 40).abs() <= 1
                    && (i32::from(p[1]) - 60).abs() <= 1
                    && (i32::from(p[2]) - 80).abs() <= 1,
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_soft_edge_does_not_pick_up_a_dark_fringe() {
        // the left 30 of 64 columns opaque red, the rest fully transparent black (the boundary falls inside a destination pixel): after scaling down, the pixels on the boundary are red with partial alpha
        let mut b = solid(64, 64, [0, 0, 0, 0]);
        for y in 0..64 {
            for x in 0..30 {
                let i = ((y * 64 + x) * 4) as usize;
                b.data[i..i + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        let f = fit_square(&b, 44);
        let edge = (0..44)
            .map(|x| at(&f, x, 22))
            .find(|p| p[3] > 0 && p[3] < 255)
            .expect("a partly covered pixel");
        assert!(
            edge[2] >= 250 && edge[0] <= 3,
            "the boundary is red, not dark red: {edge:?}"
        );
        assert_eq!(at(&f, 2, 22), [0, 0, 255, 255]);
        assert_eq!(at(&f, 40, 22)[3], 0);
    }

    #[test]
    fn a_wide_picture_is_centred_on_a_transparent_square() {
        let f = fit_square(&solid(64, 32, [1, 2, 3, 255]), 44);
        assert_eq!((f.width, f.height), (44, 44));
        assert_eq!(at(&f, 22, 22), [1, 2, 3, 255]);
        assert_eq!(at(&f, 22, 0)[3], 0, "above the picture");
        assert_eq!(at(&f, 22, 43)[3], 0, "below the picture");
        assert_eq!(at(&f, 0, 22)[3], 255, "the width is used in full");
    }

    #[test]
    fn nonsense_input_gives_a_transparent_square_not_a_panic() {
        let f = fit_square(
            &Bgra {
                width: 4,
                height: 4,
                data: vec![0; 3],
            },
            8,
        );
        assert_eq!((f.width, f.height, f.data.len()), (8, 8, 256));
        assert!(f.data.iter().all(|&b| b == 0));
    }
}
