//! Ferry: sending files to another device on the local network, core protocol in pure Rust.
//!
//! Devices announce themselves with a UDP datagram ([`Announcement`], [`PeerBook`] keeps track of
//! who was heard recently); files travel over one TCP connection using frames: a 4-byte
//! big-endian length and a JSON [`Frame`], with the bytes of a file following its `File` frame.
//! Both sides must know the same short [`Token`]; the receiver refuses a session with any other
//! token. Every file is hashed (SHA-256) by the sender and checked by the receiver, and is
//! written to a `.qwpart` file that only takes its real name after the hash matches.
//!
//! Receiver paths are checked with [`safe_relative`]: no absolute paths, no `..`, no drive or
//! stream separators, so a sender can never write outside the destination folder.
//!
//! What is here: protocol, announcement encoding, peer timeouts, sending and receiving files.
//! What is left for the app: the sockets' UI, choosing the destination, showing the token.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Protocol version; a peer that speaks another one is rejected.
pub const PROTOCOL_VERSION: u16 = 1;

/// Multicast group the announcements go to.
pub const DISCOVERY_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 42, 99);

/// UDP port announcements go to.
pub const DISCOVERY_PORT: u16 = 47_545;

/// Prefix of an announcement datagram, so unrelated traffic on the port is ignored.
pub const ANNOUNCE_MAGIC: &[u8] = b"QW-FERRY/1 ";

/// How long a peer stays in the list without a new announcement.
pub const PEER_TIMEOUT: Duration = Duration::from_secs(30);

/// Largest control frame accepted (a JSON header, not file data).
pub const MAX_FRAME: u32 = 256 * 1024;

/// Bytes of a file read and written at a time.
const CHUNK: usize = 64 * 1024;

/// A device announcing where it listens for incoming files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announcement {
    /// Display name of the device.
    pub name: String,
    /// TCP port it accepts a session on.
    pub port: u16,
}

/// Encodes `announcement` as it is sent over UDP.
pub fn encode_announcement(announcement: &Announcement) -> Vec<u8> {
    let json = serde_json::to_vec(announcement).unwrap_or_default();
    let mut out = Vec::with_capacity(ANNOUNCE_MAGIC.len() + json.len());
    out.extend_from_slice(ANNOUNCE_MAGIC);
    out.extend_from_slice(&json);
    out
}

/// Decodes an announcement datagram; `None` when it isn't ours or is malformed.
pub fn decode_announcement(bytes: &[u8]) -> Option<Announcement> {
    let json = bytes.strip_prefix(ANNOUNCE_MAGIC)?;
    let a: Announcement = serde_json::from_slice(json).ok()?;
    (!a.name.is_empty() && a.port != 0).then_some(a)
}

/// The address announcements are sent to.
pub fn discovery_address() -> SocketAddr {
    SocketAddr::from((DISCOVERY_GROUP, DISCOVERY_PORT))
}

/// A socket joined to the discovery group, ready to send and receive announcements. `port` 0
/// binds any free port; [`DISCOVERY_PORT`] listens on the well-known one.
pub fn discovery_socket(port: u16) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(("0.0.0.0", port))?;
    socket.join_multicast_v4(&DISCOVERY_GROUP, &Ipv4Addr::UNSPECIFIED)?;
    Ok(socket)
}

/// Sends `announcement` to the discovery group.
pub fn announce(socket: &UdpSocket, announcement: &Announcement) -> io::Result<usize> {
    socket.send_to(&encode_announcement(announcement), discovery_address())
}

/// A peer with a valid announcement, kept by [`PeerBook`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Where its announcements came from.
    pub address: SocketAddr,
    /// What it calls itself.
    pub announcement: Announcement,
    /// When it was last heard.
    pub last_seen: Instant,
}

impl Peer {
    /// Where to connect: the announcing address with the port it gave.
    pub fn session_address(&self) -> SocketAddr {
        SocketAddr::new(self.address.ip(), self.announcement.port)
    }
}

