# -*- coding: utf-8 -*-
"""End-to-end probe for the native Rust wavtool (chain-call, presamp-style,
R.wav rests, envelopes, temp.bat last-note detection, @tempo+corr lengths)."""
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_EXE = os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe")
EXE = os.environ.get("NEW_EXE", os.path.abspath(DEFAULT_EXE))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_wavtool_e2e")
shutil.rmtree(ROOT, ignore_errors=True)
os.makedirs(ROOT)
FS = 44100
fails = []


def check(ok, name, detail=""):
    print(("PASS " if ok else "FAIL ") + name + ((" :: " + detail) if detail and not ok else ""))
    if not ok:
        fails.append(name)


def tone(dur_s, freq=220.0, amp=0.5, fs=FS, phase0=0.0):
    n = int(round(fs * dur_s))
    return [amp * math.sin(2.0 * math.pi * freq * i / fs + phase0) for i in range(n)]


def write_wav(path, samples, fs=FS, channels=1, bits=16):
    data = bytearray()
    for s in samples:
        v = max(-1.0, min(1.0, s))
        for _ in range(channels):
            if bits == 16:
                data += struct.pack("<h", int(round(v * 32767)))
            else:
                data += struct.pack("<i", int(round(v * 8388607)))[:3]
    block = channels * (bits // 8)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack(
        "<IHHIIHH", 16, 1, channels, fs, fs * block, block, bits) + b"data" + struct.pack("<I", len(data))
    with open(path, "wb") as f:
        f.write(hdr + bytes(data))


