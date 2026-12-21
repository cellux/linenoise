# Rebuilding Underworld’s “Dark & Long” one layer at a time

[Open the score](dark_and_long.ln) · [Linenoise manual](../README.md) · [The Fallout walkthrough](fallout.md)

Listen to the first four seconds of `Underworld_-_Dark_&_Long_01.flac`. There’s a thump you can tap your foot to, a much faster low pulse, and something like a string section swelling in and out. Try following just the strings. When they pull back, you can still hear their pitch through the gaps.

That last detail gave me trouble. In an early version I had the chord changes and a recognisable rhythm, yet the strings sounded like separate stabs. I needed to understand what **kept playing** between the attacks. This guide shows how I worked that out and how you can hear each choice for yourself.

## Get a version you can take apart

I used Python to inspect the recording, then wrote the notes, instruments and mix in Linenoise. Each time I changed the score I compiled it to audio again and compared the two recordings. All the audio in the finished WAV comes from the score. You can play it without the original FLAC, Python or any extra instrument packs.

Run these commands from the repository root. Start at a comfortable low volume.

```sh
cargo build --release
./target/release/lnc examples/dark_and_long.ln -o /tmp/dark_and_long.wav
cp examples/dark_and_long.ln /tmp/dark-study.ln
./target/release/lnc /tmp/dark-study.ln --watch
```

Open `/tmp/dark-study.ln` in your editor. The last command waits for you to change and save the copy, then plays it. Ctrl-C stops it. The WAV in `/tmp` gives you an unchanged version to compare against.

At the bottom of the score each line starting with `:` plays a part. Put `#` at the start of a line to mute it. Remove the `#` to bring it back. Keep the lines together because a blank line starts another section. **Always leave the line beginning `: step=32b` active.** It supplies the volume curve for the whole loop. I'll explain why at the end.

## 1. Find the repeat inside the repeat

A beat is one steady foot tap. Here four beats make a bar. I counted 32 regular kicks in the file, giving eight bars. The file holds 649,903 frames at 44,100 frames per second. Each frame contains a left and a right speaker value.

If the instrument names are new, listen for a deep thump **(kick)**, a sharp smack **(clap)** and a metallic “tss” **(hi-hat)**. The names `reed`, `veil` and `wood` are my descriptions of sounds I wanted to make. I can't tell which instruments Underworld actually used from this recording alone.

| What I wanted | How I got it | Result |
| --- | --- | ---: |
| Length | 649,903 ÷ 44,100 | 14.73703 seconds |
| Tempo in beats per minute | 32 × 60 ÷ length in seconds | 130.284057775 BPM |
| One beat | Length ÷ 32 | 460.53 ms |
| One sixteenth note | One beat ÷ 4 | 115.13 ms |
| One two-bar phrase | Eight beats | 3.68426 seconds |

A **phrase** is a group of notes you recognise as a unit. Start the recording at 0, 3.68, 7.37 and 11.05 seconds. You can hear substantially the same chord movement four times. That gave me four chances to study each moment. It also helped me spot events that happened only once, like the little liquid pop just before halfway.

Here is my listening map. Each group is one foot tap. Each character is a sixteenth, which the score calls `step=1/4b`. `X` means a start, `-` means keep holding and `.` means no new note.

```text
beat          1    2    3    4      5    6    7    8
kick          X... X... X... X... | X... X... X... X...
clap          .... X... .... X... | .... X... .... X...
open hat      ..X. ..X. ..X. ..X. | ..X. ..X. ..X. ..X.
reedy bass    .X.X -.X. .X.X -.X. | .X.X -.X. .X.X -.X.
bowed chord   X--- -... X--- -.X- | ---- .... .... ....
last chord    .... .... .... .... | .... .... X--- ----
```

Say “one e and a” over the four characters of the first beat. The kick lands on “one”, the open hat on “and”, and the reedy bass answers on “e” and “a”. Putting emphasis between the main beats is called **syncopation**. A lot of the apparent speed comes from the parts taking turns.

## 2. Hear the chord change before designing the sound

A **chord** is a group of notes played together. In `G3`, G is the note and 3 says which octave to play it in. Going from G3 to G4 doubles the vibration rate and sounds like a higher version of the same note. `F#4` is F sharp, one piano key above F4 when you count the black keys too. The distance between neighbouring keys is a **semitone**.

I looked at a spectrogram, a picture showing which frequencies are strong at each moment. A frequency of 200 Hz means 200 vibrations per second. I compared the start of each phrase with its last two beats. Several pitches stayed near 200 and 225 Hz. A strong line near 267 Hz faded and one around 301 Hz became much stronger. There was movement higher up around 337 and 377–381 Hz too.

One instrument makes several frequencies at once. For example, 337 Hz could also be the upper part of a bass sound near 168 Hz. I treated these peaks as clues and played combinations of notes against the recording. Here is the simplified chord movement I settled on.

