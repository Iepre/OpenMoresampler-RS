# -*- coding: utf-8 -*-
"""C+V English otogen end-to-end probe against the release exe."""
import io, math, os, shutil, subprocess, sys, tempfile
sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding="utf-8", errors="replace")
HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.environ.get("NEW_EXE") or os.path.abspath(os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe"))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_cv_english_e2e")
shutil.rmtree(ROOT, ignore_errors=True)
os.makedirs(ROOT)
FS = 44100
fails = []


def check(ok, name, detail=""):
    print(("PASS " if ok else "FAIL ") + name + (("  :: " + detail) if detail and not ok else ""))
    if not ok:
        fails.append(name)


def parts_tone(parts):
    """parts: list of (dur_ms, freq_hz, amp)"""
    out = []
    phase = 0.0
    for dur, freq, amp in parts:
        n = int(FS * dur / 1000.0 + 0.5)
        for _ in range(n):
            phase += 2.0 * math.pi * freq / FS
            out.append(amp * math.sin(phase))
    return out


def write_wav(path, samples):
    import struct
    data = b"".join(struct.pack("<h", max(-32768, min(32767, int(s * 32767)))) for s in samples)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack(
        "<IHHIIHH", 16, 1, 1, FS, FS * 2, 2, 16) + b"data" + struct.pack("<I", len(data))
    open(path, "wb").write(hdr + data)


# A realistic C+V English bank (Veria/Biggity style).
bank = os.path.join(ROOT, "bank")
os.makedirs(bank)
take = parts_tone([(60, 180, 0.35), (300, 220, 0.8), (60, 200, 0.5), (120, 220, 0.0)])
ext = parts_tone([(60, 180, 0.35), (280, 220, 0.8), (60, 200, 0.5)]) \
    + parts_tone([(220, 220, 0.0)]) \
    + parts_tone([(60, 180, 0.35), (280, 330, 0.8), (60, 300, 0.5), (120, 330, 0.0)])
vowel = parts_tone([(80, 220, 0.0), (500, 220, 0.8), (120, 220, 0.0)])
diph = parts_tone([(80, 220, 0.0), (250, 220, 0.8), (250, 330, 0.6), (120, 330, 0.0)])
blend_r = parts_tone([(80, 220, 0.0), (350, 220, 0.8), (280, 160, 0.55), (120, 160, 0.0)])
blend_n = parts_tone([(80, 220, 0.0), (300, 220, 0.8), (250, 220, 0.5), (120, 220, 0.0)])
breath = parts_tone([(80, 220, 0.0), (260, 700, 0.3), (120, 700, 0.0)])
nasal = parts_tone([(80, 220, 0.0), (400, 220, 0.6), (120, 220, 0.0)])
s_ax_s = parts_tone([(200, 8000, 0.25), (250, 220, 0.75), (200, 8000, 0.2), (100, 220, 0.0)])
for name, samples in [
    ("b_ax_b.wav", take), ("b_ax_b_sil_b_iy_b.wav", ext),
    ("s_ax_s.wav", s_ax_s), ("s_ax_s_sil_s_iy_s.wav", ext),
    ("aa.wav", vowel), ("ae.wav", vowel), ("ah.wav", vowel), ("ao.wav", vowel),
    ("ax.wav", vowel), ("eh.wav", vowel), ("er.wav", vowel), ("ih.wav", vowel),
    ("iy.wav", vowel), ("uh.wav", vowel), ("uw.wav", vowel),
    ("air.wav", vowel), ("axr.wav", vowel),
    ("ea.wav", diph), ("aw.wav", diph), ("ay.wav", diph), ("ey.wav", diph),
    ("ow.wav", diph), ("oy.wav", diph),
    ("aa_r.wav", blend_r), ("ae_n.wav", blend_n), ("ae_ng.wav", blend_n),
    ("ih_r.wav", blend_r), ("uw_r.wav", blend_r),
    ("br.wav", breath), ("n.wav", nasal),
]:
    write_wav(os.path.join(bank, name), samples)

def run(args, stdin_text=None):
    data = stdin_text.encode("utf-8") if stdin_text is not None else None
    p = subprocess.run([EXE] + args, capture_output=True, input=data)
    return p.returncode, p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")

