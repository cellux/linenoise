#!/usr/bin/env python3
"""Render a single note (or chord) from an SF2 file to WAV via FluidSynth.

Uses only the Python standard library to generate a minimal Format-0 MIDI file,
then invokes `fluidsynth -ni` for deterministic offline rendering.
"""

import argparse
import os
import struct
import subprocess
import sys
import tempfile


def vlq(value: int) -> bytes:
    """Encode an integer as a MIDI variable-length quantity."""
    out = [value & 0x7F]
    value >>= 7
    while value:
        out.append((value & 0x7F) | 0x80)
        value >>= 7
    return bytes(reversed(out))


def build_midi(notes: list[int], vel: int, bank: int, prog: int, dur_s: float, tail_s: float) -> bytes:
    ppq = 480
    tempo = 500_000  # 120 BPM -> 2 beats/sec -> 960 ticks/sec
    ticks_per_sec = ppq * 1_000_000 / tempo
    dur_ticks = max(1, int(round(dur_s * ticks_per_sec)))
    tail_ticks = max(1, int(round(tail_s * ticks_per_sec)))

    events = bytearray()
    # Set tempo meta event
    events += vlq(0) + b"\xff\x51\x03" + tempo.to_bytes(3, "big")
    # Bank select (CC 0 MSB, CC 32 LSB) and Program Change on channel 0
    msb = (bank >> 7) & 0x7F
    lsb = bank & 0x7F
    events += vlq(0) + bytes([0xB0, 0, msb])
    events += vlq(0) + bytes([0xB0, 32, lsb])
    events += vlq(0) + bytes([0xC0, prog & 0x7F])

    # Note On
    for n in notes:
        events += vlq(0) + bytes([0x90, n & 0x7F, vel & 0x7F])
    # Note Off
    for i, n in enumerate(notes):
        delta = dur_ticks if i == 0 else 0
        events += vlq(delta) + bytes([0x80, n & 0x7F, 0])
    # End of track after tail
    events += vlq(tail_ticks) + b"\xff\x2f\x00"

    header = b"MThd" + struct.pack(">IHHH", 6, 0, 1, ppq)
    track = b"MTrk" + struct.pack(">I", len(events)) + bytes(events)
    return header + track


def main() -> int:
    ap = argparse.ArgumentParser(description="Render isolated SF2 reference note(s) to WAV via FluidSynth.")
    ap.add_argument("sf2", help="Path to SF2 soundfont file")
    ap.add_argument("output", help="Output WAV path")
    ap.add_argument("--note", type=int, action="append", help="MIDI note number (repeat for chord; default: 60)")
    ap.add_argument("--vel", type=int, default=100, help="MIDI velocity 1..127 (default: 100)")
    ap.add_argument("--bank", type=int, default=0, help="MIDI bank number (default: 0)")
    ap.add_argument("--prog", type=int, default=0, help="MIDI program number 0..127 (default: 0)")
    ap.add_argument("--dur", type=float, default=2.0, help="Note hold duration in seconds (default: 2.0)")
    ap.add_argument("--tail", type=float, default=1.5, help="Release tail duration in seconds (default: 1.5)")
    ap.add_argument("--sr", type=int, default=48000, help="Sample rate in Hz (default: 48000)")
    args = ap.parse_args()

    sf2_path = os.path.expanduser(args.sf2)
    if not os.path.isfile(sf2_path):
        print(f"error: SF2 file not found: {sf2_path}", file=sys.stderr)
        return 1

    notes = args.note if args.note else [60]
    midi_bytes = build_midi(notes, args.vel, args.bank, args.prog, args.dur, args.tail)

    with tempfile.NamedTemporaryFile(suffix=".mid", delete=False) as tf:
        tf.write(midi_bytes)
        mid_path = tf.name

    try:
        cmd = [
            "fluidsynth",
            "-ni",
            "-g", "1.0",
            "-r", str(args.sr),
            "-F", args.output,
            sf2_path,
            mid_path,
        ]
        res = subprocess.run(cmd, capture_output=True, text=True)
        if res.returncode != 0:
            print(res.stderr or res.stdout, file=sys.stderr)
            return res.returncode
        print(f"Rendered {os.path.basename(sf2_path)} (bank={args.bank}, prog={args.prog}, notes={notes}, vel={args.vel}) -> {args.output}")
        return 0
    finally:
        try:
            os.remove(mid_path)
        except OSError:
            pass


if __name__ == "__main__":
    raise SystemExit(main())
