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
import argparse, hashlib, json, math, os, re, shutil, sys, time, tomllib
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

# Ufer-Rangordnung der Blendung und des Client-Autoshapes (§7 Schritt F/I):
# je niedriger der Rang, desto "flacher" das Material — Uebergangskacheln
# heissen kante_<flach>_auf_<steil>_<richtung>. Seit Iteration 14 steht die
# Tabelle auch in der Handreichung (`rang`), damit Client und Werkzeug
# dieselbe Regel benutzen (kein Auseinanderdriften zweier Kopien).
RANG = {"wasser": 0, "sand": 1, "erde": 2, "dielen": 2, "fels": 3,
        "platten": 3, "gras": 4, "hoehle": 2}

# Terrain-Atlas Block 1 — Auslieferung 16.12. an den Testclient
# (testclient/art/tileset/iso/2026-12-16_terrain/iso_atlas.png, 62 Kacheln
# in einer Zeile: je 64 px + 2 px Steg, Zeilenhoehe 72). Name -> Rasterhoehe,
# in Atlas-Reihenfolge (alphabetisch sortiert, so speichert build_atlas).
# Eingefrorener Ist-Zustand der Auslieferung: Namensbestand des Stands
# 6990744 ohne dielen/platten — deren Roh-Texturen gab es am 16.12. noch
# nicht, build_boden uebersprang sie. Nachweis der Reihenfolge: Deckung mit
# den beschrifteten Zellen des mitausgelieferten vorschau_kacheln.png
# (Doku §7 Schritt I). Eine neue Atlas-Auslieferung ersetzt diesen Block
# (Uebergabe-Protokoll, Abnahme Punkt P).
TERRAIN_ATLAS_B1 = [
    ("ecke_erde_auf_gras_ne", 32),
    ("ecke_erde_auf_gras_nw", 32),
    ("ecke_erde_auf_gras_se", 32),
    ("ecke_erde_auf_gras_sw", 32),
    ("ecke_erde_auf_sand_ne", 32),
    ("ecke_erde_auf_sand_nw", 32),
    ("ecke_erde_auf_sand_se", 32),
    ("ecke_erde_auf_sand_sw", 32),
    ("ecke_sand_auf_gras_ne", 32),
    ("ecke_sand_auf_gras_nw", 32),
    ("ecke_sand_auf_gras_se", 32),
    ("ecke_sand_auf_gras_sw", 32),
    ("ecke_wasser_auf_erde_ne", 32),
    ("ecke_wasser_auf_erde_nw", 32),
    ("ecke_wasser_auf_erde_se", 32),
    ("ecke_wasser_auf_erde_sw", 32),
    ("ecke_wasser_auf_gras_ne", 32),
    ("ecke_wasser_auf_gras_nw", 32),
    ("ecke_wasser_auf_gras_se", 32),
    ("ecke_wasser_auf_gras_sw", 32),
    ("ecke_wasser_auf_sand_ne", 32),
    ("ecke_wasser_auf_sand_nw", 32),
    ("ecke_wasser_auf_sand_se", 32),
    ("ecke_wasser_auf_sand_sw", 32),
    ("erde", 32),
    ("fels", 32),
    ("gras", 32),
    ("kante_erde_auf_gras_max_u", 32),
    ("kante_erde_auf_gras_max_v", 32),
    ("kante_erde_auf_gras_min_u", 32),
    ("kante_erde_auf_gras_min_v", 32),
    ("kante_erde_auf_sand_max_u", 32),
    ("kante_erde_auf_sand_max_v", 32),
    ("kante_erde_auf_sand_min_u", 32),
    ("kante_erde_auf_sand_min_v", 32),
    ("kante_sand_auf_gras_max_u", 32),
    ("kante_sand_auf_gras_max_v", 32),
    ("kante_sand_auf_gras_min_u", 32),
    ("kante_sand_auf_gras_min_v", 32),
    ("kante_wasser_auf_erde_max_u", 32),
    ("kante_wasser_auf_erde_max_v", 32),
    ("kante_wasser_auf_erde_min_u", 32),
    ("kante_wasser_auf_erde_min_v", 32),
    ("kante_wasser_auf_gras_max_u", 32),
    ("kante_wasser_auf_gras_max_v", 32),
    ("kante_wasser_auf_gras_min_u", 32),
    ("kante_wasser_auf_gras_min_v", 32),
    ("kante_wasser_auf_sand_max_u", 32),
    ("kante_wasser_auf_sand_max_v", 32),
    ("kante_wasser_auf_sand_min_u", 32),
    ("kante_wasser_auf_sand_min_v", 32),
    ("klippe_e", 64),
    ("klippe_front", 64),
    ("klippe_s", 64),
    ("klippe_w", 64),
    ("sand", 32),
    ("wasser", 32),
    ("wasserfall_front", 64),
    ("wasserfall_front_f1", 64),
    ("wasserfall_front_f2", 64),
    ("wasserfall_lippe", 32),
    ("wasserfall_schaum", 32),
]

KLASSEN = ("boden", "flora", "gebaeude", "gegenstand", "icon", "bauteil", "moebel", "figur")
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
                w0, h0 = 1024, 1024
            elif klasse == "icon":
                full = prompt + ", " + vorgaben.get("stil_icon", "")
                w0, h0 = 768, 768
            elif klasse == "figur":
                full = prompt + ", " + vorgaben.get("stil_figur", "")
                w0, h0 = 768, 1024
            elif klasse == "bauteil":
                if e.get("typ") == "tuerblatt":
                    full = (prompt + ", straight on front view, " + vorgaben.get("stil_wand", "")
                            + ", filling entire frame from top to bottom, no wall, no doorframe, "
                              "no ground, no shadow, no handle close to edges, no text")
                    w0, h0 = 512, 1024
                else:
                    full = ("seamless horizontally tileable facade texture, straight on side view, "
                            + prompt + ", " + vorgaben.get("stil_wand", "")
                            + ", filling entire frame, no ground, no sky, no windows, no doors, "
                              "no objects, no text")
                    w0, h0 = 1024, 512
            else:
                full = prompt + ", " + vorgaben.get("stil_sprite", "") + SPRITE_END_EXTRA
                w0, h0 = 1024, 1024
            seed = e.get("seed")
            if seed is None:  # spec-stabil aus dem Abschnittnamen ableiten
                seed = int(hashlib.sha256(key.encode()).hexdigest()[:8], 16) % 2**31
            jobs[key] = {
                "klasse": klasse, "name": name, "typ": e.get("typ", ""),
                "prompt": " ".join(full.split()),
                "w": round_dim(e.get("breite", w0)), "h": round_dim(e.get("hoehe", h0)),
                "seed": int(seed),
                "feld": e.get("feld", [1, 1]),
                "uebergaenge": e.get("uebergaenge", []),
                "zustand_von": e.get("zustand_von", ""),
                "zustand_bau": e.get("zustand_bau", ""),
                "quelle": e.get("quelle", ""),
                "roh_datei": e.get("roh_datei", ""),
                "starke": float(e.get("starke", 0.55)),
                "teller": bool(e.get("teller", False)),
                "burg": bool(e.get("burg", False)),
                "groesse": int(e["groesse"]) if e.get("groesse") else None,
                "block": [int(v) for v in e["block"]] if e.get("block") else None,
                "end_hoehe": int(e["end_hoehe"]) if e.get("end_hoehe") else None,
            }
    # Biome (§7 Schritt F): Paletten + Regeln, keine KI-Jobs — eigener Zweig
    bioms = OrderedDict()
    for name, e in (raw.get("biom") or {}).items():
        if not e.get("materialien"):
            raise SystemExit(f"Spec: biom.{name} hat keine materialien")
        bioms["biom." + name] = {
            "name": name,
            "materialien": list(e["materialien"]),      # Flachland -> Hochland
            "wasser": e.get("wasser", "wasser"),
            "strand": e.get("strand", ""),
            "pegel": float(e.get("pegel", 0.42)),       # Gewaesserdichte
            "strand_breite": int(e.get("strand_breite", 1)),
            "skala": float(e.get("skala", 7.0)),        # Wabbel-Parameter
            "oktaven": int(e.get("oktaven", 4)),        # des Feldforms
            "kurve": float(e.get("kurve", 1.0)),        # Flussmaender-Ausschlag
            "deko": list(e.get("deko", [])),            # Sprite-Schluessel
            "deko_dichte": float(e.get("deko_dichte", 0.12)),
            "generator": str(e.get("generator", "karten")),  # karten|hoehlen (§7 H)
            "schritte": int(e.get("schritte", 85)),    # Hoehlen-Rundwanderpfad
            "hallen": float(e.get("hallen", 0.06)),
            "eigendeko": e.get("eigendeko", ""),       # werkzeug-eigene Dekoart
        }
    return server, jobs, bioms


def round_dim(v):
    """Flux braucht Dimensionen, die durch 16 teilbar sind."""
    return max(64, int(round(v / 16.0)) * 16)


# ── ComfyUI (Flux-GGUF auf .70, Doku Tilefabrik.md §3) ──────────────────────
def wf_flux(server, job, out_name, base_img=None):
    g = lambda k, d: server.get(k, d)
    if base_img:      # Zustandspaar: Bild-zu-Bild aus dem Basisbild (Doku §6.5)
        latent = {"10": {"class_type": "LoadImage", "inputs": {"image": base_img}},
                  "11": {"class_type": "VAEEncode", "inputs": {"pixels": ["10", 0],
                                                               "vae": ["3", 0]}}}
        sampler_lat, denoise = ["11", 0], float(job.get("starke", 0.55))
    else:
        latent = {"6": {"class_type": "EmptyLatentImage",
                        "inputs": {"width": job["w"], "height": job["h"], "batch_size": 1}}}
        sampler_lat, denoise = ["6", 0], 1.0
    wf = {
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
        "7": {"class_type": "KSampler",
              "inputs": {"seed": job["seed"], "steps": int(g("steps", 4)), "cfg": 1.0,
                         "sampler_name": "euler", "scheduler": "simple", "denoise": denoise,
                         "model": ["1", 0], "positive": ["5", 0],
                         "negative": ["4", 0], "latent_image": sampler_lat}},
        "8": {"class_type": "VAEDecode", "inputs": {"samples": ["7", 0], "vae": ["3", 0]}},
        "9": {"class_type": "SaveImage",
              "inputs": {"images": ["8", 0], "filename_prefix": "tilefabrik/" + out_name}},
    }
    wf.update(latent)
    return wf


