//! A bookmarks bar as browsers have one, under the address bar. A bookmark is a folder or a file of this PC, or a web address;
//! bookmarks can be grouped in folders, which open as menus. The bar is kept in `bookmarks.json` and can be imported from and
//! exported to the Netscape bookmark file that browsers write (Chrome, Edge, Firefox).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// A name of its own per write, so two processes never share the temporary file.
static SAVE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One bookmark: a link to a path or web address, or a folder of child bookmarks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Bookmark {
    /// A folder or a file (a path), or a web address.
    Link {
        /// Shown label.
        name: String,
        /// Local path or web address.
        target: String,
    },
    /// A group of bookmarks: a menu on the bar.
    Folder {
        /// Shown label.
        name: String,
        /// Child bookmarks in display order.
        children: Vec<Self>,
    },
}

impl Bookmark {
    /// The label shown on the bar and in menus.
    pub fn name(&self) -> &str {
        match self {
            Self::Link { name, .. } | Self::Folder { name, .. } => name,
        }
    }

    /// The bookmark of a folder or file of this PC, under its own name.
    pub fn for_path(path: &Path) -> Self {
        let name = path.file_name().map_or_else(
            || path.to_string_lossy().into_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        Self::Link {
            name,
            target: path.to_string_lossy().into_owned(),
        }
    }
}

/// Where a link leads: a path of this PC, or (`None`) a web address for the browser.
pub fn local_path(target: &str) -> Option<PathBuf> {
    let t = target.trim();
    let b = t.as_bytes();
    let is_path =
        (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic()) || t.starts_with("\\\\");
    is_path.then(|| PathBuf::from(t))
}

/// The bar's bookmarks, read from the file once and kept while the app runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Bookmarks {
    /// Bookmarks in bar order.
    pub items: Vec<Bookmark>,
    /// Set when `load` could not read an existing file (such as a lock or permission error), so a later `save` does not overwrite
    /// the user's bookmarks with an empty list.
    #[serde(skip)]
    unreadable: bool,
}

impl Bookmarks {
    /// Whether the last load could not read an existing file.
    pub const fn is_unreadable(&self) -> bool {
        self.unreadable
    }
}

/// A queued edit to the bookmark list, applied after the initial disk read completes.
pub type BookmarkEdit = Box<dyn FnOnce(&mut Vec<Bookmark>)>;

/// Applies edits queued while the initial disk read was in flight and reports whether the result needs saving.
pub fn apply_loaded(mut loaded: Bookmarks, pending: Vec<BookmarkEdit>) -> (Bookmarks, bool) {
    let had_pending = !pending.is_empty();
    for edit in pending {
        edit(&mut loaded.items);
    }
    (loaded, had_pending)
}

/// Reads the bookmarks file. A damaged file is moved aside with a `.bozuk-` suffix, the way the settings file is, so the next
/// save cannot silently overwrite what the user may still repair: the bar starts empty, the old bookmarks stay in the copy.
/// An existing file that could not be opened (such as a lock or permission error) stays in place and marks the store unreadable.
pub fn load(path: &Path) -> Bookmarks {
    let text = match read_config_text(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Bookmarks::default(),
        // Not valid text (a damaged file, not a passing lock): keep it aside like a bad JSON.
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            log::warn!("bookmarks: {e}");
            backup_corrupt(path);
            return Bookmarks::default();
        }
        Err(e) => {
            log::warn!("bookmarks: {e}");
            return Bookmarks {
                items: Vec::new(),
                unreadable: true,
            };
        }
    };
    match serde_json::from_str::<Bookmarks>(text.trim_start_matches('\u{feff}')) {
        Ok(store) => store,
        Err(e) => {
            log::warn!("bookmarks: {e}");
            backup_corrupt(path);
            Bookmarks::default()
        }
    }
}

