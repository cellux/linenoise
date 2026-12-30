# Instruments & Effects Recreation Checklist

Master backlog for recreating the distinct instruments and effects represented in `~/audio/sf2/top500/` as high-quality, synthesized Linenoise instruments under `examples/instruments/<name>.ln`.

Each file should define:
- Two reusable, copy-pasteable instrument variants: a **simple** variant (`<name>_simple:`) and a **complex** variant (`<name>:`), with clean Surge-XT-style high-level musical macro parameters (`${vel=...}`, `${tone=...}`, etc.) exposed for easy invocation from any score
- Optional `@bus` acoustics where appropriate
- A musical **call-and-response -> duet** showcase score: the simple variant opens with a call, the complex variant answers, and the rest of the piece is a duet between the two

## How to Work Through This List

- Use the repo skill [`.agents/skills/recreate-instrument/SKILL.md`](.agents/skills/recreate-instrument/SKILL.md).
- Pick the next unchecked `[ ]` item (or assign one item per subagent for maximum quality).
- Mark an item `[~]` while in progress, and `[x]` once verified and rendered cleanly with `lnc`.
- Prioritize sonic fidelity and musicality over speed — analyze the reference SF2 with FluidSynth + `analyze_wav.py` and iterate before marking `[x]`.

**Status legend:** `[ ]` TODO · `[~]` In progress · `[x]` Done

---

## 1. Piano & Keyboards (`piano_keys`)

- [x] `examples/instruments/concert_grand_piano.ln` — Concert grand piano (warm hammer strike, stereo soundboard resonance, long harmonic decay, register-dependent brightness)
  - Ref: `~/audio/sf2/top500/piano_keys/000_Concert Grand.sf2`, `Piano Steinway B Perfect 2.0.sf2`, `BOSENDORFER.sf2`
  - Rebuilt `concert_grand_simple` and `concert_grand` with velocity-sensitive hammers, stretched partials, asymmetric stereo unison and register-dependent decay. Verified all 88 keys in both variants. The “After the Rain” duet peaks at −1.28 dBFS.
- [x] `examples/instruments/bright_piano.ln` — Bright acoustic piano (harder felt hammer, emphasized upper partials, tighter decay)
  - Ref: `~/audio/sf2/top500/piano_keys/001 Bright Piano.sf2`, `Korg_M1_Piano_V2.sf2`
  - Built `bright_piano_simple` with a quick octave accent and `bright_piano` with a tuned hammer strike, stereo strings and velocity-sensitive upper partials. Verified all 88 keys in both variants. The “Sunshower” duet peaks at −0.90 dBFS.
- [x] `examples/instruments/honky_tonk_piano.ln` — Honky-tonk / tack piano (detuned unison strings, bright percussive attack)
  - Ref: `~/audio/sf2/top500/piano_keys/003 Honky-Tonk.sf2`
  - Built both variants with a 14-cent unison split. The full piano adds stretched stereo strings and a resonant tack strike. Verified all 88 keys in both variants. The “Last Nickel” duet peaks at −1.00 dBFS.
- [x] `examples/instruments/upright_piano.ln` — Old upright piano (woody boxed resonance, soft intimate felt tone, slight tuning imperfections)
  - Ref: `~/audio/sf2/top500/piano_keys/Old Upright Piano.sf2`
  - Built both variants with soft felt strikes and a prominent sixth harmonic around middle C. The full upright adds gently detuned stereo strings and wooden cabinet resonances. Verified all 88 keys in both variants. The “Spare Key” duet peaks at −1.00 dBFS.
- [x] `examples/instruments/electric_grand_cp80.ln` — Electric grand (CP-80 style: crisp metallic attack, shorter sustain, subtle chorus)
  - Ref: `~/audio/sf2/top500/piano_keys/002 Electric Grand.sf2`
  - Built both variants with a velocity-sensitive metallic attack, quick damping and adjustable stereo chorus. The full piano adds stretched string partials and pickup saturation. Verified all 88 keys in both variants. The “Night Train” duet peaks at −1.00 dBFS.
- [x] `examples/instruments/rhodes_ep.ln` — Rhodes 73 electric piano (bell-like tine attack, warm fundamental body, bark on accents, stereo tremolo)
  - Ref: `~/audio/sf2/top500/piano_keys/Rhodes_73.sf2`, `004 Electric Piano 1.sf2`
  - Built both variants with a bell-like tine strike, velocity-sensitive pickup harmonics and stereo tremolo that preserves the mono signal. Verified all 73 keys in both variants. The “Blue Hour” duet peaks at −1.00 dBFS.
- [x] `examples/instruments/dx7_ep.ln` — FM electric piano (DX7 crystal bell transient, smooth sine body, gentle stereo chorus)
  - Ref: `~/audio/sf2/top500/piano_keys/005 Electric Piano 2.sf2`, `synth_pad/Yamaha DX7.sf2`
  - Built both variants with a 19:1 FM bell attack and stereo chorus. The full piano uses three operator pairs with velocity-sensitive modulation and adjustable detuning. Verified all 88 keys in both variants. The “Prism” duet peaks at −1.52 dBFS.
- [x] `examples/instruments/wurlitzer_ep.ln` — Wurlitzer reed electric piano (woody hollow mid-range, reed bark overdrive, tremolo)
  - Ref: `~/audio/sf2/top500/piano_keys/Yamaha VL_1_wurlitzer_VS.sf2`
  - Built both variants with separately decaying reed harmonics, velocity-sensitive overdrive and shared tremolo. The full piano adds a filtered pulse for extra bark, a felt hammer knock and a stereo pickup. Verified all 88 keys in both variants. The “Side Street” duet peaks at −1.00 dBFS.
