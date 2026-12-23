# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only
"""Draws the app's icons from app/assets/workbench.svg, on a Mac with Pillow:

    python3 tools/icons.py
"""

import subprocess
import tempfile
from pathlib import Path

from PIL import Image

APP = Path(__file__).resolve().parent.parent / "app"
SVG = APP / "assets/workbench.svg"


def draw(svg: str, size: int = 1024) -> Image.Image:
    with tempfile.TemporaryDirectory() as d:
        source, out = Path(d) / "i.svg", Path(d) / "i.png"
        source.write_text(svg)
        subprocess.run(
            ["sips", "-s", "format", "png", "-Z", str(size), source, "--out", out], check=True, capture_output=True
        )
        return Image.open(out).convert("RGBA").resize((size, size), Image.LANCZOS)


rounded = SVG.read_text()
# Phones cut the corners themselves.
square = draw(rounded.replace('rx="8"', 'rx="0"', 1)).convert("RGB")
whole = draw(rounded)
# A Mac's icon has room around it.
mac = Image.new("RGBA", (1024, 1024))
mac.alpha_composite(whole.resize((824, 824), Image.LANCZOS), (100, 100))

for icons, picture in (("macos", mac), ("ios", square)):
    for f in (APP / icons / "Runner/Assets.xcassets/AppIcon.appiconset").glob("*.png"):
        size = Image.open(f).size
        picture.resize(size, Image.LANCZOS).save(f)
for f in (APP / "android/app/src/main/res").glob("mipmap-*/ic_launcher.png"):
    whole.resize(Image.open(f).size, Image.LANCZOS).save(f)
whole.save(APP / "windows/runner/resources/app_icon.ico", sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])
