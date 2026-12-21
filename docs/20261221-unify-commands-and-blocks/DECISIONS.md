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

## D1 — `|` is a pipe separator on block, `@NAME:`, and `: line` statements

`|` is split unconditionally before line/segment parsing (`PLAN.md` §4.1). It
is otherwise only the trailing non-cycling suffix of a top-level `&slot:`
definition and never appears in expressions, identifiers, or defaults, so no
brace-aware scanning is needed. Every segment must be non-empty.

## D2 — Stage-1 hoisting depends on the command form

For a piped command that does not begin with an assignment segment, stage 1 is
parsed by `parse_inline_first_stage`: builtin `NAME=VALUE` parameters hoist to
the command scope (except `osc amp=`, which stays on `osc`), while a named
block first stage hoists every parameter. A leading `k=v |` assignment segment
installs command-local bindings first and the remaining segments are plain
block lines with no stage-1 hoisting (`PLAN.md` §4.2).

## D3 — Inline bus routing must be trailing

Command-level `>>@bus` / `>@bus[*EXPR]` tokens are stripped from the right of
the final stage only. Any surviving `>>@` / `>@` token in a stage is rejected
as `bus routing must appear at the end of an inline command` *before* stage
parsing, so intra-block taps (`>tap`, `>>tap`) and `parse_block_line` stay
unchanged (`PLAN.md` §4.2 and §5).

## D4 — Bare `gain` reads the voice amp track, never a block-local `amp=`

A bare `gain` resolves to `ResolvedSignal::VoiceAmp` in a pre-bus section and
`1.0` after `bus` / inside `@bus:` blocks. It therefore applies the command's
`amp=` exactly once and cannot observe block-local `amp=` assignments; use
`gain level=$amp` for those. No `gain` node is ever inserted implicitly
(`PLAN.md` §3.3).

## D5 — `osc amp=` is an oscillator-local lifetime mod

`osc amp=` is stored on `OscSpec` and exposed through `DspSpec::lifetime_mod`,
so an envelope there extends voice lifetime exactly like `gain level=` without
multiplying in the command amp track. `gain level=` and `osc amp=` both resolve
`&slot` references with `SeqKind::Amp` through `dsp_amp_slots` (`PLAN.md`
§3.1–3.2).

## D6 — Omitted `osc sync` makes `sync.pitch` unnecessary

When `sync` is absent, `sync.pitch` defaults to a constant `0.0` (or is parsed
if given). This keeps `osc pitch=C4` and `osc pitch=C4 amp=...` working after
`bus` and inside `@bus:` blocks while `osc sync=1` still requires `sync.pitch`
there (`PLAN.md` §3.2).