def read_wav(path):
    with wave.open(path, "rb") as w:
        ch = w.getnchannels()
        fs = w.getframerate()
        bits = w.getsampwidth() * 8
        raw = w.readframes(w.getnframes())
    if bits == 16:
        vals = struct.unpack("<%dh" % (len(raw) // 2), raw)
        scale = 32768.0
    else:
        vals = struct.unpack("<%di" % (len(raw) // 4), raw)
        scale = 2147483648.0
    mono = [vals[i] / scale for i in range(0, len(vals), ch)]
    return fs, ch, bits, mono


def run(args, cwd=None):
    p = subprocess.run([EXE] + args, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120)
    return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")


def env11(p1=0, p2=0, p3=0, v1=100, v2=100, v3=100, v4=100, overlap=0, p4=0, p5=0, v5=100):
    return [str(x) for x in (p1, p2, p3, v1, v2, v3, v4, overlap, p4, p5, v5)]


def is_wav(path):
    with open(path, "rb") as f:
        h = f.read(12)
    return len(h) >= 12 and h[:4] == b"RIFF" and h[8:12] == b"WAVE"


def peak(xs):
    return max((abs(x) for x in xs), default=0.0)


# --- 1. Chain-call phrase ------------------------------------------------
d1 = os.path.join(ROOT, "chain")
os.makedirs(d1)
a = os.path.join(d1, "res-aaaa.wav")
b = os.path.join(d1, "res-bbbb.wav")
c = os.path.join(d1, "res-cccc.wav")
write_wav(a, tone(0.20, 220.0, 0.5))
write_wav(b, tone(0.20, 330.0, 0.4))
write_wav(c, tone(0.20, 440.0, 0.3))
out = os.path.join(d1, "phrase.wav")

rc, _, err = run([out, a, "0", "100"] + env11(overlap=0))
check(rc == 0, "chain first call rc=0", err)
check(os.path.isfile(out) and not is_wav(out), "chain first call stores an index (not a WAV yet)")
rc, _, err = run([out, b, "0", "100"] + env11(overlap=20))
check(rc == 0 and not is_wav(out), "chain second call appends index", err)
rc, _, err = run([out, c, "0", "100"] + env11(overlap=10) + ["LAST_NOTE"])
check(rc == 0, "chain LAST_NOTE rc=0", err)
check(is_wav(out), "chain last call renders a WAV")
fs, ch, bits, mono = read_wav(out)
expect = int(round((0.1 + 0.1 - 0.02 + 0.1 - 0.01) * FS))
check(fs == 44100 and ch == 1 and bits == 16, "chain output is mono 16-bit 44.1 kHz", f"{fs}/{ch}/{bits}")
check(abs(len(mono) - expect) <= 1, "chain output length = len1+len2-ov2+len3-ov3", f"{len(mono)} vs {expect}")
# Region peaks: note 1 alone 0..80ms; overlap 1+2 80..100ms (0.5 + 0.4);
# note 2 alone 100..180ms (0.4); overlap 2+3 180..190ms (0.4 + 0.3);
# note 3 alone 190..270ms (0.3).
check(abs(peak(mono[: int(0.08 * FS)]) - 0.5) < 0.02, "chain note 1 alone amplitude", str(peak(mono[: int(0.08 * FS)])))
check(peak(mono[int(0.082 * FS): int(0.098 * FS)]) > 0.6, "chain overlap 1+2 sums both notes", str(peak(mono[int(0.082 * FS): int(0.098 * FS)])))
check(abs(peak(mono[int(0.11 * FS): int(0.17 * FS)]) - 0.4) < 0.02, "chain note 2 alone amplitude")
check(peak(mono[int(0.172 * FS): int(0.178 * FS)]) > 0.45, "chain overlap 2+3 sums both notes", str(peak(mono[int(0.172 * FS): int(0.178 * FS)])))
check(abs(peak(mono[int(0.20 * FS): int(0.26 * FS)]) - 0.3) < 0.02, "chain note 3 alone amplitude")

# --- 2. temp.bat last-note detection (OpenUtau / UTAU style) -------------
d2 = os.path.join(ROOT, "tempbat")
os.makedirs(d2)
write_wav(os.path.join(d2, "res-1111.wav"), tone(0.10, 220.0, 0.5))
write_wav(os.path.join(d2, "res-2222.wav"), tone(0.10, 330.0, 0.5))
with open(os.path.join(d2, "temp.bat"), "w", encoding="utf-8", newline="\r\n") as f:
    f.write("@set cachedir=C:\\cache\r\n")
    f.write("@set output=phrase.wav\r\n")
    f.write('@set temp="%cachedir%\\res-1111.wav"\r\n')
    f.write("@call %helper% a\r\n")
    f.write('@set temp="%cachedir%\\res-2222.wav"\r\n')
    f.write("@call %helper% b\r\n")
out2 = "phrase.wav"
rc, _, err = run([out2, os.path.join(d2, "res-1111.wav"), "0", "100"] + env11(overlap=0), cwd=d2)
check(rc == 0 and not is_wav(os.path.join(d2, out2)), "temp.bat: first call not last yet", err)
rc, _, err = run([out2, os.path.join(d2, "res-2222.wav"), "0", "100"] + env11(overlap=10), cwd=d2)
check(rc == 0 and is_wav(os.path.join(d2, out2)), "temp.bat: last @set temp= note triggers render", err)
if is_wav(os.path.join(d2, out2)):
    _, _, _, m2 = read_wav(os.path.join(d2, out2))
    check(abs(len(m2) - int(round(0.19 * FS))) <= 1, "temp.bat phrase length", str(len(m2)))

# --- 3. Rest notes (R.wav) and @tempo+corr length ------------------------
d3 = os.path.join(ROOT, "rest")
os.makedirs(d3)
a3 = os.path.join(d3, "res-a.wav")
rest3 = os.path.join(d3, "R.wav")
out3 = os.path.join(d3, "phrase.wav")
write_wav(a3, tone(0.20, 220.0, 0.5))
run([out3, a3, "0", "100"] + env11(overlap=0))
rc, _, err = run([out3, rest3, "0", "480@120+0"] + env11(overlap=0) + ["LAST_NOTE"])
check(rc == 0 and is_wav(out3), "rest note with @tempo+corr renders", err)
if is_wav(out3):
    _, _, _, m3 = read_wav(out3)
    check(abs(len(m3) - int(round(0.60 * FS))) <= 1, "length '480@120+0' = 0.5 s; missing R.wav is silence", f"{len(m3)}")
    check(peak(m3[int(0.15 * FS): int(0.55 * FS)]) < 1e-6, "rest region is silent")

# --- 4. Envelope fade-in/out --------------------------------------------
d4 = os.path.join(ROOT, "env")
os.makedirs(d4)
a4 = os.path.join(d4, "res-a.wav")
out4 = os.path.join(d4, "phrase.wav")
write_wav(a4, [0.5] * int(0.4 * FS))  # constant 0.5
# p1=0, p2=20ms fade-in to v2=100, v1=0; p3=40ms fade-out from v3=100 to v4=0; p4=0.
rc, _, err = run([out4, a4, "0", "300", "0", "20", "40", "0", "100", "100", "0", "0", "0", "0", "100", "LAST_NOTE"])
check(rc == 0 and is_wav(out4), "envelope call renders", err)
if is_wav(out4):
    _, _, _, m4 = read_wav(out4)
    check(len(m4) == int(round(0.3 * FS)), "envelope note length", str(len(m4)))
    mid = m4[int(0.15 * FS)]
    early = m4[int(0.010 * FS)]  # 50% of fade-in
    late = m4[int((0.3 - 0.020) * FS)]  # 50% of fade-out
    check(abs(mid - 0.5) < 0.01, "envelope sustain = full amplitude", str(mid))
    check(abs(early - 0.25) < 0.02, "envelope fade-in halfway = 50%", str(early))
    check(abs(late - 0.25) < 0.02, "envelope fade-out halfway = 50%", str(late))

# --- 5. Presamp-style direct accumulation --------------------------------
d5 = os.path.join(ROOT, "presamp")
os.makedirs(d5)
inp5 = os.path.join(d5, "xxout.wav")
out5 = os.path.join(d5, "out.wav")
write_wav(inp5, tone(0.20, 220.0, 0.5))
rc, _, err = run([out5, inp5, "0", "100"] + env11(overlap=0))
check(rc == 0 and is_wav(out5), "presamp first call writes output WAV", err)
fs5, _, _, m5a = read_wav(out5)
check(abs(len(m5a) - int(round(0.1 * FS))) <= 1, "presamp first call length", str(len(m5a)))
# 50 ms overlap of a 100 ms note at 220 Hz keeps the second note in phase
# (50 ms is 11 whole periods), so the overlap doubles to ~1.0.
rc, _, err = run([out5, inp5, "0", "100"] + env11(overlap=50))
check(rc == 0 and is_wav(out5), "presamp second call keeps WAV", err)
_, _, _, m5 = read_wav(out5)
check(abs(len(m5) - int(round(0.150 * FS))) <= 1, "presamp second call length = 100+100-50 ms", str(len(m5)))
check(abs(peak(m5[int(0.055 * FS): int(0.095 * FS)]) - 1.0) < 0.03, "presamp overlap sums to double amplitude", str(peak(m5[int(0.055 * FS): int(0.095 * FS)])))

# --- 6. Different input formats (48 kHz stereo 24-bit) --------------------
d6 = os.path.join(ROOT, "fmt")
os.makedirs(d6)
inp6 = os.path.join(d6, "res-48k.wav")
out6 = os.path.join(d6, "phrase.wav")
write_wav(inp6, tone(0.25, 440.0, 0.5, fs=48000), fs=48000, channels=2, bits=24)
rc, _, err = run([out6, inp6, "0", "100"] + env11(overlap=0) + ["LAST_NOTE"])
check(rc == 0 and is_wav(out6), "48 kHz stereo 24-bit input renders", err)
if is_wav(out6):
    fs6, ch6, bits6, m6 = read_wav(out6)
    check(fs6 == 44100 and ch6 == 1 and bits6 == 16, "output converted to mono 16-bit 44.1 kHz")
    check(abs(len(m6) - int(round(0.1 * FS))) <= 2, "resampled note length", str(len(m6)))
    check(abs(peak(m6) - 0.5) < 0.05, "resampled note amplitude", str(peak(m6)))

# --- 7. Offset handling ---------------------------------------------------
d7 = os.path.join(ROOT, "offset")
os.makedirs(d7)
inp7 = os.path.join(d7, "res-off.wav")
out7 = os.path.join(d7, "phrase.wav")
# First 100 ms silence, then 300 ms of 0.5 amplitude.
write_wav(inp7, [0.0] * int(0.1 * FS) + [0.5] * int(0.3 * FS))
rc, _, err = run([out7, inp7, "100", "150"] + env11(overlap=0) + ["LAST_NOTE"])
check(rc == 0 and is_wav(out7), "offset call renders", err)
if is_wav(out7):
    _, _, _, m7 = read_wav(out7)
    check(len(m7) == int(round(0.15 * FS)), "offset note length", str(len(m7)))
    check(abs(m7[int(0.05 * FS)] - 0.5) < 0.01, "offset skips leading silence", str(m7[int(0.05 * FS)]))

# --- 8. Error handling ---------------------------------------------------
rc, _, err = run([out7])
check(rc != 0, "too few wavtool arguments fail cleanly", err)

# --- 9. Resampler output feeds the native wavtool -------------------------
d8 = os.path.join(ROOT, "resampler")
os.makedirs(d8)
src8 = os.path.join(d8, "ka.wav")
res8 = os.path.join(d8, "res-ka.wav")
out8 = os.path.join(d8, "phrase.wav")
write_wav(src8, tone(0.30, 220.0, 0.5))
rc, _, err = run([src8, res8, "C4", "100", "g0B0H0P86", "0", "200", "80", "40", "100", "0", "!120", "AA#20#"])
check(rc == 0 and is_wav(res8), "resampler render succeeds", err)
rc, _, err = run([out8, res8, "0", "200@120+0"] + env11(overlap=0) + ["LAST_NOTE"])
check(rc == 0 and is_wav(out8), "native wavtool accepts resampler output", err)
if is_wav(out8):
    _, _, _, m8 = read_wav(out8)
    # 200 ticks at 120 bpm = 0.20833 s.
    check(abs(len(m8) - int(round(0.2 * 0.125 / 120.0 * FS * 1000))) <= 2 or abs(len(m8) - int(round((200 * 0.125 / 120.0) * FS))) <= 2,
          "200@120 length parsed", str(len(m8)))
    check(peak(m8) > 0.05, "phrase has audio", str(peak(m8)))

print("FAILURES:", len(fails))
if fails:
    print("FAILED:", ", ".join(fails))
sys.exit(1 if fails else 0)
