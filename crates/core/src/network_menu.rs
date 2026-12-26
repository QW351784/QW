//! The Network entry's pure helpers: which network locations are FTP/FTPS/SFTP addresses the
//! app's own client can open, and the list of FTP connections shown in the menu (network
//! locations first, then FTP folders pinned in the sidebar, each once, never showing a password).
//!
//! Ported from RustyFiles `rf-app/src/network_menu.rs` (MIT). The menu UI, shell folder lookup and
//! FTP client stay in the app.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// `target` as an address the app's own FTP client opens (`ftp://host/dir`), when it is one: a
/// network location made with Windows' "Add a network location" wizard keeps the site as `ftp://…`
/// (the shell may hand it back with backslashes). SFTP and FTPS count too.
#[must_use]
pub fn ftp_address(target: &Path) -> Option<PathBuf> {
    let s = target.to_string_lossy().replace('\\', "/");
    let (scheme, rest) = s.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "ftp" | "ftps" | "sftp") {
        return None;
    }
    let rest = rest.trim_start_matches('/');
    (!rest.is_empty()).then(|| PathBuf::from(format!("{scheme}://{rest}")))
}

/// Hides the password part of `scheme://user:password@host/...`, keeping the user name. Text
/// without user info is returned unchanged.
#[must_use]
pub fn redact_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let Some((userinfo, host)) = rest.split_once('@') else {
        return url.to_string();
    };
    let user = userinfo.split_once(':').map_or(userinfo, |(u, _)| u);
    if user.is_empty() {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{user}@{host}")
    }
}

/// The FTP connections the user has: the network locations that point at an FTP site, then the
/// FTP folders pinned in the sidebar, each once. Returns `(name to show, address to open)`; the
/// shown name never carries a password.
#[must_use]
pub fn ftp_connections(
    shortcuts: &[(String, PathBuf)],
    pins: &[PathBuf],
) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut add = |name: String, url: PathBuf| {
        let key = url.to_string_lossy().to_ascii_lowercase();
        if !out
            .iter()
            .any(|(_, u)| u.to_string_lossy().to_ascii_lowercase() == key)
        {
            out.push((name, url));
        }
    };
    for (name, target) in shortcuts {
        if let Some(url) = ftp_address(target) {
            add(name.clone(), url);
        }
    }
    for pin in pins {
        if let Some(url) = ftp_address(pin) {
            let shown = redact_credentials(&url.to_string_lossy());
            add(shown, url);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ftp_location_is_told_from_a_folder() {
        assert_eq!(
            ftp_address(Path::new("ftp://host/pub")),
            Some(PathBuf::from("ftp://host/pub"))
        );
        assert_eq!(
            ftp_address(Path::new(r"ftp:\\host\pub")),
            Some(PathBuf::from("ftp://host/pub"))
        );
        assert_eq!(
            ftp_address(Path::new("FTPS://host")),
            Some(PathBuf::from("ftps://host"))
        );
        assert_eq!(
            ftp_address(Path::new("sftp://u@host:22/home")),
            Some(PathBuf::from("sftp://u@host:22/home"))
        );
        assert_eq!(ftp_address(Path::new(r"\\server\share")), None);
        assert_eq!(ftp_address(Path::new(r"C:\ftp")), None);
        assert_eq!(ftp_address(Path::new("https://host/x")), None);
        assert_eq!(ftp_address(Path::new("ftp://")), None);
    }

    #[test]
    fn a_password_in_a_connection_is_hidden_from_its_shown_name() {
        assert_eq!(
            redact_credentials("ftp://me:secret@b.example/x"),
            "ftp://me@b.example/x"
        );
        assert_eq!(
            redact_credentials("sftp://me@b.example/x"),
            "sftp://me@b.example/x"
        );
        assert_eq!(
            redact_credentials("ftp://:secret@b.example/x"),
            "ftp://b.example/x"
        );
        assert_eq!(redact_credentials("ftp://b.example/x"), "ftp://b.example/x");
        assert_eq!(redact_credentials("not a url"), "not a url");
    }

    #[test]
    fn connections_are_listed_once_and_without_a_password() {
        let shortcuts = vec![
            ("Site".to_string(), PathBuf::from("ftp://a.example/pub")),
            ("Share".to_string(), PathBuf::from(r"\\nas\share")),
        ];
        let pins = vec![
            PathBuf::from("ftp://a.example/PUB"),
            PathBuf::from("ftp://me:secret@b.example/x"),
            PathBuf::from(r"C:\Users"),
        ];
        let got = ftp_connections(&shortcuts, &pins);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].0, "Site");
        assert_eq!(got[1].0, "ftp://me@b.example/x");
        assert_eq!(
            got[1].1,
            PathBuf::from("ftp://me:secret@b.example/x"),
            "the address keeps what opens it"
        );
        assert!(ftp_connections(&[], &[]).is_empty());
    }
}