# 1. Explicit --type c+v --yes
rc, out = run(["--otogen", bank, "--type", "c+v", "--yes"])
oto = os.path.join(bank, "oto.ini")
check(rc == 0 and os.path.isfile(oto), "--type c+v --yes rc=0 + oto.ini", out)
text = io.open(oto, encoding="utf-8").read()
aliases = set()
per_file = {}
for line in text.splitlines():
    fname, rest = line.split("=", 1)
    a = rest.split(",")[0]
    aliases.add(a)
    per_file.setdefault(fname, []).append(a)
required = {"- b", "b", "b -", "- by", "by", "by -",
            "- s", "s", "s -", "_s", "- sy", "sy", "sy -", "_sy",
            "- aa", "aa", "aa -", "- ae", "ae", "ae -", "- ah", "ah", "ah -",
            "- ao", "ao", "ao -", "- ax", "ax", "ax -", "- eh", "eh", "eh -",
            "- er", "er", "er -", "- ih", "ih", "ih -", "- iy", "iy", "iy -",
            "- uh", "uh", "uh -", "- uw", "uw", "uw -",
            "- air", "air", "air -", "air-", "- axr", "axr", "axr -", "axr-",
            "- ea", "ea", "ea-", "ea -",
            "- aw", "aw", "aw-", "aw -", "- ay", "ay", "ay-", "ay -",
            "- ey", "ey", "ey-", "ey -", "- ow", "ow", "ow-", "ow -",
            "- oy", "oy", "oy-", "oy -",
            "aa r", "ar", "- ar", "ar -", "ar-",
            "ae n", "- aen", "aen", "aen -", "aen-",
            "ae ng", "- aeng", "aeng", "aeng -", "aeng-",
            "ih r", "ir", "- ir", "ir -", "ir-",
            "uw r", "ur", "- ur", "ur -", "ur-",
            "br", "- n", "n", "n -", "_n"}
missing = sorted(required - aliases)
check(not missing, "all %d required aliases present (missing: %s)" % (len(required), missing[:8]))
check("C+V English" in out, "summary names C+V English", out[-400:])
check("aliases: ARPAbet" in out, "summary names ARPAbet aliases", out[-400:])
check("timing: deterministic C+V English" in out, "summary shows deterministic timing", out[-400:])
check("effort:" not in out, "summary omits the unused effort line", out[-400:])
# timing sanity: every entry numeric and inside its recording
ok_timing = True
detail = ""
for line in text.splitlines():
    fname, rest = line.split("=", 1)
    parts = rest.split(",")
    if len(parts) != 6:
        ok_timing = False; detail = "field count: " + line; break
    try:
        off, con, cut, pre, ov = (int(x) for x in parts[1:])
    except ValueError:
        ok_timing = False; detail = "non-numeric: " + line; break
    if not (0 <= off < 5000 and pre >= 1 and ov >= 0 and cut >= 0 and con >= 1):
        ok_timing = False; detail = "range: " + line; break
check(ok_timing, "all timing fields valid", detail)

# 2. Interactive: auto-detect suggests C+V English; Enter accepts; prompt 4 works
bank2 = os.path.join(ROOT, "bank2")
shutil.copytree(bank, bank2)
os.remove(os.path.join(bank2, "oto.ini"))
# type=4 (C+V), encoding=3 (auto); the naming and effort prompts are skipped
# for English banks so only those two lines are needed.
rc, out = run(["--otogen", bank2], stdin_text="4\n3\n")
check(rc == 0 and os.path.isfile(os.path.join(bank2, "oto.ini")), "interactive choice 4 renders", out)
check("Auto-detected bank type: C+V English" in out, "auto-detect reports C+V English", out)
check("Auto-detected bank type: C+V English (ARPAbet recordings detected" in out, "detection reason is not duplicated", out)
check("4) C+V" in out, "prompt shows the C+V option", out)
# naming/effort prompts must NOT appear for English banks
check("Choose how generated aliases are named" not in out, "naming prompt skipped for C+V English", out)
check("Choose otogen effort level" not in out, "effort prompt skipped for C+V English", out)

