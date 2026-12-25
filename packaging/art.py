#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

"""The Windows installer's pictures, made of the app's icon:

    packaging/windows/banner.bmp    the dialogs' top band (493×58)
    packaging/windows/dialog.bmp    the first and last pages (493×312)

They are kept in the repository; run this after a change to the icon, with
Pillow installed.
"""

import pathlib

from PIL import Image

ROOT = pathlib.Path(__file__).parent.parent
ICON = ROOT / "app/macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_1024.png"
DARK = (4, 8, 11)


def put(on, size, at):
    i = Image.open(ICON).convert("RGBA").resize((size, size), Image.LANCZOS)
    on.paste(i, at, i)


banner = Image.new("RGB", (493, 58), "white")
put(banner, 46, (438, 6))
banner.save(ROOT / "packaging/windows/banner.bmp")

dialog = Image.new("RGB", (493, 312), "white")
dialog.paste(DARK, (0, 0, 164, 312))
put(dialog, 128, (18, 92))
dialog.save(ROOT / "packaging/windows/dialog.bmp")
