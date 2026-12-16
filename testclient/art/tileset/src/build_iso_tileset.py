#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Iso-Anime-Tileset: Rauten-Raster 64x32 (2:1, UO-Stil) aus den ComfyUI-Texturen.

Alle Boden-Kacheln werden als Raute (64x32, aussen transparent) geliefert.
Inhalt = Scherung der periodischen Textur im (u,v)-Raum -> jede Kachel setzt
sich an allen 3 Raupenkanten exakt aus demselben Welt-Texturfeld zusammen,
Nachbarn fuegen sich damit automatisch fugenlos (Autotile-Prinzip).
Klippen: Boden-Raute oben + Felsfront drunter (64x64-BBox), 2 Stufen stapelbar.
"""
import os, math
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

SRC = "/tmp/opencode/tileset_src"
OUT = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset/iso"
os.makedirs(OUT, exist_ok=True)
TW, TH = 64, 32
Q = 4
TS, IWE, IHE = 64 * Q, TW * Q, TH * Q
INK = (74, 54, 38)
FOAM = (240, 247, 242)
ROCKLINE = (58, 46, 36)

def load(name):
    return Image.open(os.path.join(SRC, name + ".png")).convert("RGB")

def seam_mirrored(im):
    a = np.asarray(im).astype(np.float32)
    h, w = a.shape[:2]
    b = a.copy()
    b[:, : w // 2] = a[:, w // 2 :][:, ::-1, :]
    b[: h // 2] = a[h // 2 :][::-1]
    return Image.fromarray(np.clip(np.round(b), 0, 255).astype(np.uint8), "RGB")

def tex_tile(name):
    im = seam_mirrored(load(name)).resize((TS, TS), Image.LANCZOS)
    a = np.asarray(im).astype(np.float32)
    blur = np.asarray(im.filter(ImageFilter.GaussianBlur(TS // 8))).astype(np.float32)
    out = a / np.maximum(blur, 1.0) * blur.mean(axis=(0, 1), keepdims=True)
    return Image.fromarray(np.clip(out, 0, 255).astype(np.uint8), "RGB")

def water_ramp(im):
    arr = np.asarray(im).astype(np.float32)
    lum = arr.mean(axis=2) / 255.0
    lo = np.array((64, 132, 196), dtype=np.float32)
    hi = np.array((198, 228, 244), dtype=np.float32)
    m = np.clip((lum - 0.35) / 0.6, 0, 1)[..., None]
    out = lo * (1 - m) + hi * m
    out = np.where((lum < 0.42)[..., None], out * 0.7, out)
    return Image.fromarray(np.clip(out, 0, 255).astype(np.uint8), "RGB")

def iso_shear(imq):
    """TS-Quadratfeld -> Iso-Rechteck (IWE x IHE) durch Scherung, dann auf 64x32."""
    plane = Image.new("RGB", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(imq, (i * TS, j * TS))
    out = plane.transform((IWE, IHE), Image.AFFINE, (1, 2, TS, -1, 2, TS), resample=Image.BICUBIC)
    return out.resize((TW, TH), Image.LANCZOS).convert("RGBA")

DIAMOND = Image.new("L", (TW, TH), 0)
_dd = ImageDraw.Draw(DIAMOND)
_dd.polygon([(0, TH // 2), (TW // 2, 0), (TW, TH // 2), (TW // 2, TH)], fill=255)

def to_diamond(im):
    out = im.convert("RGBA").copy()
    out.putalpha(Image.composite(out.split()[3], Image.new("L", (TW, TH), 0), DIAMOND))
    return out

def wavy(n, base, amp, phase, period):
    x = np.arange(n)
    return base + amp * np.sin(2 * math.pi * x / period + phase) + 0.3 * amp * np.sin(4 * math.pi * x / period + phase * 2.1 + 1)

def outline_mask(mask):
    m = mask.astype(np.uint8)
    ol = np.zeros(mask.shape, dtype=bool)
    ol[:-1] |= (m[:-1] ^ m[1:]).astype(bool); ol[1:] |= (m[:-1] ^ m[1:]).astype(bool)
    ol[:, :-1] |= (m[:, :-1] ^ m[:, 1:]).astype(bool); ol[:, 1:] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    return ol

def line_tile(outer_q, strip_q, strip_at, ink=INK):
    """Quadrat-TS: Streifen 'strip_q' am Rand strip_at ('min_y'=u-Kante, 'max_y'=v-Kante...), wellige Tintenlinie."""
    A = np.asarray(outer_q).astype(np.float32)
    B = np.asarray(strip_q).astype(np.float32)
    yb = wavy(TS, TS * 0.30, TS * 0.05, 0.7, TS)
    yy = np.arange(TS)[:, None]
    if strip_at == "max_y":
        m = yy >= yb[None, :]
    elif strip_at == "min_y":
        m = yy < yb[None, :]
    elif strip_at == "max_x":
        xb = wavy(TS, TS * 0.70, TS * 0.05, 2.2, TS)
        m = np.arange(TS)[None, :] >= xb[:, None]
    else:
        xb = wavy(TS, TS * 0.30, TS * 0.05, 3.4, TS)
        m = np.arange(TS)[None, :] < xb[:, None]
    out = A.copy()
    out[m] = B[m]
    if ink:
        ol = outline_mask(m)
        out[ol] = 0.75 * np.array(ink, dtype=np.float32) + 0.25 * out[ol]
    return Image.fromarray(np.clip(np.round(out), 0, 255).astype(np.uint8), "RGB")

def corner_tile(inner_q, outer_q, corner, ink=INK):
    ai = np.asarray(inner_q).astype(np.float32)
    ao = np.asarray(outer_q).astype(np.float32)
    xx, yy = np.meshgrid(np.arange(TS), np.arange(TS))
    cx = 0.0 if corner[1] in "wl" else float(TS)
    cy = 0.0 if corner[0] in "n" else float(TS)
    r = np.hypot(xx - cx, yy - cy)
    ang = np.arctan2(yy - cy, xx - cx)
    rr = TS * 0.62 + TS * 0.07 * np.sin(ang * 5 + 0.4) + TS * 0.04 * np.sin(ang * 9 + 1.2)
    m = r < rr
    out = ao.copy()
    out[m] = ai[m]
    if ink:
        ol = outline_mask(m)
        out[ol] = 0.75 * np.array(ink, dtype=np.float32) + 0.25 * out[ol]
    return Image.fromarray(np.clip(np.round(out), 0, 255).astype(np.uint8), "RGB")

def main():
    Gt = tex_tile("grass")
    Dt = tex_tile("dirt")
    Rt = tex_tile("rock").point(lambda p: min(255, int(p * 1.30 + 14)))
    Wt = water_ramp(tex_tile("water"))

    tiles = {
        "grass": to_diamond(iso_shear(Gt)),
        "dirt": to_diamond(iso_shear(Dt)),
        "water": to_diamond(iso_shear(Wt)),
        "rock": to_diamond(iso_shear(Rt)),
    }

    # Kanten: Linien konstant u (min_u/max_u) oder konstant v (min_v/max_v), Material X an dieser Kante
    # (u = x-Achse -> auf dem Bildschirm rechts-unten, v = y-Achse -> links-unten)
    for mat, qt, ink in (("dirt", Dt, INK), ("water", Wt, FOAM)):
        for d in ("min_u", "max_u", "min_v", "max_v"):
            if d == "max_v":
                sq = line_tile(qt, Gt, "max_y", ink)   # Gras-Streifen an v=1-Kante
            elif d == "min_v":
                sq = line_tile(qt, Gt, "min_y", ink)
            elif d == "max_u":
                sq = line_tile(qt, Gt, "max_x", ink)
            else:
                sq = line_tile(qt, Gt, "min_x", ink)
            tiles[f"{mat}_edge_{d}"] = to_diamond(iso_shear(sq))
        for c in ("nw", "ne", "sw", "se"):
            sq = corner_tile(qt, Gt, c, ink)
            tiles[f"{mat}_corner_{c}"] = to_diamond(iso_shear(sq))

    # --- Klippen-Raute mit Felsfront (BBox 64x64, Grundraute bei y 0..32) ---
    rock_hi = np.asarray(Rt).astype(np.float32)

    def cliff_tile(drops):
        H = 64
        a = np.zeros((H, 64, 4), dtype=np.uint8)
        g = np.asarray(tiles["grass"])
        a[:32] = g
        xx, yy = np.meshgrid(np.arange(64), np.arange(H))
        edge_sw = 16 + xx * 0.5     # Unterkante Raute linke Haelfe
        edge_se = 16 + (63 - xx) * 0.5
        fm = np.zeros((H, 64), dtype=bool)
        if "sw" in drops:
            fm |= (yy >= edge_sw) & (yy < edge_sw + 32) & (xx <= 33)
        if "se" in drops:
            fm |= (yy >= edge_se) & (yy < edge_se + 32) & (xx >= 30)
        rock = rock_hi[(yy * 2) % TS, (xx * 2) % TS] * 0.9
        a[fm, :3] = np.clip(rock[fm], 0, 255).astype(np.uint8)
        a[fm, 3] = 255
        ol = outline_mask(fm)
        a[ol, :3] = (0.75 * np.array(ROCKLINE) + 0.25 * a[ol, :3]).astype(np.uint8)
        # untere Ausblendung + Schlagschatten der Kantenkante ins Tal
        fade = np.clip((yy - 58) / 6.0, 0, 1)
        a[..., 3] = (a[..., 3] * (1 - fade)).astype(np.uint8)
        return Image.fromarray(a, "RGBA")

    tiles["cliff_s"] = cliff_tile({"sw", "se"})
    tiles["cliff_w"] = cliff_tile({"sw"})
    tiles["cliff_e"] = cliff_tile({"se"})
    # Felswand-Segment zum Stapeln (zweite Stufe), gleiche Breite/Hoehe wie eine Front
    fa = np.zeros((64, 64, 4), dtype=np.uint8)
    xx2, yy2 = np.meshgrid(np.arange(64), np.arange(64))
    top = np.where(xx2 <= 32, 16 + xx2 * 0.5, 16 + (63 - xx2) * 0.5)
    m = (yy2 >= top) & (yy2 < top + 64)
    rock = rock_hi[(yy2 * 2) % TS, (xx2 * 2) % TS] * 0.88
    fa[m, :3] = np.clip(rock[m], 0, 255).astype(np.uint8)
    fa[m, 3] = 255
    fade = np.clip((yy2 - 58) / 6.0, 0, 1)
    fa[..., 3] = (fa[..., 3] * (1 - fade)).astype(np.uint8)
    tiles["cliff_face"] = Image.fromarray(fa, "RGBA")

    # --- Sheet ---
    rows = [
        ("grass", "dirt", "water", "rock"),
        ("dirt_edge_min_u", "dirt_edge_max_u", "dirt_edge_min_v", "dirt_edge_max_v"),
        ("dirt_corner_nw", "dirt_corner_ne", "dirt_corner_sw", "dirt_corner_se"),
        ("water_edge_min_u", "water_edge_max_u", "water_edge_min_v", "water_edge_max_v"),
        ("water_corner_nw", "water_corner_ne", "water_corner_sw", "water_corner_se"),
        ("cliff_w", "cliff_s", "cliff_e", "cliff_face"),
    ]
    cell_h = [40, 40, 40, 40, 40, 72]
    sheet = Image.new("RGBA", (4 * (TW + 2), sum(cell_h) + 6), (250, 246, 232, 255))
    yy = 0
    for row, hh in zip(rows, cell_h):
        for c, nm in enumerate(row):
            t = tiles[nm]
            sheet.paste(t, (c * (TW + 2) + (TW - t.width) // 2, yy + (1 if hh < 64 else 4)), t)
        yy += hh + 1
    sheet.save(os.path.join(OUT, "andora_anime_iso_tiles.png"))

    z = 4
    lab = 26
    prev = Image.new("RGBA", (sheet.width * z, sheet.height * z + lab * 6), (250, 246, 232, 255))
    dr = ImageDraw.Draw(prev)
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 17)
    except Exception:
        font = ImageFont.load_default()
    yy = 0
    ysum = 0
    for row, hh in zip(rows, cell_h):
        for c, nm in enumerate(row):
            t = tiles[nm]
            tt = t.resize((t.width * z, t.height * z), Image.NEAREST)
            prev.paste(tt, (c * (TW + 2) * z, (ysum + 1) * z), tt)
            dr.text((c * (TW + 2) * z + 6, yy + 3), nm, fill=(20, 20, 20, 235), font=font)
        yy += hh * z + lab
        ysum += hh + 1
    prev.save(os.path.join(OUT, "andora_anime_iso_vorschau.png"))
    print("ISO_SHEET_OK", sheet.size)

    # --- Iso-Demo: Dorf aus tc_world.gd ---
    X0, X1, Y0, Y1 = -16, 20, -16, 13
    CW = (X1 - X0 + Y1 - Y0) * 32 + TW
    CH = (X1 - X0 + Y1 - Y0) * 16 + TH + 260
    canvas = Image.new("RGBA", (CW, CH), (0, 0, 0, 0))
    def iso_xy(mx, my):
        return ((mx - X0) * 32 + (Y - Y0) * -32 + (Y1 - Y0) * 32, (mx + my - X0 - Y0) * 16 + 220)
    dirt = set()
    for x in range(-5, 11):
        for y in range(-5, 9):
            dirt.add((x, y))
    for x in range(11, 22):
        dirt.add((x, 2))
    for p in [(6, -5), (7, -4), (8, -3), (9, -2)]:
        dirt.add(p)
    water = {(-4, -13), (-5, -13), (-3, -13), (-6, -12), (-4, -12), (-2, -12), (-5, -12), (-3, -12), (-4, -11), (-5, -11), (-3, -11)}

    def edge_pick(s, x, y, base, prefix):
        sides = []
        if (x, y - 1) not in s: sides.append("min_v")
        if (x, y + 1) not in s: sides.append("max_v")
        if (x - 1, y) not in s: sides.append("min_u")
        if (x + 1, y) not in s: sides.append("max_u")
        if len(sides) == 0:
            return base
        if len(sides) == 1:
            return f"{prefix}_edge_{sides[0]}"
        has_u = any(s2 in sides for s2 in ("min_u", "max_u"))
        has_v = any(s2 in sides for s2 in ("min_v", "max_v"))
        if has_u and has_v and len(sides) == 2:
            cu = "min_u" in sides
            cv = "min_v" in sides
            return f"{prefix}_corner_{('nw' if cu and cv else 'sw' if cu else 'ne' if cv else 'se')}"
        return f"{prefix}_edge_{sides[0]}"

    for s_y in range(Y0, Y1 + 1):
        for s_x in range(X0, X1 + 1):
            if (s_x, s_y) in water:
                nm = edge_pick(water, s_x, s_y, "water", "water")
            elif (s_x, s_y) in dirt:
                nm = edge_pick(dirt, s_x, s_y, "dirt", "dirt")
            else:
                nm = "grass"
            t = tiles[nm]
            px = (s_x - X0) * 32 - (s_y - Y0) * 32 + (Y1 - Y0) * 32
            py = (s_x + s_y - X0 - Y0) * 16 + 220
            canvas.paste(t, (int(px), int(py)), t)
    tdir = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset"
    trees = []
    for nm in ("tree_oak", "tree_pine", "tree_oak2"):
        p = os.path.join(tdir, f"tree_{nm}.png")
        if os.path.exists(p):
            trees.append(Image.open(p).convert("RGBA"))
    places = [(-4, 8, 1), (17, 3, 0), (-9, 1, 2), (6, 12, 0), (-14, -6, 1), (10, -6, 0)]
    # Mauer der Koppel als Klippen-Demo? nein flach -- Zaun spaeter.
    for bx, by, ti in sorted(places, key=lambda p: p[0] + p[1]):
        t = trees[ti % len(trees)]
        t = t.resize((int(t.width * 1.5), int(t.height * 1.5)), Image.LANCZOS)
        px = (bx - X0) * 32 - (by - Y0) * 32 + (Y1 - Y0) * 32 + 32
        py = (bx + by - X0 - Y0) * 16 + 220 + 30
        cell = Image.new("RGBA", (t.width + 24, t.height + 18), (0, 0, 0, 0))
        dd = ImageDraw.Draw(cell)
        dd.ellipse([cell.width // 2 - 17, cell.height - 14, cell.width // 2 + 17, cell.height - 3], fill=(40, 60, 30, 90))
        cell.paste(t, ((cell.width - t.width) // 2, 0), t)
        canvas.alpha_composite(cell, (int(px) - cell.width // 2, int(py) - cell.height + 10))
    bg = Image.new("RGBA", canvas.size, (247, 241, 224, 255))
    bg.alpha_composite(canvas)
    bg.save(os.path.join(OUT, "andora_anime_iso_demo.png"))
    print("ISO_DEMO_OK", canvas.size)

main()
