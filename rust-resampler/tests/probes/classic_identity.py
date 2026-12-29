# -*- coding: utf-8 -*-
"""Classic identity probe.

Locks three contracts that must never drift between releases:
  1. otogen `--effort low` (= 1 pass) timing is byte-identical to the
     classic release output for a deterministic synthetic bank (golden SHA).
  2. `--effort low`, `--effort custom=1` and `--passes 1` agree byte-for-byte.
  3. The resampler DSP path is deterministic (two renders are byte-identical)
     and non-trivial.
"""
import hashlib
import os
import shutil
import struct
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.environ.get("NEW_EXE") or os.path.abspath(
    os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe"))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_classic_identity")
FS = 44100

# SHA-256 of the low-effort oto.ini for the synthetic bank below. This value
# is the v1.3.0 classic timing output; it must never change.
LOW_GOLDEN = "1e262ab425147e02410c5399dbb5c549fb7533490f0f6ffde51fcb768f5264f3"

fails = []


def check(ok, name, detail=""):
    print(("PASS " if ok else "FAIL ") + name + ((" :: " + detail) if detail and not ok else ""))
    if not ok:
        fails.append(name)


def tri_wave(n, period, amp):
    """Deterministic integer triangle wave (no libm, identical everywhere)."""
    out = []
    half = period // 2
    for i in range(n):
        ph = i % period
        v = ph if ph < half else period - ph
        out.append(amp * (2.0 * v / (half - 1) - 1.0) if half > 1 else 0.0)
    return out


def voice(parts):
    """parts: list of (ms, period_samples, amp). Exact integer sample counts."""
    out = []
    for ms, period, amp in parts:
        n = (FS * ms) // 1000
        out.extend(tri_wave(n, period, amp))
    return out


def write_wav(path, samples):
    data = b"".join(struct.pack("<h", max(-32767, min(32767, int(round(s * 32767))))) for s in samples)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack(
        "<IHHIIHH", 16, 1, 1, FS, FS * 2, 2, 16) + b"data" + struct.pack("<I", len(data))
    with open(path, "wb") as f:
        f.write(hdr + data)


def run(args, timeout=600):
    p = subprocess.run([EXE] + args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
    return p.returncode, p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")


def build_bank(dst):
    os.makedirs(dst, exist_ok=True)
    # CV-style samples: short silence, voiced body, silence.
    cv = voice([(25, 220, 0.0), (220, 200, 0.75), (35, 220, 0.0)])
    for name in ["ka.wav", "ki.wav", "ku.wav", "ke.wav", "ko.wav", "shi.wav", "n.wav", "a.wav", "i.wav"]:
        write_wav(os.path.join(dst, name), cv)
    # Multi-mora sequence: 8 x 190 ms voiced segments with short low-energy gaps.
    seq = []
    for k in range(8):
        seq += voice([(18, 220, 0.0), (165, 190 + k * 7, 0.7), (12, 220, 0.08)])
    write_wav(os.path.join(dst, "ka-ki-ku-ke-ko-ka-N-ka.wav"), seq)


def sha(data):
    return hashlib.sha256(data).hexdigest()


shutil.rmtree(ROOT, ignore_errors=True)
bank = os.path.join(ROOT, "bank")
build_bank(bank)

outs = {}
for label, extra in [
    ("low", ["--effort", "low"]),
    ("custom1", ["--effort", "custom=1"]),
    ("passes1", ["--passes", "1"]),
]:
    if os.path.exists(os.path.join(bank, "oto.ini")):
        os.remove(os.path.join(bank, "oto.ini"))
    for f in ("oto.ini.bak",):
        p = os.path.join(bank, f)
        if os.path.exists(p):
            os.remove(p)
    rc, out = run([bank, "--type", "cv", "--format", "romaji", "--encoding", "utf-8", "--no-corpus"] + extra)
    oto = os.path.join(bank, "oto.ini")
    check(rc == 0 and os.path.isfile(oto), "low identity: %s renders" % label, out[-400:])
    if os.path.isfile(oto):
        outs[label] = open(oto, "rb").read()
        print("  %-8s %6d bytes  sha256=%s" % (label, len(outs[label]), sha(outs[label])[:16]))

if "low" in outs:
    got = sha(outs["low"])
    check(got == LOW_GOLDEN, "low-effort oto.ini matches the classic golden SHA-256",
          "got %s want %s" % (got[:16], LOW_GOLDEN[:16]))
    for label in ("custom1", "passes1"):
        check(outs.get(label) == outs["low"], "%s output is byte-identical to low" % label)

# --- Resampler determinism and sanity -------------------------------------
res_dir = os.path.join(ROOT, "resampler")
os.makedirs(res_dir)
src = os.path.join(res_dir, "ka.wav")
write_wav(src, voice([(40, 220, 0.0), (260, 200, 0.7), (40, 220, 0.0)]))
o1 = os.path.join(res_dir, "o1.wav")
o2 = os.path.join(res_dir, "o2.wav")
call_tail = ["A4", "100", "g0B0H0P86", "0", "300", "80", "40", "100", "0", "!120", "AA#20#"]
rc1, out1 = run([src, "nul"] + call_tail)
check(rc1 == 0 and not os.path.exists(o1), "analysis-only (nul) call succeeds without writing", out1[-300:])
rc1, out1 = run([src, o1] + call_tail)
rc2, out2 = run([src, o2] + call_tail)
check(rc1 == 0 and rc2 == 0 and os.path.isfile(o1) and os.path.isfile(o2), "resampler renders", out1 + out2)
if os.path.isfile(o1) and os.path.isfile(o2):
    d1 = open(o1, "rb").read()
    d2 = open(o2, "rb").read()
    check(d1 == d2, "resampler output is deterministic (byte-identical)")
    check(len(d1) > 44 + 44100 * 2 * 0.2, "resampler output has the expected length", str(len(d1)))
    check(d1 != b"\x00" * len(d1), "resampler output is non-trivial")

# --- Version / help / selftest -------------------------------------------
rc, out = run(["--version"])
check(rc == 0 and "moresampler-rs" in out, "--version works", out)
rc, out = run(["--selftest"])
check(rc == 0 and "selftest: OK" in out, "--selftest passes", out)
rc, out = run(["--help"])
check(rc == 0 and "Wavtool" in out or "wavtool" in out, "--help describes wavtool mode", out[:200])

shutil.rmtree(ROOT, ignore_errors=True)
print("FAILURES:", len(fails))
sys.exit(1 if fails else 0)
