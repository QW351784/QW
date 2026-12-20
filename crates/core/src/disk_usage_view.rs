//! Layout of the disk-usage view, as plain data: which folders and files fill the list beside the
//! treemap, in what order and at what depth, which rectangle belongs to which node, and the
//! breadcrumb above them. No UI types here, so any renderer (GPUI or a test) can use it.

use crate::disk_usage::{DiskTree, Metric};
use crate::treemap::{Rect, squarify};

/// One treemap tile: a direct child of the shown node and the rectangle it takes inside the
/// bounds the layout was asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    /// The node the tile stands for (a direct child of the shown node).
    pub node: usize,
    /// Where the tile goes, in the bounds' own coordinate space.
    pub rect: Rect,
    /// Share of the shown node's size in the metric, 0..=1.
    pub share: f32,
}

/// A line of the list beside the treemap: a node below the shown one, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The node (folder or file) the line stands for.
    pub node: usize,
    /// 0 for a direct child of the shown node, one more for each level down.
    pub depth: u16,
}

/// Tiles for the direct children of `node`, largest first, tiling `bounds` without overlap.
/// Zero-sized children get no tile (an empty folder takes no room).
pub fn treemap(tree: &DiskTree, node: usize, metric: Metric, bounds: Rect) -> Vec<Tile> {
    if bounds.w <= 0.0 || bounds.h <= 0.0 {
        return Vec::new();
    }
    let children = tree.sorted_children(node, metric);
    if children.is_empty() {
        return Vec::new();
    }
    let weights: Vec<u64> = children
        .iter()
        .map(|&c| tree.weight(c as usize, metric))
        .collect();
    let total: u64 = weights.iter().sum();
    let rects = squarify(&weights, bounds);
    children
        .iter()
        .zip(rects)
        .zip(&weights)
        .map(|((&c, rect), &w)| Tile {
            node: c as usize,
            rect,
            share: if total > 0 {
                w as f32 / total as f32
            } else {
                0.0
            },
        })
        .collect()
}

/// The list's lines below `node`: every descendant with room (zero-sized children are left out,
/// like their tiles), folders and files together, largest first at each level, depth first.
pub fn rows(tree: &DiskTree, node: usize, metric: Metric) -> Vec<Row> {
    let mut out = Vec::new();
    let mut stack: Vec<(u32, u16)> = tree
        .sorted_children(node, metric)
        .into_iter()
        .rev()
        .map(|c| (c, 0))
        .collect();
    while let Some((n, depth)) = stack.pop() {
        let n = n as usize;
        out.push(Row { node: n, depth });
        if tree.is_dir(n) {
            let next = depth.saturating_add(1);
            for c in tree.sorted_children(n, metric).into_iter().rev() {
                stack.push((c, next));
            }
        }
    }
    out
}

/// The way from the scanned root down to `node`, both included; empty when `node` isn't in the
/// tree.
pub fn breadcrumb(tree: &DiskTree, node: usize) -> Vec<usize> {
    if node >= tree.len() {
        return Vec::new();
    }
    let mut path = Vec::new();
    let mut cur = Some(node);
    while let Some(n) = cur {
        path.push(n);
        cur = tree.parent(n);
    }
    path.reverse();
    path
}

/// Human-readable size of node `node` in `metric`, in the app's size units (`KB`/`MB`/...).
pub fn size_text(tree: &DiskTree, node: usize, metric: Metric) -> String {
    crate::format::format_size(tree.weight(node, metric))
}

/// Share as the list shows it: one decimal and a percent sign (`12.3%`).
pub fn share_text(share: f32) -> String {
    format!("{:.1}%", share * 100.0)
}

/// The tile under the point (`x`, `y`) in the bounds the tiles were laid out in, if any. Used for
/// clicks, hover and tooltips.
pub fn tile_at(tiles: &[Tile], x: f32, y: f32) -> Option<usize> {
    tiles
        .iter()
        .find(|t| point_in(&t.rect, x, y))
        .map(|t| t.node)
}

