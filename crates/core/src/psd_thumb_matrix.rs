//! Direct 16-bit RGB composite conversion for simple ICC matrix/shaper profiles.
//!
//! Ported from RustyFiles `rf-win/src/psd_thumb/matrix.rs` (MIT). Delegate tables,
//! parametric curves and unfamiliar profiles are left to the platform codec.

#![forbid(unsafe_code)]

use image::RgbaImage;

struct Transform {
    gamma: [f32; 3],
    columns: [[f32; 3]; 3],
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn transform(icc: &[u8]) -> Option<Transform> {
    if icc.len() < 132
        || be32(icc) as usize != icc.len()
        || &icc[36..40] != b"acsp"
        || &icc[12..24] != b"mntrRGB XYZ "
        || !matches!(icc[8], 2 | 4)
    {
        return None;
    }
    let count = be32(&icc[128..]) as usize;
    if !(6..=128).contains(&count) {
        return None;
    }
    let end = 132 + 12 * count;
    let tags = icc.get(132..end)?.as_chunks::<12>().0;
    if tags
        .iter()
        .any(|t| matches!(&t[..3], b"A2B" | b"D2B" | b"B2A" | b"B2D"))
    {
        return None;
    }
    let tag = |name: &[u8; 4]| {
        let mut entries = tags.iter().filter(|t| &t[..4] == name);
        let t = entries.next()?;
        let start = be32(&t[4..]) as usize;
        let len = be32(&t[8..]) as usize;
        if start < end || !start.is_multiple_of(4) || entries.next().is_some() {
            return None;
        }
        icc.get(start..start.checked_add(len)?)
    };
    let mut gamma = [0.; 3];
    let mut columns = [[0.; 3]; 3];
    for (i, c) in b"rgb".iter().copied().enumerate() {
        let curve = tag(&[c, b'T', b'R', b'C'])?;
        let xyz = tag(&[c, b'X', b'Y', b'Z'])?;
        if curve.len() != 14
            || &curve[..4] != b"curv"
            || be32(&curve[8..]) != 1
            || xyz.len() != 20
            || &xyz[..4] != b"XYZ "
        {
            return None;
        }
        gamma[i] = f32::from(be16(&curve[12..])) / 256.;
        if !(0.5..=4.).contains(&gamma[i]) {
            return None;
        }
        let fixed = |j: usize| be32(&xyz[j..]).cast_signed() as f32 / 65536.;
        let (x, y, z) = (fixed(8), fixed(12), fixed(16));
        columns[i] = [
            3.133_856 * x - 1.616_867 * y - 0.490_615 * z,
            -0.978_768 * x + 1.916_142 * y + 0.033_454 * z,
            0.071_945 * x - 0.228_991 * y + 1.405_243 * z,
        ];
    }
    for i in 0..3 {
        if (columns[0][i] + columns[1][i] + columns[2][i] - 1.).abs() > 0.01 {
            return None;
        }
    }
    Some(Transform { gamma, columns })
}

/// Whether the ICC profile is a supported matrix/shaper RGB profile.
pub fn supported(icc: &[u8]) -> bool {
    transform(icc).is_some()
}

/// Converts 16-bit little-endian RGB composites (`6 * w * h` bytes) to RGBA.
pub fn convert(icc: &[u8], rgb: &[u8], w: u32, h: u32) -> Option<RgbaImage> {
    let Transform { gamma, columns } = transform(icc)?;
    if rgb.len() != (w as usize).checked_mul(h as usize)?.checked_mul(6)? {
        return None;
    }
    let mut out = RgbaImage::new(w, h);
    for (dst, src) in out.pixels_mut().zip(rgb.as_chunks::<6>().0) {
        let [r, g, b] = [0usize, 1, 2].map(|i| {
            let v = u16::from_le_bytes([src[2 * i], src[2 * i + 1]]);
            (f32::from(v) / 65535.).powf(gamma[i])
        });
        let encode = |i: usize| {
            let l = (r * columns[0][i] + g * columns[1][i] + b * columns[2][i]).clamp(0., 1.);
            let v = if l <= 0.003_130_8 {
                12.92 * l
            } else {
                1.055 * l.powf(1. / 2.4) - 0.055
            };
            (v * 255.).round() as u8
        };
        dst.0 = [encode(0), encode(1), encode(2), 255];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_neutrals_and_unsupported_profiles() {
        let mut profile = vec![0u8; 132 + 6 * 12];
        profile[8] = 2;
        profile[12..24].copy_from_slice(b"mntrRGB XYZ ");
        profile[36..40].copy_from_slice(b"acsp");
        profile[128..132].copy_from_slice(&6u32.to_be_bytes());
        let xyz = [
            [0xcc34u32, 0x49bd, 0],
            [0x229c, 0xb63e, 0],
            [0x0806, 0x0006, 0xd32d],
        ];
        for (i, c) in b"rgb".iter().copied().enumerate() {
            let mut color = b"XYZ \0\0\0\0".to_vec();
            for value in xyz[i] {
                color.extend(value.to_be_bytes());
            }
            let curve = b"curv\0\0\0\0\0\0\0\x01\x01\xcd".to_vec();
            for (j, (name, data)) in [(b"XYZ", color), (b"TRC", curve)].into_iter().enumerate() {
                let at = 132 + (2 * i + j) * 12;
                profile[at] = c;
                profile[at + 1..at + 4].copy_from_slice(name);
                let offset = profile.len() as u32;
                profile[at + 4..at + 8].copy_from_slice(&offset.to_be_bytes());
                profile[at + 8..at + 12].copy_from_slice(&(data.len() as u32).to_be_bytes());
                profile.extend(data);
                profile.resize(profile.len().next_multiple_of(4), 0);
            }
        }
        let len = profile.len() as u32;
        profile[..4].copy_from_slice(&len.to_be_bytes());
        let mid = convert(&profile, &[0, 128, 0, 128, 0, 128], 1, 1).unwrap();
        assert!(mid.as_raw()[..3].iter().all(|v| v.abs_diff(146) <= 1));
        assert!(convert(&profile, &[0; 5], 1, 1).is_none());
        profile[132..136].copy_from_slice(b"A2B0");
        assert!(!supported(&profile));
        assert!(!supported(&profile[..120]));
    }
}
