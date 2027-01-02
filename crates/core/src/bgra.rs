//! Straight-alpha BGRA bitmap shared by the pure dock, desktop and icon helpers.

/// Straight-alpha BGRA bitmap, four bytes per pixel, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bgra {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes in B, G, R, A order.
    pub data: Vec<u8>,
}
