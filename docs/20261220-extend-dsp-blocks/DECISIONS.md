# Decisions

This file records the design decisions that shape the implementation of this
milestone.

## Rules

- Deliberately separate from [`PHASES.md`](./PHASES.md) (ordered work) and
  [`DIARY.md`](./DIARY.md) (append-only progress log):
  - A **phase** is finished and then never changes.
  - A **decision** stays in force and is referenced by several phases until it
    is explicitly superseded.
  - `DIARY.md` records *that* a decision was resolved, not the decision itself.
- Decisions are never deleted. When a decision changes, mark the old one
  `superseded by Dn` and add a new decision entry.

## D1 — One parser for unitless and duration signal expressions

`parse_duration_signal_expr` reuses the existing `Parser` through a
`duration_bpm: Option<f64>` mode rather than introducing a second grammar. The
mode is mutually exclusive with `allow_notes`; it folds `ms`/`s`/`b` suffixes
and the `N/D<unit>` shorthand in `parse_primary`, backtracking to ordinary
multiplication when a `/` is not followed by a unit-suffixed literal. Because
`parse_slide_target` delegates to `parse_primary`, duration literals inside
slide targets work with no `expr::Expr` changes.

## D2 — Interpolation and envelope plumbing stay in the shared primitives

`DelayLine::read_cubic` is added beside the existing linear `read`, which is
left untouched for the static `delay` and `chorus` paths. Cubic reads fall back
to linear whenever the delay is within two samples of the write head or the
buffer is short, so `buf[write]` (the oldest sample) is never read as a
neighbour. `EnvEffect::SplitOne` is handled in `BlockCompiler::push_node` by
cloning the top env-source set, so `lr.split`/`ms.split` propagate voice
lifetime into both branches without touching the runtime VM.

## D3 — Constant time parameters keep the backwards-compatible fast path

`CompileCtx::const_mod_value` folds any purely numeric signal expression.
Blocks that size stateful buffers from a time parameter (`delay`, `comb`,
`allpass`, `haas`) use it to distinguish a constant duration from a modulated
one. A constant `delay time` keeps the tight buffer size and linear read from
before this milestone, giving bit-for-bit identical output; only a genuinely
modulated time uses the `max`-sized buffer and cubic read.
