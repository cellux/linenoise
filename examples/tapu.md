# Tapu — how to climb while playing the same notes

[Open the score](tapu.ln) · [Rendezvous](rendezvous.md) · [Linenoise manual](../README.md)

Play the first two seconds of `Laughing_Buddha_-_Tapu_01.flac`, then jump to the last two. There’s a little hollow sound between the drum hits. By the end it’s practically whistling. Try singing along with it. Now try singing along with the **lowest** part. How far up did that one go?

That difference was my way into this loop. I used the recording to measure timing, pitch and tone, then built every sound in Linenoise. The instrument names describe what I built. I don’t know how Laughing Buddha made the original.

## Try it with one knob held still

From the repository root, render the full version for comparison and make a scratch copy to edit.

```sh
cargo build --release
./target/release/lnc examples/tapu.ln -o /tmp/tapu.wav
cp examples/tapu.ln /tmp/tapu-study.ln
./target/release/lnc /tmp/tapu-study.ln --watch
```

Open `/tmp/tapu-study.ln` in your editor. Start with the volume low. Saving a change triggers playback. Ctrl-C stops watch mode.

1. At the bottom of the file, put `#` in front of every command starting with `:` **from `: acid` down to the end**. Keep the four lines above it active. The first controls the fade for the whole mix. The other three give you the leftover thump from the previous lap, the kick drum and the bass. Save and count **THUMP da di da**.
2. Remove the `#` from `: acid` and `: squelch`. Save and let all eight bars play. The two bright sounds follow the very same `&note` list as the bass.
3. Find `~journey: ramp dur=32b sync=pattern` higher up. Replace that line with the one below and save again.

```text
~journey: ramp dur=32b from=0.4 to=0.4 sync=pattern
```

The sound still bobs up and down on each note. The long climb has disappeared. A **ramp** is like moving a knob steadily from one position to another. Giving it the same start and end position holds your hand still. Undo that change before continuing.

## Finding the beat inside the recording

I counted 32 regular drum hits, grouped into eight **bars** of four beats each. There are also little extra hits before bar five and in the closing roll. Counting those as main beats would give us the wrong speed.

The FLAC has 564,690 stereo frames. A frame is one measurement of the left speaker and one of the right at the same instant. Divide by 44,100 frames per second to get 12.80476 seconds. Now divide 32 beats by that time and multiply by 60. That’s about **149.94 beats per minute**. Exactly 150 would bring us back to the start about 5 milliseconds early each lap.

Each beat takes about 400 milliseconds. Split it into four equal steps and you get sixteenth notes about 100 milliseconds apart. Here’s the rhythm you hear for the first two beats.

```text
Count aloud     1    e    &    a   | 2    e    &    a
Kick            X    .    .    .   | X    .    .    .
Bass            .    B1   B2   B1  | .    B1   B2   A1
Open hi-hat     .    .    X    .   | .    .    X    .
```

The number after a note name tells you the octave. B1 here vibrates about 61 times per second, or 61 hertz (Hz). B2 vibrates twice as fast. Pairing that higher, lighter note with the hiss of the hi-hat gives the middle of the beat a little lift. Near the end of every second bar the bass flips the order to B2, B1, B2 and slips in a C3 on the following beat.

### Why the bass looks one step early

The written list starts `B1 B2 B1 .`. Inside `bass:`, the line `delay time=90ms mix=1` shifts **all** the bass audio later by 90 milliseconds. So the first note arrives just ahead of the 100 ms mark. The kick is still swelling underneath it.

Try muting `: acid` and `: squelch` again. Change that one delay to `mix=0`. The first bass note now lands right on the kick and leaves a hole before the next beat. Restore `mix=1`. The notes and their volumes stayed the same throughout. You just changed the groove.

## Separating two sounds that overlap

To isolate the drum, I first listened for the part between 145 and 400 Hz. That helped me locate the same short downward pitch sweep on successive beats. I slid the hits into alignment and averaged them. Anything that repeats identically survives the average. Changing bass notes and cymbal noise tend to cancel out.

The result starts with a tiny high *pip* and falls to a deep thump. I measured how quickly the wave cycles slowed down and fitted two decays to the fall.

```text
osc freq=49.78+944.486*~fast+554.748*~slow phase=0.735
```

Both decays start at 1. Add the numbers and the oscillator starts near 1,549 Hz. As the two controls approach zero, it settles near 50 Hz. Meanwhile `~weight` turns the volume **up** over 113 ms. That’s why the click can be small while the bottom feels heavy.

The hits wander slightly around the grid. I stored the distances between them in frames in `&spacing`. They add up to exactly 564,690. The expression `32b*&spacing/564690` gives each interval its share of the 32 beats. At the join, `pickup` supplies the fading end of the last kick and `@seam` brings the edges briefly to zero to avoid a click.

I subtracted the averaged kick from the recording to study the bass. I compared each short note with sine waves at nearby pitches, sliding them through a cycle to find the best match. Where a wave starts in its cycle is called **phase**. When the bass and kick push the speaker in the same direction, they reinforce each other. When they pull opposite ways they can cancel. That’s why `&phase` has a value for each bass hit. The letters encode fractions of a cycle, with `0` at the start and `z` one full turn around.

## Tracking the whistle

A **spectrogram** shows time from left to right and frequency from bottom to top. Bright marks show where a lot of sound is concentrated. I followed the bright marks above the bass in the FLAC.

| Time | Strong frequency | Rough multiple of 123 Hz |
| --- | ---: | ---: |
| 1.4 s | 493 Hz | 4 |
| 4.1 s | 615 Hz | 5 |
| 5.7 s | 737 Hz | 6 |
| 8.6 s | 979 Hz | 8 |
| 12.1 s | 1,472 Hz | 12 |

Those multiples are a clue. A buzzy sawtooth wave already contains a stack of higher tones called **harmonics**. A band-pass filter lets a narrow range through. Move that range upward and different harmonics take turns standing out. That’s the whistle you heard in the first experiment.

In `acid:` I mixed in a quieter sawtooth an octave up to strengthen those upper tones. This line steers the filter.

```text
cut=399+654*~journey+540*~journey*~journey*~journey
```

At the start the target is 399 Hz. Halfway through it’s about 794 Hz. By the end it’s 1,593 Hz. Multiplying the ramp by itself three times saves much of the rise for the last few bars. On top of that, `~fall` restarts on every note, so the sound keeps diving even while the whole phrase climbs. The second voice, `squelch`, reaches higher still and spreads the chirps across the speakers.

## Putting the room back

Restore the remaining commands a few at a time. Try `hat`, `tick`, `stick` and `clap` first. Listen for the short click inside the longer hiss. Then add `bed`, `drone`, `chopper`, `rasp` and `tap`. These fill the spaces between the loud notes. Finally add `splash`, `tailspin` and `backwash` and play the last second into the first.

I compared the renders at closely matched average levels so that a louder version wouldn’t automatically sound better. The recording leans right, so I kept that imbalance with `pan pos=0.28` on `@master`. Try zero if you want to hear it centred. The timing and low end came very close. I still hear a rougher edge to the original short notes and a more fluid whistle in the last bar.

For another use of the same trick, open [Goa trance](goa_trance.ln). Look for `~open` and `~flick`. One takes four bars and the other takes a fraction of a second. Listen for both speeds at once.
