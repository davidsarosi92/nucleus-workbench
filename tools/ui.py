#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only
"""Looks after the rules of the interface (CONTRIBUTING.md, "The interface"):

    tools/ui.py          says what breaks them, and fails if anything does
"""
import pathlib
import re
import sys

LIB = pathlib.Path(__file__).resolve().parent.parent / "app" / "lib"

# A pattern, and what to use in its place. lib/ui.dart itself is free.
RULES = [
    (r"(?<![\w.])FilledButton\(", "MainButton or closeButton of ui.dart"),
    (r"Button\.styleFrom\([^;]{0,60}\.error\b", "loses: true, of ui.dart's buttons"),
    (r"Center\(\s*child: (?:const )?(?:CircularProgressIndicator|Text)\(", "Nothing of ui.dart"),
    (r"fontFamily: '", "codeFont and codeFonts of ui.dart"),
    (r"(?<![\w.])SnackBar\(", "say or fail of ui.dart"),
    (r"OutlineInputBorder\(", "nothing: the theme gives it"),
    (r"\bsay\(context, (?:e\.message|why)\b", "fail: it is an error"),
    (r"Text\(tr\('(?:OK|Keep it|Stay|Leave it|Drop it|Change it)'\)\)", "the words in CONTRIBUTING.md"),
    (r"const Text\('OK'\)", "closeButton of ui.dart"),
    (r"\brootBundle\b", "ours of assets.dart"),
]


def inside(s, at):
    """The text between the bracket at [at] and its pair; quotes respected."""
    depth, quote, i = 0, None, at
    while i < len(s):
        c = s[i]
        if quote:
            if c == "\\":
                i += 1
            elif c == quote:
                quote = None
        elif c in "'\"":
            quote = c
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if not depth:
                return s[at + 1 : i]
        i += 1
    return s[at + 1 :]


def main():
    wrong = []
    for f in sorted(LIB.glob("*.dart")):
        if f.name == "ui.dart":
            continue
        s = f.read_text()
        for pattern, instead in RULES:
            if f.name == "assets.dart" and "rootBundle" in pattern:
                continue
            for m in re.finditer(pattern, s):
                wrong.append((f.name, s.count("\n", 0, m.start()) + 1, m[0], instead))
        # A dialog begins with the way back, and ends with what it is for.
        for m in re.finditer(r"\bAlertDialog\(", s):
            body = inside(s, m.end() - 1)
            a = re.search(r"\bactions: \[", body)
            if not a:
                continue
            line = s.count("\n", 0, m.end() + a.start()) + 1
            row = inside(body, a.end() - 1)
            found = re.findall(r"\b(cancelButton|closeButton|MainButton|OtherButton|TextButton|OutlinedButton)\(", row)
            if found == ["closeButton"]:
                continue
            # Work that goes on by itself is hidden, not left.
            if "tr('Hide')" in row and found[-1:] == ["MainButton"]:
                continue
            if not found or found[0] != "cancelButton":
                wrong.append((f.name, line, "actions", "cancelButton first"))
            # Where the ways are given by who asks, those are looked at there.
            if "...actions(" in row or "for (" in row and "MainButton" in found:
                continue
            if not found or found[-1] != "MainButton":
                wrong.append((f.name, line, "actions", "MainButton last"))
    for name, line, what, instead in wrong:
        print(f"app/lib/{name}:{line}: {what}: use {instead}")
    print(f"{len(wrong)} against the rules of the interface" if wrong else "the interface: ok")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
