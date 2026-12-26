//! The choices of the "Filter by" strip beside the name box: the type of a file, when it was
//! changed, its size and its tags. They hold for the tab until they are taken back or the strip
//! is closed, from folder to folder; folders are always shown, so one can go on through them.
//!
//! Ported from RustyFiles `rf-app/src/filter_strip.rs` (MIT) and adapted to QW's [`FileKind`],
//! [`TagStore`] and folder/global scopes. GPUI chips and menus stay in the app.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use crate::filetype::{FileKind, KNOWN_EXTS, kind_for_extension};
use crate::navtree::norm;
use crate::tags::TagStore;

/// Tags shown as dots in the strip; more would push the rest out of it.
pub const TAGS_SHOWN: usize = 12;

/// The types that are 3D models: the icon categories do not know them, and take some for text.
pub const MODEL_EXTS: &[&str] = &[
    "glb", "gltf", "fbx", "obj", "stl", "ply", "step", "stp", "iges", "igs", "brep", "dae", "3ds",
    "3mf", "off", "usd", "usda", "usdc", "usdz", "abc", "wrl", "vrml", "blend", "drc", "splat",
    "spz",
];

/// The file-type chips of the strip.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum FileType {
    /// Raster or vector pictures, camera raw and PSD, but not 3D models.
    Picture,
    /// Video containers.
    Video,
    /// Music and other audio.
    Sound,
    /// 3D model formats.
    Model,
    /// Documents, sheets, slides, PDFs and text.
    Document,
}

impl FileType {
    /// All file-type chips, in strip order.
    pub const ALL: [Self; 5] = [
        Self::Picture,
        Self::Video,
        Self::Sound,
        Self::Model,
        Self::Document,
    ];

    /// English label for the chip.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Picture => "Pictures",
            Self::Video => "Videos",
            Self::Sound => "Sounds",
            Self::Model => "3D models",
            Self::Document => "Documents",
        }
    }

    /// Whether an extension (lower case, without the dot) belongs to this type.
    pub fn has(self, ext: &str) -> bool {
        let model = MODEL_EXTS.contains(&ext);
        let kind = kind_for_extension(ext);
        match self {
            Self::Model => model,
            Self::Picture => !model && kind == FileKind::Image,
            Self::Video => kind == FileKind::Video,
            Self::Sound => kind == FileKind::Audio,
            Self::Document => {
                !model
                    && matches!(
                        kind,
                        FileKind::Document
                            | FileKind::Spreadsheet
                            | FileKind::Presentation
                            | FileKind::Pdf
                            | FileKind::Text
                    )
            }
        }
    }
}

/// When the file was changed, as the strip's date menu offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecentWhen {
    /// Any time.
    #[default]
    Any,
    /// Last 24 hours.
    Day,
    /// Last 7 days.
    Week,
    /// Last 30 days.
    Month,
}

impl RecentWhen {
    /// All date choices, in menu order.
    pub const ALL: [Self; 4] = [Self::Any, Self::Day, Self::Week, Self::Month];

    /// How far back it reaches, in milliseconds.
    pub fn span_ms(self) -> Option<i64> {
        match self {
            Self::Any => None,
            Self::Day => Some(86_400_000),
            Self::Week => Some(7 * 86_400_000),
            Self::Month => Some(30 * 86_400_000),
        }
    }

    /// English label for the menu entry.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Any => "Any time",
            Self::Day => "Last 24 hours",
            Self::Week => "Last 7 days",
            Self::Month => "Last 30 days",
        }
    }

    /// Whether an item created at `created_ms` is kept; an unknown time is kept.
    pub fn keeps(self, created_ms: Option<i64>, now_ms: i64) -> bool {
        let Some(at) = created_ms else { return true };
        self.span_ms()
            .is_none_or(|span| now_ms.saturating_sub(at) <= span)
    }
}

/// The strip's size filter. Folders and items whose size is unknown stay: the filter is about
/// files it can judge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RecentSize {
    /// Any size.
    #[default]
    Any,
    /// Under 1 MB.
    Small,
    /// 1–100 MB.
    Medium,
    /// Over 100 MB.
    Large,
}

