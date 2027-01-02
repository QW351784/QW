//! `kind:video` in a search text, as Explorer has it.
//!
//! Windows' own search understands it only inside folders its index covers, and only with the
//! keywords of the system's language. Here a kind word is turned into the list of that kind's
//! extensions (`ext:mp4,mov,...`, see [`crate::namefilter`]), which the filter of the open
//! folder, the name index and the walk of the disk all understand: it works in every folder.
//! The keyword and the kind are known in English and in a handful of other languages (Windows'
//! own localized keywords among them: German `art:`, Turkish `tür:`), with or without the `=`
//! Windows writes after the colon.
//!
//! Ported from RustyFiles `rf-app/src/search_kinds.rs` (MIT), on QW's [`FileKind`] categories.

#![forbid(unsafe_code)]

use crate::filetype::{FileKind, KNOWN_EXTS, kind_for_extension};

/// "kind" in the languages we know it in (lower case, as folding leaves them).
const KEYS: [&str; 14] = [
    "kind", "type", "tür", "tur", "art", "typ", "tipo", "clase", "genre", "soort", "rodzaj", "вид",
    "тип", "نوع",
];

/// The kinds a word names. "document" is what Explorer means by it: texts, sheets and PDFs too.
fn kinds_of(word: &str) -> &'static [FileKind] {
    use FileKind::{
        Archive, Audio, Code, Document, Executable, Image, Pdf, Presentation, Spreadsheet, Text,
        Video,
    };
    match word {
        "picture"
        | "pictures"
        | "image"
        | "images"
        | "photo"
        | "photos"
        | "pic"
        | "pics"
        | "resim"
        | "resimler"
        | "fotoğraf"
        | "fotograf"
        | "görüntü"
        | "görsel"
        | "bild"
        | "bilder"
        | "foto"
        | "fotos"
        | "imagen"
        | "imagem"
        | "immagine"
        | "afbeelding"
        | "obraz"
        | "изображение"
        | "фото"
        | "صورة"
        | "صور" => &[Image],
        "video" | "videos" | "movie" | "movies" | "film" | "filme" | "vídeo" | "видео"
        | "wideo" | "فيديو" | "أفلام" | "افلام" => &[Video],
        "music" | "audio" | "song" | "songs" | "sound" | "müzik" | "muzik" | "ses" | "şarkı"
        | "musik" | "música" | "musica" | "musique" | "muziek" | "muzyka" | "музыка" | "صوت"
        | "صوتيات" | "موسيقى" => &[Audio],
        "document" | "documents" | "doc" | "docs" | "belge" | "belgeler" | "doküman"
        | "dokument" | "dokumente" | "documento" | "documentos" | "документ" | "مستند"
        | "مستندات" | "وثيقة" | "وثائق" => {
            &[Document, Spreadsheet, Presentation, Pdf, Text]
        }
        "archive" | "archives" | "zip" | "compressed" | "arşiv" | "arsiv" | "archiv"
        | "archivo" | "arquivo" | "архив" | "أرشيف" | "ارشيف" | "مضغوط" => {
            &[Archive]
        }
        "program" | "programs" | "app" | "apps" | "exe" | "uygulama" | "programm" | "programme"
        | "programa" | "программа" | "تطبيق" | "تطبيقات" | "برنامج" | "برامج" => {
            &[Executable]
        }
        "code" | "kod" | "código" | "codigo" | "код" | "كود" | "برمجة" | "شفرة" => {
            &[Code]
        }
        "text" | "txt" | "metin" | "texto" | "texte" | "текст" | "نص" | "نصوص" => {
            &[Text]
        }
        "spreadsheet" | "spreadsheets" | "sheet" | "table" | "tablo" | "tabelle" | "جدول"
        | "جداول" => &[Spreadsheet],
        "pdf" => &[Pdf],
        _ => &[],
    }
}

/// `key:value` or `key:=value` with a key of [`KEYS`] and a value that names a kind: its
/// extensions. `None` for any other word.
fn kind_word(word: &str) -> Option<Vec<&'static str>> {
    let (key, value) = word.split_once(':')?;
    let key = key.to_lowercase();
    if !KEYS.contains(&key.as_str()) {
        return None;
    }
    let value = value.trim_start_matches('=').to_lowercase();
    let kinds = kinds_of(&value);
    if kinds.is_empty() {
        return None;
    }
    let mut exts = Vec::new();
    for ext in KNOWN_EXTS.iter().copied() {
        if kinds.contains(&kind_for_extension(ext)) && !exts.contains(&ext) {
            exts.push(ext);
        }
    }
    if exts.is_empty() { None } else { Some(exts) }
}

/// `text` with each kind word replaced by the `ext:` list of that kind. A text with none comes
/// back as it is; a kind we do not know stays a word of the name, as before.
pub fn expand(text: &str) -> String {
    if !text.contains(':') || !text.split_whitespace().any(|w| kind_word(w).is_some()) {
        return text.to_string();
    }
    text.split_whitespace()
        .map(|w| {
            kind_word(w).map_or_else(|| w.to_string(), |exts| format!("ext:{}", exts.join(",")))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_becomes_its_extensions() {
        let f = crate::namefilter::parse(&expand("kind:video tatil"));
        assert_eq!(f.name, "tatil");
        assert!(f.ext_ok("a.MP4") && f.ext_ok("b.mkv") && !f.ext_ok("c.jpg") && !f.ext_ok("d.pdf"));
        // Windows' own spellings: with "=", in German and in Turkish.
        for q in ["art:=video", "tür:video", "Kind:=Videos", "TYPE:film"] {
            let f = crate::namefilter::parse(&expand(q));
            assert!(
                f.name.is_empty() && f.ext_ok("x.mov") && !f.ext_ok("x.png"),
                "{q}"
            );
        }
        let docs = crate::namefilter::parse(&expand("kind:document"));
        assert!(
            docs.ext_ok("a.docx")
                && docs.ext_ok("a.pdf")
                && docs.ext_ok("a.xlsx")
                && docs.ext_ok("a.pptx")
                && docs.ext_ok("a.txt")
                && !docs.ext_ok("a.mp3")
        );
        let pics = crate::namefilter::parse(&expand("tür:resim"));
        assert!(
            pics.ext_ok("a.jpg")
                && pics.ext_ok("a.heic")
                && pics.ext_ok("a.cr2")
                && !pics.ext_ok("a.mp4")
        );
    }

    #[test]
    fn other_texts_stay_as_they_are() {
        for q in [
            "",
            "rapor",
            "C:\\a b",
            "kind:",
            "kind:nothing-we-know",
            "note: video",
            "tag:video",
            "ext:pdf",
            "*.mp4",
        ] {
            assert_eq!(expand(q), q, "{q}");
        }
    }

    #[test]
    fn every_known_extension_has_a_real_kind_and_no_duplicates() {
        use crate::fast::Set as HashSet;
        let mut seen = HashSet::default();
        for e in KNOWN_EXTS {
            assert_ne!(kind_for_extension(e), FileKind::Other, "{e} has no kind");
            assert!(seen.insert(*e), "{e} is listed twice");
        }
        for k in [
            FileKind::Image,
            FileKind::Video,
            FileKind::Audio,
            FileKind::Archive,
            FileKind::Code,
            FileKind::Document,
            FileKind::Spreadsheet,
            FileKind::Pdf,
            FileKind::Executable,
            FileKind::Text,
            FileKind::Presentation,
        ] {
            assert!(
                KNOWN_EXTS.iter().any(|e| kind_for_extension(e) == k),
                "{k:?}"
            );
        }
    }
}
