#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""3D-Platten-Look (nach Referenz-Bogen) fuer das 64x32-Iso-Set + Haus-Sprites.

1) Blob47-Iso-Kacheln bekommen einen Seitenstreifen (Gras-Plattform erhoeht
   ueber Weg/Wasser): unterhalb jeder Graskante liegt dunkle Materialsicht-
   kante + gruenlicher Uberhang-Lippen -> Wuerfel-/Tellerlook, Nahtlogik
   unveraendert (Maske bleibt identisch, nur Zusatzbander).
2) Haus-/Stall-Sprites: Freisteller wie bei Baeumen (Randflut-Floodfill,
   groesste Komponente, harter Alpha) -> iso/houses/.
3) Iso-Dorf-Demo mit 3D-Boeden + Haeusern (y-sortiert) -> iso/andora_iso_demo_3d.png
4) Editor-Assets transparent nach html_assets/iso3d/ fuer preview.html.
"""
import os, sys, math
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont
from collections import deque

SRC = "/tmp/opencode/tileset_src"
BASE = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset"
OUTI = os.path.join(BASE, "iso")
HOUSED = os.path.join(OUTI, "houses")
ED = os.path.join(BASE, "html_assets", "iso3d")
os.makedirs(HOUSED, exist_ok=True)
os.makedirs(ED, exist_ok=True)

TW, TH = 64, 32
Q = 4
T = 64
R = T * Q                     # 256 Super-Sampling Quadrat
RW, RH = R, R // 2            # 256x128 Iso super
INK = (74, 54, 38)
FOAM = (240, 247, 242)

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
    im = seam_mirrored(load(name)).resize((size, size), Image.LANCZOS)
    a = np.asarray(im).astype(np.float32)
    blur = np.asarray(im.filter(ImageFilter.GaussianBlur(max(1, size // 8)))).astype(np.float32)
    out = np.clip(a / np.maximum(blur, 1.0) * blur.mean(axis=(0, 1), keepdims=True), 0, 255)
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

def blob_mask(bits, phase=0.0, Rr=None):
    S = 3 * Rr
    F = np.zeros((S, S), dtype=np.uint8)
    for k, (bit, dy, dx) in SIDES.items():
        if bits & bit:
            y0 = Rr + dy * Rr
            x0 = Rr + dx * Rr
            F[y0:y0 + Rr, x0:x0 + Rr] = 255
    F[Rr:2 * Rr, Rr:2 * Rr] = 255
    s = np.asarray(Image.fromarray(F).filter(ImageFilter.GaussianBlur(max(1, int(round(Rr * 0.30))))), dtype=np.float32) / 255.0
    s = s[Rr:2 * Rr, Rr:2 * Rr]
    xx, yy = np.meshgrid(np.arange(Rr), np.arange(Rr))
    wob = 0.055 * np.sin(2 * np.pi * (xx + yy) / (Rr * 0.45) + phase) + 0.03 * np.sin(2 * np.pi * xx / (Rr * 0.2) + phase * 1.7)
    return s > (0.60 + wob)

def outline_mask(mask):
    m = mask.astype(np.uint8)
    ol = np.zeros(mask.shape, dtype=bool)
    ol[:-1] |= (m[:-1] ^ m[1:]).astype(bool); ol[1:] |= (m[:-1] ^ m[1:]).astype(bool)
    ol[:, :-1] |= (m[:, :-1] ^ m[:, 1:]).astype(bool); ol[:, 1:] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    return ol

def shear_mask(m, rw, rh):
    """bool-Maske (quadratisch) -> Iso-Rechteck wie die Farbebenen."""
    im = Image.fromarray((m * 255).astype(np.uint8))
    TS = im.width
    plane = Image.new("L", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(im, (i * TS, j * TS))
    out = plane.transform((TS, TS // 2), Image.AFFINE, (1, 2, TS, -1, 2, TS), resample=Image.BILINEAR)
    return out.resize((rw, rh), Image.LANCZOS)

def shear_rgb(arr, rw, rh):
    im = Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")
    TS = im.width
    plane = Image.new("RGB", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(im, (i * TS, j * TS))
    out = plane.transform((TS, TS // 2), Image.AFFINE, (1, 2, TS, -1, 2, TS), resample=Image.BICUBIC)
    return out.resize((rw, rh), Image.LANCZOS)

def diamond_alpha(rw, rh):
    a = Image.new("L", (rw, rh), 0)
    ImageDraw.Draw(a).polygon([(0, rh // 2), (rw // 2, 0), (rw, rh // 2), (rw // 2, rh)], fill=255)
    return a

def make_iso3d(bits, bgq, matq, ink, side_rgb, lip_rgb, side_h=0.10):
    """Super-Res Iso-Kachel (RW x RH) mit 3D-Seitenstreifen unter Grasraendern."""
    m = blob_mask(bits, phase=bits * 0.7, Rr=R)
    tq = bgq.copy()
    tq[m] = matq[m]
    ol = outline_mask(m)
    tq[ol] = 0.72 * np.array(ink, dtype=np.float32) + 0.28 * tq[ol]
    col = np.asarray(shear_rgb(tq, RW, RH)).astype(np.float32)
    gi = np.asarray(shear_mask(~m, RW, RH), dtype=np.float32) / 255.0 > 0.5   # Grasgebiet in Iso-Pixeln
    g = np.asarray(col)
    s = max(2, int(round(RH * side_h)))        # Seitenhoehe
    g_up = np.zeros_like(gi); g_up[:-s] = gi[s:]   # Gras einen Stufen nach 'unten' projiziert
    band = g_up & ~gi                              # Materialsichtkante direkt unter Gras
    lip = np.zeros_like(gi); lip[:-1] = band[1:]; lip &= ~band   # 1px Uberhang-Lippe oben
    g[band] = 0.75 * np.array(side_rgb, np.float32) + 0.25 * g[band]
    g[lip] = np.array(lip_rgb, np.float32)
    edge = outline_mask(band) & ~band
    g[edge] = 0.6 * np.array(INK, np.float32) + 0.4 * g[edge]
    out = Image.fromarray(np.clip(g, 0, 255).astype(np.uint8), "RGB")
    out = out.convert("RGBA")
    out.putalpha(diamond_alpha(RW, RH))
    return out.resize((TW, TH), Image.LANCZOS)

def cutout(name, soften_edge_only=True):
    im = load(name).convert("RGB")
    a = np.asarray(im).astype(np.float32)
    h, w = a.shape[:2]
    rand = np.concatenate([a[:6].reshape(-1, 3), a[-6:].reshape(-1, 3),
                           a[:, :6].reshape(-1, 3), a[:, -6:].reshape(-1, 3)])
    bg = np.median(rand, axis=0)
    dist = np.sqrt(((a - bg[None, None, :]) ** 2).sum(axis=2))
    cmax = a.max(axis=2); cmin = a.min(axis=2)
    # Nur ECHtes Hintergrundweiss entfernen – hellgraue Sockel/Fundamente
    # (cmax>180 war zu grossuegelig) durfen nicht mitgefressen werden,
    # sonst fehlt dem Haus die Basis und es wirkt freigestellt-freischwebend.
    helles_neutral = (cmax > 232) & ((cmax - cmin) < 24)
    near_bg = (dist < 55) | helles_neutral
    seen = np.zeros_like(near_bg)
    dq = deque()
    for x in range(w):
        for y in (0, h - 1):
            if near_bg[y, x] and not seen[y, x]:
                seen[y, x] = True; dq.append((y, x))
    for y in range(h):
        for x in (0, w - 1):
            if near_bg[y, x] and not seen[y, x]:
                seen[y, x] = True; dq.append((y, x))
    while dq:
        y, x = dq.popleft()
        for dyy, dxx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            ny, nx = y + dyy, x + dxx
            if 0 <= ny < h and 0 <= nx < w and near_bg[ny, nx] and not seen[ny, nx]:
                seen[ny, nx] = True; dq.append((ny, nx))
    obj = ~seen
    lab = np.zeros((h, w), dtype=np.int32)
    cid = 0; best, bestn = 0, 0
    for sy in range(h):
        for sx in range(w):
            if obj[sy, sx] and lab[sy, sx] == 0:
                cid += 1
                st = [(sy, sx)]; lab[sy, sx] = cid; n = 0
                while st:
                    cy_, cx_ = st.pop(); n += 1
                    for dyy, dxx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                        ny, nx = cy_ + dyy, cx_ + dxx
                        if 0 <= ny < h and 0 <= nx < w and obj[ny, nx] and lab[ny, nx] == 0:
                            lab[ny, nx] = cid; st.append((ny, nx))
                if n > bestn:
                    bestn, best = n, cid
    keep = (lab == best)
    alpha = keep.astype(np.float32)
    # Weiches Kantenglätten OHNE Erosion (MinFilter fraess 2 px von der
    # Gebaeudebasis weg -> Luftspalt zwischen Fundament und Boden).
    al = Image.fromarray((alpha * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(0.6))
    alpha = np.asarray(al).astype(np.float32) / 255.0
    alpha = np.where(alpha > 0.45, np.maximum(alpha, 0.94), 0.0)
    out = np.zeros((h, w, 4), dtype=np.uint8)
    out[..., :3] = np.clip(a, 0, 255).astype(np.uint8)
    out[..., 3] = (alpha * 255).astype(np.uint8)
    ci = Image.fromarray(out, "RGBA")
    bb = ci.split()[3].getbbox()
    if bb:
        ci = ci.crop(bb)
    return ci

def main():
    order = sorted({canonical(b) for b in range(256)})
    assert len(order) == 47

    bgq = tex_flat("grass", R)
    dirtq = tex_flat("dirt", R)
    waterq = water_ramp(tex_flat("water", R))

    def upscale(a, size):
        return np.asarray(Image.fromarray(a.astype(np.uint8)).resize((size, size), Image.LANCZOS)).astype(np.float32)
    bgR = upscale(bgq, R)
    dirtR = upscale(dirtq, R)
    waterR = upscale(waterq, R)

    sheets = {}
    specs = {"dirt": (dirtR, (96, 70, 48), (86, 110, 58)),       # Seitenwand Braun, Lippe grasgruen
             "water": (waterR, (52, 96, 138), (72, 100, 60))}    # UferSchatten + Lippe
    for nm, (matq, side, lip) in specs.items():
        sheet = Image.new("RGBA", (6 * TW, 8 * TH), (0, 0, 0, 0))
        for i, bits in enumerate(order):
            t = make_iso3d(bits, bgR, matq, INK if nm == "dirt" else FOAM, side, lip)
            sheet.paste(t, ((i % 6) * TW, (i // 6) * TH), t)
        sheets[nm] = sheet
        sheet.save(os.path.join(ED, f"{nm}_blob47_iso3d.png"))

    # Galerieblatt (auf Papierhintergrund)
    gal = Image.new("RGBA", (6 * (TW + 2), 2 * (TH + 2) + 8), (250, 246, 232, 255))
    for r_i, nm in enumerate(("dirt", "water")):
        for i in range(47):
            t = sheets[nm].crop(((i % 6) * TW, (i // 6) * TH, (i % 6 + 1) * TW, (i // 6 + 1) * TH))
            gal.paste(t, (i % 6 * (TW + 2), 4 + r_i * (TH + 2) + (i // 6) * 0), t)
    # kompakter: zwei Reihen a 6
    gal = Image.new("RGBA", (6 * (TW + 2), 16 * (TH + 2) + 4), (250, 246, 232, 255))
    for nm, r_i in (("dirt", 0), ("water", 8)):
        for i in range(47):
            t = sheets[nm].crop(((i % 6) * TW, (i // 6) * TH, (i % 6 + 1) * TW, (i // 6 + 1) * TH))
            rr = r_i + i // 6
            if rr >= 16:
                break
            gal.paste(t, ((i % 6) * (TW + 2), 2 + rr * (TH + 2)), t)
    gal.save(os.path.join(OUTI, "iso3d_blob47_tiles.png"))

    # --- Haeuser ---
    houses = {}
    for nm in ("house_cottage", "house_tavern", "house_stone", "stall_market"):
        p = os.path.join(SRC, nm + ".png")
        if not os.path.exists(p):
            print("HAUS FEHLT (noch nicht generiert):", nm)
            continue
        ci = cutout(nm)
        sc = 170.0 / ci.height if nm != "stall_market" else 120.0 / ci.height
        ci = ci.resize((max(1, int(ci.width * sc)), max(1, int(ci.height * sc))), Image.LANCZOS)
        # Schatten-Oval liegt an der Hausbasis (Mitte 2 px UNTER dem Fundament),
        # nicht 12 px darunter: kein sichtbarer Luftspalt -> Gebaeude steht fest.
        PAD = 12
        cell = Image.new("RGBA", (ci.width + 16, ci.height + PAD), (0, 0, 0, 0))
        dd = ImageDraw.Draw(cell)
        fw = min(ci.width * 0.55, 70)
        dd.ellipse([cell.width // 2 - fw, ci.height - 4, cell.width // 2 + fw, ci.height + 8],
                   fill=(35, 50, 28, 70))
        cell.paste(ci, (8, 0), ci)
        houses[nm] = cell
        cell.save(os.path.join(HOUSED, nm + ".png"))
        print("CUTOUT_OK", nm, ci.size)

    # --- 3D-Dorf-Demo ---
    X0, X1, Y0, Y1 = -16, 22, -16, 14
    CW = (X1 - X0 + Y1 - Y0 + 2) * (TW // 2) + TW
    CH = (X1 - X0 + Y1 - Y0 + 2) * (TH // 2) + 180
    canvas = Image.new("RGBA", (CW, CH), (247, 241, 224, 255))
    grass_iso = Image.open(os.path.join(BASE, "html_assets", "grass_iso64.png")).convert("RGBA")
    dirt = {(x, y) for x in range(-5, 11) for y in range(-5, 9)}
    dirt |= {(x, 2) for x in range(11, 22)}
    dirt |= {(6, -5), (7, -4), (8, -3), (9, -2)}
    water = {(-4, -13), (-5, -13), (-3, -13), (-6, -12), (-4, -12), (-2, -12), (-5, -12), (-3, -12), (-4, -11), (-5, -11), (-3, -11)}
    dirt -= water

    def bits_at(s, x, y):
        b = 0
        if (x, y - 1) in s: b |= 1
        if (x + 1, y - 1) in s: b |= 2
        if (x + 1, y) in s: b |= 4
        if (x + 1, y + 1) in s: b |= 8
        if (x, y + 1) in s: b |= 16
        if (x - 1, y + 1) in s: b |= 32
        if (x - 1, y) in s: b |= 64
        if (x - 1, y - 1) in s: b |= 128
        return canonical(b)

    idx = {b: i for i, b in enumerate(order)}
    def ipos(sx, sy):
        return ((sx - X0) * 32 - (sy - Y0) * 32 + (Y1 - Y0) * 32,
                (sx + sy - X0 - Y0) * 16 + 40)
    for sy in range(Y0, Y1 + 1):
        for sx in range(X0, X1 + 1):
            px, py = ipos(sx, sy)
            canvas.paste(grass_iso, (int(px), int(py)), grass_iso)
    for nm in ("water", "dirt"):
        s = water if nm == "water" else dirt
        for (x, y) in sorted(s, key=lambda p: (p[0] + p[1], p[0])):
            i = idx[bits_at(s, x, y)]
            t = sheets[nm].crop(((i % 6) * TW, (i // 6) * TH, (i % 6 + 1) * TW, (i // 6 + 1) * TH))
            px, py = ipos(x, y)
            canvas.paste(t, (int(px), int(py)), t)

    trees = {}
    for key, nm in (("oak", "tree_tree_oak"), ("pine", "tree_tree_pine"), ("oak2", "tree_tree_oak2")):
        p = os.path.join(BASE, nm + ".png")
        if os.path.exists(p):
            trees[key] = Image.open(p).convert("RGBA")
    sprites = []
    if trees:
        for (bx, by), tk in zip([(-4, 8), (17, 3), (-12, 5), (14, 8), (-14, -6)], ["oak", "pine", "oak2", "pine", "oak"]):
            t = trees[tk].resize((int(trees[tk].width * 0.9), int(trees[tk].height * 0.9)), Image.LANCZOS)
            sprites.append((bx + by, bx, by, t, 10))
    hpos = {"house_cottage": (-8, -2), "house_tavern": (-9, 4), "house_stone": (14, 5), "stall_market": (3, 2)}
    for nm, (bx, by) in hpos.items():
        if nm in houses:
            sprites.append((bx + by + 0.5, bx, by, houses[nm], 0))
    for _, bx, by, t, off in sorted(sprites, key=lambda s: (s[0], s[1])):
        px, py = ipos(bx, by)
        # Haus-Zelle: 12 px Schatten-PAD unter der Basis -> bei off=0 sitzt das
        # Fundament auf py+20 (Rautenmitte + 4), der Schatten schmiegt sich an.
        canvas.alpha_composite(t, (int(px) + 32 - t.width // 2, int(py) + 32 - t.height + off))
    canvas.save(os.path.join(OUTI, "andora_iso_demo_3d.png"))

    # Hause-Collage fuer Galerie
    if houses:
        items = [houses[k] for k in ("house_cottage", "house_tavern", "house_stone", "stall_market") if k in houses]
        W = sum(h.width for h in items) + 20 * (len(items) + 1)
        H = max(h.height for h in items) + 60
        col = Image.new("RGBA", (W, H), (250, 246, 232, 255))
        dr = ImageDraw.Draw(col)
        try:
            fnt = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 15)
        except Exception:
            fnt = ImageFont.load_default()
        x = 10
        for k, h in zip([k for k in ("house_cottage", "house_tavern", "house_stone", "stall_market") if k in houses], items):
            col.paste(h, (x, 30), h)
            dr.text((x + 4, 8), k, fill=(30, 30, 30, 255), font=fnt)
            x += h.width + 20
        col.save(os.path.join(HOUSED, "houses_sheet.png"))
    print("ISO3D_OK")

main()
