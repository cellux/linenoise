//! Small shared helpers for the linenoise grammar.
//!
//! Slot names, sequence characters and command prefixes use the base-36
//! alphabet `0-9` followed by `a-z`. Uppercase letters are reserved for future
//! features and are rejected for now.

/// True for characters allowed in a base-36 name or sequence value.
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

/// A slot name is one to four base-36 characters.
pub fn is_slot_name(s: &str) -> bool {
    let mut len = 0;
    for c in s.chars() {
        if !is_base36(c) {
            return false;
        }
        len += 1;
        if len > 4 {
            return false;
        }
    }
    len >= 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_names() {
        assert!(is_slot_name("0"));
        assert!(is_slot_name("abc"));
        assert!(is_slot_name("abc9"));
        assert!(!is_slot_name(""));
        assert!(!is_slot_name("abcde"));
        assert!(!is_slot_name("a-b"));
        assert!(!is_slot_name("a b"));
        // Uppercase is reserved and rejected.
        assert!(!is_slot_name("AbC9"));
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