/// Writes the bookmarks file whole or not at all: write-then-rename, so a crash never leaves a half-written file for the next
/// start to move aside.
pub fn save(path: &Path, store: &Bookmarks) -> std::io::Result<()> {
    if store.unreadable {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "bookmarks file could not be read; refusing to overwrite",
        ));
    }
    let text = serde_json::to_string_pretty(store).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let n = SAVE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{}.tmp", std::process::id(), n));
    let written = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn read_config_text(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    String::from_utf8(bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn backup_corrupt(path: &Path) {
    let Some(name) = path.file_name() else { return };
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut aside_name = name.to_os_string();
    aside_name.push(format!(".bozuk-{ms}"));
    let aside = path.with_file_name(aside_name);
    if let Err(e) = std::fs::rename(path, &aside) {
        log::warn!("bookmarks: could not set damaged file aside: {e}");
    }
}

// ---- The Netscape bookmark file ("bookmarks.html")

fn unescape(s: &str) -> String {
    s.trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The value of attribute `name` in the text of a tag (`A HREF="…" ADD_DATE="…"`), whatever its case.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[at..].find('"')? + at;
    Some(tag[at..end].to_string())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) =
                u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'A'..='Z'
            | 'a'..='z'
            | '0'..='9'
            | '-'
            | '_'
            | '.'
            | '~'
            | '/'
            | ':'
            | '('
            | ')'
            | '!'
            | '$'
            | '\''
            | '*'
            | ','
            | ';'
            | '='
            | '@'
            | '+' => out.push(c),
            _ => {
                let mut buf = [0u8; 4];
                for byte in c.encode_utf8(&mut buf).bytes() {
                    let _ = write!(out, "%{byte:02X}");
                }
            }
        }
    }
    out
}

/// A bookmark file's address as a link's target: `file:///E:/Juegos/Mi%20carpeta` is the path `E:\Juegos\Mi carpeta`.
fn target_of(href: &str) -> String {
    let h = href.trim();
    match h
        .strip_prefix("file:///")
        .or_else(|| h.strip_prefix("FILE:///"))
    {
        Some(rest) => percent_decode(rest).replace('/', "\\"),
        None => match h.strip_prefix("file://") {
            // a share: file://server/share
            Some(rest) => format!("\\\\{}", percent_decode(rest).replace('/', "\\")),
            None => h.to_string(),
        },
    }
}

fn href_of(target: &str) -> String {
    match local_path(target) {
        Some(p) => {
            let s = p.to_string_lossy().replace('\\', "/");
            match s.strip_prefix("//") {
                Some(share) => format!("file://{}", percent_encode_path(share)),
                None => format!("file:///{}", percent_encode_path(&s)),
            }
        }
        None => target.to_string(),
    }
}

/// The bookmarks of a Netscape bookmark file. The bar is the folder the file marks as the toolbar's
/// (`PERSONAL_TOOLBAR_FOLDER="true"`), as browsers read it; whatever else the file has follows it, its folders as folders.
pub fn parse_html(text: &str) -> Vec<Bookmark> {
    let lower = text.to_ascii_lowercase();
    // open folders: (name, children, is the toolbar's)
    let mut stack: Vec<(String, Vec<Bookmark>, bool)> = vec![(String::new(), Vec::new(), false)];
    let mut header: Option<(String, bool)> = None;
    let mut toolbar: Option<Vec<Bookmark>> = None;
    let mut i = 0;
    while let Some(off) = lower[i..].find('<') {
        let start = i + off;
        let Some(len) = lower[start..].find('>') else {
            break;
        };
        let end = start + len;
        let tag = &lower[start + 1..end];
        let raw = &text[start + 1..end];
        i = end + 1;
        if tag.starts_with("h3") {
            let close = lower[i..].find("</h3>").map_or(i, |o| i + o);
            header = Some((
                unescape(&text[i..close]),
                tag.contains("personal_toolbar_folder=\"true\""),
            ));
            i = close;
        } else if tag == "a" || tag.starts_with("a ") {
            let close = lower[i..].find("</a>").map_or(i, |o| i + o);
            let name = unescape(&text[i..close]);
            if let Some(href) = attr(raw, "href") {
                // (an address in the file is written as HTML: `&amp;` for `&`)
                let target = target_of(&unescape(&href));
                let name = if name.is_empty() {
                    target.clone()
                } else {
                    name
                };
                if let Some(top) = stack.last_mut() {
                    top.1.push(Bookmark::Link { name, target });
                }
            }
            i = close;
        } else if tag.starts_with("dl") {
            // a folder's list; the file's own outer list has no header
            let (name, is_toolbar) = header.take().unwrap_or_default();
            stack.push((name, Vec::new(), is_toolbar));
        } else if tag.starts_with("/dl") && stack.len() > 1 {
            let (name, children, is_toolbar) = stack.pop().unwrap_or_default();
            if is_toolbar && toolbar.is_none() {
                toolbar = Some(children);
            } else if name.is_empty() {
                // the outer list: its items are the root's
                if let Some(top) = stack.last_mut() {
                    top.1.extend(children);
                }
            } else if let Some(top) = stack.last_mut() {
                top.1.push(Bookmark::Folder { name, children });
            }
        }
    }
    // (a list left open at the end of the file counts as closed)
    while stack.len() > 1 {
        let (name, children, is_toolbar) = stack.pop().unwrap_or_default();
        if is_toolbar && toolbar.is_none() {
            toolbar = Some(children);
        } else if let Some(top) = stack.last_mut() {
            if name.is_empty() {
                top.1.extend(children);
            } else {
                top.1.push(Bookmark::Folder { name, children });
            }
        }
    }
    let rest = stack.pop().map_or_else(Vec::new, |s| s.1);
    let mut out = toolbar.unwrap_or_default();
    out.extend(rest);
    out
}

