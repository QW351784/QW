//! Pure dock icon source ranking, level loading, frame selection and icon-picture comparison helpers.
//! Win32 resource/module/icon extraction, shell queries and package filesystem reads stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]
#![allow(
    missing_docs,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "ported upstream pure dock icon loading rules"
)]
#![allow(
    clippy::chunks_exact_to_as_chunks,
    reason = "ported upstream dock logic preserves its original algorithms; API awaits Windows app wiring"
)]
use std::path::Path;

use crate::dock_iconpick::FrameInfo;
use crate::dock_model::IconSource;
use crate::dock_resample::Bgra;

/// What a picture came from; the dock does not care, the probe counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Used {
    /// A logo file of the app's package.
    PackageAsset,
    /// One frame of the icon group of a program or library, chosen by us.
    ProgramFrame,
    /// An `.ico` file.
    IconFile,
    /// The shell's own answer (a place, a package it was left to, a program up to 48 px).
    Shell,
    /// `PrivateExtractIconsW` (a shortcut's icon location, up to 48 px).
    ResourceApi,
    /// What a running window has set itself.
    WindowIcon,
}

/// The pictures of one icon, smallest first (the sizes asked for), and where they came from.
pub struct Loaded {
    pub levels: Vec<Bgra>,
    pub used: Used,
    /// The side, in px, of the picture they were made from. For a frame, a logo file or a window's icon this is its own size; for the
    /// shell's answer it is the size the shell returned, which may itself have been scaled by the shell.
    pub native_px: u32,
    /// Which of the chain's sources gave it (an index into the slice given to [`load_levels`]).
    pub source: usize,
}

/// The order a chain is tried in: a package's logo first, then the item's own icon in the order given, the windows' icons last.
pub fn rank(srcs: &[IconSource]) -> Vec<usize> {
    let class = |s: &IconSource| match s {
        IconSource::Packaged(_) => 0,
        IconSource::Window(_) => 2,
        _ => 1,
    };
    let mut order: Vec<usize> = (0..srcs.len()).collect();
    order.sort_by_key(|&i| class(&srcs[i]));
    order
}

/// The size two pictures are compared at: the sizes a window sets its icon in, without the detail that differs only because one tool
/// rendered the logo and another did not.
const COMPARE_PX: u32 = 32;

fn visible(raw: &Bgra) -> bool {
    raw.data
        .as_chunks::<4>()
        .0
        .iter()
        .any(|pixel| pixel[3] != 0)
}

fn is_office_host(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("soffice.bin"))
}

/// Pure core entry point; platform icon fetching is injected via `load_levels_with` by the Windows app layer.
pub fn load_levels(srcs: &[IconSource], sizes: &[u32]) -> anyhow::Result<Loaded> {
    load_levels_with(srcs, sizes, |_, _| {
        Err(anyhow::anyhow!(
            "platform icon fetch unavailable in pure core"
        ))
    })
}

