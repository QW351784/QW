//! Batch file hashing and checksum verification: MD5, SHA-1, SHA-256 and SHA-512 computed in
//! one pass over each file, compared against expected checksums, with a background job that
//! reports progress and can be cancelled. Pure logic over `std::io` and RustCrypto digests.

use std::fs::File;
use std::io::{self, Read};
use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;

use md5::Md5;
use parking_lot::Mutex;
use sha1::Sha1;
use sha2::{Digest as _, Sha256, Sha512};

/// Read size for hashing; large enough to keep the disks busy with little memory.
pub const CHUNK: usize = 256 * 1024;

/// A digest algorithm the checksum panel can compute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Algorithm {
    /// MD5 (32 hex digits).
    Md5,
    /// SHA-1 (40 hex digits).
    Sha1,
    /// SHA-256 (64 hex digits).
    Sha256,
    /// SHA-512 (128 hex digits).
    Sha512,
}

impl Algorithm {
    /// All algorithms, cheapest first.
    pub const ALL: [Self; 4] = [Self::Md5, Self::Sha1, Self::Sha256, Self::Sha512];

    /// Display name: "MD5", "SHA-1", "SHA-256", "SHA-512".
    pub fn name(self) -> &'static str {
        match self {
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha512 => "SHA-512",
        }
    }

    /// Parses "md5", "sha1", "sha-1", "SHA256", "sha_256" and the like.
    pub fn parse(text: &str) -> Option<Self> {
        let key: String = text
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "md5" => Some(Self::Md5),
            "sha1" => Some(Self::Sha1),
            "sha256" => Some(Self::Sha256),
            "sha512" => Some(Self::Sha512),
            _ => None,
        }
    }

    /// Number of hex digits in the digest.
    pub fn hex_len(self) -> usize {
        match self {
            Self::Md5 => 32,
            Self::Sha1 => 40,
            Self::Sha256 => 64,
            Self::Sha512 => 128,
        }
    }

    /// The algorithm whose digest has `len` hex digits.
    pub fn from_hex_len(len: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.hex_len() == len)
    }
}

impl std::fmt::Display for Algorithm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Digests computed for one file; only the requested ones are present.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Computed {
    /// MD5 hex digest, when requested.
    pub md5: Option<String>,
    /// SHA-1 hex digest, when requested.
    pub sha1: Option<String>,
    /// SHA-256 hex digest, when requested.
    pub sha256: Option<String>,
    /// SHA-512 hex digest, when requested.
    pub sha512: Option<String>,
}

impl Computed {
    /// The digest for `algorithm`, when it was computed.
    pub fn get(&self, algorithm: Algorithm) -> Option<&str> {
        match algorithm {
            Algorithm::Md5 => self.md5.as_deref(),
            Algorithm::Sha1 => self.sha1.as_deref(),
            Algorithm::Sha256 => self.sha256.as_deref(),
            Algorithm::Sha512 => self.sha512.as_deref(),
        }
    }

    /// The computed digests in the order of `algorithms` (skipping the ones not computed).
    pub fn pairs(&self, algorithms: &[Algorithm]) -> Vec<(Algorithm, String)> {
        algorithms
            .iter()
            .filter_map(|&a| self.get(a).map(|h| (a, h.to_string())))
            .collect()
    }

    /// Does `expected` (hex, any case, optional `0x` prefix) equal one of the computed digests?
    /// When the length names an algorithm, only that digest is looked at, so a SHA-256 value
    /// never matches by accident against an MD5 one.
    pub fn matches(&self, expected: &str) -> bool {
        let cleaned = clean_hex(expected);
        if let Some(alg) = Algorithm::from_hex_len(cleaned.len())
            && let Some(actual) = self.get(alg)
        {
            return actual.eq_ignore_ascii_case(&cleaned);
        }
        Algorithm::ALL
            .into_iter()
            .filter_map(|a| self.get(a))
            .any(|actual| actual.eq_ignore_ascii_case(&cleaned))
    }
}

/// Trims and lower-cases a hex digest, dropping an optional `0x` prefix.
pub fn clean_hex(text: &str) -> String {
    let t = text.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    t.to_ascii_lowercase()
}

