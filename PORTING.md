# QW porting status

QW is Arke plus panels and features ported from RustyFiles and Files. Everything here is pure
Rust; Files (C# / WinUI 3) contributes feature ideas only, never code.

## Ported into `arke-core` (pure Rust, Windows-only app; unit tests also run on the Linux build box)

| Module | From | What it does |
|---|---|---|
| `disk_usage.rs` | RustyFiles `rf-win/diskusage.rs` | Background folder walk kept as a compact tree (names/parents/sizes in flat arrays), `Logical` and `Allocated` metrics, live progress, cancel, skipped counter |
| `treemap.rs` | RustyFiles `rf-core/treemap.rs` | Squarified treemap layout (Bruls et al.) for the disk-usage view |
| `disk_usage_view.rs` | own | Pure layout data for the disk-usage page: treemap tiles for a node and bounds, depth-first size-ordered list rows, breadcrumb, tile hit-testing (`tile_at`), size and share texts |
| `duplicates_view.rs` | own | State of the duplicates tab: flattened rows (heading + files), three-state group checkbox, per-file ticks, `freed()` total, and `remove_ticked()` which re-checks each file (`unchanged`) before handing it to the caller's remover (Recycle Bin) |
| `duplicates.rs` | RustyFiles `rf-win/duplicates.rs` | Duplicate finder: size -> first 64 KiB SHA-256 -> whole-file SHA-256, hard links folded into one entry, background `DupScan` with progress and cancel, `unchanged()` check before removal, `default_ticks()` (keep newest, never tick hard links) and `ticked_waste()` |
| `dual_pane.rs` | own | Split-tab state: two panes with own folder, back/forward history, selection and sort; `SplitAxis::Horizontal/Vertical` (top/bottom split), clamped divider ratio, focus, swap, synced browsing; JSON round-trip |
| `git_status.rs` | Files git panel concept, own design | Read-only Git status in plain Rust (no git library): discover repo (also `.git` pointer files), `HEAD` branch / detached commit via loose refs or `packed-refs`, parse `.git/index` v2/v3 and compare size + mtime for Modified/Missing, walk untracked files |
| `transfer_record.rs` | RustyFiles resume-copy concept, own design | Resumable copy records: source/destination, total and done bytes, source size + mtime fingerprint; `can_resume()`, `resume_offset()`, `resume()` continues at the recorded offset, stops on cancel to Paused, refuses a changed source; JSON `TransferJournal` with upsert / remove_done |
| `file_meta.rs` | Files property columns concept, own design | Metadata for details / property columns: size, folder flag, read-only, created/modified/accessed times, permission text + hard links + owner on Unix, link count on Windows |
| `tags.rs` | Files app concept, own design | Colored tag store (default palette, add/rename/recolor/remove, per-tag counts), path assignments that follow renames/moves, batch assign/unassign and `filter_by_tag`, `tag:name` query parsing, JSON load/save written atomically |
| `bulk_rename.rs` | RustyFiles `rf-core/rename.rs` | Bulk rename name computation (no I/O): find/replace (literal or regex), `{n}`/`{name}`/`{ext}`/`{date}`/`{created}`/`{today}` templates, case, prefix/suffix; Windows name validation per item; duplicate and sibling collision checks; File Explorer `name (1)` numbering; swap-safe rename `plan()` through temp names; `tidy_name()` repair; in-place multi-name `Edit` replay |
| `organize/` | RustyFiles `rf-core/organize/` | Folder organizer rules: conditions (name contains/starts/ends/wildcard, extension list, kind, size, age, All/Any join), actions (move to folder, move to template folder, rename template, Recycle Bin); JSON `Rule` with validation; protected places (Windows, Program Files, AppData, profile root, app's own) refused as source and destination; ignores hidden, partial downloads, app files and shortcuts to the destination; loop detection; collision-free `name (n)` numbering; dry-run `preview_dest` |
| `hash_verify.rs` | own design | Batch checksum panel: MD5 / SHA-1 / SHA-256 / SHA-512 hashed in one pass per file, `Computed` digests with length-aware `matches`, GNU / BSD / bare checksum text parsing (`parse_checksums`, `requests_from_text`), background `HashJob` with progress, cancel and one-shot `take()` |
| `batch_attr.rs` | own design | Batch timestamp / attribute edits: preview plan (no I/O) for fixed, copied or file-name-parsed times (`IMG_20240102_123456`, `2024-01-02 12.34.56`, Unix seconds), Windows attribute bits (`AttrFlags::to_bits` / `from_bits` for FILE_ATTRIBUTE_*), set / clear / toggle actions, extension filter, `apply_read_only` via std permissions |
| `sync.rs` | own design | Folder sync / mirror job: case-insensitive two-sided scan, size + mtime compare (2 s FAT tolerance, optional SHA-256 content check), Update / Mirror one-way modes in either direction plus TwoWay (newer side wins, conflicts reported and their subtrees left alone), type mismatches replaced in one-way modes; ordered plan of Remove / MakeDir / Copy steps, JSON journal saved after every step, `.qwpart` partial copies resumed at the recorded byte offset with the source stamp re-checked, background `SyncJob` with progress and cancel |
| `filediff.rs` | RustyFiles `rf-core/filediff.rs` | File comparison engine: line diff for a side-by-side view (Myers' greedy search on line ids, common prefix/suffix trimmed, capped at `MAX_EDITS` edits into one coarse block, cancellable), rows pairing changed lines, hunk offsets, `changed_span` for the changed middle of a line, `copy_block` to take one hunk from either side while keeping the target's line endings, and streaming `first_difference` / `next_difference` byte comparison |
| `media_duration.rs` | RustyFiles `rf-core/media_duration.rs` | Header-only video duration in 100 ns ticks for MP4/MOV/M4V/M4A/3GP (ISO BMFF `moov`/`mvhd` v0 and v1, fragmented `mvex`/`mehd`) and Matroska/WebM (`Segment` → `Info`, default and custom timestamp scale, f32/f64 duration); seeks past `mdat` and bails at `Cluster`, returns `None` for everything else |
| `panecompare.rs` | RustyFiles `rf-core/panecompare.rs` | Two-pane item comparison: name keys (case-insensitive ASCII and Unicode lowercase, no dotless-ı folding, composed and decomposed names stay apart), 2 s time slack, marks (Unique / Newer / Older / Differs / KindDiffers / ContentDiffers / DiffersInside) with `worth_copying`, per-side summaries, contents-check cache keyed on size + both times, pairs that need a byte check, cancellable chunked `same_reader` (short reads aligned) and `same_content` |
| `treecompare.rs` | RustyFiles `rf-core/treecompare.rs` | Recursive folder-tree compare on top of `panecompare`: depth-first walk over a `TreeSource`, reports every differing item and marks folders that differ inside all the way up, optional contents check, never enters links/junctions, bounded depth (`MAX_DEPTH`), unreadable folders reported and counted, cancellable, bounded memory (`peak_pending`); 100k-file test walks each folder once |
| `ferry.rs` | RustyFiles LAN transfer concept, own design | Pure-std LAN transfer: UDP multicast announcement + `PeerBook` with timeout, length-prefixed JSON frames over TCP, token handshake, per-file SHA-256 check, `.qwpart` staging then atomic rename, path-escape rejection, cancel support |
| `directlook.rs` | RustyFiles preview concept, own design | Preview decision for DirectLook: magic-byte sniffing first then extension (PNG/JPEG/GIF/BMP/WebP/AVIF/MP4/MKV/FLAC/OGG/WAV/AVI/PDF), refuses executables, archives, binaries and files over 128 MiB, detects UTF-8/BOM/UTF-16/legacy encoding, zoom/scroll state |
| `addrcmd.rs` | RustyFiles `rf-core/addrcmd.rs` | Address bar commands: place / command / neither decision against the existing places, URL sniffing, shell launch target (address vs folder), plain-place shortcut for typing ahead, lexical `.` / `..` folding, quoted and unquoted command splitting (full paths with spaces give progressively longer readings), executable name candidates, App Paths key, `~` and `%VAR%` expansion, home-drive rooting and typed path tidying |
| `sortkeys.rs` | RustyFiles `rf-core/sortkeys.rs` | Ranked sort columns beyond the built-in ones: tag rank (lowest position in the user's list, untagged last both ways), folder path ranks (component natural order, folder identity ignores case), cloud sync rank (online-only / available / always here / none), self-contained `RankedSpec` comparator and index sort with folders-first rules, binary-search `patch_ranked` for watcher updates, layout storage as base Name column plus an extra name |
| `openrules.rs` | RustyFiles `rf-core/openrules.rs` | Per-extension Open With lists: extension cleaning and parsing, first matching rule, default and offered programs, extension ownership across lists, program path cleaning and label, self-running types start with the double click left to Windows, reorder, quoted file argument, JSON round-trip |
| `hotkey.rs` | RustyFiles `rf-core/hotkey.rs` | Shortcut key (`.lnk` hotkey) rules: virtual key + HOTKEYF modifier word, key press decisions (clear, complete to Ctrl+Alt, refuse modifier-only / Win / disallowed / Windows-reserved), GPUI key names to virtual keys, text <-> word round-trip including Num keys and hex key names |

## Already in Arke (no port needed)

Dual-pane split, tabs, workspaces, shelf, layout editor, QuickLook preview, MFT index search,
archive extraction and zip in-place editing, verify-after-copy, global hotkey search, command
palette, session restore, recycle bin fast path.

## Not started yet

- App/UI wiring for the ported core modules (disk-usage page with treemap + duplicates tab,
  tag sidebar/filter and badges, git details panel, dual-pane split bar, transfer dialog,
  command palette entries, settings toggles for GPU-cheap animations). The GPUI crates cannot
  be compiled in the Linux build container used so far (missing wayland/xkbcommon/vulkan/
  gstreamer development packages), so no unverified UI code is committed.
- Vertical (top/bottom) split rendering in the app - state is ready in `dual_pane.rs`.
- App-side wiring for `organize/` (rules editor drives `preview_dest`/`Rule::validate`, runner executes `Plan::steps` through the move engine and Recycle Bin).
- App-side wiring for `filediff.rs` (side-by-side compare dialog: `diff_lines`, hunk arrows through `copy_block`, byte-level next difference).
- App-side wiring for `media_duration.rs` (details / preview asks `duration_100ns` first for MP4/MOV/MKV/WebM and falls back to `media_info` when it returns `None`).
- App-side wiring for `sync.rs` (sync dialog drives `build_plan`, shows the step list, starts `SyncJob` with a journal path and offers to resume a saved journal).
- App-side wiring for `hash_verify.rs` (checksum panel) and `batch_attr.rs` (attribute dialog drives `plan()` then the Windows setter).
- App-side wiring for `panecompare.rs` and `treecompare.rs` (taskbar "Compare panes" / expanded compare results drive `compare`/`content_pairs`/`same_content`, and the subfolder walk through `walk` with a disk-backed `TreeSource` on a worker thread, feeding the diff list and marks from `Found`).
- App-side wiring for `addrcmd.rs` (address bar uses `decide`/`is_plain_place`/`tidy_typed_path`/`expand_home`/`expand_vars`; launcher executes `split_command` + `candidate_names`/`app_paths_name`; shortcut hotkey field uses `hotkey::decide`/`text`/`parse`).
- App-side wiring for `sortkeys.rs` (tag, folder-path and sync sort columns in the column menu; rank vectors built off the UI thread, layout file stores `ExtraColumn::stored`).
- App-side wiring for `openrules.rs` (settings page lists rules, Open With menu uses `programs_for`, double click uses `default_program`).
- App-side wiring for `ferry.rs` (transfer dialog drives `announce`/`PeerBook`/`send`) and `directlook.rs` (preview switch drives `plan_for`/`PreviewState`).

See `THIRD_PARTY_NOTICES.md` for the MIT attribution of the RustyFiles ports.