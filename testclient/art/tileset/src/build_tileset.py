#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Nahtloses 64x64-Anime-Tileset (Gras/Erde/Wasser/Klippe 1-2/Baeume) aus ComfyUI-Texturen.

Kachel-Semantik (Autotile-Logik wie RPG Maker MZ, nur ohne Rauten):
  *_base            = reines Material, laeuft wegen Spiegel-Periodisierung fugenlos
  *_kante_<seite>   = Fliesst wie 'full' in alle Richtungen, aber an Seite <seite>
                      liegt Nachbar-Material 'band' als welliger Streifen
  *_ecke_<seite>    = Material füllt alles BIS auf ein gevierteltes Eck (Seite)
Kanten-Regel: Kachel deren Seite X das Material M zeigt, passt an jede Kachel,
deren Seite X ebenfalls M an den Rand legt (weil identischer Textur-Crop).
"""
import os, math
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont
from collections import deque

SRC = "/tmp/opencode/tileset_src"
OUT = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset"
os.makedirs(OUT, exist_ok=True)
T = 64
INK = np.array((74, 54, 38), dtype=np.float32)
FOAM = np.array((240, 247, 242), dtype=np.float32)

def load(name):
    return Image.open(os.path.join(SRC, name + ".png")).convert("RGB")

def seam_mirrored(im):
    a = np.asarray(im).astype(np.float32)
    h, w = a.shape[:2]
    b = a.copy()
    b[:, : w // 2] = a[:, w // 2 :][:, ::-1, :]
    b[: h // 2] = a[h // 2 :][::-1]
    return np.clip(np.round(b), 0, 255).astype(np.uint8)

def tile64(arr, box=None):
    im = Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")
    if box:
        im = im.crop(box)
    return np.asarray(im.resize((T, T), Image.LANCZOS)).astype(np.float32)

def flatten_gradient(arr, sigma=18):
    """Grobstruktur-Farbverlaeufe entfernen: /blur * globaler Mittel -> gleichmaessiger Ton."""
    im = Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")
    blur = np.asarray(im.filter(ImageFilter.GaussianBlur(sigma))).astype(np.float32)
    mean = blur.mean(axis=(0, 1), keepdims=True)
    out = arr / np.maximum(blur, 1.0) * mean
    return np.clip(out * 0.92 + arr * 0.08, 0, 255)

def recolour_blue_ramp(arr):
    """Wasser: Helligkeit -> blaue Farbrampe (keine weissen Luecken)."""
    lum = arr.mean(axis=2) / 255.0
    lo = np.array((64, 132, 196), dtype=np.float32)
    hi = np.array((198, 228, 244), dtype=np.float32)
    m = np.clip((lum - 0.35) / 0.6, 0, 1)[..., None]
    out = lo[None, None] * (1 - m) + hi[None, None] * m
    # Tintenlinien erhalten: dunkle Pixel dunkelblau
    dark = (lum < 0.42)[..., None]
    out = np.where(dark, out * 0.7, out)
    return np.clip(out, 0, 255)

def wave(base, amp, phase):
    x = np.arange(T)
    return base + amp * np.sin(2 * math.pi * x / T + phase) + 2.2 * np.sin(4 * math.pi * x / T + phase * 2.1 + 1.0)

def outline_mask(mask, thick=2):
    """Dünne Kontur entlang einer Region (Boolesche Maske)."""
    m = mask.astype(np.uint8)
    ol = np.zeros(mask.shape, dtype=bool)
    ol[:-1] |= (m[:-1] ^ m[1:]).astype(bool)
    ol[1:] |= (m[:-1] ^ m[1:]).astype(bool)
    ol[:, :-1] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    ol[:, 1:] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    if thick == 3:
        ol = np.asarray(Image.fromarray((ol * 255).astype(np.uint8)).filter(ImageFilter.MaxFilter(3))) > 127
    return ol

def put(out, mask, color):
    out[mask] = 0.75 * np.asarray(color, dtype=np.float32) + 0.25 * out[mask]
    return out

def band_tile(fill, band, side, band_w=22.0, ink=INK, phase=0.7, shadow=False):
    """Fliese: Grundmaterial 'fill', an 'side' (n/s/w/o) welliger Streifen 'band'.
    Der Streifen beruehrt die andern drei Kachelraender NICHT -> Randinhalt = fill,
    damit passt die Kachel an jede fill-Kachel."""
    t = fill.copy()
    xx, yy = np.meshgrid(np.arange(T), np.arange(T))
    yb = wave(band_w, 6.0, phase)
    if side == "n":
        m = yy < yb[None, :]
    elif side == "s":
        yb2 = wave(T - band_w, 6.0, phase)
        m = yy > yb2[None, :]
    elif side == "w":
        xb = wave(band_w, 6.0, phase)
        m = xx < xb[:, None]
    else:  # o
        xb2 = wave(T - band_w, 6.0, phase)
        m = xx > xb2[:, None]
    # Band mit Periodizitaet: Wellenfunktion muss an den parallel laufenden Raendern
    # uebereinstimmen -> yb(0)==yb(T-1)? Sinusperiode T ja fuer n/s; w/o nutzen xx,
    # Rand oben/unten: y-abhaengige Welle analog bauen:
    if side in ("w", "o"):
        yv = wave(band_w if side == "w" else T - band_w, 6.0, phase)  # x-grenze pro Zeile y
        m = (xx < yv[:, None]) if side == "w" else (xx > yv[:, None])
    t[m] = band[m]
    if ink is not None:
        put(t, outline_mask(m, 2), ink)
    if shadow:  # Schlagschatten im fill-Material entlang der Bandkante
        for off in range(1, 6):
            ring = outline_mask(m, 2 + off) & ~m
            f = 0.30 * (1 - off / 6)
            t[ring] = t[ring] * (1 - f) + np.array([70, 58, 44], dtype=np.float32) * f
    return t

def corner_tile(fill, core, side, r0=30.0, ink=INK, phase=0.4):
    """Fuellt 'core' in einer Ecke (n/s + w/o), Rest 'fill'. Eckseite z.B. 'so'."""
    xx, yy = np.meshgrid(np.arange(T), np.arange(T))
    cx = {"w": 2.0, "o": T - 3.0}[side[1] if len(side) > 1 else "w"]
    cy = {"n": 2.0, "s": T - 3.0}[side[0]]
    dx = xx - cx
    dy = yy - cy
    r = np.sqrt(dx * dx + dy * dy)
    ang = np.arctan2(dy, dx)
    rr = r0 + 5 * np.sin(ang * 5 + phase) + 2 * np.sin(ang * 9 + phase * 2)
    m = r < rr
    t = fill.copy()
    t[m] = core[m]
    if ink is not None:
        put(t, outline_mask(m, 2), ink)
    return t

def two_band_tile(fill, band, side_a, side_b, band_w=20.0, ink=INK, phase=0.7):
    """Gegenueberliegende Bander (z.B. n+s): fill nur in der Mitte."""
    t = fill.copy()
    ta = band_tile(fill, band, side_a, band_w, ink=None, phase=phase)
    ma = band_tile(fill, band, side_a, band_w, ink=None, phase=phase)
    # Masken rekonstruieren:
    xx, yy = np.meshgrid(np.arange(T), np.arange(T))
    def mask_of(side):
        wv = wave(band_w if side in ("n", "w") else T - band_w, 6.0, phase)
        if side == "n": return yy < wv[None, :]
        if side == "s": return yy > wv[None, :]
        if side == "w": return xx < wv[:, None]
        return xx > wv[:, None]
    m1, m2 = mask_of(side_a), mask_of(side_b)
    m = m1 | m2
    t = fill.copy()
    t[m] = band[m]
    if ink is not None:
        put(t, outline_mask(m, 2), ink)
    return t

def main():
    grass = tile64(flatten_gradient(np.asarray(seam_mirrored(load("grass"))).astype(np.float32)))
    dirt = tile64(seam_mirrored(load("dirt")))
    rock = tile64(seam_mirrored(load("rock")))
    water = tile64(recolour_blue_ramp(np.asarray(seam_mirrored(load("water"))).astype(np.float32)))
    G, D, W, R = grass, dirt, water, np.clip(rock * 1.30 + 14, 0, 255)

    tiles, labels = {}, []
    def put_tile(nm, arr, label):
        tiles[nm] = np.clip(arr, 0, 255)
        labels.append(nm)

    put_tile("grass_base", G, "Gras Basis")
    put_tile("grass_var1", np.clip(G * 0.965, 0, 255), "Gras dunkler")
    put_tile("grass_var2", np.clip(G * 1.035, 0, 255), "Gras heller")
    put_tile("dirt_base", D, "Erde Weg")
    put_tile("water_base", W, "Wasser")

    # Erde in Gras
    for sd, ph in (("n", 0.7), ("s", 2.3), ("w", 1.3), ("o", 3.7)):
        put_tile(f"dirt_edge_{sd}", band_tile(D, G, sd, 22.0, INK, ph), f"Erde, Gras-Kante {sd}")
    for sd, ph in (("nw", 0.5), ("no", 1.7), ("sw", 3.1), ("so", 4.4)):
        put_tile(f"dirt_corner_{sd}", corner_tile(D, G, sd, 34, INK, ph), f"Erde, Gras-Ecke {sd}")
    # Gras-Insel in Erde (Einzelkachel Wegkreuzung)
    put_tile("dirt_isle_n", two_band_tile(G, D, "n", "s", 18, INK, 1.1), "Gras mit Erd-Baendern n+s")

    # Wasser in Gras, Schaumkante
    for sd, ph in (("n", 0.9), ("s", 2.2), ("w", 1.5), ("o", 4.0)):
        put_tile(f"water_edge_{sd}", band_tile(W, G, sd, 20.0, FOAM, ph, shadow=False), f"Wasser, Gras-Kante {sd}")
    for sd, ph in (("nw", 0.6), ("no", 1.9), ("sw", 3.3), ("so", 4.8)):
        put_tile(f"water_corner_{sd}", corner_tile(W, G, sd, 32, FOAM, ph), f"Wasser, Gras-Ecke {sd}")

    # Klippen: Gras oben, Felsband an Absturzseite
    for sd, ph in (("n", 2.0), ("s", 0.7), ("w", 1.2), ("o", 3.3)):
        put_tile(f"cliff_edge_{sd}", band_tile(G, R, sd, 20.0, np.array((58, 46, 36), dtype=np.float32), ph, shadow=True), f"Plateau, Felskante {sd}")
    def cliff_corner_tile(corner):
        """Felsband entlang zweier Absturzkanten, innen verrundet. corner: 'so','no','sw','nw'."""
        bw = 20.0
        xx, yy = np.meshgrid(np.arange(T), np.arange(T))
        xflip = "w" in corner
        yflip = "n" in corner
        X = (T - 1 - xx) if xflip else xx
        Y = (T - 1 - yy) if yflip else yy
        m = ((Y >= T - bw) & (X <= T - bw)) | ((X >= T - bw) & (Y <= T - bw)) | (((T - X) ** 2 + (T - Y) ** 2) <= bw * bw)
        t = G.copy()
        t[m] = R[m]
        # Schlagschatten im Gras entlang der Innenkante
        for off in range(1, 6):
            ring = outline_mask(m, 2 + off) & ~m
            f = 0.30 * (1 - off / 6)
            t[ring] = t[ring] * (1 - f) + np.array([70, 58, 44], dtype=np.float32) * f
        put(t, outline_mask(m, 2), np.array((58, 46, 36), dtype=np.float32))
        return t
    for sd in ("so", "no", "sw", "nw"):
        put_tile(f"cliff_corner_{sd}", cliff_corner_tile(sd), f"Plateau, Felsecke {sd}")
    put_tile("cliff_face", R, "Felsfront (stapelbar)")
    fb = R * 0.9
    fb[T - 6:] = fb[T - 6:] * 0.55 + np.array((40, 34, 28), dtype=np.float32) * 0.45
    put_tile("cliff_face_bottom", fb, "Felsfront + Bodenrand")
    ft = np.clip(R * 1.07, 0, 255)
    ft[:4] = ft[:4] * 0.8
    put_tile("cliff_face_top", ft, "Felsfront + Anhoehung")

    # --- Baeume ---
    def cutout(name):
        im = load(name).convert("RGB")
        a = np.asarray(im).astype(np.float32)
        h, w = a.shape[:2]
        # Hintergrundfarbe aus Randmitteln schaetzen (nicht stures Weiss)
        rand = np.concatenate([a[:6].reshape(-1, 3), a[-6:].reshape(-1, 3),
                               a[:, :6].reshape(-1, 3), a[:, -6:].reshape(-1, 3)])
        bg = np.median(rand, axis=0)
        dist = np.sqrt(((a - bg[None, None, :]) ** 2).sum(axis=2))
        cmax = a.max(axis=2)
        cmin = a.min(axis=2)
        helles_neutral = (cmax > 180) & ((cmax - cmin) < 62)   # Weiss-/Vignette-Pixel
        near_bg = (dist < 62) | helles_neutral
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
        cid = 0
        best, bestn = 0, 0
        for sy in range(0, h, 1):
            for sx in range(0, w, 1):
                if obj[sy, sx] and lab[sy, sx] == 0:
                    cid += 1
                    st = [(sy, sx)]
                    lab[sy, sx] = cid
                    n = 0
                    while st:
                        cy_, cx_ = st.pop()
                        n += 1
                        for dyy, dxx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                            ny, nx = cy_ + dyy, cx_ + dxx
                            if 0 <= ny < h and 0 <= nx < w and obj[ny, nx] and lab[ny, nx] == 0:
                                lab[ny, nx] = cid; st.append((ny, nx))
                    if n > bestn:
                        bestn, best = n, cid
        keep = (lab == best)
        soft = np.clip(dist / 42.0, 0, 1)  # kantige Pixel nahe BG -> transparent
        alpha = keep.astype(np.float32) * soft
        al = Image.fromarray((alpha * 255).astype(np.uint8)).filter(ImageFilter.MinFilter(5)).filter(ImageFilter.GaussianBlur(0.6))
        alpha = np.asarray(al).astype(np.float32) / 255.0
        alpha = np.where(alpha > 0.5, np.maximum(alpha, 0.92), 0.0)  # harte Kante: kein Halo ueber Gras
        rgb = a.copy()
        filled = np.asarray(Image.fromarray(np.clip(rgb, 0, 255).astype(np.uint8)).filter(ImageFilter.MinFilter(7)))
        edge = (alpha > 0.02) & (alpha < 0.98)
        rgb[edge] = filled[edge]
        out = np.zeros((h, w, 4), dtype=np.uint8)
        out[..., :3] = np.clip(rgb, 0, 255).astype(np.uint8)
        out[..., 3] = (alpha * 255).astype(np.uint8)
        ci = Image.fromarray(out, "RGBA")
        bb = ci.split()[3].getbbox()
        if bb:
            ci = ci.crop(bb)
        return ci

    trees = []
    for nm, lb in (("tree_oak", "Baum Eiche"), ("tree_pine", "Baum Kiefer"), ("tree_oak2", "Baum Birke")):
        t = cutout(nm)
        sc = min(T / t.width, (T * 1.25) / t.height, 1.0)
        if sc < 1:
            t = t.resize((max(1, int(t.width * sc)), max(1, int(t.height * sc))), Image.LANCZOS)
        trees.append((nm, lb, t))

    # --- Sheet (6 Spalten) ---
    COLS = 6
    layout = [
        ["grass_base", "grass_var1", "grass_var2", "dirt_base", "water_base", "dirt_isle_n"],
        ["dirt_edge_n", "dirt_edge_s", "dirt_edge_w", "dirt_edge_o", "dirt_corner_nw", "dirt_corner_no"],
        ["dirt_corner_sw", "dirt_corner_so", "water_edge_n", "water_edge_s", "water_edge_w", "water_edge_o"],
        ["water_corner_nw", "water_corner_no", "water_corner_sw", "water_corner_so", "cliff_face_top", "cliff_face"],
        ["cliff_face_bottom", "cliff_edge_n", "cliff_edge_s", "cliff_edge_w", "cliff_edge_o", "cliff_corner_nw"],
        ["cliff_corner_no", "cliff_corner_sw", "cliff_corner_so", None, None, None],
    ]
    rows = len(layout) + 1
    sheet = Image.new("RGBA", (COLS * T, rows * T), (250, 246, 232, 255))
    for r, rownames in enumerate(layout):
        for c, nm in enumerate(rownames):
            if nm:
                sheet.paste(Image.fromarray(tiles[nm].astype(np.uint8), "RGB"), (c * T, r * T))
    for i, (nm, lb, t) in enumerate(trees):
        base = Image.fromarray(tiles["grass_base"].astype(np.uint8), "RGB").convert("RGBA")
        cell = Image.new("RGBA", (T, T), (0, 0, 0, 0))
        cell.paste(t, ((T - t.width) // 2, T - t.height), t)
        base.alpha_composite(cell)
        sheet.paste(base, (i * T, (rows - 1) * T))
    sheet.save(os.path.join(OUT, "andora_anime_tiles_64.png"))

    # Vorschau 4x mit Labels
    z = 4
    lh = 30
    prev = Image.new("RGBA", (COLS * T * z, rows * T * z + lh * (rows + 1)), (250, 246, 232, 255))
    dr = ImageDraw.Draw(prev)
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 20)
    except Exception:
        font = ImageFont.load_default()
    yy = 0
    for r, rownames in enumerate(layout):
        for c, nm in enumerate(rownames):
            if nm:
                timg = Image.fromarray(tiles[nm].astype(np.uint8), "RGB").resize((T * z, T * z), Image.NEAREST)
                prev.paste(timg, (c * T * z + c * 4, yy + 4))
                dr.text((c * T * z + c * 4 + 6, yy + 8), nm, fill=(20, 20, 20, 230), font=font)
        yy += T * z + lh + 4
    for i, (nm, lb, t) in enumerate(trees):
        base = Image.fromarray(tiles["grass_base"].astype(np.uint8), "RGB").convert("RGBA").resize((T * z, T * z), Image.NEAREST)
        tt = t.resize((t.width * z, t.height * z), Image.LANCZOS)
        base.alpha_composite(tt, ((T * z - tt.width) // 2, T * z - tt.height))
        prev.paste(base, (i * (T * z + 4), yy + 4))
        dr.text((i * (T * z + 4) + 6, yy + 8), nm, fill=(20, 20, 20, 230), font=font)
    prev.save(os.path.join(OUT, "andora_anime_tiles_vorschau.png"))
    print("SHEET_OK", sheet.size)

    # --- Demo: Dorf aus tc_world.gd, 1 Tile = 2 m, nur aus Tiles zusammengesetzt ---
    MW, MH = 22, 15
    def w2t(x, y):
        return int(round((x + 18) / 2.0)), int(round((y + 16) / 2.0))
    dirtm = np.zeros((MH, MW), bool)
    waterm = np.zeros((MH, MW), bool)
    for x in range(-5, 11):
        for y in range(-5, 9):
            tx, ty = w2t(x, y)
            if 0 <= tx < MW and 0 <= ty < MH:
                dirtm[ty, tx] = True
    for x in range(11, 23):
        tx, ty = w2t(x, 2)
        dirtm[ty, tx] = True
    for tx, ty in [w2t(*p) for p in [(6, -5), (7, -4), (8, -3), (9, -2)]]:
        dirtm[ty, tx] = True
    for px, py in [(-4, -13), (-5, -13), (-3, -13), (-6, -12), (-4, -12), (-2, -12), (-5, -12), (-3, -12), (-4, -11), (-5, -11), (-3, -11)]:
        tx, ty = w2t(px, py)
        waterm[ty, tx] = True
    def nb(m, y, x):
        return 0 <= y < MH and 0 <= x < MW and m[y, x]
    canvas = Image.new("RGBA", (MW * T, MH * T))
    gv = [tiles["grass_base"], tiles["grass_var1"], tiles["grass_var2"], tiles["grass_base"]]
    # Klippen-Plateau (2 Stufen) oben rechts als Demonstration
    elev = np.zeros((MH, MW), dtype=np.int8)
    for y in range(0, 6):
        for x in range(16, 22):
            elev[y, x] = 1
    for y in range(0, 4):
        for x in range(18, 22):
            elev[y, x] = 2
    SIDES = (("n", (-1, 0)), ("s", (1, 0)), ("w", (0, -1)), ("o", (0, 1)))
    OPP = {"n": "s", "s": "n", "w": "o", "o": "w"}
    def pick_edge(m, base, edge, corner):
        sides = "".join(s for s, (dy, dx) in SIDES if not nb(m, y + dy, x + dx))
        cnt = len(sides)
        if cnt == 0:
            return base
        if cnt == 1:
            return f"{edge}_{sides}"
        if cnt == 2:
            if any(a in "ns" for a in sides) and any(b in "wo" for b in sides):
                return f"{corner}_{sides}"
            p = next(s for s in sides if s in "ns") if {"n", "s"} & set(sides) else next(s for s in sides if s in "wo")
            return f"{edge}_{p}"
        if cnt == 3:
            return f"{edge}_{OPP[next(s for s in 'nwso' if s not in sides)]}"
        return base
    for y in range(MH):
        for x in range(MW):
            if waterm[y, x]:
                nm = pick_edge(waterm, "water_base", "water_edge", "water_corner")
            elif dirtm[y, x]:
                nm = pick_edge(dirtm, "dirt_base", "dirt_edge", "dirt_corner")
            else:
                nm = None
            arr = tiles[nm] if nm else tiles["grass_base"]
            canvas.paste(Image.fromarray(arr.astype(np.uint8), "RGB"), (x * T, y * T))
    # Klippen: Kanten auf dem Plateau, Ecken bei zwei Abgruenden, Fronten bei 2 Stufen
    def e_of(y, x):
        return elev[y, x] if 0 <= y < MH and 0 <= x < MW else 0
    for y in range(MH):
        for x in range(MW):
            ev = elev[y, x]
            if ev == 0:
                continue
            drops = {s: ev - e_of(y + dy, x + dx) for s, (dy, dx) in (("n", (-1, 0)), ("s", (1, 0)), ("w", (0, -1)), ("o", (0, 1)))}
            for s, dr in drops.items():
                if dr >= 2:
                    nx, ny = x + {"w": -1, "o": 1}.get(s, 0), y + {"n": -1, "s": 1}.get(s, 0)
                    if 0 <= nx < MW and 0 <= ny < MH:
                        canvas.paste(Image.fromarray(np.clip(tiles["cliff_face_bottom"], 0, 255).astype(np.uint8), "RGB"), (nx * T, ny * T))
            edge_sides = [s for s, dr in drops.items() if dr >= 1]
            sn = next((s for s in edge_sides if s in "ns"), None)
            so = next((s for s in edge_sides if s in "wo"), None)
            if sn and so:
                canvas.paste(Image.fromarray(np.clip(tiles[f"cliff_corner_{sn}{so}"], 0, 255).astype(np.uint8), "RGB"), (x * T, y * T))
            elif edge_sides:
                for s in edge_sides:
                    canvas.paste(Image.fromarray(np.clip(tiles[f"cliff_edge_{s}"], 0, 255).astype(np.uint8), "RGB"), (x * T, y * T))
    # Baeume an den Original-Positionen (Baum -> Stamm-Tile, Sprite ragt nach oben)
    dr = ImageDraw.Draw(canvas)
    for bx, by in [(-4, 8), (17, 3), (-9, 1), (6, 12), (-14, -6)]:
        tx, ty = w2t(bx, by)
        t = trees[(tx + ty) % len(trees)][2]
        sc = 1.7 if t is not trees[1][2] else 2.0
        big = t.resize((max(1, int(t.width * sc)), max(1, int(t.height * sc))), Image.LANCZOS)
        cell = Image.new("RGBA", (big.width + 16, big.height + 12), (0, 0, 0, 0))
        cd = ImageDraw.Draw(cell)
        cx0, cy0 = cell.width // 2, cell.height - 6
        cd.ellipse([cx0 - 20, cy0 - 6, cx0 + 20, cy0 + 6], fill=(40, 60, 30, 90))
        cell.paste(big, ((cell.width - big.width) // 2, cell.height - big.height - 4), big)
        canvas.alpha_composite(cell, (tx * T + T // 2 - cell.width // 2, ty * T + T - cell.height + 10))
    canvas.save(os.path.join(OUT, "andora_anime_demo_dorf.png"))
    print("DEMO_OK", canvas.size)

    # Einzelne Baeume als transparente PNGs (64px-Basis, Anker unten-Mitte) exportieren
    for nm, lb, t in trees:
        t.save(os.path.join(OUT, f"tree_{nm}.png"))
    print("TREES_OK")

main()
