#!/usr/bin/env python3
"""Analyze and compare WAV files for instrument synthesis modeling.

Reports duration, levels (peak/RMS dBFS), stereo correlation, attack/decay/tail
envelope metrics, spectral centroid over time, estimated fundamental, and top
harmonic/inharmonic partials.
"""

import argparse
import math
import sys
import wave
import numpy as np


def load_wav(path: str) -> tuple[int, np.ndarray]:
    with wave.open(path, "rb") as w:
        ch = w.getnchannels()
        sw = w.getsampwidth()
        sr = w.getframerate()
        n = w.getnframes()
        raw = w.readframes(n)
    if sw == 2:
        data = np.frombuffer(raw, dtype=np.int16).astype(np.float64) / 32768.0
    elif sw == 4:
        data = np.frombuffer(raw, dtype=np.int32).astype(np.float64) / 2147483648.0
    elif sw == 1:
        data = (np.frombuffer(raw, dtype=np.uint8).astype(np.float64) - 128.0) / 128.0
    else:
        raise ValueError(f"Unsupported sample width: {sw} bytes")
    if ch > 1:
        data = data.reshape(-1, ch)
    else:
        data = data.reshape(-1, 1)
    return sr, data


def db(val: float, floor: float = -120.0) -> float:
    return 20.0 * math.log10(max(val, 10.0 ** (floor / 20.0)))


def spectral_centroid(sig: np.ndarray, sr: int) -> float:
    if len(sig) < 64:
        return 0.0
    win = np.hanning(len(sig))
    mag = np.abs(np.fft.rfft(sig * win))
    freqs = np.fft.rfftfreq(len(sig), 1.0 / sr)
    denom = float(np.sum(mag))
    if denom <= 1e-12:
        return 0.0
    return float(np.sum(freqs * mag) / denom)


def top_partials(sig: np.ndarray, sr: int, count: int = 12) -> tuple[float, list[tuple[float, float, float]]]:
    n = min(len(sig), 32768)
    if n < 256:
        return 0.0, []
    seg = sig[:n] * np.hanning(n)
    mag = np.abs(np.fft.rfft(seg))
    freqs = np.fft.rfftfreq(n, 1.0 / sr)

    # Ignore DC / sub-rumble below 25 Hz
    min_bin = int(np.searchsorted(freqs, 25.0))
    mag_work = mag.copy()
    mag_work[:min_bin] = 0.0

    # Find local peaks
    peaks = []
    for i in range(max(1, min_bin), len(mag_work) - 1):
        if mag_work[i] > mag_work[i - 1] and mag_work[i] >= mag_work[i + 1]:
            peaks.append((float(mag_work[i]), float(freqs[i])))
    peaks.sort(reverse=True)
    if not peaks:
        return 0.0, []

    ref_mag = peaks[0][0]
    # Estimate fundamental as the lowest-frequency strong peak (>= -18 dB of max)
    strong = [f for m, f in peaks if m >= ref_mag * 0.125]
    f0 = min(strong) if strong else peaks[0][1]

    out = []
    for m, f in peaks[:count]:
        ratio = f / f0 if f0 > 0 else 0.0
        rel_db = db(m / ref_mag)
        out.append((f, ratio, rel_db))
    return f0, out


