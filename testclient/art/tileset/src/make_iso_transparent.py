#!/usr/bin/env python3
"""Iso-Blob47-Atlasse fuer den HTML-Editor: Creme-Hintergrund -> transparent."""
import os
import numpy as np
from PIL import Image

BASE = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset"
JOBS = [("iso/dirt_blob47_iso.png", "html_assets/dirt_blob47_iso64_t.png"),
        ("iso/water_blob47_iso.png", "html_assets/water_blob47_iso64_t.png"),
        ("small32/iso/dirt_blob47_iso32.png", "html_assets/dirt_blob47_iso32_t.png"),
        ("small32/iso/water_blob47_iso32.png", "html_assets/water_blob47_iso32_t.png")]
CREAM = np.array((250, 246, 232), dtype=np.int16)
for src, dst in JOBS:
    im = Image.open(os.path.join(BASE, src)).convert("RGBA")
    a = np.asarray(im).astype(np.int16)
    d = np.abs(a[..., :3] - CREAM[None, None]).sum(axis=2)
    alpha = np.where(d < 12, 0, a[..., 3])
    out = np.dstack([a[..., :3], alpha]).astype(np.uint8)
    Image.fromarray(out, "RGBA").save(os.path.join(BASE, dst))
    print("OK", dst)
