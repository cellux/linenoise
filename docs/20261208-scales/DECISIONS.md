# Decisions

This file records durable design decisions that shape implementation across milestones. Decisions remain in force until explicitly superseded; superseded decisions are retained and linked to their replacements. Work progress belongs in `DIARY.md`, not here.

Numbering continues from the audio-playback milestone. D7 (pitch base parsing), D8 (parameter-specific slot semantics), D4 (rest/phase continuity), D5 (sample-start timing), D6 (command length), and D10-D22 remain in force; this milestone extends them.

## D23 — Scale representation and parsing

A scale is a validated `Vec<u32>` of strictly increasing semitone offsets within one octave, always beginning at `0`. Named scales and their exact aliases are matched case-sensitively (`M` is major and `m` is minor; `Mp` and `mp` differ). Anything not a name or alias is parsed as a compact custom scale and must begin with `0`, use only lowercase `0`-`b`, strictly increase, and contain at least one note. Parsing is separate from rendering and returns a reusable validated value.

## D24 — Root parsing reuses pitch-base parsing

`parse_pitch` and `parse_root` share one absolute-base parser. `parse_root` requires the whole value to be consumed and therefore accepts only a complete note name (`C4`, `C#4`, `Db3`, `C-4`) or an unsigned MIDI number; it rejects expressions, trailing text, and partial note names. The root MIDI value is stored without range clamping.

## D25 — Mutable scale/root/mode settings

`scale`, `root`, and `mode` behave like `bpm` and `step`: they may be defined or redefined anywhere and affect only subsequent commands. Defaults are `scale=major`, `root=C4` (MIDI 60), and `mode=0`. Unlike `sr`, `ch`, and `bits` they are not top-level-only or single-declaration. `mode` is evaluated as a numeric expression; slot references inside settings remain rejected.

## D26 — Exactly representable integer validation

`mode` and degree values must be finite, integer-valued, and within `[-(2^53-1), 2^53-1]`, the range of exactly representable `f64` integers. A shared `exact_int` helper performs the check. Negative and large values are retained (not wrapped at parse time) so wrapping happens during effective-scale calculation.

## D27 — Mode rotation rotates intervals

A mode rotates the scale's cyclic step intervals left by `mode` positions (Euclidean remainder over the note count) and rebases the offsets at zero. Rotating intervals rather than absolute offsets keeps degree `0` pinned to the configured root. A one-note scale is unaffected by its mode.

## D28 — Degree-to-MIDI mapping

For an integer degree `d`, a scale of `n` offsets, root, and transpose: `octave = floor_div(d, n)`, `index = euclidean_remainder(d, n)`, and `midi = root + 12*octave + effective_offsets[index] + transpose`. The effective scale is derived once per command from the snapshot of scale, root, and mode.

## D29 — Degree and transpose parameter semantics

`degree` and `transpose` accept the existing expression AST and slot references, resolved through the command prefix. Degree slot content is pitch-like (base-36 digits, `.` rest). `degree` and `transpose` accept a direct `.` as a constant rest, and any expression or slot that resolves to a rest propagates the rest. `degree` additionally requires an exactly representable integer. `pitch` and `degree` are mutually exclusive; duplicate parameters are errors.

## D30 — Pitch-source selection and clamping

Per step the pitch source is explicit `pitch`, then explicit `degree`, then implicit `A4` (MIDI 69). The evaluated transpose is added to the result of any source, and a rest in either the source or the transpose yields a rest with the existing phase behavior. Every non-rest computed MIDI value must be finite and is clamped to `0..127` before frequency conversion; the root is not independently clamped.

## D31 — Command length includes degree and transpose

The command length is the longest referenced pitch, degree, transpose, or amp sequence, or one step when none has slots. Degree and transpose sequences cycle or hold exactly like other sequences, and slot-free parameters remain one-step constants.

## D32 — Scale module placement

Scale parsing, mode rotation, and degree-to-MIDI conversion live in a dedicated `scale` module, keeping scale semantics out of the evaluator. The evaluator owns the mutable current scale/root/mode and the rendering integration only.