fn point_in(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk_usage::Progress as WalkProgress;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    fn tree_for(dir: &Path) -> DiskTree {
        DiskTree::build(dir, &AtomicBool::new(false), &WalkProgress::default())
    }

    fn sample() -> (tempfile::TempDir, DiskTree) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::create_dir(root.join("docs")).expect("mkdir");
        fs::create_dir(root.join("docs/sub")).expect("mkdir");
        fs::create_dir(root.join("empty")).expect("mkdir");
        fs::write(root.join("docs/a.txt"), vec![0u8; 300]).expect("write");
        fs::write(root.join("docs/b.txt"), vec![0u8; 100]).expect("write");
        fs::write(root.join("docs/sub/c.txt"), vec![0u8; 50]).expect("write");
        fs::write(root.join("top.bin"), vec![0u8; 500]).expect("write");
        let tree = tree_for(root);
        (tmp, tree)
    }

    #[test]
    fn tiles_cover_the_bounds_in_size_order() {
        let (_tmp, tree) = sample();
        let bounds = Rect::new(0.0, 0.0, 400.0, 200.0);
        let tiles = treemap(&tree, 0, Metric::Logical, bounds);
        let names: Vec<&str> = tiles.iter().map(|t| tree.name(t.node)).collect();
        assert_eq!(names, ["top.bin", "docs"]); // "empty" has no room, so no tile
        let area: f32 = tiles.iter().map(|t| t.rect.area()).sum();
        assert!((area - bounds.area()).abs() < 1.0);
        assert!((tiles[0].share - 500.0 / 950.0).abs() < 1e-4);
        assert!((tiles[0].share + tiles[1].share - 1.0).abs() < 1e-4);
        for t in &tiles {
            assert!(t.rect.x >= -0.01 && t.rect.y >= -0.01);
            assert!(t.rect.x + t.rect.w <= bounds.w + 0.1);
            assert!(t.rect.y + t.rect.h <= bounds.h + 0.1);
        }
        assert!(treemap(&tree, 0, Metric::Logical, Rect::new(0.0, 0.0, 0.0, 10.0)).is_empty());
    }

    #[test]
    fn rows_are_depth_first_largest_first() {
        let (_tmp, tree) = sample();
        let rows = rows(&tree, 0, Metric::Logical);
        let listed: Vec<(String, u16)> = rows
            .iter()
            .map(|r| (tree.name(r.node).to_string(), r.depth))
            .collect();
        // top.bin (500) then docs (450) -> a.txt (300), b.txt (100), sub (50) -> c.txt (50)
        let want: Vec<(String, u16)> = [
            ("top.bin", 0),
            ("docs", 0),
            ("docs/a.txt", 1),
            ("docs/b.txt", 1),
            ("docs/sub", 1),
            ("docs/sub/c.txt", 2),
        ]
        .into_iter()
        .map(|(n, d)| {
            let name = n.rsplit('/').next().unwrap_or(n);
            (name.to_string(), d)
        })
        .collect();
        assert_eq!(listed, want);
        assert!(listed.iter().all(|(n, _)| n != "empty"));
    }

    #[test]
    fn breadcrumb_runs_from_root_to_node() {
        let (tmp, tree) = sample();
        let leaf = tree.find(&tmp.path().join("docs/sub/c.txt")).expect("leaf");
        let crumbs: Vec<&str> = breadcrumb(&tree, leaf)
            .into_iter()
            .map(|n| tree.name(n))
            .collect();
        assert_eq!(crumbs.last(), Some(&"c.txt"));
        assert_eq!(crumbs.get(crumbs.len() - 2), Some(&"sub"));
        assert_eq!(crumbs.first().copied(), Some(tree.name(0)));
        assert_eq!(breadcrumb(&tree, 0).len(), 1);
        assert!(breadcrumb(&tree, 9999).is_empty());
    }

    #[test]
    fn hit_testing_and_texts() {
        let (_tmp, tree) = sample();
        let bounds = Rect::new(10.0, 20.0, 300.0, 150.0);
        let tiles = treemap(&tree, 0, Metric::Logical, bounds);
        assert_eq!(tiles.len(), 2);
        for t in &tiles {
            let cx = t.rect.x + t.rect.w / 2.0;
            let cy = t.rect.y + t.rect.h / 2.0;
            assert_eq!(tile_at(&tiles, cx, cy), Some(t.node));
        }
        assert_eq!(tile_at(&tiles, 0.0, 0.0), None);
        assert_eq!(
            size_text(&tree, 0, Metric::Logical),
            crate::format::format_size(950)
        );
        assert_eq!(share_text(0.125), "12.5%");
    }

    #[test]
    fn a_file_has_no_rows_and_no_tiles() {
        let (tmp, tree) = sample();
        let top = tree.find(&tmp.path().join("top.bin")).expect("top");
        assert!(rows(&tree, top, Metric::Logical).is_empty());
        assert!(treemap(&tree, top, Metric::Logical, Rect::new(0.0, 0.0, 10.0, 10.0)).is_empty());
    }
}
