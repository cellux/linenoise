# Rebuilding Ground Zero’s “Fallout” by ear and by measurement

[Open the score](fallout.ln) · [Linenoise manual](../README.md) · [Next lesson, Dark & Long](dark_and_long.md)

Play the original and tap a steady **one, two, three, four**. Now keep tapping and try to hum the low *bwumm … ba … ba* underneath. The first hum starts right on a thump. The other two start between thumps. That overlap is the puzzle that unlocked this loop for me.

The **kick** is the low impact you tap along to. The **bass** is the low part you can hum. The **hi-hat** is a pair of metal cymbals that makes a short tick or a longer splash. The **clap** is the sharp smack on two and four. Those names describe the jobs I heard in the recording. We can make all four with a few kinds of waves and noise.

If this is your first time making music, start here. You can do all the listening exercises with the score and `lnc`. The last section shows how I got numbers out of the recording if you want to try that too.

## Set up a listening experiment

I used the supplied `Ground_Zero_-_Fallout_01.flac` as a **reference**, the recording I kept returning to. I used Python to measure the recording and listened to successive renders. A **render** is the sound file the compiler makes from the score. Every sound in this render comes from Linenoise. The FLAC is never loaded by the score.

From the repository root, build once, listen once, then make a working copy.

```sh
cargo build --release
./target/release/lnc examples/fallout.ln
cp examples/fallout.ln /tmp/fallout-study.ln
./target/release/lnc /tmp/fallout-study.ln --watch
```

Open `/tmp/fallout-study.ln` in your editor. Watch mode waits for a change, then plays after each save. Press Ctrl-C to stop. Start with the volume low, especially on headphones. To keep a WAV for comparison, run this separately.

```sh
./target/release/lnc examples/fallout.ln -o /tmp/fallout.wav
```

**Your first mix.** Scroll to the bottom. Each line starting with `:` plays one part. Put `#` in front of every one of those lines except `: kick`. Save. Now bring back `: pedal`, save again, then bring back both `: pluck` lines. Keep the lines together. A blank line starts a new section that plays *after* the previous one.

Listen to how the first kick seems to grow a pitched tail when you unmute the pedal. You have just heard two instruments doing the job your ear might have assigned to one. This is the most useful experiment in the whole score.

## 1. Make a clock from the recording

A **beat** is one tap of your foot. Four beats make one **bar** here. I counted 16 kicks in four bars. I checked the spacing by looking for repeated bursts of low-frequency energy. A waveform by itself can be misleading here because a loud bass note looks big too.

The file contains 310,034 stereo **frames**. A frame is one instant with a number for the left speaker and another for the right. At 44,100 frames per second the arithmetic is

```text
length             310034 / 44100          = 7.030249 seconds
beats per minute   16 × 60 / 7.030249…     = 136.552765 BPM
one beat           7.030249… / 16          = 439.39 ms
one quarter-beat   439.39… / 4             = 109.85 ms
```

A millisecond (ms) is a thousandth of a second. I carried the extra decimals in the tempo so that the render would end at the same frame as the recording. If you're sketching this by ear, start at 136.55.

The header says `step=1/4b`. Here `b` means a beat. Four of these steps fit in one beat, and sixteen fit in a bar, so musicians call each step a **sixteenth note**. Say “one e and a, two e and a” evenly. Each syllable is one column below.

```text
count       1 e & a   2 e & a   3 e & a   4 e & a
kick        X . . .   X . . .   X . . .   X . . .
held bass   X . . .   . . . .   X . . .   . . . .
pluck       . . . X   . . X .   . . . X   . . X .
hat         . . X .   . . X .   . . X .   . . X .
clap        . . . .   X . . .   . . . .   X . . .
```

This is a listening map, with `X` for a new sound and `.` for no new attack. A sound can keep ringing across the dots. Notice how the second pluck lands with the hat. If you have trouble hearing it, mute the hat again.

### How to read the score from the bottom up