/// Devices heard from, by address, dropping the ones that went quiet.
#[derive(Debug, Default)]
pub struct PeerBook {
    peers: BTreeMap<SocketAddr, Peer>,
}

impl PeerBook {
    /// An empty book.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an announcement from `address` at `now` (replacing what the same address said
    /// before).
    pub fn see(&mut self, address: SocketAddr, announcement: Announcement, now: Instant) {
        self.peers.insert(
            address,
            Peer {
                address,
                announcement,
                last_seen: now,
            },
        );
    }

    /// Drops peers not heard for `ttl`; returns how many went (the UI can tell by comparing
    /// [`Self::len`] before and after, or listen for the change).
    pub fn expire(&mut self, now: Instant, ttl: Duration) -> usize {
        let before = self.peers.len();
        self.peers
            .retain(|_, p| now.saturating_duration_since(p.last_seen) <= ttl);
        before - self.peers.len()
    }

    /// The peers still online at `now`, oldest announcement first.
    pub fn online(&self, now: Instant, ttl: Duration) -> Vec<&Peer> {
        let mut out: Vec<&Peer> = self
            .peers
            .values()
            .filter(|p| now.saturating_duration_since(p.last_seen) <= ttl)
            .collect();
        out.sort_by_key(|p| p.last_seen);
        out
    }

    /// How many peers are in the book (online or not yet expired).
    pub fn len(&self) -> usize {
        self.peers.len()
    }

    /// Whether nothing has been heard yet.
    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }
}

/// One file as the sender offers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOffer {
    /// Name at the receiver, relative to its destination folder.
    pub relative: String,
    /// Size in bytes.
    pub size: u64,
}

/// A local file to send, and the name it gets at the receiver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    /// The file on this machine.
    pub source: PathBuf,
    /// Its relative name at the receiver (`docs/report.pdf`).
    pub relative: String,
}

/// One file the receiver saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceivedFile {
    /// Where it was saved, relative to the destination folder.
    pub relative: PathBuf,
    /// Size in bytes.
    pub size: u64,
    /// SHA-256 of the content, as hex.
    pub sha256: String,
}

/// A control message between sender and receiver.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Frame {
    /// First frame: protocol, device name and the pairing token.
    Hello {
        /// Protocol version of the sender.
        protocol: u16,
        /// Name of the sending device.
        device: String,
        /// Pairing token.
        token: String,
    },
    /// Receiver agrees: token and protocol are fine.
    Accept,
    /// Receiver disagrees; the connection ends.
    Reject {
        /// Why.
        reason: String,
    },
    /// The files the sender is about to stream.
    Offer {
        /// Names and sizes.
        files: Vec<FileOffer>,
    },
    /// Receiver checked the offer and is ready for the files.
    Ready,
    /// Start of the file at `index` in the offer; its bytes follow.
    File {
        /// Index into the offer's files.
        index: u32,
    },
    /// The file's bytes are over, with their SHA-256 (hex) for the receiver to check.
    FileDone {
        /// SHA-256 of the file, as hex.
        sha256: String,
    },
    /// All files were sent.
    Finished,
    /// Yes / the last file matched.
    Ok,
    /// Something went wrong.
    Error {
        /// What.
        message: String,
    },
}

fn io_other(e: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    io::Error::other(e)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn write_frame(w: &mut impl Write, frame: &Frame) -> io::Result<()> {
    let json = serde_json::to_vec(frame).map_err(io_other)?;
    let Ok(len) = u32::try_from(json.len()) else {
        return Err(invalid("frame too large"));
    };
    if len > MAX_FRAME {
        return Err(invalid("frame too large"));
    }
    w.write_all(&len.to_be_bytes())?;
    w.write_all(&json)?;
    w.flush()
}

fn read_frame(r: &mut impl Read) -> io::Result<Frame> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len);
    if len > MAX_FRAME {
        return Err(invalid("frame too large"));
    }
    let mut json = vec![0u8; len as usize];
    r.read_exact(&mut json)?;
    serde_json::from_slice(&json).map_err(io_other)
}

