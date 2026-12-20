//! Resumable copy records: what a copy was doing (source, destination, how many bytes are
//! already at the destination), saved as JSON so an interrupted copy can pick up where it
//! stopped after a pause, a failure or a restart.
//!
//! A record only resumes while the source is still the file it was (same size and last write
//! time) and the destination holds exactly the bytes the record says: then copying continues
//! at `done` instead of starting over. Finished records are dropped from the journal.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Where a copy stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferState {
    /// Known, not started yet.
    Waiting,
    /// Copying right now.
    Running,
    /// Stopped by the user; `done` bytes are at the destination.
    Paused,
    /// Stopped by an error; `done` bytes are at the destination.
    Failed,
    /// Every byte arrived.
    Done,
}

/// One copy that can be picked up again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferRecord {
    /// The file being copied.
    pub source: PathBuf,
    /// Where it goes (the partial file lives here while copying).
    pub destination: PathBuf,
    /// Size of the source when the record was made.
    pub total: u64,
    /// Bytes already written to the destination.
    pub done: u64,
    /// Source size when the record was made (checked before resuming).
    pub source_size: u64,
    /// Source last write time when the record was made, nanoseconds since the Unix epoch.
    pub source_modified: u128,
    /// Where the copy stands.
    pub state: TransferState,
}

fn modified_stamp(path: &Path) -> io::Result<(u64, u128)> {
    let meta = fs::metadata(path)?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Ok((meta.len(), stamp))
}

impl TransferRecord {
    /// A record for copying `source` to `destination`, starting from zero.
    pub fn new(source: &Path, destination: &Path) -> io::Result<Self> {
        let meta = fs::metadata(source)?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "resumable copies only handle files",
            ));
        }
        let (source_size, source_modified) = modified_stamp(source)?;
        Ok(Self {
            source: source.to_path_buf(),
            destination: destination.to_path_buf(),
            total: source_size,
            done: 0,
            source_size,
            source_modified,
            state: TransferState::Waiting,
        })
    }

    /// Whether the source still has the size and last write time the record remembers.
    pub fn source_unchanged(&self) -> bool {
        modified_stamp(&self.source).is_ok_and(|(size, modified)| {
            size == self.source_size && modified == self.source_modified
        })
    }

    /// Bytes already at the destination: 0 when the destination doesn't exist, `None` when it
    /// can't be read.
    pub fn destination_bytes(&self) -> Option<u64> {
        match fs::metadata(&self.destination) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(0),
            Ok(m) if m.is_file() => Some(m.len()),
            _ => None,
        }
    }

    /// Whether [`Self::resume`] can continue this copy instead of starting over.
    pub fn can_resume(&self) -> bool {
        self.state != TransferState::Done
            && self.done <= self.total
            && self.done <= self.source_size
            && self.source_unchanged()
            && self.destination_bytes() == Some(self.done)
    }

    /// Where copying continues, if it can ([`Self::can_resume`]).
    pub fn resume_offset(&self) -> Option<u64> {
        self.can_resume().then_some(self.done)
    }

    /// Copies the rest of the source to the destination in `chunk`-byte pieces, starting at
    /// `done`. Stops early and goes to [`TransferState::Paused`] when `cancel` is raised. On an
    /// error the record goes to [`TransferState::Failed`] and the error is returned; `done`
    /// holds what made it to the destination.
    pub fn resume(&mut self, cancel: &AtomicBool, chunk: usize) -> io::Result<()> {
        if self.state == TransferState::Done {
            return Ok(());
        }
        if !self.source_unchanged() {
            self.state = TransferState::Failed;
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source changed since the copy was recorded",
            ));
        }
        let result = self.copy_rest(cancel, chunk.max(1));
        match result {
            Ok(()) if self.done == self.total => {
                self.state = TransferState::Done;
                Ok(())
            }
            Ok(()) => {
                self.state = TransferState::Paused;
                Ok(())
            }
            Err(e) => {
                self.state = TransferState::Failed;
                Err(e)
            }
        }
    }

    fn copy_rest(&mut self, cancel: &AtomicBool, chunk: usize) -> io::Result<()> {
        let mut src = fs::File::open(&self.source)?;
        src.seek(SeekFrom::Start(self.done))?;
        if let Some(parent) = self.destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut dst = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&self.destination)?;
        // anything past `done` is not trustworthy: cut the partial file back to what is recorded
        dst.set_len(self.done)?;
        dst.seek(SeekFrom::Start(self.done))?;
        self.state = TransferState::Running;
        let mut buf = vec![0u8; chunk];
        let mut left = self.total.saturating_sub(self.done);
        while left > 0 {
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let want = buf.len().min(left as usize);
            let n = src.read(&mut buf[..want])?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "source ended before its recorded size",
                ));
            }
            dst.write_all(&buf[..n])?;
            self.done += n as u64;
            left -= n as u64;
        }
        dst.flush()
    }
}

