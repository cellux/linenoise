# Kruder & Dorfmeister — Black Baby (DJ-Kicks)

[Open the score](black_baby.ln) · [The Orange Theme walkthrough](the_orange_theme.md) · [Linenoise manual](../README.md)

Hum along with the soft *oooh* at the beginning. Keep tapping a finger as the sound fades. At **5.72 seconds** a much lower *oooh* comes in. Keep tapping at the same speed. Can you hear the lower sound taking longer to come back, even though the drums keep going?

That was my favourite clue in `Kruder_&_Dorfmeister_-_Black Baby_01.flac`. It gave me a way to connect two sounds that initially seemed quite different. I used the recording to measure the notes and timing, then made all the sounds with Linenoise. You can move the score to another machine and play it without the FLAC.

## Hear the trick on its own

From the repository root, render a copy to compare against and start watch mode on a scratch file.

```sh
cargo build --release
./target/release/lnc examples/black_baby.ln -o /tmp/black-baby.wav
cp examples/black_baby.ln /tmp/baby-study.ln
./target/release/lnc --watch /tmp/baby-study.ln
```

Open `/tmp/baby-study.ln` in your editor. Turn the volume down a little. Saving triggers playback. Ctrl-C stops watch mode.

1. At the bottom of the file, put `#` in front of every line starting with `:` except `: step=32b` and `: choir`. The first line controls the length and fades for the whole mix. Keep it on throughout.
2. Save. Listen to the high chord repeat, then the low one. A **chord** is simply a few notes sounding together. I called this instrument `choir` because it reminds me of people humming.
3. Find `&pace`. Replace the whole line with the one below, save, and listen again from halfway through.

```text
&pace: [2 2 2 2 2 2 2 2 | 2 2 2 2 2 6]
```

The low chord is still low. Now it repeats at the same speed as the first one. Each number says how many beats to wait before playing the next entry in `&phrase`. The last entry is a dot, a rest. Giving that rest six beats keeps the whole piece the same length. Undo the edit and bring back the drums to hear the difference in context.

## Where the numbers came from

I looked at a **spectrogram**, a picture of the sound with time running left to right and frequency going up the page. A sustained note leaves a horizontal line. I looked for groups of lines that got brighter and dimmer together. Here are the four main ones, rounded to the nearest hertz. One hertz means one vibration per second.

| What I measured | Opening | Halfway through |
| --- | ---: | ---: |
| Lowest chord note | C♯4 · 277 Hz | F♯3 · 185 Hz |
| Next note | D♯4 · 311 Hz | G♯3 · 208 Hz |
| Next note | E4 · 330 Hz | A3 · 220 Hz |
| Highest chord note | G♯4 · 415 Hz | C♯4 · 277 Hz |
| Time between repeats | 0.715 seconds | 1.073 seconds |

Pick any row of notes. Multiply the first frequency by two thirds and you land very close to the second. Now imagine a record turning at two thirds of its usual speed. A sound that used to take two seconds will take three. **The pitch falls and the gaps stretch together.**

That’s a plausible way these two sounds could be related. I can’t tell how the original was made. In Linenoise I used the same instrument twice at different pitches and wrote out the echoes individually. That let me bring out different notes as each chord faded.

Inside `choir:`, the first four oscillators play the notes in the table. An oscillator makes a repeating vibration. The first takes its pitch from `&phrase`. The next three go up by 2, 3 and 7 piano keys, counting the black keys too. The quieter oscillators below them give the sound a little brightness. The tiny pitch changes from `~float` and `~tremble` help the held notes waver.

## Separate the deep note from the knock

Leave only `: step=32b`, `: upper` and `: lower` active. Headphones help here. Both instruments are bass sounds. Even the higher one is low enough to disappear on a small speaker.

The opening bass note is already falling in pitch as it gets louder. To hear what the bend contributes, find the first line under `upper:` and change only the frequency expression.

```text
osc freq=70 phase=0.87426 amp=0.361*~high
```

Listen for the change in the first note and again at about **1.43 seconds**. Undo the edit. The original expression adds two amounts to a base frequency of about 66 Hz. One vanishes quickly and the other hangs around. Those are the two parts of the slide.

Now bring back `: kick`. Listen just **before** the second deep note. There’s a separate little knock. I found it by filtering out the very bottom of the recording and lining up several repetitions of the drum pattern. That made it easier to follow the short thuds around 120 Hz while the long notes slid underneath.

## Count the lopsided drums

For a final experiment, leave the first line on and play just `kick`, `snare`, `hat`, `tin`, `open` and `scuff`. The snare is the sharp *pah*. Try to predict when the next one will land.

| Snare hit | Time from the start | Wait until the next hit |
| --- | ---: | ---: |
| 1 | 0.362 s | 0.729 s |
| 2 | 1.091 s | 0.576 s |
| 3 | 1.667 s | 0.497 s |
| 4 | 2.164 s | 0.558 s |
| 5 | 2.722 s | 0.500 s |

You can spot the numbers in `&snare.gap`. The last wait crosses the repeat point, so it includes the 138 milliseconds left over at the end and the 362 at the beginning. That little run of closer hits is part of what keeps the drums rolling.

I measured about **2.860 seconds** from one full drum pattern to the next. Counting eight beats gives 167.83 beats per minute. Tapping along at half that speed gives 83.91. Both counts fit the music.

## Listen across the join

Restore the full score and follow the little high notes from **10.4 seconds** back into the opening chord. The `pip` and `loopback` instruments use quick pitch bends to suggest those sounds. I still hear more of a voice in the recording, especially in the short calls at about 2.7 and 8.4 seconds.

Four drum patterns account for 504,516 frames. A stereo frame holds one number for each speaker. The FLAC has 505,317 frames, leaving about 18 milliseconds at the end. I kept that time and faded the last two milliseconds to zero. The two channels in the recording were almost identical, so I centred the whole mix. To check for a click I played the last two seconds straight into the first two.
