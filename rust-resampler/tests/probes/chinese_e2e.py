# -*- coding: utf-8 -*-
"""Chinese CVVC (pinyin) otogen end-to-end probe."""
import io, math, os, shutil, struct, subprocess, sys, tempfile
sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding="utf-8", errors="replace")
HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.environ.get("NEW_EXE") or os.path.abspath(
    os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe"))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_chinese_e2e")
FS = 44100
fails = []


def check(ok, name, detail=""):
    print(("PASS " if ok else "FAIL ") + name + (("  :: " + detail) if detail and not ok else ""))
    if not ok:
        fails.append(name)


def write_wav(path, samples):
    data = b"".join(struct.pack("<h", max(-32768, min(32767, int(s * 32767)))) for s in samples)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVE" + b"fmt " + struct.pack(
        "<IHHIIHH", 16, 1, 1, FS, FS * 2, 2, 16) + b"data" + struct.pack("<I", len(data))
    with open(path, "wb") as f:
        f.write(hdr + data)


def units(n, base=200.0):
    """n voiced units of 220 ms each with 80 ms gaps (300 ms grid)."""
    out = []
    for k in range(n):
        freq = base + 9.0 * k
        m = FS * 220 // 1000
        for i in range(m):
            env = min(1.0, i / 300.0, (m - i) / 500.0)
            out.append(0.6 * env * math.sin(2.0 * math.pi * freq * i / FS))
        out.extend([0.0] * (FS * 80 // 1000))
    return out


def build_bank(dst):
    os.makedirs(dst)
    files = {
        "_ba_pa_ma_fa_da_ta_na_la.wav": units(8),
        "_de_te_ne_le_ge_ke_he_e.wav": units(8, 210.0),
        "_zhuan_chuan_shuan_ruan_zuan_cuan_suan_e.wav": units(8, 220.0),
        "_a_IN_a_OUT_a_L_R.wav": units(7, 230.0),
        "_pa_R_ta_R_ka_R_qi_R.wav": units(4, 240.0),
        "_br_ap_sp.wav": units(4, 250.0),
    }
    for name, samples in files.items():
        write_wav(os.path.join(dst, name), samples)


def run(args, stdin_text=None):
    data = stdin_text.encode("utf-8") if stdin_text is not None else None
    p = subprocess.run([EXE] + args, capture_output=True, input=data, timeout=300)
    return p.returncode, p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")


def parse_oto(text):
    rows = []
    for line in text.splitlines():
        fname, rest = line.split("=", 1)
        parts = rest.split(",")
        rows.append((fname, parts[0], [int(x) for x in parts[1:]]))
    return rows


shutil.rmtree(ROOT, ignore_errors=True)
bank = os.path.join(ROOT, "bank")
build_bank(bank)

# 1. Explicit --type chinese --yes
rc, out = run(["--otogen", bank, "--type", "chinese", "--yes"])
oto = os.path.join(bank, "oto.ini")
check(rc == 0 and os.path.isfile(oto), "--type chinese --yes renders", out[-300:])
text = io.open(oto, encoding="utf-8").read()
rows = parse_oto(text)
aliases = {a for _, a, _ in rows}
expected = {
    "ba", "pa", "ma", "fa", "da", "ta", "na", "la",
    "a p", "a m", "a f", "a t", "a n", "a l",
    "de", "te", "ne", "le", "ge", "ke", "he", "e",
    "e t", "e n", "e l", "e k", "e h", "e e",
    "zhuan", "chuan", "shuan", "ruan", "zuan", "cuan", "suan",
    "an ch", "an sh", "an r", "an c", "an s", "an e",
    "- a", "a B", "a H", "a L", "a R", "a br", "a ap", "a sp",
    "- p", "- t", "- k", "- q",
    "br", "BR", "ap", "AP", "sp", "SP", "- R", "- br", "- ap", "- sp",
}
missing = sorted(expected - aliases)
check(not missing, "all expected Chinese CVVC aliases present (missing: %s)" % missing[:8])
check(len(aliases) == len(rows), "no duplicate alias names in oto.ini")
check("Chinese CVVC" in out, "summary names Chinese CVVC", out[-400:])
check("aliases: Pinyin" in out, "summary names Pinyin aliases", out[-400:])
check("timing: deterministic Chinese CVVC" in out, "summary shows deterministic Chinese timing", out[-400:])
check("effort:" not in out, "effort line omitted for Chinese CVVC", out[-400:])
check("(e.g. - aa" not in text and "ka," not in text, "no Japanese or Arpasing aliases")

# 2. Auto-detection: --yes keeps Chinese CVVC; interactive prompt shows choice 6.
bank2 = os.path.join(ROOT, "bank2")
shutil.copytree(bank, bank2)
os.remove(os.path.join(bank2, "oto.ini"))
rc, out = run(["--otogen", bank2, "--yes"])
check(rc == 0 and "Chinese CVVC" in out, "--yes auto-detects Chinese CVVC", out[-400:])
rc, out = run(["--otogen", bank2], stdin_text="6\n3\n")
check("Auto-detected bank type: Chinese CVVC" in out, "detection reports Chinese CVVC", out[:400])
check(rc == 0 and "6) Chinese" in out, "prompt shows choice 6", out[:700])
check("Select 1/2/3/4/5/6" in out, "prompt accepts choice 6", out[:500])
check("Choose how generated aliases are named" not in out, "naming prompt skipped", out[:700])
check("Choose otogen effort level" not in out, "effort prompt skipped", out[:700])

# 3. Output is deterministic across effort/corpus settings.
bank3 = os.path.join(ROOT, "bank3")
shutil.copytree(bank, bank3)
baseline = io.open(oto, "rb").read()
for label, extra in [
    ("--effort high", ["--effort", "high"]),
    ("--effort default --no-corpus", ["--effort", "default", "--no-corpus"]),
    ("--effort custom=5", ["--effort", "custom=5"]),
]:
    o = os.path.join(bank3, "oto.ini")
    if os.path.exists(o):
        os.remove(o)
    rc, out = run(["--otogen", bank3, "--type", "chinese", "--yes"] + extra)
    data = io.open(o, "rb").read() if os.path.exists(o) else b""
    check(rc == 0 and data == baseline, "Chinese output byte-identical under " + label, out[-200:])

# 4. Japanese and C+V/Arpasing banks are not detected as Chinese CVVC.
jp = os.path.join(ROOT, "jp")
os.makedirs(jp)
for name in ["ka.wav", "ki.wav", "a_ka.wav", "i_ka.wav"]:
    write_wav(os.path.join(jp, name), units(2, 300.0))
rc, out = run(["--otogen", jp, "--yes"])
check(rc == 0 and "Chinese CVVC" not in out, "Japanese bank is not detected as Chinese", out[-300:])
cv = os.path.join(ROOT, "cv")
os.makedirs(cv)
for name in ["b_ax_b.wav", "aa.wav", "aa_r.wav", "ae_ng.wav", "iy.wav"]:
    write_wav(os.path.join(cv, name), units(2, 320.0))
rc, out = run(["--otogen", cv, "--yes"])
check(rc == 0 and "Chinese CVVC" not in out, "C+V English bank is not detected as Chinese", out[-300:])

# 5. Quiet audio banks are analyzed with the in-memory boost and still render.
quiet = os.path.join(ROOT, "quiet")
os.makedirs(quiet)
for name, samples in [("ka.wav", [0.004 * s for s in units(2, 200.0)])]:
    write_wav(os.path.join(quiet, name), samples)
rc, out = run(["--otogen", quiet, "--type", "cv", "--yes", "--encoding", "utf-8"])
check(rc == 0 and os.path.isfile(os.path.join(quiet, "oto.ini")), "quiet bank renders", out[-300:])

print()
print("FAILURES: %d" % len(fails))
sys.exit(1 if fails else 0)