/// Whether `text` is a hex digest of one of the known lengths.
pub fn looks_like_digest(text: &str) -> bool {
    let c = clean_hex(text);
    Algorithm::from_hex_len(c.len()).is_some() && c.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Feeds one file through every wanted algorithm at once.
pub struct MultiHasher {
    md5: Option<Md5>,
    sha1: Option<Sha1>,
    sha256: Option<Sha256>,
    sha512: Option<Sha512>,
}

impl MultiHasher {
    /// A hasher for the given algorithms (empty means all four; duplicates are ignored).
    pub fn new(algorithms: &[Algorithm]) -> Self {
        let wanted = |a: Algorithm| algorithms.is_empty() || algorithms.contains(&a);
        Self {
            md5: wanted(Algorithm::Md5).then(Md5::new),
            sha1: wanted(Algorithm::Sha1).then(Sha1::new),
            sha256: wanted(Algorithm::Sha256).then(Sha256::new),
            sha512: wanted(Algorithm::Sha512).then(Sha512::new),
        }
    }

    /// Adds the next block of file bytes to every digest.
    pub fn update(&mut self, data: &[u8]) {
        if let Some(h) = &mut self.md5 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha1 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha256 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha512 {
            h.update(data);
        }
    }

    /// Finishes all digests as lower-case hex.
    pub fn finish(self) -> Computed {
        Computed {
            md5: self.md5.map(|h| crate::format::hex(&h.finalize())),
            sha1: self.sha1.map(|h| crate::format::hex(&h.finalize())),
            sha256: self.sha256.map(|h| crate::format::hex(&h.finalize())),
            sha512: self.sha512.map(|h| crate::format::hex(&h.finalize())),
        }
    }
}

/// Hashes everything `reader` yields, calling `progress` with the cumulative byte count after
/// each block.
pub fn hash_reader(
    reader: &mut impl Read,
    algorithms: &[Algorithm],
    progress: &mut dyn FnMut(u64),
) -> io::Result<Computed> {
    let mut hasher = MultiHasher::new(algorithms);
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
    Ok(hasher.finish())
}

/// Hashes one file on disk.
pub fn hash_file(path: &Path, algorithms: &[Algorithm]) -> io::Result<Computed> {
    let mut file = File::open(path)?;
    hash_reader(&mut file, algorithms, &mut |_| {})
}

/// One expected checksum read from a checksum text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedHash {
    /// The expected digest, lower-case hex.
    pub hex: String,
    /// Algorithm named by the line, or inferred from the digest length.
    pub algorithm: Algorithm,
    /// File name the line refers to; `None` for a bare digest line.
    pub file: Option<String>,
}

/// Parses a checksum text into its lines. Accepts GNU coreutils (`<hex>  <name>`, `<hex> *<name>`),
/// BSD (`MD5 (<name>) = <hex>`), and bare digest lines. Blank lines and `#` / `;` comments are
/// skipped, as are lines that hold no recognizable digest.
pub fn parse_checksums(text: &str) -> Vec<ExpectedHash> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(e) = parse_bsd_line(line).or_else(|| parse_gnu_line(line)) {
            out.push(e);
        }
    }
    out
}

/// `MD5 (name) = hex` / `SHA256 (name) = hex`.
fn parse_bsd_line(line: &str) -> Option<ExpectedHash> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    let alg = Algorithm::parse(line[..open].trim())?;
    let rest = line[close + 1..].trim();
    let hex = clean_hex(rest.strip_prefix('=')?.trim());
    if hex.len() != alg.hex_len() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(ExpectedHash {
        hex,
        algorithm: alg,
        file: Some(line[open + 1..close].trim().to_string()),
    })
}

/// `hex  name`, `hex *name`, or a bare `hex`.
fn parse_gnu_line(line: &str) -> Option<ExpectedHash> {
    let (first, rest) = match line.split_once(char::is_whitespace) {
        Some((a, b)) => (a, b.trim_start()),
        None => (line, ""),
    };
    let hex = clean_hex(first);
    let alg = Algorithm::from_hex_len(hex.len())?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let name = rest.trim_start_matches('*').trim();
    Some(ExpectedHash {
        hex,
        algorithm: alg,
        file: (!name.is_empty()).then(|| name.to_string()),
    })
}