- [x] `examples/instruments/harpsichord.ln` — Harpsichord (bright plectrum pluck transient, buzzy rich overtones, abrupt key-release damping)
  - Ref: `~/audio/sf2/top500/piano_keys/006 Harpsichord.sf2`
  - Built both variants with adjustable quill attack, a four-foot stop and quick release damping. The full harpsichord adds stretched partials, stereo pluck positions and a tuned comb resonator. Verified all 88 keys in both variants. The duet “The Clockmaker” peaks at −1.00 dBFS.
- [x] `examples/instruments/clavinet.ln` — Bright Clavinet (tight funk pluck, narrow pulse/comb-like bite, crisp mute release)
  - Ref: `~/audio/sf2/top500/piano_keys/007_Brite Clav.sf2`
  - Built both variants with narrow pulses, adjustable pickup tone and a quick mute. The full Clavinet adds a velocity-sensitive metallic attack, a tuned comb resonator and a soft key-up knock. Verified all 88 keys in both variants. The “Pocket Change” duet peaks at −1.00 dBFS.

## 2. Organ & Free-Reed (`organ`)

- [x] `examples/instruments/drawbar_organ.ln` — Hammond-style drawbar organ (harmonic sine drawbars, subtle key click, slow/fast rotary modulation)
  - Ref: `~/audio/sf2/top500/organ/016 Drawbar Organ.sf2`
  - Built six- and nine-drawbar variants with adjustable key click and slow/fast rotation. The full organ models separate bass and treble rotors. Verified all 61 keys in both variants at both speeds. The “Half Moon” duet peaks at −1.24 dBFS.
- [x] `examples/instruments/rock_organ_b3.ln` — Driven rock B3 organ (overdriven rotary speaker, gritty upper drawbars, fast Leslie)
  - Ref: `~/audio/sf2/top500/organ/Organ Rock B3 Slow.sf2`, `Power B3 Fast.sf2`
  - Built six- and nine-drawbar variants with adjustable drive, key click and slow/fast registrations. The full B3 splits the bass drum and treble horn at 650 Hz. Verified all 88 keys in both variants at both speeds. The “Hot Start” duet peaks at −1.16 dBFS.
- [x] `examples/instruments/church_organ.ln` — Cathedral pipe organ (prototype in `examples/church_organ.ln`)
  - Ref: `~/audio/sf2/top500/organ/019 Church Organ.sf2`, `Organ Cathedral Miroslav Vitous' MHW Pleno.sf2`
  - Built a small division with a stopped 16′ bass and a stereo Pleno with staggered pipe attacks, treble mixture breaks and adjustable release. Verified all 88 keys in both variants. “The West Window” peaks at −1.20 dBFS.
- [x] `examples/instruments/spacey_organ.ln` — Spacey combo/phased organ (ethereal detuned harmonics, phaser/chorus sweep, long tail)
  - Ref: `~/audio/sf2/top500/organ/Organ Spacey.sf2`
  - Built detuned stops with stereo phasing and chorus. The full organ follows five registrations with half-harmonic sidebands and a 7.3 Hz pitch ripple. Verified 88 keys in both variants. “Night Ferry” peaks at −1.59 dBFS.
- [x] `examples/instruments/accordion.ln` — Accordion / musette (detuned free-reed chorus, bellows swell envelope, nasal reed filter)
  - Ref: `~/audio/sf2/top500/organ/021 Accordion.sf2`, `Musett_M.sf2`
  - Built a three-reed musette and a stereo accordion with register-dependent harmonics, bellows swell and pallet noise. Verified 61 keys in both variants. “The Last Tram” peaks at −2.21 dBFS.
- [x] `examples/instruments/melodica.ln` — Melodica (breathy single-reed attack, gentle pitch bend, warm mid-range body)
  - Ref: `~/audio/sf2/top500/organ/Melodica.sf2`
  - Built a filtered pulse sketch and a pressure-sensitive reed with breath noise, pitch scoop and optional flutter tongue. Verified all 56 pitched keys in both variants. “Kite String” peaks at −1.00 dBFS.
- [x] `examples/instruments/air_organ.ln` — Reed / air organ (Audion chord organ: warm dusty buzz, gentle wind noise)
  - Ref: `~/audio/sf2/top500/organ/Emenee Audion (air organ).sf2`
  - Built the Audion's staggered reeds and chord inversions with adjustable fan hum and tuning. Verified 25 treble keys and six chord buttons in both variants. “Six Buttons” peaks at −1.00 dBFS.
- [x] `examples/instruments/concertina.ln` — Concertina (bright compact reed bank, brisk attack, subtle bellows dynamics)
  - Ref: `~/audio/sf2/top500/gm_bank/Concertina.sf2`
  - Modeled the bank's Bandoneon preset (program 23) with a delayed octave reed, button noise and a longer bellows swell in the bass. Verified 88 keys in both variants. “Buttonhook” peaks at −1.96 dBFS.

## 3. Guitars & Plucked (`guitar_plucked`)

- [x] `examples/instruments/nylon_guitar.ln` — Classical nylon-string guitar (warm rounded pluck, hollow wooden body resonance, soft finger noise)
  - Ref: `~/audio/sf2/top500/guitar_plucked/024 Ac. GTR (Nylon).sf2`, `Hannabach (nylon string gtr).sf2`
  - Modeled a rounded finger pluck with a stronger third harmonic on low E. The full guitar adds soundhole and soundboard resonances and delayed vibrato. Verified E2–E6 in both variants. “The Courtyard” peaks at −1.35 dBFS.