/// Why a journal could not be read or written.
#[derive(Debug, Error)]
pub enum JournalError {
    /// Reading or writing the file failed.
    #[error("transfer journal: {0}")]
    Io(#[from] io::Error),
    /// The file is not valid journal JSON.
    #[error("transfer journal: {0}")]
    Json(#[from] serde_json::Error),
}

/// The saved copies, one entry per source/destination pair.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferJournal {
    records: Vec<TransferRecord>,
}

impl TransferJournal {
    /// The records, in the order they were added.
    pub fn records(&self) -> &[TransferRecord] {
        &self.records
    }

    /// Adds `record`, replacing an earlier record for the same source and destination.
    pub fn upsert(&mut self, record: TransferRecord) {
        if let Some(ix) = self
            .records
            .iter()
            .position(|r| r.source == record.source && r.destination == record.destination)
        {
            self.records[ix] = record;
        } else {
            self.records.push(record);
        }
    }

    /// Drops finished records; returns how many went.
    pub fn remove_done(&mut self) -> usize {
        let before = self.records.len();
        self.records.retain(|r| r.state != TransferState::Done);
        before - self.records.len()
    }

    /// Reads the journal at `path`; a missing file is an empty journal.
    pub fn load(path: &Path) -> Result<Self, JournalError> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Saves the journal at `path` as JSON (written beside the file and renamed into place).
    pub fn save(&self, path: &Path) -> Result<(), JournalError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cancel_flag() -> AtomicBool {
        AtomicBool::new(false)
    }

    #[test]
    fn record_resumes_from_the_bytes_already_copied() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("movie.bin");
        let dst = tmp.path().join("out/movie.bin");
        let body: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &body).expect("write");

        let mut rec = TransferRecord::new(&src, &dst).expect("record");
        assert_eq!(rec.total, 1000);
        assert_eq!(rec.resume_offset(), Some(0));

        // pretend 300 bytes made it before the pause
        fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");
        fs::write(&dst, &body[..300]).expect("partial");
        rec.done = 300;
        rec.state = TransferState::Paused;
        assert!(rec.can_resume());
        assert_eq!(rec.resume_offset(), Some(300));

        // junk past the recorded end is cut back before continuing
        let mut f = OpenOptions::new().append(true).open(&dst).expect("open");
        f.write_all(b"junk").expect("junk");
        drop(f);

        rec.resume(&cancel_flag(), 64).expect("resume");
        assert_eq!(rec.state, TransferState::Done);
        assert_eq!(rec.done, 1000);
        assert_eq!(fs::read(&dst).expect("read"), body);
        assert!(!rec.can_resume());
        assert_eq!(rec.resume_offset(), None);
        // resuming a finished record is a no-op
        rec.resume(&cancel_flag(), 64).expect("noop");
    }

    #[test]
    fn a_changed_source_is_not_resumed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("data.bin");
        let dst = tmp.path().join("data.copy");
        fs::write(&src, vec![1u8; 128]).expect("write");
        let mut rec = TransferRecord::new(&src, &dst).expect("record");
        fs::write(&dst, vec![1u8; 64]).expect("partial");
        rec.done = 64;
        rec.state = TransferState::Paused;
        assert!(rec.can_resume());

        fs::write(&src, vec![2u8; 200]).expect("change source");
        assert!(!rec.can_resume());
        let err = rec.resume(&cancel_flag(), 16).expect_err("refuse");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(rec.state, TransferState::Failed);
    }

    #[test]
    fn a_raised_cancel_pauses_and_keeps_the_offset() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("big.bin");
        let dst = tmp.path().join("big.copy");
        fs::write(&src, vec![9u8; 500]).expect("write");
        let mut rec = TransferRecord::new(&src, &dst).expect("record");
        let cancel = AtomicBool::new(true);
        rec.resume(&cancel, 32).expect("paused");
        assert_eq!(rec.state, TransferState::Paused);
        assert_eq!(rec.done, 0);
        assert!(rec.can_resume());

        cancel.store(false, Ordering::Relaxed);
        rec.resume(&cancel, 32).expect("done");
        assert_eq!(rec.state, TransferState::Done);
        assert_eq!(fs::read(&dst).expect("read").len(), 500);
    }

    #[test]
    fn journal_upserts_removes_and_round_trips() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("a.bin");
        fs::write(&src, vec![0u8; 10]).expect("write");
        let mut journal = TransferJournal::default();
        let mut rec = TransferRecord::new(&src, &tmp.path().join("a.copy")).expect("record");
        journal.upsert(rec.clone());
        rec.done = 5;
        journal.upsert(rec.clone());
        assert_eq!(journal.records().len(), 1);
        assert_eq!(journal.records()[0].done, 5);

        let path = tmp.path().join("state/transfers.json");
        journal.save(&path).expect("save");
        let mut back = TransferJournal::load(&path).expect("load");
        assert_eq!(back, journal);

        let mut done = rec;
        done.state = TransferState::Done;
        done.done = done.total;
        back.upsert(done);
        assert_eq!(back.remove_done(), 1);
        assert!(back.records().is_empty());
        assert_eq!(
            TransferJournal::load(&tmp.path().join("none.json"))
                .expect("missing is empty")
                .records()
                .len(),
            0
        );
    }
}