/// A relative path that stays inside the destination folder: no absolute path, no `..`, no
/// drive or stream colons, splitting on both `/` and `\` whatever the platform. `None` when
/// the name would escape (or is empty).
pub fn safe_relative(path: &str) -> Option<PathBuf> {
    if path.starts_with('/') || path.starts_with('\\') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in path.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') || part.contains('\0') {
            return None;
        }
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Name of this device, as the receiver's list shows it: the computer name from the
/// environment, or `QW` when there is none.
fn default_device_name() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(name) = std::env::var(key)
            && !name.trim().is_empty()
        {
            return name;
        }
    }
    "QW".to_string()
}

/// The SHA-256 of `bytes`, as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::format::hex(&Sha256::digest(bytes))
}

/// Sends `files` to the receiver listening on `address`, presenting `token`. `progress` is
/// called with (bytes sent, bytes total) after each chunk. Returns the total bytes sent.
/// Cancelling stops between chunks and closes the connection; the receiver drops the partial
/// file.
pub fn send(
    address: SocketAddr,
    token: &str,
    files: &[Outgoing],
    progress: &mut dyn FnMut(u64, u64),
    cancel: &AtomicBool,
) -> io::Result<u64> {
    let mut offers = Vec::with_capacity(files.len());
    let mut total = 0u64;
    for f in files {
        let meta = fs::metadata(&f.source)?;
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a file: {}", f.source.display()),
            ));
        }
        if safe_relative(&f.relative).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("bad relative name: {}", f.relative),
            ));
        }
        total = total.saturating_add(meta.len());
        offers.push(FileOffer {
            relative: f.relative.clone(),
            size: meta.len(),
        });
    }

    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let device = default_device_name();

    write_frame(
        &mut stream,
        &Frame::Hello {
            protocol: PROTOCOL_VERSION,
            device,
            token: token.to_string(),
        },
    )?;
    match read_frame(&mut stream)? {
        Frame::Accept => {}
        Frame::Reject { reason } => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("receiver rejected the session: {reason}"),
            ));
        }
        other => return Err(invalid(format!("expected Accept, got {other:?}"))),
    }

    write_frame(&mut stream, &Frame::Offer { files: offers })?;
    match read_frame(&mut stream)? {
        Frame::Ready => {}
        Frame::Error { message } => return Err(invalid(format!("offer refused: {message}"))),
        other => return Err(invalid(format!("expected Ready, got {other:?}"))),
    }

    let mut sent = 0u64;
    let mut buf = vec![0u8; CHUNK];
    for (i, f) in files.iter().enumerate() {
        let Ok(index) = u32::try_from(i) else {
            return Err(invalid("too many files"));
        };
        write_frame(&mut stream, &Frame::File { index })?;
        let mut file = File::open(&f.source)?;
        let mut hasher = Sha256::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "transfer cancelled",
                ));
            }
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            stream.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            sent = sent.saturating_add(n as u64);
            progress(sent, total);
        }
        let sha = crate::format::hex(&hasher.finalize());
        write_frame(&mut stream, &Frame::FileDone { sha256: sha })?;
        match read_frame(&mut stream)? {
            Frame::Ok => {}
            Frame::Error { message } => return Err(invalid(format!("file refused: {message}"))),
            other => return Err(invalid(format!("expected Ok, got {other:?}"))),
        }
    }
    write_frame(&mut stream, &Frame::Finished)?;
    match read_frame(&mut stream)? {
        Frame::Ok => Ok(sent),
        other => Err(invalid(format!(
            "expected Ok after Finished, got {other:?}"
        ))),
    }
}