- [x] `examples/instruments/flamenco_guitar.ln` — Flamenco nylon guitar (snappy bright attack, percussive body thump, fast decay)
  - Ref: `~/audio/sf2/top500/guitar_plucked/Guitar Nylon Flam.sf2`
  - Shaped nail attack and decay by register. The full guitar blends four velocity layers with a tuned fret rattle and two body resonances. Verified E2–E6 in both variants. “Lumbre” peaks at −1.00 dBFS.
- [x] `examples/instruments/steel_guitar.ln` — Steel-string acoustic guitar (sparkling metallic transient, resonant dreadnought body)
  - Ref: `~/audio/sf2/top500/guitar_plucked/025 Ac. GTR (Steel).sf2`, `Guitar Steel Collings.sf2`
  - Built both variants with velocity-sensitive pick attack and dreadnought body resonances. The full guitar adds stretched partials and a comb-filtered stereo pick rattle. Verified E2–E6 in both variants. “The Gravel Road” peaks at −1.00 dBFS.
- [x] `examples/instruments/twelve_string_guitar.ln` — 12-string acoustic guitar (octave + unison doubled courses, shimmering stereo chorus)
  - Ref: `~/audio/sf2/top500/strings_orch/12-string.sf2`
  - Built octave and unison pairs with adjustable stereo chorus and muted strokes. The full guitar adds staggered attacks, stretched partials and a tuned pick rattle. Verified D2–A4 in both variants. “Silver Thread” peaks at −1.00 dBFS.
- [x] `examples/instruments/jazz_guitar.ln` — Hollowbody jazz archtop guitar (dark mellow neck-pickup tone, woody round attack)
  - Ref: `~/audio/sf2/top500/guitar_plucked/026 El. GTR (Jazz).sf2`, `Rory's Archtop V.2.sf2`
  - Built both variants with a mellow neck pickup, adjustable pick attack and hollowbody resonance. The full archtop adds delayed vibrato and fret noise on release. Verified E2–B5 in both variants. “Table for Two” peaks at −1.00 dBFS.
- [x] `examples/instruments/clean_electric_guitar.ln` — Clean electric guitar (Strat-like bell shimmer, crisp pick transient, subtle spring/plate reverb)
  - Ref: `~/audio/sf2/top500/guitar_plucked/027 El. GTR (Clean).sf2`, `RolandSoloStrat.sf2`
  - Built both variants with a 2.3 kHz pickup resonance and adjustable solo sustain. The full guitar adds stretched harmonics, tuned pick rattle and delayed vibrato. Verified E2–D6 in both variants. “Glass Beach” peaks at −1.00 dBFS.
- [x] `examples/instruments/muted_guitar.ln` — Palm-muted electric guitar (very short woody chug, damped upper harmonics, tight rhythmic bite)
  - Ref: `~/audio/sf2/top500/guitar_plucked/028 El. GTR (Mute).sf2`
  - Built both variants with adjustable palm pressure and a scraped accent from MIDI velocity 124. The full guitar adds tuned pick rattle and a longer low E on heavy strokes. Verified E2–C#6 in both variants. “Heel Tap” peaks at −1.00 dBFS.
- [ ] `examples/instruments/overdriven_guitar.ln` — Overdriven tube electric guitar (warm asymmetric saturation, singing mid-range cabinet EQ)
  - Ref: `~/audio/sf2/top500/guitar_plucked/029 Overdriven GTR.sf2`, `Valve OD GTR VSx.sf2`
- [ ] `examples/instruments/distortion_guitar.ln` — High-gain distortion / heavy rock guitar (tight multi-stage distortion, scooped cab sim, power-chord sustain)
  - Ref: `~/audio/sf2/top500/guitar_plucked/030 Distortion GTR.sf2`, `Heavy_Guitar_Collection.sf2`
- [ ] `examples/instruments/guitar_harmonics.ln` — Electric guitar natural harmonics (pure ringing bell-like overtone, delicate transient)
  - Ref: `~/audio/sf2/top500/guitar_plucked/031 GTR Harmonics.sf2`
- [ ] `examples/instruments/banjo.ln` — Banjo (twangy bright metallic ring, resonant drum-head midrange, fast decay)
  - Ref: `~/audio/sf2/top500/guitar_plucked/105 Banjo.sf2`
- [ ] `examples/instruments/bouzouki.ln` — Bouzouki (bright double-course Mediterranean pluck, lively shimmer)
  - Ref: `~/audio/sf2/top500/guitar_plucked/Bouzouki Sak.sf2`
- [ ] `examples/instruments/tres_guitar.ln` — Cuban Tres (crisp nasal double-course Latin guitar)
  - Ref: `~/audio/sf2/top500/guitar_plucked/Tres.sf2`

## 4. Bass (`bass`)

- [ ] `examples/instruments/upright_bass.ln` — Acoustic upright / double bass (wooden plucked fundamental, finger thump, pitch settle)
  - Ref: `~/audio/sf2/top500/bass/032 Upright Bass.sf2`, `Optimal Upright Bass v2.sf2`
- [ ] `examples/instruments/fingered_bass.ln` — Electric bass (fingerstyle: warm rounded low-end, smooth finger attack, gentle growl)
  - Ref: `~/audio/sf2/top500/bass/033 El. Bass (Finger).sf2`, `NS_J-Bass.sf2`