/// Whether the file a checksum line names is `path`: by file name alone, or as a path suffix
/// (checksum files often keep the folder they were made in, like `Photos/a.jpg`).
pub fn declared_matches_path(declared: &str, path: &Path) -> bool {
    let declared = declared.replace('\\', "/");
    let declared = declared.trim_start_matches("./");
    let target = path.to_string_lossy().replace('\\', "/");
    if target == declared || target.ends_with(&format!("/{declared}")) {
        return true;
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| declared == name || declared.ends_with(&format!("/{name}")))
}

/// One file to hash and, optionally, the checksums it should have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashRequest {
    /// The file on disk.
    pub path: PathBuf,
    /// Expected digests (hex, any case); empty when the file is only being hashed.
    pub expected: Vec<String>,
}

impl HashRequest {
    /// A request that only computes the digests.
    pub fn compute(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            expected: Vec::new(),
        }
    }

    /// A request that checks the file against one expected digest.
    pub fn verify(path: impl Into<PathBuf>, expected: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            expected: vec![expected.into()],
        }
    }
}

/// Algorithms a request needs: the ones its expected digests imply, or all four when nothing is
/// expected. A caller that always wants a fixed set can pass its own list instead.
pub fn algorithms_for(requests: &[HashRequest]) -> Vec<Algorithm> {
    let mut out: Vec<Algorithm> = Vec::new();
    for r in requests {
        for e in &r.expected {
            if let Some(a) = Algorithm::from_hex_len(clean_hex(e).len())
                && !out.contains(&a)
            {
                out.push(a);
            }
        }
    }
    if out.is_empty() {
        return Algorithm::ALL.to_vec();
    }
    out
}

/// How a file's computed digests compare with the expected ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// No checksum was expected; the digests were only computed.
    Computed,
    /// One of the expected checksums matches a computed digest.
    Match,
    /// None of the expected checksums matches.
    Mismatch {
        /// The expected checksums, as given.
        expected: Vec<String>,
    },
}

/// What hashing (and checking) one file produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashOutcome {
    /// The file was read.
    Done {
        /// The file hashed.
        path: PathBuf,
        /// File size in bytes.
        size: u64,
        /// The computed digests.
        hashes: Computed,
        /// Result of comparing with the expected checksums.
        verdict: Verdict,
    },
    /// The file could not be read.
    Failed {
        /// The file that failed.
        path: PathBuf,
        /// Why it failed.
        error: String,
    },
}

impl HashOutcome {
    /// The file this outcome is about.
    pub fn path(&self) -> &Path {
        match self {
            Self::Done { path, .. } | Self::Failed { path, .. } => path,
        }
    }
}

/// Hashes one request: the whole file is read once through every needed algorithm.
pub fn run_request(request: &HashRequest, algorithms: &[Algorithm]) -> HashOutcome {
    let path = request.path.clone();
    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(e) => {
            return HashOutcome::Failed {
                path,
                error: e.to_string(),
            };
        }
    };
    let mut done = 0u64;
    let hashes = match hash_reader(&mut file, algorithms, &mut |n| done = n) {
        Ok(h) => h,
        Err(e) => {
            return HashOutcome::Failed {
                path,
                error: e.to_string(),
            };
        }
    };
    let verdict = if request.expected.is_empty() {
        Verdict::Computed
    } else if request.expected.iter().any(|e| hashes.matches(e)) {
        Verdict::Match
    } else {
        Verdict::Mismatch {
            expected: request.expected.clone(),
        }
    };
    HashOutcome::Done {
        path,
        size: done,
        hashes,
        verdict,
    }
}

/// Live counters of a running [`HashJob`].
#[derive(Debug, Default)]
pub struct HashProgress {
    files_done: AtomicUsize,
    files_total: AtomicUsize,
    bytes: AtomicU64,
    cancelled: AtomicBool,
    current: Mutex<String>,
}

impl HashProgress {
    /// Files finished so far.
    pub fn files_done(&self) -> usize {
        self.files_done.load(Ordering::Relaxed)
    }

    /// Files in the job.
    pub fn files_total(&self) -> usize {
        self.files_total.load(Ordering::Relaxed)
    }

    /// Bytes read so far (across all files).
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// Whether cancel was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// The file being hashed right now (empty before the first file is opened).
    pub fn current(&self) -> String {
        self.current.lock().clone()
    }
}

