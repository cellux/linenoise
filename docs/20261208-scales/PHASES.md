# Phases

This file converts `PLAN.md` into ordered, independently testable implementation phases. Completed phases are not rewritten; progress belongs in `DIARY.md`, while enduring design choices belong in `DECISIONS.md`.

## Phase 1 — Validated scale representation

Add a `scale` module with a `Scale` type holding strictly increasing one-octave offsets that begin at zero. Implement case-sensitive canonical names and exact aliases plus compact custom-scale parsing, and unit-test every canonical scale, both alias spellings, `M`/`m` and `Mp`/`mp` distinctions, `scale=0`, and every malformed-custom rejection.

## Phase 2 — Root parsing and mutable evaluator state

Extract the absolute pitch-base parser from `parse_pitch` and add `parse_root`, which requires a complete base (`C4`, `C#4`, `Db3`, `C-4`, or an unsigned MIDI number) and returns an unclamped MIDI value. Add default/current `scale`, `root`, and `mode` fields to the evaluator and `scale`, `root`, and `mode` cases to settings evaluation. Unit-test root spellings and their rejections.

## Phase 3 — Degree and transpose parameter parsing

Extend slot-sequence kinds with `Degree` and `Transpose` (pitch-like digits with `.` rests) and add a `StepExpr` representation for `degree` and `transpose` with `.` as a constant rest. Parse `pitch`, `degree`, `transpose`, and `amp` together, rejecting duplicate parameters and the simultaneous presence of `pitch` and `degree`, and resolve every referenced sequence through the command prefix.

## Phase 4 — Mode rotation and degree mapping

Implement effective-scale derivation: rotate the cyclic step intervals left by the mode (Euclidean) and rebase at zero, and map an integer degree through the effective offsets, root, and transpose with Euclidean octave wrapping. Validate degrees and the global mode as finite, exactly representable integers. Unit-test mode rotation/rebasing and positive/negative wrapping.

## Phase 5 — Rendering integration

Snapshot scale, root, and mode per command; derive the effective scale once; and select the per-step pitch source in the order explicit `pitch`, explicit `degree`, then implicit `A4`. Add the per-step transpose, propagate rests from either source, clamp the computed MIDI value to `0..127`, and preserve the existing rest/phase and finite-frequency behavior.

## Phase 6 — Evaluator and regression tests

Add focused evaluator tests for defaults, degree mapping against equivalent explicit pitches, mode effects on degrees only, later-only setting semantics, mutual exclusion, implicit `A4` with transpose, rest propagation, clamping (including an unclamped root), fractional transpose, sequence-length participation, and invalid settings/parameters. Keep the existing parser, timing, WAV, playback, and CLI tests green.

## Phase 7 — Documentation and examples

Document the three settings, the scale table, modes, custom-scale constraints, degree and transpose rules, and error constraints in the README, and add a `examples/scales.ln` demonstrating named and custom scales, degree sequences, a root change, a mode, and fractional transpose.

## Phase 8 — Verification

Run `cargo fmt --check`, `cargo clippy --all-targets`, and the unit, integration, and CLI test suites, and render the example to a WAV as a manual smoke check.
