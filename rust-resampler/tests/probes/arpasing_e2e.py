# -*- coding: utf-8 -*-
"""Arpasing (word-based ARPAbet English) otogen end-to-end probe."""
import collections, io, math, os, re, shutil, struct, subprocess, sys, tempfile
sys.stdout = io.TextIOWrapper(sys.stdout.buffer, encoding="utf-8", errors="replace")
HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.environ.get("NEW_EXE") or os.path.abspath(
    os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe"))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_arpasing_e2e")
FS = 44100
fails = []


def check(ok, name, detail=""):
    print(("PASS " if ok else "FAIL ") + name + (("  :: " + detail) if detail and not ok else ""))
    if not ok:
        fails.append(name)


def write_wav(path, samples):
    data = b"".join(struct.pack("<h", max(-32768, min(32767, int(s * 32767)))) for s in samples)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack(
        "<IHHIIHH", 16, 1, 1, FS, FS * 2, 2, 16) + b"data" + struct.pack("<I", len(data))
    with open(path, "wb") as f:
        f.write(hdr + data)


def stream(n_tokens, seed=0):
    """n_tokens units on the reclist grid: 200 ms voiced + 100 ms gap."""
    out = []
    for k in range(n_tokens):
        # Alternate a few frequencies so neighbouring units differ audibly.
        freq = [200.0, 260.0, 230.0, 290.0, 210.0, 250.0][(k + seed) % 6]
        n = int(FS * 200 / 1000)
        for i in range(n):
            env = min(1.0, i / 400.0, (n - i) / 600.0)
            out.append(0.7 * env * math.sin(2.0 * math.pi * freq * i / FS))
        out.extend([0.0] * int(FS * 100 / 1000))
    return out


def build_bank(dst):
    os.makedirs(dst)
    # Real Cadlaxa word-based Arpasing reclist lines (vowel chains, a word
    # stream with repeated `aa r`, a cluster stream and vocal fries).
    lines = [
        ("aa_aa_iy_aa_er_aa", 6),
        ("aa_ao_aa_ae_aa_eh", 6),
        ("eh_aa_ah_aa_ih_aa", 6),
        ("p_aa_r_k_d_aa_r_y_aa_l_k_aa_r_v_w_aa_ch_l_aa_r_jh", 21),
        ("dr_aa_r_k_kr_st_aa_t_tr_ah_sh_uh_th_v_dh", 15),
        ("aa_aa", 2),
        ("ae_ae", 2),
    ]
    for i, (stem, n) in enumerate(lines):
        write_wav(os.path.join(dst, stem + ".wav"), stream(n, seed=i))
    return lines


def run(args, stdin_text=None):
    data = stdin_text.encode("utf-8") if stdin_text is not None else None
    p = subprocess.run([EXE] + args, capture_output=True, input=data, timeout=300)
    return p.returncode, p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")


def parse_oto(text):
    aliases = []
    rows = []
    for line in text.splitlines():
        fname, rest = line.split("=", 1)
        parts = rest.split(",")
        aliases.append(parts[0])
        rows.append((fname, parts[0], [int(x) for x in parts[1:]]))
    return aliases, rows


shutil.rmtree(ROOT, ignore_errors=True)
bank = os.path.join(ROOT, "bank")
lines = build_bank(bank)

# 1. Explicit --type arpasing --yes
rc, out = run(["--otogen", bank, "--type", "arpasing", "--yes"])
oto = os.path.join(bank, "oto.ini")
check(rc == 0 and os.path.isfile(oto), "--type arpasing --yes rc=0 + oto.ini", out[-400:])
text = io.open(oto, encoding="utf-8").read()
aliases, rows = parse_oto(text)
alias_set = set(aliases)
# Base aliases (before duplicate numbering) for every reclist line. File
# iteration order decides which occurrence keeps the plain name and which
# gets `1`, `2`, ..., so compare as a multiset of numbered families.
expected_bases = []
for toks in [
    ["aa", "aa", "iy", "aa", "er", "aa"],
    ["aa", "ao", "aa", "ae", "aa", "eh"],
    ["eh", "aa", "ah", "aa", "ih", "aa"],
    ["p", "aa", "r", "k", "d", "aa", "r", "y", "aa", "l", "k", "aa", "r",
     "v", "w", "aa", "ch", "l", "aa", "r", "jh"],
    ["dr", "aa", "r", "k", "kr", "st", "aa", "t", "tr", "ah", "sh", "uh",
     "th", "v", "dh"],
    ["aa", "aa"],
    ["ae", "ae"],
]:
    expected_bases.append("- " + toks[0])
    for a, b in zip(toks, toks[1:]):
        expected_bases.append(a + " " + b)
    expected_bases.append(toks[-1] + " -")
