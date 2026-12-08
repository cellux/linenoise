# Decisions

This file records the design decisions that shape implementation across phases. Decisions remain in force until explicitly superseded; superseded decisions are retained and linked to their replacement. Progress belongs in `DIARY.md`, not here.

Numbering continues from the initial version. D10 (signed 16-bit PCM mapping), D11 (atomic output), and the language/timing decisions there remain in force; this milestone only changes how output is selected.

## D15 — CLI invocation model

`ln` takes exactly one positional input path and an optional `-o OUTPUTFILE`. The option is accepted before or after the input. Missing, repeated, or valueless `-o`, unknown options, and extra positional arguments are usage errors. When supplied, `OUTPUTFILE` is used verbatim: no extension is derived, replaced, or appended.

## D16 — WAV is opt-in; playback is the default

The presence of `-o` selects WAV output and suppresses playback; its absence selects playback. Both modes share one compile/render boundary, and neither touches its destination or the device until the complete mix has rendered and validated.

## D17 — Playback requires an exact device configuration

Playback requires a device output configuration whose channel count and sample rate exactly match the score's `ch` and `sr`. There is no resampling, channel conversion, or WAV fallback; the command fails instead. Candidate configurations are gathered from the default device's supported output configurations.

## D18 — Native sample-format preference

Among exact `ch`/`sr` matches, the device-native format is chosen in the order `f32`, then signed `i16`, then unsigned `u16`. The score's `bits` setting is relevant to WAV output only.

## D19 — Native-format conversion

Validated floats are converted without normalization: `f32` by cast, `i16` via the existing WAV mapping (`-1.0` -> `-32768`, `+1.0` -> `32767`), and `u16` centered at `32768` (`-1.0` -> `0`, `0.0` -> `32768`, `+1.0` -> `65535`). Range validation has already happened, so conversion only guards against representation limits.

## D20 — Completion is a callback drain margin

The data callback drains one mono sample per output frame, duplicating into both channels when the render is stereo. It signals completion when a callback begins with the samples already exhausted, i.e. after one subsequent silent buffer. A shared mutex/condvar also surfaces the first runtime stream error, and a bounded wait (render duration plus a margin) prevents an indefinite hang. This guarantees callback lifecycle completion, not physical speaker propagation.

## D21 — Injectable playback boundary

Playback is hidden behind a small `Player` trait, with the CPAL implementation as the production value and fakes used in tests. This keeps dispatch testable without audio hardware and isolates platform behavior in the playback module.

## D22 — CPAL dependency

`cpal` 0.18 is the audio dependency. It builds against ALSA on Linux and provides the default output device, supported-configuration enumeration, and typed output streams used by the playback module.