def comfy_upload(base, path):
    """Bild in die Comfy-Eingabe stellen -> Serverdateiname."""
    import uuid
    boundary = "----tilefabrik" + uuid.uuid4().hex
    fn = os.path.basename(path)
    with open(path, "rb") as f:
        data = f.read()
    body = (f"--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; "
            f"filename=\"{fn}\"\r\nContent-Type: image/png\r\n\r\n").encode() + data + \
           f"\r\n--{boundary}--\r\n".encode()
    req = urllib.request.Request(base + "/upload/image", data=body,
                                 headers={"Content-Type": f"multipart/form-data; boundary={boundary}"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)["name"]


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


def refbild_abgleich(jobs, rohdir):
    """Refbild-Quelle (Doku §6.5): Das Bild entsteht außerhalb der Tube —
    Referenz-Anweisungs-Editing in der App („Edit Image with …“) — und wird in
    roh/ abgelegt. Hier liegt es auf den erwarteten Rohpfad, fertig für Build."""
    ok = True
    for key, j in jobs.items():
        if j.get("quelle") != "refbild":
            continue
        src = os.path.join(rohdir, j.get("roh_datei", ""))
        dst = os.path.join(rohdir, key.replace(".", "_") + ".png")
        if not os.path.exists(src):
            print(f"WARN  {key}: Refbild fehlt: roh/{j.get('roh_datei')} "
                  f"— bitte in der App aus dem Basisbild erzeugen und nach roh/ exportieren",
                  flush=True)
            ok = False
        elif not os.path.exists(dst) or os.path.getmtime(src) > os.path.getmtime(dst):
            shutil.copyfile(src, dst)
            print(f"OK  {key}: Refbild uebernommen (roh/{j['roh_datei']})", flush=True)
    return ok


def do_queue(server, jobs, rohdir, timeout=2400):
    os.makedirs(rohdir, exist_ok=True)
    url = server.get("comfy", "http://192.168.1.70:8188").rstrip("/")
    ki = lambda j: j.get("quelle") != "refbild"
    basis = OrderedDict((k, j) for k, j in jobs.items() if not j.get("zustand_von") and ki(j))
    paare = OrderedDict((k, j) for k, j in jobs.items()
                        if j.get("zustand_von") and not j.get("zustand_bau") and ki(j))
    for k, j in jobs.items():
        if j.get("zustand_von") and j.get("zustand_bau") and ki(j):
            print(f"bpaar {k}: folgt spaeter geometrisch ({j['zustand_bau']}) — keine KI",
                  flush=True)
    ok = refbild_abgleich(jobs, rohdir)
    ok = _schlange(server, basis, rohdir, url, timeout) and ok
    if paare:
        wfmap, fertige = {}, OrderedDict()
        for key, j in paare.items():
            bf = os.path.join(rohdir, j["zustand_von"].replace(".", "_") + ".png")
            if not os.path.exists(bf):
                print(f"WARN  {key}: Basisbild fehlt ({j['zustand_von']}) — uebersprungen",
                      flush=True)
                ok = False
                continue
            name = comfy_upload(url, bf)
            wfmap[key] = wf_flux(server, j, key.replace(".", "_"), base_img=name)
            fertige[key] = j
            print(f"paar {key} aus {j['zustand_von']} (Starke {j['starke']:.2f})", flush=True)
        ok = _schlange(server, fertige, rohdir, url, timeout, wfmap) and ok
    return ok


def _schlange(server, subset, rohdir, url, timeout, wfmap=None):
    pend = OrderedDict()
    for key, j in subset.items():
        dest = os.path.join(rohdir, key.replace(".", "_") + ".png")
        wf = (wfmap or {}).get(key) or wf_flux(server, j, key.replace(".", "_"))
        pid = comfy_post(url, wf)
        pend[pid] = (key, dest)
        print(f"queued {key} (seed {j['seed']}, {j['w']}x{j['h']}) -> {pid}", flush=True)
    deadline = time.time() + timeout
    fehler = []
    while pend and time.time() < deadline:
        time.sleep(4)
        for pid, (key, dest) in list(pend.items()):
            h = comfy_history(url, pid)
            if not h:
                continue
            st = (h.get("status") or {})
            if st.get("status_str") == "error":
                print(f"FEHLER {key}", flush=True)
                fehler.append(key); del pend[pid]; continue
            imgs = [im for nd in h.get("outputs", {}).values()
                    for im in nd.get("images", []) if im.get("type") == "output"]
            if imgs:
                comfy_download(url, imgs[0], dest)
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


# ── Karten-Rauschen (§7 Schritt F) ──────────────────────────────────────────
# Deterministischer Wert-Rausch: Gitterzufall + Smoothstep-Zwischenwerte.
# Gleiche Seed => bitgleiches Feld (Server kann spaeter nur (biom, seed, art)
# senden — Schritt H). Kein globaler Zufallsstrom, alles aus der Seed.

def _hash1(i, s):
    v = np.sin(i * 127.1 + s * 311.7) * 43758.5453
    return v - np.floor(v)


def _hash2(ix, iy, s):
    v = np.sin(ix * 127.1 + iy * 311.7 + s * 74.7) * 43758.5453
    return v - np.floor(v)


def rausch_1d(y0, y1, s, skala=3.0):
    """Glaettes 1D-Rauschen 0..1 ueber ganze Zahlen y0..y1 (Maender, Breite)."""
    g = np.arange(y0, y1 + 1, dtype=np.float64) / skala
    i0 = np.floor(g).astype(np.int64)
    f = smooth(g - i0)
    return _hash1(i0, s) * (1 - f) + _hash1(i0 + 1, s) * f


def fbm_feld(x0, x1, y0, y1, s, skala=7.0, oktaven=4):
    """Relief-Feld 0..1, Form (y, x): Wert-Rausch ueberlagert (fBm), kontrast-
    gespreizt. Zeilen = y von y0..y1, Spalten = x von x0..x1 (Kachelmitte)."""
    xs = np.arange(x0, x1 + 1, dtype=np.float64) + 0.5
    ys = np.arange(y0, y1 + 1, dtype=np.float64) + 0.5
    X, Y = np.meshgrid(xs, ys)
    h = np.zeros_like(X)
    amp, tot = 0.5, 0.0
    for o in range(oktaven):
        sc = skala / (2.0 ** o)
        gx, gy = X / sc + s * 13.7, Y / sc - s * 7.3
        ix, iy = np.floor(gx), np.floor(gy)
        u, v = smooth(gx - ix), smooth(gy - iy)
        a = _hash2(ix, iy, s * 100 + o)
        b = _hash2(ix + 1, iy, s * 100 + o)
        c = _hash2(ix, iy + 1, s * 100 + o)
        d = _hash2(ix + 1, iy + 1, s * 100 + o)
        h += amp * (a * (1 - u) * (1 - v) + b * u * (1 - v) + c * (1 - u) * v + d * u * v)
        tot += amp
        amp *= 0.5
    h = (h - h.min()) / max(1e-6, h.max() - h.min())
    return h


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


def band_feld(a, B_q, edge, seed, band=0.28, ink=None):
    """Weiche Sieblinie entlang einer Iso-Kante in ein Float-Q-Feld mischen."""
    b = np.asarray(B_q).astype(np.float32)
    h, w = a.shape[:2]
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    xn, yn = xx / w, yy / h
    d, t = edge_d(edge, xn, yn)
    p1, p2 = np.random.default_rng(seed).uniform(0, 6.283, 2)
    d = d + 0.045 * np.sin(2 * np.pi * 1.15 * t + p1) + 0.022 * np.sin(2 * np.pi * 2.6 * t + p2)
    m = smooth((band - d) / 0.56 + 0.5)[..., None]
    c = a * (1 - m) + b * m
    if ink:
        line = np.exp(-(d / 0.012) ** 2)[..., None] * 0.62
        c = c * (1 - line) + line * np.array(ink, dtype=np.float32)
    return c


def make_edge(A_q, B_q, edge, seed, band=0.28, ink=None):
    """Uebergangs-Kachel: Material B liegt weich an der Iso-Kante (Sieblinie)."""
    c = band_feld(np.asarray(A_q).astype(np.float32), B_q, edge, seed, band, ink)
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


# ── Baukasten: Wand-/Dach-Geometrie (UO-Modell, Doku §6) ─────────────────────
WAND_H = 64                      # Wandhoehe in final-px (~2 Rautenhoehen, ~2.3 Helden):
                                 # aussen soll das Haus ein normales Haus sein, kein Dachplug
WHQ = WAND_H * Q
ZINN_H = 22                      # Zinnenkranz-Hoehe (Doku §7 Schritt E): eigener Wandstreifen
ZINHQ = ZINN_H * Q


def sample_tex(tf, u, v):
    """Bilinear-Griff in Float-Texturfeld mit uv in [0,1]."""
    h, w = tf.shape[:2]
    x = np.clip(u * (w - 1), 0, w - 1)
    y = np.clip(v * (h - 1), 0, h - 1)
    x0 = np.floor(x).astype(np.int32); y0 = np.floor(y).astype(np.int32)
    x1 = np.minimum(x0 + 1, w - 1); y1 = np.minimum(y0 + 1, h - 1)
    fx = (x - x0)[..., None]; fy = (y - y0)[..., None]
    return (tf[y0, x0] * (1 - fx) * (1 - fy) + tf[y0, x1] * (1 - fx) * fy +
            tf[y1, x0] * fx * (1 - fy) + tf[y1, x1] * fx * fy)


def _uv_wand(seite, hh=WHQ):
    """uv-Feld + Maske fuer einen Wandstreifen an einer Rautenkante (Q-Feld).
    seite nach Bildschirmlage der Kante: nw (W->N), ne (N->E), sw (W->S), se (S->E).
    Canvas-Hoehe IHE+hh: Grundlinie der Kante liegt bei ye(x)+hh, der Streifen
    steht darueber (y=0 ... ye). v: 0 = Oberkante, 1 = Bodenskante.
    hh=WHQ ist die volle Wand; hh=ZINHQ der Zinnenstreifen (Doku §7 Schritt E)."""
    yy, xx = np.mgrid[0:IHE + hh, 0:IWE].astype(np.float32)
    h2 = IWE / 2
    s = IHE / IWE                                    # 0.5 (2:1-Regel)
    if seite == "nw":
        u = xx / h2
        ye = hh + IHE / 2 - xx * s
    elif seite == "ne":
        u = (xx - h2) / h2
        ye = hh + (xx - h2) * s
    elif seite == "sw":
        u = xx / h2
        ye = hh + IHE / 2 + xx * s
    else:                                            # se
        u = (xx - h2) / h2
        ye = hh + IHE - (xx - h2) * s
    v = (yy - (ye - hh)) / hh
    m = (u >= 0) & (u <= 1) & (v >= 0) & (v <= 1)
    return u, np.clip(v, 0, 1), m


def wand_segment(tex_img, seite="ne", fenster=False, tuer=False, tor=False):
    tf = np.asarray(seam_mirrored(tex_img).resize((TS * 2, TS), Image.LANCZOS)).astype(np.float32)
    u, v, m = _uv_wand(seite)
    rgb = sample_tex(tf, np.clip(u, 0, 1), np.clip(v, 0, 1))
    alpha = (m * 255).astype(np.uint8)
    if fenster:
        gu = np.abs(u - 0.5)
        gv = np.abs(v - 0.47)
        glas = m & (gu < 0.19) & (gv < 0.17)
        ring = m & ((gu < 0.225) & (gv < 0.205)) & ~glas
        rgb[glas] = 0.82 * np.array((56, 74, 98), np.float32) + 0.18 * rgb[glas]
        glanz = glas & (np.abs(gu * 1.9 + gv - 0.06) < 0.10)
        rgb[glanz] = 0.65 * np.array((176, 200, 224), np.float32) + 0.35 * rgb[glanz]
        kreuz = glas & ((gu > 0.012) & (gv > 0.012) & ((gu > 0.012) == (gv > 0.012)) &
                        ((gu < 0.030) | (gv < 0.030)))
        rgb[kreuz] = np.array((58, 40, 28), np.float32)
        rgb[ring] = 0.85 * np.array((58, 40, 28), np.float32) + 0.15 * rgb[ring]
    if tuer:
        du = np.abs(u - 0.5)
        bogen = 0.30 + (np.clip(du - 0.13, 0, None) / 0.06) ** 2 * 0.16
        off = m & (du < 0.19) & (v > bogen)         # Durchgangsöffnung im Rahmen
        f = np.clip((v - 0.80) / 0.20, 0, 1)[..., None]
        rgb[off] = ((0.07 + 0.20 * f) * np.array((205, 175, 145), np.float32))[off]
        rahmen = m & (du < 0.245) & (v > bogen - 0.055) & ~off
        rgb[rahmen] = 0.80 * np.array((88, 58, 36), np.float32) + 0.20 * rgb[rahmen]
        rk = outline_mask(rahmen.astype(np.int8)) & m
        rgb[rk] *= 0.62
    if tor:
        # Torwand (Doku §7 Schritt E): breiter Spitzbogen-Durchlass, offen
        # (kein Türblatt) — dunkler Durchgang mit Bodenlicht, Bogenstein-Rahmen
        du = np.abs(u - 0.5)
        bogen = 0.26 + (np.clip(du - 0.17, 0, None) / 0.13) ** 2 * 0.42
        off = m & (du < 0.30) & (v > bogen)
        f = np.clip((v - 0.84) / 0.16, 0, 1)[..., None]
        rgb[off] = ((0.05 + 0.16 * f) * np.array((212, 186, 152), np.float32))[off]
        rahmen = m & (du < 0.345) & (v > bogen - 0.06) & ~off
        rgb[rahmen] = 0.68 * np.array((170, 158, 140), np.float32) + 0.32 * rgb[rahmen]
        rk = outline_mask(rahmen.astype(np.int8)) & m
        rgb[rk] *= 0.62
    unten = m & (v > 0.965); oben = m & (v < 0.030)
    rgb[unten] *= 0.70; rgb[oben] *= 1.08
    kante = m & ((u < 0.010) | (u > 0.990))
    rgb[kante] = 0.55 * np.array(INK, np.float32) + 0.45 * rgb[kante]
    out = np.dstack([np.clip(rgb, 0, 255).astype(np.uint8), alpha])
    return Image.fromarray(out, "RGBA").resize((TW, TH + WAND_H), Image.LANCZOS)


def tuerblatt_segment(tex_img, seite="se"):
    """Türblatt als eigenes bewegliches Teil (Nutzer 14.12.): kein Loch-Running
    durchs Holz. sitzt im selben Anker wie das Wandsegment und füllt exakt die
    Öffnung der Wand-Variante 'tuer' (Rahmen bleibt in der Wand). Der Client
    kann es öffnen/schließen; geometrisch wie das Wandsegment auf schräger
    Rautenebene gesamplet."""
    tf = np.asarray(seam_mirrored(tex_img).resize((TS * 2, TS), Image.LANCZOS)).astype(np.float32)
    u, v, m = _uv_wand(seite)
    du = np.abs(u - 0.5)
    bogen = 0.30 + (np.clip(du - 0.13, 0, None) / 0.06) ** 2 * 0.16
    fl = m & (du < 0.186) & (v > bogen + 0.014) & (v < 0.982)
    uu = np.clip((u - 0.314) / 0.372, 0, 1)
    vv = np.clip((v - bogen - 0.014) / (0.982 - bogen - 0.014), 0, 1)
    rgb = sample_tex(tf, uu, vv).copy()
    unten = fl & (v > 0.94); oben = fl & (vv < 0.07)
    rgb[unten] *= 0.72; rgb[oben] *= 1.07
    rand = outline_mask(fl.astype(np.int8)) & m
    rgb[rand] = 0.80 * np.array((40, 26, 16), np.float32) + 0.20 * rgb[rand]
    alpha = (fl * 255).astype(np.uint8)
    out = np.dstack([np.clip(rgb, 0, 255).astype(np.uint8), alpha])
    return Image.fromarray(out, "RGBA").resize((TW, TH + WAND_H), Image.LANCZOS)


def eckpfosten():
    im = Image.new("RGBA", (6, WAND_H + 3), (0, 0, 0, 0))
    px = np.zeros((WAND_H + 3, 6, 4), np.uint8)
    px[..., 0], px[..., 1], px[..., 2], px[..., 3] = 74, 52, 36, 255
    px[:, 4:6, 0:3] = (52, 36, 25); px[:, 0, 0:3] = (104, 78, 54)
    px[:2, :, 3] = 0; px[-1:, :, 3] = 200
    return Image.fromarray(px, "RGBA")


def zinnen_band(tex_img, seite="ne"):
    """Zinnenkranz als eigener Wandstreifen (Doku §7 Schritt E): Kopfzone ueber
    dem letzten Stockwerk — drei Zaehne je Kantenseite aus der Wandtextur,
    Kerben halb so hoch und kalt abgedunkelt (Wehrgang-Schatten), helle
    Tropfkante auf den Zaehnen, Tinten-Silhouette. Ankerregel wie beim
    Wandsegment: Grundlinie der Kante = Unterkannte des Streifens."""
    tf = np.asarray(seam_mirrored(tex_img).resize((TS * 2, TS), Image.LANCZOS)).astype(np.float32)
    u, v, m = _uv_wand(seite, ZINHQ)
    ue = np.clip(u, 0, 1)
    zahn = (np.mod(np.floor(ue * 6.0), 2.0) < 1.0) & m
    hoehe = np.where(zahn, 1.0, 0.52)
    innen = m & (v >= 1 - hoehe)
    rgb = sample_tex(tf, ue, v)
    kerb = innen & ~zahn
    rgb[kerb] = 0.58 * rgb[kerb] + 0.42 * np.array((74, 82, 96), np.float32)
    glanz = innen & zahn & (v < 0.055)
    rgb[glanz] *= 1.10
    fuss = innen & (v > 0.955)
    rgb[fuss] *= 0.72
    sil = outline_mask(innen.astype(np.int8)) & m
    rgb[sil] = 0.55 * np.array(INK, np.float32) + 0.45 * rgb[sil]
    out = np.dstack([np.clip(rgb, 0, 255).astype(np.uint8), (innen * 255).astype(np.uint8)])
    return Image.fromarray(out, "RGBA").resize((TW, TH + ZINN_H), Image.LANCZOS)


def _gruenfreier_texturblick(arr):
    """KI-Rohbilder haben vereinzelt Moos-/Pflanzen-Sprenkel (grüne Pixel).
    Die wandern sonst als grüne Kleckse über seam_mirrored aufs Dach. Ersetzt
    grünliche Pixel iterativ durch den Mittelwert ihrer nicht-grünen Nachbarn."""
    a = arr.astype(np.int16)
    mask = (a[..., 1] > a[..., 0] + 25) & (a[..., 1] > a[..., 2] + 25)
    if not mask.any():
        return arr
    out = a.copy()
    for _ in range(6):                       # reicht für 1-2 px breite Spritzer
        if not mask.any():
            break
        nb = ~mask
        wgt = nb.astype(np.float32)[..., None]
        sm = np.zeros_like(out, np.float32)
        sw = np.zeros(out.shape[:2], np.float32)
        for dy in (-1, 0, 1):
            for dx in (-1, 0, 1):
                if dy == 0 and dx == 0:
                    continue
                sm += np.roll(np.roll(out * wgt, dy, 0), dx, 1)
                sw += np.roll(np.roll(nb.astype(np.float32), dy, 0), dx, 1)
        fill = sm / np.maximum(sw, 1)[..., None]
        out[mask] = fill[mask]
        mask = (out[..., 1] > out[..., 0] + 25) & (out[..., 1] > out[..., 2] + 25)
    return out.astype(arr.dtype)


def dach_tex_feld(tex_img):
    clean = _gruenfreier_texturblick(np.asarray(tex_img.convert("RGB")))
    return np.asarray(seam_mirrored(Image.fromarray(clean)).resize((TS * 2, TS * 2), Image.LANCZOS)).astype(np.float32)


def wand_tex_feld(tex_img):
    """Wandtextur im selben Feld wie wand_segment (2 Kacheln breit, 1 hoch)."""
    clean = _gruenfreier_texturblick(np.asarray(tex_img.convert("RGB")))
    return np.asarray(seam_mirrored(Image.fromarray(clean)).resize((TS * 2, TS), Image.LANCZOS)).astype(np.float32)


def mal_dachflaeche(canvas, p0, p1, apex, tf, tint=1.0):
    """Dreiecks-Dachflaeche (p0-p1 = Traufkante, apex = Firstpunkt) in Float-Canvas malen."""
    H, W = canvas.shape[:2]
    x0 = max(int(min(p0[0], p1[0], apex[0])) - 1, 0); x1 = min(int(max(p0[0], p1[0], apex[0])) + 2, W)
    y0 = max(int(min(p0[1], p1[1], apex[1])) - 1, 0); y1 = min(int(max(p0[1], p1[1], apex[1])) + 2, H)
    if x1 <= x0 or y1 <= y0:
        return
    yy, xx = np.mgrid[y0:y1, x0:x1].astype(np.float32)
    d = ((p1[1] - apex[1]) * (xx - p1[0]) + (apex[0] - p1[0]) * (yy - p1[1]))
    d = d / ((p1[1] - apex[1]) * (p0[0] - p1[0]) + (apex[0] - p1[0]) * (p0[1] - p1[1]))
    e = ((apex[1] - p0[1]) * (xx - apex[0]) + (p0[0] - apex[0]) * (yy - apex[1]))
    e = e / ((apex[1] - p0[1]) * (p1[0] - apex[0]) + (p0[0] - apex[0]) * (p1[1] - apex[1]))
    wA = 1 - d - e
    innen = (d >= -0.004) & (e >= -0.004) & (wA >= -0.004)
    u = np.clip(e, 0, 1)
    v = np.clip(1 - wA, 0, 1)              # v=0 First, v=1 Traufe
    rgb = sample_tex(tf, u, v) * tint
    rgb *= (0.86 + 0.16 * np.clip(wA, 0, 1))[..., None]
    rand = innen & (~((d > 0.012) & (e > 0.012) & (wA > 0.012)))
    rgb[rand] = 0.55 * np.array(ROCKLINE, np.float32) + 0.45 * rgb[rand]
    reg = canvas[y0:y1, x0:x1]
    reg[innen, :3] = np.clip(rgb[innen], 0, 255)
    reg[innen, 3] = 255


def mal_dach_viereck(canvas, p00, p10, p01, tf, tint=1.0):
    """Viereck-Dachflaeche als Parallelogramm affin texturiert:
    p00-p10 = Traufkante (u 0..1), p01 = Punkt der Firstkante ueber p00
    (v 0 = Traufe, 1 = First). Fuer Giebeldach-Trapezflaechen."""
    H, W = canvas.shape[:2]
    ex = (p10[0] - p00[0], p10[1] - p00[1])
    rx = (p01[0] - p00[0], p01[1] - p00[1])
    det = ex[0] * rx[1] - ex[1] * rx[0]
    if abs(det) < 1e-6:
        return
    p11 = (p10[0] + rx[0], p10[1] + rx[1])
    pts = (p00, p10, p11, p01)
    x0 = max(int(min(p[0] for p in pts)) - 1, 0); x1 = min(int(max(p[0] for p in pts)) + 2, W)
    y0 = max(int(min(p[1] for p in pts)) - 1, 0); y1 = min(int(max(p[1] for p in pts)) + 2, H)
    if x1 <= x0 or y1 <= y0:
        return
    yy, xx = np.mgrid[y0:y1, x0:x1].astype(np.float32)
    dx, dy = xx - p00[0], yy - p00[1]
    u = (dx * rx[1] - dy * rx[0]) / det
    v = (ex[0] * dy - ex[1] * dx) / det
    innen = (u >= -0.004) & (u <= 1.004) & (v >= -0.004) & (v <= 1.004)
    rgb = sample_tex(tf, np.clip(u, 0, 1), np.clip(1 - v, 0, 1)) * tint
    rgb *= (0.86 + 0.16 * np.clip(v, 0, 1))[..., None]
    rand = innen & (~((u > 0.012) & (u < 0.988) & (v > 0.012)))
    rgb[rand] = 0.55 * np.array(ROCKLINE, np.float32) + 0.45 * rgb[rand]
    reg = canvas[y0:y1, x0:x1]
    reg[innen, :3] = np.clip(rgb[innen], 0, 255)
    reg[innen, 3] = 255


def mal_giebelwand(canvas, p0, p1, apex, tf, tint=0.95, nseg=1):
    """Giebelwand-Dreieck (Wandfortsetzung bis zum First): Putzgrund in der
    mittleren Farblage der Wandtextur, darauf Fachwerk-Balken (Rand, Riegel,
    Streben) — deterministisch, damit der Giebel nicht wie verschmierte
    Textur aussieht. u laeuft entlang der Traufkante, v First=0 Traufe=1."""
    H, W = canvas.shape[:2]
    x0 = max(int(min(p0[0], p1[0], apex[0])) - 1, 0); x1 = min(int(max(p0[0], p1[0], apex[0])) + 2, W)
    y0 = max(int(min(p0[1], p1[1], apex[1])) - 1, 0); y1 = min(int(max(p0[1], p1[1], apex[1])) + 2, H)
    if x1 <= x0 or y1 <= y0:
        return
    yy, xx = np.mgrid[y0:y1, x0:x1].astype(np.float32)
    d = ((p1[1] - apex[1]) * (xx - p1[0]) + (apex[0] - p1[0]) * (yy - p1[1]))
    d = d / ((p1[1] - apex[1]) * (p0[0] - p1[0]) + (apex[0] - p1[0]) * (p0[1] - p1[1]))
    e = ((apex[1] - p0[1]) * (xx - apex[0]) + (p0[0] - apex[0]) * (yy - apex[1]))
    e = e / ((apex[1] - p0[1]) * (p1[0] - apex[0]) + (p0[0] - apex[0]) * (p1[1] - apex[1]))
    wA = 1 - d - e
    innen = (d >= -0.004) & (e >= -0.004) & (wA >= -0.004)
    if not innen.any():
        return
    # Putzgrund: helle Mittelage der Wandtextur, vertikal leicht abgedunkelt
    band = tf[int(0.45 * tf.shape[0]):int(0.70 * tf.shape[0])]
    putz = np.median(band.reshape(-1, band.shape[-1]), axis=0) * tint
    putz = np.clip(putz * 1.18, 0, 255)
    hoehe = max(abs(np.array(apex)[1] - (p0[1] + p1[1]) / 2), 8.0)
    schatt = (0.90 + 0.10 * np.clip(wA, 0, 1))[..., None]
    rgb = putz[None, None, :] * schatt
    # Balken in Balkenstaerke ~ hoehe/14 (px-genau in Baryzentrik umgerechnet)
    b = (4.2 / hoehe)
    rand = (d < b) | (e < b) | (wA < b * 1.35)          # Dreiecksrand
    riegel = (np.abs(wA - 0.50) < b * 0.6) & ~rand       # mittlerer Riegel
    mittig = (np.abs(d - e) < b * 0.62) & (wA > 0.06) & ~rand   # stehender Stuhl
    strebe = (np.abs(np.abs(d - e) - 0.30) < b * 0.55) & (wA > 0.06) & (wA < 0.55) & ~rand
    balken = rand | riegel | mittig | strebe
    braun = np.array((64, 43, 27), np.float32)
    rgb[balken] = 0.82 * braun[None, None, :] + 0.18 * rgb[balken]
    kant2 = innen & ((d < 0.012) | (e < 0.012))          # Schattenkante unter dem Dach
    rgb[kant2] = 0.55 * np.array(ROCKLINE, np.float32) + 0.45 * rgb[kant2]
    reg = canvas[y0:y1, x0:x1]
    reg[innen, :3] = np.clip(rgb[innen], 0, 255)
    reg[innen, 3] = 255


def dach_kappe_felder(n0, e0, s0, w0, rh, ohang=0.07):
    """Traufecken gleichmäßig nach außen schieben (Dachüberstand) + Spitze
    rh über der Traufmitte; liefert (C,[4 Kantenpaare],apex)."""
    cx = (n0[0] + e0[0] + s0[0] + w0[0]) / 4
    cy = (n0[1] + e0[1] + s0[1] + w0[1]) / 4
    def out(p):
        return (cx + (p[0] - cx) * (1 + ohang), cy + (p[1] - cy) * (1 + ohang))
    n, e, s, w = out(n0), out(e0), out(s0), out(w0)
    apex = (cx, cy - rh)
    return [w, n, e, s], apex


def dach_kappe(tex_img, nx, ny, form="walm", wand_img=None):
    """Freistehendes Dach fuer nx*ny Rauten. Anker = Grundriss-Mittelpunkt auf
    Wandkopf-Hoehe (Traufebene). `form = "walm"`: vier Dreiecksflaechen zur
    Spitze. `form = "giebel"` (V-Dach, Nutzer 15.12.): First parallel zur
    NE-Kante, zwei Trapezflaechen zur Traufe, an den Giebelenden je ein
    Wand-Dreieck (`wand_img` = Giebelwand-Material) bis zum First. Die Traufe
    liegt auf Wandoberkante, so bleibt die Suedwand sichtbar.
    `form = "pyramide"` (Doku §7 Schritt E): wie Walm, aber deutlich
    steiler — Turmhelm fuer quadratische Turm-Segmente 1×1…3×3."""
    tf = dach_tex_feld(tex_img)
    if form == "pyramide":
        rh = int((24 + 8 * (nx + ny)) * Q)          # steiler Helm: Spitze statt First
    else:
        rh = int((14 + 5 * (nx + ny)) * Q)
    A, B = nx + ny, nx - ny       # Diagonal-Hälften des Grundrisses (Q-Pixel)
    HW = int(A * IWE // 4 * 1.18) + 3 * Q
    HH = rh + int(A * IHE // 4 * 1.18) + 3 * Q
    canvas = np.zeros((2 * HH + IHE // 2, 2 * HW, 4), np.float32)
    cx, cy = HW, HH               # (cx, cy) = Grundrissmitte auf Traufebene
    n0 = (cx - B * IWE // 4, cy - A * IHE // 4)
    e0 = (cx + A * IWE // 4, cy + B * IHE // 4)
    s0 = (cx + B * IWE // 4, cy + A * IHE // 4)
    w0 = (cx - A * IWE // 4, cy - B * IHE // 4)
    if form == "giebel":
        t = int(0.07 * A * IWE // 8)            # Traufueberstand senkrecht zum First
        n, e = (n0[0] + t, n0[1] - t), (e0[0] + t, e0[1] - t)
        s, w = (s0[0] - t, s0[1] + t), (w0[0] - t, w0[1] + t)
        r1 = ((n0[0] + w0[0]) / 2, (n0[1] + w0[1]) / 2 - rh)   # Firstende NW
        r2 = ((s0[0] + e0[0]) / 2, (s0[1] + e0[1]) / 2 - rh)   # Firstende SE
        if wand_img is not None:
            tw = wand_tex_feld(wand_img)
            mal_giebelwand(canvas, n0, w0, r1, tw, 0.84, nseg=ny)  # verdeckter Giebel
        mal_dach_viereck(canvas, n, e, r1, tf, 1.0)           # NE-Flaeche (hell)
        mal_dach_viereck(canvas, s, w, r2, tf, 0.84)          # SW-Flaeche (schattig)
        if wand_img is not None:
            mal_giebelwand(canvas, s0, e0, r2, tw, 0.97, nseg=ny)  # Giebel zur Kamera
    else:
        eck, apex = dach_kappe_felder(n0, e0, s0, w0, rh)
        for a, b, t in ((eck[3], eck[0], 0.92), (eck[0], eck[1], 1.0),
                        (eck[3], eck[2], 0.78), (eck[2], eck[1], 0.88)):
            mal_dachflaeche(canvas, a, b, apex, tf, t)
    im = Image.fromarray(np.clip(canvas, 0, 255).astype(np.uint8), "RGBA")
    bb = im.getbbox() or (0, 0, 1, 1)
    im = im.crop(bb)
    ank = (int(round((cx - bb[0]) / Q)), int(round((cy - bb[1]) / Q)))
    im = im.resize((max(1, im.width // Q), max(1, im.height // Q)), Image.LANCZOS)
    return im, ank


def build_bauteile(rohdir, bauteil_jobs, outdir):
    """Spec-Bauteile -> Stueck-PNGs: Wand je Kantenseite (nw/ne/sw/se) und
    Variante (Standard/Fenster/Tuer), Dachkappen fuer Grundflaechen."""
    od = os.path.join(outdir, "bauteil")
    os.makedirs(od, exist_ok=True)
    stuecke, anker = OrderedDict(), OrderedDict()
    wand_tex, dach_tex = OrderedDict(), OrderedDict()
    for key, j in bauteil_jobs.items():
        p = os.path.join(rohdir, key.replace(".", "_") + ".png")
        if not os.path.exists(p):
            print(f"WARN  fehlendes Bauteil-Rohbild: {p}", flush=True)
            continue
        im = Image.open(p)
        if j["typ"] == "wand":
            wand_tex[j["name"]] = im
            # Burg-Mauer (Spec-Flag `burg`, Doku §7 Schritt E): zusaetzlich
            # Torwand-Variante und Zinnenkranz je Seite — neue Burg-Sorte =
            # eine TOML-Zeile mit burg = 1, kein Code.
            varlist = ("", "fenster", "tuer", "tor") if j.get("burg") else ("", "fenster", "tuer")
            for seite in ("nw", "ne", "sw", "se"):
                for var in varlist:
                    st = wand_segment(im, seite, fenster=(var == "fenster"), tuer=(var == "tuer"),
                                      tor=(var == "tor"))
                    nm = f"{j['name']}_{seite}" + (f"_{var}" if var else "")
                    st.save(os.path.join(od, nm + ".png"))
                    stuecke[nm], anker[nm] = st, None
                if j.get("burg"):
                    st = zinnen_band(im, seite)
                    nm = f"zinnen_{j['name']}_{seite}"
                    st.save(os.path.join(od, nm + ".png"))
                    stuecke[nm], anker[nm] = st, None
        elif j["typ"] == "dach":
            dach_tex[j["name"]] = im
        elif j["typ"] == "tuerblatt":
            for seite in ("nw", "ne", "sw", "se"):
                st = tuerblatt_segment(im, seite)
                nm = f"{j['name']}_{seite}"
                st.save(os.path.join(od, nm + ".png"))
                stuecke[nm], anker[nm] = st, None
    if dach_tex:
        dt = next(iter(dach_tex.values()))
        for (nx, ny) in [(x, y) for x in (2, 3, 4) for y in (1, 2, 3, 4)]:
            st, ank = dach_kappe(dt, nx, ny)
            st.save(os.path.join(od, f"dach_{nx}x{ny}.png"))
            stuecke[f"dach_{nx}x{ny}"], anker[f"dach_{nx}x{ny}"] = st, ank
            for wn, wim in wand_tex.items():   # Giebelkappe je Wandmaterial
                st, ank = dach_kappe(dt, nx, ny, form="giebel", wand_img=wim)
                nm = f"dachg_{wn}_{nx}x{ny}"
                st.save(os.path.join(od, nm + ".png"))
                stuecke[nm], anker[nm] = st, ank
        for n in (1, 2, 3):                    # Turmhelme (Doku §7 Schritt E)
            st, ank = dach_kappe(dt, n, n, form="pyramide")
            nm = f"dach_pyr_{n}x{n}"
            st.save(os.path.join(od, nm + ".png"))
            stuecke[nm], anker[nm] = st, ank
    pf = eckpfosten()
    pf.save(os.path.join(od, "eckpfosten.png"))
    print(f"OK  bauteil/: {len(stuecke)} Stuecke", flush=True)
    return stuecke, anker, wand_tex, dach_tex, pf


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
        if j["name"] == "hoehle":
            # Höhlenboden ist aus dem Prompt heraus sehr dunkel (Schotter) —
            # für begbare Gänge auf Spielkachelhelligkeit ziehen (wie fels).
            t = t.point(lambda p_: min(255, int(p_ * 1.42 + 16)))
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
        # Wasserfall (§5 1b): Felsfront als Traeger, Fallsband aus der
        # ungescherten Wasser-Textur, drei Phasen fuer die Animation.
        if "wasser" in qt:
            water_hi = np.asarray(qt["wasser"]).astype(np.float32)

            def front_base():
                """Felsfront-Geometrie, identisch zu klippe_front."""
                f = np.zeros((64, 64, 4), dtype=np.uint8)
                xq, yq = np.meshgrid(np.arange(64), np.arange(64))
                tp = np.where(xq <= 32, 16 + xq * 0.5, 16 + (63 - xq) * 0.5)
                fm2 = (yq >= tp) & (yq < tp + 64)
                rk = rock_hi[(yq * 2) % TS, (xq * 2) % TS] * 0.88
                f[fm2, :3] = np.clip(rk[fm2], 0, 255).astype(np.uint8); f[fm2, 3] = 255
                return f, xq, yq, fm2

            def falls(phase):
                f, xq, yq, fm2 = front_base()
                # Band: unten weit (Aufprall), oben schmal (Sturz) — 18 -> 28 px
                half = 9.0 + 5.0 * np.clip((yq - 30) / 26.0, 0, 1)
                wob = 2.0 * np.sin(yq / 7.0 + phase * 2.0 * np.pi / 3.0)
                c = 32.0 + wob * np.clip((yq - 8) / 24.0, 0, 1)
                ab = np.abs(xq - c)
                band = (ab <= half) & fm2
                sh = (ab > half) & (ab <= half + 2) & fm2      # Kontaktschatten
                f[sh, :3] = (f[sh, :3] * 0.62).astype(np.uint8)
                wy = ((yq * 3 + phase * 37) * 2) % TS          # vertikal = Faellt
                wx = (xq * 2) % TS
                streak = (0.86 + 0.14 * np.sin(xq / 2.2 + phase))[..., None]
                w = (water_hi[wy, wx] * 1.18 + 22.0) * streak
                f[band, :3] = np.clip(w[band], 0, 255).astype(np.uint8)
                f[band, 3] = 255
                lip = (np.abs(ab - half) <= 0.9) & fm2         # helle Saumkante
                f[lip, :3] = np.clip(f[lip, :3] * 1.35 + 30, 0, 255).astype(np.uint8)
                # oberste 4 px des Bands: weissliches Wasser am Sturtrand
                head = band & (yq <= np.minimum.reduce([yq, 30 + yq * 0 + 4])) & \
                    (yq - np.where(xq <= 32, 16 + xq * 0.5, 16 + (63 - xq) * 0.5) <= 4)
                f[head, :3] = np.clip(f[head, :3] * 0.45 + 145, 0, 255).astype(np.uint8)
                foam = (yq >= 51) & (ab <= half + 5) & fm2      # Aufprall
                f[foam, :3] = (0.55 * np.array([250, 252, 255]) +
                               0.45 * f[foam, :3]).astype(np.uint8)
                fd = np.clip((yq - 58) / 6.0, 0, 1)
                f[..., 3] = (f[..., 3] * (1 - fd)).astype(np.uint8)
                return Image.fromarray(f, "RGBA")

            tiles["wasserfall_front"] = falls(0)
            tiles["wasserfall_front_f1"] = falls(1)
            tiles["wasserfall_front_f2"] = falls(2)
            # Lippe und Becken: 64x32-Kacheln aus der Wasser-Raute
            xh, yh = np.meshgrid(np.arange(64), np.arange(32))
            unten = np.where(xh <= 32, 16 + xh * 0.5, 16 + (63 - xh) * 0.5)
            oben = np.where(xh <= 32, 16 - xh * 0.5, 16 - (63 - xh) * 0.5)
            wa = np.asarray(tiles["wasser"]).astype(np.float32)
            innen = wa[..., 3] > 8
            lp = wa.copy()
            d_v = unten - yh                       # Abstand zur vorderen Kante
            m1 = innen & (d_v <= 2.0)
            lp[m1, :3] = np.clip(lp[m1, :3] * 0.6 + 150, 0, 255)   # Schaumkante
            m2 = innen & (d_v > 2.0) & (d_v <= 4.0)
            lp[m2, :3] = np.clip(lp[m2, :3] * 1.25 + 20, 0, 255)   # Glanz
            tiles["wasserfall_lippe"] = Image.fromarray(lp.astype(np.uint8), "RGBA")
            d_h = yh - oben                        # Abstand zur hinteren Kante
            st = np.clip((8.0 - d_h) / 8.0, 0, 1) * \
                (0.55 + 0.45 * np.sin(yh / 2.5 + xh / 6.0))
            sc = wa[..., :3] * (1 - st[..., None]) + \
                np.array([248, 252, 255]) * st[..., None]
            sc = np.where(innen[..., None], sc, wa[..., :3])
            tiles["wasserfall_schaum"] = Image.fromarray(
                np.dstack([np.clip(sc, 0, 255).astype(np.uint8),
                           wa[..., 3].astype(np.uint8)]), "RGBA")
    # Höhlen-Wand (Doku §7 Schritt G): Fels-Textur von oben, dunkel geschoben,
    # Tintenrand — synthetische Kachel, kein KI-Bild. Nicht begehbar.
    if "fels" in qt:
        w = np.asarray(qt["fels"].convert("RGB")).astype(np.float32)
        w = (w - w.mean()) * 1.55 + w.mean()        # Felsstruktur kontrastieren
        w = w * np.array((0.30, 0.30, 0.38), np.float32) + 4
        sq = np.asarray(shear_q(Image.fromarray(
            np.clip(w, 0, 255).astype(np.uint8), "RGB"))).astype(np.float32)
        dm = np.asarray(DIAMOND_Q) > 8
        unt = dm & ~np.roll(dm, -1, axis=0)         # Saum nach unten = Massenkante
        obe = dm & ~np.roll(dm, 1, axis=0)          # Saum nach oben = Randlicht
        sq[unt, :3] = 0.55 * np.array(ROCKLINE, np.float32) + 0.45 * sq[unt, :3]
        sq[obe, :3] *= 1.35
        qf["hoehlenwand"] = Image.fromarray(
            np.clip(sq, 0, 255).astype(np.uint8), "RGB")
        tiles["hoehlenwand"] = finish_q(qf["hoehlenwand"])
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
    return tiles, qf


# ── Freisteller (Weiss -> Alpha, Randflut) ───────────────────────────────────
def freisteller(im, tol=36):
    rgb = np.asarray(im.convert("RGB")).astype(np.int16)
    h, w = rgb.shape[:2]
    # KI-Hintergrund adaptive erkennen: Rand-PixelMedian (weiß wie Flux, schwarz
    # wie die Bild-Editoren der App). Bei schwarzem Grund enge Toleranz, sonst
    # frisst die Flut füllung schwarze Outlines und hohlt Innenräume aus.
    rand = np.concatenate([rgb[0], rgb[-1], rgb[:, 0], rgb[:, -1]])
    bgfarbe = np.median(rand, axis=0)
    dist = np.sqrt(((rgb - bgfarbe) ** 2).sum(axis=2))
    hell = dist < (tol * 1.75 if bgfarbe.min() > 140 else 32)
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


def randbereinigung(sp, max_weg=0.34):
    """Unteren Rand bereinigen: anhaftende Grasbüschel/Restschatten-Spalten
    alpha-maessen (Sockel-Anflug, den Flux trotz Vorgabe gern malt).
    `max_weg` (Doku §5 Schritt 2): traefe die Nacharbeit mehr als diesen
    Anteil der undurchsichtigen Punkte, wird das Sprite unveraendert
    zurueckgegeben und gewarnt — sonst frisst sie Motive, die bis in die
    Standzone gruenden (Busch, Efeu)."""
    a = np.asarray(sp).copy()
    h = a.shape[0]
    zone = a[int(h * 0.78):, :, :]
    tragend = int((zone[:, :, 3] > 8).sum())
    rgb = zone[:, :, :3].astype(np.int16)
    r, g, b = rgb[:, :, 0], rgb[:, :, 1], rgb[:, :, 2]
    mx = rgb.max(axis=2); mn = rgb.min(axis=2)
    gruen = (g >= r - 6) & (g > b + 2)
    schatten = ((mx - mn) < 12) & (mx > 130) & (mx < 246)
    # Sand-/Beige-Sockel (Flux malt gern flache Stand-Scheiben): warm-graue und
    # hell-beige Toene (g hoeher als b). Beschlaege sind kuehl-/neutralgrau
    # (b >= g) oder dunkel — die bleiben stehen.
    warm_grau = ((r - g) <= 12) & (g >= b + 12) & ((mx - mn) < 52) & (mx > 115)
    hell_beige = ((r - g) < 36) & (g > b + 38) & (mx > 185)
    zone[gruen | schatten | warm_grau | hell_beige, 3] = 0
    # Aufsand-Kleckse (App-Ednungen malen Ruß-/Kreideflecken auf die Stand-
    # scheibe): neutrale Dunkel-/Hellflecken, die den Sockelrand beruehren,
    # wegfluten. Nur wo Sockel-Anflug warm traf — Ofensteine/Bettbeine
    # (neutral, ohne Sand) bleiben unangetastet.
    sockel = warm_grau | hell_beige
    if sockel.sum() > 0.04 * sockel.size:
        dunkel = (mx < 100) & ((mx - mn) < 20)
        fleck = (mx > 225) & ((mx - mn) < 20)
        ziel = dunkel | fleck
        frei = zone[..., 3] == 0
        er = np.zeros_like(frei)
        er[1:, :] |= frei[:-1, :]; er[:-1, :] |= frei[1:, :]
        er[:, 1:] |= frei[:, :-1]; er[:, :-1] |= frei[:, 1:]
        m = ziel & er
        for _ in range(60):
            nachbarn = np.zeros_like(m)
            nachbarn[1:, :] |= m[:-1, :]; nachbarn[:-1, :] |= m[1:, :]
            nachbarn[:, 1:] |= m[:, :-1]; nachbarn[:, :-1] |= m[:, 1:]
            m2 = m | (ziel & nachbarn)
            if not (m2 ^ m).any():
                break
            m = m2
        zone[m, 3] = 0
    weg = tragend - int((zone[:, :, 3] > 8).sum())
    if tragend and weg > max_weg * tragend:
        print(f"WARN  randbereinigung verworfen: {weg} von {tragend} Punkten "
              f"(Anteil ueber {max_weg:.0%}) — Sprite bleibt unbearbeitet",
              flush=True)
        return sp
    out = Image.fromarray(a, "RGBA")
    bb = out.split()[3].getbbox()
    return out.crop(bb) if bb else out


def standzonen_cleanup(sp, max_antteil=0.22):
    """Rasen-/Erdplatten und Schattenteller unter einem Objekt loesen
    (Doku §5 Schritt 2). Anders als randbereinigung (§6.6, flacher Sockel der
    Moebel) arbeitet hier spaltenweise von der Unterseite: geloescht wird nur
    ein zusammenhaengender Gruen-/Schattenlauf, der (a) hoechstens 16 % der
    Spritehoehe misst und (b) direkt unter undurchsichtigem, andersartigem
    Material sitzt — das Objekt muss also darauf stehen. Ein Busch, dessen
    Laub selbst bis unten gruelt, bleibt unangetastet; Holz, Stein und Metall
    werden nie angefasst. Ueber `max_antteil` hinaus wird ganz verworfen."""
    a = np.asarray(sp).copy()
    h = a.shape[0]
    opq = a[..., 3] > 8
    rgb = a[..., :3].astype(np.int16)
    r, g, b = rgb[..., 0], rgb[..., 1], rgb[..., 2]
    mx = rgb.max(axis=2); mn = rgb.min(axis=2)
    gruen = (g >= r - 6) & (g > b + 2) & ((mx - mn) > 18)
    flach = ((mx - mn) < 10) & (mx > 140) & (mx < 245)
    kand = opq & (gruen | flach)
    # Der Stil hat ueberall Tintenkontur: ein BuSCHel haengt an seiner eigenen
    # dunklen Linie fest, wenn der Lauf dort stoppt. Also Kontur durchgehen,
    # aber nur, wenn der Lauf ueberwiegend aus Grün/Schatten besteht.
    kontur = opq & (mx < 152) & ((mx - mn) < 46)
    passierbar = kand | kontur
    weg = np.zeros_like(opq)
    maxlauf = max(2, int(0.16 * h))
    for x in range(a.shape[1]):
        col = np.nonzero(opq[:, x])[0]
        if col.size == 0:
            continue
        y = int(col[-1])
        n = 0
        while y - n >= 0 and passierbar[y - n, x]:
            n += 1
        if n == 0 or n > maxlauf:
            continue
        stueck = slice(y - n + 1, y + 1)
        if kand[stueck, x].sum() < 0.45 * n:
            continue                      # fast nur Kontur = Objektfuss
        oben = y - n                      # direkt darueber anderes Material?
        if oben >= 0 and opq[oben, x] and not kand[oben, x]:
            weg[oben + 1:y + 1, x] = True
            continue
        # Freistehender Auslaeufer (BuSCHel, Rasenfleck, Schattensichel): ueber
        # ihm ist Luft. Mitnehmen, wenn die Partie flach ist und komplett in
        # der Standzone liegt — ein Busch reicht bis weit nach oben und bleibt.
        if oben >= 0 and opq[oben, x] and kand[oben, x]:
            continue                      # Laub hoelt sich bis unten
        if n <= 0.12 * h and y >= 0.78 * h:
            weg[y - n + 1:y + 1, x] = True
    tragend = int(opq.sum())
    if tragend == 0 or int(weg.sum()) > max_antteil * tragend:
        if int(weg.sum()) > 0:
            print(f"WARN  standzonen_cleanup verworfen: {int(weg.sum())} von "
                  f"{tragend} Punkten ueber {max_antteil:.0%} — Sprite bleibt "
                  f"unbearbeitet", flush=True)
        return sp
    a[weg, 3] = 0
    # Weisse Fransen: die Freisteller-Kante steht gern als heller Strich unter
    # dem Objekt. Nur in der Standzone und nur direkt an Transparenz — Rinde,
    # Putz und Wandfarbe liegen hoch oder sind geschlossen.
    frei = a[..., 3] == 0
    kz = np.zeros_like(frei)
    kz[1:, :] |= frei[:-1, :]; kz[:-1, :] |= frei[1:, :]
    kz[:, 1:] |= frei[:, :-1]; kz[:, :-1] |= frei[:, 1:]
    weis = (rgb[..., 0] > 236) & (rgb[..., 1] > 236) & (rgb[..., 2] > 232)
    zeile = np.arange(h)[:, None] * np.ones((1, a.shape[1]))
    a[(weis & kz & (zeile >= 0.72 * h) & opq), 3] = 0
    # 1 px Kante nachziehen, damit kein Grunrand als Saum stehen bleibt
    frei = a[..., 3] == 0
    rand = np.zeros_like(frei)
    rand[1:, :] |= frei[:-1, :]; rand[:-1, :] |= frei[1:, :]
    rand[:, 1:] |= frei[:, :-1]; rand[:, :-1] |= frei[:, 1:]
    a[rand & (a[..., 3] > 0) & (a[..., 3] < 200), 3] = 0
    bb = Image.fromarray(a, "RGBA").split()[3].getbbox()
    out = Image.fromarray(a, "RGBA")
    bb = out.split()[3].getbbox()
    return out.crop(bb) if bb else out

def tellerbereinigung(sp, max_antteil=0.35):
    """Boden-/Schattenteller unter Objekt-Sprites loesen (Doku §5 Schritt 2).
    Flut_Fuellen von INNEN ab der Unterkante: durchlassig sind flache, grüne
    und (im unteren Fünftel) kühl-schattige Punkte; die dunkle Tintenkontur
    des Stils wirkt als Mauer, deshalb frisst die Flut nicht ins Objekt.
    Zweistufiger Startband, dann halbdurchsichtige Schleier und kleine
    freistehende Treibsel in der Standzone. Über `max_antteil` Anteil wird
    nichts geloescht und gewarnt — ein Motiv, das selbst flach/grün steht
    (Moosring, Busch), darf nicht angefasst werden."""
    a = np.asarray(sp).copy()
    h, w = a.shape[0], a.shape[1]
    rgb = a[..., :3].astype(np.int16)
    opq = a[..., 3] > 8
    mx = rgb.max(axis=2); mn = rgb.min(axis=2)
    r, g, b = rgb[..., 0], rgb[..., 1], rgb[..., 2]
    yy = np.arange(h)[:, None] * np.ones((1, w))
    dunkel = mx < 150
    gruen = (g >= r - 8) & (g > b - 6)
    gruen_echt = (g >= r + 14) & (g >= b - 4) & ((mx - mn) > 15)
    flach = ((mx - mn) < 58) & (mx >= 150)
    kuehlschatten = (b >= g + 14) & (b >= r + 14) & ((mx - mn) >= 40) & (mx < 210)
    unten = yy >= 0.82 * h
    durchlassig = opq & (gruen | flach | (kuehlschatten & unten)) & ~dunkel & (mx >= 90)
    startband = (((yy >= 0.88 * h) & (gruen | kuehlschatten)) |
                 ((yy >= h - 8) & (gruen | flach | kuehlschatten)))
    m = durchlassig & startband
    for _ in range(h):                      # 4er-Nachbarschaft, Mauer = Kontur
        n = m.copy()
        n[1:, :] |= m[:-1, :] & durchlassig[1:, :]
        n[:-1, :] |= m[1:, :] & durchlassig[:-1, :]
        n[:, 1:] |= m[:, :-1] & durchlassig[:, 1:]
        n[:, :-1] |= m[:, 1:] & durchlassig[:, :-1]
        if not (n ^ m).any():
            break
        m = n
    tragend = int(opq.sum())
    if m.sum() > max_antteil * tragend:
        print(f"WARN  tellerbereinigung verworfen: {int(m.sum())} von {tragend} "
              f"Punkten ueber {max_antteil:.0%} — Sprite bleibt unbearbeitet",
              flush=True)
        return sp
    a[m, 3] = 0
    a[(a[..., 3] < 110) & (yy >= 0.86 * h), 3] = 0
    # dunkles Band (Schattenton) ganz unten, wenn darueber Luft: spaltenweise.
    # Ueber dem Band sitzt festes Material (Steinring, Fuss) — dann bleibt es.
    opq = a[..., 3] > 8
    band = np.zeros((h, w), bool)
    for x in range(w):
        col = np.nonzero(opq[:, x])[0]
        if col.size == 0:
            continue
        y = int(col[-1])
        n_ = 0
        while y - n_ >= 0 and opq[y - n_, x] and mx[y - n_, x] < 160 and \
                gruen_echt[y - n_, x] and n_ < 0.08 * h:
            n_ += 1
        if n_ == 0:
            continue
        oben = y - n_
        if oben >= 0 and opq[oben, x]:
            continue
        band[y - n_ + 1:y + 1, x] = True
    a[band, 3] = 0
    opq = a[..., 3] > 150
    seen = np.zeros((h, w), bool)
    cap = max(400, int(0.009 * tragend))
    cap_flach = max(800, int(0.02 * tragend))
    for sy in range(int(h * 0.66), h):      # Treibsel: kleine Inseln unten
        for sx in range(w):
            if not opq[sy, sx] or seen[sy, sx]:
                continue
            stack = [(sy, sx)]; pts = []
            while stack:
                y, x = stack.pop()
                if y < 0 or x < 0 or y >= h or x >= w or seen[y, x] or not opq[y, x]:
                    continue
                seen[y, x] = True; pts.append((y, x))
                if len(pts) > cap_flach:
                    break
                stack += [(y + 1, x), (y - 1, x), (y, x + 1), (y, x - 1)]
            if not 0 < len(pts) or np.mean([q[0] for q in pts]) < 0.70 * h:
                continue
            p_y = np.array([q[0] for q in pts]); p_x = np.array([q[1] for q in pts])
            sprez = int((mx[p_y, p_x] - mn[p_y, p_x]).mean())
            # kleine normale Reste — oder groessere, aber flachfarbige
            # Schlieren (Schattenton ohne eigene Struktur). Facettierte
            # Steine/Kisten haben hohe Streuung und bleiben stehen.
            flachfarbig = sprez < 26 and int(mx[p_y, p_x].mean()) < 200
            if len(pts) <= cap or (flachfarbig and len(pts) <= cap_flach):
                for y, x in pts:
                    a[y, x, 3] = 0
    out = Image.fromarray(a, "RGBA")
    bb = out.split()[3].getbbox()
    return out.crop(bb) if bb else out

def zudeckeln(sp):
    """Geometrischer Folgezustand (Doku §6.5, Modus 'zudeckeln'): aus einem
    frei stehenden offenen Objekt (Deckel hoch, Innenraum als dunkles Band
    sichtbar) wird der geschlossene Zustand gebaut, indem alles ueber dem
    dunklen Oeffnungsband um genau dessen Höhe nach unten geschoben wird.
    Koerper, Standfuss und Anker bleiben Pixel fuer Pixel identisch — der
    Wechsel wirkt wie ein Schliessen. Flux img2img konnte das selbst bei
    0.93 Denoise nicht zuverlaessig (14.12.)."""
    a = np.asarray(sp.convert("RGBA")).copy()
    h = a.shape[0]
    opq = (a[..., 3] > 8)
    mx = a[..., :3].astype(np.int16).max(2)
    zeile = ((mx < 95) & opq).sum(1)
    n_opq = np.maximum(opq.sum(1), 1)
    fen = np.convolve(zeile / n_opq, np.ones(13) / 13, mode="same")
    # Laengsten zusammenhaengenden Dunkelblock suchen = Innenraum bis
    # Korperoberkante (kurze Bloecke = Konturlinien/Schatten ignorieren)
    maske = fen[8:int(h * 0.75)] > 0.5
    blocke, start = [], None
    for i, v in enumerate(maske):
        if v and start is None:
            start = i
        elif not v and start is not None:
            blocke.append((start, i))
            start = None
    if start is not None:
        blocke.append((start, len(maske)))
    if not blocke:
        return sp
    a_, b_ = max(blocke, key=lambda z: z[1] - z[0])
    y0, y1 = a_ + 8, b_ + 8
    band = y1 - y0
    if band < h * 0.06 or band > h * 0.6:
        return sp                      # kein plausibles Oeffnungsband
    out = np.zeros_like(a)
    k = int(0.18 * band)               # Deckel sinkt in die Korperoberkante ein
    out[y1:, :, :] = a[y1:, :, :]      # Koerper bleibt Pixel fuer Pixel liegen
    out[band + k:y1 + k, :, :] = a[:y0, :, :]   # Deckel runter (uebermalt k Zeilen)
    im = Image.fromarray(out, "RGBA")
    bb = im.split()[3].getbbox()
    return im.crop(bb) if bb else im


def build_sprites(rohdir, outdir, jobs, ordner, endkante, sockel=False):
    os.makedirs(os.path.join(outdir, ordner), exist_ok=True)
    fertig = OrderedDict()
    for key, j in jobs.items():
        p = os.path.join(rohdir, key.replace(".", "_") + ".png")
        if not os.path.exists(p):
            print(f"WARN  fehlendes Rohbild: {p}", flush=True)
            continue
        sp = freisteller(Image.open(p))
        # Bodenplatten-Nacharbeit (§5 Schritt 2): Objekt-Sprites spaltenweise,
        # Moebel wie bisher ueber den Sockel-Test, Icons unberuehrt (Gruen ist
        # dort Bildinhalt), Figuren ebenso — Fuesse sind Bildinhalt, das
        # Schattenoval zeichnet erst das Figuren-Blatt (§5 Schritt 9) dazu.
        if sockel:
            sp = randbereinigung(sp, max_weg=0.7)
        elif ordner not in ("icons", "figuren"):
            # teller zuerst: die Flut braucht den unbeschnittenen Randverlauf —
            # vorangegangenes Bescheiden verschob die Startband-Relativhoehen.
            if j.get("teller"):
                sp = tellerbereinigung(sp)
            sp = standzonen_cleanup(sp)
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
    if klasse == "moebel":
        return j.get("groesse") or int(20 + 20 * (fx + fy))
    return int(36 * (fx + fy))  # gegenstand


def referenzfigur():
    """28 px hohe Vergleichsfigur (Iso-Heldenmaß der Doku) für Proportions-
    Vorschauen: unten-Mitte-Anker wie die Sprite, bewusst schlicht als Piktogramm."""
    w, h = 12, 28
    fig = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    dr = ImageDraw.Draw(fig)
    dr.rectangle([3, 24, 4, 27], fill=(45, 32, 26, 255))            # Beine
    dr.rectangle([7, 24, 8, 27], fill=(45, 32, 26, 255))
    dr.rectangle([2, 11, 9, 24], fill=(150, 62, 50, 255), outline=(30, 20, 16, 255))
    dr.rectangle([1, 12, 1, 20], fill=(235, 200, 160, 255))         # Arme
    dr.rectangle([10, 12, 10, 20], fill=(235, 200, 160, 255))
    dr.ellipse([2, 2, 9, 9], fill=(235, 200, 160, 255), outline=(60, 40, 30, 255))
    dr.arc([2, 0, 9, 7], 180, 360, fill=(80, 55, 35, 255))          # Haar
    return fig


def objekt_atlas(sprites, jobs, path, manifest_path, rand_zellen=16):
    """Objekte in EINEM 64x32-Atlas in Endgroesse (Nutzer, 17.12.: Proportionen
    müssen auf der Karte stimmen — kein Nachskalieren durch den Client).
    Je Motiv: `end_hoehe` px Zielhöhe, Inhalt seitenverhaltnertreu skaliert
    (LANCZOS), unten-Mitte bundig in den `block` (c×r Zellen à 64×32) gesetzt;
    Überstand nach oben ist eigene Blockhöhe, Fußabdruck ist `feld`.
    Shelf-Packung von links nach rechts; Manifest (JSON) traegt Pixel- und
    Zellkoordinaten je Motiv. Gibt das Manifest als dict zurück."""
    eintraege = []
    for name, sp in sprites.items():
        j = jobs[name]
        bb = sp.split()[3].getbbox()          # randeng zuschneiden: Unterkannte
        if bb:                                # = Standkante, mittig im Block
            sp = sp.crop(bb)
        h = int(j.get("end_hoehe") or spritehoehe(j))
        w = max(1, round(sp.width * h / sp.height))
        if j.get("block"):
            c, r = j["block"]
        else:                            # Block aus Endgroesse + Seitenverhaeltnis
            c, r = -(-w // TW), -(-h // TH)
        if w > c * TW or h > r * TH:
            raise SystemExit(f"Atlas: {name} passt nicht in Block {c}x{r} "
                             f"(gebraucht {w}x{h}px, Block {c * TW}x{r * TH}px)")
        t = sp.resize((w, h), Image.LANCZOS) if (sp.width, sp.height) != (w, h) else sp
        eintraege.append((name, t, c, r, j))
    # Regalpackung: Höhe absteigend,Zeilen voller Zellenhöhe = max(r) in der Zeile
    eintraege.sort(key=lambda e: (-e[3], e[0]))
    zeilen, akt, breit = [], [], 0
    for e in eintraege:
        if akt and breit + e[2] > rand_zellen:
            zeilen.append(akt); akt, breit = [], 0
        akt.append(e); breit += e[2]
    if akt:
        zeilen.append(akt)
    y = 0
    manifest = {"zelle": [TW, TH], "anker": "unten-mitte-block", "objekte": {}}
    atlas_hoehe = 0
    for z in zeilen:
        zh = max(e[3] for e in z) * TH
        atlas_hoehe = y + zh
        x = 0
        for name, t, c, r, j in z:
            bx, by = x, y + (zh - r * TH)          # Zeilenboden-aligned
            manifest["objekte"][name] = {
                "x": bx, "y": by, "breite": c * TW, "hoehe": r * TH,
                "zellen": [x // TW, by // TH, c, r],
                "zeichnung": [t.width, t.height],
                "feld": list(j.get("feld") or [1, 1]),
                "klasse": j.get("klasse", ""),
            }
            x += c * TW
        y += zh
    atlas_breite = max(sum(e[2] for e in z) * TW for z in zeilen)
    atlas = Image.new("RGBA", (atlas_breite, atlas_hoehe), (0, 0, 0, 0))
    for name, t, c, r, j in eintraege:
        m = manifest["objekte"][name]
        atlas.alpha_composite(t, (m["x"] + (c * TW - t.width) // 2, m["y"] + r * TH - t.height))
    atlas.save(path)
    with open(manifest_path, "w", encoding="utf-8") as f:
        json.dump(manifest, f, ensure_ascii=False, indent=1)
    print(f"OK  {path} ({atlas.size[0]}x{atlas.size[1]}, {len(eintraege)} Objekte) "
          f"+ Manifest {len(manifest['objekte'])} Eintraege", flush=True)
    return manifest


def icon_sheet(icons, path, manifest_path, zelle=256, spalten=4):
    """Item-Icons auf EINEM 256er-Raster (Assetplanung §4: „Freisteller,
    1 Raster“). Je Icon: max. Zielkante 256 (build_sprites), mittig in seiner
    Zelle; das Manifest traegt Zellindex, Pixeloffset und Zeichengroesse je
    Namen — der Client schneidet Zellen, wie beim Objekt-Atlas gilt:
    Einsatzgroesse ist das Blatt, nicht Nachskalieren."""
    n = len(icons)
    if not n:
        return None
    reihen = math.ceil(n / spalten)
    sheet = Image.new("RGBA", (spalten * zelle, reihen * zelle), (0, 0, 0, 0))
    manifest = {"zelle": zelle, "spalten": spalten, "anker": "mitte", "icons": {}}
    for i, (key, sp) in enumerate(icons.items()):
        if max(sp.size) > zelle:
            raise SystemExit(f"Icon-Blatt: {key} ist {max(sp.size)} px > Zelle {zelle}")
        c, r = i % spalten, i // spalten
        x, y = c * zelle + (zelle - sp.width) // 2, r * zelle + (zelle - sp.height) // 2
        sheet.alpha_composite(sp, (x, y))
        manifest["icons"][key] = {"zelle": [c, r], "x": x, "y": y,
                                  "zeichnung": [sp.width, sp.height], "reihe": i}
    sheet.save(path)
    with open(manifest_path, "w", encoding="utf-8") as f:
        json.dump(manifest, f, ensure_ascii=False, indent=1)
    print(f"OK  {path} ({sheet.size[0]}x{sheet.size[1]}, {n} Icons) "
          f"+ Manifest {len(manifest['icons'])} Eintraege", flush=True)
    return manifest


def figur_sheet(figures, jobs, path, manifest_path, zelle=(32, 48)):
    """NPC-Figuren auf EINEM Endgroessen-Blatt (Assetplanung §4: „Stand +
    4 Gehrichtungen“, Schattenoval wie in den Referenztafeln). Je Figur:
    Skalierung auf `end_hoehe` (wie im Objekt-Atlas), unten-Mitte-Anker in
    der Zelle; das Schattenoval malt die Fabrik einheitlich unter die Fuesse
    — die Bildlaeufe laufen neutral ohne eigenen Schatten. Einsatzgroesse ist
    das Blatt: der Client schneidet Zellen und skaliert die Assets nicht nach.
    Das Manifest traegt zusaendlich `haltung` (stand|geh) und `blick`
    (s|w|e|n) — die Blick-Zuordnung des Clients haengt an diesen Schluesseln,
    nicht an Zellnummern."""
    keys = list(figures)
    if not keys:
        return None
    zw, zh = zelle
    sheet = Image.new("RGBA", (zw * len(keys), zh), (0, 0, 0, 0))
    manifest = {"zelle": [zw, zh], "spalten": len(keys), "anker": "unten_mitte",
                "schatten": "fabrik", "figuren": {}}
    for i, key in enumerate(keys):
        j = jobs[key]
        sp = figures[key]
        endh = j.get("end_hoehe")
        if not endh:
            raise SystemExit(f"Figuren-Blatt: {key} ohne end_hoehe")
        sp = sp.resize((max(1, round(sp.width * endh / sp.height)), endh),
                       Image.LANCZOS)
        if sp.width > zw - 2 or sp.height > zh:
            raise SystemExit(f"Figuren-Blatt: {key} ist {sp.size} > Zelle {zelle}")
        x, y = i * zw + (zw - sp.width) // 2, zh - sp.height
        sw = max(4, min(zw - 2, round(sp.width * 1.1)))
        sh = max(2, sw // 5)
        sch = Image.new("RGBA", (sw, 2 * sh), (0, 0, 0, 0))
        ImageDraw.Draw(sch).ellipse([0, 0, sw - 1, 2 * sh - 1], fill=(30, 20, 16, 110))
        sheet.alpha_composite(sch, (i * zw + (zw - sw) // 2, zh - sh))
        sheet.alpha_composite(sp, (x, y))
        name = j["name"]
        haltung = "geh" if "_geh_" in name else "stand"
        blick = name.rsplit("_", 1)[-1] if haltung == "geh" else "s"
        manifest["figuren"][key] = {"zelle": [i, 0], "x": x, "y": y,
                                    "zeichnung": [sp.width, sp.height],
                                    "haltung": haltung, "blick": blick, "reihe": i}
    sheet.save(path)
    with open(manifest_path, "w", encoding="utf-8") as f:
        json.dump(manifest, f, ensure_ascii=False, indent=1)
    print(f"OK  {path} ({sheet.size[0]}x{sheet.size[1]}, {len(keys)} Figuren) "
          f"+ Manifest {len(manifest['figuren'])} Eintraege", flush=True)
    return manifest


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
        if jobs[key].get("end_hoehe"):        # Endgroessen-Blatt: auf Zielhoehe, nicht Lupe
            h = int(jobs[key]["end_hoehe"])
            w = max(1, round(sp.width * h / sp.height))
            t = sp.resize((w, h), Image.LANCZOS)
        else:
            sc = min((cell - 40) / sp.width, 220 / sp.height)
            t = sp.resize((max(1, round(sp.width * sc)), max(1, round(sp.height * sc))),
                          Image.LANCZOS)
        cx, cy = (i % spalten) * cell, (i // spalten) * (cell + 26)
        dr.rectangle([cx + 8, cy + 8, cx + cell - 8, cy + cell - 8 + 18],
                     outline=(150, 130, 100, 160), width=2)
        px, py = cx + (cell - t.width) // 2, cy + cell - 26 - t.height
        sheet.alpha_composite(t, (px, py))
        dr.text((cx + 14, cy + cell - 4),
                key + f"  feld {tuple(jobs[key]['feld'])}  "
                + (f"Endgroesse {jobs[key]['end_hoehe']} px"
                   if jobs[key].get("end_hoehe") else "ohne Endgroesse"),
                fill=(20, 20, 20, 235), font=f)
    sheet.convert("RGB").save(path)
    print(f"OK  {path} ({len(sprites)} Sprites)", flush=True)


def karten_generator(seed, biom, art, X0, X1, Y0, Y1):
    """Feldkarte (x, y) -> Boden-Material aus Seed + Biome + Bauart
    (Doku §7 Schritt F): Heightfield aus Wert-Rausch, Wasser je Bauart
    ('fluss' | 'seen' | 'kueste'), danach ueberall Strand-Ring am Wasser
    und Materialband nach Hoehe. Deterministisch; die Blendung uebernimmt
    kacheln_malen()."""
    h = fbm_feld(X0, X1, Y0, Y1, seed, biom["skala"], biom["oktaven"])
    pegel = biom["pegel"]
    ys = np.arange(Y0, Y1 + 1)
    wasser = np.zeros(h.shape, bool)
    if art == "seen":
        wasser = h < pegel
    elif art == "kueste":
        xs = np.arange(X0, X1 + 1, dtype=np.float64)
        g = (xs - X0) / max(1, X1 - X0)                  # 0 West .. 1 Ost
        kant = 0.55 + 0.30 * (rausch_1d(Y0, Y1, seed + 91, 4.0) - 0.5) * 2
        wasser = g[None, :] > kant[:, None]              # Meer im Osten
        wasser |= h < pegel * 0.55                       # Binnenseen
    elif art == "fluss":
        n = Y1 - Y0 + 1
        lenk = (rausch_1d(Y0, Y1, seed + 13, 2.2) - 0.5) * 2.2 * biom["kurve"]
        cx = 0.5 * (X0 + X1) - 0.16 * (X1 - X0) + \
            (X1 - X0) * 0.2 * (rausch_1d(Y0, Y0, seed + 17)[0] - 0.5)
        Mitte = np.empty(n)
        lo, hi = X0 + 1.0, X1 - 1.0
        for i in range(n):
            cx = cx + 0.25 + 0.85 * np.sin(lenk[i])
            if cx < lo:
                cx = 2 * lo - cx          # an der Karte spiegeln, nicht kleben
            elif cx > hi:
                cx = 2 * hi - cx
            Mitte[i] = cx
        b = 0.45 + 0.55 * rausch_1d(Y0, Y1, seed + 29, 2.5)
        xs = np.arange(X0, X1 + 1, dtype=np.float64) + 0.5
        wasser = np.abs(xs[None, :] - Mitte[:, None]) <= b[:, None]
        qu = (Mitte[0], Y0 + 0.5)                         # Quellsee am Laufanfang
        xx, yy = np.meshgrid(xs - qu[0], ys + 0.5 - qu[1])
        rw = np.hypot(xx / 1.6, yy / 1.15)
        w = 1 + 0.12 * np.sin(2 * np.arctan2(yy, xx) + seed)
        wasser |= rw < w
    else:
        raise SystemExit(f"karten_generator: unbekannte bauart {art!r}")
    mats = biom["materialien"]
    stieg = np.clip((h - pegel) / max(1e-6, 1.0 - pegel), 0.0, 1.0) ** 2.4
    feld = {}
    for iy, y in enumerate(range(Y0, Y1 + 1)):
        for ix, x in enumerate(range(X0, X1 + 1)):
            if wasser[iy, ix]:
                feld[(x, y)] = biom["wasser"]
            else:
                feld[(x, y)] = mats[min(len(mats) - 1, int(stieg[iy, ix] * len(mats)))]
    strand = biom["strand"]                               # Ufer ueberall:
    if strand:                                            # Landring am Wasser
        grenz = {c for c, m in feld.items() if m == biom["wasser"]}
        for _ in range(max(1, biom["strand_breite"])):
            neu = set()
            for (ux, uy) in grenz:
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    c = (ux + dx, uy + dy)
                    if c in feld and feld[c] not in (biom["wasser"], strand):
                        feld[c] = strand
                        neu.add(c)
            grenz = neu
    return feld


def hoehlen_generator(seed, biom, X0, X1, Y0, Y1):
    """Höhlen-Feldkarte aus Seed-Rundwanderpfad (Doku §7 Schritt G): ein
    Wanderer mit Rausch-Lenkung gräbt 1–2 Kachel breite Gänge, in Abständen
    öffnen sich Hallen (Wabbel-Blobs); nicht gebuddelte Kacheln sind Wand
    (biom['materialien'][1]). Grundfläche unter Rauschschwelle `pegel` wird
    Wasser (Pfützen/Seen, Ufer = Grundfläche). Randgürtel bleibt Wand —
    die Karte zeigt Innenraum, ein Welt-Portal ist Schritt H. Deterministisch."""
    rng = np.random.default_rng(seed_von(f"hoehle:{seed}"))
    grund, wand = biom["materialien"][0], biom["materialien"][1]
    feld = {(x, y): wand for y in range(Y0, Y1 + 1) for x in range(X0, X1 + 1)}

    def graben(cx, cy, r):
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                if math.hypot(dx, dy) <= r + 0.35:
                    c = (cx + dx, cy + dy)
                    if c in feld and not (cx + dx in (X0, X1) or cy + dy in (Y0, Y1)):
                        feld[c] = grund

    x = int(rng.integers(X0 + 2, X1 - 1))
    y = int(rng.integers(Y0 + 2, Y1 - 1))
    richt = rng.uniform(0, 6.283)
    richtungen = ((1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1))
    graben(x, y, 1)                                   # Startkammer
    for i in range(int(biom.get("schritte", 85))):
        richt += rng.uniform(-0.9, 0.9)
        dx, dy = richtungen[int(round(richt / (math.pi / 4))) % 8]
        x = int(np.clip(x + dx, X0 + 1, X1 - 1))
        y = int(np.clip(y + dy, Y0 + 1, Y1 - 1))
        graben(x, y, 0)
        if rng.random() < 0.45:                        # Gänge werden 2 breit
            qx, qy = richtungen[(int(round(richt / (math.pi / 4))) + 4) % 8]
            graben(x + qx, y + qy, 0)
        if rng.random() < biom.get("hallen", 0.06):    # Hallen (Wabbel-Blobs)
            graben(x, y, int(rng.integers(1, 3)))
    if biom["pegel"] > 0:                              # Wasser nach Rauschschwelle
        h = fbm_feld(X0, X1, Y0, Y1, seed + 57, 4.5, 3)
        for iy, yy in enumerate(range(Y0, Y1 + 1)):
            for ix, xx_ in enumerate(range(X0, X1 + 1)):
                if feld[(xx_, yy)] == grund and h[iy, ix] < biom["pegel"]:
                    feld[(xx_, yy)] = biom["wasser"]
    return feld


def stalagmit_part(tex_img, hoehe=26):
    """Stalagmite als werkzeug-eigene Deko-Art (Doku §7 Schritt G):
    verjuengter Streifen aus der Wandtextur — Tinten-Silhouette, Licht von
    links, heller Tropfkopf. Bomechanik wie der Zinnenstreifen, kein KI-Bild."""
    tf = np.asarray(seam_mirrored(tex_img).resize((TS * 2, TS), Image.LANCZOS)).astype(np.float32)
    W = int(hoehe * 0.78) + 2
    xx, yy = np.meshgrid(np.arange(W), np.arange(hoehe))
    cx = (W - 1) / 2.0
    t = 1 - yy / (hoehe - 1)                        # 1 Sockel, 0 Spitze
    halb = 1.2 + (W / 2 - 2.4) * t ** 1.6
    innen = np.abs(xx - cx) <= halb
    rgb = sample_tex(tf, xx / max(1, W - 1) * 0.6 + 0.2, yy / max(1, hoehe - 1) * 0.7 + 0.15)
    rgb = rgb * np.clip(1.12 - 0.5 * xx / max(1, W - 1), 0.6, 1.2)[..., None]
    rgb[innen & (yy <= 1)] *= 1.25                  # heller Kopf
    fuss = innen & (yy >= hoehe - 2)
    rgb[fuss] *= 0.72
    sil = outline_mask(innen.astype(np.int8))
    rgb[sil] = 0.55 * np.array(INK, np.float32) + 0.45 * rgb[sil]
    out = np.dstack([np.clip(rgb, 0, 255).astype(np.uint8), (innen * 255).astype(np.uint8)])
    return Image.fromarray(out, "RGBA")


def kacheln_malen(canvas, feld, tiles, qf, pos, mauer=None):
    """Fliesen-Maler (aus vorschau_karte ausgegliedert, Doku §7 Schritt F):
    malt ein Feld (x, y) -> material fugenlos mit Rang-Blendung (Ufer,
    Sieblinien, Wasser-Schaum) auf den Canvas. Handmuster- und Generator-
    Karten nutzen denselben Code. `mauern` = Namen nicht begehbarer
    Massen (Höhlen-Wand, §7 Schritt G): sie bekommen keine Blendung und
    blenden selbst nicht ein."""
    kante = {"min_v": (0, -1), "max_v": (0, 1), "min_u": (-1, 0), "max_u": (1, 0)}
    ecke = {"nw": (-1, -1), "ne": (1, -1), "sw": (-1, 1), "se": (1, 1)}
    # Ufer-Regel: das rangniedrigere Material bleibt rein, der ranghoehere
    # Nachbar blendet weich in die Kachel ein — Uebergaende schliessen per
    # Konstruktion fugenlos und ohne Treppel-Fallback.
    PUNKT = {"nw": ("min_u", "min_v"), "ne": ("min_v", "max_u"),
             "sw": ("min_u", "max_v"), "se": ("max_u", "max_v")}
    SPITZE = {"nw": (0.5, 0.0), "ne": (1.0, 0.5), "sw": (0.0, 0.5), "se": (0.5, 1.0)}

    def tiefer(nm, m):
        return RANG.get(nm, 9) < RANG.get(m, 9)

    def istmauer(n):
        return bool(mauer) and n in mauer

    def tile_fuer(x, y):
        m = feld.get((x, y))
        if m is None:
            return None
        if istmauer(m):
            return tiles.get(m)
        ein, eck = [], []
        for d, (dx, dy) in kante.items():
            nm = feld.get((x + dx, y + dy))
            if nm and nm != m and not istmauer(nm) and tiefer(nm, m):
                ein.append((d, nm))
        for c, (dx, dy) in ecke.items():
            nm = feld.get((x + dx, y + dy))
            if not nm or nm == m or istmauer(nm) or not tiefer(nm, m):
                continue
            if any(feld.get((x + kante[s][0], y + kante[s][1])) == nm for s in PUNKT[c]):
                continue                     # Seitenband rundet diese Ecke schon
            eck.append((c, nm))
        if not ein and not eck:
            return tiles.get(m)
        c = np.asarray(qf[m]).astype(np.float32).copy()
        for d, nm in ein:
            c = band_feld(c, qf[nm], d, seed_von(f"{x}:{y}:{d}:{nm}"),
                          ink=FOAM if nm == "wasser" else None)
        h, w = c.shape[:2]
        yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
        for cc, nm in eck:
            cxk, cyk = SPITZE[cc]
            xn, yn = xx / w, yy / h
            ang = np.arctan2(yn - cyk, xn - cxk)
            r = np.hypot(xn - cxk, (yn - cyk) / 0.62)
            p1 = np.random.default_rng(seed_von(f"{x}:{y}:{cc}:{nm}")).uniform(0, 6.283)
            r0 = 0.40 + 0.07 * np.sin(3 * ang + p1) + 0.035 * np.sin(7 * ang - p1)
            ms = smooth((r0 - r) / 0.20 + 0.5)[..., None]
            c = c * (1 - ms) + np.asarray(qf[nm]).astype(np.float32) * ms
            if nm == "wasser":
                line = np.exp(-((r - r0) / 0.010) ** 2)[..., None] * 0.55
                c = c * (1 - line) + line * np.array(FOAM, np.float32)
        return finish_q(Image.fromarray(np.clip(c, 0, 255).astype(np.uint8), "RGB"))

    for (x, y) in feld:
        t = tile_fuer(x, y)
        if t is None:
            continue
        px, py = pos(x, y)
        canvas.alpha_composite(t, (int(px), int(py)))


def vorschau_karte(tiles, qf, sprites, jobs, path, figuren=()):
    """Demo-Karte: Beweis, dass die Kacheln fugenlos eine Welt bauen + Einbauten."""
    X0, X1, Y0, Y1 = -12, 12, -10, 10
    SP = (X1 - X0 + Y1 - Y0)
    CW, CH = SP * 32 + TW, SP * 16 + TH + 240
    canvas = Image.new("RGBA", (CW, CH), (0, 0, 0, 0))

    def pos(sx, sy):
        return ((sx - X0) * 32 - (sy - Y0) * 32 + (Y1 - Y0) * 32, (sx + sy - X0 - Y0) * 16 + 200)

    # Organische Feldformen (Nutzerkritik Teichufer): Ellipsen-Baelle mit
    # Sinus-Storenung statt Rechtecken — die Silhouette wird geschwungen,
    # die Kachel-Blendung uebernimmt den Rest.
    def wob(ang, s):
        p1, p2 = np.random.default_rng(s).uniform(0, 6.283, 2)
        return 1 + 0.11 * np.sin(3 * ang + p1) + 0.06 * np.sin(5 * ang + p2)

    def pfadbreie(t, s):
        p1, p2 = np.random.default_rng(s).uniform(0, 6.283, 2)
        return max(0.55, 1.0 + 0.5 * np.sin(t * 0.85 + p1) + 0.3 * np.sin(t * 1.9 + p2))

    feld = {}
    for y in range(Y0, Y1 + 1):
        for x in range(X0, X1 + 1):
            cx, cy = x + 0.5, y + 0.5
            m = "gras"
            if math.hypot(cx / 5.4, cy / 4.4) < wob(math.atan2(cy, cx), 101):
                m = "erde"                                   # Dorfplatz-Blob
            if x >= 3 and abs(cy - 0.5) <= pfadbreie(x, 201):
                m = "erde"                                   # Weg ost
            if -7 <= y <= 7 and abs(cx + 9.5) <= pfadbreie(y, 202):
                m = "erde"                                   # Weg west
            rw = math.hypot((cx + 3.5) / 2.9, (cy - 6.5) / 2.0)
            aw = math.atan2(cy - 6.5, cx + 3.5)
            if rw < wob(aw, 102) * 1.45:
                m = "sand"                                   # geschwungener Strand
            if rw < wob(aw, 102):
                m = "wasser"                                 # Teich
            feld[(x, y)] = m
    kacheln_malen(canvas, feld, tiles, qf, pos)
    # Einbauten (Painter: sortiert nach sx+sy), Anker unten-Mitte auf Kachelmittelpunkt
    einbauten = []
    for key, sp in sprites.items():
        j = jobs[key]
        if j["klasse"] not in ("flora", "gebaeude", "gegenstand"):
            continue
        einbauten.append((key, sp, j))
    plaetze = [(-10, -8), (-9, 4), (8, -8), (9, 6), (-3, -7), (2, -9), (-8, -2),
               (6, 3), (1, 7), (5, 9), (-10, 8), (10, -4), (0, -1), (-2, 1),
               (7, 0), (-9, -6)]
    i = 0
    placed = []
    for key, sp, j in einbauten:
        if i >= len(plaetze):
            break
        sx, sy = plaetze[i]; i += 1
        bb = sp.split()[3].getbbox()
        if bb:
            sp = sp.crop(bb)                 # Unterkannte = Standkante
        h = j.get("end_hoehe") or spritehoehe(j)   # Endgroesse schlägt Heuristik
        sc = h / sp.height
        t = sp.resize((max(1, round(sp.width * sc)), h), Image.LANCZOS)
        px, py = pos(sx, sy)
        # Kein Kuenzler-Schatten und kein Luft-Puffer: Sprite-Bodenkante sitzt
        # direkt auf der Kachel (Schatten ist Sache des Clients, s. Doku §5.2).
        placed.append((sx + sy, int(px) + 32 - t.width // 2, int(py) + TH - t.height + 4, t))
    for _, px, py, cell in sorted(placed):
        canvas.alpha_composite(cell, (px, py))
    # Referenzfiguren (28 px) an eigenen Kacheln — Proportions-Lineal des Nutzers
    fig = referenzfigur()
    for (fx_, fy_) in figuren:
        px, py = pos(fx_, fy_)
        canvas.alpha_composite(fig, (int(px) + 32 - fig.width // 2,
                                     int(py) + TH + 4 - fig.height))
    bg = Image.new("RGBA", canvas.size, (*PARCH, 255))
    bg.alpha_composite(canvas)
    bg.convert("RGB").save(path)
    print(f"OK  {path} ({canvas.size})", flush=True)


def vorschau_generatoren(tiles, qf, sprites, jobs, bioms, path):
    """Pruefblatt (Doku §7 Schritt F): prozedurale Karten aus Biome x Bauart x
    Seed — Fluesse, Seen und Kuesten entstehen allein aus dem Seed; gleiche
    Seed mit anderem Biome zeigt dieselbe Reliefmulde in anderer Palette."""
    X0, X1, Y0, Y1 = -6, 5, -5, 4                 # 12×10 Kacheln je Karte
    SP = (X1 - X0 + Y1 - Y0)
    CW, CH = SP * 32 + TW, SP * 16 + TH + 240

    def pos(sx, sy):
        return ((sx - X0) * 32 - (sy - Y0) * 32 + (Y1 - Y0) * 32,
                (sx + sy - X0 - Y0) * 16 + 200)

    plane = []
    for biom, art, seed, titel in (
            ("biom.andora", "fluss", 7, "Andora · Flusstal (seed 7)"),
            ("biom.andora", "seen", 11, "Andora · Seen (seed 11)"),
            ("biom.andora", "kueste", 5, "Andora · Kueste (seed 5)"),
            ("biom.wueste", "seen", 11, "Wueste · Seen (seed 11 — gleiches Relief, anderer Pegel)")):
        b = bioms.get(biom)
        if b is None or b["wasser"] not in tiles or b["materialien"][0] not in tiles:
            continue
        feld = karten_generator(seed, b, art, X0, X1, Y0, Y1)
        a = Image.new("RGBA", (CW, CH + 24), (0, 0, 0, 0))
        kacheln_malen(a, feld, tiles, qf, pos)
        deko = [k for k in b["deko"] if k in sprites]
        flach = b["materialien"][0]
        if deko:
            rng = np.random.default_rng(seed_von(f"karte:{seed}:{biom}"))
            placed = []
            for (sx, sy), m in sorted(feld.items()):
                if m != flach or rng.random() >= b["deko_dichte"]:
                    continue
                key = deko[int(rng.integers(len(deko)))]
                sp = sprites[key]
                bb = sp.split()[3].getbbox()
                if bb:
                    sp = sp.crop(bb)
                j = jobs[key]
                hh = j.get("end_hoehe") or spritehoehe(j)
                sc = hh / sp.height
                t = sp.resize((max(1, round(sp.width * sc)), hh), Image.LANCZOS)
                px, py = pos(sx, sy)
                placed.append((sx + sy, int(px) + 32 - t.width // 2,
                               int(py) + TH - t.height + 4, t))
            for _, px, py, cell in sorted(placed):
                a.alpha_composite(cell, (px, py))
        ImageDraw.Draw(a).text((8, CH + 2), titel, font=font(14), fill=(70, 54, 40, 255))
        plane.append(a)
    if not plane:
        return
    pw, ph = CW, CH + 24
    sheet = Image.new("RGBA", (2 * pw + 34, 2 * ph + 34), (*PARCH, 255))
    for i, a in enumerate(plane):
        sheet.alpha_composite(a, (12 + (i % 2) * (pw + 10), 12 + (i // 2) * (ph + 10)))
    sheet.convert("RGB").save(path)
    print(f"OK  {path} (Generatoren)", flush=True)


def vorschau_hoehlen(tiles, qf, jobs, bioms, path, rohdir):
    """Pruefblatt Hoehlen-Generator (Doku §7 Schritt G): vier Karten aus
    [biom.hoehle]/[biom.hoehle_see] — Gang + Hallen aus dem Seed, Wände als
    synthetische Massen, Entfernungsdunkelung statt Decke (die ist Client),
    Stalagmiten als werkzeug-eigene Deko."""
    grund = bioms.get("biom.hoehle", {}).get("materialien", ["", ""])[0]
    wand = bioms.get("biom.hoehle", {}).get("materialien", ["", ""])[1]
    if grund not in tiles or wand not in tiles:
        print(f"WARN  {path}: hoehle/hoehlenwand fehlt — uebersprungen", flush=True)
        return
    X0, X1, Y0, Y1 = -6, 5, -5, 4
    SP = (X1 - X0 + Y1 - Y0)
    CW, CH = SP * 32 + TW, SP * 16 + TH + 240

    def pos(sx, sy):
        return ((sx - X0) * 32 - (sy - Y0) * 32 + (Y1 - Y0) * 32,
                (sx + sy - X0 - Y0) * 16 + 200)

    felspfad = os.path.join(rohdir, "boden_fels.png")
    stal = stalagmit_part(Image.open(felspfad)) if os.path.exists(felspfad) else None
    plane = []
    for biom, seed, titel in (
            ("biom.hoehle", 7, "Hoehle · trocken (seed 7)"),
            ("biom.hoehle", 31, "Hoehle · zweiter Lauf (seed 31)"),
            ("biom.hoehle_see", 12, "Seehoehle (seed 12)"),
            ("biom.hoehle_see", 44, "Seehoehle (seed 44)")):
        b = bioms.get(biom)
        if b is None:
            continue
        feld = hoehlen_generator(seed, b, X0, X1, Y0, Y1)
        a = Image.new("RGBA", (CW, CH + 24), (0, 0, 0, 0))
        kacheln_malen(a, feld, tiles, qf, pos, mauer={wand})
        # Entfernungsdunkelung (Vorbau der Client-Decke): BFS-Distanz zur Wand
        dist = {}
        rand = [c for c, m in feld.items() if m == wand]
        for c in rand:
            dist[c] = 0
        frontier, d = rand, 1
        while frontier and d <= 4:
            neu = []
            for (ux, uy) in frontier:
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1),
                               (1, 1), (1, -1), (-1, 1), (-1, -1)):
                    c = (ux + dx, uy + dy)
                    if c in feld and c not in dist:
                        dist[c] = d
                        neu.append(c)
            frontier, d = neu, d + 1
        dun = Image.new("RGBA", a.size, (0, 0, 0, 0))
        dd = ImageDraw.Draw(dun)
        for c, m in feld.items():
            if m == wand:
                jit = (seed_von(f"w{c[0]}:{c[1]}:{seed}") % 4096) / 4096.0
                alpha = 0.02 + 0.10 * jit           # Wandmasse gegen Stoff-Look
            else:
                alpha = max(0.0, 0.22 - 0.09 * (dist.get(c, 4) - 1))
            if alpha <= 0:
                continue
            px, py = pos(*c)
            px, py = int(px), int(py)
            dd.polygon([(px, py + 16), (px + 32, py), (px + 64, py + 16), (px + 32, py + 32)],
                       fill=(8, 6, 14, int(255 * alpha)))
        a.alpha_composite(dun)
        # Stalagmiten: werkzeug-eigene Deko auf Grundfläche direkt an Wand
        if stal is not None and b.get("eigendeko") == "stalagmit":
            rng = np.random.default_rng(seed_von(f"stal:{seed}:{biom}"))
            placed = []
            for (sx, sy), m in sorted(feld.items()):
                if m != grund or rng.random() >= b["deko_dichte"]:
                    continue
                if not any(feld.get((sx + dx, sy + dy)) == wand
                           for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))):
                    continue
                sc = float(rng.uniform(0.85, 1.15))
                t = stal.resize((max(1, round(stal.width * sc)), max(1, round(stal.height * sc))),
                                Image.LANCZOS)
                px, py = pos(sx, sy)
                placed.append((sx + sy, int(px) + 32 - t.width // 2,
                               int(py) + TH - t.height + 2, t))
            for _, px, py, cell in sorted(placed):
                a.alpha_composite(cell, (px, py))
        ImageDraw.Draw(a).text((8, CH + 2), titel, font=font(14), fill=(70, 54, 40, 255))
        plane.append(a)
    if not plane:
        return
    pw, ph = CW, CH + 24
    sheet = Image.new("RGBA", (2 * pw + 34, 2 * ph + 34), (*PARCH, 255))
    for i, a in enumerate(plane):
        sheet.alpha_composite(a, (12 + (i % 2) * (pw + 10), 12 + (i // 2) * (ph + 10)))
    sheet.convert("RGB").save(path)
    print(f"OK  {path} (Hoehlen-Generator)", flush=True)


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


def vorschau_figuren(figuren, jobs, path, zelle=(32, 48)):
    """Blick auf je eine Figur: 4x-Lupe mit Schattenoval (so, wie das Blatt
    sie zeigt), darunter Namenszeile und das 1:1-Original — die Groessenfrage
    (Maßstab 28-px-Spielfigur) ist damit auf einem Bild beantwortbar."""
    keys = list(figuren)
    if not keys:
        return
    zw, zh = zelle
    z = 4
    f = font(14)
    bw = max(zw * z + 10, 150)
    hh = zh * z + 66 + zh
    sheet = Image.new("RGBA", (bw * len(keys), hh), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)

    def schatten(breite, hoehe):
        sch = Image.new("RGBA", (breite, 2 * hoehe), (0, 0, 0, 0))
        ImageDraw.Draw(sch).ellipse([0, 0, breite - 1, 2 * hoehe - 1],
                                    fill=(30, 20, 16, 110))
        return sch
    for i, key in enumerate(keys):
        j = jobs[key]
        endh = j.get("end_hoehe") or figuren[key].height
        sp = figuren[key].resize(
            (max(1, round(figuren[key].width * endh / figuren[key].height)), endh),
            Image.LANCZOS)
        sw = max(4, min(zw - 2, round(sp.width * 1.1)))
        sh = max(2, sw // 5)
        cx = i * bw
        sch = schatten(sw * z, sh * z)
        sheet.alpha_composite(sch, (cx + (bw - sch.width) // 2, zh * z - sh * z))
        lupe = sp.resize((sp.width * z, sp.height * z), Image.NEAREST)
        sheet.alpha_composite(lupe, (cx + (bw - lupe.width) // 2, zh * z - lupe.height))
        dr.text((cx + 6, zh * z + 8), j["name"], fill=(20, 20, 20, 235), font=f)
        dr.text((cx + 6, zh * z + 26), f"1:1 — {endh} px", fill=(20, 20, 20, 200), font=f)
        sch1 = schatten(sw, sh)
        sheet.alpha_composite(sch1, (cx + (bw - sw) // 2, hh - sh - 4))
        sheet.alpha_composite(sp, (cx + (bw - sp.width) // 2, hh - sp.height - sh - 2))
    sheet.convert("RGB").save(path)
    print(f"OK  {path} ({len(keys)} Figuren)", flush=True)


# ── Haus-Demo: außen/begehbar (Doku §6) ──────────────────────────────────────
WAND_RE = re.compile(r"^(?P<w>.+)_(?P<s>nw|ne|sw|se)(?:_(?P<v>fenster|tuer))?$")


def _block_ecken(gx, gy):
    """Bildschirm-Ecken eines gx*gy-Rautenblocks in Block-Relativkoordinaten
    (Kachel (bx,by) -> Relativ (bx+1, by+1)); liefert N/O/S/W-Punkte."""
    def PX(x, y): return (x - y) * (TW // 2)
    def PY(x, y): return (x + y) * (TH // 2)
    n = (PX(1, 1) + TW // 2, PY(1, 1))
    e = (PX(gx, 1) + TW, PY(gx, 1) + TH // 2)
    s = (PX(gx, gy) + TW // 2, PY(gx, gy) + TH)
    w = (PX(1, gy), PY(1, gy) + TH // 2)
    return n, e, s, w


def _waehle_varianten(rng, gx, gy):
    """Seed-Regel: eine Tuer auf einer vorderen Seite, zwei Fenster auf der
    anderen, eins auf die Rueckseite — alles Weitere zu."""
    var = {}
    seite = "se" if rng.integers(2) else "sw"
    if seite == "se":
        var[("se", int(rng.integers(gy)))] = "tuer"
        andere, m = "sw", gx
    else:
        var[("sw", int(rng.integers(gx)))] = "tuer"
        andere, m = "se", gy
    for k in sorted(rng.choice(m, size=min(2, m), replace=False).tolist()):
        var[(andere, int(k))] = "fenster"
    var[("ne", int(rng.integers(gx)))] = "fenster"
    return var


def _zeichne_gebaeude(a, ox, oy, gx, gy, wname, dachimg, dachank, var, tiles, pfosten, stuecke,
                      stockwerke=1, tx0=0, ty0=0, zinnen=False):
    """Haus aus Einzelteilen auf malen: Grasfuss, Waende (sortiert), Pfosten, Dach.
    `stockwerke` stapelt denselben Wandkranz (EG + OG), Dach auf dem obersten.
    `tx0/ty0` setzen den Block auf eine andere Grundriss-Kachel (Montage mehrerer
    Blöcke, z. B. Torhaus, Doku §7 Schritt E). `zinnen` setzt den Zinnenkranz
    (Bauteil-Arte der Burg-Mauer) auf den letzten Stockwerk-Kranz statt ein Dach."""
    PX = lambda x, y: (x - y) * (TW // 2)
    PY = lambda x, y: (x + y) * (TH // 2)
    g = tiles.get("gras")
    for bx in range(gx):
        for by in range(gy):
            if g:
                a.alpha_composite(g, (ox + PX(bx + 1 + tx0, by + 1 + ty0),
                                      oy + PY(bx + 1 + tx0, by + 1 + ty0)))
    kranz = []
    for i in range(gy):
        kranz.append((1, i + 1, "nw", var.get(("nw", i), "")))
        kranz.append((gx, i + 1, "se", var.get(("se", i), "")))
    for i in range(gx):
        kranz.append((i + 1, 1, "ne", var.get(("ne", i), "")))
        kranz.append((i + 1, gy, "sw", var.get(("sw", i), "")))
    for (tx, ty, seite, v) in sorted(kranz, key=lambda z: z[0] + z[1]):
        for k in range(stockwerke):               # EG unten, OG darueber
            vv = v if k == 0 else ("fenster" if v == "fenster" else "")
            nm = f"{wname}_{seite}" + (f"_{vv}" if vv else "")
            seg = stuecke.get(nm) or stuecke.get(f"{wname}_{seite}")
            if seg:
                a.alpha_composite(seg, (ox + PX(tx + tx0, ty + ty0),
                                        oy + PY(tx + tx0, ty + ty0) - WAND_H * (k + 1)))
        if v == "tuer":                          # bewegliches Türblatt im Rahmen (EG)
            tb = stuecke.get(f"tuerblatt_{seite}")
            if tb:
                a.alpha_composite(tb, (ox + PX(tx + tx0, ty + ty0),
                                       oy + PY(tx + tx0, ty + ty0) - WAND_H))
    if zinnen:                                   # Zinnenkranz obenauf (Schritt E)
        if gy == 1:                              # Mauerzug/Torjoch: Mauerplatte als
            e = (PX(tx0, ty0), PY(tx0, ty0))     # Laufhoehe — sonst sieht man durchs Dach
            pkt = [(ox + e[0] + cx, oy + e[1] + cy - WAND_H * stockwerke)
                   for (cx, cy) in _block_ecken(gx, gy)]
            ImageDraw.Draw(a).polygon(pkt, fill=(209, 197, 176, 255), outline=(92, 76, 58, 255))
        for (tx, ty, seite, v) in sorted(kranz, key=lambda z: z[0] + z[1]):
            band = stuecke.get(f"zinnen_{wname}_{seite}")
            if band:
                a.alpha_composite(band, (ox + PX(tx + tx0, ty + ty0),
                                         oy + PY(tx + tx0, ty + ty0)
                                         - WAND_H * stockwerke - ZINN_H))
    if pfosten:
        for k in range(stockwerke):
            for (cx, cy) in _block_ecken(gx, gy):
                a.alpha_composite(pfosten, (ox + cx - 3 + PX(tx0, ty0),
                                            oy + cy - WAND_H * (k + 1) - 1 + PY(tx0, ty0)))
    if dachimg:
        # Anker = Grundrissmitte auf Traufebene → Dach sitzt exakt auf den Wänden
        a.alpha_composite(dachimg, (ox + PX(1 + tx0, 1 + ty0) + (gx - gy) * (TW // 4) + TW // 2 - dachank[0],
                                    oy + PY(1 + tx0, 1 + ty0) + (gx + gy) * (TH // 4)
                                    - WAND_H * stockwerke - dachank[1]))


def vorschau_bauwerke(stuecke, anker, tiles, wand_tex, dach_tex, pfosten, path):
    """Prozedurale Montage (Doku §7 Schritt A/B): derselbe Teile-Vorrat, sechs
    Zusammensetzungen — Grundflaeche, Material, Tuer-/Fensterlage aus dem Seed,
    Dachform (Walm/Giebel) und Stockwerke als Set-Parameter. Gleiches Seed =>
    gleiches Haus."""
    if not wand_tex or not dach_tex or not tiles:
        return
    wnames = list(wand_tex)
    def wm(name):
        return name if name in wnames else wnames[0]
    # Familien laut Nutzer 15.12.: Holz, Stein, Fachwerk — je mehrere Sorten;
    # Backstein/Lehm/Verputz als Reserve fuer Biome (Doku §7 Schritt E).
    plans = [("Huette", 2, 2, wm("wand_bretter"), 11, "walm", 1),
             ("Blockhaus", 3, 2, wm("wand_block"), 5, "walm", 1),
             ("Steinhaus", 3, 3, wm("wand_stein"), 21, "walm", 1),
             ("Giebelhaus", 3, 2, wm("wand_bruchstein"), 9, "giebel", 1),
             ("Kotten", 3, 2, wm("wand_fachwerk"), 7, "giebel", 1),
             ("Zweistoeckig", 3, 3, wm("wand_fachwerk_alt"), 17, "giebel", 2),
             ("Stadthaus", 3, 3, wm("wand_stein_quader"), 8, "walm", 2),
             ("Gehoeft", 4, 3, wm("wand_fachwerk"), 3, "walm", 2)]
    for name, (titel, gx, gy) in (("wand_backstein", ("Backsteinhaus", 3, 2)),
                                  ("wand_lehm", ("Lehmhaus", 3, 2))):
        if name in wnames:
            plans.append((titel, gx, gy, name, 4, "giebel", 1))
    nrow = (len(plans) + 1) // 2
    pw, ph = 480, 380
    sheet = Image.new("RGBA", (pw * 2 + 32, ph * nrow + 78), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)
    dr.text((20, 10), "Prozedurale Montage — ein Teile-Vorrat, viele Gebaeude",
            font=font(21), fill=(60, 44, 30, 255))
    dr.text((20, 38), "Grundflaeche, Material, Tuer-/Fensterlage, Dachform (Walm/Giebel) und "
                      "Stockwerke kommen aus dem Seed (gleiches Seed => gleiches Haus)",
            font=font(14), fill=(110, 90, 70, 255))
    for i, (titel, gx, gy, wnm, seed, form, stock) in enumerate(plans):
        rng = np.random.default_rng(seed)
        var = _waehle_varianten(rng, gx, gy)
        dn = (f"dachg_{wnm}_{gx}x{gy}" if form == "giebel" else f"dach_{gx}x{gy}")
        st = stuecke.get(dn)
        if st is None:
            continue
        ank = anker[dn]
        a = Image.new("RGBA", (pw, ph), (0, 0, 0, 0))
        ox = pw // 2 - (gx - gy) * (TW // 4) - (TW // 2)
        oy = 128 + (4 - min(gx, gy)) * 8
        _zeichne_gebaeude(a, ox, oy, gx, gy, wnm, st, ank, var, tiles, pfosten, stuecke,
                          stockwerke=stock)
        ImageDraw.Draw(a).text((8, ph - 22), f"{titel} · {wnm} · {gx}×{gy} · {form} · "
                                            f"{stock} St. · seed {seed}",
                               font=font(14), fill=(70, 54, 40, 255))
        sheet.alpha_composite(a, (12 + (i % 2) * (pw + 8), 66 + (i // 2) * (ph + 6)))
    sheet.convert("RGB").save(path)
    print(f"OK  {path}", flush=True)


def dachbruecke_part(tf_wand, tf_diel, span=4):
    """Dachbruecke zwischen zwei Turmkoepfen (Doku §7 Schritt E): Dielensteg
    auf Traufhoehe mit steinerner Wehrbruestung an beiden Laengsseiten;
    `span` = Kachelschritte von Turmmauerachse zu Turmmauerachse, der Steg
    reicht je eine halbe Kachel in die Tuerme hinein. Ueberdacht wird er beim
    Aufbau mit einer Giebelkappe ueber dem Torjoch. Anker = Stegmittelpunkt
    (Oberkante). Deterministisch, kein KI-Bild."""
    sx, sy = IWE / 2, IHE / 2                 # Kachelschritt entlang der x-Achse (Q)
    hx, hy = -0.275 * sx, 0.275 * sy          # halbe Stegbreite quer (y-Achse, unten-links)
    bh = 13 * Q                               # Bruestungshoehe
    hl = (span / 2 + 0.5) * sx                # halbe Steglaenge (inkl. halber Kachel je Ende)
    W = int(2 * hl + 2 * abs(hx) + 12 * Q)
    H = int(2 * (span / 2) * sy + bh + 18 * Q)
    cv = np.zeros((H, W, 4), np.float32)
    c = (W / 2, (span / 2) * sy + bh + 9 * Q)  # Stegmitte (Oberkante)
    A = (c[0] - hl + hx, c[1] - (span / 2) * sy + hy)   # vorn-links (Naehe)
    B = (c[0] + hl + hx, c[1] + (span / 2) * sy + hy)
    D = (A[0] - 2 * hx, A[1] - 2 * hy)                 # hinten-links (Ferne)
    C = (B[0] - 2 * hx, B[1] - 2 * hy)
    mal_dach_viereck(cv, D, C, (D[0], D[1] - bh), tf_wand, 0.80)   # hintere Bruestung
    mal_dach_viereck(cv, A, B, D, tf_diel)                          # Dielefeld
    mal_dach_viereck(cv, A, B, (A[0], A[1] - bh), tf_wand, 1.0)    # vordere Bruestung
    im = Image.fromarray(np.clip(cv, 0, 255).astype(np.uint8), "RGBA")
    im = im.resize((max(1, W // Q), max(1, H // Q)), Image.LANCZOS)   # Q -> final
    dr = ImageDraw.Draw(im)                 # helle Tropfkanten auf den Bruestungen
    dr.line([A[0] / Q, (A[1] - bh) / Q, B[0] / Q, (B[1] - bh) / Q],
            fill=(238, 230, 208, 255), width=2)
    dr.line([D[0] / Q, (D[1] - bh) / Q, C[0] / Q, (C[1] - bh) / Q],
            fill=(204, 196, 176, 255), width=2)
    ank = (int(round(c[0] / Q)), int(round(c[1] / Q)))
    return im, ank


def vorschau_burg(stuecke, anker, tiles, wand_tex, path, rohdir):
    """Burg-Baukasten (Doku §7 Schritt E, Iteration 9): Turm, Zinne und Tor aus
    demselben Mauerwerk — Wachturm, Bergfried, Mauerzug und Torhaus mit
    Dachbruecke, prozedural aus dem Teile-Vorrat (kein neues KI-Bild).
    Seed-Regel wie §7 Punkt 2: gleiches Seed => gleiches Bauwerk."""
    if not stuecke or not tiles or not wand_tex:
        return
    burg = next((w for w in wand_tex if f"zinnen_{w}_se" in stuecke), None)
    pyr1, pyr2 = stuecke.get("dach_pyr_1x1"), stuecke.get("dach_pyr_2x2")
    if burg is None or pyr1 is None or pyr2 is None or f"{burg}_sw_tor" not in stuecke:
        return
    dp = os.path.join(rohdir, "boden_dielen.png")
    tf_diel = dach_tex_feld(Image.open(dp)) if os.path.exists(dp) else dach_tex_feld(wand_tex[burg])
    bruecke, br_ank = dachbruecke_part(wand_tex_feld(wand_tex[burg]), tf_diel, span=4)
    dbr = stuecke.get(f"dachg_{burg}_3x1")

    pw, ph = 560, 448
    sheet = Image.new("RGBA", (pw * 2 + 32, ph * 2 + 78), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)
    dr.text((20, 10), "Burg-Baukasten — Turm, Zinne, Tor (Schritt E)",
            font=font(21), fill=(60, 44, 30, 255))
    dr.text((20, 38), "dasselbe Mauerwerk, neue Bauteil-Arten: Torwand, Zinnenkranz, "
                      "Pyramidendach, Dachbruecke — alles prozedural montiert",
            font=font(14), fill=(110, 90, 70, 255))

    def feld(ix, iy, text):
        a = Image.new("RGBA", (pw, ph), (0, 0, 0, 0))
        ImageDraw.Draw(a).text((8, ph - 22), text, font=font(14), fill=(70, 54, 40, 255))
        return a, (12 + ix * (pw + 8), 66 + iy * (ph + 6))

    # 1) Wachturm: 1×1, zwei Stockwerke, Turmhelm, Tuer im EG (Sockel)
    a, pos = feld(0, 0, f"Wachturm · {burg} · 1×1 · 2 St. · Pyramidendach")
    _zeichne_gebaeude(a, pw // 2 - 32, 200, 1, 1, burg, pyr1, anker["dach_pyr_1x1"],
                      {("sw", 0): "tuer"}, tiles, None, stuecke, stockwerke=2)
    sheet.alpha_composite(a, pos)

    # 2) Bergfried: 2×2, drei Stockwerke, Turmhelm, Seed-Streuung der Fenster
    a, pos = feld(1, 0, f"Bergfried · {burg} · 2×2 · 3 St. · Pyramidendach · seed 23")
    _zeichne_gebaeude(a, pw // 2 - 32, 250, 2, 2, burg, pyr2, anker["dach_pyr_2x2"],
                      _waehle_varianten(np.random.default_rng(23), 2, 2), tiles, None, stuecke, stockwerke=3)
    sheet.alpha_composite(a, pos)

    # 3) Mauerzug: 3×1, zwei Stockwerke, Zinnenkranz als Abschluss (kein Dach)
    a, pos = feld(0, 1, f"Mauerzug · {burg} · 3×1 · 2 St. · Zinnenkranz")
    _zeichne_gebaeude(a, pw // 2 - 64, 160, 3, 1, burg, None, None, {}, tiles, None,
                      stuecke, stockwerke=2, zinnen=True)
    sheet.alpha_composite(a, pos)

    # 4) Torhaus: zwei dreigeschossige Flankentuerme, dazwischen ein 3×1-Mauerzug
    #    mit Torwand (mittlere Kerbseite) und Zinnen; die Dachbruecke liegt in
    #    Turmhoehe darueber, ueberdacht vom Giebel ueber dem Torjoch.
    #    Malreihenfolge: hintere Ecke → vorn (Iso-Tiefe)
    a, pos = feld(1, 1, f"Torhaus · {burg} · zwei Türme + Torwand + Dachbrücke")
    ox, oy = pw // 2 - 120, 270
    _zeichne_gebaeude(a, ox, oy, 1, 1, burg, pyr1, anker["dach_pyr_1x1"],
                      {("ne", 0): "fenster"}, tiles, None, stuecke, stockwerke=3)
    _zeichne_gebaeude(a, ox, oy, 3, 1, burg, None, None, {("sw", 1): "tor"},
                      tiles, None, stuecke, stockwerke=2, tx0=1, zinnen=True)
    c = (ox + 96, oy + 80 - 3 * WAND_H)       # Stegmitte auf Traufhoehe der Tuerme
    a.alpha_composite(bruecke, (c[0] - br_ank[0], c[1] - br_ank[1]))
    if dbr is not None:
        ank_r = anker[f"dachg_{burg}_3x1"]
        a.alpha_composite(dbr, (c[0] - ank_r[0], c[1] - 13 - 1 - ank_r[1]))
    _zeichne_gebaeude(a, ox, oy, 1, 1, burg, pyr1, anker["dach_pyr_1x1"],
                      {("se", 0): "tuer"}, tiles, None, stuecke, stockwerke=3, tx0=4)
    sheet.alpha_composite(a, pos)

    sheet.convert("RGB").save(path)
    print(f"OK  {path} (Burg-Baukasten)", flush=True)


def moebelskala(moebel, jobs, key):
    """Pixel-Massstab 1 Bild -> Spiel: Zielhoehe `groesse` (Doku §6.6).
    Zustandspare (zustand_von) skalieren nach dem Basisbild, damit bei
    `Truhe zu -> Truhe auf` der Korper exakt gleich gross bleibt und nur der
    Deckel hoeher wuchert — sonst sieht der Wechsel wie ein other Objekt aus."""
    j = jobs.get(key) or {}
    if j.get("quelle") == "refbild" and j.get("groesse"):
        se = moebel.get(key)            # eigenes Rohbild, eigene Zielhöhe (§6.6)
        return j["groesse"] / se.height if se else 1.0
    bv = j.get("zustand_von")
    bk = bv if bv and moebel.get(bv) else key
    sp = moebel.get(bk)
    if not sp:
        return 1.0
    return (jobs.get(bk, {}).get("groesse") or 26) / sp.height


def vorschau_haus(stuecke, anker, pfosten, tiles, moebel, jobs, path):
    """Haus aus Einzelteilen (UO-Regel): links aussen mit Dach, rechts die
    Innenansicht — betritt der Spieler das Haus, blendet der Client Dach und
    die zwei vorderen Waende aus; dasselbe Raster, kein Kartenwechsel.
    4×4-Raum, Moebel nach Zielhoehe (Doku §6.6)."""
    wname = None
    for n in stuecke:
        m = WAND_RE.match(n)
        if m:
            wname = m.group("w")
            break
    if not wname or ("dachg_4x4" not in stuecke and "dach_4x4" not in stuecke):
        return
    GX = GY = 4
    STOCK = 2                      # Aussenansicht zweistoeckig (Nutzer 15.12.)

    def st(seite, var=""):
        return stuecke.get(f"{wname}_{seite}" + (f"_{var}" if var else "")) or \
               stuecke.get(f"{wname}_{seite}")

    d6 = [(x, y) for x in range(6) for y in range(6)]
    PX = lambda x, y: (x - y) * (TW // 2)
    PY = lambda x, y: (x + y) * (TH // 2)
    pw, ph = 470, 470
    sheet = Image.new("RGBA", (pw * 2 + 32, ph + 66), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)
    dr.text((20, 10), "Haus-Baukasten (Einzelteile, kein Kartenwechsel)", font=font(21),
            fill=(60, 44, 30, 255))
    dr.text((20, 38), "aussen: Dach + Waende sind eigene Teile        innen: Spieler im Haus — "
                      "Dach und vordere Waende ausgeblendet", font=font(14),
            fill=(110, 90, 70, 255))
    ox, oy = pw // 2, 225

    def boden(a, innen):
        for (x, y) in d6:
            bx, by = x - 1, y - 1
            if (bx, by) == (4, 1):
                im = tiles.get("platten")
            elif 0 <= bx < GX and 0 <= by < GY:
                im = (tiles.get("dielen") or tiles.get("platten")) if innen else tiles.get("gras")
            else:
                im = tiles.get("gras")
            if im:
                a.alpha_composite(im, (ox + PX(x, y), oy + PY(x, y)))

    def moebel_setzen(a):
        plan = [((1, 1), "__held__"), ((3, 0), "moebel.regal"), ((0, 0), "moebel.eisenofen"),
                ((2, 1), "moebel.tisch"), ((1, 2), "moebel.stuhl"), ((2, 2), "moebel.stuhl"),
                ((0, 2), "moebel.bett"), ((2, 3), "moebel.truhe_offen"), ((3, 3), "moebel.truhe")]
        for (bx, by), key in sorted(plan, key=lambda z: z[0][0] + z[0][1]):
            x, y = bx + 1, by + 1
            if key == "__held__":
                hx, hy = ox + PX(x, y) + TW // 2, oy + PY(x, y) + TH // 2
                dh = ImageDraw.Draw(a)
                dh.ellipse([hx - 9, hy - 3, hx + 9, hy + 3], fill=(0, 0, 0, 40))
                dh.rounded_rectangle([hx - 4, hy - 18, hx + 4, hy - 3], 3, fill=(176, 60, 52, 255))
                dh.ellipse([hx - 4, hy - 25, hx + 4, hy - 18], fill=(238, 200, 165, 255))
                continue
            sp = moebel.get(key)
            if not sp:
                continue
            sc = moebelskala(moebel, jobs, key)
            t = sp.resize((max(1, round(sp.width * sc)), max(1, round(sp.height * sc))),
                          Image.LANCZOS)
            a.alpha_composite(t, (ox + PX(x, y) + TW // 2 - t.width // 2,
                                  oy + PY(x, y) + TH // 2 - t.height + 3))

    def pfosten_kranz(a, kanten=None, stock=1):
        ecken = _block_ecken(GX, GY)
        for k in range(stock):
            for j, (cx, cy) in enumerate(ecken):
                if kanten and j not in kanten:
                    continue
                if pfosten:
                    a.alpha_composite(pfosten, (ox + cx - 3, oy + cy - WAND_H * (k + 1) - 1))

    # — Panel A: aussen —
    a = Image.new("RGBA", (pw, ph), (0, 0, 0, 0))
    boden(a, innen=False)
    plan = []                          # Rand-Kranz wie _zeichne_gebaeude: je
    for i in range(GY):                # Rautenkante ein Segment an der Kanten-
        plan += [(1, i + 1, "nw", ""),  # ecke (tx,ty), nicht auf der Diagonale
                 (GX, i + 1, "se", "tuer" if i == 1 else "")]
    for i in range(GX):
        plan += [(i + 1, 1, "ne", ""),
                 (i + 1, GY, "sw", "fenster" if i == 2 else "")]
    for (tx, ty, seite, var) in sorted(plan, key=lambda z: (z[0] + z[1])):
        for k in range(STOCK):                  # EG unten, OG darueber
            vv = var if k == 0 else ("fenster" if var == "fenster" else "")
            seg = st(seite, vv)
            if seg:
                a.alpha_composite(seg, (ox + PX(tx, ty), oy + PY(tx, ty) - WAND_H * (k + 1)))
        if var == "tuer":                        # geschlossenes Türblatt im Rahmen (EG)
            tb = stuecke.get(f"tuerblatt_{seite}")
            if tb:
                a.alpha_composite(tb, (ox + PX(tx, ty), oy + PY(tx, ty) - WAND_H))
    pfosten_kranz(a, stock=STOCK)
    dn = next((d for d in (f"dachg_{wname}_4x4", "dachg_4x4", "dach_4x4") if d in stuecke), None)
    dach, ank = stuecke[dn], anker[dn]
    a.alpha_composite(dach, (ox + PX(1, 1) + (GX - GY) * (TW // 4) + TW // 2 - ank[0],
                             oy + PY(1, 1) + (GX + GY) * (TH // 4) - WAND_H * STOCK - ank[1]))
    ImageDraw.Draw(a).text((8, ph - 24), "aussen: 2 Stockwerke, Giebeldach — Tuerblatt schliesst den Rahmen",
                           font=font(14), fill=(70, 54, 40, 255))
    sheet.alpha_composite(a, (12, 60))
    # — Panel B: innen (Spieler im Gebaeude) —
    b = Image.new("RGBA", (pw, ph), (0, 0, 0, 0))
    boden(b, innen=True)
    for i in range(GX):
        for seite, var in (("ne", "fenster" if i == 2 else ""), ("nw", "fenster" if i == 1 else "")):
            seg = st(seite, var)
            if not seg:
                continue
            tx, ty = (i + 1, 1) if seite == "ne" else (1, i + 1)
            b.alpha_composite(seg, (ox + PX(tx, ty), oy + PY(tx, ty) - WAND_H))
    pfosten_kranz(b, kanten={0, 1, 3})
    moebel_setzen(b)
    ImageDraw.Draw(b).text((8, ph - 24), "innen: gleiches Raster — Dach + suedliche Waende aus",
                           font=font(14), fill=(70, 54, 40, 255))
    sheet.alpha_composite(b, (pw + 20, 60))
    sheet.convert("RGB").save(path)
    print(f"OK  {path}", flush=True)


# ── Kultur-Sets: Elfen und Nomaden (Doku §7 Schritt D) ───────────────────────
ELFEN_PLAT_H = 84          # Plattformhoehe aller Baumhuetten (eine Welt, ein Wert)


def _kultur_sockel(a, tiles, material, fx, fy, x0, y0):
    for sy in range(fy):
        for sx in range(fx):
            t = tiles.get(material)
            if t:
                a.alpha_composite(t, (x0 + (sx - sy) * (TW // 2),
                                      y0 + (sx + sy) * (TH // 2)))


def _kultur_setze(a, sp, j, sx, sy, x0, y0, hoehe=None):
    """Sprite unten-Mitte auf Kachelmitte (wie vorschau_karte)."""
    t = sp
    h = hoehe or spritehoehe(j)
    sc = h / sp.height
    t = sp.resize((max(1, round(sp.width * sc)), h), Image.LANCZOS)
    px = x0 + (sx - sy) * (TW // 2) + TW // 2
    py = y0 + (sx + sy) * (TH // 2) + TH
    return (sx + sy, int(px) - t.width // 2, int(py) - t.height + 4, t)


def _seilbruecke(a, p, q, yplatte):
    """Bohlenweg mit Seillaennen zwischen Plattformankern p,q
    (Bildschirmkoordinaten, gleiche Hoehe => yplatte)."""
    dx, dy = q[0] - p[0], q[1] - p[1]
    laenge = math.hypot(dx, dy)
    if laenge < 12:
        return
    dr = ImageDraw.Draw(a)
    n = int(laenge)
    ux, uy = dx / laenge, dy / laenge
    def linie(t, dy_):
        return (p[0] + dx * t, p[1] + dy * t + yplatte + dy_)
    # Pfosten
    for s in (0.0, 0.5, 1.0):
        x, y = linie(s, 0)
        dr.line([x, y - 2, x, y - 16], fill=(96, 68, 40, 255), width=2)
    # Seile (mit Durchhang)
    for oben in (-15, -13):
        pts = []
        for i in range(n + 1):
            t = i / n
            sag = 7.0 * math.sin(math.pi * t)
            x, y = linie(t, oben + sag)
            pts.append((x, y))
        dr.line(pts, fill=(120, 96, 60, 220), width=1)
    # Bohlenweg
    pts = [linie(i / n, 0) for i in range(n + 1)]
    dr.line(pts, fill=(70, 48, 28, 255), width=7)
    dr.line([linie(i / n, -0.5) for i in range(n + 1)], fill=(152, 112, 70, 255), width=4)
    for i in range(0, n + 1, 6):               # Bohlenfougen quer
        t = i / laenge
        if t > 1:
            break
        x, y = linie(t, 0)
        dr.line([x - uy * 3, y + ux * 3, x + uy * 3, y - ux * 3],
                fill=(92, 62, 36, 255), width=1)


def _panel_elfendorf(seed, sprites, tiles, jobs, pw, ph):
    """Elendorf aus Seed-Positionen (Doku §7 Schritt D, Ausbau Iteration 12):
    drei Bäume mit Mindestabstand, Huette oder Speicher auf konstanter
    ELFEN_PLAT_H, Wurzelanstieg als Zugang am Stamm, Seilbruecken zwischen
    nahen Plattformen. Gleiches Seed => gleiches Dorf. Deterministisch."""
    a = Image.new("RGBA", (pw, ph), (0, 0, 0, 0))
    x0, y0 = pw // 2 - (6 - 5) * (TW // 4) - TW // 2, 150
    _kultur_sockel(a, tiles, "gras", 6, 5, x0, y0)
    rng = np.random.default_rng(seed_von(f"elfendorf:{seed}"))
    baum = sprites["flora.elfenbaum"]
    huette = sprites.get("gebaeude.elfenhuette")
    speicher = sprites.get("gebaeude.elfenspeicher")
    klettern = sprites.get("gegenstand.wurzelanstieg")
    kand = [(1, 1), (1, 4), (4, 2), (2, 3), (4, 0), (0, 2), (3, 4), (5, 1), (5, 3)]
    rng.shuffle(kand)
    baeume = []
    for abstand in (3, 2):                    # grosszuegig versuchen, sonst naher
        baeume = []
        for z in kand:
            if len(baeume) == 3:
                break
            if all(abs(z[0] - b[0]) + abs(z[1] - b[1]) >= abstand for b in baeume):
                baeume.append(z)
        if len(baeume) == 3:
            break
    baeume = sorted(baeume)
    typen = ["huette"]                        # erste Baumstelle bleibt die Wohnhuette
    for _ in baeume[1:]:
        typen.append("speicher" if speicher and rng.random() < 0.5 else "huette")
    ein = []
    for (sx, sy) in baeume:
        ein.append(_kultur_setze(a, baum, jobs["flora.elfenbaum"], sx, sy, x0, y0,
                                 hoehe=int(200 * rng.uniform(0.92, 1.08))))
    for _, px, py, t in sorted(ein):
        a.alpha_composite(t, (px, py))
    plat = []                                 # Plattform-Anker fuer die Bruecken
    for (sx, sy), typ in zip(baeume, typen):
        ax = x0 + (sx - sy) * (TW // 2) + TW // 2
        ay = y0 + (sx + sy) * (TH // 2) + TH
        sp = speicher if typ == "speicher" else huette
        hh = 76 if typ == "speicher" else 96
        if sp:
            sc = hh / sp.height
            t = sp.resize((max(1, round(sp.width * sc)), hh), Image.LANCZOS)
            a.alpha_composite(t, (int(ax - t.width / 2), int(ay - ELFEN_PLAT_H - hh + 4)))
        plat.append((ax, ay - ELFEN_PLAT_H + 4, sx, sy))
        if klettern:                          # Zugang: Wurzelstufen bis an die Plattform
            hh = ELFEN_PLAT_H + 14
            sc = hh / klettern.height
            t = klettern.resize((max(1, round(klettern.width * sc)), hh), Image.LANCZOS)
            a.alpha_composite(t, (int(ax - t.width / 2 - 4), int(ay + 12 - hh)))
    paare = sorted((abs(p[2] - q[2]) + abs(p[3] - q[3]), i, j)
                   for i, p in enumerate(plat) for j, q in enumerate(plat) if i < j)
    for d, i, j in paare[:2]:                 # bis zu zwei Bruecken, die naechsten Paare
        if d > 4:
            continue
        p, q = plat[i], plat[j]
        dx = q[0] - p[0]
        _seilbruecke(a, (p[0] + dx * 0.16, p[1]), (q[0] - dx * 0.16, q[1]), 0)
    return a


def _panel_nomadenlager(seed, sprites, tiles, jobs, pw, ph):
    """Nomadenlager aus Seed-Positionen (Doku §7 Schritt D: "das Lager entsteht
    prozedural aus Seed-Positionen", Ausbau Iteration 12): Lagerfeuer in der
    Mitte, Zelte in besetzten Ringen darum (Jurte innen, Firstzelte mittlere
    Ringhaelfte, Kegzelte Rand), Fass dazwischen. Gleiches Seed => gleiches
    Lager. Deterministisch."""
    b = Image.new("RGBA", (pw, ph), (0, 0, 0, 0))
    x0, y0 = pw // 2 - (7 - 5) * (TW // 4) - TW // 2, 180
    _kultur_sockel(b, tiles, "sand", 7, 5, x0, y0)
    rng = np.random.default_rng(seed_von(f"nomaden:{seed}"))
    FX, FY = 7, 5
    feuer = [(3, 2), (2, 2), (4, 2), (3, 1)][int(rng.integers(4))]
    innen, mitte, aussen = [], [], []
    for sy in range(FY):
        for sx in range(FX):
            d = max(abs(sx - feuer[0]), abs(sy - feuer[1]))
            if d == 1:
                innen.append((sx, sy))
            elif d == 2:
                mitte.append((sx, sy))
            elif d == 3:
                aussen.append((sx, sy))
    for lst in (innen, mitte, aussen):
        rng.shuffle(lst)
    belegt = {feuer}
    ein = []
    if "gegenstand.lagerfeuer" in sprites:
        ein.append(_kultur_setze(b, sprites["gegenstand.lagerfeuer"],
                                 jobs["gegenstand.lagerfeuer"], *feuer, x0, y0))

    def setzen(nm, zellen, n):
        k = 0
        for z in zellen:
            if k == n or len(belegt) >= FX * FY - 6:
                break
            if z in belegt or nm not in sprites:
                continue
            ein.append(_kultur_setze(b, sprites[nm], jobs[nm], z[0], z[1], x0, y0))
            belegt.add(z)
            k += 1

    setzen("gegenstand.zelt_gross", innen + mitte, 1)
    setzen("gegenstand.zelt_mittel", mitte + aussen, 2)
    setzen("gegenstand.zelt_klein", aussen + mitte, 2)
    for z in mitte:                           # Fass: erste freie mittlere Stelle
        if z not in belegt and "gegenstand.fass" in sprites:
            ein.append(_kultur_setze(b, sprites["gegenstand.fass"],
                                     jobs["gegenstand.fass"], z[0], z[1], x0, y0))
            break
    for _, px, py, t in sorted(ein):
        b.alpha_composite(t, (px, py))
    return b


def vorschau_kulturen(sprites, tiles, jobs, path):
    """Kultur-Sets (Doku §7 Schritt D + Ausbau Iteration 12): vier Panels im
    2x2-Raster — zwei Elendorf (Plattform-Huetten + Speicher + Wurzelanstieg-
    Zugang + Seilbruecken) und zwei Nomadenlager (Zeltringe ums Feuer) — die
    Layouts kommen aus dem Seed: gleiches Seed => gleiches Dorf. Kein neuer
    Bauteil-Typ, nur Sets aus bestehenden Klassen."""
    hat_elfen = "flora.elfenbaum" in sprites and "gebaeude.elfenhuette" in sprites
    zelte = [k for k in ("gegenstand.zelt_klein", "gegenstand.zelt_mittel",
                         "gegenstand.zelt_gross", "gegenstand.lagerfeuer")
             if k in sprites]
    if not (hat_elfen or zelte):
        return
    pw, ph = 480, 430
    panels = []
    if hat_elfen:
        for s in (3, 8):
            p = _panel_elfendorf(s, sprites, tiles, jobs, pw, ph)
            ImageDraw.Draw(p).text((8, ph - 22),
                                   f"Elendorf · seed {s} — Plattform-Huetten, "
                                   f"Speicher, Zugang, Bruecken",
                                   font=font(14), fill=(70, 54, 40, 255))
            panels.append(p)
    if zelte:
        for s in (5, 21):
            p = _panel_nomadenlager(s, sprites, tiles, jobs, pw, ph)
            ImageDraw.Draw(p).text((8, ph - 22), f"Nomadenlager · seed {s}",
                                   font=font(14), fill=(70, 54, 40, 255))
            panels.append(p)
    nrow = (len(panels) + 1) // 2
    sheet = Image.new("RGBA", (pw * 2 + 34, 66 + nrow * (ph + 10) + 12), (*PARCH, 255))
    dr = ImageDraw.Draw(sheet)
    dr.text((20, 10), "Kultur-Sets — Elfen im Wald, Nomaden in der Steppe",
            font=font(21), fill=(60, 44, 30, 255))
    dr.text((20, 38), "Layouts aus dem Seed: gleiches Seed => gleiches Dorf (Doku §7 D, Ausbau)",
            font=font(14), fill=(110, 90, 70, 255))
    for i, p in enumerate(panels):
        sheet.alpha_composite(p, (12 + (i % 2) * (pw + 10), 66 + (i // 2) * (ph + 10)))
    sheet.convert("RGB").save(path)
    print(f"OK  {path} (Kultur-Sets)", flush=True)


def _objekte_atlas_block(repo):
    """Objekt-Atlas-Block der Handreichung (§7 Schritt I, Schnitt II,
    Iteration 15): Pfad + MD5 von PNG und Manifest plus die Motive, die
    der Client braucht (Blockregion, Endgroesse, Grundriss, Klasse).
    Fehlt die Auslieferung, antwortet ein Hinweis-Block — der Client
    laesst dann die Deko-Ebene weg. Byte-deterministisch: die
    Manifest-Reihenfolge bleibt, wie die Datei sie fuehrt."""
    def md5(p):
        return (hashlib.md5(open(p, "rb").read()).hexdigest()
                if os.path.exists(p) else "")
    jsonp = os.path.join(repo, "testclient", "art", "sprites",
                         "2026-12-17_objekte", "iso_objekte_atlas.json")
    pngp = os.path.join(os.path.dirname(jsonp), "iso_objekte_atlas.png")
    rel = "testclient/art/sprites/2026-12-17_objekte/"
    if not os.path.exists(jsonp):
        return OrderedDict([("hinweis", "Auslieferung fehlt — keine Deko-Ebene")])
    with open(jsonp, encoding="utf-8") as f:
        man = json.load(f)
    return OrderedDict([
        ("datei", rel + "iso_objekte_atlas.png"),
        ("md5", md5(pngp)),
        ("manifest", OrderedDict([("datei", rel + "iso_objekte_atlas.json"),
                                  ("md5", md5(jsonp))])),
        ("zelle", list(man["zelle"])),
        ("anker", man["anker"]),
        ("hinweis", "Endgroessen-Atlas der Objekt-Auslieferung 17.12. "
                    "(Doku §7 Schritt I, Schnitt II); Region je Motiv = "
                    "block [x, y, breite, hoehe], Zeichenroehe = "
                    "zeichnung, Anker unten-mitte auf der Standkachel. "
                    "Der Client prueft beide MD5 und laesst die Ebene bei "
                    "Abweichung weg; eine neue Auslieferung ersetzt den "
                    "Block (Uebergabe-Protokoll, Abnahme Punkt P)."),
        ("objekte", [OrderedDict([
            ("name", n),
            ("block", [m["x"], m["y"], m["breite"], m["hoehe"]]),
            ("zeichnung", list(m["zeichnung"])),
            ("feld", list(m["feld"])),
            ("klasse", m["klasse"]),
        ]) for n, m in man["objekte"].items()]),
    ])


def export_handreichung(bioms, a_out, path):
    """Server-/Client-Handreichung (§7 Schritt H, Iteration 13): Biome-Tabelle
    aus den [biom.*]-Abschnitten + Raummaß-Vertrag + Ableitungs-Formel +
    MD5 der Auslieferungen. Der Realm bettet diese Datei ein
    (content/world/biome_andora.json), der L13-Client liest dieselbe —
    ein Export, zwei Verbraucher. Byte-deterministisch (feste Reihenfolge)."""

    def md5(p):
        return (hashlib.md5(open(p, "rb").read()).hexdigest()
                if os.path.exists(p) else "")

    bi = OrderedDict()
    for key, b in bioms.items():
        arten = (["seen", "kueste", "fluss"] if b["generator"] == "karten"
                 else ["hof"])
        e = OrderedDict([
            ("generator", b["generator"]),
            ("arten", arten),
            ("materialien", list(b["materialien"])),
            ("wasser", b["wasser"]),
            ("strand", b["strand"]),
            ("pegel", b["pegel"]),
            ("strand_breite", b["strand_breite"]),
            ("skala", b["skala"]),
            ("oktaven", b["oktaven"]),
            ("kurve", b["kurve"]),
            ("deko", list(b["deko"])),
            ("deko_dichte", b["deko_dichte"]),
        ])
        if b["generator"] == "hoehlen":
            e["schritte"] = b["schritte"]
            e["hallen"] = b["hallen"]
            e["eigendeko"] = b["eigendeko"]
        bi[b["name"]] = e
    repo = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                        "..", ".."))
    atlas = os.path.join(a_out, "iso_atlas.png")
    objektp = os.path.join(repo, "testclient", "art", "sprites",
                           "2026-12-17_objekte", "iso_objekte_atlas.json")
    doc = OrderedDict([
        ("version", 2),
        ("herkunft", "tilefabrik iteration 15"),
        ("vertrag", OrderedDict([
            ("section", OrderedDict([("w", 12), ("h", 10)])),
            ("tile_m", 2.0),
            ("einstieg_radius", 2),
            ("sm64", "z = x + 0x9E3779B97F4A7C15; "
                     "z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9; "
                     "z = (z ^ (z >> 27)) * 0x94D049BB133111EB; "
                     "sm64 = z ^ (z >> 31)  (u64, wrap-around)"),
            ("ableitung", "h = sm64(world_seed + i * 0x9E3779B97F4A7C15 + "
                          "j * 0xC2B2AE3D27D4EB4F); "
                          "biom = karten_biome nach Key sortiert [h mod K]; "
                          "art = biom.arten[(h >> 32) mod len(arten)]; "
                          "abschnitts_seed = sm64(h ^ 0xD1B54A32D192ED03) "
                          "& 0x1FFFFFFFFFFFFF (53 Bit, JSON-double-sicher); "
                          "i, j als u64 (two's complement)"),
            ("hinweis", "realm sendet die abgeleiteten Tupel in S2C 29 WORLD; "
                        "Kachelfelder: karten_generator/hoehlen_generator "
                        "bleiben normative Referenz im Werkzeug (Client L13)"),
        ])),
        ("biome", bi),
        ("rang", OrderedDict(sorted(RANG.items()))),
        ("terrain_atlas", OrderedDict([
            ("datei", "testclient/art/tileset/iso/2026-12-16_terrain/"
                      "iso_atlas.png"),
            ("md5", md5(os.path.join(repo, "testclient", "art", "tileset",
                                     "iso", "2026-12-16_terrain",
                                     "iso_atlas.png"))),
            ("hinweis", "Block-1-Auslieferung 16.12. (Doku §7 Schritt I); "
                        "Atlas = Kachelnamen alphabetisch sortiert, je 64 px "
                        "+ 2 px Steg, Zeilenhoehe 72; Region y = 8 bei "
                        "Rasterhoehe 32, sonst 4. Client prueft die MD5 und "
                        "faellt bei Abweichung auf Platzhalter zurueck; eine "
                        "neue Auslieferung ersetzt diesen Block (Punkt P)."),
            ("kacheln", [OrderedDict([("name", n), ("raster", [64, h])])
                         for n, h in TERRAIN_ATLAS_B1]),
        ])),
        ("objekte_atlas", _objekte_atlas_block(repo)),
        ("auslieferung", OrderedDict([
            ("iso_atlas", OrderedDict([("datei", "iso_atlas.png"),
                                       ("md5", md5(atlas))])),
            ("objekte_atlas", OrderedDict([
                ("datei", "testclient/art/sprites/2026-12-17_objekte/"
                          "iso_objekte_atlas.json"),
                ("md5", md5(objektp))])),
        ])),
    ])
    with open(path, "w", encoding="utf-8") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(f"OK  {path} (Handreichung, {len(bi)} Biome)", flush=True)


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

    server, jobs, bioms = load_spec(a.spec)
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

    ok = refbild_abgleich(jobs, rohdir) and ok
    boden_jobs = OrderedDict((k, j) for k, j in jobs.items() if j["klasse"] == "boden")
    tiles, qf = build_boden(rohdir, boden_jobs, a.out) if boden_jobs else ({}, {})
    bauteil_jobs = OrderedDict((k, j) for k, j in jobs.items() if j["klasse"] == "bauteil")
    stuecke = anker = pfosten = None
    wand_tex = dach_tex = None
    if bauteil_jobs:
        stuecke, anker, wand_tex, dach_tex, pfosten = build_bauteile(rohdir, bauteil_jobs, a.out)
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
    figuren = build_sprites(rohdir, a.out,
                            OrderedDict((k, j) for k, j in jobs.items()
                                        if j["klasse"] == "figur"),
                            "figuren", None)
    for key, j in jobs.items():            # Figuren-Spiegelbilder (§5 Schritt 9)
        if j["klasse"] != "figur" or j.get("zustand_bau") != "spiegel":
            continue
        bf = figuren.get(j.get("zustand_von", ""))
        if bf is None:
            bp = os.path.join(a.out, "figuren",
                              j.get("zustand_von", "").split(".", 1)[-1] + ".png")
            bf = Image.open(bp).convert("RGBA") if os.path.exists(bp) else None
        if bf is None:
            print(f"WARN  {key}: Basis-Figur fehlt — Spiegelbild uebersprungen",
                  flush=True)
            continue
        sp = bf.transpose(Image.FLIP_LEFT_RIGHT)
        od = os.path.join(a.out, "figuren")
        os.makedirs(od, exist_ok=True)
        sp.save(os.path.join(od, j["name"] + ".png"))
        figuren[key] = sp
        print(f"OK  figuren/{j['name']}.png (gespiegeltes Bild von "
              f"{j['zustand_von']})", flush=True)
    figuren = OrderedDict((k, v) for k, v in figuren.items() if k in jobs)
    moebel = build_sprites(rohdir, a.out,
                           OrderedDict((k, j) for k, j in jobs.items()
                                       if j["klasse"] == "moebel" and not j.get("zustand_bau")),
                           "moebel", None, sockel=True)
    for key, j in jobs.items():            # geometrische Folgezustände (§6.5)
        if j["klasse"] != "moebel" or not j.get("zustand_bau"):
            continue
        bf = moebel.get(j.get("zustand_von", ""))
        if bf is None:
            print(f"WARN  {key}: Basis-Moebel fehlt — Folgezustand uebersprungen", flush=True)
            continue
        sp = zudeckeln(bf) if j["zustand_bau"] == "zudeckeln" else bf
        od = os.path.join(a.out, "moebel")
        os.makedirs(od, exist_ok=True)
        sp.save(os.path.join(od, key.split(".", 1)[1] + ".png"))
        moebel[key] = sp
        print(f"OK  moebel/{key.split('.', 1)[1]}.png (geometrisch: {j['zustand_bau']})",
              flush=True)
    if sprites:
        vorschau_sprites(sprites, jobs, os.path.join(a.out, "vorschau_sprites.png"))
        if tiles:
            vorschau_karte(tiles, qf, sprites, jobs, os.path.join(a.out, "vorschau_karte.png"))
    if icons:
        icon_sheet(icons, os.path.join(a.out, "icon_atlas.png"),
                   os.path.join(a.out, "icon_atlas.json"))
        vorschau_icons(icons, os.path.join(a.out, "vorschau_icons.png"))
    if figuren:
        figur_sheet(figuren, jobs, os.path.join(a.out, "figur_atlas.png"),
                    os.path.join(a.out, "figur_atlas.json"))
        vorschau_figuren(figuren, jobs, os.path.join(a.out, "vorschau_figuren.png"))
    if stuecke and tiles:
        vorschau_bauwerke(stuecke, anker, tiles, wand_tex, dach_tex, pfosten,
                          os.path.join(a.out, "vorschau_bauwerke.png"))
        vorschau_burg(stuecke, anker, tiles, wand_tex,
                      os.path.join(a.out, "vorschau_burg.png"), rohdir)
        vorschau_haus(stuecke, anker, pfosten, tiles, moebel, jobs,
                      os.path.join(a.out, "vorschau_haus.png"))
    vorschau_kulturen(sprites, tiles, jobs, os.path.join(a.out, "vorschau_kulturen.png"))
    if tiles and bioms:
        vorschau_generatoren(tiles, qf, sprites or {}, jobs, bioms,
                             os.path.join(a.out, "vorschau_generatoren.png"))
        vorschau_hoehlen(tiles, qf, jobs, bioms,
                         os.path.join(a.out, "vorschau_hoehlen.png"), rohdir)
        export_handreichung(bioms, a.out,
                            os.path.join(a.out, "handreichung_andora.json"))
    print("TILEFABRIK_FERTIG", flush=True)
    sys.exit(0 if ok else 2)


if __name__ == "__main__":
    main()
