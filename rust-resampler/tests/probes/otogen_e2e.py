import math, os, shutil, struct, subprocess, sys, tempfile, wave

HERE = os.path.dirname(os.path.abspath(__file__))
EXE = os.environ.get("NEW_EXE") or os.path.abspath(os.path.join(HERE, "..", "..", "target", "release", "moresampler-rs.exe"))
ROOT = os.path.join(tempfile.gettempdir(), "moresampler_rs_otogen_e2e")
if os.path.isdir(ROOT):
    shutil.rmtree(ROOT)
os.makedirs(ROOT)


def tone(dur=0.22, freq=220.0, sr=44100, silence=0.025, amp=0.35):
    n = int(sr * dur)
    sil = int(sr * silence)
    out = []
    for i in range(n):
        t = i / sr
        env = min(1.0, i / (sr * 0.015), (n - i) / (sr * 0.03))
        out.append(amp * env * math.sin(2 * math.pi * freq * t))
    out.extend([0.0] * sil)
    return out


def write_wav(path, samples, sr=44100):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(sr)
        frames = b"".join(struct.pack("<h", max(-32767, min(32767, int(s * 32767)))) for s in samples)
        w.writeframes(frames)


def seq_tone(count, base=200.0):
    out = []
    for i in range(count):
        out.extend(tone(0.20, base + i * 17.0, silence=0.015))
    return out


def run(args, stdin_text=None, timeout=180):
    p = subprocess.run(
        [EXE] + args,
        input=None if stdin_text is None else stdin_text.encode("ascii"),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
    )
    out = p.stdout.decode("utf-8", "replace")
    err = p.stderr.decode("utf-8", "replace")
    return p.returncode, out, err


def bank(name, files):
    d = os.path.join(ROOT, name)
    os.makedirs(d)
    for fn, samples in files.items():
        write_wav(os.path.join(d, fn), samples)
    return d


failures = []


def check(cond, label, extra=""):
    if cond:
        print("PASS", label)
    else:
        print("FAIL", label, extra)
        failures.append(label)


# ---------------------------------------------------------------------------
# 1. Full interactive run: CV / Hiragana / Shift_JIS / Custom 5
# ---------------------------------------------------------------------------
d1 = bank("b1", {"ka.wav": tone(0.25, 220.0, silence=0.03)})
rc, out, err = run([d1], "1\n2\n2\n4\n5\n")
print("---- b1 output ----")
print(out)
if err:
    print("STDERR:", err)
print("rc", rc)
check(rc == 0, "interactive custom rc=0", err)
check("Select 1/2/3/4 [2 = Default]" in out, "effort prompt shown")
check("Select 1/2/3 [3 = Auto]" in out, "encoding prompt shown")
check("Select 1/2/3/4/5" in out, "naming prompt shown")
check("Choose the oto.ini output encoding" in out, "encoding menu header")
check("Enter custom render passes" in out, "custom passes prompt shown")
check("type: CV | aliases: Hiragana | encoding: Shift_JIS (selected Shift_JIS)" in out, "summary CV/Hiragana/Shift_JIS")
check("effort: custom (5 render passes) | selected pass:" in out, "summary custom 5 passes")
oto1 = open(os.path.join(d1, "oto.ini"), "rb").read()
check(b"\x82\xa9" in oto1, "Shift_JIS kana byte sequence written")
check(b"\xe3\x81\x8b" not in oto1, "no UTF-8 kana bytes in Shift_JIS output")
check("ka.wav=\u304b," in oto1.decode("cp932"), "CP932 decodes alias to hiragana")

# ---------------------------------------------------------------------------
# 2. _かきくけこ.wav: Enter defaults for type (VCV detected), Romaji naming 1,
#    Enter = Auto encoding, Enter = Default effort.  Auto -> Shift_JIS because
#    the WAV filename is Japanese.
# ---------------------------------------------------------------------------
d2 = bank("b2", {"_かきくけこ.wav": seq_tone(5)})
rc, out, err = run([d2], "\n1\n\n\n")
print("---- b2 output ----")
print(out)
if err:
    print("STDERR:", err)
print("rc", rc)
check(rc == 0, "kana sequence interactive rc=0", err)
check("Auto-detected bank type: VCV" in out, "kana sequence auto-detected as VCV", out)
check("type: VCV | aliases: Romaji | encoding: Shift_JIS (auto: dominant filename script is Japanese" in out, "auto encoding from Japanese filename")
check("effort: default (3 render passes) | selected pass:" in out, "enter selects Default effort")
oto2 = open(os.path.join(d2, "oto.ini"), "rb").read()
text2 = oto2.decode("cp932")
lines2 = [l for l in text2.splitlines() if l.startswith("_かきくけこ.wav=")]
aliases2 = [l.split("=", 1)[1].split(",")[0] for l in lines2]
print("aliases:", aliases2)
for a in ["- ka", "a ki", "i ku", "u ke", "e ko", "o -"]:
    check(a in aliases2, "kana VCV alias " + a, str(aliases2))

