# Diary

This file is an append-only log of completed implementation work. Every entry includes a timestamp, and earlier entries are never edited. Pending work is tracked in a single `HANDOFF` section at the end of the file, which is updated before each context flush.

## 2026-12-08 20:48 UTC — Audio playback implemented

Implemented the plan in `PLAN.md`, completing Phases 1-9 in `PHASES.md`.

- **CLI** (`src/cli.rs`): replaced the single-argument check with `parse`, which returns an `Invocation { input, output }`. `-o OUTPUTFILE` is accepted before or after the input and used verbatim; missing, repeated, or valueless options, unknown options, and extra positional arguments produce a usage diagnostic. `resolve_input` and its extensionless `.ln` fallback are unchanged, and the obsolete `output_path` derivation was removed.
- **Shared boundary** (`src/app.rs`): `compile` loads a source file, maps line diagnostics onto the input path, and renders; `run` parses, resolves, compiles, then dispatches to `wav::write` (with `-o`) or `Player::play` (without). A fake player unit-tests default dispatch without hardware.
- **Playback** (`src/playback.rs`): a `Player` trait with the CPAL-backed `CpalPlayer`; exact `ch`/`sr` configuration selection over the default device's supported configs; native-format preference `f32` > `i16` > `u16`; conversion helpers; and a typed output stream whose callback drains the interleaved frames and signals completion after one subsequent silent buffer. A shared mutex/condvar surfaces runtime stream errors, with a bounded wait (render duration plus 5 s) to avoid hangs.
- **WAV** (`src/wav.rs`): unchanged, now called with the exact parsed path, retaining the temporary-file and atomic-replacement behavior.
- **Dependencies**: added `cpal` 0.18.2 and updated `Cargo.lock`; `hound` remains for WAV encoding.
- **Docs**: README now documents the opt-in `-o` form, the default playback behavior, the exact `ch`/`sr` requirement, and native-format handling. `DECISIONS.md` records D15-D22; `PHASES.md` records the nine phases.
- **Tests**: 57 unit tests (including CLI parsing, app dispatch with a fake player, configuration selection, format preference, per-format conversion, and interleaved frame draining) and 12 end-to-end CLI tests.
- **Verification**: `cargo fmt --check` clean, `cargo clippy --all-targets` clean, `cargo test` green. Manual smoke test: `ln examples/first.ln -o /tmp/out.wav` wrote a 768044-byte WAV and exited 0; `ln examples/first.ln` played through the container's default ALSA/PipeWire output and took 4.06 s for the four-second example, confirming the drain wait; argument errors printed `usage: ln [-o OUTPUTFILE] <input>` with exit status 1.

## HANDOFF

No pending work. The CPAL integration test that creates a real stream remains manual/opt-in, as required; normal CI stays hardware-independent.
