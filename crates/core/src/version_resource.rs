//! Reads a program's Windows version resource (the `StringFileInfo` block): a field such as
//! `CompanyName` or `ProductVersion`, in the first language the file declares, else US English.
//! Shared by the problem report (publishers of loaded libraries) and the index service's version
//! check, which used to carry two copies of the same query.

use std::path::Path;

use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::core::PCWSTR;

use crate::wide;

/// `field` from the version resource of the program at `path`; `None` when it has none.
pub fn string(path: &Path, field: &str) -> Option<String> {
    let name: Vec<u16> = wide(path);
    // SAFETY: name is NUL-terminated and valid for the call.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(name.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: name is NUL-terminated; the buffer is as large as the system asked for.
    unsafe { GetFileVersionInfoW(PCWSTR(name.as_ptr()), None, size, data.as_mut_ptr().cast()) }
        .ok()?;
    // A value as UTF-16 units (copied, the buffer has no alignment guarantee); `len` counts
    // characters for strings and bytes for the translation table, so both read `len` units at
    // most and stop at the buffer's end.
    let query = |key: &str| -> Option<Vec<u16>> {
        let key = wide(key);
        let mut value: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: data holds the version resource read above; key is NUL-terminated; the out
        // pointers are valid for the call.
        let found = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(key.as_ptr()),
                &raw mut value,
                &raw mut len,
            )
        }
        .as_bool();
        if !found || value.is_null() || len == 0 {
            return None;
        }
        let start = value.cast_const().cast::<u8>();
        let base = data.as_ptr();
        // SAFETY: the value VerQueryValueW points to lives inside `data`, so both pointers are in
        // the same allocation.
        let offset = unsafe { start.offset_from(base) };
        let available = data.len().saturating_sub(offset.max(0).cast_unsigned());
        let units = (len as usize).min(available / 2);
        Some(
            (0..units)
                .map(|i| {
                    // SAFETY: `units` stops at the end of `data`, so both bytes are inside it,
                    // read before it's dropped.
                    unsafe { start.wrapping_add(i * 2).cast::<u16>().read_unaligned() }
                })
                .collect(),
        )
    };
    // Pairs of (language, code page), each a u16.
    let block = query(r"\VarFileInfo\Translation")
        .filter(|pair| pair.len() >= 2)
        .map_or_else(
            || "040904B0".to_owned(),
            |pair| format!("{:04X}{:04X}", pair[0], pair[1]),
        );
    let chars = query(&format!(r"\StringFileInfo\{block}\{field}"))?;
    let text = String::from_utf16_lossy(&chars);
    let text = text.trim_end_matches('\0');
    (!text.is_empty()).then(|| text.to_owned())
}
