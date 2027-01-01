#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only
"""nucleus's own server, which a simulated network is made of: its packages
and their sums, built into the app, so that what is downloaded is known.

    python3 tools/server.py          # written anew, after nucleus is raised
    python3 tools/server.py check    # that it is the engine's version
"""
import json
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parent.parent
out = root / "crates/wb-core/src/server.json"
version = re.search(r'nucleus-embedded = .*tag = "v([^"]+)"', (root / "Cargo.toml").read_text())[1]
SYSTEMS = {
    "macos-aarch64": "tar.gz",
    "macos-x86_64": "tar.gz",
    "linux-x86_64": "tar.gz",
    "linux-aarch64": "tar.gz",
    "windows-x86_64": "zip",
}

if sys.argv[1:] == ["check"]:
    had = json.loads(out.read_text())
    if had["version"] != version or set(had["files"]) != set(SYSTEMS):
        sys.exit(f"{out.relative_to(root)} is of nucleus {had['version']}, the engine is {version}: run tools/server.py")
    sys.exit()

def curl(*args):
    return subprocess.run(["curl", "-fsSL", *args], check=True, capture_output=True, text=True).stdout


at = f"https://github.com/davidsarosi92/nucleus/releases/download/v{version}"
sums = {name: sha for sha, name in (line.split() for line in curl(f"{at}/SHA256SUMS").splitlines())}
files = {}
for system, kind in SYSTEMS.items():
    name = f"nucleus-{version}-{system}.{kind}"
    head = curl("-I", f"{at}/{name}")
    size = int(re.findall(r"(?i)^content-length: (\d+)", head, re.M)[-1])
    files[system] = {"name": name, "size": size, "sha256": sums[name]}
out.write_text(json.dumps({"version": version, "files": files}, indent=2) + "\n")
print(f"nucleus {version}: {len(files)} packages")
