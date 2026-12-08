# Diary

This file is an append-only log of completed implementation work. Every entry will include a timestamp; earlier entries must not be edited. Pending work is tracked separately in the single `HANDOFF` section at the end of this file, which is updated before each context flush.

## 2026-12-08 20:26 UTC — Initial version implemented

Implemented the full initial version described in `PLAN.md`, completing Phases 1-8 in `PHASES.md`.

- **Package**: `Cargo.toml` builds the `ln` binary and a `linenoise` library crate; the only runtime dependency is `hound` (WAV encoding).
- **CLI** (`src/main.rs`, `src/cli.rs`): one input argument, exact-path resolution with an extensionless `.ln` fallback, `.wav` derivation, stderr diagnostics with a nonzero exit status.
- **Parsing** (`src/score.rs`, `src/expr.rs`, `src/params.rs`, `src/util.rs`): line statements, slot definitions, commands with an optional 0-3 character base-36 prefix, `NAME=VALUE` parameters, recursive-descent numeric expressions, and parameter-specific `pitch`/`amp` sequence parsing.
- **Evaluation** (`src/eval.rs`): mutable slots and timing environment, top-level single-declaration rules for `sr`/`ch`/`bits`, prefix-plus-reference slot resolution, sine synthesis with rest/phase continuity, absolute rounded step boundaries, and a shared float mix buffer.
- **Output** (`src/wav.rs`): 16-bit PCM conversion, mono or duplicated stereo, atomic replace through a temporary file, removal on failure.
- **Docs**: added `README.md` describing the syntax and usage.
- **Tests**: 32 unit tests and 9 end-to-end CLI tests, including the `examples/first.ln` golden smoke test.
- **Verification**: `cargo test` (41 passing), `cargo clippy --all-targets` clean, `cargo fmt --check` clean. `ln examples/first.ln` produced a 4.0 s, 48 kHz, 16-bit stereo `examples/first.wav` with zeroed first samples and full-scale peaks.

## 2026-12-08 20:32 UTC — Restrict base-36 alphabet and separate command prefixes

Applied two grammar corrections requested after the initial review (recorded as D13 and D14, which supersede D1 and D9).

- **Lowercase-only base-36**: `util::is_base36` and `util::base36_value` now accept only `0-9` and `a-z`. Uppercase letters in slot names, slot values, command prefixes, and `$` references are syntax errors. Note names in `pitch` (`C4`, `A4`, `C#`, `Db`) still use uppercase, as they are note syntax rather than base-36 tokens.
- **Whitespace-separated prefixes**: `parse_command` now treats the first token after `:` as the command when it is a known command, otherwise as a 1-3 character base-36 prefix whose following token must be the command. `:123 sine` is valid; `:123sine` is rejected. `split_command` was removed and replaced by `is_prefix`.
- **Tests**: updated `util`, `score`, and `eval` tests; added coverage for glued prefixes, uppercase slot values, uppercase slot references, and uppercase command names. `cargo test` now reports 49 passing (40 unit + 9 end-to-end); `cargo clippy --all-targets` and `cargo fmt --check` are clean.
- **Docs**: README syntax section updated; `DECISIONS.md` gains D13/D14 and marks D1/D9 superseded.

## HANDOFF

No pending work. Possible follow-ups for a later milestone (not part of the initial version): command start-offset syntax, additional generators, note duration/rest syntax beyond slots, and richer diagnostics with column spans.
