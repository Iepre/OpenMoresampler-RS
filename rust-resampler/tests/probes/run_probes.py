# -*- coding: utf-8 -*-
"""Run every end-to-end probe in this folder against the built executable.

Usage:
    python rust-resampler/tests/probes/run_probes.py [--exe PATH] [probe ...]

With no probe names all `*_e2e.py` / `*_probe.py` / `classic_identity.py`
scripts are run. `NEW_EXE` is exported to each probe.
"""
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
EXE_NAME = "moresampler-rs.exe" if os.name == "nt" else "moresampler-rs"
DEFAULT_EXE = os.path.abspath(os.path.join(HERE, "..", "..", "target", "release", EXE_NAME))


def main(argv):
    exe = os.environ.get("NEW_EXE") or DEFAULT_EXE
    names = []
    i = 0
    while i < len(argv):
        if argv[i] == "--exe" and i + 1 < len(argv):
            exe = os.path.abspath(argv[i + 1])
            i += 2
            continue
        names.append(argv[i])
        i += 1
    if not os.path.isfile(exe):
        print("probe runner: executable not found: %s" % exe)
        return 2
    if not names:
        names = sorted(
            f for f in os.listdir(HERE)
            if f.endswith(".py")
            and f != os.path.basename(__file__)
            and (f.endswith("_e2e.py") or f.endswith("_probe.py") or f == "classic_identity.py")
        )
    env = dict(os.environ)
    env["NEW_EXE"] = exe
    env["PYTHONIOENCODING"] = "utf-8"
    failed = []
    for name in names:
        path = os.path.join(HERE, name if name.endswith(".py") else name + ".py")
        print("=" * 70)
        print("probe:", name)
        print("=" * 70)
        p = subprocess.run([sys.executable, path], env=env, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, timeout=1800)
        out = p.stdout.decode("utf-8", "replace")
        sys.stdout.write(out)
        if p.returncode != 0:
            failed.append(name)
            print("probe %s FAILED (exit %d)" % (name, p.returncode))
    print()
    print("probes run: %d, failed: %d" % (len(names), len(failed)))
    if failed:
        print("failed:", ", ".join(failed))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
