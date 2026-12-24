#!/usr/bin/env python3
"""So sánh nhanh moresampler gốc (32-bit) với moresampler-rs trên cùng một lời gọi.

Ví dụ:
  python tools/compare.py ^
      --ref "C:\\Users\\...\\Resamplers\\moresampler.exe" ^
      --new "C:\\Users\\...\\Resamplers\\MoresamplerRS\\moresampler-rs.exe" ^
      --in "C:\\...\\Cache\\src-xxxx.wav" ^
      -- A4 119 "g0B0H0P86" 0 350 150 50 100 0 !120 "AA#40#"

Cần: Python 3 + numpy.
"""
import argparse
import os
import subprocess
import sys
import tempfile
import time
import wave

import numpy as np


def load_wav(path):
    w = wave.open(path, "rb")
    fs, sw, ch, n = w.getframerate(), w.getsampwidth(), w.getnchannels(), w.getnframes()
    raw = w.readframes(n)
    w.close()
    if sw == 2:
        d = np.frombuffer(raw, dtype="<i2").astype(float) / 32768.0
    elif sw == 1:
        d = (np.frombuffer(raw, dtype=np.uint8).astype(float) - 128.0) / 128.0
    elif sw == 3:
        b = np.frombuffer(raw, dtype=np.uint8).reshape(-1, 3)
        v = b[:, 0].astype(np.int32) | (b[:, 1].astype(np.int32) << 8) | (b[:, 2].astype(np.int32) << 16)
        v = np.where(v >= 0x800000, v - 0x1000000, v)
        d = v.astype(float) / 8388608.0
    else:
        d = np.frombuffer(raw, dtype="<i4").astype(float) / 2147483648.0
    if ch > 1:
        d = d.reshape(-1, ch).mean(axis=1)
    return fs, d


def yin(s, fs, fmin=60.0, fmax=1000.0, thr=0.12):
    s = s - s.mean()
    n = len(s)
    if np.sqrt((s * s).mean()) < 0.0035:
        return 0.0
    tau_min, tau_max = max(2, int(fs / fmax)), min(int(fs / fmin), n // 2)
    w = n - tau_max
    if w < 32 or tau_max <= tau_min + 2:
        return 0.0
    a = s[:w]
    cc = np.correlate(s, a, "valid")
    cs = np.concatenate([[0.0], np.cumsum(s * s)])
    d = np.full(tau_max + 1, np.inf)
    d[1:] = cs[w] + (cs[1 + w:tau_max + 1 + w] - cs[1:tau_max + 1]) - 2 * cc[1:tau_max + 1]
    d[0] = 0.0
    cm = np.ones_like(d)
    run = 0.0
    for tau in range(1, tau_max + 1):
        run += d[tau]
        cm[tau] = d[tau] * tau / run if run > 0 else 1.0
    cand = None
    for tau in range(tau_min, tau_max):
        if cm[tau] < thr and cm[tau] <= cm[tau + 1] and cm[tau] <= cm[tau - 1]:
            cand = tau
            break
    if cand is None:
        cand = tau_min + int(np.argmin(cm[tau_min:tau_max]))
        if cm[cand] > 0.35:
            return 0.0
    if 0 < cand < tau_max:
        a0, b0, c0 = cm[cand - 1], cm[cand], cm[cand + 1]
        den = a0 - 2 * b0 + c0
        tau = cand + (0.5 * (a0 - c0) / den if abs(den) > 1e-12 else 0.0)
    else:
        tau = float(cand)
    return fs / tau


def f0_track(d, fs, hop=0.01, win=0.04):
    n, h = int(fs * win), int(fs * hop)
    return np.array([yin(d[i:i + n], fs) for i in range(0, max(1, len(d) - n + 1), h)])


def envelope(d, fs, block=0.01):
    b = int(fs * block)
    return np.array([np.sqrt((d[i:i + b] ** 2).mean()) for i in range(0, len(d) - b + 1, b)])


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ref", required=True, help="moresampler.exe gốc (32-bit)")
    ap.add_argument("--new", required=True, help="moresampler-rs.exe")
    ap.add_argument("--in", dest="inp", required=True, help="WAV đầu vào")
    ap.add_argument("--keep", help="thư mục giữ lại file đầu ra (mặc định: thư mục tạm)")
    ap.add_argument("call", nargs=argparse.REMAINDER, help="các đối số sau đường dẫn in/out (bắt đầu bằng --)")
    a = ap.parse_args()
    call = a.call[1:] if a.call and a.call[0] == "--" else a.call
    if not call:
        ap.error("thiếu đối số cho resampler (xem ví dụ ở --help)")
    work = a.keep or tempfile.mkdtemp(prefix="mrs_cmp_")
    os.makedirs(work, exist_ok=True)
    inp = os.path.join(work, "in.wav")
    if os.path.abspath(a.inp) != os.path.abspath(inp):
        import shutil
        shutil.copyfile(a.inp, inp)
    out_ref, out_new = os.path.join(work, "ref.wav"), os.path.join(work, "new.wav")
    for exe, out in ((a.ref, out_ref), (a.new, out_new)):
        t0 = time.time()
        p = subprocess.run([exe, inp, out] + call, cwd=work, capture_output=True, timeout=120)
        print(f"{os.path.basename(exe):22s} rc={p.returncode} time={time.time()-t0:.3f}s")
        if p.returncode != 0:
            print(p.stderr.decode(errors="replace")[-400:])
            return 1
    fs_r, r = load_wav(out_ref)
    fs_n, n = load_wav(out_new)
    for name, fs, d in (("ref", fs_r, r), ("new", fs_n, n)):
        print(f"{name}: fs={fs} frames={len(d)} dur={len(d)/fs:.4f}s peak={np.abs(d).max():.3f} rms={np.sqrt((d*d).mean()):.4f}")
    if fs_r != fs_n:
        print("Khác tần số mẫu!")
        return 2
    m = min(len(r), len(n))
    er, en = envelope(r[:m], fs_r), envelope(n[:m], fs_r)
    k = min(len(er), len(en))
    corr = float(np.corrcoef(er[:k], en[:k])[0, 1]) if er[:k].std() > 0 and en[:k].std() > 0 else 0.0
    fr, fn = f0_track(r[:m], fs_r), f0_track(n[:m], fs_r)
    kf = min(len(fr), len(fn))
    fr, fn = fr[:kf], fn[:kf]
    both = (fr > 0) & (fn > 0)
    if both.sum():
        cents = np.abs(1200 * np.log2(fn[both] / fr[both]))
        print(f"envelope corr={corr:.3f}; F0 median diff={np.median(cents):.1f} cents, within 50c={100*(cents<50).mean():.0f}% ({both.sum()} frames)")
    else:
        print(f"envelope corr={corr:.3f}; không có khung hữu thanh chung")
    print(f"outputs: {out_ref} | {out_new}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