| During the phrase | Notes that stay | Notes above them |
| --- | --- | --- |
| First six beats | G3, A3 | C4, E4 |
| Last two beats | G3, A3 | D4, F#4 |

The recording sits a little higher than standard tuning. C4 is normally about 262 Hz. Raising it by 0.35 of a semitone puts it near 267 Hz. This is what `transpose=0.35` does to the whole chord.

**Try a six-line score.** Save this as `/tmp/chords.ln` and run `./target/release/lnc /tmp/chords.ln`. This stripped-down listening example holds each chord steadily so you can pick out the change at about 2.76 seconds.

```text
sr=44100 ch=2 bpm=130.284057775
&notes: [G3,A3,C4,E4 G3,A3,D4,F#4]
&span: [6b 2b]
~bow: env attack=44ms:s release=12ms:s

: osc wave=tri pitch=&notes transpose=0.35 step=&span dur=&span-12ms amp=0.12*~bow
```

Commas join notes into a chord. The space in `&notes` separates the two chords. `&span` gives the first six beats and the second two beats. The triangle wave (`tri`) is a soft, slightly buzzy tone. `~bow` turns it up gradually over 44 milliseconds and down over 12 milliseconds. `dur=&span-12ms` releases the key just early enough to fit that fade.

Play it again with `&notes: [C4,E4 D4,F#4]`. Now try `&notes: [G3,A3 G3,A3]`. You'll hear exactly which pair creates the sense of lift. The full score adds rhythm to the same idea.

## 3. Give the strings movement and continuity

In the working copy, leave only the `: step=32b` line and the three `: strings` lines active. Save and listen. Add both `: veil` lines, save again, then add `: shimmer`. Concentrate on the gap just before the second strong chord at 0.92 seconds.

| Part | Its job | Where to find it |
| --- | --- | --- |
| `strings` | Gives each swell a clear start and a fading tail | `&bed` plays the lower pair and `&top` the higher pair |
| `veil` | Holds a quieter pitch through the gaps | `&smooth` and `&change` follow the six-beat and two-beat spans |
| `shimmer` | Leaves a faint bright sound hanging above both chords | One higher chord with a repeating echo |

The first two main swells start on steps 0 and 8. The third arrives early on step 14, before the next bar. In a pitch list a dash holds a note across the next step without striking it again. Count the dashes in `&bed`. The third swell reaches right across the bar line. The final chord change in each phrase is the **turnaround**, the part that leads your ear back to the start.

### What makes the main layer sound like strings?

An **oscillator** produces a repeating wave. A sawtooth wave has many bright overtones, the frequencies above the main pitch. One saw by itself can sound like a buzzer. A section of players has many slightly different pitches and starts.

I mixed two saws with a triangle, then made small changes at several speeds. Try these edits **one at a time**, undoing each before the next.

- **Pitch spread.** Set the three `detune=` values inside `strings:` to 0. Each normally splits its oscillator into two slightly different pitches. With less spread the chord feels more focused. Listen for the slow pulsing that happens when near-identical pitches drift in and out of alignment.
- **Brightness.** Replace the long `filter` line inside `strings:` with `filter type=lp12 freq=1500 q=0.76`. A low-pass filter reduces high frequencies. The original `~bloom` opens it as the note starts, so the sound gets brighter as it grows. A fixed cutoff removes that movement.
- **Ensemble.** Comment out the `chorus` and `diffuse` lines inside `strings:`. Chorus mixes in copies whose delay changes slightly over time. Diffusion spreads sharp details over many nearby moments. Listen for what happens to the size of the section.

An **envelope** follows a note's life. An **LFO**, short for low-frequency oscillator, is a slowly moving control. Think of a hand turning a knob back and forth. `~bow` is an envelope. `~sweep` is an LFO that takes an entire two-bar phrase to go round once. `~swim` moves in smooth, irregular curves. `sync=key` starts a control afresh on a note, while `sync=free` follows a clock that keeps running across notes.

### What changed after the first render?

The early main envelope had a 13 ms attack and a 98 ms release. **Attack** is the time to rise when you press the key. **Release** is the fade after you let go. The **gate** is the time you keep the key pressed, set by `dur`. I ended the gate early to fit that release inside the note. With no quieter layer underneath, each gap sounded hollow.

The final bow takes 44 ms to rise and normally has a 331 ms release. I let the tails overlap and added the sustained layers. For the last two beats, `&turn.chord` gives the chord its own gate and a short 12 ms release. It stays strong until just before the phrase repeats.

I checked the change by measuring the middle frequencies from 300 to 840 Hz at five quiet steps in every two-bar phrase. I averaged the four repeats. Higher numbers mean more sound there. The optional lab below explains the units.