# ---------------------------------------------------------------------------
# 3. Pure CV kana: かきくけこ.wav with --type cv --format hiragana --encoding utf-8 --effort low
# ---------------------------------------------------------------------------
d3 = bank("b3", {"かきくけこ.wav": seq_tone(5)})
rc, out, err = run([d3, "--type", "cv", "--format", "hiragana", "--encoding", "utf-8", "--effort", "low"])
print("---- b3 output ----")
print(out)
check(rc == 0, "non-interactive kana CV rc=0", err)
check("effort: low (1 render passes) | selected pass: 1" in out, "low effort 1 pass")
text3 = open(os.path.join(d3, "oto.ini"), encoding="utf-8").read()
aliases3 = [l.split("=", 1)[1].split(",")[0] for l in text3.splitlines() if l.startswith("かきくけこ.wav=")]
check(aliases3 == ["か", "き", "く", "け", "こ"], "かきくけこ splits into 5 kana aliases", str(aliases3))

# ---------------------------------------------------------------------------
# 4. q cancel at encoding prompt and at effort prompt (rc=0, no oto.ini)
# ---------------------------------------------------------------------------
d4 = bank("b4", {"ka.wav": tone(0.25)})
rc, out, err = run([d4], "1\n1\nq\n")
print("---- cancel at encoding ----")
print(out, err)
check(rc == 0, "q at encoding rc=0", f"rc={rc}")
check("cancelled by user" in out and "oto.ini was not changed" in out, "q at encoding message")
check(not os.path.exists(os.path.join(d4, "oto.ini")), "q at encoding leaves no oto.ini")

rc, out, err = run([d4], "1\n1\n1\nq\n")
print("---- cancel at effort ----")
print(out, err)
check(rc == 0, "q at effort rc=0", f"rc={rc}")
check("cancelled by user" in out and "oto.ini was not changed" in out, "q at effort message")
check(not os.path.exists(os.path.join(d4, "oto.ini")), "q at effort leaves no oto.ini")

rc, out, err = run([d4], "1\n1\n2\nq\n")
check(rc == 0 and not os.path.exists(os.path.join(d4, "oto.ini")), "q at custom passes rc=0 no oto.ini")

# EOF at encoding / effort / custom passes -> rc=1
for label, inp in [("encoding", "1\n1\n"), ("effort", "1\n1\n1\n"), ("custom passes", "1\n1\n2\n4\n")]:
    rc, out, err = run([d4], inp)
    print("---- EOF at", label, "rc", rc, "----")
    print(err.strip())
    check(rc == 1, f"EOF at {label} rc=1", f"rc={rc}")
    check("not changed" in err, f"EOF at {label} message", err)
    check(not os.path.exists(os.path.join(d4, "oto.ini")), f"EOF at {label} leaves no oto.ini")

# q / EOF at type and naming still behave as before
rc, out, err = run([d4], "q\n")
check(rc == 0 and "cancelled by user" in out and not os.path.exists(os.path.join(d4, "oto.ini")), "q at type rc=0")
rc, out, err = run([d4], "")
check(rc == 1 and not os.path.exists(os.path.join(d4, "oto.ini")), "EOF at type rc=1")

# ---------------------------------------------------------------------------
# 5. Invalid choices re-ask, then valid answers work.
# ---------------------------------------------------------------------------
rc, out, err = run([d4], "9\n1\n9\n1\n9\n1\n9\n4\n99\n3\n")
print("---- invalid choices retry ----")
print(out[-1500:], err)
check(rc == 0, "invalid choices retried then succeeded", f"rc={rc} err={err}")
check("Invalid choice" in out, "invalid choice message shown")
check("effort: custom (3 render passes)" in out, "retry ends with custom 3 passes")

# ---------------------------------------------------------------------------
# 6. --effort custom with pending passes asks only pass count; --yes uses 5.
# ---------------------------------------------------------------------------
shutil.rmtree(d4)
os.makedirs(d4)
write_wav(os.path.join(d4, "ka.wav"), tone(0.25))
rc, out, err = run([d4, "--type", "cv", "--format", "romaji", "--encoding", "utf-8", "--effort", "custom"], "12\n")
print("---- --effort custom prompts passes ----")
print(out[-900:], err)
check(rc == 0, "--effort custom pending pass prompt rc=0", err)
check("effort: custom (12 render passes)" in out, "custom pending pass count 12")
check("Select 1/2/3/4" not in out, "effort menu not asked when --effort custom given")

shutil.rmtree(d4)
os.makedirs(d4)
write_wav(os.path.join(d4, "ka.wav"), tone(0.25))
rc, out, err = run([d4, "--type", "cv", "--format", "romaji", "--encoding", "utf-8", "--effort", "custom", "--yes"])
check(rc == 0 and "effort: custom (5 render passes)" in out, "--yes + --effort custom uses 5 passes", out + err)

shutil.rmtree(d4)
os.makedirs(d4)
write_wav(os.path.join(d4, "ka.wav"), tone(0.25))
rc, out, err = run([d4, "--yes"])
print("---- --yes ----")
print(out, err)
check(rc == 0, "--yes rc=0", err)
check("type: CV" in out and "encoding: UTF-8 (auto: default UTF-8" in out and "effort: default (3 render passes)" in out, "--yes CV + auto encoding UTF-8 + Default effort", out)