got_families = collections.Counter(re.sub(r"\d+$", "", a) for a in aliases)
want_families = collections.Counter(expected_bases)
missing = sorted(set(want_families) - set(got_families))
extra = sorted(set(got_families) - set(want_families))
check(not missing and not extra,
      "alias families match the reclist (missing: %s extra: %s)" % (missing[:6], extra[:6]))
check(got_families == want_families,
      "every repeated pair is numbered in place (multiset %s)" % (
          {k: (got_families[k], want_families[k]) for k in want_families
           if got_families[k] != want_families[k]},))
check(len(aliases) == len(expected_bases), "entry count equals sum(N+1) over recordings")
check(len(aliases) == len(alias_set), "no duplicate alias names in oto.ini")
numbered = sorted(a for a in aliases if re.search(r"\d$", a))
check(len(numbered) >= 8 and "aa r1" in alias_set,
      "duplicate pairs carry OREMO-style numeric suffixes (%s)" % numbered[:8])
check(not any(a.endswith(" 0") or a.endswith(" 00") for a in aliases),
      "numbering starts at 1, not 0")
check("ARPAbet English (Arpasing)" in out, "summary names Arpasing", out[-400:])
check("aliases: ARPAbet" in out, "summary names ARPAbet aliases", out[-400:])
check("effort:" in out, "summary keeps the effort line for Arpasing", out[-400:])
check("ka," not in text and "_2" not in text, "no Japanese aliases or C+V renames")

# Timing sanity: numeric fields and plausible ranges.
ok_timing = True
detail = ""
durations = {}
for stem, n in lines:
    durations[stem + ".wav"] = n * 300
for fname, alias, t in rows:
    off, con, cut, pre, ov = t
    dur = durations.get(fname, 10 ** 6)
    if not (0 <= off < dur and pre >= 1 and ov >= 0 and cut >= 0 and con >= 1):
        ok_timing = False
        detail = "%s=%s %s" % (fname, alias, t)
        break
    if con + 0.5 < pre or ov > pre + 0.5:
        ok_timing = False
        detail = "con/pre/ov order: %s=%s %s" % (fname, alias, t)
        break
check(ok_timing, "all timing fields valid and inside their recording", detail)

# 2. Auto-detection (--yes keeps Arpasing) and byte-identical default run
bank2 = os.path.join(ROOT, "bank2")
shutil.copytree(bank, bank2)
os.remove(os.path.join(bank2, "oto.ini"))
rc, out = run(["--otogen", bank2, "--yes"])
check(rc == 0 and os.path.isfile(os.path.join(bank2, "oto.ini")), "--yes auto-detects and renders", out[-400:])
text2 = io.open(os.path.join(bank2, "oto.ini"), encoding="utf-8").read()
check(text2 == text, "--yes auto-detected Arpasing output matches explicit --type")
check("ARPAbet English (Arpasing)" in out, "--yes summary reports Arpasing", out[-300:])

# 3. Interactive: Enter accepts detected Arpasing, then encoding + low effort.
bank3 = os.path.join(ROOT, "bank3")
shutil.copytree(bank, bank3)
os.remove(os.path.join(bank3, "oto.ini"))
rc, out = run(["--otogen", bank3], stdin_text="\n3\n1\n")
check(rc == 0 and os.path.isfile(os.path.join(bank3, "oto.ini")), "interactive Enter accepts Arpasing", out[-500:])
check("5) Arpasing" in out, "prompt shows the Arpasing option", out[:600])
check("Select 1/2/3/4/5" in out, "prompt accepts choice 5", out[:600])
check("Auto-detected bank type: ARPAbet English (Arpasing)" in out, "auto-detect reports Arpasing", out[:600])
check("Choose how generated aliases are named" not in out, "naming prompt skipped for Arpasing", out[:900])
check("Choose otogen effort level" in out, "effort prompt shown for Arpasing", out[-700:])