- [ ] `examples/instruments/picked_bass.ln` — Electric bass (pick: bright crisp pick transient, punchy midrange articulation)
  - Ref: `~/audio/sf2/top500/bass/034 El. Bass (Pick).sf2`, `PickedBass_Sec.sf2`
- [ ] `examples/instruments/fretless_bass.ln` — Fretless electric bass (mwah resonant singing swell, legato slides, subtle chorus)
  - Ref: `~/audio/sf2/top500/bass/035 Fretless Bass.sf2`
- [ ] `examples/instruments/slap_bass_1.ln` — Slap bass 1 (percussive thumb snap, bright harmonic scoop, tight funky decay)
  - Ref: `~/audio/sf2/top500/bass/036 Slap Bass 1.sf2`, `Aria ProII Slap Bass.sf2`
- [ ] `examples/instruments/slap_bass_2.ln` — Slap bass 2 (aggressive popped string clank, hollow scooped mid, punchy transient)
  - Ref: `~/audio/sf2/top500/bass/037 Slap Bass 2.sf2`
- [ ] `examples/instruments/muted_bass.ln` — Palm-muted electric bass (short thumpy Motown/funk pulse, warm low-pass envelope)
  - Ref: `~/audio/sf2/top500/bass/MutedBass_Sec.sf2`, `Hofner SemiAcou Bass.sf2`
- [ ] `examples/instruments/synth_bass_1.ln` — Analog synth bass 1 (punchy saw/sub resonant low-pass filter envelope, tight compression)
  - Ref: `~/audio/sf2/top500/bass/038 Synth Bass 1.sf2`, `saw_bass.sf2`
- [ ] `examples/instruments/synth_bass_2.ln` — FM / metallic synth bass 2 (snappy bright FM transient, hollow resonant body)
  - Ref: `~/audio/sf2/top500/bass/039 Synth Bass 2.sf2`
- [ ] `examples/instruments/contrabass_bowed.ln` — Bowed orchestral contrabass (deep rosin bow scrape, warm dark string resonance)
  - Ref: `~/audio/sf2/top500/bass/043 Contrabass.sf2`, `ZSF String Contrabass UOI.sf2`

## 5. Strings & Orchestral (`strings_orch`)

- [ ] `examples/instruments/solo_violin.ln` — Solo violin (rosin bow noise, woody body formant peaks, delayed vibrato, legato slides)
  - Ref: `~/audio/sf2/top500/strings_orch/040 Violin.sf2`, `Violin TripleS 1.0.sf2`
- [ ] `examples/instruments/viola.ln` — Solo viola (darker nasal alto body formant, warm woody low-mid resonance)
  - Ref: `~/audio/sf2/top500/strings_orch/041 Viola.sf2`, `String Viola Sustained Mono.sf2`
- [ ] `examples/instruments/cello.ln` — Solo cello (rich deep bowed body, singing vibrato, expressive bow attack)
  - Ref: `~/audio/sf2/top500/strings_orch/042 Cello.sf2`, `ERANS-KVIST-cello SUS MF.sf2`
- [ ] `examples/instruments/sul_ponticello_strings.ln` — Bowed sul ponticello strings (glassy metallic overtone shimmer, airy bow scrape)
  - Ref: `~/audio/sf2/top500/strings_orch/arco sul ponticello.sf2`
- [ ] `examples/instruments/tremolo_strings.ln` — Tremolo string ensemble (rapid jittery bow re-articulation, tense cinematic shimmer)
  - Ref: `~/audio/sf2/top500/strings_orch/044 Tremelo Strings.sf2`
- [ ] `examples/instruments/pizzicato_strings.ln` — Pizzicato string section (crisp short finger-pluck transient, warm woody hall decay)
  - Ref: `~/audio/sf2/top500/strings_orch/045 Pizzicato Strings.sf2`, `String_Pizzicatto.sf2`
- [ ] `examples/instruments/spiccato_strings.ln` — Spiccato string ensemble (bouncing short bowed stabs, crisp rhythmic rosin bite)
  - Ref: `~/audio/sf2/top500/strings_orch/Cuerdas (string ensemble)Spiccato.sf2`
- [ ] `examples/instruments/string_ensemble_1.ln` — Orchestral string ensemble (lush stereo unison bowed section, warm slow attack)
  - Ref: `~/audio/sf2/top500/strings_orch/048 String Ensemble 1.sf2`, `Strings_big_sus.sf2`
- [ ] `examples/instruments/string_ensemble_2.ln` — Slow / mellow string ensemble (silky ambient swells, dark high-end roll-off)
  - Ref: `~/audio/sf2/top500/strings_orch/049 String Ensemble 2.sf2`, `Big & Slow Strings 19mb.sf2`
- [ ] `examples/instruments/synth_strings_1.ln` — Analog synth strings 1 (Solina/Juno ensemble chorus, airy sawtop warmth)
  - Ref: `~/audio/sf2/top500/strings_orch/050 Synth Strings 1.sf2`
- [ ] `examples/instruments/synth_strings_2.ln` — Bright synth strings 2 (detuned bright resonant sweep, lush wide stereo field)
  - Ref: `~/audio/sf2/top500/strings_orch/051 Synth Strings 2.sf2`
- [ ] `examples/instruments/concert_harp.ln` — Concert harp (crystalline plucked attack, luminous warm midrange, ringing tail)
  - Ref: `~/audio/sf2/top500/strings_orch/046 Concert Harp.sf2`, `harp3.sf2`
