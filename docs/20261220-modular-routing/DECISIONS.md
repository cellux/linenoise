# Decisions

This file records the design decisions that shape the implementation of
milestones.

It is deliberately separate from `PHASES.md` (ordered work) and `DIARY.md`
(append-only progress log):

- A **phase** is finished and then never changes.
- A **decision** stays in force and is referenced by several phases until it is
  explicitly superseded.
- `DIARY.md` records *that* a decision was resolved, not the decision itself.

Decisions are never deleted. When a decision changes, mark the old one
`superseded by Dn` and add a new decision entry.

## D1 — Tap sentinels encode `(post_bus, id)` and are section-local

A `>name` / `>>name` tap binds `name` to the internal sentinel
`\x01t<0|1>:<id>;`, where the flag records the owning section (pre-bus `0` /
post-bus `1`) and `id` indexes that section's stereo tap array. The sentinel is
recognized by `signal_expr` as `RawSignalExpr::Tap` and never exposed to `.ln`
source (`score::parse` rejects a literal `U+0001`). Because the binding lives in
the ordinary `LocalFrame` scope chain, taps shadow lexically on subsequent
lines, flow into sub-blocks through normal `$` expansion, and are rejected in
scalar contexts by `check_no_sentinels` with one shared diagnostic.

Each write allocates a fresh write-once slot, so re-tapping a name never
overwrites an earlier value captured by a lazily evaluated variable. Feedback
slots are separate from write slots, so `<name` reads the previous sample
regardless of whether it appears before or after the matching `>name`; a scope
that ends with an unmatched `<name` is a compile error.

## D2 — The bus-free fast path is preserved; the bus path is sequential (superseded by D5)

`Evaluator::finish` keeps its original parallel pattern rendering and direct
summing whenever the score has no `@NAME:` blocks, no command `route` / `sends`,
and no `Send` / `ReadBus` nodes. When any bus feature is present it builds the
deduplicated command / bus dependency graph and runs it in Kahn topological
order, executing independent nodes sequentially. The plan permits parallel
waves ("can execute in parallel"); sequential execution keeps the borrow graph
simple while remaining deterministic and bit-exact.

## D3 — Bus readers see post-processed output; silent buses never reach `@master`

A defined `@NAME:` bus replaces its input buffer with its post-processed output,
so later readers receive the processed signal. A bus that is sent to but never
defined is a silent sidechain bus: its raw feeder sum is available to readers
but is never accumulated into `@master`. To catch typos without breaking
selection auditioning, `ever_sent_buses` / `ever_read_buses` accumulate across
`/` markers, so a bus fed before a `/` still satisfies a selected reader.

## D4 — Sends are local, trimmed, and summed in source order

Each command or `@bus:` execution accumulates `send to=@B level=L` taps into
local, per-target buffers that are trimmed to their last audible sample before
being summed into the score-level bus. Command-level `>@bus*EXPR` sends are
scaled copies of the command's primary output. This keeps accumulation
lock-free and prevents a capped `tail` from padding a downstream bus's
`active_end` with trailing silence.

## D5 — Parallel wave execution in `render_with_buses` (supersedes D2)

`Evaluator::finish` preserves the bus-free parallel pattern fast path, and
`render_with_buses` now also executes each Kahn topological wave in parallel
using `std::thread::scope` with work-stealing over an `AtomicUsize` index
(capped to `available_parallelism()`). Because `render_command` and `render_bus`
take `&Pattern` and `&[Vec<Frame>]` read-only, independent commands and buses in
the same wave run concurrently with no locks, and their outputs are summed into
`bus_buffers` in deterministic source order. Command buffers are sized to
`meta.max_end` / `meta.active_end` and `>@bus*EXPR` sends scale directly into
their target via `add_scaled_into`.