Take `: kick pitch=&kick step=1b dur=220ms amp=&punch`.

- `kick` calls the recipe under `kick:`. An **instrument** is just such a recipe.
- `step=1b` schedules a new event every beat. `dur=220ms` says how long its key is held. Spacing and duration are independent. Some sounds keep ringing after the key is released.
- `&kick` and `&punch` are lists of values, one per event. Short lists repeat to fill the pattern. `&punch` cycles through four strengths, while `&kick` has 16 timings.
- Inside the recipe, `$amp` and `$pitch` read the current values. A name starting with `~` is a value that changes *during* a sound.

I set `step=2b` for the held bass and `step=1/2b` for the hats. Each list has its own clock. Count the steps and check the clock whenever a pattern seems twice as fast as you expected.

## 2. Separate the kick from the bass

I looked at the reference in two ways. A **waveform** shows the speaker motion over time. A **spectrogram** shows time from left to right and frequency from bottom to top, with stronger sounds brighter. Frequency in hertz (Hz) counts cycles per second. A 60 Hz vibration gives a deep hum. A 6,000 Hz vibration gives a high whistle.

In the low part of the spectrogram I looked for a line that swoops down every beat and lines that stay nearly level. Those are clues to the kick and the bass respectively. I also split the sound into frequency ranges and measured how strong each was in short slices. This made a quiet hiss easy to see even while a huge kick was playing.

| Range I inspected | What I listened for |
| --- | --- |
| 25–110 Hz | The changing pitch of the thump and the bottom of the bass |
| 110–400 Hz | The pitched buzz above the bass |
| 400–1,500 Hz | A knock or a pick hitting a string |
| 1,500–5,000 Hz | The slap of the clap and the attacks of notes |
| 5,000–18,000 Hz | The splash at the start and the ticking metal sounds |

These ranges overlap musically. A single instrument can appear in all five. **Look for a moment when the sound you want has less competition.** I picked beats two and four for the kick. They have a clap, but the held bass starts on one and three. A low-pass filter, which turns down high frequencies, gets most of the clap out of the way.

### A kick is a very fast downward tune

An **oscillator** repeats a waveform. Linenoise's default sine wave is a smooth, pure tone. An **envelope** is a little timeline for a knob. Here two envelopes turn the oscillator's frequency down at different speeds.

```text
~bend: env decay=177.15ms:exp
~snap: env decay=44ms:exp
```

The oscillator in `kick:` reads both.

```text
osc freq=58.061+200.146*~bend+48.322*~snap phase=0.091
```

Both envelopes start at 1 and fall to 0. The `:exp` curve makes most of the change early. Add the three numbers at the start and you get 306.5 Hz. About 40 ms later the formula gives 122 Hz, at 100 ms it gives 69 Hz, and the tail settles at 58 Hz. This happens so quickly that you hear a thump.

**Try it.** Solo the kick, meaning mute everything else. Replace just the first oscillator line with `osc freq=58.061 phase=0.091`. Leave the other lines alone. You'll hear how much of the attack survives in the little clicks and how much weight the downward sweep supplied. Restore the line, then remove only `+48.322*~snap`. That smaller difference is what the second envelope bought me.

I estimated the curve by following the cycles of the filtered kick. Closely spaced cycles mean higher pitch. For a more precise estimate I used a Hilbert transform to track how far through each cycle the wave had travelled, then fitted a curve to that progress. Following several cycles made the estimate less sensitive to a stray click. The decimals are settings for this model. I don't know the settings on the original instrument.

The next `gain` line shapes the volume. `~body` swells, `~edge` disappears quickly, and `~tail` controls the ending. The later `osc` lines add short knocks and bursts of noise. Each `| add` mixes the new sound into the one already there. A tiny high click can make a kick easier to place in time even on speakers that barely reproduce 58 Hz.

### Build a kick from an empty file