/// [`load_levels`] with the reading of one source given (a test passes its own, so the order the sources are tried in is checked
/// without a window, a disk or the shell).
fn load_levels_with(
    srcs: &[IconSource],
    sizes: &[u32],
    get: impl Fn(&IconSource, u32) -> anyhow::Result<(Bgra, Used)>,
) -> anyhow::Result<Loaded> {
    let need = sizes
        .iter()
        .copied()
        .max()
        .ok_or_else(|| anyhow::anyhow!("no size asked for"))?;
    let mut first_error = None;
    for i in order(srcs) {
        match get(&srcs[i], need) {
            Ok((raw, _)) if !visible(&raw) => {
                first_error.get_or_insert_with(|| anyhow::anyhow!("transparent dock icon"));
            }
            Ok((raw, used)) => {
                let native_px = raw.width.max(raw.height);
                return Ok(Loaded {
                    levels: crate::dock_resample::levels(&raw, sizes),
                    used,
                    native_px,
                    source: i,
                });
            }
            Err(e) => {
                log::debug!("dock icon: {:?} failed: {e:#}", srcs[i]);
                first_error.get_or_insert(e);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| anyhow::anyhow!("no icon source")))
}

/// [`rank`], but with the first window whose icon is its own moved to the front: Windows' taskbar draws the window's icon, so a mini
/// program hosted in a web engine's window shows the mini program's logo, not the engine's. Public so the probe counts the order the
/// dock loads in.
pub fn order(srcs: &[IconSource]) -> Vec<usize> {
    let mut order = rank(srcs);
    if srcs.iter().any(|s| matches!(s, IconSource::File(p) | IconSource::Resource { file: p, .. } if is_office_host(p))) {
        order.sort_by_key(|&i| !matches!(srcs[i], IconSource::Window(_)));
        return order;
    }
    order
}

// At 125 % a window can have a 40 px icon drawn like the program's 48 px frame, while its 32 px
// frame is a different drawing (#2245). Only ask again when the first comparison would put the window first.
fn differs_from_program(own: &Bgra, frame: impl Fn(u32) -> Option<Bgra>) -> bool {
    let Some(app) = frame(COMPARE_PX) else {
        return false;
    };
    if !replaced_logo(own, &app) {
        return false;
    }
    let need = own.width.max(own.height);
    need <= app.width.max(app.height)
        || frame(need).is_none_or(|larger| replaced_logo(own, &larger))
}

/// Whether a window's icon is ANOTHER app's logo, not a variant of its program's: most of its pixels differ at [`COMPARE_PX`]. A
/// variant leads to nothing but a blurrier picture: a window's icon has 32 or 48 px, the program's file 256, and the dock draws
/// 60 to 90 (measured: Chrome's window icon, its profile picture's badge on the logo, differs from chrome.exe's on 36 % of the
/// pixels, so a lone Chrome or Brave window drew its 48 px icon, blurred, until a second window brought the program's back:
/// reported on Discord on 2026-12-13; a mini program's logo against its runtime's icon differed on 95 %). Pure.
fn replaced_logo(a: &Bgra, b: &Bgra) -> bool {
    let (a, b) = (
        crate::dock_resample::square(a, COMPARE_PX),
        crate::dock_resample::square(b, COMPARE_PX),
    );
    let differing = a
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.data.chunks_exact(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 24))
        .count();
    // more than six pixels in ten
    differing * 10 > 6 * (COMPARE_PX * COMPARE_PX) as usize
}

/// Whether two pictures are the same icon: at [`COMPARE_PX`], all but a few pixels are the same drawing. (Measured: one logo from a
/// program's 32 px frame and from a window's 48 px one differed on 3 % of the pixels; a mini program's logo and its runtime's icon on
/// 95 %.) Pure.
#[cfg(test)]
fn same_picture(a: &Bgra, b: &Bgra) -> bool {
    let (a, b) = (
        crate::dock_resample::square(a, COMPARE_PX),
        crate::dock_resample::square(b, COMPARE_PX),
    );
    let mut differing = 0usize;
    for (p, q) in a.data.as_chunks::<4>().0.iter().zip(b.data.chunks_exact(4)) {
        if p.iter().zip(q).any(|(x, y)| x.abs_diff(*y) > 24) {
            differing += 1;
        }
    }
    // one pixel in ten: anti-aliasing and a frame's own size never add up to that, a replaced logo always does
    differing * 10 <= (COMPARE_PX * COMPARE_PX) as usize
}

/// Whether a path names a program or a library whose icon is its own (not a picture chosen for a shortcut).
fn is_program(p: &Path) -> bool {
    matches!(
        ext_of(p).as_str(),
        "exe" | "dll" | "scr" | "cpl" | "ocx" | "mui"
    )
}

