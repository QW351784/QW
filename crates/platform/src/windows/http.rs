//! Minimal HTTPS GET over WinHTTP, used for update checks and downloads.
//!
//! WinHTTP instead of a bundled TLS stack: it follows Windows' certificate store and proxy
//! settings (including auto-proxy) and keeps the binary small. WinHTTP follows redirects
//! itself (GitHub downloads redirect to another domain). Call from a background thread.

use arke_remote::http::{Session, Url, split_url};

use crate::http::HttpError;

/// `url` taken apart; only `https://` is accepted.
fn https_url(url: &str) -> Result<Url<'_>, HttpError> {
    match split_url(url) {
        Some(parts) if parts.secure => Ok(parts),
        Some(_) => Err(HttpError::NotHttps {
            url: url.to_owned(),
        }),
        None if url.starts_with("http://") => Err(HttpError::NotHttps {
            url: url.to_owned(),
        }),
        None => Err(HttpError::BadUrl {
            url: url.to_owned(),
        }),
    }
}

/// GETs `url` into `file`, continuing after what the file already holds (a download stopped
/// earlier): asks for the rest and appends it when the server sends only that (206), starts the
/// file over when it sends everything (200). `progress(done, total)` counts the whole file and
/// returns `false` to stop ([`HttpError::Stopped`]).
/// Through the HTTP proxy `proxy` (`host:port`) when given; `agent` is the User-Agent.
pub fn get_resumed_via(
    agent: &str,
    url: &str,
    file: &mut std::fs::File,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    proxy: Option<&str>,
) -> Result<(), HttpError> {
    crate::http::get_resumed_via_with(fetch, agent, url, file, progress, proxy)
}

/// GETs `url` into `body`, through the HTTP proxy `proxy` (`host:port`) when given, else the way
/// Windows is set up to connect (its proxy settings included). `agent` is the User-Agent.
fn fetch(
    agent: &str,
    url: &str,
    headers: &[&str],
    body: &mut dyn crate::http::Body,
    proxy: Option<&str>,
) -> Result<(), HttpError> {
    let parts = https_url(url)?;
    // A stripped Windows can lack winhttp.dll; a delayed load of it would end the process.
    if !crate::windows::dll::system_dll("winhttp.dll") {
        return Err(windows::core::Error::from(
            windows::Win32::Foundation::ERROR_MOD_NOT_FOUND.to_hresult(),
        )
        .into());
    }
    // Resolve 10 s, connect 15 s, send and receive 30 s each.
    let session = Session::open(agent, proxy, 15_000)?;
    let exchange = session.exchange(&parts, "GET")?;
    for header in headers {
        exchange.add_header(header)?;
    }
    exchange.send_empty()?;
    exchange.receive()?;
    let status = exchange.status()?;
    body.start(status, exchange.content_length())?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let read = exchange.read(&mut buf)?;
        if read == 0 {
            break;
        }
        body.write(&buf[..read])?;
    }
    Ok(())
}

/// GETs `url` and returns the body as text; `agent` is the User-Agent.
pub fn get_text(agent: &str, url: &str, headers: &[&str]) -> Result<String, HttpError> {
    get_text_via(agent, url, headers, None)
}

/// [`get_text`] through the HTTP proxy `proxy` (`host:port`) when given.
pub fn get_text_via(
    agent: &str,
    url: &str,
    headers: &[&str],
    proxy: Option<&str>,
) -> Result<String, HttpError> {
    crate::http::get_text_with(fetch, agent, url, headers, proxy)
}

#[cfg(test)]
mod tests {
    use super::{HttpError, https_url};

    /// Only `https://` URLs are fetched, and the ones that can't be taken apart are refused.
    #[test]
    fn only_https_urls_are_fetched() {
        assert!(https_url("https://api.github.com/repos/a/b/releases?per_page=30").is_ok());
        assert!(https_url("https://[::1]:8443/x").is_ok());
        assert!(matches!(
            https_url("http://example.com/x"),
            Err(HttpError::NotHttps { .. })
        ));
        assert!(matches!(
            https_url("https://example.com:port/x"),
            Err(HttpError::BadUrl { .. })
        ));
    }

    /// Without `winhttp.dll` a request fails with an error, before anything calls into the DLL.
    #[test]
    fn a_missing_winhttp_is_an_error() {
        crate::windows::dll::assert_not_loaded(&["winhttp.dll"], "before the test");
        let _missing = crate::windows::dll::pretend_missing(&["winhttp.dll"]);
        let error = super::get_text("Arke/test", "https://example.invalid/", &[]).unwrap_err();
        assert!(matches!(error, super::HttpError::System(_)), "{error}");
        assert!(!error.to_string().is_empty());
        crate::windows::dll::assert_not_loaded(&["winhttp.dll"], "after the gated call");
    }

    /// #343: a WinHTTP failure (here "name not resolved") says what went wrong instead of
    /// nothing; the system message table doesn't have WinHTTP's codes.
    #[test]
    fn a_winhttp_error_has_text() {
        let error =
            windows::core::Error::from(windows::core::HRESULT(0x8007_2EE7_u32.cast_signed()));
        // A real failure comes after a WinHTTP call, so winhttp.dll is loaded; same here. The
        // result is ignored: whether the platform is supported doesn't matter here.
        // SAFETY: takes no arguments.
        let _ = unsafe { windows::Win32::Networking::WinHttp::WinHttpCheckPlatform() };
        let text = super::HttpError::from(error).to_string();
        assert!(text.contains("12007"), "{text}");
        assert!(text.len() > "(12007)".len(), "{text}");
    }
}

/// Live GitHub request. Needs network, so ignored by default:
/// `cargo test -p arke-app -- --ignored reaches_github`.
#[cfg(test)]
mod network_tests {
    #[test]
    #[ignore = "needs network"]
    fn reaches_github() {
        let text = super::get_text(
            "Arke/test",
            "https://api.github.com/repos/rust-lang/rust/releases?per_page=2",
            &["Accept: application/vnd.github+json"],
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let list: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        assert!(list.as_array().is_some_and(|a| !a.is_empty()), "{text}");
    }
}