/// Receives one incoming session on `stream`, saving what arrives under `dest`. The session
/// needs `token` to match the sender's. Returns the files that were saved, in order. Files are
/// written to `<name>.qwpart` and renamed only after their SHA-256 matched.
pub fn receive(stream: &mut TcpStream, token: &str, dest: &Path) -> io::Result<Vec<ReceivedFile>> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    handshake(stream, token)?;
    let offers = match read_frame(stream)? {
        Frame::Offer { files } => files,
        Frame::Finished => {
            write_frame(stream, &Frame::Ok)?;
            return Ok(Vec::new());
        }
        _ => {
            let _ = write_frame(
                stream,
                &Frame::Error {
                    message: "expected Offer".into(),
                },
            );
            return Err(invalid("expected Offer"));
        }
    };
    let mut targets = Vec::with_capacity(offers.len());
    for offer in &offers {
        let Some(rel) = safe_relative(&offer.relative) else {
            let _ = write_frame(
                stream,
                &Frame::Error {
                    message: format!("unsafe path: {}", offer.relative),
                },
            );
            return Err(invalid(format!("unsafe path: {}", offer.relative)));
        };
        targets.push((rel, offer.size));
    }
    fs::create_dir_all(dest)?;
    write_frame(stream, &Frame::Ready)?;
    receive_files(stream, &targets, dest)
}

/// Reads Hello, checks protocol and token, answers Accept (or Reject and an error).
fn handshake(stream: &mut TcpStream, token: &str) -> io::Result<()> {
    let Frame::Hello {
        protocol,
        token: given,
        ..
    } = read_frame(stream)?
    else {
        let _ = write_frame(
            stream,
            &Frame::Reject {
                reason: "expected Hello".into(),
            },
        );
        return Err(invalid("expected Hello"));
    };
    if protocol != PROTOCOL_VERSION {
        let _ = write_frame(
            stream,
            &Frame::Reject {
                reason: format!("protocol {protocol} not supported"),
            },
        );
        return Err(invalid("protocol mismatch"));
    }
    if given != token {
        let _ = write_frame(
            stream,
            &Frame::Reject {
                reason: "wrong token".into(),
            },
        );
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "wrong token",
        ));
    }
    write_frame(stream, &Frame::Accept)
}

/// The file loop after Ready: one `File` frame starts a file, its bytes follow, then `FileDone`.
fn receive_files(
    stream: &mut TcpStream,
    targets: &[(PathBuf, u64)],
    dest: &Path,
) -> io::Result<Vec<ReceivedFile>> {
    let mut received = Vec::new();
    loop {
        match read_frame(stream)? {
            Frame::File { index } => {
                let file = receive_one(stream, index, targets, dest)?;
                write_frame(stream, &Frame::Ok)?;
                received.push(file);
            }
            Frame::Finished => {
                write_frame(stream, &Frame::Ok)?;
                return Ok(received);
            }
            Frame::Error { message } => return Err(invalid(format!("sender error: {message}"))),
            other => {
                let _ = write_frame(
                    stream,
                    &Frame::Error {
                        message: "unexpected frame".into(),
                    },
                );
                return Err(invalid(format!("unexpected frame: {other:?}")));
            }
        }
    }
}

