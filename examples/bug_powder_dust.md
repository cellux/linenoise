# Bomb The Bass - Bug Powder Dust

[Open the score](bug_powder_dust.ln) · [Tapu walkthrough](tapu.md) · [Linenoise manual](../README.md)

Listen to the whistle about **3.5 seconds** into the loop. There’s a high *whoop* and then two lower, rounder notes. At about **8.3 seconds** it happens again. Try humming along both times. Then follow the deepest sound you can hear. The whistle repeats while the bass changes the way it feels.

I worked from `Kruder&Dorfmeister_-_The_K&D_Sessions_03.flac`. I used the recording to measure and compare sounds. The score makes everything with Linenoise, including the little scraps of echo at the start. The instrument names describe what I heard and how I rebuilt it. I don’t know what made those sounds on the record.

## Turn the whistle into a beep

From the repository root, render a reference copy and start watch mode on a scratch file.

```sh
cargo build --release
./target/release/lnc examples/bug_powder_dust.ln -o /tmp/bug.wav
cp examples/bug_powder_dust.ln /tmp/bug-study.ln
./target/release/lnc /tmp/bug-study.ln --watch
```

Open `/tmp/bug-study.ln` in your editor. Turn the volume down a little. Saving a change triggers playback. Ctrl-C stops watch mode.

1. At the bottom of the file, put `#` in front of every command beginning with `:` **except** the lines starting with `: step=16b`, `: pipe` and `: chirp`. The first line controls the fade on the entire mix, so keep it active throughout. Save. The first second is quiet.
2. Listen for the three round notes, the high whistle, then two more round notes. Find the instrument called `chirp:`. Replace its whole `osc` line with `osc freq=1170`. Save again.
3. Listen at 3.5 seconds. The high sound has turned into a fairly ordinary beep. Undo the change and listen again.

I found that bend by looking at a **spectrogram**, a picture of the sound with time running left to right and pitch going up the page. I zoomed in on the bright line at the start of the whistle. Hertz (Hz) means vibrations per second.

| Time in the recording | Frequency near the brightest part of the whistle |
| --- | ---: |
| 3.49 s | 929 Hz |
| 3.51 s | 1,041 Hz |
| 3.55 s | 1,170 Hz |
| 3.65 s | 1,148 Hz |

It covers almost all that upward distance in 60 milliseconds. The score starts around 1,170 Hz minus two amounts, 111 and 132. Two short controls called `~whip` and `~whirl` let go of those amounts in succession. A third, `~wilt`, pulls the end down a little. You can learn a lot about a sound by changing just its first twentieth of a second.

## Find the clock, then listen for the exceptions

The file holds 427,017 stereo frames. A frame is a pair of numbers, one for each speaker at a single instant. At 44,100 frames per second, that gives us **9.682925 seconds**. I counted four bars of four beats each. That makes `16 × 60 ÷ 9.682925`, or **99.14 beats per minute**.

Each beat takes about 605 milliseconds. Divide it into four equal steps and you get sixteenth notes about 151 milliseconds apart. Here’s the first bar, rounded to the closest step. Each letter marks the start of a sound.

```text
Count    1 e & a   2 e & a   3 e & a   4 e & a
Kick     K . . .   . . K .   K . . .   . . . .
Snare    . . . .   S . . .   . . . .   S . . .
Shaker   . x . .   . . . x   . . . .   . . . .
Splash   . . . .   . . . .   . . . .   . . . x
```

Try tapping **one, two, three, four** and saying the kicks out loud. That middle kick arrives halfway between two and three. The two kicks close together give the rhythm its lurch.

The smaller timing differences matter too. I compared the sharp beginnings of drum hits across all four bars. Some ticks come a little late and the splash starts about 12 milliseconds early. In `&tick.gap` the first two intervals are 162 and 129. Their sum puts the third tick around 291 milliseconds into the bar. Even spacing would put it around 303. To hear the difference, restore all the commands and change just `step=4b*&tick.gap/2420` to `step=1/4b` on the tick line.

## Where the kick ends and the bass begins

The kick and bass often start together. To tease them apart I looked at what kept vibrating **after** the short impact died away. I found long, steady waves close to these pitches.

| Bar | Bass notes | Approximate frequencies |
| --- | --- | --- |
| 1 | D2 | 74 Hz |
| 2 | D2, then C2 | 74, 66 Hz |
| 3 | B♭1 | 59 Hz |
| 4 | E♭2 | 78 Hz |

The notes are a little sharp compared with standard tuning. `transpose=0.118` raises them by about one eighth of the distance between two neighbouring piano keys.

I fitted a fading sine wave to the steady part of each note, extended it back towards the attack, and subtracted that estimate from the recording. Then I lined up the remaining thumps and averaged them. This made it easier to follow the drum’s pitch as it fell. In `kick:`, the short knock gets loud in about 14 ms. The deeper part takes about 66 ms. Together they sound like one hit.

### A bass experiment for headphones

Leave only the fade, `: kick` and `: bass` commands active. Listen to the first hit and the hit halfway through, around 4.84 seconds. Then find the two lines starting with `~one` inside `bass:` and change them as follows, leaving the oscillator lines in place.

| Original | Try |
| --- | --- |
| `~one \| gain level=&phase` | `~one \| gain level=0` |
| `~one \| gain level=2*&phase+&offset` | `~one \| gain level=&offset` |

You’ve changed **phase**, the point in a wave’s cycle where it starts. Picture the kick and bass pushing the same speaker cone. When both push out together, the cone moves farther. When one pushes out and the other pulls in, their movements partly cancel.

With that edit, the first hit gets heavier and the deep part of the halfway hit gets noticeably weaker. Both volume settings stayed put. This is why I spent time fitting those little numbers in `&phase`.

## Making the join

Restore the full score and play the last second into the first. The last kick gets no fresh bass note. Two quick taps lead back into the opening scoop. In the score, `&gap` holds the distances between events in frames. They add up to 427,017, and `16b*&gap/427017` gives each interval its share of the sixteen beats.

My first render had an extra 102 milliseconds at the end. The splash was still running after the master fade had reached silence. Shortening its final release and checking the other instrument tails brought the WAV to exactly the length of the FLAC.

I also matched the average signal level to within 0.01 dB so the louder version wouldn’t win the comparison by default. The deepest notes and whistle are close. I still hear more grain in the recorded snare and a more uneven rattle between the beats. If you want to explore that difference, mute `: ghost` and `: jingle` together, then bring them back one at a time.
