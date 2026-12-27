//! Pure rule choosing which window stands for the foreground window in dock click decisions.
//! Win32 `GetForegroundWindow` / `GetAncestor` / extended-style reads stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock rules")]

/// A window handle as the rule sees it (0 means null).
pub type WindowId = isize;

/// The window that stands for the one in front, from its root owner, its root and whether it asks for a button of its own.
pub fn choose_root(fg: WindowId, owner: WindowId, root: WindowId, own_button: bool) -> WindowId {
    let owner = if owner == 0 { fg } else { owner };
    let root = if root == 0 { fg } else { root };
    if owner == fg && root != fg {
        root
    } else if own_button && root == fg {
        fg
    } else {
        owner
    }
}

#[cfg(test)]
mod tests {
    use super::choose_root;

    #[test]
    fn the_window_in_front_is_its_root_owner_or_the_window_it_is_embedded_in() {
        assert_eq!(
            choose_root(1, 1, 1, false),
            1,
            "a plain window stands for itself"
        );
        assert_eq!(
            choose_root(2, 1, 2, false),
            1,
            "a dialog stands for the app that owns it"
        );
        assert_eq!(
            choose_root(2, 2, 1, false),
            1,
            "an embedded view stands for the window that hosts it"
        );
        assert_eq!(choose_root(0, 0, 0, false), 0, "nothing in front");
        assert_eq!(
            choose_root(2, 1, 2, true),
            2,
            "an owned window with a button of its own stands for itself (issue 5809)"
        );
    }
}
