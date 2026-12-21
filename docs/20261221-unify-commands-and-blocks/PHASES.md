# Phases

This file turns [`PLAN.md`](./PLAN.md) (the milestone specification) into an
ordered set of implementable, independently testable phases.

## Rules

- Each phase should be small enough to implement and verify independently.
- Progress is recorded separately in the append-only [`DIARY.md`](./DIARY.md);
  design decisions that stay in force across phases live in
  [`DECISIONS.md`](./DECISIONS.md).
- Once a phase is finished, it does not change.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Shared pipe splitter and command AST — DONE

`PLAN.md` §4.1–4.2.

- `src/score.rs`: add `parse_block_lines` and use it for every `NAME:` and
  `@NAME:` body line; empty segments are errors.
- Replace `Command::name` with `CommandTarget::{Named, Inline}`.
- Rewrite `parse_command` into named, single-stage inline, and piped paths;
  factor `parse_route_token`, `parse_send_token`, `strip_command_routing`,
  `reject_embedded_routing`, `parse_piped_command`, and
  `parse_inline_first_stage`.

## P2 — Remove `: sine` and unify the voice pipeline — DONE

`PLAN.md` §2.

- Drop `"sine"` from `RESERVED_WORDS`; every command resolves a block (named or
  inline) and compiles to a `BlockTemplate`.
- `CommandRecipe::dsp`, `Voice::program`, and `CommandMeta::template` become
  non-`Option`; delete `synthesize_sine_voice` and the now-unused `Voice::line`.
- Simplify evaluator bookkeeping (`record_command_buses`, `commit_pattern`,
  `validate_buses`) and the bus/no-bus render paths.

## P3 — `osc amp=`, `SeqKind::Amp`, and bare `gain` — DONE

`PLAN.md` §3.

- `DspSpec::lifetime_mod` and `CompileCtx::mod_amp`; `DspTemplate::mod_kinds`
  and `CommandRecipe::dsp_amp_slots` partition slot resolution by
  `SeqKind::Numeric` vs `SeqKind::Amp`.
- `osc`: optional `amp` parameter and the post-bus `sync.pitch` fix.
- `gain`: `level=` resolves through `mod_amp`; bare `gain` defaults to
  `ResolvedSignal::VoiceAmp` pre-bus and `1.0` post-bus.
- `build_voice` collects lifetime envelopes from both `gain level=` and every
  `DspSpec::lifetime_mod`.

## P4 — Compile inline commands uniformly — DONE

`PLAN.md` §4.3.

- `Evaluator::prepare_command` resolves a named block or wraps the inline body
  in a `Block { name: "<inline>" }` and compiles both through one
  `BlockCompiler` call.

## P5 — Examples, README, and `examples/inline.ln` — DONE

`PLAN.md` §6.

- Migrate all `: sine` examples (including the `:v`-prefixed `variables.ln`
  lines and the `base=`/`offset=` helpers) to `: osc ...` or the leading
  `k=v | ... | osc | gain` form.
- Update README: remove `: sine`, document inline/piped commands, `osc amp=`,
  `SeqKind::Amp`, bare `gain`, `|` piping in blocks and `@bus:` bodies.
- Add `examples/inline.ln`.

## P6 — Parser, evaluator, and CLI tests — DONE

`PLAN.md` §5 and §7.

- `src/score.rs`: pipe splitting, empty-segment rejection, inline target /
  hoisting / leading-assignment / routing / error tests.
- `src/eval/tests.rs`: pipe-vs-multiline equality (voice, bus, feedback, bus
  reads), `osc amp=`, amp lifetime, `SeqKind::Amp` equivalence and reuse,
  post-bus `osc`, bare `gain`, inline bus/send/tail, slot prefixes, and the
  full §5 error matrix with exact lines.
- `tests/cli.rs`: new inline/piped WAV render; `shipped_examples_render_cleanly`
  covers the migrated examples plus `examples/inline.ln`.

## P7 — Quality gates — DONE

`PLAN.md` §7.5.

- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and
  `cargo test` all pass with zero warnings.
