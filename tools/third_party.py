#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

"""Lists what is compiled into the app, with its licences, in THIRD_PARTY.md.

    python3 tools/third_party.py          writes it
    python3 tools/third_party.py check    fails if it is out of date
"""

import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).parent.parent
MARK = "<!-- made by tools/third_party.py from here on -->\n"


def crates():
    out = subprocess.run(
        ["cargo", "tree", "--locked", "-p", "wb-ffi", "-e", "normal", "--target", "all",
         "--prefix", "none", "--no-dedupe", "--format", "{p}|{l}"],
        cwd=ROOT, check=True, capture_output=True, text=True).stdout
    found = set()
    for line in out.splitlines():
        package, licence = line.rsplit("|", 1)
        name, version = package.split()[:2]
        if not name.startswith(("wb-", "nucleus")):
            found.add((name, version.lstrip("v"), licence or "see its files"))
    return sorted(found)


def packages():
    lock = (ROOT / "app/pubspec.lock").read_text()
    direct = re.findall(r'^  (\S+):\n    dependency: "direct main"\n(?:    (?!source:).*\n|      .*\n)*    source: hosted\n    version: "([^"]+)"', lock, re.M)
    return sorted(direct)


def main():
    path = ROOT / "THIRD_PARTY.md"
    old = path.read_text()
    new = old.split(MARK)[0] + MARK + "\n### Rust crates\n\n| Crate | Version | Licence |\n|---|---|---|\n"
    new += "".join(f"| [{n}](https://crates.io/crates/{n}) | {v} | {l} |\n" for n, v, l in crates())
    new += "\n### Flutter packages\n\nFlutter itself is BSD-3-Clause. The app uses, each under the licence on its page:\n\n"
    new += "".join(f"- [{n}](https://pub.dev/packages/{n}) {v}\n" for n, v in packages())
    if "check" in sys.argv[1:]:
        if new != old:
            sys.exit("THIRD_PARTY.md is out of date: run python3 tools/third_party.py")
    else:
        path.write_text(new)


main()
