//! The runtime's exhaustive builtin variable registry.
//!
//! Every name the language knows ahead of time is described here: its declared
//! type, its scope policy, and the source text of its default value. Unknown
//! names are ordinary string-valued helpers. Scope policy is enforced when a
//! binding is created; type and domain checks are deferred until the value is
//! consumed.
//!
//! Builtin values are always stored as unevaluated source text, exactly like
//! user-defined variables. The typed evaluation layer expands a binding's text
//! and parses or coerces it at the point of use, so `bpm=$tempo` observes the
//! current value of `tempo` when the command that needs `bpm` is prepared.

use crate::error::{Error, Result};

/// The declared type of a builtin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    /// A real number (may be fractional).
    Number,
    /// An integer within the exactly representable `f64` range.
    Integer,
    /// A duration written with a `b` (beats) or `s` (seconds) suffix.
    Duration,
    /// A scale name, alias, or compact custom offset string.
    Scale,
    /// A complete absolute pitch base (note name or MIDI number).
    Pitch,
    /// An arbitrary whitespace-free string.
    String,
}

/// Where a name may be bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopePolicy {
    /// Only in a global assignment.
    GlobalOnly,
    /// Only in a command's local scope.
    LocalOnly,
    /// Either globally or in a command.
    GlobalOrLocal,
}

/// One builtin's metadata.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    pub name: &'static str,
    pub ty: ValueType,
    pub policy: ScopePolicy,
    /// Whether a time-varying signal may drive this parameter.
    pub modulatable: bool,
    /// The default source text, or `None` when the name is unbound until set.
    pub default: Option<&'static str>,
}

/// The initial exhaustive builtin registry.
pub const BUILTINS: &[Builtin] = &[
    Builtin {
        name: "bpm",
        ty: ValueType::Number,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: false,
        default: Some("120"),
    },
    Builtin {
        name: "step",
        ty: ValueType::Duration,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: false,
        default: Some("1b"),
    },
    Builtin {
        name: "sr",
        ty: ValueType::Integer,
        policy: ScopePolicy::GlobalOnly,
        modulatable: false,
        default: Some("48000"),
    },
    Builtin {
        name: "ch",
        ty: ValueType::Integer,
        policy: ScopePolicy::GlobalOnly,
        modulatable: false,
        default: Some("2"),
    },
    Builtin {
        name: "bits",
        ty: ValueType::Integer,
        policy: ScopePolicy::GlobalOnly,
        modulatable: false,
        default: Some("16"),
    },
    Builtin {
        name: "scale",
        ty: ValueType::Scale,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: false,
        default: Some("major"),
    },
    Builtin {
        name: "root",
        ty: ValueType::Pitch,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: false,
        default: Some("C4"),
    },
    Builtin {
        name: "mode",
        ty: ValueType::Integer,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: false,
        default: Some("0"),
    },
    Builtin {
        name: "pitch",
        ty: ValueType::Pitch,
        policy: ScopePolicy::LocalOnly,
        modulatable: true,
        default: None,
    },
    Builtin {
        name: "degree",
        ty: ValueType::Number,
        policy: ScopePolicy::LocalOnly,
        modulatable: true,
        default: None,
    },
    Builtin {
        name: "transpose",
        ty: ValueType::Number,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: true,
        default: Some("0"),
    },
    Builtin {
        name: "amp",
        ty: ValueType::Number,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: true,
        default: Some("1"),
    },
    Builtin {
        name: "dur",
        ty: ValueType::Duration,
        policy: ScopePolicy::GlobalOrLocal,
        modulatable: false,
        // `dur` defaults dynamically to the effective per-note `step`.
        default: None,
    },
    Builtin {
        name: "tie",
        ty: ValueType::Number,
        policy: ScopePolicy::LocalOnly,
        modulatable: false,
        default: None,
    },
];

/// Look up a builtin by its exact, case-sensitive name.
pub fn get(name: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|builtin| builtin.name == name)
}

/// The default source text for `name`, if it has one.
pub fn default_source(name: &str) -> Option<&'static str> {
    get(name).and_then(|builtin| builtin.default)
}

/// Whether a time-varying signal may drive `name`.
pub fn is_modulatable(name: &str) -> bool {
    get(name).is_some_and(|builtin| builtin.modulatable)
}

/// Reject a global binding of a local-only builtin.
pub fn check_global_binding(name: &str, line: usize) -> Result<()> {
    if let Some(builtin) = get(name) {
        if builtin.policy == ScopePolicy::LocalOnly {
            return Err(Error::at(
                line,
                format!("'{}' can only be bound in a command", name),
            ));
        }
    }
    Ok(())
}

/// Reject a command-local binding of a global-only builtin.
pub fn check_local_binding(name: &str, line: usize) -> Result<()> {
    if let Some(builtin) = get(name) {
        if builtin.policy == ScopePolicy::GlobalOnly {
            return Err(Error::at(
                line,
                format!("'{}' can only be bound globally", name),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_is_exhaustive_and_unique() {
        let names: Vec<&str> = BUILTINS.iter().map(|b| b.name).collect();
        assert_eq!(
            names,
            vec![
                "bpm",
                "step",
                "sr",
                "ch",
                "bits",
                "scale",
                "root",
                "mode",
                "pitch",
                "degree",
                "transpose",
                "amp",
                "dur",
                "tie",
            ]
        );
        for (index, builtin) in BUILTINS.iter().enumerate() {
            assert!(!names[..index].contains(&builtin.name));
        }
    }

    #[test]
    fn scope_policies_match_the_specification() {
        assert!(check_global_binding("pitch", 1).is_err());
        assert!(check_global_binding("degree", 1).is_err());
        assert!(check_global_binding("amp", 1).is_ok());
        assert!(check_local_binding("sr", 1).is_err());
        assert!(check_local_binding("ch", 1).is_err());
        assert!(check_local_binding("bits", 1).is_err());
        assert!(check_local_binding("pitch", 1).is_ok());
        assert!(check_local_binding("amp", 1).is_ok());
        assert!(check_global_binding("anything", 1).is_ok());
        assert!(check_local_binding("anything", 1).is_ok());
    }

    #[test]
    fn defaults_are_present_where_expected() {
        assert_eq!(default_source("bpm"), Some("120"));
        assert_eq!(default_source("step"), Some("1b"));
        assert_eq!(default_source("pitch"), None);
        assert_eq!(default_source("degree"), None);
        assert_eq!(default_source("dur"), None);
        assert_eq!(default_source("unknown"), None);
    }

    #[test]
    fn pitch_degree_amp_and_transpose_are_modulatable() {
        assert!(is_modulatable("pitch"));
        assert!(is_modulatable("degree"));
        assert!(is_modulatable("amp"));
        assert!(is_modulatable("transpose"));
        assert!(!is_modulatable("dur"));
        assert!(!is_modulatable("unknown"));
    }

    #[test]
    fn degree_is_a_number_builtin() {
        assert_eq!(get("degree").unwrap().ty, ValueType::Number);
    }
}
