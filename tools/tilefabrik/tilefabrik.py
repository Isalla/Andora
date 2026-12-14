#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Tilefabrik — Spec-getriebene Erzeugung von Iso-Kacheln und Sprite-Assets.

Feste Vorgaben stehen in einer TOML-Spec (specs/andora.toml), NICHT im Code:
  [server] [vorgaben] [boden.x] [flora.x] [gebaeude.x] [gegenstand.x] [icon.x]

Ablauf (Doku: docs/Tilefabrik.md):
  --queue   Spec -> ComfyUI(Flux)-Jobs -> Rohbilder nach OUT/roh/
  --build   OUT/roh/ -> deterministischer Iso-Bau (seam_mirrored + Scherung:
            Fugenlosigkeit per Konstruktion), Freisteller, Atlas, Vorschauen,
            Seam-Check
  --all     beides (Standard)

Benutzung:
  tilefabrik.py --spec specs/andora.toml --out DIR [--only boden.sand,...]
                [--dry-run] [--queue|--build|--all]
"""
import argparse, hashlib, json, math, os, sys, time, tomllib
import urllib.parse, urllib.request
from collections import deque, OrderedDict

import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

TW, TH = 64, 32          # Iso-Raster 2:1 (endgueltig, tileset/STATUS.md 0.2)
Q = 4                    # Supersample-Faktor der Texturebene
TS, IWE, IHE = 64 * Q, TW * Q, TH * Q
INK = (74, 54, 38)
FOAM = (240, 247, 242)
ROCKLINE = (58, 46, 36)
PARCH = (250, 246, 232)
KLASSEN = ("boden", "flora", "gebaeude", "gegenstand", "icon")
TEXTUR_PREFIX = "seamless tileable repeating texture, straight top-down view, "
TEXTUR_END = ", filling entire frame, even soft daylight, no border, no objects, no text"
SPRITE_END_EXTRA = ""


# ── Spec ─────────────────────────────────────────────────────────────────────
def load_spec(path):
    with open(path, "rb") as f:
        raw = tomllib.load(f)
    server = raw.get("server", {})
    vorgaben = raw.get("vorgaben", {})
    jobs = OrderedDict()
    for klasse in KLASSEN:
        for name, e in (raw.get(klasse) or {}).items():
            key = f"{klasse}.{name}"
            prompt = (e.get("prompt") or "").strip()
            if not prompt:
                raise SystemExit(f"Spec: {key} hat keinen prompt")
            if klasse == "boden":
                ansicht = e.get("ansicht")
                prefix = ("seamless tileable repeating texture, " + ansicht + ", "
                          if ansicht else TEXTUR_PREFIX)
                full = prefix + prompt + ", " + vorgaben.get("stil_boden", "") + TEXTUR_END
                size = 1024
            elif klasse == "icon":
                full = prompt + ", " + vorgaben.get("stil_icon", "")
                size = 768
            else:
                full = prompt + ", " + vorgaben.get("stil_sprite", "") + SPRITE_END_EXTRA
                size = 1024
            seed = e.get("seed")
            if seed is None:  # spec-stabil aus dem Abschnittnamen ableiten
                seed = int(hashlib.sha256(key.encode()).hexdigest()[:8], 16) % 2**31
            jobs[key] = {
                "klasse": klasse, "name": name,
                "prompt": " ".join(full.split()),
                "w": round_dim(e.get("breite", size)), "h": round_dim(e.get("hoehe", size)),
                "seed": int(seed),
                "feld": e.get("feld", [1, 1]),
                "uebergaenge": e.get("uebergaenge", []),
            }
    return server, jobs


def round_dim(v):
    """Flux braucht Dimensionen, die durch 16 teilbar sind."""
    return max(64, int(round(v / 16.0)) * 16)


# ── ComfyUI (Flux-GGUF auf .70, Doku Tilefabrik.md §3) ──────────────────────
def wf_flux(server, job, out_name):
    g = lambda k, d: server.get(k, d)
    return {
        "1": {"class_type": "UnetLoaderGGUF",
              "inputs": {"unet_name": g("gguf", "flux1-schnell-Q6_K.gguf")}},
        "2": {"class_type": "DualCLIPLoader",
              "inputs": {"clip_name1": g("clip1", "clip_l.safetensors"),
                         "clip_name2": g("clip2", "t5xxl_fp8_e4m3fn.safetensors"),
                         "type": "flux"}},
        "3": {"class_type": "VAELoader", "inputs": {"vae_name": g("vae", "ae.safetensors")}},
        "4": {"class_type": "CLIPTextEncode", "inputs": {"text": job["prompt"], "clip": ["2", 0]}},
        "5": {"class_type": "FluxGuidance",
              "inputs": {"conditioning": ["4", 0], "guidance": float(g("guidance", 3.5))}},
        "6": {"class_type": "EmptyLatentImage",
              "inputs": {"width": job["w"], "height": job["h"], "batch_size": 1}},
        "7": {"class_type": "KSampler",
              "inputs": {"seed": job["seed"], "steps": int(g("steps", 4)), "cfg": 1.0,
                         "sampler_name": "euler", "scheduler": "simple", "denoise": 1.0,
                         "model": ["1", 0], "positive": ["5", 0],
                         "negative": ["4", 0], "latent_image": ["6", 0]}},
        "8": {"class_type": "VAEDecode", "inputs": {"samples": ["7", 0], "vae": ["3", 0]}},
        "9": {"class_type": "SaveImage",
              "inputs": {"images": ["8", 0], "filename_prefix": "tilefabrik/" + out_name}},
    }


def comfy_post(base, wf):
    data = json.dumps({"prompt": wf}).encode()
    req = urllib.request.Request(base + "/prompt", data=data,
                                 headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)["prompt_id"]


def comfy_history(base, pid):
    with urllib.request.urlopen(base + "/history/" + pid, timeout=30) as r:
        return json.load(r).get(pid)


def comfy_download(base, im, dest):
    q = urllib.parse.urlencode({"filename": im["filename"],
                                "subfolder": im.get("subfolder", ""), "type": "output"})
    with urllib.request.urlopen(base + "/view?" + q, timeout=120) as r:
        with open(dest, "wb") as f:
            f.write(r.read())


def do_queue(server, jobs, rohdir, timeout=2400):
    os.makedirs(rohdir, exist_ok=True)
    base = server.get("comfy", "http://192.168.1.70:8188").rstrip("/")
    pend = OrderedDict()
    for key, j in jobs.items():
        dest = os.path.join(rohdir, key.replace(".", "_") + ".png")
        wf = wf_flux(server, j, key.replace(".", "_"))
        pid = comfy_post(base, wf)
        pend[pid] = (key, dest)
        print(f"queued {key} (seed {j['seed']}, {j['w']}x{j['h']}) -> {pid}", flush=True)
    deadline = time.time() + timeout
    fehler = []
    while pend and time.time() < deadline:
        time.sleep(4)
        for pid, (key, dest) in list(pend.items()):
            h = comfy_history(base, pid)
            if not h:
                continue
            st = (h.get("status") or {})
            if st.get("status_str") == "error":
                print(f"FEHLER {key}", flush=True)
                fehler.append(key); del pend[pid]; continue
            imgs = [im for nd in h.get("outputs", {}).values()
                    for im in nd.get("images", []) if im.get("type") == "output"]
            if imgs:
                comfy_download(base, imgs[0], dest)
                print(f"OK  {key} -> {dest}", flush=True)
                del pend[pid]
            elif st.get("completed"):
                print(f"KEIN BILD {key}", flush=True)
                fehler.append(key); del pend[pid]
    if pend:
        fehler += [k for k, _ in pend.values()]
        print("TIMEOUT", fehler, flush=True)
    return not fehler


# ── deterministischer Kachel-Bau (portiert aus tileset/src/build_iso_tileset) ─
def seam_mirrored(im):
    """Harte Periodizitaet: linke/obere Haelfte = gespiegelte rechte/untere."""
    a = np.asarray(im.convert("RGB")).astype(np.float32)
    h, w = a.shape[:2]
    b = a.copy()
    b[:, : w // 2] = a[:, w // 2 :][:, ::-1, :]
    b[: h // 2] = a[h // 2 :][::-1]
    return Image.fromarray(np.clip(np.round(b), 0, 255).astype(np.uint8), "RGB")


def tex_tile(im):
    # Runterskalieren NUR aus dem 3x3-Periodizitaetsfeld: PIL-Raender werden
    # sonst Rand-repliziert statt wrapend und verrutschen die Spiegelnaht.
    m = seam_mirrored(im)
    if m.width != m.height:
        m = m.resize((m.width, m.width), Image.LANCZOS)
    w = m.width
    plane = Image.new("RGB", (w * 3, w * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(m, (i * w, j * w))
    im = plane.resize((TS * 3, TS * 3), Image.LANCZOS).crop((TS, TS, TS * 2, TS * 2))
    plane2 = Image.new("RGB", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane2.paste(im, (i * TS, j * TS))
    blur = np.asarray(plane2.filter(ImageFilter.GaussianBlur(TS // 8)))[TS:2 * TS, TS:2 * TS]
    a = np.asarray(im).astype(np.float32)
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


def shear_q(imq):
    """TS-Quadratfeld -> Q-skalierter Iso-Streifen 256x128 (RGB, noch ohne Maske)."""
    plane = Image.new("RGB", (TS * 3, TS * 3))
    for i in range(3):
        for j in range(3):
            plane.paste(imq, (i * TS, j * TS))
    return plane.transform((IWE, IHE), Image.AFFINE, (1, 2, TS, -1, 2, TS), resample=Image.BICUBIC)


DIAMOND_Q = Image.new("L", (IWE, IHE), 0)
_dq = ImageDraw.Draw(DIAMOND_Q)
_dq.polygon([(0, IHE // 2), (IWE // 2, 0), (IWE, IHE // 2), (IWE // 2, IHE)], fill=255)


def finish_q(qimg):
    """Q-Streifen -> fertige 64x32-Raute (RAUTE erst JETZT, dann weich runter)."""
    out = qimg.convert("RGBA").copy()
    out.putalpha(DIAMOND_Q)
    return out.resize((TW, TH), Image.LANCZOS)


def smooth(e):
    e = np.clip(e, 0.0, 1.0)
    return e * e * (3 - 2 * e)


def seed_von(text):
    return int(hashlib.sha256(text.encode()).hexdigest()[:8], 16)


def edge_d(edge, xn, yn):
    """Vorzeichen-Abstand zur Iso-Kante + Tangenten-Koordinate (normiert 0..1).
    min_u = Nachbar oben-links (Kante N->W), max_u = unten-rechts (E->S),
    min_v = oben-rechts (N->E), max_v = unten-links (W->S)."""
    if edge == "min_u":
        return xn + yn - 0.5, xn - yn
    if edge == "max_u":
        return 1.5 - (xn + yn), xn - yn
    if edge == "min_v":
        return yn - xn + 0.5, xn + yn
    return 0.5 - (yn - xn), xn + yn


def make_edge(A_q, B_q, edge, seed, band=0.34, ink=None):
    """Uebergangs-Kachel: Material B liegt weich an der Iso-Kante (Sieblinie),
    duenner weicher Rand + wellige Tintenlinie — kein Streifen mehr."""
    a = np.asarray(A_q).astype(np.float32)
    b = np.asarray(B_q).astype(np.float32)
    h, w = a.shape[:2]
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    xn, yn = xx / w, yy / h
    d, t = edge_d(edge, xn, yn)
    p1, p2 = np.random.default_rng(seed).uniform(0, 6.283, 2)
    d = d + 0.050 * np.sin(2 * np.pi * 1.3 * t + p1) + 0.026 * np.sin(2 * np.pi * 2.9 * t + p2)
    m = smooth((band - d) / 0.34 + 0.5)[..., None]
    c = a * (1 - m) + b * m
    if ink:
        line = np.exp(-(d / 0.011) ** 2)[..., None]
        c = c * (1 - 0.8 * line) + 0.8 * line * np.array(ink, dtype=np.float32)
    return finish_q(Image.fromarray(np.clip(c, 0, 255).astype(np.uint8), "RGB"))


def make_corner(A_q, B_q, corner, seed, ink=None):
    """Eck-Uebergang: B als weiche Bucht um die betroffene Rautenspitze."""
    cx, cy = {"nw": (0.5, 0.0), "ne": (1.0, 0.5), "sw": (0.0, 0.5), "se": (0.5, 1.0)}[corner]
    a = np.asarray(A_q).astype(np.float32)
    b = np.asarray(B_q).astype(np.float32)
    h, w = a.shape[:2]
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    xn, yn = xx / w, yy / h
    ang = np.arctan2(yn - cy, xn - cx)
    r = np.hypot(xn - cx, (yn - cy) / 0.62)
    p1 = np.random.default_rng(seed).uniform(0, 6.283)
    r0 = 0.55 + 0.09 * np.sin(3 * ang + p1) + 0.045 * np.sin(7 * ang - p1)
    m = smooth((r0 - r) / 0.22 + 0.5)[..., None]
    c = a * (1 - m) + b * m
    if ink:
        line = np.exp(-((r - r0) / 0.010) ** 2)[..., None]
        c = c * (1 - 0.8 * line) + 0.8 * line * np.array(ink, dtype=np.float32)
    return finish_q(Image.fromarray(np.clip(c, 0, 255).astype(np.uint8), "RGB"))


def outline_mask(mask):
    m = mask.astype(np.uint8)
    ol = np.zeros(mask.shape, dtype=bool)
    ol[:-1] |= (m[:-1] ^ m[1:]).astype(bool);  ol[1:] |= (m[:-1] ^ m[1:]).astype(bool)
    ol[:, :-1] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    ol[:, 1:] |= (m[:, :-1] ^ m[:, 1:]).astype(bool)
    return ol


def ink_fuer(name):
    return FOAM if name == "wasser" else INK


def build_boden(rohdir, boden_jobs, outdir):
    """Alle Boden-Materialien -> Raeute; uebergaenge -> Rand/Eck; Klippe aus fels."""
    qt = {}
    for key, j in boden_jobs.items():
        p = os.path.join(rohdir, key.replace(".", "_") + ".png")
        if not os.path.exists(p):
            print(f"WARN  fehlende Basis-Textur: {p} ({key} uebersprungen)", flush=True)
            continue
        im = Image.open(p)
        t = tex_tile(im)
        if j["name"] == "wasser":
            t = water_ramp(t)
        if j["name"] == "fels":
            t = t.point(lambda p_: min(255, int(p_ * 1.30 + 14)))
        qt[j["name"]] = t
    qf = {m: shear_q(t) for m, t in qt.items()}
    tiles = {m: finish_q(qf[m]) for m in qt}
    # Uebergange: Spec uebergaenge je Material (beide Richtungen)
    pairs = set()
    for key, j in boden_jobs.items():
        for p in j["uebergaenge"]:
            if p in qt and j["name"] in qt:
                pairs.add((j["name"], p))
    for a, b in pairs:
        ink = ink_fuer(b)
        for d in ("min_u", "max_u", "min_v", "max_v"):
            nm = f"kante_{b}_auf_{a}_{d}"
            tiles[nm] = make_edge(qf[a], qf[b], d, seed_von(nm), ink=ink)
        for c in ("nw", "ne", "sw", "se"):
            nm = f"ecke_{b}_auf_{a}_{c}"
            tiles[nm] = make_corner(qf[a], qf[b], c, seed_von(nm), ink=ink)
    # Klippen (nur mit fels)
    if "fels" in qt and "gras" in tiles:
        rock_hi = np.asarray(qt["fels"]).astype(np.float32)

        def cliff_tile(drops):
            H = 64
            a = np.zeros((H, 64, 4), dtype=np.uint8)
            a[:32] = np.asarray(tiles["gras"])
            xx, yy = np.meshgrid(np.arange(64), np.arange(H))
            fm = np.zeros((H, 64), dtype=bool)
            if "sw" in drops:
                fm |= (yy >= 16 + xx * 0.5) & (yy < 16 + xx * 0.5 + 32) & (xx <= 33)
            if "se" in drops:
                fm |= (yy >= 16 + (63 - xx) * 0.5) & (yy < 16 + (63 - xx) * 0.5 + 32) & (xx >= 30)
            rock = rock_hi[(yy * 2) % TS, (xx * 2) % TS] * 0.9
            a[fm, :3] = np.clip(rock[fm], 0, 255).astype(np.uint8); a[fm, 3] = 255
            ol = outline_mask(fm)
            a[ol, :3] = (0.75 * np.array(ROCKLINE) + 0.25 * a[ol, :3]).astype(np.uint8)
            fade = np.clip((yy - 58) / 6.0, 0, 1)
            a[..., 3] = (a[..., 3] * (1 - fade)).astype(np.uint8)
            return Image.fromarray(a, "RGBA")

        tiles["klippe_w"] = cliff_tile({"sw"})
        tiles["klippe_s"] = cliff_tile({"sw", "se"})
        tiles["klippe_e"] = cliff_tile({"se"})
        fa = np.zeros((64, 64, 4), dtype=np.uint8)
        xx2, yy2 = np.meshgrid(np.arange(64), np.arange(64))
        top = np.where(xx2 <= 32, 16 + xx2 * 0.5, 16 + (63 - xx2) * 0.5)
        m = (yy2 >= top) & (yy2 < top + 64)
        rock = rock_hi[(yy2 * 2) % TS, (xx2 * 2) % TS] * 0.88
        fa[m, :3] = np.clip(rock[m], 0, 255).astype(np.uint8); fa[m, 3] = 255
        fade = np.clip((yy2 - 58) / 6.0, 0, 1)
        fa[..., 3] = (fa[..., 3] * (1 - fade)).astype(np.uint8)
        tiles["klippe_front"] = Image.fromarray(fa, "RGBA")
    # Seam-Check: Wrap-Differenz ins Verhaeltnis zum ortsueblichen
    # Nachbar-Kontrast setzen — bei Strukturtexturen ist 1px Sprung normal,
    # eine echte Naht waere ein Vielfaches davon.
    for m_, t in qt.items():
        a = np.asarray(t).astype(np.float32)
        lr = np.abs(a[:, 0] - a[:, -1]).mean()
        tb = np.abs(a[0] - a[-1]).mean()
        lr_typ = np.abs(a[:, 1:] - a[:, :-1]).mean()
        tb_typ = np.abs(a[1:] - a[:-1]).mean()
        rl, rt = lr / max(lr_typ, 1), tb / max(tb_typ, 1)
        flag = "" if max(rl, rt) < 3 else "  ACHTUNG Naht!"
        print(f"seam {m_}: lr-ratio={rl:.1f} tb-ratio={rt:.1f}{flag}", flush=True)
    return tiles


# ── Freisteller (Weiss -> Alpha, Randflut) ───────────────────────────────────
def freisteller(im, tol=36):
    rgb = np.asarray(im.convert("RGB")).astype(np.int16)
    h, w = rgb.shape[:2]
    hell = rgb.min(axis=2) >= (255 - tol)
    bg = np.zeros((h, w), dtype=bool)
    dq = deque()
    for x in range(w):
        for y in (0, h - 1):
            if hell[y, x] and not bg[y, x]:
                bg[y, x] = True; dq.append((y, x))
    for y in range(h):
        for x in (0, w - 1):
            if hell[y, x] and not bg[y, x]:
                bg[y, x] = True; dq.append((y, x))
    while dq:
        y, x = dq.popleft()
        for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            ny, nx = y + dy, x + dx
            if 0 <= ny < h and 0 <= nx < w and hell[ny, nx] and not bg[ny, nx]:
                bg[ny, nx] = True; dq.append((ny, nx))
    alpha = np.where(bg, 0, 255).astype(np.uint8)
    a = np.dstack([np.asarray(im.convert("RGB")), alpha]).astype(np.uint8)
    out = Image.fromarray(a, "RGBA")
    # De-fringe: 1 px Alpha-Erodieren + Weichzeichnen
    m = out.split()[3].filter(ImageFilter.MinFilter(3)).filter(ImageFilter.GaussianBlur(0.6))
    out.putalpha(m)
    bb = m.getbbox()
    return out.crop(bb) if bb else out


def build_sprites(rohdir, outdir, jobs, ordner, endkante):
    os.makedirs(os.path.join(outdir, ordner), exist_ok=True)
    fertig = OrderedDict()
    for key, j in jobs.items():
        p = os.path.join(rohdir, key.replace(".", "_") + ".png")
        if not os.path.exists(p):
            print(f"WARN  fehlendes Rohbild: {p}", flush=True)
            continue
        sp = freisteller(Image.open(p))
        if endkante:
            f = min(endkante / max(sp.size), 4.0)
            sp = sp.resize((max(1, round(sp.width * f)), max(1, round(sp.height * f))),
                           Image.LANCZOS)
        dest = os.path.join(outdir, ordner, j["name"] + ".png")
        sp.save(dest)
        fertig[key] = sp
        print(f"OK  {ordner}/{j['name']}.png {sp.size}", flush=True)
    return fertig


# ── Pruefbilder ──────────────────────────────────────────────────────────────
def font(groesse=17):
    try:
        return ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", groesse)
    except Exception:
        return ImageFont.load_default()


def vorschau_kacheln(tiles, path):
    namen = sorted(tiles)
    spalten = 5
    z, lab = 4, 28
    reihen = math.ceil(len(namen) / spalten)
    hh = max(tiles[n].height for n in namen)
    bw, bh = TW * z + 8, max(hh, TH) * z + lab + 10
    sheet = Image.new("RGBA", (spalten * bw, reihen * bh), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)
    f = font(15)
    for i, n in enumerate(namen):
        t = tiles[n].resize((tiles[n].width * z, tiles[n].height * z), Image.NEAREST)
        cx, cy = (i % spalten) * bw, (i // spalten) * bh
        sheet.alpha_composite(t, (cx + (bw - t.width) // 2, cy + 6))
        dr.text((cx + 6, cy + bh - lab), n, fill=(20, 20, 20, 235), font=f)
    sheet.convert("RGB").save(path)
    print(f"OK  {path} ({len(namen)} Kacheln)", flush=True)


def spritehoehe(j):
    fx, fy = j["feld"]
    klasse = j["klasse"]
    if klasse == "flora":
        return int(90 + 55 * max(fx, fy))
    if klasse == "gebaeude":
        return int(70 * (fx + fy))
    return int(36 * (fx + fy))  # gegenstand


def vorschau_sprites(sprites, jobs, path):
    if not sprites:
        return
    z = 1
    cell = 340
    spalten = 4
    reihen = math.ceil(len(sprites) / spalten)
    sheet = Image.new("RGBA", (spalten * cell, reihen * (cell + 26)), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)
    f = font(15)
    for i, (key, sp) in enumerate(sprites.items()):
        sc = min((cell - 40) / sp.width, 220 / sp.height)
        t = sp.resize((max(1, round(sp.width * sc)), max(1, round(sp.height * sc))), Image.LANCZOS)
        cx, cy = (i % spalten) * cell, (i // spalten) * (cell + 26)
        dr.rectangle([cx + 8, cy + 8, cx + cell - 8, cy + cell - 8 + 18],
                     outline=(150, 130, 100, 160), width=2)
        px, py = cx + (cell - t.width) // 2, cy + cell - 26 - t.height
        sheet.alpha_composite(t, (px, py))
        dr.text((cx + 14, cy + cell - 4), key + f"  feld {tuple(jobs[key]['feld'])}",
                fill=(20, 20, 20, 235), font=f)
    sheet.convert("RGB").save(path)
    print(f"OK  {path} ({len(sprites)} Sprites)", flush=True)


def vorschau_karte(tiles, sprites, jobs, path):
    """Demo-Karte: Beweis, dass die Kacheln fugenlos eine Welt bauen + Einbauten."""
    X0, X1, Y0, Y1 = -12, 12, -10, 10
    SP = (X1 - X0 + Y1 - Y0)
    CW, CH = SP * 32 + TW, SP * 16 + TH + 240
    canvas = Image.new("RGBA", (CW, CH), (0, 0, 0, 0))

    def pos(sx, sy):
        return ((sx - X0) * 32 - (sy - Y0) * 32 + (Y1 - Y0) * 32, (sx + sy - X0 - Y0) * 16 + 200)

    feld = {}
    for y in range(Y0, Y1 + 1):
        for x in range(X0, X1 + 1):
            feld[(x, y)] = "gras"
    def setm(xs, ys, m):
        for y in ys:
            for x in xs:
                if (x, y) in feld:
                    feld[(x, y)] = m
    setm(range(-4, 5), range(-3, 4), "erde")                      # Dorfplatz
    setm(range(4, 12), range(0, 2), "erde")                       # Weg
    setm(range(-11, -8), range(-2, 7), "erde")                    # Weg west
    setm(range(-6, -1), range(5, 8), "wasser")                    # Teich
    for x in range(-7, 1):                                        # Sandstrand am Teich
        for y in (4, 8):
            if feld.get((x, y)) == "gras":
                feld[(x, y)] = "sand"
    kante = {"min_v": (0, -1), "max_v": (0, 1), "min_u": (-1, 0), "max_u": (1, 0)}
    ecke = {"nw": (-1, -1), "ne": (1, -1), "sw": (-1, 1), "se": (1, 1)}

    def tile_fuer(x, y):
        m = feld[(x, y)]
        seiten = []
        for d, (dx, dy) in kante.items():
            if feld.get((x + dx, y + dy), m) != m:
                seiten.append((d, feld.get((x + dx, y + dy))))
        if not seiten:
            return tiles.get(m)
        # Ecke wenn zwei anliegende Seiten dasselbe Nachbar-Material
        for c, (dx, dy) in ecke.items():
            nm = feld.get((x + dx, y + dy))
            if nm and nm != m:
                t = tiles.get(f"ecke_{nm}_auf_{m}_{c}")
                if t:
                    return t
        d, nm = seiten[0]
        return tiles.get(f"kante_{nm}_auf_{m}_{d}") or tiles.get(m)

    for sy in range(Y0, Y1 + 1):
        for sx in range(X0, X1 + 1):
            t = tile_fuer(sx, sy)
            if t is None:
                continue
            px, py = pos(sx, sy)
            canvas.alpha_composite(t, (int(px), int(py)))
    # Einbauten (Painter: sortiert nach sx+sy), Anker unten-Mitte auf Kachelmittelpunkt
    einbauten = []
    for key, sp in sprites.items():
        j = jobs[key]
        if j["klasse"] not in ("flora", "gebaeude", "gegenstand"):
            continue
        einbauten.append((key, sp, j))
    plaetze = [(-10, -8), (-9, 4), (8, -8), (9, 6), (-3, -7), (2, -9), (-8, -2),
               (6, 3), (-2, 5), (10, -3), (-10, 8), (3, 7), (0, -1), (-2, 1),
               (7, 0), (-9, -6)]
    i = 0
    placed = []
    for key, sp, j in einbauten:
        if i >= len(plaetze):
            break
        sx, sy = plaetze[i]; i += 1
        h = spritehoehe(j)
        sc = h / sp.height
        t = sp.resize((max(1, round(sp.width * sc)), h), Image.LANCZOS)
        px, py = pos(sx, sy)
        # Kein Kuenzler-Schatten und kein Luft-Puffer: Sprite-Bodenkante sitzt
        # direkt auf der Kachel (Schatten ist Sache des Clients, s. Doku §5.2).
        placed.append((sx + sy, int(px) + 32 - t.width // 2, int(py) + TH - t.height + 4, t))
    for _, px, py, cell in sorted(placed):
        canvas.alpha_composite(cell, (px, py))
    bg = Image.new("RGBA", canvas.size, (*PARCH, 255))
    bg.alpha_composite(canvas)
    bg.convert("RGB").save(path)
    print(f"OK  {path} ({canvas.size})", flush=True)


def vorschau_icons(icons, path):
    if not icons:
        return
    n = len(icons)
    cell = 300
    sheet = Image.new("RGBA", (cell * min(n, 4), cell * math.ceil(n / 4)), (255, 255, 255, 0))
    bg = Image.new("RGBA", sheet.size, (*PARCH, 255))
    for i, (key, sp) in enumerate(icons.items()):
        bg.alpha_composite(sp, ((i % 4) * cell + (cell - sp.width) // 2,
                                (i // 4) * cell + (cell - sp.height) // 2))
    bg.convert("RGB").save(path)
    print(f"OK  {path}", flush=True)


# ── Haupteingang ─────────────────────────────────────────────────────────────
def main():
    ap = argparse.ArgumentParser(description="Tilefabrik — Spec -> Comfy -> Kacheln/Sprites")
    ap.add_argument("--spec", required=True)
    ap.add_argument("--out", required=True, help="Arbeitsverzeichnis (roh/, sprites/, …)")
    ap.add_argument("--only", default="", help="Komma-liste: boden.sand,flora.eiche")
    ap.add_argument("--dry-run", action="store_true", help="nur Jobs anzeigen")
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--queue", action="store_true")
    g.add_argument("--build", action="store_true")
    g.add_argument("--all", action="store_true")
    a = ap.parse_args()
    modus = ("queue" if a.queue else "build" if a.build else "all")

    server, jobs = load_spec(a.spec)
    if a.only:
        want = {s.strip() for s in a.only.split(",") if s.strip()}
        fehlende = want - set(jobs)
        if fehlende:
            raise SystemExit(f"--only: unbekannte Eintraege {sorted(fehlende)}; "
                             f"Spec hat {list(jobs)}")
        jobs = OrderedDict((k, v) for k, v in jobs.items() if k in want)

    if a.dry_run:
        for k, j in jobs.items():
            print(f"{k}: {j['w']}x{j['h']} seed={j['seed']} feld={j['feld']}")
            print(f"   {j['prompt'][:160]}")
        print(f"— {len(jobs)} Jobs an {server.get('comfy')}")
        return

    rohdir = os.path.join(a.out, "roh")
    ok = True
    do_q = a.queue or a.all
    do_b = a.build or a.all
    if do_q:
        ok = do_queue(server, jobs, rohdir)
    if not do_b:
        sys.exit(0 if ok else 2)

    boden_jobs = OrderedDict((k, j) for k, j in jobs.items() if j["klasse"] == "boden")
    tiles = build_boden(rohdir, boden_jobs, a.out) if boden_jobs else {}
    if tiles:
        atlas = Image.new("RGBA", (len(tiles) * (TW + 2), 72), (0, 0, 0, 0))
        for i, (n, t) in enumerate(sorted(tiles.items())):
            atlas.alpha_composite(t, (i * (TW + 2), 8 if t.height == 32 else 4))
        atlas.save(os.path.join(a.out, "iso_atlas.png"))
        vorschau_kacheln(tiles, os.path.join(a.out, "vorschau_kacheln.png"))
    sprites = build_sprites(rohdir, a.out,
                            OrderedDict((k, j) for k, j in jobs.items()
                                        if j["klasse"] in ("flora", "gebaeude", "gegenstand")),
                            "sprites", None)
    icons = build_sprites(rohdir, a.out,
                          OrderedDict((k, j) for k, j in jobs.items() if j["klasse"] == "icon"),
                          "icons", 256)
    if sprites:
        vorschau_sprites(sprites, jobs, os.path.join(a.out, "vorschau_sprites.png"))
        if tiles:
            vorschau_karte(tiles, sprites, jobs, os.path.join(a.out, "vorschau_karte.png"))
    if icons:
        vorschau_icons(icons, os.path.join(a.out, "vorschau_icons.png"))
    print("TILEFABRIK_FERTIG", flush=True)
    sys.exit(0 if ok else 2)


if __name__ == "__main__":
    main()
