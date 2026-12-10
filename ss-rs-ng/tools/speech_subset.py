"""Copy the files a pack's engine opens with some voices, and only those, out
of an install's `speech` directory into speech/<pack>/, the tree the build
bakes in and the check speaks from.

    python3 tools/speech_subset.py --pack rs --from ../RealSpeak/speech
    python3 tools/speech_subset.py --pack rs --voices tom,isabel,paulina --from ../RealSpeak/speech
    python3 tools/speech_subset.py --pack rs --voices all --from ../RealSpeak/speech
    python3 tools/speech_subset.py --pack ss --from ../ScanSoft/speech

Each voice's list is xlate/<pack>_<voice>_files.txt (`xtask files`): every
file the engine opened with it, under its lower-case path; the copy is their
union. Install folders vary in case, so each component is matched ignoring
it. Whatever was in speech/<pack>/ before is replaced.
"""
import argparse
import glob
import os
import shutil
import sys

NG = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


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
    ap.add_argument("--pack", required=True, choices=["rs", "ss"])
    ap.add_argument("--voices", default="tom", help="comma-separated, or all [tom]")
    ap.add_argument("--from", dest="src", required=True, help="the install's speech directory")
    a = ap.parse_args()
    xl = os.path.join(NG, "xlate")
    if a.voices == "all":
        voices = sorted(os.path.basename(p)[len(a.pack) + 1:-len("_files.txt")]
                        for p in glob.glob(os.path.join(xl, f"{a.pack}_*_files.txt")))
    else:
        voices = [v.strip().lower() for v in a.voices.split(",") if v.strip()]
    rels = set()
    for v in voices:
        lst = os.path.join(xl, f"{a.pack}_{v}_files.txt")
        if not os.path.isfile(lst):
            sys.exit(f"no file list for {a.pack} {v}: {lst} (cargo run -p xtask --release -- files ...)")
        with open(lst, encoding="utf-8") as f:
            rels.update(l[5:].strip() for l in f if l.startswith("open "))
    rels = sorted(rels)
    dst = os.path.join(NG, "speech", a.pack)
    missing = [r for r in rels if find_ci(a.src, r) is None]
    if missing:
        sys.exit(f"not in {a.src}: " + ", ".join(missing))
    if os.path.isdir(dst):
        shutil.rmtree(dst)
    total = 0
    for rel in rels:
        to = os.path.join(dst, *rel.split("/"))
        os.makedirs(os.path.dirname(to), exist_ok=True)
        shutil.copyfile(find_ci(a.src, rel), to)
        total += os.path.getsize(to)
    print(f"{a.pack} {', '.join(voices)}: {len(rels)} files, {total / 1048576:.1f} MB into {os.path.relpath(dst, NG)}")


if __name__ == "__main__":
    main()
