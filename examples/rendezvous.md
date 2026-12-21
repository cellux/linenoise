# Rendezvous — hearing the melody inside the echoes

[Open the score](rendezvous.ln) · [Fallout](fallout.md) · [Dark & Long](dark_and_long.md) · [Linenoise manual](../README.md)

Play the opening two seconds. Count the bright, hollow notes over the beat. I found it surprisingly easy to count too many. Some of those sounds are echoes, and the part that sounds like a single tune has **two notes playing together** on each attack.

I used the supplied `Paul_van_Dyk_-_Rendezvous_01.flac` to measure the timing, pitches and balance. The score makes the entire loop with Linenoise. The instrument names describe how I recreated the parts. I don't know which gear or patches made the original.

## Hear it with the echo switched off

From the repository root, render a copy for comparison, then open a working copy in watch mode.

```sh
cargo build --release
./target/release/lnc examples/rendezvous.ln -o /tmp/rendezvous.wav
cp examples/rendezvous.ln /tmp/rendezvous-study.ln
./target/release/lnc /tmp/rendezvous-study.ln --watch
```

Open `/tmp/rendezvous-study.ln` in your editor. Watch mode plays it after you save a change. Start with low volume. Use Ctrl-C to stop.

1. At the bottom, put `#` in front of every command beginning with `:` **except** the first `: step=32b` line and the two `: lead` lines. Save and listen. That first line controls the fade on the whole mix, so keep it active throughout.
2. Find `delay type=pingpong` inside `lead:` and change just `mix=0.377` to `mix=0`. The repeats disappear and the direct sound gets louder. Turn the volume down a little to compare. Count the three attacks at the beginning.
3. Mute the `: lead pitch=&lower` command. The first three high notes stay at roughly the same pitch. Switch the two lead commands around by muting the upper one and bringing back the lower one. Now the first three notes walk down.
4. Restore the echo and both voices. The echo lands between the played notes. Listen in headphones for the repeats alternating between left and right.

That was my way into the arrangement. A seemingly busy melody becomes quite easy to write once you can hear what the delay is doing.

## The clock and the first three notes

The FLAC contains 617,596 stereo frames at 44,100 frames per second. It lasts 14.00444 seconds. I counted eight bars of four main beats each, so the tempo is `32 × 60 ÷ 14.00444…`, or about **137.1 beats per minute**. Each beat lasts about 438 milliseconds. The score divides each beat into four steps of about 109 milliseconds, called sixteenth notes.

Here are the first two beats. Read each column from top to bottom. Dots mean there's no new attack.

```text
step          0    1    2    3    4    5    6    7
count         1    e    &    a    2    e    &    a
kick          X    .    .    .    X    .    .    .
bass          .    X    .    X    .    .    X    .
upper lead    E5   .    .    E5   .    .    E5   .
lower lead    C5   .    .    B4   .    .    G4   .
first echoes  .    .    X    .    .    X    .    .
```

The third echo arrives just into the next group. I found the delay by comparing the sound shared by both speakers with the part that differs between them. The same shape kept showing up in the difference about **220 ms later**. The next repeat favoured the opposite speaker. The score uses `time=219.8ms`. The `feedback` knob controls how much feeds back around for another repeat.

I also checked the frequencies of those three attacks. Hertz (Hz) means vibrations per second. The lower part moves through roughly 545, 518 and 410 Hz. The higher one stays around 688 Hz. They're all a little above standard tuning. `transpose=0.76` raises the lower part by about three quarters of the distance between two neighbouring piano keys. A separate `&bottom` list controls how strongly each lower note plays. The top has its own `&top` list, so the balance between the two changes throughout the phrase.

## A drum made of two opposite movements

Restore the working copy. Leave the fade command, both `: kick` commands and `: bass` active. Mute everything else. The second kick command only plays near the end.

I lined up the main thumps in the recording and averaged them. Parts that change pitch between hits tend to cancel. The repeating kick comes through clearly. The body of this drum gets louder, quieter and louder again within the first tenth of a second. I could get close with two pure tones whose pitches travel in opposite directions.

```text
osc freq=57.89+187.32*~bend phase=0.984 amp=0.52*~skin
osc freq=101.96-38.46*~rise phase=0.025 amp=0.625*~body | add
```

Both `~bend` and `~rise` start at 1 and fade to 0. So the first line falls from about 245 Hz towards 58 Hz. The subtraction makes the second rise from 63.5 Hz towards 102 Hz. As their waves pass through each other they reinforce each other at some moments and partially cancel at others.

**Try it.** Mute the bass, then comment out just the second oscillator line, including its `| add`. Restore it and listen for the extra punch. The third oscillator and short noise burst supply the hard edge.

The little timing changes in `&timing` came from sliding one recorded kick past another until their shapes matched. For example, `step=1b-10ms+&timing` reads 4.4 ms first. That puts the second kick 5.6 ms ahead of a perfectly regular beat. The adjustments balance out over eight bars.

## Follow the low note through the whole loop

With an estimate of the common kick, I could subtract it from the recording **for analysis** and hear the bass more clearly. I followed the lowest steady pitch, then checked for another near twice that frequency. Those two sounds rise and fall together. That's why `bass:` contains a second oscillator nearly an octave higher.

| Start | Bars | Low pitch | How the score gets there |
| ---: | --- | ---: | --- |
| 0.00 s | 1–2 | 57 Hz | F1 plus 4 semitones gives A1 |
| 3.50 s | 3–4 | 76 Hz | F1 plus 9 gives D2 |
| 7.00 s | 5–6 | 45 Hz | F1 plus 0 stays on F1 |
| 10.50 s | 7–8 | 51 Hz | F1 plus 2 gives G1 |

All four also get the small tuning adjustment `transpose=0.63`. In `&root`, a dot is a rest and **0 is a played note**. That's why the bass still plays in bars five and six.

The first eight characters of `&root` are `.4.4 ..4.`. Read them alongside `&length`, which starts `1f1p 11q1`. Only the positions with notes matter. Linenoise continues counting after 9 with a, b, c and so on. The three lengths f, p and q mean 15, 25 and 26 units of `1/40b`. That's 1.5, 2.5 and 2.6 sixteenths. Change `dur=&length*1/40b` to `dur=1/4b` and listen to how the bass loses its rolling quality when every note ends early.

## Listen through the spaces

Bring the other parts back in groups, saving after each group.

| Commands | What to listen for |
| --- | --- |
| `pad`, `glow`, `halo`, `shards` | Sustained notes remain when the lead pauses. A moving filter brings out different overtones, particularly around 5–7 seconds. |
| `hat`, `wire`, `chank` | A hiss halfway between kicks, a pitched metal sound under it, then a short scratchy answer one sixteenth later. |
| `clap`, `click`, `brush`, `crash` | The backbeat, small ticks between hits and the splash at the very beginning. |
| `roll`, `siren`, `lift`, second `kick` | A short drum build just before halfway and a longer ending. In the last bar, three extra thumps land between the main beats while a whistle slides down and the hiss grows brighter. |

The most revealing comparison for me was playing just the last two seconds followed immediately by the first two. My first render ran about 88 ms long. The final bass note was still ringing. Later a percussion envelope went 3 ms past the boundary even though its key had already been released. I shortened those endings in the score and used `@seam` to fade the mix to zero over the last 3 ms.

The finished render has the same 617,596 frames as the recording. Its overall RMS, a measure of average signal strength, is within 0.03 dB of the reference. The biggest remaining differences I hear are the cleaner tone of the lead and the texture of the metallic percussion. To practise making that comparison, play one bar at a time at similar volume and follow a single sound through both versions.
