# QW porting status

QW is Arke plus panels and features ported from RustyFiles and Files. Everything here is pure
Rust; Files (C# / WinUI 3) contributes feature ideas only, never code.

## Ported into `arke-core` (pure Rust, tested on Linux and Windows)

| Module | From | What it does |
|---|---|---|
| `disk_usage.rs` | RustyFiles `rf-win/diskusage.rs` | Background folder walk kept as a compact tree (names/parents/sizes in flat arrays), `Logical` and `Allocated` metrics, live progress, cancel, skipped counter |
| `treemap.rs` | RustyFiles `rf-core/treemap.rs` | Squarified treemap layout (Bruls et al.) for the disk-usage view |
| `disk_usage_view.rs` | own | Pure layout data for the disk-usage page: treemap tiles for a node and bounds, depth-first size-ordered list rows, breadcrumb, tile hit-testing (`tile_at`), size and share texts |
| `duplicates_view.rs` | own | State of the duplicates tab: flattened rows (heading + files), three-state group checkbox, per-file ticks, `freed()` total, and `remove_ticked()` which re-checks each file (`unchanged`) before handing it to the caller's remover (Recycle Bin) |
| `duplicates.rs` | RustyFiles `rf-win/duplicates.rs` | Duplicate finder: size -> first 64 KiB SHA-256 -> whole-file SHA-256, hard links folded into one entry, background `DupScan` with progress and cancel, `unchanged()` check before removal, `default_ticks()` (keep newest, never tick hard links) and `ticked_waste()` |
| `tags.rs` | Files app concept, own design | Colored tag store (default palette, add/rename/recolor/remove, per-tag counts), path assignments that follow renames/moves, batch assign/unassign and `filter_by_tag`, `tag:name` query parsing, JSON load/save written atomically |

## Already in Arke (no port needed)

Dual-pane split, tabs, workspaces, shelf, layout editor, QuickLook preview, MFT index search,
archive extraction and zip in-place editing, verify-after-copy, global hotkey search, command
palette, session restore, recycle bin fast path.

## Not started yet

- App/UI wiring for the ported core modules (disk-usage page with treemap + duplicates tab,
  tag sidebar/filter and badges, command palette entries, settings toggles for GPU-cheap
  animations).
- Vertical (top/bottom) split orientation - Arke's split is left/right only.
- Shell property columns, Git side panel, resume copy, Ferry-style LAN transfer, DirectLook
  preview switch.

See `THIRD_PARTY_NOTICES.md` for the MIT attribution of the RustyFiles ports.