/// Receives the bytes of file `index` into a `.qwpart` file, checks the SHA-256 the sender
/// names and renames the part file to its real name.
fn receive_one(
    stream: &mut TcpStream,
    index: u32,
    targets: &[(PathBuf, u64)],
    dest: &Path,
) -> io::Result<ReceivedFile> {
    let Some((rel, size)) = targets.get(index as usize).cloned() else {
        let _ = write_frame(
            stream,
            &Frame::Error {
                message: "index out of range".into(),
            },
        );
        return Err(invalid("file index out of range"));
    };
    let final_path = dest.join(&rel);
    if let Some(parent) = final_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let part_path = part_path_for(&final_path);
    let mut out = File::create(&part_path)?;
    let mut buf = vec![0u8; CHUNK];
    let mut left = size;
    let mut hasher = Sha256::new();
    while left > 0 {
        let want = buf.len().min(left as usize);
        let n = stream.read(&mut buf[..want])?;
        if n == 0 {
            drop(out);
            let _ = fs::remove_file(&part_path);
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "sender stopped in the middle of a file",
            ));
        }
        out.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        left -= n as u64;
    }
    out.flush()?;
    drop(out);
    let actual = crate::format::hex(&hasher.finalize());

    let Frame::FileDone { sha256: claimed } = read_frame(stream)? else {
        let _ = fs::remove_file(&part_path);
        let _ = write_frame(
            stream,
            &Frame::Error {
                message: "expected FileDone".into(),
            },
        );
        return Err(invalid("expected FileDone"));
    };
    if !actual.eq_ignore_ascii_case(&claimed) {
        let _ = fs::remove_file(&part_path);
        let _ = write_frame(
            stream,
            &Frame::Error {
                message: "checksum mismatch".into(),
            },
        );
        return Err(invalid("checksum mismatch"));
    }
    fs::rename(&part_path, &final_path)?;
    Ok(ReceivedFile {
        relative: rel,
        size,
        sha256: actual,
    })
}

