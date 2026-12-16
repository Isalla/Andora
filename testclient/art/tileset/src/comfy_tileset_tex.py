#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""ComfyUI: kachelbare Basis-Texturen + Baum-Sprites fuer das 64px-Anime-Tileset."""
import json, urllib.request, urllib.parse, time, os, sys

SERVER = "http://192.168.1.65:8188"
OUTDIR = "/tmp/opencode/tileset_src"
os.makedirs(OUTDIR, exist_ok=True)

NEG = ("border, frame, vignette, text, watermark, signature, logo, people, human, 3d render, "
       "photograph, dark, night, blur, lowres, worst quality, seam visible, gradient edge, ui")

JOBS = [
    {"name": "grass", "w": 1024, "h": 1024, "seed": 9001,
     "pos": "seamless tileable repeating texture, straight top-down view, lush green grass meadow, "
            "hand drawn anime game style, watercolor and ink, short leaf brush strokes, a few tiny pale flowers, "
            "even soft daylight, flat lighting, filling entire frame, no border, no objects"},
    {"name": "dirt", "w": 1024, "h": 1024, "seed": 9002,
     "pos": "seamless tileable repeating texture, straight top-down view, packed tan dirt path ground, "
            "small pebbles and grains, hand drawn anime game style, watercolor and ink, "
            "even soft daylight, filling entire frame, no border, no objects"},
    {"name": "rock", "w": 1024, "h": 1024, "seed": 9003,
     "pos": "seamless tileable repeating texture, side view of layered grey stone cliff rock face, "
            "horizontal cracks, subtle moss at top, hand drawn anime game style, watercolor and ink, "
            "even daylight, filling entire frame, no border"},
    {"name": "water", "w": 1024, "h": 1024, "seed": 9004,
     "pos": "seamless tileable repeating texture, straight top-down view, clear blue pond water, "
            "gentle ripple lines, a few small lily pads, hand drawn anime game style, watercolor, "
            "even daylight, filling entire frame, no border"},
    {"name": "tree_oak", "w": 1024, "h": 1024, "seed": 9005,
     "pos": "one single fantasy oak tree, full tree with trunk and roots at bottom, round lush green canopy, "
            "hand drawn anime game sprite style, thick ink outline, watercolor coloring, centered, "
            "isolated on pure white background, no ground, no shadow, no other objects, whole tree visible"},
    {"name": "tree_pine", "w": 1024, "h": 1024, "seed": 9006,
     "pos": "one single pine conifer tree, full tree with trunk at bottom, tall layered dark green crown, "
            "hand drawn anime game sprite style, thick ink outline, watercolor coloring, centered, "
            "isolated on pure white background, no ground, no shadow, no other objects, whole tree visible"},
    {"name": "tree_oak2", "w": 1024, "h": 1024, "seed": 9007,
     "pos": "one single small birch tree, full tree with slim pale trunk, light yellow-green leafy crown, "
            "hand drawn anime game sprite style, thick ink outline, watercolor coloring, centered, "
            "isolated on pure white background, no ground, no shadow, no other objects, whole tree visible"},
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

deadline = time.time() + 900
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
print("TEX_FERTIG", flush=True)