| Sixteenth, counting from 0 | Recording | Early score | Finished score |
| ---: | ---: | ---: | ---: |
| 5 | 39.1 | 20.7 | 43.9 |
| 7 | 36.0 | 19.8 | 39.3 |
| 13 | 40.8 | 18.9 | 43.8 |
| 21 | 39.6 | 18.2 | 36.0 |
| 23 | 40.4 | 21.6 | 37.0 |

The early version had about half the signal strength in those gaps. Turning up the entire string part would also have made the loud notes louder. Giving the quiet moments their own layer let me adjust them independently. Several edits contributed to the final numbers, and this frequency range also contains some percussion and bass.

## 4. Make the low end move

Keep the `: step=32b` line. Start with `: kick` alone, then add the two `: low` lines, `: pulsebass` and finally `: reed`. Each addition should give you a new rhythm to follow.

**Kick.** To hear the common shape of the 32 thumps, I lined them up and averaged their waveforms. The part that repeats in the same position stays strong. Unrelated sounds tend to cancel. A clap or bass note that regularly coincides with a kick can survive too, so I checked different beats separately.

For alignment, I took a short piece around one kick and slid it a few milliseconds past each other kick, looking for the closest match. This technique is called **cross-correlation**. The resulting `&kick` values delay individual hits by roughly 2–7 ms. The oscillator already has its frequency in Hz, leaving `$pitch` available to carry that delay.

The kick starts near 275 Hz, drops through 107 Hz around 40 ms and settles near 50 Hz. Two falling envelopes, `~drop` and `~knock`, control this sweep. The first noise burst gives it a knock and a higher burst gives it a click. [Fallout](fallout.md) explains how to work out a kick curve in more detail.

**Bass.** Around 56, 112 and 168 Hz I could hear and measure activity with different rhythms. These are close to a frequency and its first two multiples. They could plausibly belong to one instrument. Splitting them up gave me independent control of when each pitch came forward.

- `low` adds short deep notes at 55.9 Hz. A second use of the same instrument adds 42.1 Hz accents near the change of chord.
- `pulsebass` plays a triangle near 112 Hz with a higher tone around 224 Hz. `&bass` changes the strength on every sixteenth. Change `amp=&bass` on this line to `amp=0.5` and listen to how the groove changes when every pulse has equal weight.
- `reed` has a strong tone near 168 Hz and a set of higher whistles. The slightly buzzy attack makes it easy to follow on small speakers. `&reed` controls the rhythm and `&rv` controls the accents. A 12 ms delay makes the attacks sit just behind the grid.

In compact lists the digits run from 0 to 9 and then a to z. When a list controls amplitude, `z` means full strength, `0` means silence and `p` means 25/35. In the pitch list `.1.1 -.1.`, the `1` simply triggers the fixed-frequency reed and `-` keeps the previous note held.

## 5. Find the little hits that make the pattern distinctive

Bring back the clap and hats first. The clap on beats two and four has a short, thick centre and a brighter noisy tail. I gave them separate volume curves, `~palm` and `~wire`. That let me lengthen the hiss without making the whole clap louder.

The **open hat** is the longer metallic “tss” halfway between kicks. The **closed hat** is the shorter tick that fills in around it. My first open hat was mostly filtered noise. The reference had a pitched tang that changed from hit to hit. Look for this pair of lines in different parts of the score.

```text
&ring: ..6. ..z. ..6. ..z.
osc freq=1068+65*~ping amp=0.085*~tap*&ring | add
```

The list alternates between 6/35 and 35/35 strength for just that ringing tone. Try `&ring: ..z. ..z. ..z. ..z.` and listen for the repeating accent disappearing even though there's now more metal overall.

**Wood taps.** The short hollow sound comes from two tones near 477 and 1,023 Hz plus filtered noise. I originally put a tap just before bars three and seven. Comparing the repeated phrases showed it belonged on their first beat. That's a whole sixteenth of movement. On a smaller scale, `4` and `k` in `&wood` put individual taps 4 and 20 milliseconds late. Here the digits are read as plain numbers because the list supplies delay through the pitch input.

**Liquid pops.** Solo both `: bubble` lines with the `: step=32b` line. Expect several seconds of silence. Listen around **7.27 s** and **14.51 s**. I mixed noise through a narrow filter with a whistle that rises from 936 to 1,094 Hz over 55 ms. A comb filter adds a very short repeating reflection. Try commenting out `comb` and then separately changing `936+~lift*158` to `936` to hear which part gives it the little upward flick.

The first pop uses step 63 plus 20 ms. The trailing `. ||` in `&pop` holds a rest after that event so the pattern can't cycle back to the pop. The second uses a different clock, step 63 of a list moving at half-beat intervals, plus 3 ms. It is quieter and has no separate repeating delay.

## 6. Put the sounds in a room and check the loop point

