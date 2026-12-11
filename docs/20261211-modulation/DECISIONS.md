# Decisions

This file records the design decisions that shape implementation across phases.
Decisions remain in force until explicitly superseded; superseded decisions are
retained and linked to their replacements. Progress belongs in `DIARY.md`, not
here.

## D1 — A note creates a phase-zero voice; a tie updates it

An untied, non-rest note creates a new voice whose oscillator phase starts at
zero. A tied note never creates a voice: it updates the active voice's scalar
controls at its onset without restarting its phase or envelope. Voices are
independent and may overlap after later notes begin, so the renderer sums every
active voice sample by sample into the pattern buffer.

## D2 — `step` is absolute onset spacing and `dur` is absolute lifecycle time

`step` is the interval from one note onset to the next; `dur` is the interval
from a note's onset to its release trigger and dynamically defaults to the
effective per-note `step`. A command's logical duration is the sum of its
`step` values, never the sum of `dur` values. Pattern logical duration is the
maximum command logical duration, while the rendered buffer grows to hold
release tails; sequential placement uses cumulative logical time so a tail
overlaps later patterns without moving them.

## D3 — Durations are typed and unit-aware

A duration literal is a number with a `b` (beats, converted with the current
`bpm`) or `s` (seconds) suffix. Duration arithmetic allows duration/number and
number/duration multiplication, duration/number division, and duration addition
and subtraction; `dur * dur` and `number / dur` are rejected. A timed expression
that references a slot is evaluated per note, which is how `step` and `dur`
become sequence-backed without a separate sequence type.

## D4 — Sources use their own `~` namespace and deferred recipes

`$NAME` is a variable, `&NAME` is a slot, and `~NAME` is a time-varying source.
A colon definition whose first token is `adsr` or `slide` is a source
declaration; a spaced definition with any other first token is an error, and
everything else remains an ordinary slot. Source declarations are deferred and
resolved in the current command scope when the command is prepared, and each
voice instantiates independent source state.

## D5 — Envelopes are a generic representation with an extensible curve

`EnvelopeRecipe` is timed segments plus a `Curve` descriptor per segment, and
the first constructor is `adsr`. `Curve` is an extensible type with `lin` and
the endpoint-safe fixed-`k=5` ease-out `exp`. Release begins from the current
value when the gate interrupts attack or decay, so envelopes reach exact
endpoints without requiring nonzero values.

## D6 — Slides are value-level modifiers with bounded tied transitions

A slide is `~source<target` (arriving) or `~source>target` (departing). On a
voice's first note and on any untied note it resolves directly to its target;
only tied updates interpolate. An arriving slide must fit between the preceding
onset and the current one, and a departing slide must finish before the next
onset or the voice's release trigger. The target is an ordinary scalar
expression in the consuming parameter's type, including a parenthesized compound
target.

## D7 — Only `pitch` and `amp` are modulatable

The builtin registry records a `modulatable` flag; `pitch` and `amp` are marked
modulatable and accept source references, while `degree`, `transpose`, `dur`,
and `step` remain ordinary per-note values. Source output is coerced to the
consuming parameter's type and units. A source may be scaled by a scalar
expression (`~env*$modamount`); source-source arithmetic is rejected because the
source graph is fixed on a voice's first note.

## D8 — `tie` is boolean base-36 data

`tie` is a per-note base-36 value: only `0` is false and every other value is
true, so a slot reference participates in command note count. `.` is invalid
because tie is not a rest-capable parameter. A tied first note, and a tied note
immediately after an untied rest, are errors; a tied rest reuses the preceding
value for a rest-capable parameter.

## D9 — Line continuation folds before statement parsing

A trailing unescaped backslash joins the following physical line into one
logical line, replacing the backslash and newline with a single space. An even
run of trailing backslashes is not a continuation, a comment-only line never
continues, and a dangling continuation at end-of-file is an error. Diagnostics
use the first physical line of the logical line.
