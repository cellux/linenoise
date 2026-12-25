---
name: recreate-instrument
description: >-
  Recreates the next TODO instrument or effect from INSTRUMENTS_TODO.md as a
  high-quality synthesized Linenoise patch and showcase score under
  examples/instruments/<name>.ln, guided by FluidSynth reference rendering and
  spectral/envelope analysis. Use when asked to implement, recreate, or continue
  working through the SF2 instrument backlog.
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

### 2. Inspect & Render Reference Audio from the SF2
1. Note that `~/audio/sf2/top500` is outside the repo sandbox; commands touching
   it need to run with sandbox bypass if blocked.
2. Render clean isolated reference notes (low, mid, high register — e.g. MIDI 48,
   60, 72, or appropriate range for bass/drums/woodwinds) using:
   ```sh
   python3 .agents/skills/recreate-instrument/scripts/render_sf2_note.py \
     "<path-to-sf2>" /tmp/ref_mid.wav --note 60 --vel 100 --dur 2.0 --tail 1.5 --bank 0 --prog 0
   ```
   (For multi-preset banks like `FluidR3 GM.sf2`, pass `--bank` and `--prog`.
   Check presets with `fluidsynth -ni "<sf2>" <<< "inst 1"` if unsure.)
3. If the target instrument has distinct velocity or articulation layers (e.g.,
   soft vs. accented piano/bass/brass), render a second velocity (`--vel 55` vs.
   `--vel 120`).

### 3. Analyze the Reference Sound
Run the spectral/envelope profiler on your rendered reference notes:
```sh
python3 .agents/skills/recreate-instrument/scripts/analyze_wav.py /tmp/ref_mid.wav
```
Pay close attention to:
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
2. Render a test probe (single sustained note matching the SF2 reference) OR
   render the full showcase file:
   ```sh
   ./target/release/lnc examples/instruments/<name>.ln -o /tmp/cand.wav
   ```
3. Inspect the rendered output and compare against the reference:
   ```sh
   python3 .agents/skills/recreate-instrument/scripts/analyze_wav.py /tmp/cand.wav
   python3 .agents/skills/recreate-instrument/scripts/analyze_wav.py --compare /tmp/ref_mid.wav /tmp/cand.wav
   ```
   Check for:
   - Zero syntax/runtime errors.
   - No clipping (peak safely below `0.0 dBFS`, healthy RMS around `-20` to
     `-12 dBFS`).
   - Close match in attack timing, decay shape, harmonic balance, centroid
     movement, and stereo width.
4. Refine the `.ln` patch and re-render until the match and musicality are
   genuinely strong. Clean up temporary WAV files in `/tmp/` when done.

### 6. Mark Complete
1. Update `INSTRUMENTS_TODO.md`: change `- [~]` to `- [x]` and append a short
   note summarizing the synthesis technique (e.g., `done: additive drawbars +
   rotary LFO + soft drive, peak -1.1 dBFS`).
2. Report concisely to the user what was created, how it was modeled, and any
   remaining items or listening notes.
