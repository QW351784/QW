//! Follow a marked HyperSearch window from the foreground window (pure selection rule).
//! Window property marking and foreground queries stay in the Windows application layer.

#![forbid(unsafe_code)]
#![expect(missing_docs, reason = "ported upstream pure dock helpers")]

/// The search window: the one in `front`, or the one found before (`seen`) while it is still open.
pub fn pick(front: isize, seen: isize, open: impl Fn(isize) -> bool) -> isize {
    [front, seen].into_iter().find(|h| open(*h)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_followed_from_the_front_until_its_window_is_gone() {
        let open = |h: isize| h == 7;
        assert_eq!(pick(3, 0, open), 0, "another program is in front");
        assert_eq!(pick(7, 0, open), 7, "the search is in front");
        assert_eq!(pick(3, 7, open), 7, "its preview is in front of it");
        assert_eq!(pick(3, 7, |_| false), 0, "the search was closed");
        assert_eq!(pick(0, 0, |_| false), 0, "no window in front at all");
    }
}
