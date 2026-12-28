#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

"""The map's own world, app/assets/world.bin: countries, lakes and towns of
Natural Earth (https://www.naturalearthdata.com, public domain), 1:50m.

    python3 tools/world.py <folder>     with ne_50m_admin_0_countries.geojson,
        ne_50m_lakes.geojson and ne_50m_populated_places_simple.geojson of
        https://github.com/nvkelso/natural-earth-vector (v5.1.2)

Little-endian: u32 rings; each u8 kind (0 land, 1 lake), u16 corners, and i16
longitude and latitude of each, in hundredths of a degree; u16 towns; each i16
longitude, latitude, u8 the zoom it appears at, u8 length, its name in UTF-8.
"""

import json
import pathlib
import struct
import sys

CLOSE = 0.012  # degrees a corner may be off the line that is drawn without it


def thinned(points):
    """Douglas and Peucker's."""
    keep = {0, len(points) - 1}
    todo = [(0, len(points) - 1)]
    while todo:
        a, b = todo.pop()
        (x, y), (u, v) = points[a], points[b]
        dx, dy = u - x, v - y
        long = (dx * dx + dy * dy) ** 0.5
        far, at = 0, None
        for i in range(a + 1, b):
            px, py = points[i][0] - x, points[i][1] - y
            d = abs(px * dy - py * dx) / long if long else (px * px + py * py) ** 0.5
            if d > far:
                far, at = d, i
        if far > CLOSE:
            keep.add(at)
            todo += [(a, at), (at, b)]
    return [points[i] for i in sorted(keep)]


def rings(path):
    for f in json.loads(path.read_text(encoding="utf-8"))["features"]:
        g = f["geometry"]
        for polygon in g["coordinates"] if g["type"] == "MultiPolygon" else [g["coordinates"]]:
            for ring in polygon:
                out = []
                for x, y in thinned([(p[0], p[1]) for p in ring]):
                    p = round(x * 100), round(y * 100)
                    if not out or out[-1] != p:
                        out.append(p)
                if len(out) > 3:
                    yield out


def main():
    folder = pathlib.Path(sys.argv[1])
    out, n = b"", 0
    for kind, name in enumerate(["ne_50m_admin_0_countries", "ne_50m_lakes"]):
        for ring in rings(folder / f"{name}.geojson"):
            out += struct.pack("<BH", kind, len(ring))
            out += b"".join(struct.pack("<hh", *p) for p in ring)
            n += 1
    towns = []
    for f in json.loads((folder / "ne_50m_populated_places_simple.geojson").read_text(encoding="utf-8"))["features"]:
        p = f["properties"]
        x, y = f["geometry"]["coordinates"][:2]
        # Capitals before others of their size.
        zoom = max(1, round(p["min_zoom"] - (1 if p["adm0cap"] else 0)))
        towns.append((zoom, -p["pop_max"], round(x * 100), round(y * 100), p["name"].encode()))
    towns.sort()
    out = struct.pack("<I", n) + out + struct.pack("<H", len(towns))
    for zoom, _, x, y, name in towns:
        out += struct.pack("<hhBB", x, y, zoom, len(name)) + name
    path = pathlib.Path(__file__).parent.parent / "app/assets/world.bin"
    path.write_bytes(out)
    print(f"{n} rings, {len(towns)} towns, {len(out)} bytes")


main()
