//! Small shared helpers for the linenoise grammar.
//!
//! Variable and slot names are case-sensitive identifiers over
//! `[A-Za-z0-9_]+`. Sequence characters and slot values use the base-36
//! alphabet `0-9` followed by `a-z`; uppercase letters remain reserved for slot
//! values but are allowed in names.

/// True for characters allowed in a base-36 sequence value.
pub fn is_base36(c: char) -> bool {
    c.is_ascii_digit() || c.is_ascii_lowercase()
}

/// Numeric digit value of a base-36 character (`0-9` -> 0-9, `a-z` -> 10-35).
pub fn base36_value(c: char) -> Option<u32> {
    if c.is_ascii_digit() {
        Some(c as u32 - '0' as u32)
    } else if c.is_ascii_lowercase() {
        Some(10 + c as u32 - 'a' as u32)
    } else {
        None
    }
}

/// The largest integer exactly representable in `f64` (`2^53 - 1`).
pub const MAX_EXACT_INT: f64 = 9_007_199_254_740_991.0;

/// Convert a finite, integer-valued `f64` to `i64` if it lies within the
/// exactly representable integer range `[-(2^53-1), 2^53-1]`.
pub fn exact_int(value: f64) -> Option<i64> {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_EXACT_INT {
        Some(value as i64)
    } else {
        None
    }
}

/// A variable or slot name: a non-empty, case-sensitive identifier over
/// `[A-Za-z0-9_]+`. There is no length limit.
pub fn is_identifier(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// True for one byte of an identifier. Used by the incremental lexers.
pub fn is_identifier_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_unrestricted_and_case_sensitive() {
        assert!(is_identifier("0"));
        assert!(is_identifier("abc"));
        assert!(is_identifier("AbC_9"));
        assert!(is_identifier("a_much_longer_name_than_four"));
        assert!(is_identifier("_"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("a-b"));
        assert!(!is_identifier("a b"));
        assert!(!is_identifier("a.b"));
        assert!(!is_identifier("$a"));
        assert!(!is_identifier("&a"));
    }

    #[test]
    fn digits() {
        assert_eq!(base36_value('0'), Some(0));
        assert_eq!(base36_value('9'), Some(9));
        assert_eq!(base36_value('a'), Some(10));
        assert_eq!(base36_value('z'), Some(35));
        assert_eq!(base36_value('.'), None);
        assert_eq!(base36_value('|'), None);
        assert_eq!(base36_value('A'), None);
        assert_eq!(base36_value('Z'), None);
    }

    #[test]
    fn exact_integers() {
        assert_eq!(exact_int(0.0), Some(0));
        assert_eq!(exact_int(-7.0), Some(-7));
        assert_eq!(exact_int(MAX_EXACT_INT), Some(9_007_199_254_740_991));
        assert_eq!(exact_int(-MAX_EXACT_INT), Some(-9_007_199_254_740_991));
        assert_eq!(exact_int(1.5), None);
        assert_eq!(exact_int(f64::NAN), None);
        assert_eq!(exact_int(f64::INFINITY), None);
        assert_eq!(exact_int(MAX_EXACT_INT + 1.0), None);
    }
}
