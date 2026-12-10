# Diary

This file is an append-only log of completed implementation work. Every entry
shall contain a timestamp, and earlier entries must never be edited. Pending work
is tracked in a single `HANDOFF` section at the end of the file, which is updated
before every context flush.

## 2026-12-10T19:31:55Z — Typed variables, scoped bindings, and unified settings

Implemented all nine phases from `PHASES.md`; design rationale is in
`DECISIONS.md`.

Changed files:

- `src/builtin.rs` (new): exhaustive builtin registry with declared type, scope
  policy, and default source text for `bpm`, `step`, `sr`, `ch`, `bits`,
  `scale`, `root`, `mode`, `pitch`, `degree`, `transpose`, `amp`, and `dur`,
  plus binding-creation policy checks.
- `src/util.rs`: replaced the four-character `is_slot_name` with an
  unrestricted, case-sensitive `is_identifier` (`[A-Za-z0-9_]+`) and added
  `is_identifier_byte` for the incremental lexers; slot-value handling stays
  lowercase base-36.
- `src/expr.rs`: expression references are now `&NAME` slot operands with
  unrestricted names; `$` is rejected before parsing because variables are
  expanded textually first.
- `src/params.rs`: migrated parameter tests to `&NAME`; parsers otherwise
  unchanged.
- `src/score.rs`: identifier-validated slot and settings names, arbitrary
  helper assignments, whitespace-after-colon unprefixed commands, and
  adjacent-identifier prefixes with no length limit.
- `src/eval.rs`: the core rework. Global bindings are unevaluated source text in
  a mutable map; each command gets fresh immutable local frames that capture the
  pre-install chain. Added recursive `$NAME` expansion with binding-identity
  cycle detection and backtraces, typed evaluation of every builtin at command
  preparation and output resolution, scope-policy enforcement, dynamic global
  lookup, command-local overrides, sequence operands with element-wise
  arithmetic, and the implicit `A4` fallback. Existing recipe/materialize/fill,
  placement, selection, synthesis, range, and rounding behavior is preserved.
- `src/lib.rs`: registered the new `builtin` module.
- `tests/cli.rs`: migrated fixtures to `&`, added an end-to-end test for
  variable flow and command-local `bpm` override.
- `src/app.rs`, `src/watch.rs`: migrated embedded fixtures to `&`.
- `examples/*.ln`: migrated to `&`; added `examples/variables.ln`.
- `README.md`: rewrote settings/slots/commands sections around the shared
  variable model, added a builtin table and a variables/scopes section, and
  documented prefix rules, sequence arithmetic, `Rest`, and backtraces.
- `docs/20261210-variables/PHASES.md`, `DECISIONS.md`: recorded the phase plan
  and nine durable decisions.

Verification (all run from the repository root):

- `cargo fmt --all -- --check` — clean.
- `cargo clippy --all-targets` — no warnings.
- `cargo test` — 207 unit tests and 27 CLI tests pass, including a new test
  that renders every example to WAV.
- `cargo build --release` and `lnc <example> -o /tmp/...` for all six examples
  (including the new `variables.ln`) — every render succeeds.
- Manual error smoke: an undefined nested variable prints
  `lnc: path:2: undefined variable '$c' (expanded through $transpose (line 3) ->
  $a (line 1) -> $b (line 2))`, a glued `:sine` is rejected, and an uppercase
  unrestricted prefix (`:A_b` reading slot `A_bc`) renders.
- Playback and watch remain hardware-independent: their behavior is covered by
  the existing fake-player unit tests, with no source changes beyond fixture
  migration.

## HANDOFF

All phases are complete. No pending work.
