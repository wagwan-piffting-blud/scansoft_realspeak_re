"""Hold ui/phonemes.js to the engine: each phone's example word, written as
its transcription, must render the same bytes as the word itself, in both
engines. A mismatch means the symbol, or the example, is wrong.

    python3 tools/check_phonemes.py ../target/release/ss-rs-ng
    python3 tools/check_phonemes.py ../target/release/ss-rs-ng --speech-rs ../../RealSpeak/speech

The binary needs the voices built in (SSRSNG_BAKE=rs,ss), or --speech-rs and
--speech-ss.
"""
import argparse
import hashlib
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
ESC = "\x1b"
ENTRY = re.compile(r'\["([^"]+)", "([cvd])", "([^"]+)", "[^"]*", "[^"]*", "([^"]+)"\]')


def render(exe, pack, speech, text):
    argv = [exe, "-q", "--version", pack, "--raw", "-o", "-", "-f", "-"]
    if speech:
        argv += ["--speech", speech]
    r = subprocess.run(argv, input=text.encode("latin-1"), capture_output=True)
    if r.returncode != 0:
        raise RuntimeError(r.stderr.decode(errors="replace").strip())
    return hashlib.sha256(r.stdout).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("exe")
    ap.add_argument("--speech-rs")
    ap.add_argument("--speech-ss")
    a = ap.parse_args()
    js = open(os.path.join(HERE, "..", "ui", "phonemes.js"), encoding="utf-8").read()
    entries = ENTRY.findall(js)
    if not entries:
        sys.exit("no inventory entries found in ui/phonemes.js")
    jobs = []
    for pack, speech in (("realspeak", a.speech_rs), ("scansoft", a.speech_ss)):
        for code, _kind, word, ph in entries:
            jobs.append((pack, speech, code, word, ph))

    def one(j):
        pack, speech, code, word, ph = j
        plain = render(a.exe, pack, speech, f"Say {word} now.")
        phon = render(a.exe, pack, speech, f"Say {ESC}/+{ph}{ESC}/+ now.")
        return j, plain == phon

    bad = 0
    with ThreadPoolExecutor(max_workers=os.cpu_count()) as ex:
        for (pack, _s, code, word, ph), ok in ex.map(one, jobs):
            if not ok:
                bad += 1
                print(f"DIFF  {pack:9} {code:5} {word:8} {ph}")
    print(f"{len(jobs) - bad}/{len(jobs)} examples render as their word ({len(entries)} phones, 2 engines)")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
