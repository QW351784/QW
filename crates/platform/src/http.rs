//! What an HTTPS GET of the system's HTTP stack fails with (Windows: WinHTTP,
//! `windows/http.rs`).

/// Why an HTTPS GET failed. Display is the text shown in Settings > About.
#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    /// The URL is not `https://`.
    #[error("only https is supported: {url}")]
    NotHttps {
        /// The rejected URL.
        url: String,
    },
    /// The URL has no usable host or port.
    #[error("not a valid URL: {url}")]
    BadUrl {
        /// The rejected URL.
        url: String,
    },
    /// The system's HTTP stack failed (no network, TLS, proxy, timeout, ...): its text.
    #[error("{0}")]
    System(String),
    /// The server answered with a status other than 200.
    #[error("HTTP {0}")]
    Status(u32),
    /// The body could not be written to the destination.
    #[error("{0}")]
    Write(#[source] std::io::Error),
    /// The body is not UTF-8 text.
    #[error("{0}")]
    NotText(#[from] std::string::FromUtf8Error),
    /// The caller stopped the download.
    #[error("stopped")]
    Stopped,
}

/// A WinHTTP call failed (no network, TLS, proxy, timeout, ...): its text, which the system
/// message table doesn't have for WinHTTP's own codes.
#[cfg(windows)]
impl From<windows::core::Error> for HttpError {
    fn from(error: windows::core::Error) -> Self {
        Self::System(arke_remote::http::error_text(&error))
    }
}

use std::io::Write;

/// Where a response goes: told the status and length first, then given the body chunk by chunk.
pub(crate) trait Body {
    /// The status and `Content-Length` are in; an error stops before the body is read.
    fn start(&mut self, status: u32, length: Option<u64>) -> Result<(), HttpError>;
    /// The next part of the body.
    fn write(&mut self, chunk: &[u8]) -> Result<(), HttpError>;
}

/// GETs `url` into `out`, shared by the platform HTTP stacks. `fetch` performs the platform
/// request and feeds the body sink.
pub(crate) fn get_via_with(
    fetch: fn(&str, &str, &[&str], &mut dyn Body, Option<&str>) -> Result<(), HttpError>,
    agent: &str,
    url: &str,
    headers: &[&str],
    out: &mut dyn Write,
    progress: &mut dyn FnMut(u64, Option<u64>),
    proxy: Option<&str>,
) -> Result<(), HttpError> {
    struct Plain<'a> {
        out: &'a mut dyn Write,
        progress: &'a mut dyn FnMut(u64, Option<u64>),
        done: u64,
        total: Option<u64>,
    }
    impl Body for Plain<'_> {
        fn start(&mut self, status: u32, length: Option<u64>) -> Result<(), HttpError> {
            if status != 200 {
                return Err(HttpError::Status(status));
            }
            self.total = length;
            Ok(())
        }
        fn write(&mut self, chunk: &[u8]) -> Result<(), HttpError> {
            self.out.write_all(chunk).map_err(HttpError::Write)?;
            self.done += chunk.len() as u64;
            (self.progress)(self.done, self.total);
            Ok(())
        }
    }
    fetch(
        agent,
        url,
        headers,
        &mut Plain {
            out,
            progress,
            done: 0,
            total: None,
        },
        proxy,
    )
}

/// Continues a download after what `file` already holds (206 appends, 200 starts over, 416
/// means complete). Shared by both platform stacks.
pub(crate) fn get_resumed_via_with(
    fetch: fn(&str, &str, &[&str], &mut dyn Body, Option<&str>) -> Result<(), HttpError>,
    agent: &str,
    url: &str,
    file: &mut std::fs::File,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    proxy: Option<&str>,
) -> Result<(), HttpError> {
    struct Resumed<'a> {
        file: &'a mut std::fs::File,
        progress: &'a mut dyn FnMut(u64, Option<u64>) -> bool,
        done: u64,
        total: Option<u64>,
        /// The server had nothing more to send (416): its error text isn't part of the file.
        complete: bool,
    }
    impl Body for Resumed<'_> {
        fn start(&mut self, status: u32, length: Option<u64>) -> Result<(), HttpError> {
            use std::io::{Seek, SeekFrom};
            match status {
                206 => {
                    self.total = length.map(|rest| rest + self.done);
                    self.file.seek(SeekFrom::End(0)).map_err(HttpError::Write)?;
                }
                200 => {
                    self.done = 0;
                    self.total = length;
                    self.file.set_len(0).map_err(HttpError::Write)?;
                    self.file
                        .seek(SeekFrom::Start(0))
                        .map_err(HttpError::Write)?;
                }
                416 if self.done > 0 => {
                    self.total = Some(self.done);
                    self.complete = true;
                }
                status => return Err(HttpError::Status(status)),
            }
            Ok(())
        }
        fn write(&mut self, chunk: &[u8]) -> Result<(), HttpError> {
            if self.complete {
                return Ok(());
            }
            self.file.write_all(chunk).map_err(HttpError::Write)?;
            self.done += chunk.len() as u64;
            if (self.progress)(self.done, self.total) {
                Ok(())
            } else {
                Err(HttpError::Stopped)
            }
        }
    }
    let have = file.metadata().map_err(HttpError::Write)?.len();
    let range = format!("Range: bytes={have}-");
    let headers: &[&str] = if have > 0 { &[&range] } else { &[] };
    fetch(
        agent,
        url,
        headers,
        &mut Resumed {
            file,
            progress,
            done: have,
            total: None,
            complete: false,
        },
        proxy,
    )
}

/// GETs `url` and returns its body as UTF-8 text using the platform `fetch`.
pub(crate) fn get_text_with(
    fetch: fn(&str, &str, &[&str], &mut dyn Body, Option<&str>) -> Result<(), HttpError>,
    agent: &str,
    url: &str,
    headers: &[&str],
    proxy: Option<&str>,
) -> Result<String, HttpError> {
    let mut body = Vec::new();
    get_via_with(fetch, agent, url, headers, &mut body, &mut |_, _| {}, proxy)?;
    Ok(String::from_utf8(body)?)
}