- [ ] `examples/instruments/orchestra_hit.ln` — Orchestra hit (massive staccato brass/string/timpani stab with punchy reverb tail)
  - Ref: `~/audio/sf2/top500/strings_orch/055 Orchestra Hit.sf2`

## 6. Choir & Vocal (`choir_vocal`)

- [ ] `examples/instruments/choir_aahs.ln` — Mixed choir "Aahs" (multi-formant vowel filtering, detuned ensemble breath, cathedral hall)
  - Ref: `~/audio/sf2/top500/choir_vocal/052 Choir Aahs.sf2`, `Ensemble Aahs LC.sf2`
- [ ] `examples/instruments/voice_oohs.ln` — Choir "Oohs" (dark rounded vowel formants, soft airy onset, warm stereo spread)
  - Ref: `~/audio/sf2/top500/choir_vocal/053 Voice Oohs.sf2`, `Choir Dave's Male Oohs.sf2`
- [ ] `examples/instruments/synth_voice.ln` — Synth voice / vocoder pad (buzzy formant-swept synthetic choir, subtle vibrato)
  - Ref: `~/audio/sf2/top500/choir_vocal/054 Synth Voice.sf2`
- [ ] `examples/instruments/choir_pad.ln` — Atmospheric choir pad (slow evolving ethereal vocal halo, shimmering diffuse reverb)
  - Ref: `~/audio/sf2/top500/choir_vocal/091 Pad 4 (Choir).sf2`

## 7. Brass & Saxophone (`brass_sax`)

- [ ] `examples/instruments/trumpet.ln` — Solo trumpet (bright brassy blip onset, punchy filter bloom, tight lip vibrato)
  - Ref: `~/audio/sf2/top500/brass_sax/056 Trumpet.sf2`, `WestGateTrumpet-novib.sf2`
- [ ] `examples/instruments/muted_trumpet.ln` — Harmon-muted trumpet (intimate nasal buzz, tight band-pass formant, smoky jazz tone)
  - Ref: `~/audio/sf2/top500/brass_sax/059 Muted Trumpet.sf2`
- [ ] `examples/instruments/trombone.ln` — Solo trombone (warm woody brass body, smooth slide glissando, dynamic brass flare)
  - Ref: `~/audio/sf2/top500/brass_sax/057 Trombone.sf2`, `Real Trombone Sus.sf2`
- [ ] `examples/instruments/tuba.ln` — Concert tuba (deep velvety rounded brass fundamental, gentle breathy attack)
  - Ref: `~/audio/sf2/top500/brass_sax/058 Tuba.sf2`, `Real Tuba Sus.sf2`
- [ ] `examples/instruments/french_horn.ln` — French horn (noble warm rounded harmonic curve, gentle swelling onset, hall bloom)
  - Ref: `~/audio/sf2/top500/brass_sax/060 French Horn.sf2`, `French Horn Florestan.sf2`
- [ ] `examples/instruments/brass_section.ln` — Orchestral / pop brass section (layered stereo trumpets, horns & trombones with snappy swell)
  - Ref: `~/audio/sf2/top500/brass_sax/061 Brass Section.sf2`, `RolandOrchestralBrass.sf2`
- [ ] `examples/instruments/synth_brass_1.ln` — Analog synth brass 1 (classic Prophet/OB sawtooth stab with punchy resonant filter envelope)
  - Ref: `~/audio/sf2/top500/brass_sax/062 Synth Brass 1.sf2`
- [ ] `examples/instruments/synth_brass_2.ln` — Bright synth brass 2 (fast detuned Juno/CS-80 brass flare, lush stereo chorus)
  - Ref: `~/audio/sf2/top500/brass_sax/063 Synth Brass 2.sf2`
- [ ] `examples/instruments/soprano_sax.ln` — Soprano saxophone (focused bright reedy tone, singing vibrato, expressive bends)
  - Ref: `~/audio/sf2/top500/brass_sax/064 Soprano Sax.sf2`, `ClavinovaSopranoSax.sf2`
- [ ] `examples/instruments/alto_sax.ln` — Alto saxophone (bright sweet jazz reed, subtle breath chiff, expressive dynamics)
  - Ref: `~/audio/sf2/top500/brass_sax/065 Alto Sax.sf2`, `Sax Alto Express.sf2`
- [ ] `examples/instruments/tenor_sax.ln` — Tenor saxophone (warm breathy reed body, woody formant peak, velvet vibrato)
  - Ref: `~/audio/sf2/top500/brass_sax/066 Tenor Sax.sf2`, `Sax Tenor VS.sf2`
- [ ] `examples/instruments/baritone_sax.ln` — Baritone saxophone (deep growly honking reed, strong low-mid harmonics)
  - Ref: `~/audio/sf2/top500/brass_sax/067 Baritone Sax.sf2`
- [ ] `examples/instruments/english_horn.ln` — English horn (melancholic double-reed nasal formant, delicate expressive vibrato)
  - Ref: `~/audio/sf2/top500/brass_sax/069 English Horn.sf2`, `TripleS-EngHorn-P.sf2`

## 8. Woodwinds (`woodwind`)

- [ ] `examples/instruments/oboe.ln` — Orchestral oboe (piercing sweet double-reed formant, subtle nasal buzz, singing vibrato)
  - Ref: `~/audio/sf2/top500/woodwind/068 Oboe.sf2`, `Vienna Oboe.sf2`
- [ ] `examples/instruments/bassoon.ln` — Orchestral bassoon (hollow woody low double-reed, dry articulate tongue, rich upper-mid formant)
  - Ref: `~/audio/sf2/top500/woodwind/070 Bassoon.sf2`, `Vienna Bassoon.sf2`