impl RecentSize {
    /// All size choices, in menu order.
    pub const ALL: [Self; 4] = [Self::Any, Self::Small, Self::Medium, Self::Large];
    const MB: u64 = 1024 * 1024;

    /// The smallest and the largest size it keeps, inclusive.
    pub fn range(self) -> Option<(u64, u64)> {
        match self {
            Self::Any => None,
            Self::Small => Some((0, Self::MB - 1)),
            Self::Medium => Some((Self::MB, 100 * Self::MB)),
            Self::Large => Some((100 * Self::MB + 1, u64::MAX)),
        }
    }

    /// English label for the menu entry.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Any => "Any size",
            Self::Small => "Under 1 MB",
            Self::Medium => "1–100 MB",
            Self::Large => "Over 100 MB",
        }
    }

    /// Whether an entry of this size is kept; folders and unknown sizes always are.
    pub fn keeps(self, size: Option<u64>, is_dir: bool) -> bool {
        if is_dir {
            return true;
        }
        let Some(bytes) = size else { return true };
        self.range()
            .is_none_or(|(least, most)| (least..=most).contains(&bytes))
    }
}

/// Which files have a chosen tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tagged {
    /// Lower-case names in the one folder that is listed.
    Names(BTreeSet<String>),
    /// Normalised paths for a list from several folders, such as a search's results.
    Paths(BTreeSet<String>),
}

/// What the strip asks of a list; empty fields mean "do not narrow by this".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    /// Extensions (lower case) of the types chosen; empty = every type.
    pub exts: BTreeSet<String>,
    /// Changed at this time or later, in Unix milliseconds.
    pub since_ms: Option<i64>,
    /// The smallest and the largest size, inclusive.
    pub sizes: Option<(u64, u64)>,
    /// The files that have a chosen tag; `None` = tags do not matter.
    pub tagged: Option<Tagged>,
}

impl Picks {
    /// Whether no choice is set.
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// The paths a multi-folder list has to compare itself, when tags are chosen on a global
    /// scope.
    pub fn tagged_paths(&self) -> Option<&BTreeSet<String>> {
        match &self.tagged {
            Some(Tagged::Paths(paths)) => Some(paths),
            _ => None,
        }
    }

    /// Whether a file or folder passes the strip. Folders always pass. `modified_ms` is Unix
    /// milliseconds; tag paths for a multi-folder list are checked by the list itself.
    pub fn keeps(&self, name: &str, is_dir: bool, size: u64, modified_ms: i64) -> bool {
        if is_dir {
            return true;
        }
        if !self.exts.is_empty() {
            let ext = name
                .rsplit_once('.')
                .filter(|(stem, _)| !stem.is_empty())
                .map(|(_, ext)| ext.to_ascii_lowercase());
            if !ext.is_some_and(|ext| self.exts.contains(&ext)) {
                return false;
            }
        }
        if let Some(since) = self.since_ms
            && modified_ms < since
        {
            return false;
        }
        if let Some((least, most)) = self.sizes
            && !(least..=most).contains(&size)
        {
            return false;
        }
        match &self.tagged {
            Some(Tagged::Names(names)) => names.contains(&name.to_lowercase()),
            Some(Tagged::Paths(_)) | None => true,
        }
    }
}

/// What a tab's strip was set to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// Chosen file types; empty = all.
    pub types: Vec<FileType>,
    /// Chosen changed-date range.
    pub when: RecentWhen,
    /// The oldest time `when` stands for, taken when it was chosen: the list does not change by
    /// itself while it is looked at.
    pub since_ms: Option<i64>,
    /// Chosen size range.
    pub size: RecentSize,
    /// Chosen tag names; empty = tags do not matter.
    pub tags: Vec<String>,
}

