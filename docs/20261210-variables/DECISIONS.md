# Decisions

This file records the durable design decisions that shape implementation across
phases. Decisions remain in force until explicitly superseded; superseded
decisions are retained and linked to their replacements. Progress belongs in
`DIARY.md`, not here.

## D1 — Variables and slots are separate namespaces

`$NAME` always denotes a variable and `&NAME` always denotes a slot. The old
`$NAME` slot-reference syntax is removed and all scores are migrated to
`&NAME`. A variable and a slot may share a spelling because lookup never
crosses namespaces; a prefixed command applies its prefix only to `&NAME` slot
lookup and never to `$NAME`.

## D2 — Identifiers are unrestricted, case-sensitive `[A-Za-z0-9_]+`

Variable names, slot names, command-prefix names, and command-binding names are
non-empty, case-sensitive identifiers over `[A-Za-z0-9_]+` with no length
limit; the earlier four-character restriction is gone. Slot *values* remain
sequences of lowercase base-36 characters (`0-9`, `a-z`) plus `.` and a
trailing `|`, because they are sequence data rather than names.

## D3 — Scope chain: mutable globals plus immutable command frames

Global bindings live in one mutable map of unevaluated source text and resolve
dynamically against the scope visible at the use site. Each command gets a
fresh immutable chain of local frames. A local binding captures the chain that
was visible immediately before it was installed, so an override such as
`amp=$amp/2` reads the inherited global value rather than itself, and later
bindings can read earlier helpers.

## D4 — Cycle detection uses binding identity, not the name

The active expansion stack keys frames by identity: a global binding by name
and a local binding by its frame address. A command-local override and the
global it shadows are different identities, so referencing the shadowed value
is not misreported as a circle. Cycles are only reported when the same binding
is re-entered, and the message carries a backtrace of the traversed bindings.

## D5 — Recursive textual expansion without automatic parentheses

A `$NAME` reference is replaced by the recursively expanded source text of its
binding, leaving `&SLOT` operands in place. No parentheses are inserted, so
operator precedence follows the expanded text. The expanded source is handed to
the consuming builtin's existing or type-specific parser, which is also where
direct and variable-reached sequence dependencies are discovered.

## D6 — Central builtin registry, policy at binding, type/domain at use

One registry declares every builtin's name, type, scope policy, and default
source text. Scope policy is enforced when a binding is created; type and
domain checks are deferred until the value is consumed. This lets unused
invalid or unresolved values stay inert, keeps `sr`/`ch`/`bits` global-only and
`pitch`/`degree` command-only, and keeps score-specific domain rules out of the
primitive types.

## D7 — Sequences are slot-only; `Rest` and `Sequence` are distinct values

Sequences are introduced only by slot definitions and referenced with `&NAME`;
there is no direct sequence assignment, no sequence variant of each scalar
builtin type, and no user type-annotation syntax. `Rest` is a distinct
control value produced by `.`: accepted by `pitch`, `degree`, and `transpose`,
mapped to zero for `amp`, propagated through sequence arithmetic, and rejected
for `dur`.

## D8 — Command prefixes are unrestricted and unprefixed commands need a space

A prefix is an identifier adjacent to the initial colon and separated from the
command name by whitespace (`:A_ sine`); an unprefixed command is written with
whitespace after the colon (`: sine`). Gluing a prefix to the command name is
an error. A prefixed `&NAME` reference looks up exactly the concatenated name
and never falls back to the unprefixed one.

## D9 — Expansion diagnostics carry a backtrace in the message

Expansion failures report the innermost reference line in `Error.line` and
append a backtrace of the assignment and reference lines to the message, for
example `undefined variable '$c' (expanded through $bpm (line 2) -> ...)`.
Errors that arise after expansion (parse or domain failures) report the line of
the binding whose text failed.