- [ ] `examples/instruments/contrabassoon.ln` — Contrabassoon (subterranean buzzing double-reed rumble, textured low harmonics)
  - Ref: `~/audio/sf2/top500/other/Vienna Contrabassoon.sf2`
- [ ] `examples/instruments/clarinet.ln` — Clarinet (hollow odd-harmonic cylindrical bore, smooth woody attack, warm chalumeau low)
  - Ref: `~/audio/sf2/top500/woodwind/071 Clarinet.sf2`, `clarinet.uiowa_mis.sf2`
- [ ] `examples/instruments/piccolo.ln` — Piccolo (bright sparkling high flute fundamental, crisp breathy articulation)
  - Ref: `~/audio/sf2/top500/woodwind/072 Piccolo.sf2`, `Vienna Piccolo.sf2`
- [ ] `examples/instruments/concert_flute.ln` — Concert flute (pure silky sine/tri bore, delicate breath stream, delayed vibrato)
  - Ref: `~/audio/sf2/top500/woodwind/073 Flute.sf2`, `flute.uiowa_mis.sf2`
- [ ] `examples/instruments/recorder.ln` — Recorder (pure woody whistle tone, gentle chiff onset, minimal vibrato)
  - Ref: `~/audio/sf2/top500/woodwind/074 Recorder.sf2`
- [ ] `examples/instruments/pan_flute.ln` — Pan flute (airy hollow breathy pipes, soft chiffon noise attack, Andean room tail)
  - Ref: `~/audio/sf2/top500/woodwind/075 Pan Flute.sf2`, `Pan Flute Clavinova.sf2`
- [ ] `examples/instruments/shakuhachi.ln` — Shakuhachi (dramatic breathy bamboo chiff, expressive pitch scoop, hollow decay)
  - Ref: `~/audio/sf2/top500/woodwind/077 Shakuhachi.sf2`
- [ ] `examples/instruments/ocarina.ln` — Ocarina (pure round vessel-flute sine, soft breath halo, gentle vibrato)
  - Ref: `~/audio/sf2/top500/woodwind/079 Ocarina.sf2`
- [ ] `examples/instruments/harmonica.ln` — Harmonica (bright bluesy single-reed buzz, expressive pitch bend, subtle breath grit)
  - Ref: `~/audio/sf2/top500/woodwind/022 Harmonica.sf2`, `Harmonica4.sf2`
- [ ] `examples/instruments/bagpipe.ln` — Bagpipe (steady harmonic drone fifths + nasal double-reed chanter with grace-note cuts)
  - Ref: `~/audio/sf2/top500/woodwind/109 Bagpipe.sf2`, `Bagpipe Serrano Gaelic.sf2`

## 9. Synths, Leads, Pads & Bells (`synth_pad`)

- [ ] `examples/instruments/square_lead.ln` — Square / Blockhead synth lead (hollow pulse lead, snappy analog filter & glide)
  - Ref: `~/audio/sf2/top500/synth_pad/080 Blockhead Lead.sf2`
- [ ] `examples/instruments/saw_lead_cs80.ln` — CS-80 sawtooth lead (lush expressive dual-saw with ring/vibrato warmth & portamento)
  - Ref: `~/audio/sf2/top500/synth_pad/081 CS80 Lead 2.sf2`
- [ ] `examples/instruments/calliope_lead.ln` — Airy / Calliope flute-synth lead (breathy detuned harmonic lead, dreamy delay)
  - Ref: `~/audio/sf2/top500/synth_pad/082 Aisle 5 Lead.sf2`, `Air_Lead_SEC.sf2`
- [ ] `examples/instruments/chiff_lead.ln` — Chiff / Insect synth lead (metallic transient blip into modulated harmonic body)
  - Ref: `~/audio/sf2/top500/synth_pad/083 Insect Lead.sf2`
- [ ] `examples/instruments/charang_lead.ln` — Distorted / Planetary synth lead (gritty hard-sync/overdriven lead with biting harmonics)
  - Ref: `~/audio/sf2/top500/synth_pad/084 Planetary Lead.sf2`, `MVS-PolySync.sf2`
- [ ] `examples/instruments/voice_lead.ln` — Organic vocal synth lead (formant-colored expressive monophonic lead)
  - Ref: `~/audio/sf2/top500/synth_pad/085 Organic Lead.sf2`
- [ ] `examples/instruments/fifths_lead.ln` — Fifths lead (detuned power-fifth oscillators with lush stereo unison & delay)
  - Ref: `~/audio/sf2/top500/synth_pad/086 Cadabre Lead.sf2`, `Lead Fifths.sf2`
- [ ] `examples/instruments/bass_and_lead.ln` — Bass + lead synth (punchy sub anchor paired with bright cutting lead top)
  - Ref: `~/audio/sf2/top500/synth_pad/087 Antennae Lead.sf2`
- [ ] `examples/instruments/pad_new_age.ln` — New Age pad (D-50 style warm analog pad layered with sparkling bell attack)
  - Ref: `~/audio/sf2/top500/synth_pad/088 Pad 1 (New Age).sf2`
- [ ] `examples/instruments/pad_warm.ln` — Warm analog pad (slow detuned saws/tris through silky low-pass, wide gentle chorus)
  - Ref: `~/audio/sf2/top500/synth_pad/089 Pad 2 (Warm).sf2`, `FS1R OB pad.sf2`