Here is a simplified exercise you can reuse for another song. Put this in `/tmp/kick.ln` and run `./target/release/lnc /tmp/kick.ln`. The two lines beginning with `:` play together. The first makes the falling tone and the second adds a click.

```text
sr=44100 ch=2 bpm=136.552765 step=1b
&hits: 1111
~fall: env decay=177ms:exp
~body: env attack=1ms hold=80ms decay=128ms
~click: env attack=1ms decay=12ms:exp

: pitch=&hits dur=220ms | osc freq=58+200*~fall amp=0.4*~body
: pitch=&hits dur=15ms | osc wave=noise seed=38 amp=0.12*~click
```

The four `1` digits schedule four hits. The tone rises to full strength in 1 ms (**attack**), stays there for 80 ms (**hold**), then falls to silence over 128 ms (**decay**). The noise dies much sooner. `seed=38` makes the random noise repeatable so you can compare edits.

Try changing `58` to `90` to hear a higher ending pitch. Undo that, then change `177ms` to `50ms` to hear a faster drop to the same pitch. Finally mute the noise line. You now have three separate controls for a kick you might describe as too deep, too swoopy or too clicky.

## 3. Give the bass two ways to speak

I listened inside the gaps between kicks. Around **0.36–0.42 s** and **0.70–0.77 s**, the bass has a strong tone near 59.8 Hz. There are also tones at roughly twice, three times and four times that frequency. Those integer multiples are **harmonics**. The lowest member is the **fundamental**. Their relative strengths help you recognise the instrument even when two instruments play the same note.

Here is how the first four measured strengths from the second window translated into the start of `pluck:`. The values are linear wave amplitudes. Doubling a value doubles the wave's height.

| Component | Approximate frequency | Fit to recording | Starting setting in the score |
| --- | ---: | ---: | ---: |
| Fundamental | 59.8 Hz | 0.379 | 0.39 |
| Second | 119.6 Hz | 0.165 | 0.11 + 0.063 = 0.173 |
| Third | 179.4 Hz | 0.049 | 0.05 |
| Fourth | 239.2 Hz | 0.060 | 0.046 + 0.016 = 0.062 |

Building a sound by adding pure tones is called **additive synthesis**. I gave the second and fourth harmonics an envelope called `~dull`. As it dies away, the sound gets rounder. `~pick` adds a very short noise burst. The filtered saw and pulse waves supply a little roughness to the start.

**Try it.** In `pluck:`, change `amp=0.11+0.063*~dull` to `amp=0`. Keep the oscillator and its `| add` together. Listen to the pluck in the whole beat. If you can still hear a difference on small speakers, you're hearing how the upper harmonics tell your ear where the bass is.

The held note needed a different recipe. In `pedal:`, `~swell` brings up the fundamental over 198 ms while `~dip` makes room for the kick. The kick also backs off on the overlapping beats through `&punch` and `$contour`. This is a way to make two loud sounds share the same space over time.

One subtlety here is **phase**, where a wave starts in its cycle. Put two similar waves together and their peaks can reinforce each other or partly cancel. At 60 Hz a cycle lasts 16.7 ms. Moving one wave by just 8.3 ms can reverse its contribution. If the bass sounds big alone and vanishes with the kick, check timing and phase before turning up the volume.

## 4. Put the small sounds in the right places

Once I had a grid, I lined up repeated attacks and checked how far each lay from its expected position. For instance, beat two starts at 439.39 ms on the grid. The score delays that kick by 8.5 ms, putting it near 447.89 ms. The next one uses 12.74 ms. An overall delay shifts the entire performance. The *differences* between delays change the feel and the way the bass waves combine.

The kick already uses `freq=` for its tuning, so I borrowed its unused pitch input to carry milliseconds. The little `late` block reads it.

```text
late:
delay time=$pitch*1ms max=18ms mix=1
```

`mix=1` means you hear only the delayed copy. In `&pluck`, a dot is a rest and a number triggers a note with that delay. In the compact lists, letters continue the count after 9, so `a` means 10 and `d` means 13. In an amplitude list such as `&level`, Linenoise scales those digits to the range 0–1, with `z` at full strength.

