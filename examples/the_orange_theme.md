# Cygnus X — The Orange Theme

[Open the score](the_orange_theme.ln) · [Bug Powder Dust walkthrough](bug_powder_dust.md) · [Linenoise manual](../README.md)

Listen to the first **1.6 seconds**. There’s a deep *thump* four times. In the gaps you hear something bright and brassy with a little *ksh* at the front. On the third one, the *ksh* slips towards the **end** of the bright sound. Try saying it out loud while the loop plays.

That tiny change fooled me. I originally moved the entire synth note later. It took a few renders to work out that the synth and the clap were doing different things.

I used `Cygnus_X_-_The_Orange_Theme_01.flac` to measure the timing and pitches and to listen back against each version. Everything in the score comes from Linenoise oscillators, noise and effects. The instrument names describe my reconstruction. I don’t know which instruments were used on the record.

## Move one clap

From the repository root, make a scratch copy so you can experiment freely.

```sh
cargo build --release
./target/release/lnc examples/the_orange_theme.ln -o /tmp/orange.wav
cp examples/the_orange_theme.ln /tmp/orange-study.ln
./target/release/lnc --watch /tmp/orange-study.ln
```

Open `/tmp/orange-study.ln` in your editor. Start with the volume low. Saving a change triggers playback. Ctrl-C stops watch mode.

1. At the bottom, put `#` in front of every line starting with `:` except `: step=64b` and `: snap`. Leave the first one alone throughout. It controls the fade on the whole mix. Save and listen to the clap on its own. Hear the long wait and then the two closer hits?
2. Remove the `#` from `: kick` and `: flare`. Save. Listen for the third *thump*, then the synth, then the clap. This all happens between 0.79 and 1.19 seconds.
3. Find `&snaps: ..1. ..1. ...1 ..1.` and change it to `&snaps: ..1. ..1. ..1. ..1.`. Save again. Now the clap lands with the synth every time. Undo that change and listen for the little lurch returning.

Here’s a whole **bar**, one group of four beats. Tap your foot on the numbers. Say “one ee and uh, two ee and uh” to divide each beat into four equal steps. Each letter below marks the start of a sound.

```text
Count    1 e & a   2 e & a   3 e & a   4 e & a
Kick     K . . .   K . . .   K . . .   K . . .
Flare    . . F .   . . F .   . . F .   . . F .
Snap     . . S .   . . S .   . . . S   . . S .
Bass     B . B .   . B B B   B . B .   . B B B
```

## How I heard the clap inside the synth

I counted 64 kicks. The recording contains 1,120,344 stereo frames, each a pair of numbers for the left and right speakers. At 44,100 frames per second, that gives us **25.404626 seconds**. The tempo works out to `64 × 60 ÷ 25.404626`, about **151.15 beats per minute**. Each little step in the diagram lasts 99 milliseconds, just under a tenth of a second.

That gave me a starting point for lining up the hits. I slid short pieces of the recording past each other until the wiggles in their sound waves lined up as closely as possible. Then I averaged many hits together. A sound that repeats exactly survives the averaging. A synth changing notes underneath tends to cancel out.

What came through was a dry, scratchy clap. Zooming in, I could see four bursts roughly 10 milliseconds apart. The first three were short. The fourth trailed away.

Look inside `snap:`. It starts with noise, like radio static. The `bp12` filter brings out a band of that noise around 1,570 Hz. Hertz means vibrations per second. The `~pop` envelope turns the noise up and down quickly, like flicking a volume knob. Three copies arrive after 6, 15.4 and 26 milliseconds. A longer burst called `~hiss` arrives after 35. They’re close enough together to sound like one pair of hands.

## Why the bass takes so many lines

Go back to the scratch copy and leave just `: step=64b`, `: kick` and `: bass` active. Focus on the three quick notes after the second kick. Try drumming the bass row above with a finger while your foot keeps the beat.

The entire rhythm fits in `&stride: 23111`. Play a note, wait two steps, play another, wait three, then play three notes one step apart. The last 1 takes you back to the start. Eight steps have passed, so the pattern plays twice per bar.

The longer rows describe the **sound** of those notes. I estimated the repeating kick, subtracted it temporarily while measuring the bass, then fitted four simple waves to each note. For the first bass pitch they vibrate about 70.7, 141.5, 212.2 and 283 times a second. Those whole-number multiples are called **harmonics**. The higher ones help you hear the tune even on speakers that struggle with deep bass.

- `&g1` through `&g4` set how loud each wave is. Each character describes one note. A space separates bars.
- `&p1` through `&p4` set where in its cycle each wave starts. This is called **phase**. When the bass and kick push the speaker in the same direction, they add up. When they push in opposite directions, they partly cancel.

Try replacing each entire phase row, including its continuation lines, with a single value.

```text
&p1: 0
&p2: 0
&p3: 0
&p4: 0
```

Listen to the weight of the first and third kicks. The difference is subtle. The pitches and rhythm stay the same.

## Follow the high note

Restore the original score and follow `&melody` with your finger. Each entry lasts one bar. At **6.35 seconds** the line drops to E4. Around **9.53 seconds** it climbs to B4. At **22.23 seconds** it reaches C♯5.

I found those notes in a **spectrogram**, a picture with time running left to right and frequency going up the page. A held note draws a set of horizontal lines. The first A hovered around 430 Hz, a little below the usual 440 Hz. That’s why the synth commands use `transpose=-0.4`, a downward nudge of 40% of the distance to the very next piano key, counting the black keys too.

The sustained layer is `glow`. The repeated notes come from `flare`, `glint` and `rasp`. Try muting all three together. The tune is still there, but much of the forward motion goes away. Bring back `flare` first. Its five slightly out-of-tune copies drift in and out of alignment, giving the note a moving edge.

## Check the join

I kept the tiny timing differences between kicks in `&spacing`. The final entry takes you from the last kick back to the first. The short fade at each end brings both speakers to zero at the join.

I played the last three seconds straight into the first three and compared the render with the FLAC at similar volume. Their average signal levels are about 0.03 dB apart. I used RMS, a way of measuring signal strength over time. That makes it easier to judge the sound without the louder version getting an unfair advantage. The part I’d still pick out in a blind comparison is the high synth. The recording has a rougher shimmer, especially as the notes climb near the end.
