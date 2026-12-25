---
name: recreate-instrument
description: >-
  Recreates a named or next unchecked instrument or effect from INSTRUMENTS_TODO.md
  as synthesized Linenoise patches and a showcase duet. Uses direct SF2 sample
  analysis and temporary FluidSynth renders. Use when asked to recreate an
  instrument or continue working through the SF2 backlog.
---

# Recreate SF2 Instrument in Linenoise

A quality-first runbook for synthesizing one instrument or effect from
[`INSTRUMENTS_TODO.md`](../../../INSTRUMENTS_TODO.md) in Linenoise. Do not rush:
each instrument should sound rich, expressive, and faithful to its SF2 reference.

## Workflow

### 1. Claim the Next Task
1. Open `INSTRUMENTS_TODO.md`.
2. If the user named a specific instrument, pick that entry; otherwise pick the
   first unchecked `- [ ]` entry.
3. Mark it in progress by changing `- [ ]` to `- [~]`.
4. Read the target path (`examples/instruments/<name>.ln`), description, and
   reference SF2 path(s) under `~/audio/sf2/top500/`.

*(When working through multiple items in one session, delegate each instrument
to its own subagent so every patch gets full attention and clean context.)*

### 2. Inspect the SF2 and analyze raw samples first
Use direct analysis as the primary guide to sound design. For each reference,
trace the selected bank and program through the instrument zones to the samples.
Check key and velocity ranges, root keys and tuning, stereo links, loop points,
envelopes, filters and modulation.

Measure representative raw samples at their native sample rates across the
playable range and distinct velocity or articulation layers. Compare attack,
decay, partials, noise and stereo image. Use these findings to choose which
features to synthesize and which notes and velocities to test. Keep the final
patch self-contained and synthesized.

### 3. Verify preset playback with temporary FluidSynth renders
Always follow raw sample analysis with a small set of isolated FluidSynth
renders. These capture how the preset's tuning, layers and processing interact.
Use a fresh temporary directory for this run's references and test probes.

From the repo root, set `sf2`, `bank` and `prog` from step 2. For example, to
render and profile one middle-register note, run
```sh
work=$(mktemp -d)
scripts=.agents/skills/recreate-instrument/scripts
python3 "$scripts/render_sf2_note.py" "$sf2" "$work/ref-60-100.wav" \
  --bank "$bank" --prog "$prog" --note 60 --vel 100 --dur 2.0 --tail 1.5
python3 "$scripts/analyze_wav.py" "$work/ref-60-100.wav"
```
Cover low, middle and high notes where applicable, or representative mapped
hits for percussion and effects. Include soft and accented strikes and sample
distinct layers. Give each reference, note and velocity a unique filename.
Check sounding pitch and headroom. If a probe clips, lower FluidSynth's
`-g` setting and render it again. Compare these features with the raw samples.

- **Attack & decay envelope**: attack ms to peak, decay slope (linear vs.
  exponential), sustain ratio, tail length.
- **Harmonic/inharmonic spectrum**: relative dB of H1–H12, odd vs. even balance,
  non-integer partials (bells, tines, membranes, metal bars), formant peaks.
- **Brightness evolution**: spectral centroid during attack vs. sustain vs. tail.
- **Noise / transient / breath component**: high-frequency chiff, bow rosin, pick
  click, hammer thump, pallet noise.
- **Stereo image & space**: stereo correlation (mono vs. wide unison/reverb).

### 4. Design the Two-Variant Patch, Macros, & Duet Score
Before writing code, check 1–2 relevant existing examples in `examples/` (e.g.,
`celtic_flute.ln`, `church_organ.ln`, `bossa_nova.ln`, `midnight_jazz.ln`,
`modular.ln`, `space.ln`, `dynamics.ln`) for idiomatic syntax and DSP patterns.

Create `examples/instruments/<name>.ln` following these design rules:

#### A. Two Variants: Simple & Complex
Every instrument file must define **two** reusable variants of the instrument:
1. **Simple variant (`<name>_simple:`)**: Compact, clean, readable, and light
   to render — captures the unmistakable core character of the instrument in a
   minimal DSP chain (ideal for quick sketching, dense mixes, or learning).
2. **Complex variant (`<name>:`)**: The full, deeply modeled studio/concert
   realization — richer partials/inharmonicity, multi-stage envelopes, register
   scaling, mechanical/breath/bow/hammer transients, expressive modulation,
   unison, and acoustic body shaping.

Keep each variant's required `~env` / `~lfo` declarations cleanly grouped right
above its block (with clear section comments) so a composer can copy-paste
either variant straight into their own `.ln` score with zero guesswork. Both
variants should sound good dry (straight to master) and great through the
optional acoustic bus (`@room:` / `@hall:` / `@amp:`).

#### B. Macro-Style High-Level Parameters (Surge XT Ergonomics)
Make both variants effortless to play and shape from the score:
- Expose the instrument's **essential musical parameters** as high-level,
  overridable macro knobs with musical defaults (`${name=default}`) — just like
  macros on a modular synth such as Surge XT, where one high-level knob drives
  multiple coordinated internal DSP parameters together.
