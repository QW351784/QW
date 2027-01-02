//! Who a running window belongs to, in the terms a pin of a Windows taskbar is written in.
//! Pure identity rules: process-id injection, implicit shortcut ids, process user model id buffer parsing and WindowsApps path handling.
//! Win32 process queries, shortcut reading and package manifest resolution stay in the Windows application layer.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "ported pure logic awaits Windows application wiring"
)]
#![allow(
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    reason = "ported upstream pure dock helpers"
)]

use crate::fast::Map as HashMap;

use crate::dock_model::{is_web_app, looks_packaged};
use crate::taskbar_groups::Task;

/// A program path as the ids are kept: lower case, backslashes.
fn program_key(p: &std::path::Path) -> String {
    p.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Gives the task windows that set no id of their own the id a Start Menu shortcut of their program carries, but only when some
/// process of that program already uses it: a shortcut cannot re-group a program whose own processes do not carry it (an ordinary
/// cmd.exe is not made part of an Anaconda shortcut's app), while a runtime whose main process sets `QQ` and whose helper processes
/// set nothing gets every window under one button, as Explorer groups them - even when the main window is in the tray and only a
/// helper's window is on the task list. `shortcut_ids` answers a program's shortcut ids, `in_use` the one of them a running process
/// of that program uses. Pure, so the rule is tested with made tasks.
pub fn with_implicit_ids(
    tasks: Vec<Task>,
    shortcut_ids: impl Fn(&std::path::Path) -> Vec<String>,
    in_use: impl Fn(&std::path::Path, &[String]) -> Option<String>,
) -> Vec<Task> {
    let mut decided: HashMap<String, Option<String>> = HashMap::default();
    tasks
        .into_iter()
        .map(|mut t| {
            if t.app_id.is_none()
                && let Some(exe) = &t.exe
            {
                let id = decided.entry(program_key(exe)).or_insert_with(|| {
                    let candidates = shortcut_ids(exe);
                    if candidates.is_empty() {
                        return None;
                    }
                    in_use(exe, &candidates).filter(|id| {
                        candidates
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(id))
                    })
                });
                t.app_id = id.clone();
            }
            t
        })
        .collect()
}

/// The explicit id in a `ProcessUserModelId` buffer, when the flags say it holds one. Pure, so the layout is tested without a process.
fn explicit_aumid_from_info(buf: &[u8], written: u32) -> Option<String> {
    let written = written as usize;
    if written < 6 || written > buf.len() {
        return None;
    }
    let flags = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    let len = u16::from_le_bytes(buf[4..6].try_into().ok()?) as usize;
    // 0x1000: an explicit AppUserModelID (not the program's path or the launching shortcut). The length counts bytes, not characters.
    if flags & 0x1000 == 0 || len == 0 || !len.is_multiple_of(2) || 6 + len > written {
        return None;
    }
    let units: Vec<u16> = buf[6..6 + len]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let id = String::from_utf16_lossy(&units);
    let id = id.trim_end_matches('\0');
    (!id.is_empty()).then(|| id.to_string())
}

/// Gives every task window that sets no AppUserModelID the one its process has (the explicit id it set, else its package's), asked
/// with `lookup` once per process.
pub fn with_process_ids(
    tasks: Vec<Task>,
    mut lookup: impl FnMut(u32) -> Option<String>,
) -> Vec<Task> {
    let mut seen: HashMap<u32, Option<String>> = HashMap::default();
    tasks
        .into_iter()
        .map(|mut t| {
            if t.app_id.is_none() {
                t.app_id = seen.entry(t.pid).or_insert_with(|| lookup(t.pid)).clone();
            }
            use_store_id(&mut t, |_| None);
            t
        })
        .collect()
}

