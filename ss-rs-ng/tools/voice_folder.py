"""Make a voice's folder for ss-rs-ng out of an install: its own files only,
flat, which is all a build with Tom inside needs to speak it.

    python3 tools/voice_folder.py --voice isabel --from ../RealSpeak/speech --to ~/.local/share/ss-rs-ng/voices/Isabel
    python3 tools/voice_folder.py --voice all --from ../RealSpeak/speech --to /mnt/d/voices

`--voice all` makes one folder per voice under --to. A voice's own files are
those its list (xlate/<pack>_<voice>_files.txt) has and its pack's Tom's
does not: the voicefont DLL, its two data files and, for a language other
than US English, that language's g2p and stdpp DLLs.
"""
import argparse
import glob
import os
import shutil
import sys

NG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
XL = os.path.join(NG, "xlate")


def opens(path):
    with open(path, encoding="utf-8") as f:
        return {l[5:].strip() for l in f if l.startswith("open ")}


def find_ci(root, rel):
    p = root
    for comp in rel.split("/"):
        hit = os.path.join(p, comp)
        if not os.path.exists(hit):
            names = os.listdir(p) if os.path.isdir(p) else []
            match = [n for n in names if n.lower() == comp.lower()]
            if not match:
                return None
            hit = os.path.join(p, match[0])
        p = hit
    return p


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--pack", default="rs", choices=["rs", "ss"])
    ap.add_argument("--voice", required=True, help="a voice, or all")
    ap.add_argument("--from", dest="src", required=True, help="the install's speech directory")
    ap.add_argument("--to", required=True)
    a = ap.parse_args()
    tom = opens(os.path.join(XL, f"{a.pack}_tom_files.txt"))
    if a.voice == "all":
        voices = sorted(os.path.basename(p)[len(a.pack) + 1:-len("_files.txt")]
                        for p in glob.glob(os.path.join(XL, f"{a.pack}_*_files.txt")))
        voices = [v for v in voices if v != "tom"]
    else:
        voices = [a.voice.lower()]
    for v in voices:
        lst = os.path.join(XL, f"{a.pack}_{v}_files.txt")
        if not os.path.isfile(lst):
            sys.exit(f"no file list for {a.pack} {v}: {lst}")
        own = sorted(opens(lst) - tom)
        dst = os.path.join(a.to, v.capitalize()) if a.voice == "all" else a.to
        os.makedirs(dst, exist_ok=True)
        total = 0
        for rel in own:
            src = find_ci(a.src, rel)
            if src is None:
                sys.exit(f"{rel} is not in {a.src}")
            to = os.path.join(dst, os.path.basename(src))
            shutil.copyfile(src, to)
            total += os.path.getsize(to)
        print(f"{v}: {len(own)} files, {total / 1048576:.1f} MB into {dst}")


if __name__ == "__main__":
    main()
