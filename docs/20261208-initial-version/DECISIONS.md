# Decisions

This file records the design decisions that shape the implementation across milestones. Decisions remain in force until explicitly superseded; superseded decisions are retained and linked to the decision that replaces them. Work progress and the fact that a decision was resolved belong in `DIARY.md`, not here.

## D1 — Base-36 alphabet

Slot names and sequence characters use the case-sensitive set `0-9`, `a-z`, `A-Z`. Lower- and upper-case letters map to the same digit value (`A` = `a` = 10), while slot names remain case-sensitive. This keeps the "case-sensitive base-36" wording from `PLAN.md` usable in both directions without surprising name collisions.

**Superseded by D13.**

## D2 — Step duration is evaluated per command

`step` stores a value plus a `b`/`s` unit. The duration in seconds is computed when a command is rendered, using the `bpm` current at that line. A `bpm` change therefore affects later commands even if `step=1b` was set earlier, matching "bpm and step changes affect only later commands".

## D3 — Sequence cycling and holding

A slot sequence cycles by default. A trailing `|` marks it non-cycling, so once exhausted its final value is held. `|` is only legal at the end and is not itself a value.

## D4 — Rest and phase continuity

A pitch rest (`.`) emits silence but advances the oscillator phase using the most recent non-rest frequency. Before the first pitched step the phase stays at zero. Phase is stored in cycles and accumulated as `frequency / sample_rate` per sample, avoiding angle-wrap discontinuities.

## D5 — Sample-start timing

Sample `i` is evaluated at phase before advancing, so the first sample of a pitch is `sin(0) = 0`. Step boundaries are absolute rounded positions `round(step_index * step_seconds * sample_rate)` and command duration is `round(steps * step_seconds * sample_rate)`, which avoids cumulative drift.

## D6 — Command length and slot-free parameters

A slot-free parameter is a one-step constant. Command length is the longest slot-backed sequence length referenced by any parameter, or one step when there are no slot references. This makes the longest sequence (often `amp`) define the pattern while shorter sequences cycle or hold.

## D7 — Pitch base parsing

A leading note name (`C4`, `C#4`, `Db3`, `C-4`) or unsigned integer (MIDI number) is the base; the remainder must begin with `+`/`-` and is the per-step semitone offset. A value that starts with neither is an offset expression from the default `A4`. This keeps `pitch=C4+$0` and `pitch=60+$0` unambiguous.

## D8 — Parameter-specific slot semantics

The same slot string means different things per parameter: for `pitch` each base-36 character is a semitone offset (`.` = rest); for `amp` each character is an amplitude (`0` = 0.0, `z` = 1.0, `.` = 0.0). Expressions with slot references are evaluated independently at each step.

## D9 — Command prefix resolution

The command token is split by trying the longest base-36 prefix (0-3 characters) whose remainder is a known command name. This makes `:sine`, `:asine` and `:123sine` unambiguous for the current command set.

**Superseded by D14.**

## D10 — Output format

Only signed 16-bit PCM is written. `ch` is 1 or 2; stereo duplicates the mono mix. Float samples are mapped with `round(sample * 32768)` clamped to `[-32768, 32767]`, so `-1.0` maps to `-32768` and `+1.0` to `32767`. The mix is validated against `[-1.0, 1.0]` before conversion; there is no automatic normalization or clipping.

## D11 — Atomic output

Rendering and validation complete before any destination file is touched. The WAV is written to a temporary file in the destination directory and renamed over the destination only after it finalizes; the temporary file is removed on failure.

## D12 — Dependencies

`hound` is used for WAV encoding. The CLI uses the standard library only; no argument-parsing or error crate is needed for a single path argument.

## D13 — Lowercase-only base-36 alphabet

Slot names, sequence values and command prefixes use only `0-9` and `a-z`. Uppercase letters are reserved for future features and are rejected as syntax errors for now. Note names in `pitch` (`C4`, `A4`, accidentals `#`/`b`) remain the one place uppercase letters are accepted, because they are note syntax rather than base-36 tokens. Supersedes D1.

## D14 — Whitespace-separated command prefixes

A command prefix is a separate token from the command name and must be followed by at least one space: `:123 sine` is valid, `:123sine` is not. Parsing checks whether the first token after `:` is a known command; if not, it must be a 1-3 character base-36 prefix, and the next token must be a known command. Supersedes D9.