- [ ] `examples/instruments/pad_polysynth.ln` — Polysynth pad (brassy detuned poly-saw stab swelling into lush stereo spread)
  - Ref: `~/audio/sf2/top500/synth_pad/090 Pad 3 (Polysynth).sf2`, `JV-2080 v10 Poly Saw.sf2`
- [ ] `examples/instruments/pad_bowed.ln` — Bowed glass pad (crystalline slowly evolving harmonic shimmer with subtle pitch drift)
  - Ref: `~/audio/sf2/top500/synth_pad/092 Pad 5 (Bowed).sf2`
- [ ] `examples/instruments/pad_metallic.ln` — Metallic FM pad (inharmonic FM/ringmod partials morphing slowly through resonant filters)
  - Ref: `~/audio/sf2/top500/synth_pad/093 Pad 6 (Metallic).sf2`
- [ ] `examples/instruments/pad_halo.ln` — Halo pad (ethereal octave-shifted choral bell haze, vast Dattorro tail)
  - Ref: `~/audio/sf2/top500/synth_pad/094 Pad 7 (Halo).sf2`
- [ ] `examples/instruments/pad_sweep.ln` — Sweep pad (slow resonant band/low-pass filter sweep across thick unison saws)
  - Ref: `~/audio/sf2/top500/synth_pad/095 Pad 8 (Sweep).sf2`
- [ ] `examples/instruments/trance_supersaw.ln` — Trance supersaw / phased pad (wide high-unison detuned saws with phaser & delay)
  - Ref: `~/audio/sf2/top500/synth_pad/JV-2080 v10 TrancePhazin.sf2`, `cs_c_trance.sf2`
- [ ] `examples/instruments/tubular_bells.ln` — Tubular bells / chimes (complex inharmonic metallic FM partials, long shimmering decay)
  - Ref: `~/audio/sf2/top500/synth_pad/014 Tubular Bells.sf2`, `Tubular Bells (Studio Works 2007).sf2`
- [ ] `examples/instruments/tinker_bell.ln` — Tinker bell (tiny sparkling high metallic strikes, bright crystalline ping)
  - Ref: `~/audio/sf2/top500/synth_pad/112 Tinker Bell.sf2`
- [ ] `examples/instruments/agogo_bells.ln` — Agogo bells (dual-pitch dry cowbell/metal clink, crisp rhythmic attack)
  - Ref: `~/audio/sf2/top500/synth_pad/113 Agogo Bells.sf2`

## 10. Drums & Percussion (`drums_perc`)

- [ ] `examples/instruments/acoustic_drum_kit.ln` — Acoustic studio drum kit (kick, snare, hats, toms, crash, ride with realistic velocity & room)
  - Ref: `~/audio/sf2/top500/drums_perc/Studio Kit.sf2`, `NS Kit 7 Free.sf2`
- [ ] `examples/instruments/jazz_brush_kit.ln` — Jazz brushed drum kit (soft feathered kick, brush snare swish/tap, warm dark ride, foot hat)
  - Ref: `~/audio/sf2/top500/drums_perc/maestro_brush_kit.sf2`, `complete jazz kit.sf2`
- [ ] `examples/instruments/rock_drum_kit.ln` — Punchy rock drum kit (tight compressed kick, cracking roomy snare, bright cymbals)
  - Ref: `~/audio/sf2/top500/drums_perc/Maestro Rock Kit.sf2`, `TL Power Set 1.sf2`
- [ ] `examples/instruments/timpani.ln` — Concert timpani (pitched resonant kettle-drum fundamental + inharmonic membrane modes, soft mallet roll)
  - Ref: `~/audio/sf2/top500/drums_perc/047 Timpani.sf2`, `Douglas Concert Timpani.sf2`
- [ ] `examples/instruments/steel_drum.ln` — Steel drum / pan (bright warm harmonic island ping, gentle pitch bloom, resonant pan shimmer)
  - Ref: `~/audio/sf2/top500/drums_perc/114 Steel Drum.sf2`
- [ ] `examples/instruments/taiko_drums.ln` — Taiko drums (massive woody stick crack into subterranean booming drum skin)
  - Ref: `~/audio/sf2/top500/drums_perc/116 Taiko Drums.sf2`
- [ ] `examples/instruments/melodic_toms.ln` — Melodic acoustic toms (pitched resonant drum shells, clear stick attack, decaying pitch drop)
  - Ref: `~/audio/sf2/top500/drums_perc/117 Melodic Toms.sf2`, `Toms 16 layer.sf2`
- [ ] `examples/instruments/synth_toms.ln` — Synth / Simmons toms (iconic 80s electronic pitch-swept tom hits with noise snap)
  - Ref: `~/audio/sf2/top500/drums_perc/118 Synth Toms.sf2`
- [ ] `examples/instruments/reverse_cymbal.ln` — Reverse cymbal swell (slow ease-in metallic shimmer rising abruptly to silence)
  - Ref: `~/audio/sf2/top500/drums_perc/119 Reverse Cymbal.sf2`
- [ ] `examples/instruments/cymbals_and_chimes.ln` — Orchestral cymbals, bells & chimes (crash, suspended swell, wind chimes)
  - Ref: `~/audio/sf2/top500/drums_perc/Cymbals, Bells & Chimes.sf2`, `PhH_Chimes_SEC.sf2`
- [ ] `examples/instruments/latin_percussion.ln` — Latin percussion kit (congas, bongos, timbales, clave, shaker, cowbell)
  - Ref: `~/audio/sf2/top500/drums_perc/Drum Kit Latin Pop.sf2`, `Freeztar-Brazil Kit.sf2`