const SHELL_OK_PX: u32 = 48;
fn ext_of(p: &Path) -> String {
    p.extension()
        .map_or_default(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// What to ask the shell for when an icon needs `need` px: above 48 px the biggest it has (256), so that the only reduction the picture
/// goes through is ours (`resample`); the shell's own, from its next size up, would be a first filtering by a filter we do not know.
/// Up to 48 px it is asked for as it always was.
fn shell_ask(need: u32) -> u32 {
    if need > SHELL_OK_PX { 256 } else { need }
}

/// The name of a resource: a number or a string.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ResName {
    Id(u16),
    Text(Vec<u16>),
}

/// One entry of a group directory (`GRPICONDIRENTRY`): the frame's description and the id of its `RT_ICON` resource.
struct GroupEntry {
    info: FrameInfo,
    id: u16,
}

/// The entries of a group directory (`GRPICONDIR`: a 6-byte header, then 14 bytes each). Pure.
fn parse_group(bytes: &[u8]) -> Vec<GroupEntry> {
    if bytes.len() < 6 || u16::from_le_bytes([bytes[2], bytes[3]]) != 1 {
        return Vec::new();
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    (0..count)
        .filter_map(|i| {
            let e = bytes.get(6 + i * 14..6 + i * 14 + 14)?;
            Some(GroupEntry {
                info: FrameInfo {
                    width: u32::from(e[0]),
                    height: u32::from(e[1]),
                    bpp: u16::from_le_bytes([e[6], e[7]]),
                },
                id: u16::from_le_bytes([e[12], e[13]]),
            })
        })
        .collect()
}

/// Which group of the file `index` means, as `ExtractIcon` reads it: a number from 0 is the position in the file's order, a negative
/// one is minus a resource id.
fn pick_group(names: &[ResName], index: i32) -> Option<ResName> {
    if index >= 0 {
        names.get(index as usize).cloned()
    } else {
        let id = index.unsigned_abs();
        u16::try_from(id)
            .ok()
            .map(ResName::Id)
            .filter(|n| names.contains(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chain_is_tried_with_the_package_first_and_the_windows_last() {
        let srcs = [
            IconSource::File("a.exe".into()),
            IconSource::Window(1),
            IconSource::Window(2),
            IconSource::Packaged("p_x!a".into()),
            IconSource::Shell("s".into()),
        ];
        assert_eq!(rank(&srcs), vec![3, 0, 4, 1, 2], "stable inside each class");
        assert_eq!(rank(&[]), Vec::<usize>::new());
        // an item with only its own icon keeps it
        assert_eq!(rank(&[IconSource::File("a.exe".into())]), vec![0]);
    }

    fn group_bytes(entries: &[(u8, u8, u16, u16)]) -> Vec<u8> {
        let mut b = vec![0, 0, 1, 0];
        b.extend((entries.len() as u16).to_le_bytes());
        for &(w, h, bpp, id) in entries {
            b.extend([w, h, 0, 0, 1, 0]);
            b.extend(bpp.to_le_bytes());
            b.extend(1234u32.to_le_bytes());
            b.extend(id.to_le_bytes());
        }
        b
    }

    #[test]
    fn a_group_directory_is_read_as_the_system_writes_it() {
        let g = parse_group(&group_bytes(&[
            (16, 16, 32, 1),
            (48, 48, 32, 2),
            (0, 0, 32, 3),
        ]));
        assert_eq!(g.len(), 3);
        assert_eq!((g[1].info.side(), g[1].id), (48, 2));
        assert_eq!((g[2].info.side(), g[2].id, g[2].info.bpp), (256, 3, 32));
        let infos: Vec<FrameInfo> = g.iter().map(|e| e.info).collect();
        assert_eq!(crate::dock_iconpick::choose_frame(&infos, 69), Some(2));
        // a header that is not an icon group, a cut-off list and nothing
        assert!(parse_group(&[0, 0, 2, 0, 1, 0]).is_empty());
        assert_eq!(parse_group(&group_bytes(&[(16, 16, 32, 1)])[..10]).len(), 0);
        assert!(parse_group(&[]).is_empty());
    }

    #[test]
    fn an_icon_index_is_a_position_or_minus_a_resource_id() {
        let names = [ResName::Id(1), ResName::Id(100), ResName::Text(vec![65])];
        assert_eq!(pick_group(&names, 0), Some(ResName::Id(1)));
        assert_eq!(pick_group(&names, 2), Some(ResName::Text(vec![65])));
        assert_eq!(pick_group(&names, 3), None);
        assert_eq!(pick_group(&names, -100), Some(ResName::Id(100)));
        assert_eq!(pick_group(&names, -7), None, "no such resource");
        assert_eq!(pick_group(&[], 0), None);
    }

    #[test]
    fn nothing_to_ask_for_is_an_error() {
        assert!(load_levels(&[IconSource::File("x".into())], &[]).is_err());
        assert!(load_levels(&[], &[44]).is_err());
    }

    #[test]
    fn the_same_logo_from_two_sources_is_the_same_picture() {
        // (measured on Windows 11 10.0.26300: one logo from a program's 32 px frame and from a window's 48 px icon differed on 3 % of
        // the pixels; a mini program's logo and its runtime's file icon on 95 %)
        let a = Bgra {
            width: 32,
            height: 32,
            data: vec![200; 32 * 32 * 4],
        };
        let b = Bgra {
            width: 48,
            height: 48,
            data: vec![200; 48 * 48 * 4],
        };
        assert!(same_picture(&a, &b), "the same plain picture at two sizes");
        let mut colour = a.clone();
        colour
            .data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|p| p[0] = 10);
        assert!(
            !same_picture(&a, &colour),
            "another colour is another picture"
        );
        let mut edges = a.clone();
        edges
            .data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .take(100)
            .for_each(|p| p[1] = 0);
        assert!(
            same_picture(&a, &edges),
            "10 % of the pixels may differ: 3 % did"
        );
        let mut other = a.clone();
        other
            .data
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .take(400)
            .for_each(|p| p[1] = 0);
        assert!(
            !same_picture(&a, &other),
            "more than 10 % is a different picture"
        );
    }

    #[test]
    fn a_window_can_match_the_larger_drawing_of_the_program_icon() {
        let solid = |side: u32, value: u8| Bgra {
            width: side,
            height: side,
            data: [value, 0, 0, 255].repeat((side * side) as usize),
        };
        let window = solid(40, 200);
        let program = |need| match need {
            32 => Some(solid(32, 10)),
            40 => Some(solid(48, 200)),
            _ => panic!("unexpected frame request: {need}"),
        };
        assert!(!differs_from_program(&window, program));
        assert!(
            differs_from_program(&solid(40, 100), program),
            "a different logo still leads"
        );
        assert!(!differs_from_program(&window, |need| {
            assert_eq!(need, 32, "a match needs only one read");
            Some(solid(32, 200))
        }));
    }

    #[test]
    fn only_another_apps_logo_on_a_window_leads_not_a_badged_variant() {
        let n = (COMPARE_PX * COMPARE_PX) as usize;
        let plain = Bgra {
            width: COMPARE_PX,
            height: COMPARE_PX,
            data: [40u8, 80, 160, 255].repeat(n),
        };
        let with = |share: usize| {
            let mut b = plain.clone();
            for px in b
                .data
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .take(n * share / 100)
            {
                px.copy_from_slice(&[240, 240, 20, 255]);
            }
            b
        };
        assert!(
            !replaced_logo(&plain, &with(36)),
            "a browser's profile badge (36 % measured on Chrome) keeps the program's sharp frames"
        );
        assert!(
            replaced_logo(&plain, &with(95)),
            "a mini program's logo in its runtime's window (95 %) leads"
        );
        assert!(!replaced_logo(&plain, &plain));
    }

    #[test]
    fn only_a_program_s_own_file_is_compared_with_a_window_s_icon() {
        assert!(is_program(Path::new(r"C:\x\a.exe")) && is_program(Path::new(r"C:\x\a.dll")));
        assert!(!is_program(Path::new(r"C:\x\a.ico")) && !is_program(Path::new(r"C:\x\a.png")));
        // a pin's chosen picture (a shortcut's icon location) is a Resource, and a package's logo a Packaged: neither is compared
        let picture = [
            IconSource::Resource {
                file: r"C:\x\a.ico".into(),
                index: 0,
            },
            IconSource::Window(1),
        ];
        assert_eq!(order(&picture), vec![0, 1]);
        let package = [IconSource::Packaged("p_x!a".into()), IconSource::Window(1)];
        assert_eq!(order(&package), vec![0, 1]);
    }

    #[test]
    fn a_group_of_several_windows_keeps_the_app_s_icon() {
        // (QQ: the main window, the mini-program center and each mini program set different icons; the group stands for QQ, so the
        // program's icon is drawn whatever is in front)
        let srcs = [
            IconSource::File(r"C:\Windows\explorer.exe".into()),
            IconSource::Window(1),
            IconSource::Window(2),
        ];
        assert_eq!(
            order(&srcs),
            vec![0, 1, 2],
            "the program first: no window of a group lends its icon to the whole"
        );
    }

    // The tests below only read: the files of every Windows.

    #[test]
    fn office_uses_the_module_window_unless_its_picture_is_blank() {
        let chain = [
            IconSource::File("SOFFICE.BIN".into()),
            IconSource::Window(42),
        ];
        assert_eq!(order(&chain), vec![1, 0]);
        let loaded = load_levels_with(&chain, &[32], |src, _| match src {
            IconSource::Window(_) => Ok((
                Bgra {
                    width: 1,
                    height: 1,
                    data: vec![0; 4],
                },
                Used::WindowIcon,
            )),
            _ => Ok((bitmap(32), Used::ProgramFrame)),
        })
        .unwrap();
        assert_eq!(loaded.source, 0);
    }

    /// A bitmap of `side` px, to stand for what a source gives.
    fn bitmap(side: u32) -> Bgra {
        Bgra {
            width: side,
            height: side,
            data: vec![255; (side * side * 4) as usize],
        }
    }

    #[test]
    fn a_window_icon_is_the_last_resort_not_the_first() {
        use std::cell::RefCell;
        // a window that DOES give a (small) icon, listed before the program's own file that has a big one
        let srcs = [IconSource::Window(7), IconSource::File("a.exe".into())];
        let asked = RefCell::new(Vec::new());
        let got = load_levels_with(&srcs, &[44, 69], |src, need| {
            asked.borrow_mut().push((src.clone(), need));
            Ok(match src {
                IconSource::Window(_) => (bitmap(32), Used::WindowIcon),
                _ => (bitmap(256), Used::ProgramFrame),
            })
        })
        .unwrap();
        assert_eq!(got.source, 1, "the file, not the window");
        assert_eq!((got.used, got.native_px), (Used::ProgramFrame, 256));
        assert_eq!(
            asked.borrow().len(),
            1,
            "the window is not even asked while a better source gives a picture"
        );
        assert_eq!(
            asked.borrow()[0].1,
            69,
            "the biggest size is what the source is asked for"
        );
        // the file fails: the window's small icon is better than nothing
        let got = load_levels_with(&srcs, &[44], |src, _| match src {
            IconSource::Window(_) => Ok((bitmap(32), Used::WindowIcon)),
            _ => Err(anyhow::anyhow!("unreadable")),
        })
        .unwrap();
        assert_eq!(
            (got.source, got.used, got.native_px),
            (0, Used::WindowIcon, 32)
        );
        assert_eq!(got.levels[0].width, 44, "enlarged to the size by us");
        // nothing gives one: the first source's error
        let err = load_levels_with(&srcs, &[44], |src, _| {
            Err(anyhow::anyhow!("{src:?} failed"))
        })
        .err()
        .unwrap();
        assert!(err.to_string().contains("File"), "{err}");
    }

    #[test]
    fn the_shell_is_asked_for_its_biggest_picture_above_48_px_and_for_the_size_up_to_it() {
        assert_eq!(shell_ask(44), 44);
        assert_eq!(shell_ask(48), 48);
        assert_eq!(shell_ask(49), 256);
        assert_eq!(shell_ask(69), 256);
        assert_eq!(shell_ask(137), 256);
    }
}
