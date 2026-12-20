# Phases

This file turns `PLAN.md` (the milestone specification) into an ordered set of
implementable, independently testable phases.

Progress is recorded separately in the append-only `DIARY.md`, and design
decisions that stay in force across phases live in `DECISIONS.md`.

Status legend: `TODO`, `DOING`, `DONE`.

## P1 — Parser groundwork — DONE

`PLAN.md` §2, §3.1, §6.1–6.2.

- `src/score.rs`: five new `RESERVED_WORDS` (`lfo`, `slew`, `sh`, `follow`,
  `send`); `TapMode` / `TapSuffix`; the `BlockLine` variants `SignalPush`,
  `FeedbackPush`, and `BusRead` plus an optional `tap` on `Word`; `Command`
  `route` / `sends`; `Statement::Bus` and `BusBlock` (`@NAME:` header with
  `tail=` / `>>@TARGET`, block-shaped delimitation).
- `parse_block_line` classifies `$`/`~`, `<`, and `@` lines before `NAME=VALUE`
  so braced defaults are not mistaken for assignments; `parse_block` uses
  `is_bare_colon` for empty-body detection; `score::parse` rejects `U+0001`.

## P2 — Intra-block taps, signal pushes, and feedback — DONE

`PLAN.md` §3.2.

- `src/signal_expr.rs`: `RawSignalExpr::Tap { post_bus, id }` parsed from the
  `\x01t<0|1>:<id>;` sentinel.
- `src/eval.rs`: `ResolvedSignal::Tap` / `SignalTrack::Tap`; per-section tap
  slots, write-once SSA binding, `WriteTap` / `ReadTap` / `PushSignal` nodes,
  1-sample feedback latches, sub-block scope save/restore, pre-bus-tap-after-
  `bus` and scalar-context rejection, and voice-lifetime propagation through
  taps into `gain level`.

## P3 — Stateful `lfo` and CV utilities — DONE

`PLAN.md` §4–5.

- `src/dsp/cv.rs`: `Lfo`, `Slew`, `Sh`, `Follow` state machines; `LfoShape::value`
  refactored out of `LfoRecipe` so both share one waveform formula.
- `src/eval.rs`: the `lfo`, `slew`, `sh`, and `follow` block words with their
  parameter domains, stack effects, and per-voice / per-bus state.

## P4 — Score-level buses, routing, and sends — DONE

`PLAN.md` §6, §8.

- `src/eval.rs`: `CommandMeta` route / sends / line; `DspKind::Send` and
  `send_targets`; `@NAME:` compilation in `finish` (global scope, post-bus
  rules, `tail`); the command / bus dependency graph with deduplicated edges
  and Kahn topological scheduling; `render_with_buses` with trimmed send
  accumulation and `@master:` output.
- The bus-free fast path (parallel pattern rendering) is preserved.

## P5 — Bus reads, silent sidechains, and `compress sidechain=` — DONE

`PLAN.md` §7.

- `src/eval.rs`: `DspKind::ReadBus`, pre-bus and post-bus `@NAME` reads,
  silent sidechain buses (never summed into `@master`), and `undefined bus` /
  cyclic-routing diagnostics with selection-aware `ever_sent` / `ever_read`
  tracking.
- `src/dsp/fx.rs`: optional `sidechain` peak detector on `Compress`.

## P6 — Docs, example, and acceptance tests — DONE

`PLAN.md` §10.

- `README.md` documents taps / feedback, the CV words, score-level buses,
  routing, sends, and sidechaining.
- `examples/modular.ln` demonstrates the whole feature set.
- Unit tests in `src/eval.rs` / `src/dsp/cv.rs` and end-to-end CLI tests in
  `tests/cli.rs` cover the acceptance criteria.