/// The partial file a received file is written to before its name is given.
fn part_path_for(final_path: &Path) -> PathBuf {
    let mut name = final_path.as_os_str().to_os_string();
    name.push(".qwpart");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn outgoing(source: &Path, relative: &str) -> Outgoing {
        Outgoing {
            source: source.to_path_buf(),
            relative: relative.to_string(),
        }
    }

    #[test]
    fn announcements_round_trip_and_junk_is_ignored() {
        let a = Announcement {
            name: "Living room PC".into(),
            port: 51000,
        };
        let bytes = encode_announcement(&a);
        assert!(bytes.starts_with(ANNOUNCE_MAGIC));
        assert_eq!(decode_announcement(&bytes), Some(a));
        assert_eq!(decode_announcement(b"hello"), None);
        assert_eq!(
            decode_announcement(&encode_announcement(&Announcement {
                name: String::new(),
                port: 1
            })),
            None
        );
        assert!(decode_announcement(b"QW-FERRY/1 {not json").is_none());
    }

    #[test]
    fn peer_book_expires_silent_devices() {
        let mut book = PeerBook::new();
        let t0 = Instant::now();
        let a = SocketAddr::from(([192, 168, 1, 10], DISCOVERY_PORT));
        let b = SocketAddr::from(([192, 168, 1, 11], DISCOVERY_PORT));
        book.see(
            a,
            Announcement {
                name: "A".into(),
                port: 5001,
            },
            t0,
        );
        book.see(
            b,
            Announcement {
                name: "B".into(),
                port: 5002,
            },
            t0 + Duration::from_secs(20),
        );
        assert_eq!(book.len(), 2);
        let online = book.online(t0 + Duration::from_secs(25), PEER_TIMEOUT);
        assert_eq!(online.len(), 2);
        assert_eq!(
            online[0].session_address(),
            SocketAddr::from(([192, 168, 1, 10], 5001))
        );
        // A was last heard 40 s ago: gone; B is still fresh
        assert_eq!(book.expire(t0 + Duration::from_secs(40), PEER_TIMEOUT), 1);
        let online = book.online(t0 + Duration::from_secs(40), PEER_TIMEOUT);
        assert_eq!(online.len(), 1);
        assert_eq!(online[0].announcement.name, "B");
    }

    #[test]
    fn safe_relative_rejects_escapes() {
        assert_eq!(
            safe_relative("docs/report.pdf"),
            Some(PathBuf::from("docs/report.pdf"))
        );
        assert_eq!(
            safe_relative("a\\b\\c.txt"),
            Some(PathBuf::from("a").join("b").join("c.txt"))
        );
        assert_eq!(
            safe_relative("./a//b.txt"),
            Some(PathBuf::from("a").join("b.txt"))
        );
        for bad in [
            "",
            ".",
            "..",
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "C:\\evil",
            "\\\\server\\share",
            "a:stream",
            "z\0z",
        ] {
            assert_eq!(safe_relative(bad), None, "{bad:?} should be refused");
        }
    }

    #[test]
    fn sends_and_receives_files_over_tcp() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let sent_dir = tmp.path().join("sent_dir");
        let got_dir = tmp.path().join("got_dir");
        fs::create_dir_all(sent_dir.join("nested")).expect("mkdir");
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(sent_dir.join("big.bin"), &big).expect("write");
        fs::write(sent_dir.join("nested/note.txt"), b"hello ferry").expect("write");
        fs::write(sent_dir.join("empty.txt"), b"").expect("write");

        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let token = "123456";
        let dest_dir = got_dir.clone();
        let receiver = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            receive(&mut stream, token, &dest_dir).expect("receive")
        });

        let files = vec![
            outgoing(&sent_dir.join("big.bin"), "big.bin"),
            outgoing(&sent_dir.join("nested/note.txt"), "nested/note.txt"),
            outgoing(&sent_dir.join("empty.txt"), "empty.txt"),
        ];
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let sent = send(
            addr,
            token,
            &files,
            &mut |done, total| seen.push((done, total)),
            &cancel,
        )
        .expect("send");
        let got = receiver.join().expect("join");

        let total = 300_000u64 + 11;
        assert_eq!(sent, total);
        assert_eq!(seen.last(), Some(&(total, total)));
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].sha256, sha256_hex(&big));
        assert_eq!(fs::read(got_dir.join("big.bin")).expect("read"), big);
        assert_eq!(
            fs::read(got_dir.join("nested/note.txt")).expect("read"),
            b"hello ferry"
        );
        assert_eq!(fs::read(got_dir.join("empty.txt")).expect("read"), b"");
        assert!(!got_dir.join("big.bin.qwpart").exists());
    }

    #[test]
    fn wrong_token_is_refused() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("f.txt");
        fs::write(&src, b"secret").expect("write");
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let dest = tmp.path().join("dst");
        let receiver = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            receive(&mut stream, "123456", &dest)
        });
        let cancel = AtomicBool::new(false);
        let err = send(
            addr,
            "000000",
            &[outgoing(&src, "f.txt")],
            &mut |_, _| {},
            &cancel,
        )
        .expect_err("must be refused");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let err = receiver
            .join()
            .expect("join")
            .expect_err("receiver refuses");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(!tmp.path().join("dst/f.txt").exists());
    }

    #[test]
    fn receiver_refuses_a_path_that_escapes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let dest = tmp.path().join("dst");
        let receiver = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            receive(&mut stream, "t", &dest)
        });
        let mut stream = TcpStream::connect(addr).expect("connect");
        write_frame(
            &mut stream,
            &Frame::Hello {
                protocol: PROTOCOL_VERSION,
                device: "test".into(),
                token: "t".into(),
            },
        )
        .expect("hello");
        assert_eq!(read_frame(&mut stream).expect("accept"), Frame::Accept);
        write_frame(
            &mut stream,
            &Frame::Offer {
                files: vec![FileOffer {
                    relative: "../evil.txt".into(),
                    size: 1,
                }],
            },
        )
        .expect("offer");
        let err = receiver.join().expect("join").expect_err("refuse");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(!tmp.path().join("evil.txt").exists());
    }

    #[test]
    fn cancelled_send_stops_and_leaves_nothing_at_the_receiver() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let src = tmp.path().join("big.bin");
        fs::write(&src, vec![5u8; 200_000]).expect("write");
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let dest = tmp.path().join("dst");
        let dest_dir = dest.clone();
        let receiver = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            receive(&mut stream, "t", &dest_dir)
        });
        let cancel = AtomicBool::new(true);
        let err = send(
            addr,
            "t",
            &[outgoing(&src, "big.bin")],
            &mut |_, _| {},
            &cancel,
        )
        .expect_err("cancelled");
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        let _ = receiver.join();
        assert!(!dest.join("big.bin").exists());
        assert!(!dest.join("big.bin.qwpart").exists());
    }
}
