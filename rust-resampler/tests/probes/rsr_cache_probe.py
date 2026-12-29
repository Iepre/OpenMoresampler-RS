# -*- coding: utf-8 -*-
"""Analysis cache (.rsr) probe: warm-cache renders are byte-identical to cold
renders, `_f` never reads or writes the cache, and corrupt caches regenerate."""
import hashlib
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.environ.get("NEW_EXE") or os.path.abspath(
    os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe"))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_rsr_probe")
FS = 44100
fails = []


def check(ok, name, detail=""):
    print(("PASS " if ok else "FAIL ") + name + ((" :: " + detail) if detail and not ok else ""))
    if not ok:
        fails.append(name)


def write_wav(path, samples, fs=FS):
    data = b"".join(struct.pack("<h", max(-32767, min(32767, int(round(s * 32767))))) for s in samples)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack(
        "<IHHIIHH", 16, 1, 1, fs, fs * 2, 2, 16) + b"data" + struct.pack("<I", len(data))
    with open(path, "wb") as f:
        f.write(hdr + data)


def run(flags, inp, out):
    cmd = [EXE, inp, out, "A4", "100", flags, "0", "400", "80", "40", "100", "0", "!120", "AA#20#"]
    p = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=180)
    return p.returncode, p.stderr.decode("utf-8", "replace")


def sha(path):
    return hashlib.sha256(open(path, "rb").read()).hexdigest()[:16]


shutil.rmtree(ROOT, ignore_errors=True)
os.makedirs(ROOT)
inp = os.path.join(ROOT, "in.wav")
# 0.6 s triangle-wave voice with 200 Hz fundamental.
samples = []
for i in range(int(FS * 0.6)):
    ph = (i * 200) % FS
    v = ph / 100.0 if ph < FS // 2 else (FS - ph) / 100.0
    env = min(1.0, i / 400.0, (len(range(int(FS * 0.6))) - i) / 800.0)
    samples.append(0.7 * env * (2.0 * v - 1.0))
write_wav(inp, samples)
rsr = os.path.join(ROOT, "in.rsr")

o_f = os.path.join(ROOT, "out_f.wav")
o_n = os.path.join(ROOT, "out_n.wav")
o_f2 = os.path.join(ROOT, "out_f2.wav")

rc1, e1 = run("g0B0H0P86_f", inp, o_f)
check(rc1 == 0 and os.path.isfile(o_f), "_f render succeeds", e1)
check(not os.path.exists(rsr), "_f does not create .rsr")

rc2, e2 = run("g0B0H0P86", inp, o_n)
check(rc2 == 0 and os.path.isfile(rsr), "normal render creates .rsr", e2)
check(os.path.isfile(o_n) and sha(o_f) == sha(o_n), "cold _f output equals cached-path output")

rc3, e3 = run("g0B0H0P86", inp, os.path.join(ROOT, "out_warm.wav"))
check(rc3 == 0 and sha(o_f) == sha(os.path.join(ROOT, "out_warm.wav")), "warm cache render is byte-identical")
check(open(rsr, "rb").read()[:4] == b"RSR1", ".rsr starts with RSR1 magic")

# Corrupt cache: _f must neither read nor rewrite it.
open(rsr, "wb").write(b"RSR1corrupt")
mt_before = os.stat(rsr).st_mtime_ns
time.sleep(0.02)
rc4, e4 = run("g0B0H0P86_f", inp, o_f2)
mt_after = os.stat(rsr).st_mtime_ns
check(rc4 == 0 and sha(o_f2) == sha(o_f), "_f ignores a corrupt cache and renders identical audio", e4)
check(mt_after == mt_before and open(rsr, "rb").read() == b"RSR1corrupt", "_f leaves an existing .rsr untouched")

# A normal render regenerates the corrupt cache and still matches.
rc5, e5 = run("g0B0H0P86", inp, os.path.join(ROOT, "out_regen.wav"))
check(rc5 == 0 and sha(os.path.join(ROOT, "out_regen.wav")) == sha(o_f), "corrupt cache regenerates with identical audio", e5)
check(open(rsr, "rb").read()[:4] == b"RSR1", "regenerated cache has valid magic")

# Stale input (different content) must not reuse the old cache: the render
# still succeeds and updates the sidecar.
samples2 = [0.5 * s for s in samples]
write_wav(inp, samples2)
o6 = os.path.join(ROOT, "out_changed.wav")
rc6, e6 = run("g0B0H0P86", inp, o6)
check(rc6 == 0 and os.path.isfile(o6), "render after input change succeeds", e6)
check(sha(o6) != sha(o_f), "changed input is re-analyzed (different output)")

shutil.rmtree(ROOT, ignore_errors=True)
print("FAILURES:", len(fails))
sys.exit(1 if fails else 0)