# --passes N implies custom
shutil.rmtree(d4)
os.makedirs(d4)
write_wav(os.path.join(d4, "ka.wav"), tone(0.25))
rc, out, err = run([d4, "--passes", "4", "--type", "cv", "--format", "romaji", "--encoding", "utf-8"])
check(rc == 0 and "effort: custom (4 render passes)" in out, "--passes 4 implies custom", out + err)

# ---------------------------------------------------------------------------
# 7. --type auto still prompts, backup created on rewrite, --update/--overwrite
# ---------------------------------------------------------------------------
shutil.rmtree(d4)
os.makedirs(d4)
write_wav(os.path.join(d4, "ka.wav"), tone(0.25))
rc, out, err = run([d4, "--type", "auto", "--format", "romaji", "--encoding", "utf-8", "--effort", "low"], "2\n")
print("---- --type auto ----")
print(out[-1200:], err)
check(rc == 0 and "Select 1/2/3" in out and "type: VCV" in out, "--type auto still prompts; chose VCV", out + err)
first = open(os.path.join(d4, "oto.ini"), "rb").read()
rc, out, err = run([d4, "--type", "auto", "--format", "romaji", "--encoding", "utf-8", "--effort", "low"], "\n")
check(rc == 0 and "backup:" in out, "rewrite creates backup")
check(open(os.path.join(d4, "oto.ini.bak"), "rb").read() == first, "oto.ini.bak holds previous content")

# ---------------------------------------------------------------------------
# 8. --dry-run / --report (write-free preview + JSON run summary)
# ---------------------------------------------------------------------------
import json as _json

d5 = os.path.join(ROOT, "dryrun")
if os.path.isdir(d5):
    shutil.rmtree(d5)
os.makedirs(d5)
write_wav(os.path.join(d5, "ka.wav"), tone(0.25))
write_wav(os.path.join(d5, "shi.wav"), tone(0.25, 260.0))
with open(os.path.join(d5, "oto.ini"), "wb") as f:
    f.write(b"old.wav=old,0,1,2,3,4\r\n")
rep = os.path.join(d5, "report.json")
rc, out, err = run([d5, "--type", "cv", "--format", "romaji", "--encoding", "utf-8",
                    "--effort", "low", "--yes", "--dry-run", "--report", rep])
print("---- --dry-run --report ----")
print(out[-700:], err)
check(rc == 0, "--dry-run rc=0", err)
check("dry run" in out.lower(), "--dry-run announces preview", out)
check(open(os.path.join(d5, "oto.ini"), "rb").read() == b"old.wav=old,0,1,2,3,4\r\n",
      "--dry-run leaves oto.ini untouched")
check(not os.path.exists(os.path.join(d5, "oto.ini.bak")), "--dry-run creates no backup")
check(os.path.exists(rep), "--report writes JSON file")
if os.path.exists(rep):
    data = _json.load(open(rep, encoding="utf-8"))
    check(data.get("tool") == "moresampler-rs otogen" and data.get("dry_run") is True,
          "--report JSON header + dry_run flag", str(data)[:200])
    check(data.get("entries") == 2 and data.get("type") == "CV",
          "--report JSON entry count + type", str(data.get("entries")))
    rows = data.get("entry_list", [])
    check(len(rows) == 2 and {r["alias"] for r in rows} == {"ka", "shi"},
          "--report JSON alias list", str(rows)[:200])
    check(all(r["file"] in ("ka.wav", "shi.wav") and r["preutterance"] >= 1 for r in rows),
          "--report JSON per-entry file + timing", str(rows)[:200])

rc, out, err = run([d5, "--type", "cv", "--format", "romaji", "--encoding", "utf-8",
                    "--effort", "low", "--yes", "--dry-run", "--report", "-"])
check(rc == 0, "--report - rc=0", err)
marker = out.find("{")
stdout_json = None
if marker >= 0:
    try:
        stdout_json, _ = _json.JSONDecoder().raw_decode(out, marker)
    except Exception:
        stdout_json = None
check(stdout_json is not None and stdout_json.get("dry_run") is True,
      "--report - prints parseable JSON to stdout", out[-200:])
check(not os.path.exists(os.path.join(d5, "oto.ini.bak")),
      "--report - with --dry-run still writes nothing")

rc, out, err = run([d5, "--type", "cv", "--format", "romaji", "--encoding", "utf-8",
                    "--effort", "low", "--yes", "--report", rep])
check(rc == 0, "normal run with --report rc=0", err)
data2 = _json.load(open(rep, encoding="utf-8"))
check(data2.get("dry_run") is False and data2.get("backup") is not None,
      "--report normal run records dry_run=false + backup", str(data2)[:200])
check(open(os.path.join(d5, "oto.ini.bak"), "rb").read() == b"old.wav=old,0,1,2,3,4\r\n",
      "normal run backs up old oto.ini")

print()
if failures:
    print("FAILURES:", len(failures))
    for f in failures:
        print("  -", f)
    sys.exit(1)
print("ALL E2E CHECKS PASSED")
