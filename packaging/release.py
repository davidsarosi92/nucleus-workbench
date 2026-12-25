#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

"""What a release has beside its packages.

    packaging/release.py news <dist> <version> <key file>    update.json, signed
    packaging/release.py notes <version>                     its part of CHANGELOG.md

`update.json` is what the app asks for a newer version (crates/wb-core/src/
update.rs): `text`, itself JSON, names the package of each system with its
size and SHA-256; `signature` is the text's, Ed25519, made with openssl 3.
"""

import hashlib
import json
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).parent.parent
# How update.rs names a system, and which package is its.
PACKAGES = {
    "macos-aarch64": "nucleus-workbench-{}-macos-universal.tar.gz",
    "macos-x86_64": "nucleus-workbench-{}-macos-universal.tar.gz",
    "linux-x86_64": "nucleus-workbench-{}-linux-x86_64.tar.gz",
    "windows-x86_64": "nucleus-workbench-{}-windows-x86_64.zip",
    "windows-x86_64-msi": "nucleus-workbench-{}-windows-x86_64.msi",
}


def openssl(*a):
    return subprocess.run(["openssl", *map(str, a)], check=True, capture_output=True).stdout


def news(dist, version, key):
    dist = pathlib.Path(dist)
    files = {}
    for system, name in PACKAGES.items():
        b = (dist / name.format(version)).read_bytes()
        files[system] = {"name": name.format(version), "size": len(b), "sha256": hashlib.sha256(b).hexdigest()}
    text = json.dumps({"version": version, "files": files})
    # The key the apps out there know: signed with another, they would take none.
    public = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")[-32:].hex()
    known = (ROOT / "crates/wb-core/src/update.pub").read_text().strip()
    if public != known:
        sys.exit("the key is not the one in crates/wb-core/src/update.pub")
    with tempfile.TemporaryDirectory() as d:
        t = pathlib.Path(d) / "text"
        t.write_text(text)
        signature = openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", t).hex()
    (dist / "update.json").write_text(json.dumps({"text": text, "signature": signature}) + "\n")


def notes(version):
    log = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    m = re.search(rf"^## {re.escape(version)}\b.*?\n(.*?)(?=^## |\Z)", log, re.M | re.S)
    if not m or not m[1].strip():
        sys.exit(f"CHANGELOG.md has nothing on {version}")
    print(m[1].strip())


if __name__ == "__main__":
    {"news": news, "notes": notes}[sys.argv[1]](*sys.argv[2:])
