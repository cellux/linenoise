# Phases

This file turns the milestone specification in `PLAN.md` into an ordered set of implementable, independently testable phases. Each phase describes a finished unit of work and is not changed after completion; progress belongs in `DIARY.md`, while enduring design choices belong in `DECISIONS.md`.

## Phase 1 — Cargo package, `ln` binary and path handling

Deliver a stable-Rust Cargo package with a `ln` binary and library crate. Implement single-argument CLI parsing, exact-path input resolution with an extensionless `.ln` fallback, and `.wav` output derivation. Errors go to stderr with a nonzero exit status. Tests cover output naming and input fallback.

## Phase 2 — Line parser and statement model

Read UTF-8 source line by line, retaining 1-based line numbers. Recognize blank lines, `#` comments, settings lines, slot definitions, and commands. Split commands into an optional base-36 prefix plus a known command name and parse `NAME=VALUE` parameters without permitting spaces around `=`. Tests cover statement shapes, prefix splitting, and malformed lines.

## Phase 3 — Numeric expression evaluator

Implement a recursive-descent evaluator for decimal integers, floats, rationals (via division), unary signs, `+ - * /`, parentheses, and `$name` slot references. Evaluation is per step and a rest propagates through the expression. Tests cover precedence, rationals, unary signs, rest propagation, division by zero, and malformed input.

## Phase 4 — Parameter-specific sequence parsing

Implement `pitch` and `amp` parsing. Slot values become per-step sequences with a configurable cycling/holding policy (`|` holds the final value). `pitch` supports note names, accidentals, the `C-4` alias, MIDI-number bases, and offset expressions; `amp` supports scalar expressions and base-36 amplitude sequences. Tests cover sequence cycling/holding, rests, note/MIDI bases, and frequency conversion.

## Phase 5 — Score evaluator and settings

Evaluate statements top to bottom with mutable slots and a mutable timing environment. Enforce defaults (`bpm=120 step=1b sr=48000 ch=2 bits=16`), single-declaration and before-music rules for `sr`/`ch`/`bits`, and validity constraints on all settings. Resolve command-prefix-plus-reference slot names at execution time. Tests cover top-down semantics, timing changes, prefix resolution, undefined slots, and setting errors.

## Phase 6 — Sine synthesis and mixing

Render each command from time zero into a shared float buffer. Command length is the longest slot-backed sequence length (one step when there are none). Use absolute rounded step boundaries, sample-start phase accumulation in cycles, abrupt per-step frequency changes, and rest handling that advances phase with the most recent non-rest frequency. Tests cover durations, layered commands, rests, amplitude scaling, and out-of-range rejection.

## Phase 7 — Atomic WAV output

Convert the validated float mix to signed 16-bit PCM with the specified mapping and write mono or duplicated stereo through a temporary file, replacing the destination only on success and removing the temporary file on failure. Tests cover PCM mapping, stereo duplication, replacement, and metadata.

## Phase 8 — Example, golden test and documentation

Add a golden smoke test for `examples/first.ln` that checks WAV creation and platform-independent metadata/sample properties, plus end-to-end CLI tests for failure behavior. Document the initial syntax in the README and record the design choices and progress in `DECISIONS.md` and `DIARY.md`.
