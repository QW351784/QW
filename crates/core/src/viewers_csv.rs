//! Pure parts of the CSV/TSV table viewer: separator detection, RFC 4180-style
//! quoted fields, and the first rows with per-column widths.
//!
//! Ported from RustyFiles `rf-app/src/look/viewers/csv.rs` (MIT). File reading
//! and GPUI rendering stay in the app.

#![forbid(unsafe_code)]

/// Extensions handled by the CSV viewer.
pub const EXTENSIONS: &[&str] = &["csv", "tsv", "tab", "psv"];
/// Most rows shown from one file.
pub const ROWS_MAX: usize = 2000;
/// Most bytes read from one file.
pub const READ_MAX: u64 = 16 << 20;
/// Most characters counted for a column width.
pub const WIDTH_MAX_CHARS: usize = 40;
/// Rows sampled for column widths.
pub const WIDTH_ROWS: usize = 500;

/// The parsed table: rows (first row is the header), column widths in
/// characters (minimum 3, capped at 40), and rows in the file beyond `max_rows`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsvTable {
    /// Rows, first row is the header when present.
    pub rows: Vec<Vec<String>>,
    /// Column widths in characters.
    pub widths: Vec<usize>,
    /// Rows in the file beyond those kept.
    pub more: usize,
}

/// The separator that splits the first lines most consistently.
///
/// Lines with the same count score; more columns win ties. Ragged samples fall
/// back to the most frequent separator among tab, semicolon and comma.
#[must_use]
pub fn detect(sample: &str) -> char {
    let lines: Vec<&str> = sample
        .lines()
        .take(20)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let mut best = (',', 0usize);
    for sep in ['\t', ';', ',', '|'] {
        let counts: Vec<usize> = lines.iter().map(|l| l.matches(sep).count()).collect();
        let first = counts.first().copied().unwrap_or(0);
        if first > 0 && counts.iter().all(|&c| c == first) && first > best.1 {
            best = (sep, first);
        }
    }
    if best.1 > 0 {
        return best.0;
    }
    ['\t', ';', ',']
        .into_iter()
        .max_by_key(|s| sample.matches(*s).count())
        .unwrap_or(',')
}

/// RFC 4180-style parsing: quotes, doubled quotes, separators and line breaks inside quotes.
///
/// At most `max_rows` rows are kept; rows beyond that are counted in the returned `usize`.
#[must_use]
pub fn parse(text: &str, sep: char, max_rows: usize) -> (Vec<Vec<String>>, usize) {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut extra = 0usize;
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            c if c == sep => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                if rows.len() < max_rows {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                    extra += 1;
                }
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if rows.len() < max_rows {
            rows.push(row);
        } else {
            extra += 1;
        }
    }
    (rows, extra)
}

/// Parses `text` into a [`CsvTable`] with the same row cap and width rules as the viewer.
#[must_use]
pub fn table(text: &str, sep: char, max_rows: usize) -> CsvTable {
    let (rows, more) = parse(text, sep, max_rows);
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![3usize; cols];
    for r in rows.iter().take(WIDTH_ROWS) {
        for (i, f) in r.iter().enumerate() {
            if let Some(w) = widths.get_mut(i) {
                *w = (*w).max(f.chars().count().min(WIDTH_MAX_CHARS));
            }
        }
    }
    CsvTable { rows, widths, more }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators_and_quotes() {
        assert_eq!(detect("ad;soyad;yaş\nAli;Veli;3\n"), ';');
        assert_eq!(detect("a,b,c\n1,2,3\n"), ',');
        assert_eq!(detect("a\tb\n1\t2\n"), '\t');
        let (rows, more) = parse(
            "ad,not\n\"Yılmaz, Ali\",\"satır\nkırık \"\"tırnak\"\"\"\nx,y\n",
            ',',
            10,
        );
        assert_eq!(more, 0);
        assert_eq!(
            rows[1],
            vec![
                "Yılmaz, Ali".to_string(),
                "satır\nkırık \"tırnak\"".to_string()
            ]
        );
        assert_eq!(rows[2], vec!["x".to_string(), "y".to_string()]);
        let (rows, more) = parse("1\n2\n3\n4\n", ',', 2);
        assert_eq!((rows.len(), more), (2, 2));
    }

    #[test]
    fn table_widths_are_capped_and_short_columns_get_a_minimum() {
        let long = "x".repeat(60);
        let t = table(&format!("a,b\n{long},z\n"), ',', ROWS_MAX);
        assert_eq!(t.widths, vec![WIDTH_MAX_CHARS, 3]);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.more, 0);
        assert_eq!(table("", ',', 10).widths, Vec::<usize>::new());
    }
}
