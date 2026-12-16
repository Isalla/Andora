#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Blob-Autotiling: 47 Kacheln pro Material (alle Rand-Faelle), RPG-Maker-MZ-Prinzip.

Bitlayout (Nachbarschaft 8er-Umgebung, Standard):
    128 | 1 | 2
    --- + - + ---
     64 | X | 4
    --- + - + ---
     32 | 16| 8
N=1, NO=2, O=4, SO=8, S=16, SW=32, W=64, NW=128  (X = Kachel selbst, immer Material)

Kanonische Regel (Godot 3x3-minimal): Eck-Bit nur relevant, wenn beide
angrenzenden Seiten gesetzt sind -> 47 eindeutige Masken. Material wird NUR auf den Materialkacheln gezeichnet
(Hintergrund jeder Kachel = Gras-Vollflche), deshalb passt JEDE Kombination
ohne Nachbarschafts-Logik: Wege = Material simply 'malen'.
"""
import os, math
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

SRC = "/tmp/opencode/tileset_src"
BASE = "/srv/dev-disk-by-uuid-4664798f-e326-4ec6-84a7-3169bc5a8242/nas/Projekt/pimmo/testclient/art/tileset"
OUT = os.path.join(BASE, "autotile47")
ISO = os.path.join(BASE, "iso")
os.makedirs(OUT, exist_ok=True)
T = 64
INK = (74, 54, 38)
FOAM = (240, 247, 242)
Q = 4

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

def tile64(im):
    a = np.asarray(im.resize((T, T), Image.LANCZOS)).astype(np.float32)
    blur = np.asarray(Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(8))).astype(np.float32)
    out = np.clip(a / np.maximum(blur, 1.0) * blur.mean(axis=(0, 1), keepdims=True), 0, 255)
    return out.astype(np.float32)

def water_ramp(arr):
    lum = arr.mean(axis=2) / 255.0
    lo = np.array((64, 132, 196), dtype=np.float32)
    hi = np.array((198, 228, 244), dtype=np.float32)
    m = np.clip((lum - 0.35) / 0.6, 0, 1)[..., None]
    out = lo * (1 - m) + hi * m
    return np.clip(np.where((lum < 0.42)[..., None], out * 0.7, out), 0, 255)

def canonical(bits):
    """Godot '3x3 minimal'-Regel: Eck-Bit nur gesetzt, wenn BEIDE Nachbarseiten gesetzt sind."""
    b = bits & (1 + 4 + 16 + 64)
    for c, (s1, s2) in CORNER_ADJ.items():
        if (bits & SIDES[c][0]) and (bits & SIDES[s1][0]) and (bits & SIDES[s2][0]):
            b |= SIDES[c][0]
    return b

def blob_mask(bits, phase=0.0, R=None):
    """47er Maske per Weichzeichner-Distanzfeld:
    3x3-Zellenfeld (Material=True) -> Gauss-Feld s; Material im Mittelcell wo
    s > Schwelle (wellig). Ecknachbarn ausserhalb -> s sinkt -> abgerundete
    Blob-Ecken; Materialnachbar -> s~1 -> randlos durchgehend (Naht perfekt)."""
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

def make_tile(bits, bg, mat, ink):
    m = blob_mask(bits, phase=bits * 0.7)
    t = bg.copy()
    t[m] = mat[m]
    ol = outline_mask(m)
    if ol.any():
        t[ol] = 0.72 * np.array(ink, dtype=np.float32) + 0.28 * t[ol]
    return np.clip(t, 0, 255).astype(np.uint8)

def iso_shear_np(arrq):
    imq = Image.fromarray(np.clip(arrq, 0, 255).astype(np.uint8), "RGB")
    TS = imq.width
    plane = Image.new("RGB", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(imq, (i * TS, j * TS))
    out = plane.transform((TS, TS // 2), Image.AFFINE, (1, 2, TS, -1, 2, TS), resample=Image.BICUBIC)
    return out.resize((64, 32), Image.LANCZOS)

def main():
    bg = tile64(seam_mirrored(load("grass")))
    mats = {"dirt": tile64(seam_mirrored(load("dirt"))),
            "water": water_ramp(tile64(seam_mirrored(load("water"))))}
    inks = {"dirt": INK, "water": FOAM}

    masks = sorted({canonical(b) for b in range(256)})
    print("Anzahl eindeutigek Masken:", len(masks))
    order = sorted(masks)

    for name, mat in mats.items():
        sheet = Image.new("RGBA", (6 * T, 8 * T), (250, 246, 232, 255))
        for i, bits in enumerate(order):
            arr = make_tile(bits, bg, mat, inks[name])
            sheet.paste(Image.fromarray(arr, "RGB"), ((i % 6) * T, (i // 6) * T))
        sheet.save(os.path.join(OUT, f"{name}_blob47_64.png"))
        # Iso-Version: Maske + Texturen scheren
        sheet_iso = Image.new("RGBA", (6 * 64, 8 * 32), (250, 246, 232, 255))
        for i, bits in enumerate(order):
            m = blob_mask(bits, phase=bits * 0.7, R=T * Q)
            mq = m.astype(np.float32) > 0.5
            bgq = np.asarray(Image.fromarray(bg.astype(np.uint8)).resize((T * Q, T * Q), Image.LANCZOS)).astype(np.float32)
            matq = np.asarray(Image.fromarray(mat.astype(np.uint8)).resize((T * Q, T * Q), Image.LANCZOS)).astype(np.float32)
            tq = bgq.copy()
            tq[mq] = matq[mq]
            ol = outline_mask(mq)
            tq[ol] = 0.72 * np.array(inks[name], dtype=np.float32) + 0.28 * tq[ol]
            iso = iso_shear_np(tq).convert("RGBA")
            diam = Image.new("L", (64, 32), 0)
            ImageDraw.Draw(diam).polygon([(0, 16), (32, 0), (64, 16), (32, 32)], fill=255)
            iso.putalpha(diam)
            sheet_iso.paste(iso, ((i % 6) * 64, (i // 6) * 32), iso)
        sheet_iso.save(os.path.join(ISO, f"{name}_blob47_iso.png"))

        # Vorschau beschriftet
        z = 2
        prev = Image.new("RGBA", (6 * T * z, 8 * (T + 10) * z), (250, 246, 232, 255))
        dr = ImageDraw.Draw(prev)
        try:
            font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 16)
        except Exception:
            font = ImageFont.load_default()
        for i, bits in enumerate(order):
            x = (i % 6) * T * z
            y = (i // 6) * (T + 10) * z
            img = Image.fromarray(make_tile(bits, bg, mat, inks[name]), "RGB").resize((T * z, T * z), Image.NEAREST)
            prev.paste(img, (x, y))
            dr.text((x + 4, y + T * z + 1), f"#{i:02d} = {bits}", fill=(30, 30, 30, 255), font=font)
        prev.save(os.path.join(OUT, f"{name}_blob47_vorschau.png"))
        print("OK", name)

    # --- Blatt in kanonischer Godot-3-Template-Reihenfolge (12x4, eine Zelle leer) ---
    TEMPLATE = [
        [16, 20, 84, 80, 213, 92, 116, 87, 28, 125, 124, 112],
        [17, 21, 85, 81, 29, 127, 253, 113, 31, 119, -1, 245],
        [1, 5, 69, 65, 23, 223, 247, 209, 95, 255, 221, 241],
        [0, 4, 68, 64, 117, 71, 197, 93, 7, 199, 215, 193],
    ]
    tc = [[-1 if b < 0 else canonical(b) for b in row] for row in TEMPLATE]
    tset = {b for row in tc for b in row if b >= 0}
    print("Template-Faelle eindeutig:", len(tset), "gleich Mine:", tset == set(order))
    for name, mat in mats.items():
        sheet = Image.new("RGBA", (12 * T, 4 * T), (250, 246, 232, 255))
        for r_i, row in enumerate(tc):
            for c_i, bits in enumerate(row):
                if bits < 0:
                    continue
                arr = make_tile(bits, bg, mat, inks[name])
                sheet.paste(Image.fromarray(arr, "RGB"), (c_i * T, r_i * T))
        sheet.save(os.path.join(OUT, f"{name}_blob47_template12x4.png"))

    # Mapping-Tabelle als Text (fuer README / GDScript)
    with open(os.path.join(OUT, "blob47_mapping.txt"), "w") as f:
        for i, bits in enumerate(order):
            diag = []
            for k in ("NW", "N", "NO", "W", "X", "O", "SW", "S", "SO"):
                if k == "X":
                    diag.append("X")
                elif k == "N":
                    diag.append("#" if bits & 1 else ".")
                elif k == "NO":
                    diag.append("#" if bits & 2 else ".")
                elif k == "O":
                    diag.append("#" if bits & 4 else ".")
                elif k == "SO":
                    diag.append("#" if bits & 8 else ".")
                elif k == "S":
                    diag.append("#" if bits & 16 else ".")
                elif k == "SW":
                    diag.append("#" if bits & 32 else ".")
                elif k == "W":
                    diag.append("#" if bits & 64 else ".")
                else:
                    diag.append("#" if bits & 128 else ".")
            f.write(f"{i:02d}\t{bits:3d}\t{diag[0]}{diag[1]}{diag[2]}\t{diag[3]}{diag[4]}{diag[5]}\t{diag[6]}{diag[7]}{diag[8]}\n")

    # --- Demo: geschwungener Weg + Teich, nur aus Blob-Kacheln "gemalt" ---
    W, H = 22, 16
    dirt = set(); water = set()
    for t in range(10 * W):
        x = int(t / W); y = int(4 + 7 * math.sin(x * 0.55) * 0.5 + 5)
        dirt.add((x, y))
        if x % 3 == 0:
            dirt.add((x, y + 1))
    dirt |= {(x, 12) for x in range(2, 18)}
    for cx, cy, r in [(17, 3, 3)]:
        for dx in range(-r, r + 1):
            for dy in range(-r - 1, r + 2):
                if (dx * dx) / 10 + (dy * dy) / 4 <= r:
                    water.add((cx + dx, cy + dy))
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
    canv = Image.new("RGB", (W * T, H * T))
    for y in range(H):
        for x in range(W):
            canv.paste(Image.fromarray(bg.astype(np.uint8), "RGB"), (x * T, y * T))
    for y in range(H):
        for x in range(W):
            if (x, y) in water:
                a = make_tile(bits_at(water, x, y), bg, mats["water"], FOAM)
                canv.paste(Image.fromarray(a, "RGB"), (x * T, y * T))
    for y in range(H):
        for x in range(W):
            if (x, y) in dirt:
                a = make_tile(bits_at(dirt, x, y), bg, mats["dirt"], INK)
                canv.paste(Image.fromarray(a, "RGB"), (x * T, y * T))
    canv.save(os.path.join(OUT, "blob47_demo_wege.png"))

    # Iso-Demo derselben Karte
    canvas = Image.new("RGBA", ((W + H) * 32 + 64, (W + H) * 16 + 100), (250, 246, 232, 255))
    grass_d = iso_shear_np(bg)
    def dia(im):
        im = im.convert("RGBA")
        a = Image.new("L", (64, 32), 0)
        ImageDraw.Draw(a).polygon([(0, 16), (32, 0), (64, 16), (32, 32)], fill=255)
        im.putalpha(a)
        return im
    for y in range(H):
        for x in range(W):
            if (x, y) in water:
                bits = bits_at(water, x, y)
            elif (x, y) in dirt:
                bits = bits_at(dirt, x, y)
            else:
                bits = None
            if bits is None:
                t = dia(grass_d)
            else:
                m = blob_mask(bits, phase=bits * 0.7, R=T * Q)
                mq = m > 0.5
                matq = np.asarray(Image.fromarray(mats["water" if (x, y) in water else "dirt"].astype(np.uint8)).resize((T * Q, T * Q), Image.LANCZOS)).astype(np.float32)
                bgq = np.asarray(Image.fromarray(bg.astype(np.uint8)).resize((T * Q, T * Q), Image.LANCZOS)).astype(np.float32)
                tq = bgq.copy(); tq[mq] = matq[mq]
                ol = outline_mask(mq)
                tq[ol] = 0.72 * np.array(FOAM if (x, y) in water else INK, dtype=np.float32) + 0.28 * tq[ol]
                t = dia(iso_shear_np(tq))
            px = (W - 1 - x + y) * 32 + 32
            py = (x + y) * 16 + 40
            canvas.paste(t, (px, py), t)
    canvas.convert("RGB").save(os.path.join(ISO, "blob47_demo_wege_iso.png"))
    print("DEMO_OK")
    with open("/tmp/opencode/blob47_order.txt", "w") as f:
        f.write(",".join(str(b) for b in order))

main()
