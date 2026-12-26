//! Input-box context menu rules: whether each text command is offered for a box depends on
//! whether it can be edited, whether it is masked, and whether it has a selection.
//!
//! Ported from RustyFiles `rf-app/src/text_menu.rs` (MIT). The GPUI menu, focus return and action
//! dispatch stay in the app.

#![forbid(unsafe_code)]

/// Which text commands a box offers in its context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// Cut: editable and there is an unmasked selection.
    pub cut: bool,
    /// Copy: there is an unmasked selection, even in a read-only box.
    pub copy: bool,
    /// Paste: the box is editable.
    pub paste: bool,
}

/// What the menu offers for a box: whether it can be changed, whether it is masked, and whether
/// it has a selection that may be copied.
#[must_use]
pub fn offers(editable: bool, masked: bool, selected: bool) -> Offer {
    let copy = selected && !masked;
    Offer {
        cut: copy && editable,
        copy,
        paste: editable,
    }
}

#[cfg(test)]
mod tests {
    use super::offers;

    #[test]
    fn a_selection_is_cut_and_copied_where_the_box_allows_it() {
        assert_eq!(
            offers(true, false, true),
            super::Offer {
                cut: true,
                copy: true,
                paste: true
            }
        );
        let none = offers(true, false, false);
        assert!(
            !none.cut && !none.copy && none.paste,
            "nothing selected: paste only"
        );
        let read_only = offers(false, false, true);
        assert!(
            !read_only.cut && read_only.copy && !read_only.paste,
            "read-only: copy only"
        );
        let masked = offers(true, true, true);
        assert!(
            !masked.cut && !masked.copy && masked.paste,
            "password is never copied out"
        );
    }
}