/// The bar as a Netscape bookmark file, its bookmarks in the toolbar's folder: browsers (and Clover) read it back as their bar.
pub fn to_html(items: &[Bookmark]) -> String {
    fn write(out: &mut String, items: &[Bookmark], depth: usize) {
        let pad = "    ".repeat(depth);
        for b in items {
            match b {
                Bookmark::Link { name, target } => {
                    let _ = writeln!(
                        out,
                        "{pad}<DT><A HREF=\"{}\">{}</A>",
                        escape(&href_of(target)),
                        escape(name)
                    );
                }
                Bookmark::Folder { name, children } => {
                    let _ = writeln!(out, "{pad}<DT><H3>{}</H3>", escape(name));
                    let _ = writeln!(out, "{pad}<DL><p>");
                    write(out, children, depth + 1);
                    let _ = writeln!(out, "{pad}</DL><p>");
                }
            }
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<!-- This is an automatically generated file.\n     It will be read and overwritten.\n     DO NOT EDIT! -->\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    let _ = writeln!(
        out,
        "    <DT><H3 ADD_DATE=\"{now}\" LAST_MODIFIED=\"{now}\" PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks</H3>\n    <DL><p>"
    );
    write(&mut out, items, 2);
    out.push_str("    </DL><p>\n</DL><p>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::{Bookmark, BookmarkEdit, Bookmarks, apply_loaded, load, parse_html, save, to_html};

    const SAMPLE: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1498714413" LAST_MODIFIED="1552072263" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks</H3>
    <DL><p>
        <DT><A HREF="file:///D:/Projects/My%20Folder" ADD_DATE="1498714479" ICON="data:image/png;base64,AAAA">My Folder</A>
        <DT><H3>More</H3>
        <DL><p>
            <DT><A HREF="https://example.com/a?b=1&amp;c=2">Web &amp; more</A>
        </DL><p>
    </DL><p>
    <DT><A HREF="file:///C:/Tools">Tools</A>
</DL><p>
"#;

    #[test]
    fn reads_the_toolbar_folder_first_then_the_rest() {
        let items = parse_html(SAMPLE);
        assert_eq!(
            items,
            vec![
                Bookmark::Link {
                    name: "My Folder".into(),
                    target: r"D:\Projects\My Folder".into()
                },
                Bookmark::Folder {
                    name: "More".into(),
                    children: vec![Bookmark::Link {
                        name: "Web & more".into(),
                        target: "https://example.com/a?b=1&c=2".into()
                    }]
                },
                Bookmark::Link {
                    name: "Tools".into(),
                    target: r"C:\Tools".into()
                },
            ]
        );
    }

    #[test]
    fn reads_a_real_file() {
        let Some(path) = std::env::var_os("BOOKMARKS_FILE") else {
            return;
        };
        let text = std::fs::read_to_string(path).unwrap();
        let items = parse_html(text.trim_start_matches('\u{feff}'));
        assert!(!items.is_empty());
        assert_eq!(parse_html(&to_html(&items)), items);
    }

    #[test]
    fn a_damaged_file_is_kept_aside_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");

        // no file yet: an empty bar, and nothing set aside
        assert!(load(&path).items.is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        // a damaged file: an empty bar, but the file itself survives under its `.bozuk-` name
        std::fs::write(&path, "[{\"kind\":\"link\",\"name\":\"cut off\"").unwrap();
        assert!(load(&path).items.is_empty());
        assert!(!path.exists());
        let kept: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(kept.len(), 1);
        assert!(
            kept[0]
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("bookmarks.json.bozuk-")
        );
        assert!(
            std::fs::read_to_string(&kept[0])
                .unwrap()
                .contains("cut off")
        );

        // saving after that writes a fresh file and leaves the kept copy alone
        let list = vec![Bookmark::Link {
            name: "Tools".into(),
            target: r"C:\Tools".into(),
        }];
        let store = Bookmarks {
            items: list.clone(),
            unreadable: false,
        };
        save(&path, &store).unwrap();
        assert_eq!(load(&path).items, list);
        assert!(kept[0].exists());
        // and no temporary file is left behind
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn writes_what_it_reads_back() {
        let items = parse_html(SAMPLE);
        assert_eq!(parse_html(&to_html(&items)), items);
        assert!(to_html(&items).contains("file:///D:/Projects/My%20Folder"));
    }

    #[test]
    fn queued_edits_apply_to_loaded_bookmarks_in_order() {
        let loaded = Bookmarks {
            items: vec![Bookmark::Link {
                name: "Docs".into(),
                target: r"C:\Docs".into(),
            }],
            unreadable: false,
        };
        let pending: Vec<BookmarkEdit> = vec![
            Box::new(|b| {
                b.push(Bookmark::Link {
                    name: "Tools".into(),
                    target: r"C:\Tools".into(),
                });
            }),
            Box::new(|b| {
                if let Some(Bookmark::Link { name, .. }) = b.get_mut(0) {
                    *name = "Documents".into();
                }
            }),
        ];
        let (store, should_save) = apply_loaded(loaded, pending);
        assert!(should_save);
        assert_eq!(
            store.items,
            vec![
                Bookmark::Link {
                    name: "Documents".into(),
                    target: r"C:\Docs".into()
                },
                Bookmark::Link {
                    name: "Tools".into(),
                    target: r"C:\Tools".into()
                },
            ]
        );
    }

    #[test]
    fn apply_loaded_without_pending_edits_does_not_request_save() {
        let loaded = Bookmarks {
            items: vec![Bookmark::Link {
                name: "Docs".into(),
                target: r"C:\Docs".into(),
            }],
            unreadable: false,
        };
        let (store, should_save) = apply_loaded(loaded.clone(), Vec::new());
        assert!(!should_save);
        assert_eq!(store, loaded);
    }

    #[test]
    fn queued_edits_preserve_unreadable_flag_and_existing_bookmarks() {
        let unreadable = Bookmarks {
            items: Vec::new(),
            unreadable: true,
        };
        let pending: Vec<BookmarkEdit> = vec![Box::new(|b| {
            b.push(Bookmark::Link {
                name: "New".into(),
                target: r"C:\New".into(),
            });
        })];
        let (store, should_save) = apply_loaded(unreadable, pending);
        assert!(should_save);
        assert!(store.unreadable);
        let dir = tempfile::tempdir().unwrap();
        let err = save(&dir.path().join("bookmarks.json"), &store).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);

        // An import queued while disk bookmarks are still loading appends as a folder rather than replacing them.
        let disk = Bookmarks {
            items: vec![Bookmark::Link {
                name: "Existing".into(),
                target: r"D:\Existing".into(),
            }],
            unreadable: false,
        };
        let imported = vec![Bookmark::Link {
            name: "Imported".into(),
            target: "https://example.com".into(),
        }];
        let import_edit: Vec<BookmarkEdit> = vec![Box::new(move |b| {
            if b.is_empty() {
                *b = imported;
            } else {
                b.push(Bookmark::Folder {
                    name: "browser".into(),
                    children: imported,
                });
            }
        })];
        let (merged, should_save) = apply_loaded(disk, import_edit);
        assert!(should_save);
        assert_eq!(merged.items.len(), 2);
        assert!(
            matches!(&merged.items[1], Bookmark::Folder { name, children } if name == "browser" && children.len() == 1)
        );
    }
}
