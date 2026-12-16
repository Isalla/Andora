#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""32px-Variante (Pi-3-tauglich) derselben Anime-Pipeline:
- Blob47-System: quadratisch 32x32 und Iso-Raute 32x16 (dirt + water)
- Iso-Basisrauten + Klippen (32x16 / 32x32)
- Demos: Weg+Teich und Dorf (quadratisch 32, Iso 32x16), Baeume halbiert
- html_assets/: Gras-Kacheln fuer den Browser-Editor (64/32, eckig/iso)
Ausgabe: testclient/art/tileset/small32/  (64er-Originale bleiben unangetastet)
"""
import os, math
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

SRC = "/tmp/opencode/tileset_src"
BASE = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset"
OUT = os.path.join(BASE, "small32")
os.makedirs(os.path.join(OUT, "iso"), exist_ok=True)
os.makedirs(os.path.join(BASE, "html_assets"), exist_ok=True)

T = 32                  # quadratisches Raster
TW, TH = 32, 16         # Iso-Raute
Q = 4
INK = (74, 54, 38)
FOAM = (240, 247, 242)
ROCKLINE = (58, 46, 36)

SIDES = {"N": (1, -1, 0), "NO": (2, -1, 1), "O": (4, 0, 1), "SO": (8, 1, 1),
         "S": (16, 1, 0), "SW": (32, 1, -1), "W": (64, 0, -1), "NW": (128, -1, -1)}
CORNER_ADJ = {"NW": ("N", "W"), "NO": ("N", "O"), "SW": ("S", "W"), "SO": ("S", "O")}

def load(name):
    return Image.open(os.path.join(SRC, name + ".png")).convert("RGB")

def seam_mirrored(im):
    a = np.asarray(im).astype(np.float32)
    h, w = a.shape[:2]
    b = a.copy()
    b[:, : w // 2] = a[:, w // 2 :][:, ::-1, :]
    b[: h // 2] = a[h // 2 :][::-1]
    return Image.fromarray(np.clip(np.round(b), 0, 255).astype(np.uint8), "RGB")

def tex_flat(name, size, bright=False):
    """periodische, verlaufsflache Textur der Groesse size x size als float."""
    im = seam_mirrored(load(name)).resize((size, size), Image.LANCZOS)
    a = np.asarray(im).astype(np.float32)
    blur = np.asarray(im.filter(ImageFilter.GaussianBlur(max(1, size // 8)))).astype(np.float32)
    out = a / np.maximum(blur, 1.0) * blur.mean(axis=(0, 1), keepdims=True)
    out = np.clip(out, 0, 255)
    if bright:
        out = np.clip(out * 1.30 + 14, 0, 255)
    return out

def water_ramp(arr):
    lum = arr.mean(axis=2) / 255.0
    lo = np.array((64, 132, 196), dtype=np.float32)
    hi = np.array((198, 228, 244), dtype=np.float32)
    m = np.clip((lum - 0.35) / 0.6, 0, 1)[..., None]
    out = lo * (1 - m) + hi * m
    return np.clip(np.where((lum < 0.42)[..., None], out * 0.7, out), 0, 255)

def canonical(bits):
    b = bits & (1 + 4 + 16 + 64)
    for c, (s1, s2) in CORNER_ADJ.items():
        if (bits & SIDES[c][0]) and (bits & SIDES[s1][0]) and (bits & SIDES[s2][0]):
            b |= SIDES[c][0]
    return b

def blob_mask(bits, phase=0.0, R=None):
    if R is None:
        R = T
    S = 3 * R
    F = np.zeros((S, S), dtype=np.uint8)
    for k, (bit, dy, dx) in SIDES.items():
        if bits & bit:
            y0 = R + dy * R
            x0 = R + dx * R
            F[y0:y0 + R, x0:x0 + R] = 255
    F[R:2 * R, R:2 * R] = 255
    s = np.asarray(Image.fromarray(F).filter(ImageFilter.GaussianBlur(max(1, int(round(R * 0.30))))), dtype=np.float32) / 255.0
    s = s[R:2 * R, R:2 * R]
    xx, yy = np.meshgrid(np.arange(R), np.arange(R))
    wob = 0.055 * np.sin(2 * np.pi * (xx + yy) / (R * 0.45) + phase) + 0.03 * np.sin(2 * np.pi * xx / (R * 0.2) + phase * 1.7)
    return s > (0.60 + wob)

def outline_mask(mask):
    m = mask.astype(np.uint8)
    ol = np.zeros(mask.shape, dtype=bool)
    ol[:-1] |= (m[:-1] ^ m[1:]).astype(bool); ol[1:] |= (m[:-1] ^ m[1:]).astype(bool)
    ol[:, :-1] |= (m[:, :-1] ^ m[:, 1:]).astype(bool); ol[:, 1:] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    return ol

def make_tile(bits, bg, mat, ink, R):
    m = blob_mask(bits, phase=bits * 0.7, R=R)
    t = bg.copy()
    t[m] = mat[m]
    ol = outline_mask(m)
    if ol.any():
        t[ol] = 0.72 * np.array(ink, dtype=np.float32) + 0.28 * t[ol]
    return np.clip(t, 0, 255).astype(np.uint8)

def iso_shear(arr_or_img, tw, th):
    """quadratisches Texturfeld -> Iso-Rechteck (tw x th) durch Scherung."""
    imq = arr_or_img if isinstance(arr_or_img, Image.Image) else Image.fromarray(np.clip(arr_or_img, 0, 255).astype(np.uint8), "RGB")
    TS = imq.width
    plane = Image.new("RGB", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(imq, (i * TS, j * TS))
    out = plane.transform((TS, TS // 2), Image.AFFINE, (1, 2, TS, -1, 2, TS), resample=Image.BICUBIC)
    return out.resize((tw, th), Image.LANCZOS)

def diamond_alpha(tw, th):
    a = Image.new("L", (tw, th), 0)
    ImageDraw.Draw(a).polygon([(0, th // 2), (tw // 2, 0), (tw, th // 2), (tw // 2, th)], fill=255)
    return a

def to_diamond(im, tw, th):
    im = im.convert("RGBA")
    im.putalpha(diamond_alpha(tw, th))
    return im

def main():
    bgQ64 = tex_flat("grass", T * Q)                       # super-sampled Quellen
    dirtQ64 = tex_flat("dirt", T * Q)
    rockQ64 = tex_flat("rock", T * Q, bright=True)
    waterQ64 = water_ramp(tex_flat("water", T * Q))
    bg64 = np.asarray(Image.fromarray(bgQ64.astype(np.uint8)).resize((64, 64), Image.LANCZOS)).astype(np.float32)
    mats64 = {"dirt": np.asarray(Image.fromarray(dirtQ64.astype(np.uint8)).resize((64, 64), Image.LANCZOS)).astype(np.float32),
              "water": np.asarray(Image.fromarray(waterQ64.astype(np.uint8)).resize((64, 64), Image.LANCZOS)).astype(np.float32)}
    bg32 = np.asarray(Image.fromarray(bgQ64.astype(np.uint8)).resize((32, 32), Image.LANCZOS)).astype(np.float32)
    mats32 = {"dirt": np.asarray(Image.fromarray(dirtQ64.astype(np.uint8)).resize((32, 32), Image.LANCZOS)).astype(np.float32),
              "water": np.asarray(Image.fromarray(waterQ64.astype(np.uint8)).resize((32, 32), Image.LANCZOS)).astype(np.float32)}
    inks = {"dirt": INK, "water": FOAM}
    order = sorted({canonical(b) for b in range(256)})
    assert len(order) == 47
    print("ORDER:", ",".join(map(str, order)))

    # --- Blob47-Atlas (6x8) fuer beide Groessen ---
    for name, bgm, mats in (("blob47", bg32, mats32),):
        for mat, src in (("dirt", "dirt"), ("water", "water")):
            sheet = Image.new("RGBA", (6 * T, 8 * T), (250, 246, 232, 255))
            for i, bits in enumerate(order):
                arr = make_tile(bits, bgm, mats[src], inks[mat], T)
                sheet.paste(Image.fromarray(arr, "RGB"), ((i % 6) * T, (i // 6) * T))
            sheet.save(os.path.join(OUT, f"{mat}_blob47_32.png"))
    R = T * Q
    for src in ("dirt", "water"):
        bgq = np.asarray(Image.fromarray(bgQ64.astype(np.uint8)).resize((R, R), Image.LANCZOS)).astype(np.float32)
        matq = np.asarray(Image.fromarray((dirtQ64 if src == "dirt" else waterQ64).astype(np.uint8)).resize((R, R), Image.LANCZOS)).astype(np.float32)
        sheet = Image.new("RGBA", (6 * TW, 8 * TH), (250, 246, 232, 255))
        for i, bits in enumerate(order):
            m = blob_mask(bits, phase=bits * 0.7, R=R)
            tq = bgq.copy(); tq[m] = matq[m]
            ol = outline_mask(m)
            tq[ol] = 0.72 * np.array(inks[src], dtype=np.float32) + 0.28 * tq[ol]
            t = to_diamond(iso_shear(Image.fromarray(np.clip(tq, 0, 255).astype(np.uint8), "RGB"), TW, TH), TW, TH)
            sheet.paste(t, ((i % 6) * TW, (i // 6) * TH), t)
        sheet.save(os.path.join(OUT, "iso", f"{src}_blob47_iso32.png"))

    # --- Iso-Basisrauten + Klippen (32x16 / 32x32) ---
    tiles = {n: to_diamond(iso_shear(a, TW, TH), TW, TH)
             for n, a in (("grass", bgQ64), ("dirt", dirtQ64), ("rock", rockQ64), ("water", waterQ64.astype(np.uint8)))}
    rock_hi = rockQ64

    def cliff_tile(drops):
        H = TH * 2
        a = np.zeros((H, TW, 4), dtype=np.uint8)
        g = np.asarray(tiles["grass"])
        a[:TH] = g
        xx, yy = np.meshgrid(np.arange(TW), np.arange(H))
        edge_sw = TH // 2 + (xx * TH / TW)
        edge_se = TH // 2 + ((TW - 1 - xx) * TH / TW)
        fm = np.zeros((H, TW), dtype=bool)
        if "sw" in drops:
            fm |= (yy >= edge_sw) & (yy < edge_sw + TH) & (xx <= TW // 2 + 1)
        if "se" in drops:
            fm |= (yy >= edge_se) & (yy < edge_se + TH) & (xx >= TW // 2 - 2)
        rock = rock_hi[(yy * 2) % (T * Q), (xx * 2) % (T * Q)] * 0.9
        a[fm, :3] = np.clip(rock[fm], 0, 255).astype(np.uint8)
        a[fm, 3] = 255
        ol = outline_mask(fm)
        a[ol, :3] = (0.75 * np.array(ROCKLINE) + 0.25 * a[ol, :3]).astype(np.uint8)
        return Image.fromarray(a, "RGBA")

    tiles["cliff_w"] = cliff_tile({"sw"})
    tiles["cliff_s"] = cliff_tile({"sw", "se"})
    tiles["cliff_e"] = cliff_tile({"se"})
    sheet = Image.new("RGBA", (4 * (TW + 2), 2 * (64 + 2)), (250, 246, 232, 255))
    row1 = ["grass", "dirt", "water", "rock"]
    for c, nm in enumerate(row1):
        sheet.paste(tiles[nm], (c * (TW + 2), 40))
    for c, nm in enumerate(["cliff_w", "cliff_s", "cliff_e"]):
        sheet.paste(tiles[nm], (c * (TW + 2), 80))
    sheet.save(os.path.join(OUT, "iso", "iso32_tiles.png"))

    # --- Demos aus Blob-Maschinen (Dorf-Layout tc_world.gd) ---
    dirt = {(x, y) for x in range(-5, 11) for y in range(-5, 9)}
    dirt |= {(x, 2) for x in range(11, 22)}
    water = {(-4, -13), (-5, -13), (-3, -13), (-6, -12), (-4, -12), (-2, -12), (-5, -12), (-3, -12), (-4, -11), (-5, -11), (-3, -11)}
    for p in [(6, -5), (7, -4), (8, -3), (9, -2)]:
        dirt.add(p)
    dirt -= water

    def bits_at(m, x, y):
        b = 0
        if (x, y - 1) in m: b |= 1
        if (x + 1, y - 1) in m: b |= 2
        if (x + 1, y) in m: b |= 4
        if (x + 1, y + 1) in m: b |= 8
        if (x, y + 1) in m: b |= 16
        if (x - 1, y + 1) in m: b |= 32
        if (x - 1, y) in m: b |= 64
        if (x - 1, y - 1) in m: b |= 128
        return canonical(b)

    idx = {b: i for i, b in enumerate(order)}
    tree_dir = os.path.join(BASE)
    trees = []
    for nm in ("tree_tree_oak", "tree_tree_pine", "tree_tree_oak2"):
        p = os.path.join(tree_dir, nm + ".png")
        if os.path.exists(p):
            trees.append(Image.open(p).convert("RGBA"))
    places = [(-4, 8, 1), (17, 3, 0), (-9, 1, 2), (6, 12, 0), (-14, -6, 1), (10, -6, 0)]

    # quadratische Dorf-Demo 32px
    X0, X1, Y0, Y1 = -16, 22, -16, 14
    canv = Image.new("RGBA", ((X1 - X0 + 1) * T, (Y1 - Y0 + 1) * T), (250, 246, 232, 255))
    for y in range(Y0, Y1 + 1):
        for x in range(X0, X1 + 1):
            px, py = (x - X0) * T, (y - Y0) * T
            canv.paste(Image.fromarray(bg32.astype(np.uint8), "RGB"), (px, py))
    for src, mats in (("water", mats32), ("dirt", mats32)):
        s = water if src == "water" else dirt
        for (x, y) in s:
            arr = make_tile(bits_at(s, x, y), bg32, mats[src], inks[src], T)
            canv.paste(Image.fromarray(arr, "RGB"), ((x - X0) * T, (y - Y0) * T))
    for bx, by, ti in sorted(places, key=lambda p: p[0] + p[1]):
        if not (X0 <= bx <= X1 and Y0 <= by <= Y1):
            continue
        t = trees[ti % len(trees)].resize((max(8, int(trees[ti % len(trees)].width * 0.26)), max(12, int(trees[ti % len(trees)].height * 0.26))), Image.LANCZOS)
        px, py = (bx - X0) * T + T // 2, (by - Y0) * T + T
        cell = Image.new("RGBA", (t.width + 10, t.height + 8), (0, 0, 0, 0))
        dd = ImageDraw.Draw(cell)
        dd.ellipse([cell.width // 2 - 8, cell.height - 7, cell.width // 2 + 8, cell.height - 1], fill=(40, 60, 30, 90))
        cell.paste(t, ((cell.width - t.width) // 2, 0), t)
        canv.alpha_composite(cell, (px - cell.width // 2, py - cell.height + 4))
    canv.convert("RGB").save(os.path.join(OUT, "village_demo_32.png"))

    # Iso-Dorf-Demo 32x16
    CW = (X1 - X0 + Y1 - Y0 + 2) * (TW // 2) + TW
    CH = (X1 - X0 + Y1 - Y0 + 2) * (TH // 2) + 160
    c2 = Image.new("RGBA", (CW, CH), (247, 241, 224, 255))
    gd = tiles["grass"]
    def ipos(sx, sy):
        return ((sx - X0) * (TW // 2) - (sy - Y0) * (TW // 2) + (Y1 - Y0) * (TW // 2),
                (sx + sy - X0 - Y0) * (TH // 2) + 30)
    for sy in range(Y0, Y1 + 1):
        for sx in range(X0, X1 + 1):
            px, py = ipos(sx, sy)
            c2.paste(gd, (int(px), int(py)), gd)
    for src in ("water", "dirt"):
        s = water if src == "water" else dirt
        for (x, y) in sorted(s, key=lambda p: (p[0] + p[1], p[0])):
            i = idx[bits_at(s, x, y)]
            t = Image.open(os.path.join(OUT, "iso", f"{src}_blob47_iso32.png")).convert("RGBA").crop(((i % 6) * TW, (i // 6) * TH, (i % 6 + 1) * TW, (i // 6 + 1) * TH))
            px, py = ipos(x, y)
            c2.paste(t, (int(px), int(py)), t)
    for bx, by, ti in sorted(places, key=lambda p: p[0] + p[1]):
        t = trees[ti % len(trees)].resize((max(8, int(trees[ti % len(trees)].width * 0.26)), max(12, int(trees[ti % len(trees)].height * 0.26))), Image.LANCZOS)
        px, py = ipos(bx, by)
        cell = Image.new("RGBA", (t.width + 10, t.height + 8), (0, 0, 0, 0))
        dd = ImageDraw.Draw(cell)
        dd.ellipse([cell.width // 2 - 8, cell.height - 7, cell.width // 2 + 8, cell.height - 1], fill=(40, 60, 30, 90))
        cell.paste(t, ((cell.width - t.width) // 2, 0), t)
        c2.alpha_composite(cell, (int(px) + TW // 2 - cell.width // 2, int(py) + TH - cell.height + 3))
    c2.save(os.path.join(OUT, "iso", "village_demo_iso32.png"))

    # --- html_assets: reine Gras-Kacheln fuer den Browser-Editor ---
    Image.fromarray(bg64.astype(np.uint8), "RGB").save(os.path.join(BASE, "html_assets", "grass64.png"))
    Image.fromarray(bg32.astype(np.uint8), "RGB").save(os.path.join(BASE, "html_assets", "grass32.png"))
    to_diamond(iso_shear(Image.fromarray(bgQ64.astype(np.uint8), "RGB"), 64, 32), 64, 32).save(os.path.join(BASE, "html_assets", "grass_iso64.png"))
    to_diamond(iso_shear(Image.fromarray(bgQ64.astype(np.uint8), "RGB"), TW, TH), TW, TH).save(os.path.join(BASE, "html_assets", "grass_iso32.png"))
    print("SMALL32_OK")

main()
