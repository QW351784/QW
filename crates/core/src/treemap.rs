//! Squarified treemap layout (Bruls, Huizing, van Wijk): items become rectangles whose areas
//! are proportional to their weights and whose shapes stay as close to squares as possible, so
//! labels fit and small items stay visible.
//!
//! Ported from RustyFiles `crates/rf-core/src/treemap.rs`
//! (<https://github.com/gelenmedya/rustyfiles>, MIT License, © RustyFiles contributors). Kept
//! API-compatible so the disk-usage view can be drawn the same way.

/// A rectangle in the treemap's own coordinate space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// A rectangle at (`x`, `y`) with the given width and height.
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Area of the rectangle.
    pub fn area(&self) -> f32 {
        self.w * self.h
    }
}

/// Worst aspect ratio (>= 1) of a row of areas laid along a side of length `side`.
fn worst(row: &[f64], sum: f64, side: f64) -> f64 {
    if sum <= 0.0 || side <= 0.0 {
        return f64::MAX;
    }
    let (mut min, mut max) = (f64::MAX, 0.0f64);
    for &a in row {
        min = min.min(a);
        max = max.max(a);
    }
    let s2 = side * side;
    ((s2 * max) / (sum * sum)).max((sum * sum) / (s2 * min))
}

/// Lays `weights` out inside `bounds`. `weights` should be sorted descending (the algorithm
/// still works otherwise, with worse shapes); zero weights get an empty rectangle.
/// The result has one rectangle per weight, in the same order. The rectangles tile `bounds`
/// without overlap; their areas are proportional to the weights.
pub fn squarify(weights: &[u64], bounds: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::new(bounds.x, bounds.y, 0.0, 0.0); weights.len()];
    let total: f64 = weights.iter().map(|&w| w as f64).sum();
    if total <= 0.0 || bounds.w <= 0.0 || bounds.h <= 0.0 {
        return out;
    }
    let scale = f64::from(bounds.area()) / total;
    // work in f64 so long lists of tiny items do not drift
    let (mut x, mut y, mut w, mut h) = (
        f64::from(bounds.x),
        f64::from(bounds.y),
        f64::from(bounds.w),
        f64::from(bounds.h),
    );
    let areas: Vec<f64> = weights.iter().map(|&v| v as f64 * scale).collect();
    let n = areas.iter().position(|&a| a <= 0.0).unwrap_or(areas.len());
    let mut i = 0;
    while i < n {
        // the row goes along the shorter side
        let side = w.min(h);
        let mut j = i + 1;
        let mut sum = areas[i];
        while j < n {
            let next = sum + areas[j];
            if worst(&areas[i..=j], next, side) <= worst(&areas[i..j], sum, side) {
                sum = next;
                j += 1;
            } else {
                break;
            }
        }
        // thickness of the row; the last row takes what is left exactly
        let last = j == n;
        if w >= h {
            // a column on the left, items stacked top to bottom
            let cw = if last { w } else { (sum / h).min(w) };
            let mut cy = y;
            for k in i..j {
                let ch = if k == j - 1 {
                    y + h - cy
                } else {
                    areas[k] / cw
                };
                out[k] = Rect::new(x as f32, cy as f32, cw as f32, ch as f32);
                cy += ch;
            }
            x += cw;
            w -= cw;
        } else {
            // a row on top, items side by side
            let rh = if last { h } else { (sum / w).min(h) };
            let mut cx = x;
            for k in i..j {
                let cw = if k == j - 1 {
                    x + w - cx
                } else {
                    areas[k] / rh
                };
                out[k] = Rect::new(cx as f32, y as f32, cw as f32, rh as f32);
                cx += cw;
            }
            y += rh;
            h -= rh;
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &Rect, b: &Rect) -> f32 {
        let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
        let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }

    fn check(weights: &[u64], bounds: Rect) {
        let r = squarify(weights, bounds);
        assert_eq!(r.len(), weights.len());
        let total: u64 = weights.iter().sum();
        let mut sum = 0.0;
        for (i, (rc, &w)) in r.iter().zip(weights).enumerate() {
            let want = bounds.area() * (w as f32 / total as f32);
            assert!(
                (rc.area() - want).abs() <= want * 0.001 + 0.05,
                "item {i}: area {} want {want}",
                rc.area()
            );
            assert!(rc.x >= bounds.x - 0.01 && rc.y >= bounds.y - 0.01);
            assert!(rc.x + rc.w <= bounds.x + bounds.w + 0.05);
            assert!(rc.y + rc.h <= bounds.y + bounds.h + 0.05);
            for other in &r[i + 1..] {
                assert!(overlap(rc, other) < 0.05);
            }
            sum += rc.area();
        }
        assert!((sum - bounds.area()).abs() < 0.5);
    }

    #[test]
    fn tiles_the_bounds_proportionally() {
        check(&[50, 30, 15, 5], Rect::new(0.0, 0.0, 400.0, 200.0));
        check(&[7, 6, 5, 4, 3, 2, 1], Rect::new(10.0, 20.0, 100.0, 300.0));
        check(&[1], Rect::new(0.0, 0.0, 10.0, 10.0));
    }

    #[test]
    fn empty_and_zero_weights() {
        assert!(squarify(&[], Rect::new(0.0, 0.0, 10.0, 10.0)).is_empty());
        let r = squarify(&[10, 0, 0], Rect::new(0.0, 0.0, 100.0, 100.0));
        assert_eq!(r.len(), 3);
        assert!((r[0].area() - 10_000.0).abs() < 0.5);
        assert!(r[1].area().abs() < f32::EPSILON);
        assert!(r[2].area().abs() < f32::EPSILON);
        let zero = squarify(&[0, 0], Rect::new(0.0, 0.0, 100.0, 100.0));
        assert!(zero.iter().all(|rc| rc.area().abs() < f32::EPSILON));
    }
}
