//! Pure taskband thumbnail toolbar protocol: parse/merge partial button updates and model button visibility.
//! Win32 window lookups and message posting stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]
#![allow(missing_docs, reason = "ported upstream toolbar protocol model")]
#![allow(
    clippy::cast_possible_wrap,
    clippy::unwrap_used,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use std::sync::Arc;

/// Opaque icon bitmap bytes; actual icon handles stay in the app.
pub type IconBitmap = Vec<u8>;

const WM_USER: u32 = 0x0400;
pub const ADD: u32 = WM_USER + 76;
pub const UPDATE: u32 = WM_USER + 77;
const MAX: usize = 7;
// The shell serializes the icon as a DWORD even on x64, followed by 260 UTF-16 units.
const STRIDE: usize = 540;
pub const CAPACITY: usize = 4 + MAX * STRIDE;

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Button {
    pub id: u32,
    pub icon: Option<Arc<IconBitmap>>,
    pub tip: String,
    flags: u32,
}

impl Button {
    pub fn enabled(&self) -> bool {
        self.flags & (1 | 8 | 16) == 0
    }
    pub fn dismiss(&self) -> bool {
        self.flags & 2 != 0
    }
}

#[derive(Default)]
struct Bar {
    pid: u32,
    buttons: Vec<Button>,
}

fn word(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn merge(
    old: &[Button],
    add: bool,
    data: &[u8],
    mut icon: impl FnMut(isize) -> Option<IconBitmap>,
) -> Option<Vec<Button>> {
    if data.len() < 4 {
        return None;
    }
    let count = word(data, 0) as usize;
    if !(1..=MAX).contains(&count) {
        return None;
    }
    let mut out = if add { Vec::new() } else { old.to_vec() };
    for b in data.get(4..4 + count * STRIDE)?.as_chunks::<STRIDE>().0 {
        let mask = word(b, 0);
        let id = word(b, 4);
        if mask & !15 != 0 || id > 0xffff {
            return None;
        }
        let item = match out.iter_mut().find(|x| x.id == id) {
            Some(_) if add => return None,
            Some(i) => i,
            None if !add => continue,
            None => {
                out.push(Button {
                    id,
                    ..Default::default()
                });
                out.last_mut()?
            }
        };
        if mask & 1 != 0 {
            item.icon = None;
        }
        if mask & 2 != 0 {
            let handle = word(b, 12) as i32 as isize;
            item.icon = (handle != 0).then(|| icon(handle)).flatten().map(Arc::new);
        }
        if mask & 4 != 0 {
            let units: Vec<_> = b[16..536]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .take_while(|u| *u != 0)
                .collect();
            item.tip = String::from_utf16_lossy(&units);
        }
        if mask & 8 != 0 {
            item.flags = word(b, 536);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toolbar_partial_update_keeps_the_other_fields_and_order() {
        let mut bytes = vec![0u8; 4 + 2 * STRIDE];
        bytes[0] = 2;
        bytes[4] = 4;
        bytes[8] = 9;
        bytes[20] = b'A';
        bytes[8 + STRIDE] = 3;
        let old = merge(&[], true, &bytes, |_| None).unwrap();
        bytes[0] = 1;
        bytes[4] = 8;
        bytes[540] = 3;
        let new = merge(&old, false, &bytes, |_| None).unwrap();
        assert_eq!(new[0].tip, "A");
        assert!(!new[0].enabled() && new[0].dismiss());
        assert_eq!(new[1].id, 3);
        assert!(merge(&[], true, &bytes[..543], |_| None).is_none());
        bytes[0] = 8;
        assert!(merge(&[], true, &bytes, |_| None).is_none());
    }
}
