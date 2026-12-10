# Phases

This file turns `PLAN.md` into an ordered set of implementable, independently
testable phases. Completed phases are never rewritten; progress belongs in
`DIARY.md`, while enduring design decisions belong in `DECISIONS.md`.

## Phase 1 — Identifier grammar and builtin registry

Relax names to non-empty, case-sensitive identifiers over `[A-Za-z0-9_]+` with
no length limit; keep slot values lowercase base-36. Add the exhaustive builtin
registry (`name`, `type`, `scope policy`, `default`) and enforce the
`global-only`/`local-only` policies at binding creation. Update slot, settings,
and command-prefix parsing to the new grammar and record the parser tests.

## Phase 2 — Scopes, deferred bindings, and expansion

Introduce a mutable global environment of unevaluated bindings and per-command
immutable local frames that capture the chain visible immediately before
installation. Add recursive `$NAME` textual expansion with binding-identity
cycle detection, dynamic global lookup, and evaluation backtraces. Store global
and command assignments through this shared model without eager evaluation.

## Phase 3 — Variable and slot references

Split expression references into `$NAME` (variables, expanded before parsing)
and `&NAME` (slot operands). Remove the old `$slot` reference syntax, allow
unrestricted prefixed slot names with exact concatenation and no unprefixed
fallback, and migrate every fixture, example, and test to `&`.

## Phase 4 — Typed command preparation

Resolve every builtin at command preparation through the typed environment:
`bpm`, `step`, `scale`, `root`, `mode`, output settings, `pitch`, `degree`,
`transpose`, `amp`, and `dur`, honoring command-local overrides, scope policy,
the explicit local `pitch`+`degree` conflict, and the implicit `A4` fallback.

## Phase 5 — Typed evaluation and conversions

Implement the initial conversions: integer to number, exact number to integer,
duration unit parsing, and string parsing into the expected typed value. Keep
domain validation separate from type validation, and reject `pitch`/`degree`
global bindings and `sr`/`ch`/`bits` local bindings at creation.

## Phase 6 — Sequences in expressions

Allow `&NAME` operands in ordinary expressions, resolve them with the
parameter-specific `SeqKind`, and support element-wise arithmetic, scalar
broadcasting, `Rest` propagation, cycling, terminal holding, and direct or
variable-reached dependency length discovery.

## Phase 7 — Regression integration

Update pattern, duration, selection, output, playback, and watch paths and
fixtures to the new reference syntax, add end-to-end coverage for variable flow
and command-local overrides, and confirm old score semantics are unchanged.

## Phase 8 — Documentation

Migrate the README and examples to `&slot` and document variables, scopes,
builtin types and policies, recursive textual expansion without automatic
parentheses, left-to-right command bindings, sequence arithmetic, `Rest`,
prefix behavior, and evaluation backtraces. Record durable choices in
`DECISIONS.md`.

## Phase 9 — Verification

Run formatting, linting, the complete unit/integration/CLI suite, and manual
render and watch smoke checks. Confirm no audio hardware is required.