def analyze(path: str) -> dict:
    sr, data = load_wav(path)
    ch = data.shape[1]
    mono = np.mean(data, axis=1)
    dur = len(mono) / sr

    peak = float(np.max(np.abs(data))) if data.size else 0.0
    rms = float(np.sqrt(np.mean(mono ** 2))) if mono.size else 0.0

    if ch >= 2 and np.std(data[:, 0]) > 1e-9 and np.std(data[:, 1]) > 1e-9:
        stereo_corr = float(np.corrcoef(data[:, 0], data[:, 1])[0, 1])
    else:
        stereo_corr = 1.0

    # Envelope (10 ms RMS frames)
    hop = max(1, int(sr * 0.010))
    n_frames = max(1, len(mono) // hop)
    frames = mono[: n_frames * hop].reshape(n_frames, hop)
    env = np.sqrt(np.mean(frames ** 2, axis=1))
    env_peak = float(np.max(env)) if env.size else 0.0
    peak_idx = int(np.argmax(env)) if env.size else 0

    # Onset: first frame > -40 dB of peak
    thresh_on = env_peak * 0.01
    onset_idx = int(np.argmax(env >= thresh_on)) if env_peak > 0 else 0

    # Attack: onset to 90% of peak
    thresh_90 = env_peak * 0.90
    after_on = env[onset_idx:]
    a90_rel = int(np.argmax(after_on >= thresh_90)) if np.any(after_on >= thresh_90) else 0
    attack_ms = a90_rel * 10.0

    # Active duration: onset to last frame > -40 dB of peak
    above = np.where(env >= thresh_on)[0]
    end_idx = int(above[-1]) if len(above) else onset_idx
    active_ms = max(0.0, (end_idx - onset_idx + 1) * 10.0)

    # Windowed spectral centroids (attack, sustain, tail)
    s_on = onset_idx * hop
    win_len = min(len(mono) - s_on, int(sr * 0.12))
    c_attack = spectral_centroid(mono[s_on : s_on + win_len], sr) if win_len > 128 else 0.0

    s_mid = min(len(mono), s_on + max(int(sr * 0.25), (end_idx - onset_idx) * hop // 3))
    mid_len = min(len(mono) - s_mid, int(sr * 0.35))
    c_sustain = spectral_centroid(mono[s_mid : s_mid + mid_len], sr) if mid_len > 128 else 0.0

    s_tail = min(len(mono), s_on + int((end_idx - onset_idx) * hop * 0.75))
    tail_len = min(len(mono) - s_tail, int(sr * 0.25))
    c_tail = spectral_centroid(mono[s_tail : s_tail + tail_len], sr) if tail_len > 128 else 0.0

    # Decay level ratios relative to peak
    def level_at_ms(offset_ms: float) -> float:
        idx = onset_idx + int(offset_ms / 10.0)
        if 0 <= idx < len(env) and env_peak > 0:
            return db(float(env[idx]) / env_peak)
        return -120.0

    f0, partials = top_partials(mono[s_mid : s_mid + min(len(mono) - s_mid, 32768)], sr, count=10)
    if not partials:
        f0, partials = top_partials(mono[s_on : s_on + min(len(mono) - s_on, 32768)], sr, count=10)

    return {
        "path": path,
        "sr": sr,
        "ch": ch,
        "dur": dur,
        "peak_db": db(peak),
        "rms_db": db(rms),
        "stereo_corr": stereo_corr,
        "attack_ms": attack_ms,
        "peak_ms": max(0.0, (peak_idx - onset_idx) * 10.0),
        "active_ms": active_ms,
        "lvl_100ms": level_at_ms(100),
        "lvl_300ms": level_at_ms(300),
        "lvl_1000ms": level_at_ms(1000),
        "c_attack": c_attack,
        "c_sustain": c_sustain,
        "c_tail": c_tail,
        "f0": f0,
        "partials": partials,
    }


def print_report(info: dict) -> None:
    print(f"=== {info['path']} ===")
    print(f"Format:   {info['sr']} Hz, {info['ch']} ch, {info['dur']:.2f} s")
    print(f"Levels:   peak {info['peak_db']:.2f} dBFS | rms {info['rms_db']:.2f} dBFS | stereo corr {info['stereo_corr']:.3f}")
    print(f"Envelope: attack(90%) {info['attack_ms']:.0f} ms | peak {info['peak_ms']:.0f} ms | active {info['active_ms']:.0f} ms")
    print(f"Decay:    @100ms {info['lvl_100ms']:.1f} dB | @300ms {info['lvl_300ms']:.1f} dB | @1000ms {info['lvl_1000ms']:.1f} dB (rel peak)")
    print(f"Centroid: attack {info['c_attack']:.0f} Hz | sustain {info['c_sustain']:.0f} Hz | tail {info['c_tail']:.0f} Hz")
    print(f"Est. f0:  {info['f0']:.2f} Hz")
    if info["partials"]:
        print("Partials (freq Hz | ratio | rel dB):")
        for f, ratio, rdb in info["partials"]:
            print(f"  {f:8.1f} Hz | {ratio:5.2f}x | {rdb:6.1f} dB")


def print_compare(ref: dict, cand: dict) -> None:
    print(f"=== Compare: REF ({ref['path']}) vs CAND ({cand['path']}) ===")
    rows = [
        ("Peak dBFS", ref["peak_db"], cand["peak_db"], "dB"),
        ("RMS dBFS", ref["rms_db"], cand["rms_db"], "dB"),
        ("Stereo corr", ref["stereo_corr"], cand["stereo_corr"], ""),
        ("Attack 90%", ref["attack_ms"], cand["attack_ms"], "ms"),
        ("Active dur", ref["active_ms"], cand["active_ms"], "ms"),
        ("Decay @100ms", ref["lvl_100ms"], cand["lvl_100ms"], "dB"),
        ("Decay @300ms", ref["lvl_300ms"], cand["lvl_300ms"], "dB"),
        ("Decay @1000ms", ref["lvl_1000ms"], cand["lvl_1000ms"], "dB"),
        ("Centroid atk", ref["c_attack"], cand["c_attack"], "Hz"),
        ("Centroid sus", ref["c_sustain"], cand["c_sustain"], "Hz"),
        ("Centroid tail", ref["c_tail"], cand["c_tail"], "Hz"),
        ("Est. f0", ref["f0"], cand["f0"], "Hz"),
    ]
    for label, r, c, unit in rows:
        print(f"  {label:14s}: REF {r:8.1f} {unit:2s} | CAND {c:8.1f} {unit:2s} | delta {c - r:+8.1f} {unit}")


def main() -> int:
    ap = argparse.ArgumentParser(description="Analyze or compare WAV files for Linenoise instrument modeling.")
    ap.add_argument("files", nargs="+", help="One WAV to analyze, or two WAVs with --compare")
    ap.add_argument("--compare", action="store_true", help="Compare REF.wav and CAND.wav side-by-side")
    args = ap.parse_args()

    if args.compare:
        if len(args.files) != 2:
            print("error: --compare expects exactly 2 WAV files (REF CAND)", file=sys.stderr)
            return 1
        print_compare(analyze(args.files[0]), analyze(args.files[1]))
    else:
        for path in args.files:
            print_report(analyze(path))
            print()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