impl Choices {
    /// The choices as the list's filter understands them. `folder` is `Some(dir)` for a single
    /// folder's own files (tag names are compared) and `None` for results gathered from many
    /// folders (normalised paths are compared).
    pub fn picks(&self, folder: Option<&Path>, tags: &TagStore) -> Picks {
        let exts = if self.types.is_empty() {
            BTreeSet::new()
        } else {
            self.exts()
        };
        let tagged = (!self.tags.is_empty()).then(|| self.tagged(folder, tags));
        Picks {
            exts,
            since_ms: self.since_ms,
            sizes: self.size.range(),
            tagged,
        }
    }

    /// Tagged files: lower-case names in the one folder, normalised paths when many folders are
    /// searched. A tag counts as the union of every chosen tag.
    fn tagged(&self, folder: Option<&Path>, tags: &TagStore) -> Tagged {
        if let Some(dir) = folder {
            let dir_key = norm(dir);
            let mut names = BTreeSet::new();
            for tag in &self.tags {
                for path in tags.files_with_tag(tag) {
                    if path.parent().is_some_and(|parent| norm(parent) == dir_key)
                        && let Some(name) = path.file_name()
                    {
                        names.insert(name.to_string_lossy().to_lowercase());
                    }
                }
            }
            return Tagged::Names(names);
        }
        let mut paths = BTreeSet::new();
        for tag in &self.tags {
            for path in tags.files_with_tag(tag) {
                paths.insert(norm(&path));
            }
        }
        Tagged::Paths(paths)
    }

    /// Extensions covered by the chosen file types.
    pub fn exts(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for ext in KNOWN_EXTS.iter().chain(MODEL_EXTS) {
            if self.types.iter().any(|t| t.has(ext)) {
                out.insert((*ext).to_string());
            }
        }
        out
    }

    /// Sets the changed-date choice and freezes the moment it was chosen at `now_ms`.
    pub fn choose_when(&mut self, when: RecentWhen, now_ms: i64) {
        self.when = when;
        self.since_ms = when.span_ms().map(|span| now_ms.saturating_sub(span));
    }

    /// Adds or removes a file type.
    pub fn toggle_type(&mut self, kind: FileType) {
        toggle(&mut self.types, kind);
    }

    /// Adds or removes a tag name.
    pub fn toggle_tag(&mut self, tag: &str) {
        if let Some(ix) = self.tags.iter().position(|t| t == tag) {
            self.tags.remove(ix);
        } else {
            self.tags.push(tag.to_string());
        }
    }

    /// Sets the size choice.
    pub fn set_size(&mut self, size: RecentSize) {
        self.size = size;
    }
}

fn toggle<T: PartialEq>(list: &mut Vec<T>, item: T) {
    match list.iter().position(|x| *x == item) {
        Some(i) => {
            list.remove(i);
        }
        None => list.push(item),
    }
}

#[cfg(test)]
mod tests {
    use super::{Choices, FileType, RecentSize, RecentWhen};
    use crate::navtree::norm;
    use crate::tags::TagStore;
    use std::path::Path;

    fn kept(choices: &Choices, tags: &TagStore, name: &str, size: u64, modified: i64) -> bool {
        choices
            .picks(Some(Path::new("/a")), tags)
            .keeps(name, false, size, modified)
    }

    #[test]
    fn types_add_up_and_the_other_choices_narrow() {
        let none = TagStore::default();
        let mut c = Choices {
            types: vec![FileType::Sound, FileType::Model],
            ..Default::default()
        };
        assert!(
            kept(&c, &none, "a.wav", 1, 0)
                && kept(&c, &none, "a.FBX", 1, 0)
                && kept(&c, &none, "a.step", 1, 0)
        );
        assert!(!kept(&c, &none, "a.png", 1, 0));
        c.size = RecentSize::Large;
        assert!(!kept(&c, &none, "a.wav", 1, 0) && kept(&c, &none, "a.wav", 200 << 20, 0));
        c.choose_when(RecentWhen::Day, 100_000_000);
        assert!(
            !kept(&c, &none, "a.wav", 200 << 20, 1_000)
                && kept(&c, &none, "a.wav", 200 << 20, 99_000_000)
        );
        c.choose_when(RecentWhen::Any, 100_000_000);
        assert!(kept(&c, &none, "a.wav", 200 << 20, 1_000));
    }

