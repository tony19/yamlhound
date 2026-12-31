//! Searches for bytes. With the feature `memchr`, those that fit use that crate, which
//! has vector code for them. docs/notes/performance.md compares the two.

/// The place of the first byte from `at` on that is `wanted`, or the length.
///
/// Tests 16 bytes at once, in a way that the compiler can turn into vector code. For
/// that, `wanted` must not branch: it needs `|` and `&` instead of `||` and `&&`.
#[inline(always)]
pub fn find_byte(text: &[u8], mut at: usize, wanted: impl Fn(u8) -> bool) -> usize {
    let (groups, _) = text[at..].as_chunks::<16>();
    for group in groups {
        if group.iter().fold(false, |found, &b| found | wanted(b)) {
            break;
        }
        at += group.len();
    }
    let rest = &text[at..];
    at + rest.iter().position(|&b| wanted(b)).unwrap_or(rest.len())
}

pub use with_or_without_memchr::*;

#[cfg(not(feature = "memchr"))]
mod with_or_without_memchr {
    use super::find_byte;

    /// The place of the first `a` from `at` on, or the length.
    #[inline(always)]
    pub fn find_one(text: &[u8], at: usize, a: u8) -> usize {
        find_byte(text, at, |b| b == a)
    }

    #[inline(always)]
    pub fn find_either(text: &[u8], at: usize, [a1, a2]: [u8; 2]) -> usize {
        find_byte(text, at, |b| (b == a1) | (b == a2))
    }

    #[inline(always)]
    pub fn find_any(text: &[u8], at: usize, [a1, a2, a3]: [u8; 3]) -> usize {
        find_byte(text, at, |b| (b == a1) | (b == a2) | (b == a3))
    }

    /// Like `find_one`, for places where the byte is usually near.
    #[inline(always)]
    pub fn position(text: &[u8], a: u8) -> Option<usize> {
        text.iter().position(|&b| b == a)
    }

    #[inline(always)]
    pub fn last_position(text: &[u8], a: u8) -> Option<usize> {
        text.iter().rposition(|&b| b == a)
    }

    #[inline(always)]
    pub fn contains(text: &[u8], a: u8) -> bool {
        text.contains(&a)
    }

    pub fn find(text: &[u8], wanted: &[u8]) -> Option<usize> {
        text.windows(wanted.len()).position(|w| w == wanted)
    }
}

#[cfg(feature = "memchr")]
mod with_or_without_memchr {
    pub use memchr::memmem::find;

    #[inline(always)]
    pub fn find_one(text: &[u8], at: usize, a: u8) -> usize {
        memchr::memchr(a, &text[at..]).map_or(text.len(), |i| at + i)
    }

    #[inline(always)]
    pub fn find_either(text: &[u8], at: usize, [a1, a2]: [u8; 2]) -> usize {
        memchr::memchr2(a1, a2, &text[at..]).map_or(text.len(), |i| at + i)
    }

    #[inline(always)]
    pub fn find_any(text: &[u8], at: usize, [a1, a2, a3]: [u8; 3]) -> usize {
        memchr::memchr3(a1, a2, a3, &text[at..]).map_or(text.len(), |i| at + i)
    }

    #[inline(always)]
    pub fn position(text: &[u8], a: u8) -> Option<usize> {
        memchr::memchr(a, text)
    }

    #[inline(always)]
    pub fn last_position(text: &[u8], a: u8) -> Option<usize> {
        memchr::memrchr(a, text)
    }

    #[inline(always)]
    pub fn contains(text: &[u8], a: u8) -> bool {
        memchr::memchr(a, text).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places() {
        for before in [0, 1, 7, 15, 16, 17, 40] {
            let mut text = vec![b'-'; before];
            text.extend(b"a--b--a");
            assert_eq!(find_one(&text, 0, b'a'), before);
            assert_eq!(find_one(&text, before + 1, b'a'), before + 6);
            assert_eq!(find_one(&text, before + 1, b'c'), text.len());
            assert_eq!(find_one(&text, text.len(), b'a'), text.len());
            assert_eq!(find_either(&text, before + 1, *b"ab"), before + 3);
            assert_eq!(find_any(&text, before + 4, *b"cba"), before + 6);
            assert_eq!(position(&text, b'b'), Some(before + 3));
            assert_eq!(last_position(&text, b'a'), Some(before + 6));
            assert_eq!(last_position(&text, b'c'), None);
            assert!(contains(&text, b'b') && !contains(&text, b'c'));
            assert_eq!(find(&text, b"b-"), Some(before + 3));
            assert_eq!(find(&text, b"bb"), None);
        }
    }
}
