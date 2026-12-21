//! Small shared helpers for the linenoise grammar.
//!
//! Variable, slot, signal, parameter, and block names are case-sensitive
//! **dotted identifiers**: one or more `[A-Za-z0-9_]+` segments joined by single
//! `.` characters (`o2.wave`, `sync.pitch`, `synth.lead`). Leading, trailing,
//! and doubled dots are rejected. Sequence characters and slot values use the
//! base-36 alphabet `0-9` followed by `a-z`; uppercase letters remain reserved
//! for slot values but are allowed in names.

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

/// A variable, slot, signal, parameter, or block name: a non-empty,
/// case-sensitive dotted identifier. Every `.`-separated segment must be
/// non-empty, so `a.b` is valid while `.a`, `a.`, and `a..b` are not. There is
/// no length limit.
pub fn is_identifier(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_identifier_segment)
}

/// True for a single non-empty identifier segment over `[A-Za-z0-9_]+`.
fn is_identifier_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// True for one byte of an identifier segment. Used by the incremental lexers.
pub fn is_identifier_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Consume a dotted identifier beginning at `start`.
///
/// Scans `segment ('.' segment)*`, where a `.` continues the identifier only
/// when it is immediately followed by an identifier byte. Returns the index one
/// past the last consumed byte, or `None` when `start` does not begin a
/// non-empty segment. Any `.` not followed by `[A-Za-z0-9_]` is left for the
/// caller, so `sync.pitch+1` scans `sync.pitch` and stops at `+`.
pub fn scan_identifier(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    while bytes.get(pos).is_some_and(|b| is_identifier_byte(*b)) {
        pos += 1;
    }
    if pos == start {
        return None;
    }
    loop {
        let dot = bytes.get(pos) == Some(&b'.');
        let continues = dot && bytes.get(pos + 1).is_some_and(|b| is_identifier_byte(*b));
        if !continues {
            break;
        }
        pos += 1;
        while bytes.get(pos).is_some_and(|b| is_identifier_byte(*b)) {
            pos += 1;
        }
    }
    Some(pos)
}

/// Wrap a finite value into `[0.0, 1.0)`, equivalent to `x.rem_euclid(1.0)`
/// without calling `libm::fmod` (and avoiding `libm::floor` on the common
/// `[-1.0, 2.0)` range).
#[inline(always)]
pub fn wrap_unit(x: f64) -> f64 {
    if (0.0..1.0).contains(&x) {
        x
    } else if (1.0..2.0).contains(&x) {
        x - 1.0
    } else if (-1.0..0.0).contains(&x) {
        let r = x + 1.0;
        if r >= 1.0 {
            0.0
        } else {
            r
        }
    } else {
        let r = x - x.floor();
        if r >= 1.0 {
            0.0
        } else {
            r
        }
    }
}

/// One step of SplitMix64 over a 64-bit state, returning a well-mixed value.
pub fn splitmix64(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Map 64 bits to a uniform value in `[0.0, 1.0)` using the top 53 bits.
fn unit_from_u64(value: u64) -> f64 {
    (value >> 11) as f64 / (1u64 << 53) as f64
}

/// Deterministic bipolar value in `[-1.0, 1.0)` derived from `(seed, index)`.
///
/// Used by `rand.step` LFO shapes and oscillator noise so that evaluation at
/// any time is stateless and O(1).
pub fn hash_unit_bipolar(seed: i64, index: i64) -> f64 {
    let mixed = splitmix64((seed as u64) ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    unit_from_u64(mixed) * 2.0 - 1.0
}

/// Deterministic unipolar value in `[0.0, 1.0)` from a 4-tuple
/// `(seed, voice_index, unison_index, node_index)`, used to seed oscillator
/// noise and `phase=free` deterministically.
pub fn hash_unit(seed: i64, voice_index: u64, unison_index: u64, node_index: u64) -> f64 {
    unit_from_u64(seed64(seed, voice_index, unison_index, node_index))
}

/// Deterministic 64-bit PRNG state from a 4-tuple
/// `(seed, voice_index, unison_index, node_index)`.
pub fn seed64(seed: i64, voice_index: u64, unison_index: u64, node_index: u64) -> u64 {
    let mut state = seed as u64;
    for part in [voice_index, unison_index, node_index] {
        state = splitmix64(state ^ part.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    }
    splitmix64(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_dotted_and_case_sensitive() {
        assert!(is_identifier("0"));
        assert!(is_identifier("abc"));
        assert!(is_identifier("AbC_9"));
        assert!(is_identifier("a_much_longer_name_than_four"));
        assert!(is_identifier("_"));
        assert!(is_identifier("a.b"));
        assert!(is_identifier("o2.wave"));
        assert!(is_identifier("a.b.c_9.D"));
        assert!(!is_identifier(""));
        assert!(!is_identifier("a-b"));
        assert!(!is_identifier("a b"));
        assert!(!is_identifier(".a"));
        assert!(!is_identifier("a."));
        assert!(!is_identifier("a..b"));
        assert!(!is_identifier("."));
        assert!(!is_identifier("$a"));
        assert!(!is_identifier("&a"));
    }

    #[test]
    fn scan_identifier_stops_at_operators_and_stray_dots() {
        fn scan(s: &str) -> Option<&str> {
            scan_identifier(s.as_bytes(), 0).map(|end| &s[..end])
        }
        assert_eq!(scan("a.b+1"), Some("a.b"));
        assert_eq!(scan("o2.wave=1"), Some("o2.wave"));
        assert_eq!(scan("pitch-12"), Some("pitch"));
        assert_eq!(scan("a..b"), Some("a"));
        assert_eq!(scan("a."), Some("a"));
        assert_eq!(scan("a.b.c"), Some("a.b.c"));
        assert_eq!(scan(".a"), None);
        assert_eq!(scan(""), None);
        // A dot followed by a non-identifier byte stops the scan.
        assert_eq!(scan("a.b.1"), Some("a.b.1"));
        assert_eq!(scan("a.$"), Some("a"));
    }

    #[test]
    fn hashes_are_deterministic_and_bounded() {
        assert_eq!(hash_unit_bipolar(1, 2), hash_unit_bipolar(1, 2));
        assert_ne!(hash_unit_bipolar(1, 2), hash_unit_bipolar(1, 3));
        for index in -3..40 {
            let value = hash_unit_bipolar(7, index);
            assert!((-1.0..1.0).contains(&value), "{value}");
        }
        for index in 0..8 {
            let value = hash_unit(7, 1, 2, index);
            assert!((0.0..1.0).contains(&value), "{value}");
        }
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

    #[test]
    fn wrap_unit_maps_into_unit_interval() {
        assert_eq!(wrap_unit(0.0), 0.0);
        assert_eq!(wrap_unit(1.0), 0.0);
        assert_eq!(wrap_unit(-1.0), 0.0);
        assert_eq!(wrap_unit(-1e-17), 0.0);
        assert!((wrap_unit(0.25) - 0.25).abs() < 1e-12);
        assert!((wrap_unit(-0.25) - 0.75).abs() < 1e-12);
        assert!((wrap_unit(3.75) - 0.75).abs() < 1e-12);
    }
}