    #[test]
    fn folders_always_pass_and_size_ranges_meet_at_their_edges() {
        let none = TagStore::default();
        let c = Choices {
            types: vec![FileType::Picture],
            size: RecentSize::Medium,
            ..Default::default()
        };
        let picks = c.picks(Some(Path::new("/a")), &none);
        assert!(picks.keeps("folder", true, 0, 0));
        assert!(picks.keeps("a.jpg", false, 1 << 20, 0));
        assert!(picks.keeps("a.jpg", false, 100 << 20, 0));
        assert!(!picks.keeps("a.jpg", false, (1 << 20) - 1, 0));
        assert!(!picks.keeps("a.jpg", false, (100 << 20) + 1, 0));
        assert!(RecentSize::Small.keeps(Some((1 << 20) - 1), false));
        assert!(!RecentSize::Small.keeps(Some(1 << 20), false));
        assert!(RecentSize::Medium.keeps(None, false));
    }

    #[test]
    fn pictures_and_documents_leave_models_out() {
        let pictures = FileType::Picture;
        let documents = FileType::Document;
        assert!(pictures.has("jpg") && pictures.has("cr2") && !pictures.has("fbx"));
        assert!(documents.has("pdf") && documents.has("pptx") && documents.has("txt"));
        assert!(!documents.has("fbx") && !documents.has("jpg"));
        let c = Choices {
            types: vec![FileType::Picture],
            ..Default::default()
        };
        assert!(c.exts().contains("png") && !c.exts().contains("fbx"));
    }

    #[test]
    fn a_tag_counts_for_the_file_in_this_folder() {
        let mut tags = TagStore::default();
        tags.add_tag("Good", 0xFF0000).unwrap();
        let one = Path::new("/a/One.wav");
        let two = Path::new("/b/two.wav");
        tags.assign(one, "Good").unwrap();
        tags.assign(two, "Good").unwrap();
        let c = Choices {
            tags: vec!["Good".into()],
            ..Default::default()
        };
        assert!(kept(&c, &tags, "One.wav", 1, 0));
        assert!(!kept(&c, &tags, "two.wav", 1, 0));
    }

    #[test]
    fn a_tag_counts_in_every_folder_of_a_search() {
        let mut tags = TagStore::default();
        tags.add_tag("Good", 0xFF0000).unwrap();
        tags.assign(Path::new("/a/deep/One.wav"), "Good").unwrap();
        let c = Choices {
            tags: vec!["Good".into()],
            ..Default::default()
        };
        let picks = c.picks(None, &tags);
        let paths = picks.tagged_paths().expect("compared by path");
        assert!(paths.contains(&norm(Path::new("/a/deep/One.wav"))));
        assert!(
            !paths.contains(&norm(Path::new("/a/other/One.wav"))),
            "a file of the same name without the tag"
        );
    }

    #[test]
    fn toggling_and_clearing_choices_work() {
        let mut c = Choices::default();
        c.toggle_type(FileType::Video);
        c.toggle_type(FileType::Sound);
        c.toggle_type(FileType::Video);
        assert_eq!(c.types, [FileType::Sound]);
        c.toggle_tag("Red");
        c.toggle_tag("Blue");
        c.toggle_tag("Red");
        assert_eq!(c.tags, ["Blue"]);
        c.set_size(RecentSize::Large);
        c.choose_when(RecentWhen::Week, 10_000_000_000);
        assert_eq!(c.since_ms, Some(10_000_000_000 - 7 * 86_400_000));
        let tags = TagStore::default();
        assert!(!c.picks(Some(Path::new("/a")), &tags).is_empty());
        c.types.clear();
        c.tags.clear();
        c.set_size(RecentSize::Any);
        c.choose_when(RecentWhen::Any, 0);
        assert!(c.picks(Some(Path::new("/a")), &tags).is_empty());
    }
}
