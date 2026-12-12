"""Every line of a corpus, in one voice, through the real engine and through
ss-rs-ng: the PCM must be the same bytes.

The real engine is oracle/native/build/rs_native.exe (oracle/native/build.sh)
driving the vendor DLLs under Wine, in ttsbuild's prefix
(~/.cache/ttsbuild/wine). Both get the text as the CLI sends it, after the
voice's default volume; `⎋` in a corpus line stands for ESC.

    python3 tools/voice_gate.py --voice Isabel --corpus oracle/corpus_es.txt
    python3 tools/voice_gate.py --voice Samantha --corpus oracle/corpus_en.txt oracle/corpus_wide.txt
    python3 tools/voice_gate.py --pack scansoft --voice Tom --speech ../ScanSoft/speech
    python3 tools/voice_gate.py --voice Isabel --corpus oracle/corpus_es.txt --voices /tmp/voices

--speech defaults to the pack's whole install beside ss-rs-ng; the real
engine always reads it. --voices makes ss-rs-ng speak the voice from a folder
of its own files (tools/voice_folder.py) on the engine built in instead.
"""
import argparse
import hashlib
import os
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

from tqdm import tqdm

NG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ROOT = os.path.dirname(NG)
INSTALL = {"realspeak": "RealSpeak", "scansoft": "ScanSoft"}
# The CLI's default, SAPI's 100, is the engine's 60 (ss_rs_ng::engine_volume).
VOLUME = {"realspeak": 60, "scansoft": 60}
# The language each voice's header names, as ss-rs-ng's VOICES has it.
LANGUAGE = {
    "tom": "American English", "samantha": "American English", "jill": "American English",
    "daniel": "British English", "emily": "British English",
    "karen": "Australian English", "lee": "Australian English",
    "isabel": "Spanish", "paulina": "Mexican Spanish",
    "kyoko": "Japanese", "narae": "Korean", "felix": "Canadian French",
}
# The code page the voice's language reads (its transliterator's header).
CODEPAGE = {"kyoko": "cp932", "narae": "cp949"}


def wine_path(p):
    return "Z:" + os.path.abspath(p).replace("/", "\\")


def lines_of(paths):
    out = []
    for p in paths:
        with open(p, encoding="utf-8") as f:
            out += [l.strip().replace("⎋", "\x1b") for l in f if l.strip()]
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--pack", default="realspeak", choices=sorted(INSTALL))
    ap.add_argument("--voice", required=True)
    ap.add_argument("--corpus", nargs="+", default=[os.path.join(NG, "oracle", "corpus_en.txt")])
    ap.add_argument("--speech")
    ap.add_argument("--voices", help="speak from this voice folder on the built-in engine, not from --speech")
    ap.add_argument("--exe", default=os.path.join(NG, "target", "release", "ss-rs-ng"))
    ap.add_argument("--native", default=os.path.join(NG, "oracle", "native", "build", "rs_native.exe"))
    ap.add_argument("--jobs", type=int, default=os.cpu_count())
    ap.add_argument("--language", help="the language its header names, for a voice LANGUAGE does not list")
    a = ap.parse_args()
    speech = a.speech or os.path.join(ROOT, INSTALL[a.pack], "speech")
    lang = a.language or LANGUAGE[a.voice.lower()]
    pre = "\x1b\\vol=%d\\" % VOLUME[a.pack]
    lines = lines_of(a.corpus)
    tmp = tempfile.mkdtemp(prefix="ssrsng_gate_")
    env = dict(os.environ, WINEPREFIX=os.path.expanduser("~/.cache/ttsbuild/wine"), WINEDEBUG="-all")

    cp = CODEPAGE.get(a.voice.lower(), "cp1252")

    def one(k):
        text = lines[k]
        out = os.path.join(tmp, "n%d.wav" % k)
        # As a file of bytes in the voice's code page: on the command line
        # Wine would convert it to the ANSI one.
        txt = os.path.join(tmp, "t%d.txt" % k)
        with open(txt, "wb") as f:
            f.write((pre + text).encode(cp, errors="replace"))
        subprocess.run(["wine", a.native, wine_path(speech), a.voice, wine_path(out), "@" + wine_path(txt),
                        "RealSpeak Solo v4.0", "22", "0x40=" + lang],
                       env=env, stdin=subprocess.DEVNULL, capture_output=True)
        try:
            with open(out, "rb") as f:
                native = f.read()[44:]
        except OSError:
            return k, None, "the real engine wrote nothing"
        src = ["--voices", a.voices] if a.voices else ["--speech", speech]
        r = subprocess.run([a.exe, "-q"] + src + ["--version", a.pack, "--voice", a.voice,
                                                  "--raw", "-o", "-", "-f", "-"],
                           input=text.encode("utf-8"), capture_output=True)
        if r.returncode:
            return k, None, r.stderr.decode(errors="replace").strip()
        same = hashlib.sha256(native).digest() == hashlib.sha256(r.stdout).digest()
        return k, same, "" if same else "%d vs %d bytes" % (len(native), len(r.stdout))

    with ThreadPoolExecutor(a.jobs) as ex:
        res = list(tqdm(ex.map(one, range(len(lines))), total=len(lines), desc=a.voice, leave=False))
    bad = [(k, why) for k, same, why in res if not same]
    for k, why in bad:
        print("DIFF  %2d  %s  (%s)" % (k, lines[k][:60], why))
    how = "from %s" % a.voices if a.voices else "from %s" % speech
    print("%s %s (%s): %d/%d lines byte-identical to the real engine" % (
        a.pack, a.voice, how, len(lines) - len(bad), len(lines)))
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
