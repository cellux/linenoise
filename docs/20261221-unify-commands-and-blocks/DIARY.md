# Diary

This file is an append-only progress log of completed work for this milestone.

## Rules

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Record *that* a design decision was resolved here, and record the decision
  itself in [`DECISIONS.md`](./DECISIONS.md).
- Track pending work in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the next session can pick up where the
  previous one left off.

## 2026-12-21T06:31:41Z — unified commands and blocks

Completed phases P1–P7 in [`PHASES.md`](./PHASES.md); design rationale is in
[`DECISIONS.md`](./DECISIONS.md) (D1–D6).

- `src/score.rs`: added the shared `parse_block_lines` pipe splitter for
  `NAME:` and `@NAME:` bodies, replaced `Command::name` with
  `CommandTarget::{Named, Inline}`, and split `parse_command` into named,
  single-stage inline, and piped forms with shared route/send helpers and
  trailing-routing validation (D1, D2, D3).
- `src/eval/evaluator.rs`, `command.rs`, `render.rs`: every command now
  compiles to an `Arc<BlockTemplate>` and renders through the single voice
  pipeline; `: sine`, `synthesize_sine_voice`, and all `Option` template/program
  branches were removed.
- `src/dsp/{mod,osc}.rs`, `src/eval/{compile,program,command}.rs`:
  `DspSpec::lifetime_mod`, `CompileCtx::mod_amp`, `DspTemplate::mod_kinds`, and
  `CommandRecipe::dsp_amp_slots`; `osc amp=` (default `1.0`, voice-lifetime
  aware) and the omitted-`sync` `sync.pitch` fix; `gain level=` resolves
  `SeqKind::Amp` slots and bare `gain` defaults to the voice amp track pre-bus
  and unity post-bus (D4, D5, D6).
- Migrated all shipped examples and README from `: sine` to `: osc` (with
  `| gain` only where the command `amp` track is applied), moved
  `variables.ln`'s helper bindings into a leading assignment segment, and
  documented inline/piped commands, `osc amp=`, `SeqKind::Amp`, and bare
  `gain`. Added `examples/inline.ln`.
- Tests: new parser coverage for pipes, inline targets, hoisting, leading
  assignments, trailing routing, and syntax errors; new evaluator coverage for
  pipe-vs-multiline equality, `osc amp=`, amp lifetime, post-bus `osc`, bare
  `gain`, inline bus/send/tails, slot prefixes, and the §5 error matrix with
  exact lines; new CLI inline/piped WAV render.

Verification (from the repository root):

- `cargo fmt --check` — clean.
- `cargo clippy --all-targets -- -D warnings` — no warnings.
- `cargo test` — 419 unit tests and 40 CLI tests pass, including
  `shipped_examples_render_cleanly` over all 18 examples.

## HANDOFF

No pending work. Phases P1–P7 are all `DONE`.