- Use consistent, intuitive macro names and normalized ranges (`0..1` where
  natural, or direct musical units like `pan=-1..1`):
  - Core expression macros (applicable to most instruments):
    - `vel` (`0..1`): playing intensity (coordinates loudness nuance, filter
      opening, harmonic excitement, and attack transient strength)
    - `tone` or `bright` (`0..1`): warm/dark to crisp/brilliant timbre macro
      (simultaneously steers filter cutoff, upper partial weight, and EQ tilt)
    - `pan` (`-1..1` or register-scaled default): stereo placement
  - Instrument-specific musical macros (pick 2–4 that matter most for the
    specific instrument), e.g.:
    - Piano/mallets: `hammer` (felt/mallet knock), `lid` / `body` (soundboard
      resonance), `detune` / `width` (unison spread)
    - Winds/strings/vocals: `breath` / `bow` (air/rosin noise), `vib` (vibrato
      depth), `formant` / `nasal` (body/vowel color), `swell` (onset softness)
    - Synths/guitars/organs: `drive` / `grit` (saturation/bite), `res` (filter
      resonance), `detune` / `spread` (unison chorus), `rotary` / `drawbar`
    - Percussion: `punch` (transient snap), `body` (shell resonance), `decay`
      (damping/ring)
- Document every macro clearly in the file header (name, range, default, and
  what musical quality it controls) and include a brief copy-paste usage
  example.
- Because Linenoise block variables expand textually, always parenthesize
  compound helper expressions (e.g., `hi=(($pitch-24)/72)` and `lo=(1-$hi)`)
  so operator precedence is preserved when multiplied later.

#### C. Sound-Design Craft & Buses
- Global settings: `sr=48000 ch=2` (plus appropriate `bpm`, `step`, `scale`,
  `root`).
- Combine oscillators, `fm`, `detune`, `sync`, `ringmod`, `comb`/`allpass`,
  `formant`, and filtered noise (`noise`/`pink`/`brown`) to capture the real
  attack, body, and overtones.
- Use `env`/`adsr` curves (`:lin`, `:exp`, `:in`, `:s`), `slide` glides,
  delayed vibrato (`lfo` gated by an `adsr`), and subtle `rand.smooth` pitch
  or air drift where appropriate.
- Use dedicated `@room:` / `@hall:` / `@amp:` buses and gentle `@master:`
  limiting (`limit ceiling=-0.3db`) so nothing clips.

#### D. Call-and-Response -> Duet Showcase Score
Structure the demonstration score as a musical **conversation between the
simple and complex variants**:
1. **Call (Simple solo)**: The `<name>_simple` variant opens alone with a
   clear, memorable musical phrase (showcasing the lean patch clearly).
2. **Answer (Complex solo)**: The `<name>` complex variant answers alone —
   echoing, developing, or responding to the opening call so the listener
   immediately hears the added depth, nuance, and realism.
3. **Duet (Both variants together)**: The remainder of the piece is a duet
   between the two variants (e.g., counterpoint, accompaniment + melody,
   trading registers, exercising the exposed macro parameters dynamically
   across sections, building to a peak and resolving cleanly).
- Keep the two featured variants front and center (avoid unrelated backing
  instruments unless strictly needed for percussion/FX context), and pan them
  tastefully in stereo during the duet so the conversation is easy to follow.

### 5. Compile, Compare, and Iterate
1. Ensure `target/release/lnc` is built (`cargo build --release` if missing).
2. Render isolated dry probes for **both** variants with `lnc` in the same
   temporary directory. Match each reference's sounding pitch, gate duration
   and playing intensity (typically `vel = MIDI velocity / 127`). Account for
   preset octave shifts and gain differences before comparing timbre.
3. Compare each probe with the corresponding FluidSynth note. For example,
   for a probe score saved as `$work/full-60-100.ln`, run
   ```sh
   ./target/release/lnc "$work/full-60-100.ln" -o "$work/full-60-100.wav"
   python3 "$scripts/analyze_wav.py" --compare "$work/ref-60-100.wav" "$work/full-60-100.wav"
   ```
   Refine the synthesis using both the raw sample findings and the playback
   comparisons. Recheck attack timing, decay, harmonic balance, brightness
   over time and stereo width across registers and dynamics after each pass.
4. Render and profile the complete duet separately. Set `name` to the
   instrument's file stem and choose a descriptive showcase filename.
   ```sh
   mkdir -p "renders/$name"
   showcase="renders/$name/$name.wav"
   ./target/release/lnc "examples/instruments/$name.ln" -o "$showcase"
   python3 "$scripts/analyze_wav.py" "$showcase"
   ```
   Verify clean compilation and playback, musical balance and an intact
   release tail. Keep peaks safely below `0.0 dBFS` and aim for roughly
   `-20` to `-12 dBFS` RMS. Adjust and rerender as needed.
5. Keep the finished `.ln` score and showcase WAV. Unless the user requests
   otherwise, remove this run's temporary FluidSynth WAVs, extracted samples,
   MIDI files and Linenoise probes when finished. Leave existing files alone.

### 6. Mark Complete
1. Update `INSTRUMENTS_TODO.md`: change `- [~]` to `- [x]` and append a short
   note summarizing the synthesis technique (e.g., `done: additive drawbars +
   rotary LFO + soft drive, peak -1.1 dBFS`).
2. Link the score and retained showcase WAV. Briefly describe the modeling,
   verification and any remaining listening notes.