/// Runs requests one after another, stopping at the next file boundary when `cancel` is set
/// or `progress` says cancelled. Returns the outcomes finished so far.
pub fn hash_batch(
    requests: &[HashRequest],
    algorithms: &[Algorithm],
    progress: &HashProgress,
) -> Vec<HashOutcome> {
    let algs = if algorithms.is_empty() {
        algorithms_for(requests)
    } else {
        algorithms.to_vec()
    };
    progress
        .files_total
        .store(requests.len(), Ordering::Relaxed);
    let mut out = Vec::with_capacity(requests.len());
    for request in requests {
        if progress.is_cancelled() {
            break;
        }
        *progress.current.lock() = request.path.to_string_lossy().into_owned();
        let outcome = run_request(request, &algs);
        if progress.is_cancelled() {
            *progress.current.lock() = String::new();
            break;
        }
        if let HashOutcome::Done { size, .. } = &outcome {
            progress.bytes.fetch_add(*size, Ordering::Relaxed);
        }
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        out.push(outcome);
    }
    *progress.current.lock() = String::new();
    out
}

/// A background batch hash / verification job.
pub struct HashJob {
    cancel: Arc<AtomicBool>,
    progress: Arc<HashProgress>,
    result: Arc<Mutex<Option<Vec<HashOutcome>>>>,
    done: Arc<AtomicBool>,
}

impl HashJob {
    /// Starts hashing `requests` on a background thread. An empty `algorithms` list picks what
    /// the expected checksums need, or all four when nothing is expected.
    pub fn start(requests: Vec<HashRequest>, algorithms: Vec<Algorithm>) -> Self {
        let job = Self {
            cancel: Arc::default(),
            progress: Arc::new(HashProgress::default()),
            result: Arc::default(),
            done: Arc::default(),
        };
        let (progress, result, done) = (
            Arc::clone(&job.progress),
            Arc::clone(&job.result),
            Arc::clone(&job.done),
        );
        let _ = thread::Builder::new()
            .name("arke-hash".into())
            .spawn(move || {
                let out = hash_batch(&requests, &algorithms, &progress);
                *result.lock() = Some(out);
                done.store(true, Ordering::Release);
            });
        job
    }

    /// Live counters of the job.
    pub fn progress(&self) -> &HashProgress {
        &self.progress
    }

    /// Whether the job has finished (or been cancelled and unwound).
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// The outcomes once the job has finished (taken: later calls return `None`).
    pub fn take(&self) -> Option<Vec<HashOutcome>> {
        if !self.is_done() {
            return None;
        }
        self.result.lock().take()
    }

