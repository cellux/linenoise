# Diary

This file is an append-only log of completed work.

- Every entry must include a timestamp.
- Earlier entries must never be edited.
- Pending work is tracked in a single `HANDOFF` section at the end of the file,
  updated before every context flush so the implementing agent can pick up
  where it left off.

## 2026-12-20T19:26:39Z — Milestone implemented (P1–P6 complete)

Completed all phases in `PHASES.md`. The tree is green and the acceptance
criteria in `PLAN.md` §10 are covered.

- `src/score.rs`: five new reserved words; `TapMode` / `TapSuffix`; the
  `SignalPush`, `FeedbackPush`, and `BusRead` block-body forms plus a trailing
  `tap` on `Word`; `Command` `route` / `sends`; `Statement::Bus` / `BusBlock`;
  `U+0001` source rejection (P1).
- `src/signal_expr.rs`: `RawSignalExpr::Tap` (D1).
- `src/eval.rs`: SSA tap slots, write/read/push/feedback nodes, per-section
  feedback latches, sub-block tap scope, pre-bus-after-`bus` and scalar-context
  rejection, and tap-based voice-lifetime propagation; the stateful `lfo`
  word; the `slew` / `sh` / `follow` words; `send`; command routing and
  parallel sends; `@NAME:` compilation and the topological bus scheduler with
  `@master:` output; `@NAME` bus reads; silent sidechain buses; and selection-
  aware `undefined bus` / cyclic-routing diagnostics (P2, P4, P5; D2, D3, D4).
- `src/dsp/cv.rs`: `Lfo`, `Slew`, `Sh`, `Follow`; `LfoShape::value` shared with
  `LfoRecipe` (P3).
- `src/dsp/fx.rs`: optional `Compress` `sidechain` detector (P5).
- `README.md`: new sections on intra-block taps / feedback and score-level
  buses / routing / sidechaining, plus the new DSP-word table rows.
- `examples/modular.ln`: a two-pattern example exercising taps, feedback, the
  CV words, buses, `send`, `@master:`, and sidechaining.
- Tests: unit tests in `src/eval.rs` and `src/dsp/cv.rs` plus end-to-end CLI
  tests in `tests/cli.rs` (P6).

Verified: `cargo test` green (316 unit + 37 integration), `cargo clippy
--all-targets` clean, `cargo fmt` clean for every modified file.

## 2026-12-20T19:37:00Z — Review fixes

Resolved all code-review findings:

- `src/eval.rs`: cleared `last_write` and `env_stack` across `compile_bus` so
  pre-bus taps cannot satisfy post-bus `<name` feedback; reset the post-bus
  quiet counter when any `send` output is audible; preserved `active_end` on
  command primary buffers in `render_command` (keeping `trim_silence` on
  `send` buffers); added eager `validate_scalars_at` for compiled `@NAME:`
  bus blocks; added constant folding in `build_post_bus_track`; attached line
  numbers to cyclic bus routing errors; fixed three clippy warnings
  (`Box::default()`, `.zip(send_buffers)`).
- `src/score.rs`: added `is_bare_colon(first).is_some()` to `parse_bus` empty
  body detection.
- `tests/cli.rs`: removed `modular_example_renders` (keep examples out of the
  test suite).
- `examples/modular.ln`: expanded into a 3-section musical showcase covering
  `>name`/`>>name`/`$name`/`<name`, stateful `lfo`, `slew`, `sh`, `follow`,
  in-block `send`, audible and silent sidechain buses, and `@master:`.
- Added regression unit tests in `src/eval.rs` for each fixed bug.

## 2026-12-20T19:41:00Z — Parallel wave scheduling in `render_with_buses`

Resolved D5 (superseding D2):

- `src/eval.rs`: switched `render_command_voices` and `render_command` to take
  `&Pattern`, extracted `render_bus`, grouped Kahn's topological sort into
  waves, and executed multi-node waves in parallel via `std::thread::scope`
  with an `AtomicUsize` work queue, summing wave outputs in source order.
- Sized per-command buffers to `meta.max_end` / `meta.active_end` instead of
  `pattern.rendered_len`, and added `add_scaled_into` to avoid allocating a
  temporary `Vec<Frame>` for `>@bus*EXPR` sends.
