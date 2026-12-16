#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""ComfyUI: Haus-/Objekt-Sprites im Iso-3/4-Ansicht-Stil (weisser Hintergrund)."""
import json, urllib.request, urllib.parse, time, os, sys

SERVER = "http://192.168.1.65:8188"
OUTDIR = "/tmp/opencode/tileset_src"
os.makedirs(OUTDIR, exist_ok=True)

NEG = ("border, frame, vignette, text, watermark, signature, logo, people, human, 3d render, "
       "photograph, dark, night, blur, lowres, worst quality, gradient edge, ui, "
       "ground, shadow on background, multiple buildings, scenery background")

COMMON = ("hand drawn anime game sprite style, thick ink outline, watercolor coloring, "
          "isometric three-quarter view showing front wall and one side wall, "
          "even soft daylight, isolated on pure white background, no ground, no shadow, "
          "no other objects, whole object visible, centered")

JOBS = [
    {"name": "house_cottage", "w": 1024, "h": 1024, "seed": 9101,
     "pos": "one single small cozy fantasy cottage house, steep brown thatched roof, warm beige plaster walls, "
            "wooden door, two small windows with flower boxes, chimney, " + COMMON},
    {"name": "house_tavern", "w": 1024, "h": 1024, "seed": 9102,
     "pos": "one single two storey fantasy tavern house, dark red tile roof, timber framed cream walls, "
            "upper floor overhang, hanging sign board, several lattice windows, " + COMMON},
    {"name": "house_stone", "w": 1024, "h": 1024, "seed": 9103,
     "pos": "one single small grey stone cottage with slate roof, moss on roof edges, arched wooden door, "
            "tiny round window, sturdy build, " + COMMON},
    {"name": "stall_market", "w": 1024, "h": 1024, "seed": 9104,
     "pos": "one single market stall with striped red and cream awning canopy, wooden counter and shelves "
            "with crates of fruit, open front sides, " + COMMON},
]

def build_wf(j):
    return {
        "1": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "animagineXLV31_v31.safetensors"}},
        "2": {"class_type": "CLIPTextEncode", "inputs": {"text": j["pos"], "clip": ["1", 1]}},
        "3": {"class_type": "CLIPTextEncode", "inputs": {"text": NEG, "clip": ["1", 1]}},
        "4": {"class_type": "EmptyLatentImage", "inputs": {"width": j["w"], "height": j["h"], "batch_size": 1}},
        "5": {"class_type": "KSampler", "inputs": {
            "seed": j["seed"], "steps": 28, "cfg": 7.0,
            "sampler_name": "dpmpp_2m", "scheduler": "karras", "denoise": 1.0,
            "model": ["1", 0], "positive": ["2", 0], "negative": ["3", 0], "latent_image": ["4", 0]}},
        "6": {"class_type": "VAEDecode", "inputs": {"samples": ["5", 0], "vae": ["1", 2]}},
        "7": {"class_type": "SaveImage", "inputs": {"images": ["6", 0], "filename_prefix": "pimmo/tileset/" + j["name"]}},
    }

def post(wf):
    data = json.dumps({"prompt": wf}).encode()
    req = urllib.request.Request(SERVER + "/prompt", data=data, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)["prompt_id"]

def history(pid):
    with urllib.request.urlopen(SERVER + "/history/" + pid, timeout=30) as r:
        return json.load(r).get(pid)

def download(im, dest):
    q = urllib.parse.urlencode({"filename": im["filename"], "subfolder": im.get("subfolder", ""), "type": "output"})
    with urllib.request.urlopen(SERVER + "/view?" + q, timeout=60) as r:
        with open(dest, "wb") as f:
            f.write(r.read())

pend = {}
for j in JOBS:
    pid = post(build_wf(j))
    pend[pid] = j["name"]
    print("queued", j["name"], pid, flush=True)

deadline = time.time() + 1200
while pend and time.time() < deadline:
    time.sleep(5)
    for pid, name in list(pend.items()):
        h = history(pid)
        if not h:
            continue
        if (h.get("status") or {}).get("status_str") == "error":
            print("FEHLER", name, flush=True); del pend[pid]; continue
        imgs = [im for nd in h.get("outputs", {}).values() for im in nd.get("images", []) if im.get("type") == "output"]
        if imgs:
            dest = os.path.join(OUTDIR, name + ".png")
            download(imgs[0], dest)
            print("OK", dest, flush=True)
            del pend[pid]
        elif (h.get("status") or {}).get("completed"):
            print("KEIN BILD", name, flush=True); del pend[pid]

if pend:
    print("TIMEOUT", list(pend.values()), flush=True); sys.exit(2)
print("HOUSES_FERTIG", flush=True)