    /// Stops the job after the file it is reading right now.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.progress.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for HashJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Builds one request per file in a checksum text, reading relative names from `base_dir`.
/// Files named in the text but missing on disk are still listed, so the report shows them as
/// failed instead of silently dropping them. Lines without a file name are skipped.
pub fn requests_from_text(base_dir: &Path, text: &str) -> Vec<HashRequest> {
    let mut out: Vec<HashRequest> = Vec::new();
    for entry in parse_checksums(text) {
        let Some(name) = entry.file else {
            continue;
        };
        let rel = name.replace('/', MAIN_SEPARATOR_STR);
        let path = base_dir.join(rel);
        if let Some(existing) = out.iter_mut().find(|r| r.path == path) {
            existing.expected.push(entry.hex);
        } else {
            out.push(HashRequest {
                path,
                expected: vec![entry.hex],
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    const ABC_MD5: &str = "900150983cd24fb0d6963f7d28e17f72";
    const ABC_SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const ABC_SHA512: &str = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";

    #[test]
    fn known_digests_of_abc_and_empty() {
        let mut all = MultiHasher::new(&[]);
        all.update(b"abc");
        let c = all.finish();
        assert_eq!(c.md5.as_deref(), Some(ABC_MD5));
        assert_eq!(c.sha1.as_deref(), Some(ABC_SHA1));
        assert_eq!(c.sha256.as_deref(), Some(ABC_SHA256));
        assert_eq!(c.sha512.as_deref(), Some(ABC_SHA512));

        let empty = MultiHasher::new(&[Algorithm::Md5, Algorithm::Sha256]).finish();
        assert_eq!(
            empty.md5.as_deref(),
            Some("d41d8cd98f00b204e9800998ecf8427e")
        );
        assert_eq!(
            empty.sha256.as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(empty.sha1, None);
        assert_eq!(empty.sha512, None);
    }

    #[test]
    fn algorithm_names_and_lengths() {
        assert_eq!(Algorithm::parse("sha-256"), Some(Algorithm::Sha256));
        assert_eq!(Algorithm::parse("MD5"), Some(Algorithm::Md5));
        assert_eq!(Algorithm::parse("SHA512"), Some(Algorithm::Sha512));
        assert_eq!(Algorithm::parse("sha1"), Some(Algorithm::Sha1));
        assert_eq!(Algorithm::parse("crc32"), None);
        assert_eq!(Algorithm::from_hex_len(40), Some(Algorithm::Sha1));
        assert_eq!(Algorithm::from_hex_len(41), None);
        assert_eq!(Algorithm::Sha512.to_string(), "SHA-512");
        assert_eq!(Algorithm::Md5.name(), "MD5");
    }

    #[test]
    fn computed_matches_by_length_and_case() {
        let c = Computed {
            md5: Some(ABC_MD5.into()),
            sha256: Some(ABC_SHA256.into()),
            ..Computed::default()
        };
        assert!(c.matches(&ABC_MD5.to_uppercase()));
        assert!(c.matches(&format!("0x{ABC_SHA256}")));
        assert!(!c.matches(ABC_SHA1), "not computed: cannot match");
        assert!(!c.matches(&"0".repeat(64)));
        assert_eq!(
            c.pairs(&[Algorithm::Md5, Algorithm::Sha1, Algorithm::Sha256])
                .len(),
            2
        );
        assert!(looks_like_digest(ABC_MD5));
        assert!(!looks_like_digest("xyz"));
    }

    #[test]
    fn hash_reader_reports_cumulative_bytes() {
        let data = vec![7u8; CHUNK + 10];
        let mut seen = Vec::new();
        let c = hash_reader(&mut data.as_slice(), &[Algorithm::Sha256], &mut |n| {
            seen.push(n);
        })
        .expect("hash");
        assert!(c.sha256.is_some());
        assert_eq!(seen.last().copied(), Some((CHUNK + 10) as u64));
        assert!(seen.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn parse_gnu_bsd_and_bare_lines() {
        let text = format!(
            "# comment\n; another\n{ABC_MD5}  photo.jpg\n{ABC_SHA256} *docs/a.txt\nMD5 (other.bin) = {ABC_MD5}\nSHA-1 (x) = {ABC_SHA1}\n{ABC_SHA512}\nnot a line\n"
        );
        let list = parse_checksums(&text);
        assert_eq!(list.len(), 5);
        assert_eq!(list[0].hex, ABC_MD5);
        assert_eq!(list[0].algorithm, Algorithm::Md5);
        assert_eq!(list[0].file.as_deref(), Some("photo.jpg"));
        assert_eq!(list[1].file.as_deref(), Some("docs/a.txt"));
        assert_eq!(list[2].file.as_deref(), Some("other.bin"));
        assert_eq!(list[3].algorithm, Algorithm::Sha1);
        assert_eq!(list[4].file, None);
        assert_eq!(list[4].algorithm, Algorithm::Sha512);
    }

    #[test]
    fn declared_names_match_by_suffix_or_file_name() {
        let p = Path::new("/home/ali/photos/photo.jpg");
        assert!(declared_matches_path("photo.jpg", p));
        assert!(declared_matches_path("./photos/photo.jpg", p));
        assert!(declared_matches_path("other\\photos\\photo.jpg", p));
        assert!(!declared_matches_path("other.jpg", p));
        assert!(!declared_matches_path("photos/photo.jpg.bak", p));
    }

    #[test]
    fn verify_match_mismatch_and_compute() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("abc.txt");
        fs::write(&path, b"abc").expect("write");

        let ok = run_request(
            &HashRequest::verify(&path, ABC_SHA256.to_uppercase()),
            &Algorithm::ALL,
        );
        let HashOutcome::Done {
            size,
            verdict,
            hashes,
            ..
        } = ok
        else {
            panic!("should hash");
        };
        assert_eq!(size, 3);
        assert_eq!(verdict, Verdict::Match);
        assert_eq!(hashes.sha512.as_deref(), Some(ABC_SHA512));

        let bad = run_request(
            &HashRequest::verify(&path, "0".repeat(64)),
            &[Algorithm::Sha256],
        );
        let HashOutcome::Done { verdict, .. } = bad else {
            panic!("should hash");
        };
        assert_eq!(
            verdict,
            Verdict::Mismatch {
                expected: vec!["0".repeat(64)]
            }
        );

        let only = run_request(&HashRequest::compute(&path), &Algorithm::ALL);
        let HashOutcome::Done { verdict, .. } = only else {
            panic!("should hash");
        };
        assert_eq!(verdict, Verdict::Computed);

        let missing = run_request(
            &HashRequest::compute(dir.path().join("nope")),
            &Algorithm::ALL,
        );
        assert!(matches!(missing, HashOutcome::Failed { .. }));
    }

    #[test]
    fn algorithms_for_reads_expected_lengths() {
        let reqs = vec![
            HashRequest::verify("a", ABC_MD5),
            HashRequest::verify("b", ABC_MD5),
            HashRequest::verify("c", ABC_SHA512),
        ];
        assert_eq!(
            algorithms_for(&reqs),
            vec![Algorithm::Md5, Algorithm::Sha512]
        );
        assert_eq!(
            algorithms_for(&[HashRequest::compute("a")]),
            Algorithm::ALL.to_vec()
        );
        assert_eq!(
            algorithms_for(&[HashRequest::verify("a", "abc"), HashRequest::compute("b")]),
            Algorithm::ALL.to_vec()
        );
    }

    #[test]
    fn requests_from_text_merges_lines_of_the_same_file() {
        let text =
            format!("{ABC_MD5}  photo.jpg\n{ABC_SHA256} *photo.jpg\n{ABC_SHA1}  other.jpg\n");
        let reqs = requests_from_text(Path::new("/base"), &text);
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].path, Path::new("/base").join("photo.jpg"));
        assert_eq!(
            reqs[0].expected,
            vec![ABC_MD5.to_string(), ABC_SHA256.to_string()]
        );
        assert_eq!(reqs[1].expected, vec![ABC_SHA1.to_string()]);
    }

    #[test]
    fn hash_batch_runs_and_honours_cancel() {
        let dir = tempfile::tempdir().expect("tempdir");
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, b"abc").expect("write");
        fs::write(&b, b"abc").expect("write");
        let requests = vec![
            HashRequest::verify(&a, ABC_SHA256),
            HashRequest::verify(&b, "f".repeat(64)),
        ];
        let progress = HashProgress::default();
        let out = hash_batch(&requests, &[Algorithm::Sha256], &progress);
        assert_eq!(out.len(), 2);
        assert_eq!(progress.files_done(), 2);
        assert_eq!(progress.files_total(), 2);
        assert_eq!(progress.bytes(), 6);
        assert!(matches!(
            &out[0],
            HashOutcome::Done {
                verdict: Verdict::Match,
                ..
            }
        ));
        assert!(matches!(
            &out[1],
            HashOutcome::Done {
                verdict: Verdict::Mismatch { .. },
                ..
            }
        ));

        progress.cancelled.store(true, Ordering::Relaxed);
        let out = hash_batch(&requests, &[Algorithm::Sha256], &progress);
        assert!(out.is_empty());
    }

    #[test]
    fn background_job_finishes_and_delivers_results() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("abc.txt");
        fs::write(&path, b"abc").expect("write");
        let job = HashJob::start(
            vec![HashRequest::verify(&path, ABC_MD5)],
            vec![Algorithm::Md5],
        );
        let start = Instant::now();
        while !job.is_done() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(job.is_done());
        let out = job.take().expect("outcome");
        assert_eq!(out.len(), 1);
        assert!(matches!(
            &out[0],
            HashOutcome::Done {
                verdict: Verdict::Match,
                ..
            }
        ));
        assert!(job.take().is_none(), "take hands the result out once");
    }

    #[test]
    fn cancelling_a_job_keeps_finished_results() {
        let dir = tempfile::tempdir().expect("tempdir");
        let requests: Vec<HashRequest> = (0..5)
            .map(|i| {
                let p = dir.path().join(format!("f{i}.bin"));
                fs::write(&p, vec![i as u8; 1024]).expect("write");
                HashRequest::compute(p)
            })
            .collect();
        let job = HashJob::start(requests, vec![Algorithm::Md5]);
        job.cancel();
        let start = Instant::now();
        while !job.is_done() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(5));
        }
        let out = job.take().expect("outcome");
        assert!(
            out.len() < 5,
            "cancel stops before all files: {}",
            out.len()
        );
    }
}