## 11. World & Folk (`world`)

- [ ] `examples/instruments/sitar.ln` — Sitar (metallic buzzing jawari bridge harmonics, expressive pitch bends, sympathetic drone)
  - Ref: `~/audio/sf2/top500/world/104 Sitar.sf2`
- [ ] `examples/instruments/shamisen.ln` — Shamisen (snappy plectrum skin-slap transient, crisp dry buzzy plucked tone)
  - Ref: `~/audio/sf2/top500/world/106 Shamisen.sf2`
- [ ] `examples/instruments/koto.ln` — Koto (delicate silk-string pluck, bright resonant wooden body, subtle pitch bend)
  - Ref: `~/audio/sf2/top500/world/107 Koto.sf2`
- [ ] `examples/instruments/kalimba.ln` — Kalimba / thumb piano (pure warm wooden tine fundamental, soft nail click, short ringing overtone)
  - Ref: `~/audio/sf2/top500/world/108 Kalimba.sf2`
- [ ] `examples/instruments/erhu.ln` — Erhu (expressive singing two-string bowed voice, vocal-like formants, wide slides & vibrato)
  - Ref: `~/audio/sf2/top500/world/Chinese Orchestra Er Hu.sf2`, `ERHU VLN C F.sf2`
- [ ] `examples/instruments/celtic_harp.ln` — Celtic lever harp (intimate woody folk pluck, warm clear harmonics, gentle hall decay)
  - Ref: `~/audio/sf2/top500/world/Harp Celtic.sf2`

## 12. Mallets, Ethnic & Vintage Synth Gems (`other`)

- [ ] `examples/instruments/celeste.ln` — Celeste / celesta (pure dreamy bell-like felt hammer on steel bar, gentle sparkle)
  - Ref: `~/audio/sf2/top500/other/008 Celeste.sf2`
- [ ] `examples/instruments/music_box.ln` — Music box (delicate high metallic tine ping, subtle mechanical click, airy decay)
  - Ref: `~/audio/sf2/top500/other/010 Music Box.sf2`
- [ ] `examples/instruments/fiddle.ln` — Folk fiddle (bright raw rosin bite, lively bowing, brisk double-stops & grace cuts)
  - Ref: `~/audio/sf2/top500/other/110 Fiddle.sf2`
- [ ] `examples/instruments/darbuka.ln` — Darbuka / goblet drum (deep resonant "doum", sharp metallic rim "tek", quick finger rolls)
  - Ref: `~/audio/sf2/top500/other/Darbuka.sf2`
- [ ] `examples/instruments/wood_sticks.ln` — Wood sticks / claves (dry resonant hardwood click, tight band-pass modes)
  - Ref: `~/audio/sf2/top500/other/Wood Sticks.sf2`
- [ ] `examples/instruments/microwave_xt_pad.ln` — Wavetable-style evolving pad (inspired by Waldorf Microwave XT: stepped/metallic spectral motion)
  - Ref: `~/audio/sf2/top500/other/MicrowaveXT_Morning_SKY.sf2`, `MicrowaveXT_Space_Age_SKY.sf2`
- [ ] `examples/instruments/xpander_filter_synth.ln` — Oberheim Xpander-style resonant filter synth (lush analog filter sweep & punchy modulation)
  - Ref: `~/audio/sf2/top500/other/Xpander_ClassicFilter_SKY.sf2`, `Xpander_Dynamite_SKY.sf2`

## 13. GM-Bank Extras & Sound Effects (from `gm_bank` / FluidR3 GM)

Instruments & FX present in the GM banks (`FluidR3 GM.sf2`, `SGM-V2 Beta`, `Titanic 200 GS`) not already covered above:

- [ ] `examples/instruments/glockenspiel.ln` — Glockenspiel (GM 009: crystalline high steel bars, very pure overtone ping)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 9)
- [ ] `examples/instruments/vibraphone.ln` — Vibraphone (GM 011: warm metallic bars, motor tremolo, silky bowed/mallet sustain)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 11)
- [ ] `examples/instruments/marimba.ln` — Marimba (GM 012: warm woody resonant rosewood bars, soft yarn mallet thump)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 12)
- [ ] `examples/instruments/xylophone.ln` — Xylophone (GM 013: bright brittle wooden crack, very fast ringing decay)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 13)
- [ ] `examples/instruments/dulcimer.ln` — Hammered dulcimer (GM 015: shimmering struck-string chorus, bright woody attack)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 15)
- [ ] `examples/instruments/synth_fx_rain_ice.ln` — FX 1 (Rain) & FX 2 (Soundtrack) / FX 3 (Crystal) textures (GM 096–098)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 96–98)
- [ ] `examples/instruments/synth_fx_atmosphere.ln` — FX 4 (Atmosphere), FX 5 (Brightness), FX 6 (Goblins) (GM 099–101)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 99–101)
- [ ] `examples/instruments/synth_fx_echoes_scifi.ln` — FX 7 (Echoes) & FX 8 (Sci-Fi) (GM 102–103)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 102–103)
- [ ] `examples/instruments/sfx_ambient_nature.ln` — Nature & acoustic SFX: Seashore, Bird Tweet, Breath Noise (GM 121–123)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 121–123)
- [ ] `examples/instruments/sfx_mechanical_hits.ln` — Mechanical & dramatic SFX: Telephone, Helicopter, Applause, Gunshot (GM 124–127)
  - Ref: `~/audio/sf2/top500/gm_bank/FluidR3 GM.sf2` (Bank 0, Prog 124–127)