Restore the full score. A **bus** gathers several sounds so they can share an effect. For example, `>>@drums` sends the hat through a short drum room. `>@room*0.52` sends a quieter copy to the longer room as well. **Reverb** is the overlapping reflections that linger after a sound. Too much of it blurs the rhythm. I kept the deep kick out of the long room and filtered low frequencies out of the room return.

The first version sounded narrow. At `@master` I separated what the two speakers have in common from their difference. I added a small, diffused copy of the frequencies above about 510 Hz to the difference and recombined the channels. Try changing `gain level=0.112` there to `gain level=0` and compare on headphones. **Stereo width** is how far the sound appears to spread between the speakers.

A loop can have exactly the right tempo and still finish late. The early render ran 1,979 frames long, about 45 ms. In another pass a closed-hat envelope lasted 128 ms in a 115 ms step. Even a nearly silent ending can keep a voice alive. I checked the final notes and effect tails, then measured the WAV again. `tail=0s` on a bus stops that bus adding extra time after its input ends.

That first command I asked you to keep sends a short fade-in and fade-out curve to `@seam`. At the end of `@master`, `@seam | mul` multiplies the whole mix by that curve. The edges reach zero, avoiding a sudden jump when playback wraps. The fade takes only 0.8 ms at the start and 3 ms at the end. Play the WAV on repeat and listen through the join.

My final check gave 649,903 frames in both files and an overall RMS difference of about 0.02 dB. **RMS** measures typical signal strength. **Decibels** (dB) express a ratio, so 0 dB difference means equal levels. A close level match helps you judge tone without favouring the louder version. The strings still sound a little more synthetic to me, particularly as the chord opens up.

## Optional lab — measure the gaps yourself

This short Python example needs NumPy and SoundFile. Save it as `/tmp/gaps.py`. If you used the render command at the top, change the last line to `gaps("/tmp/dark_and_long.wav")`. From the directory containing the FLAC, run `python /tmp/gaps.py` or, with `uv`, `uv run --with numpy --with soundfile /tmp/gaps.py`.

This reproduces the recording and finished columns of the table. To approximate the earlier problem, mute `veil` and `shimmer`, render your copy to a different file and run the same check. Other settings changed too, so expect different numbers from the early column.

```python
import numpy as np
import soundfile as sf

def gaps(path):
    x, sr = sf.read(path)
    y = x[:649903].mean(axis=1)  # Compare exactly eight bars.
    f = np.fft.rfftfreq(len(y), 1 / sr)
    spectrum = np.fft.rfft(y)
    spectrum[(f < 300) | (f >= 840)] = 0
    mid = np.fft.irfft(spectrum, n=len(y))
    edges = np.rint(np.linspace(0, len(y), 129)).astype(int)
    levels = [np.sqrt(np.mean(mid[a:b] ** 2))
              for a, b in zip(edges, edges[1:])]
    phrase = np.array(levels).reshape(4, 32).mean(axis=0)
    print(path, (1000 * phrase[[5, 7, 13, 21, 23]]).round(1))

gaps("Underworld_-_Dark_&_Long_01.flac")
gaps("dark_and_long.wav")
```

The first average combines the speakers into one signal. The FFT separates it into frequencies, we keep the range of interest, then the inverse FFT turns it back into a waveform. Each of the 128 sixteenths gets one RMS reading. Squaring before averaging keeps the positive and negative swings of the waveform from cancelling each other. The square root returns the result to the original units. Multiplying by 1,000 just makes small readings easier to read.

The useful part is deciding **where to measure**. If the hats seem weak, try 5,000–12,000 Hz and steps 2, 6, 10 and 14. If the loop feels empty, listen just after a loud sound ends. Choose one difference you can describe, change one setting, then play the same two seconds again. That's the process I used to get from a recognisable beat to the finished loop.

## A starting routine for your own loop

1. **Tap and count.** Find the repeated section and count its beats. Use the recording length to calculate the tempo. Check that the last hit lines up as well as the first.
2. **Make three listening passes.** Tap the thumps, hum the low notes, then sing the highest moving part. Write dots and crosses on a grid for each pass. Slow playback can help with fast hits. Check pitch at normal speed if slowing down also lowers the notes.
3. **Write a rough score.** A falling sine for the kick, a triangle for the pitched parts and short bursts of noise for the hats are enough to test the rhythm. If you recognise the phrase with plain sounds, the musical structure is working.
4. **Listen to starts, middles and endings separately.** A weak start suggests a change to the attack or a small click. A thin middle suggests missing overtones or another held note. A crowded ending suggests shorter releases or less reverb.
5. **Compare at similar volume.** Alternate a short passage of the recording with your render. Say what's different out loud before editing. “The second chord dies before the clap” gives you a place to look and a change to try.
6. **Play the join several times.** Check the length, listen for a click and notice whether the pulse keeps moving when the file restarts.