fn windows_apps_exe(exe: &std::path::Path) -> Option<(&std::path::Path, &str, String)> {
    let root = exe.ancestors().find(|p| {
        p.parent()
            .and_then(|d| d.file_name())
            .is_some_and(|s| s.eq_ignore_ascii_case("WindowsApps"))
    })?;
    let full = root.file_name()?.to_str()?;
    if !full.contains('_') {
        return None;
    }
    let relative = exe.strip_prefix(root).ok()?.to_str()?.replace('/', "\\");
    Some((root, full, relative))
}

/// Keep explicit package entries, browser sites and commands with their own relaunch target separate.
pub fn use_store_id(t: &mut Task, resolve: impl FnOnce(&std::path::Path) -> Option<String>) {
    let Some(exe) = &t.exe else { return };
    if t.relaunch.is_some()
        || t.app_id.as_deref().is_some_and(|id| {
            looks_packaged(id)
                || is_web_app(&id.to_ascii_lowercase())
                || exe
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("firefox.exe"))
        })
    {
        return;
    }
    if let Some(id) = resolve(exe) {
        t.app_id = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskbar_groups::grouped;
    use std::path::PathBuf;

    fn task(hwnd: isize, pid: u32, exe: &str, id: Option<&str>) -> Task {
        Task {
            hwnd,
            title: String::new(),
            pid,
            exe: Some(PathBuf::from(exe)),
            app_id: id.map(String::from),
            minimized: false,
            relaunch: None,
        }
    }

    const TELEGRAM: &str =
        "TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store";
    const WHATSAPP: &str = "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App";

    #[test]
    fn a_window_without_an_id_takes_its_process_s_and_one_with_an_id_keeps_it() {
        let tasks = vec![
            task(
                1,
                10,
                r"C:\Program Files\WindowsApps\telegrammessengerllp.telegramdesktop_7.3.3.0_x64__t4vj0pshhgkwm\telegram.exe",
                None,
            ),
            task(
                2,
                11,
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                Some("Chrome"),
            ),
            task(
                3,
                12,
                r"C:\Users\x\AppData\Local\Discord\app-1\discord.exe",
                None,
            ),
            task(
                4,
                13,
                r"C:\Program Files\WindowsApps\5319275a.whatsappdesktop_2.2642.101.0_x64__cv1g1gvanyjgm\whatsapp.root.exe",
                None,
            ),
        ];
        let out = with_process_ids(tasks, |pid| match pid {
            10 => Some(TELEGRAM.to_string()),
            13 => Some(WHATSAPP.to_string()),
            11 => Some("never asked".to_string()),
            _ => None,
        });
        assert_eq!(out[0].app_id.as_deref(), Some(TELEGRAM));
        assert_eq!(
            out[1].app_id.as_deref(),
            Some("Chrome"),
            "the window's own id wins"
        );
        assert_eq!(
            out[2].app_id, None,
            "a program that sets neither id stays grouped by its path"
        );
        assert_eq!(out[0].group(), TELEGRAM.to_lowercase());
        assert_eq!(out[3].group(), WHATSAPP.to_lowercase());
    }

    #[test]
    fn a_shortcuts_id_is_used_only_when_the_program_already_uses_it() {
        let qq = r"C:\Program Files\Tencent\QQNT\QQ.exe";
        let tasks = vec![task(1, 10, qq, None), task(2, 11, qq, None)];
        let out = with_implicit_ids(tasks, |_| vec!["QQ".into()], |_, _| Some("QQ".into()));
        assert_eq!(
            out.iter().map(|t| t.app_id.as_deref()).collect::<Vec<_>>(),
            [Some("QQ"), Some("QQ")]
        );
        assert_eq!(grouped(&out).len(), 1, "one button, as Explorer has");
        let out = with_implicit_ids(
            vec![task(1, 20, r"C:\Windows\System32\cmd.exe", None)],
            |_| vec!["anaconda.CmdExe.anaconda3.base".into()],
            |_, _| None,
        );
        assert_eq!(out[0].app_id, None);
        let out = with_implicit_ids(
            vec![task(1, 10, qq, None)],
            |_| vec!["QQ".into()],
            |_, _| Some("Other".into()),
        );
        assert_eq!(out[0].app_id, None);
        let out = with_implicit_ids(
            vec![task(1, 10, qq, None)],
            |_| Vec::new(),
            |_, _| panic!("asked about a program with no ids"),
        );
        assert_eq!(out[0].app_id, None);
    }

    #[test]
    fn a_process_is_asked_once_however_many_windows_it_has() {
        let tasks = vec![
            task(1, 10, "a.exe", None),
            task(2, 10, "a.exe", None),
            task(3, 10, "a.exe", None),
            task(4, 20, "b.exe", None),
        ];
        let mut asked = Vec::new();
        let out = with_process_ids(tasks, |pid| {
            asked.push(pid);
            Some(format!("P{pid}_x!A"))
        });
        assert_eq!(asked, vec![10, 20]);
        assert!(
            out.iter()
                .take(3)
                .all(|t| t.app_id.as_deref() == Some("P10_x!A"))
        );
        assert_eq!(grouped(&out).len(), 2);
    }

    fn info(flags: u32, id: &str) -> Vec<u8> {
        let units: Vec<u16> = id.encode_utf16().collect();
        let len = (units.len() * 2) as u16;
        let mut buf = Vec::with_capacity(6 + len as usize);
        buf.extend_from_slice(&flags.to_le_bytes());
        buf.extend_from_slice(&len.to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf
    }

    #[test]
    fn an_explicit_process_id_is_read_and_a_path_or_shortcut_is_not() {
        let wps = info(0x5000, "Kingsoft.Office.KPrometheus");
        assert_eq!(
            explicit_aumid_from_info(&wps, wps.len() as u32).as_deref(),
            Some("Kingsoft.Office.KPrometheus")
        );
        let ours = info(0x5080, "velopack.rustyfiles");
        assert_eq!(
            explicit_aumid_from_info(&ours, ours.len() as u32).as_deref(),
            Some("velopack.rustyfiles")
        );
        for (flags, path) in [
            (
                0x0100,
                r"C:\Program Files\Kingsoft\WPS Office\12.1.0.29670\office6\wps.exe",
            ),
            (
                0x0801,
                r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\微信\微信.lnk",
            ),
        ] {
            let buf = info(flags, path);
            assert_eq!(
                explicit_aumid_from_info(&buf, buf.len() as u32),
                None,
                "{flags:#x} {path}"
            );
        }
        let full = info(0x5000, "Kingsoft.Office.KPrometheus");
        assert_eq!(explicit_aumid_from_info(&full, full.len() as u32 - 2), None);
        let mut odd = info(0x5000, "x");
        odd[4] = 1;
        assert_eq!(explicit_aumid_from_info(&odd, odd.len() as u32), None);
        let mut empty = info(0x5000, "");
        empty[4] = 0;
        assert_eq!(explicit_aumid_from_info(&empty, empty.len() as u32), None);
    }

    #[test]
    fn the_wps_window_joins_the_pin_that_launched_it() {
        use crate::dock_model::{IconSource, Launch, PinnedApp, pin_matches};
        const _: () = ();
        let launcher = r"C:\Program Files\Kingsoft\WPS Office\ksolaunch.exe";
        let pin = PinnedApp {
            name: "WPS Office".into(),
            aumid: Some("kingsoft.office.kprometheus".into()),
            exe: Some(launcher.to_lowercase()),
            launch: Launch::Exe {
                path: PathBuf::from(launcher),
                args: String::new(),
            },
            icon: IconSource::File(PathBuf::from(launcher)),
        };
        let mut t = task(
            1,
            12684,
            r"C:\Program Files\Kingsoft\WPS Office\12.1.0.29670\office6\wps.exe",
            None,
        );
        let buf = info(0x5000, "Kingsoft.Office.KPrometheus");
        t.app_id = explicit_aumid_from_info(&buf, buf.len() as u32);
        assert_eq!(t.group(), "kingsoft.office.kprometheus");
        assert!(pin_matches(&pin, &t.group(), std::slice::from_ref(&t)));
    }
}
