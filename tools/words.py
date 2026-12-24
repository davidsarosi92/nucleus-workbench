#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only
"""The app's texts and their translations (app/assets/words).

  words.py check    every language has every text, with the same {0}, {1}…
  words.py missing  what a language lacks, as JSON to be filled in
  words.py tidy     in the order of the code, without what is no longer said
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
WORDS = ROOT / "app/assets/words"
LITERAL = r"'(?:[^'\\]|\\.)*'"
SAID = re.compile(rf"\b(?:tr|word)\(\s*(?:\w+ == {LITERAL} \? )?({LITERAL}(?:\s*{LITERAL})*)")
ESCAPES = {"n": "\n", "t": "\t"}


def plain(literals):
    text = "".join(m[1:-1] for m in re.findall(LITERAL, literals))
    return re.sub(r"\\(.)", lambda m: ESCAPES.get(m[1], m[1]), text)


def texts():
    out = {}
    for f in sorted((ROOT / "app/lib").glob("*.dart")):
        for m in SAID.finditer(f.read_text()):
            out.setdefault(plain(m[1]), f.name)
    # What the core calls the figures and lists of a server.
    core = (ROOT / "crates/wb-core/src/admin.rs").read_text()
    for m in re.finditer(r'\b(?:m|grows)\("[^"]+", "([^"]+)"\)|\b(?:name|about): "([A-Z][^"]+)"', core):
        out.setdefault(m[1] or m[2], "admin.rs")
    objects = (ROOT / "crates/wb-core/src/objects.rs").read_text()
    for m in re.finditer(r'sort\(\s*"([^"]+)",\s*"([^"]+)"', objects):
        out.setdefault(m[1].lower(), "objects.rs")
        out.setdefault(m[2].lower(), "objects.rs")
    # The tour, read as readTour does.
    for step in re.split(r"^-- ## ", (ROOT / "app/assets/tour.sql").read_text(), flags=re.M)[1:]:
        lines = step.rstrip().split("\n")
        said = []
        for line in lines[1:]:
            if not line.startswith("--"):
                break
            said.append(line[2:].strip())
        out.setdefault(lines[0].strip(), "tour.sql")
        out.setdefault(" ".join(said).replace("  ", "\n\n").strip(), "tour.sql")
    return out


def holes(text):
    return sorted(set(re.findall(r"\{\d\}", text)))


def main(what):
    all_texts, wrong = texts(), 0
    if what == "texts":
        print(json.dumps(all_texts, ensure_ascii=False, indent=0))
        return 0
    files = sorted(WORDS.glob("*.json"))
    for f in files:
        own = json.loads(f.read_text())
        lacks = [t for t in all_texts if not own.get(t)]
        if what == "missing":
            print(f.name, json.dumps({t: "" for t in lacks}, ensure_ascii=False, indent=0))
        elif what == "tidy":
            kept = {t: own[t] for t in all_texts if own.get(t)}
            f.write_text(json.dumps(kept, ensure_ascii=False, indent=0) + "\n")
        else:
            odd = [t for t in all_texts if own.get(t) and holes(t) != holes(own[t])]
            old = [t for t in own if t not in all_texts]
            for name, ts in (("is not translated", lacks), ("has other {…}", odd), ("is said no more", old)):
                for t in ts:
                    print(f"{f.name}: {name}: {t!r}")
                wrong += len(ts)
    if what == "check" and not wrong:
        print(f"{len(all_texts)} texts in {len(files)} languages: ok")
    return min(wrong, 1)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "check"))