# 4. Low effort == custom=1; repeated high-effort runs are deterministic.
bank4 = os.path.join(ROOT, "bank4")
shutil.copytree(bank, bank4)


def render_into(dst, extra):
    o = os.path.join(dst, "oto.ini")
    if os.path.exists(o):
        os.remove(o)
    rc, out = run(["--otogen", dst, "--type", "arpasing", "--yes"] + extra)
    return rc, out, (io.open(o, "rb").read() if os.path.exists(o) else b"")


rc, _, low = render_into(bank4, ["--effort", "low", "--no-corpus"])
rc2, _, custom1 = render_into(bank4, ["--effort", "custom=1", "--no-corpus"])
check(rc == 0 and rc2 == 0 and low == custom1, "low effort is byte-identical to custom=1")
rc, _, hi1 = render_into(bank4, ["--effort", "high", "--no-corpus"])
rc2, _, hi2 = render_into(bank4, ["--effort", "high", "--no-corpus"])
check(rc == 0 and rc2 == 0 and hi1 == hi2, "high-effort Arpasing output is deterministic")
check(len(hi1) > 100 and b"- aa," in hi1, "high-effort output is a complete oto.ini")
# Low effort aliases match high effort (same alias plan, timings may refine).
low_set = set(parse_oto(low.decode("utf-8"))[0])
hi_set = set(parse_oto(hi1.decode("utf-8"))[0])
check(low_set == hi_set, "alias plan is identical across effort levels")

# 5. C+V English bank stays C+V English (never Arpasing).
cv = os.path.join(ROOT, "cv")
os.makedirs(cv)
tone = stream(2, seed=1)
cv_files = [
    "b_ax_b.wav", "b_ax_b_sil_b_iy_b.wav", "aa.wav", "ae.wav", "ah.wav",
    "ao.wav", "ax.wav", "eh.wav", "er.wav", "ih.wav", "iy.wav", "uh.wav",
    "uw.wav", "ea.wav", "aw.wav", "ay.wav", "ey.wav", "ow.wav", "oy.wav",
    "aa_r.wav", "ae_n.wav", "ae_ng.wav", "ih_r.wav", "uw_r.wav",
    "br.wav", "n.wav",
]
for i, name in enumerate(cv_files):
    write_wav(os.path.join(cv, name), stream(2, seed=i % 6))
rc, out = run(["--otogen", cv, "--yes"])
check(rc == 0 and "ARPAbet English (Arpasing)" not in out
      and "C+V English" in out, "C+V English bank is not detected as Arpasing", out[-500:])

# 6. Japanese bank stays Japanese (never Arpasing).
jp = os.path.join(ROOT, "jp")
os.makedirs(jp)
for name in ["ka.wav", "ki.wav", "ku.wav", "a_ka.wav", "i_ka.wav"]:
    write_wav(os.path.join(jp, name), stream(2, seed=5))
rc, out = run(["--otogen", jp, "--yes"])
check(rc == 0 and "Arpasing" not in out, "Japanese bank is not detected as Arpasing", out[-400:])
check(rc == 0 and os.path.isfile(os.path.join(jp, "oto.ini")), "Japanese bank still renders CV")

# 7. q cancels, EOF exits 1 without writing.
bank5 = os.path.join(ROOT, "bank5")
shutil.copytree(bank, bank5)
os.remove(os.path.join(bank5, "oto.ini"))
rc, out = run(["--otogen", bank5], stdin_text="q\n")
check(rc == 0 and not os.path.exists(os.path.join(bank5, "oto.ini")), "q cancels without writing", out[-300:])
rc, out = run(["--otogen", bank5], stdin_text="")
check(rc == 1 and not os.path.exists(os.path.join(bank5, "oto.ini")), "EOF cancels with error", out[-300:])

print()
print("FAILURES: %d" % len(fails))
sys.exit(1 if fails else 0)