# 3. Enter accepts the detected default (C+V English)
bank3 = os.path.join(ROOT, "bank3")
shutil.copytree(bank, bank3)
os.remove(os.path.join(bank3, "oto.ini"))
rc, out = run(["--otogen", bank3], stdin_text="\n3\n")
check(rc == 0, "Enter accepts detected C+V English", out)
text3 = io.open(os.path.join(bank3, "oto.ini"), encoding="utf-8").read()
check("- b" in text3 and "aa r" in text3, "default-accept output has English aliases")

# 4. --yes alone auto-detects C+V English (not Japanese CV)
bank4 = os.path.join(ROOT, "bank4")
shutil.copytree(bank, bank4)
os.remove(os.path.join(bank4, "oto.ini"))
rc, out = run(["--otogen", bank4, "--yes"])
check(rc == 0, "--yes renders", out)
text4 = io.open(os.path.join(bank4, "oto.ini"), encoding="utf-8").read()
check("- b" in text4 and "ar -" in text4, "--yes keeps C+V English on auto-detect")

# 5. Japanese bank is NOT detected as English; --yes still gives Japanese CV
jp = os.path.join(ROOT, "jp")
os.makedirs(jp)
tone = parts_tone([(50, 220, 0.0), (250, 220, 0.7), (50, 220, 0.0)])
for name in ["ka.wav", "ki.wav", "ku.wav", "ke.wav", "ko.wav", "shi.wav", "n.wav"]:
    write_wav(os.path.join(jp, name), tone)
rc, out = run(["--otogen", jp, "--yes"])
check(rc == 0, "jp --yes renders", out)
check("Auto-detected bank type: CV" in out or "type: CV" in out, "jp bank stays CV", out[-300:])

# 6. q cancels, EOF is safe, exit codes
bank5 = os.path.join(ROOT, "bank5")
shutil.copytree(bank, bank5)
os.remove(os.path.join(bank5, "oto.ini"))
rc, out = run(["--otogen", bank5], stdin_text="q\n")
check(rc == 0 and not os.path.exists(os.path.join(bank5, "oto.ini")), "q cancels without writing", out)
rc, out = run(["--otogen", bank5], stdin_text="")
check(rc == 1 and not os.path.exists(os.path.join(bank5, "oto.ini")), "EOF cancels with error", out)

# 7. backup of an existing oto.ini
bank6 = os.path.join(ROOT, "bank6")
shutil.copytree(bank, bank6)
io.open(os.path.join(bank6, "oto.ini"), "w", encoding="utf-8").write("old.wav=old,0,1,2,3,4\n")
rc, out = run(["--otogen", bank6, "--type", "cv+", "--yes"])
bak = os.path.join(bank6, "oto.ini.bak")
check(rc == 0 and os.path.isfile(bak), "existing oto.ini backed up", out)
check(io.open(bak, encoding="utf-8").read().startswith("old.wav=old"), "backup holds previous content")

# 8. duplicate alias handling: two takes of the same consonant never rename
bank7 = os.path.join(ROOT, "bank7")
shutil.copytree(bank, bank7)
write_wav(os.path.join(bank7, "b_ax_aa_b.wav"), take)
rc, out = run(["--otogen", bank7, "--type", "cpv", "--yes"])
text7 = io.open(os.path.join(bank7, "oto.ini"), encoding="utf-8").read()
check(rc == 0 and "_2" not in text7, "no _2 renames in English output", text7[:200])

# 9. C+V English is deterministic across effort levels and corpus settings
bank8 = os.path.join(ROOT, "bank8")
shutil.copytree(bank, bank8)
os.remove(os.path.join(bank8, "oto.ini"))
baseline = io.open(os.path.join(bank, "oto.ini"), "rb").read()
for label, extra in [
    ("--effort high", ["--effort", "high"]),
    ("--effort default --corpus <missing>", ["--effort", "default", "--corpus", os.path.join(ROOT, "no-such-corpus")]),
    ("--effort custom=5 --no-corpus", ["--effort", "custom=5", "--no-corpus"]),
]:
    oto8 = os.path.join(bank8, "oto.ini")
    if os.path.exists(oto8):
        os.remove(oto8)
    rc, out = run(["--otogen", bank8, "--type", "c+v", "--yes"] + extra)
    data = io.open(oto8, "rb").read() if os.path.exists(oto8) else b""
    check(rc == 0 and data == baseline, "C+V output byte-identical under " + label, out[-300:])

print()
print("FAILURES: %d" % len(fails))
sys.exit(1 if fails else 0)
