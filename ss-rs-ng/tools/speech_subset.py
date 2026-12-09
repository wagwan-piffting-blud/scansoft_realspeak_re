"""Copy the files a pack's engine opens, and only those, out of an install's
`speech` directory into speech/<pack>/, the tree the build bakes in and the
check speaks from.

    python3 tools/speech_subset.py --pack rs --from ../RealSpeak/speech
    python3 tools/speech_subset.py --pack ss --from ../ScanSoft/speech

The list is xlate/<pack>_files.txt (`xtask engcorpus --files`): every file the
engine opened, under its lower-case path. Install folders vary in case, so
each component is matched ignoring it. Whatever was in speech/<pack>/ before
is replaced.
"""
import argparse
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
    ap.add_argument("--from", dest="src", required=True, help="the install's speech directory")
    a = ap.parse_args()
    lst = os.path.join(NG, "xlate", f"{a.pack}_files.txt")
    rels = [l[5:].strip() for l in open(lst, encoding="utf-8") if l.startswith("open ")]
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
    print(f"{a.pack}: {len(rels)} files, {total / 1048576:.1f} MB into {os.path.relpath(dst, NG)}")


if __name__ == "__main__":
    main()
