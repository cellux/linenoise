# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently testable phases. Completed phases are not rewritten; progress belongs in `DIARY.md`, while enduring design choices belong in `DECISIONS.md`.

## Phase 1 — CLI argument model

Replace the single-argument check with a parser that returns one input path and an optional `-o OUTPUTFILE`. Accept the option before or after the input, and reject missing, repeated, or valueless options, unknown options, and extra positional arguments with a usage diagnostic. Tests cover each accepted form and each error.

## Phase 2 — Shared compile boundary and dispatch

Factor source loading, diagnostic mapping, and `linenoise::render` into one path used by both output modes. Dispatch to WAV writing or playback only after the render validates. Tests use a fake playback boundary so default dispatch is verifiable without hardware.

## Phase 3 — Explicit WAV output and CLI tests

Pass the exact parsed output path to `wav::write`, preserving the existing temporary-file and atomic-replacement behavior. Update end-to-end tests to use `-o`, add exact-path and before/after-option coverage, and confirm a default invocation never derives a WAV.

## Phase 4 — Playback dependency and backend boundary

Add a compatible CPAL release and update the lockfile. Define a `Player` trait as the injectable playback boundary and keep CPAL-specific operations inside the playback module.

## Phase 5 — Exact configuration discovery and format preference

Enumerate the default device's supported output configurations, keep only exact `ch`/`sample_rate` matches, and select the preferred native format in the order `f32`, `i16`, `u16`. Unit tests use synthetic configuration data.

## Phase 6 — Conversion, streaming, and completion

Convert validated floats to the selected native format, build a typed output stream that drains the interleaved frames, and block until one subsequent silent callback completes the drain margin. Surface device, stream-construction, and runtime errors with contextual diagnostics.

## Phase 7 — Playback tests

Test configuration selection, near-match rejection, format preference, and representative `-1.0`/`0.0`/`1.0` conversions for each native format. Keep real stream creation as a manual or explicitly opted-in integration check.

## Phase 8 — Documentation

Update the README to describe the opt-in WAV form and the default playback behavior, including the exact `ch`/`sr` requirement and native-format handling.

## Phase 9 — Verification

Run formatting, linting, unit tests, and integration tests, and perform a manual playback smoke test where an output device is available.