Bring the percussion back one part at a time.

1. **Hat.** The short metal sound between kicks starts with noise. `hp12` cuts lows, `lp24` cuts highs, and `bp12` favours a band around a chosen frequency. `q` controls how narrow the emphasis is. Quiet, closely spaced whistles near 6 kHz give the hiss a ringing edge. Try commenting out the 6,056 and 5,948 Hz lines together.
2. **Clap.** A fast `~flam` burst followed by the slower `~clap` peak makes a spread-out smack. The `eq` lines turn specific frequency ranges up or down. The little `ghost` strokes fill spaces at lower volume.
3. **Crash and ride.** Listen to the very first splash and then the end of each bar. The crash blooms once. The ride rings across the first three bar lines. The last ride has a shorter decay so it can finish inside the file.

## 5. Make the ending explain the beginning

The last pluck goes down to 53.35 Hz. Compare the last quarter-second with the beginning on repeat. I used `&down` to play that last note separately, then `pickup` to recreate a little of its tail at the start. Mute `: pickup` and play the loop twice. The place to judge the edit is the second time the first kick arrives.

**Mixing** is balancing the parts. **Mastering** usually means preparing the finished mix for playback and release. Here I only needed the processing under `@master` to help match this particular recording. The short `@room` reverb adds fading reflections to percussion. The master adds a spread-out copy of the upper frequencies to the difference between the speakers, keeping the deep bass centred. `clip` softens peaks near the digital limit. Leave those controls alone until the rhythm and tone work.

I compared the same few seconds at similar volume, switching between the reference and the render. Louder often seems more exciting, which can disguise a bad match. **RMS** is one measure of typical signal strength. On a scale where a sample can reach 1, the reference measured 0.2660 RMS across both channels and the render measured 0.2660 to four decimals. Both have 310,034 frames. Those checks tell me the length and overall energy agree. I still hear a difference in the texture of the metal hits.

## Optional lab — finding a bass pitch without a keyboard

This is a small version of my harmonic fit. It needs Python with NumPy and SoundFile. Save it as `/tmp/pitch.py` and run `python /tmp/pitch.py` from the folder containing the reference FLAC, or change the file path. If you have `uv`, you can also run `uv run --with numpy --with soundfile /tmp/pitch.py`. It only reads audio.

The idea is to try many candidate pitches. For each one, give the computer ten harmonics and let it adjust their strengths and starting phases to follow the recording. Keep the pitch with the smallest leftover error. The sine and cosine columns let each harmonic start anywhere in its cycle.

```python
import numpy as np
import soundfile as sf

x, sr = sf.read("Ground_Zero_-_Fallout_01.flac")
y = x.mean(axis=1)

def measure(start, end):
    z = y[round(sr * start):round(sr * end)]
    t = np.arange(len(z)) / sr
    best = None
    for f in np.arange(49, 65, 0.05):
        angle = 2 * np.pi * f * t[:, None] * np.arange(1, 11)
        basis = np.column_stack((np.sin(angle), np.cos(angle)))
        c, residual, _, _ = np.linalg.lstsq(basis, z, rcond=None)
        error = residual[0]
        if best is None or error < best[0]:
            best = error, f, np.hypot(c[:10], c[10:])
    print(start, round(float(best[1]), 2), best[2][:4].round(3))

measure(0.36, 0.42)
measure(0.70, 0.77)
measure(6.86, 6.98)
```

On the supplied loop I get about 59.85, 59.80 and 53.45 Hz. The last estimate is close to the 53.35 Hz used in the score. Different slices give slightly different answers because the notes evolve and there are other sounds in the mix. Try moving the first window onto the first kick. The fit will still return a number. Listen to that window before you believe it.

For the next loop, keep the same habit of finding a revealing moment. In [Dark & Long](dark_and_long.md) the most useful moments are the gaps between the chords.
