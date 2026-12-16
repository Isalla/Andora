#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Texturen nachverbessern: rock (grau!), water (mustergleich), grass (keine Insekten)."""
import json, urllib.request, urllib.parse, time, os, sys

SERVER = "http://192.168.1.65:8188"
OUTDIR = "/tmp/opencode/tileset_src"
NEG = ("border, frame, vignette, text, watermark, people, animal, animals, bird, fish, duck, insect, butterfly, bee, "
       "3d render, photograph, dark, blur, lowres, worst quality, central focal point, large object")
JOBS = [
    {"name": "grass", "seed": 9201,
     "pos": "(grass texture:1.3), straight top-down view, flat uniform light green meadow grass, "
            "short dark green leaf brush strokes all over, sparse tiny pale flower dots, "
            "hand drawn anime game style, watercolor and ink, flat even lighting, simple repeating look, "
            "consistent color, no shading gradient, no border"},
    {"name": "rock", "seed": 9202,
     "pos": "(stone wall texture:1.2), side view, grey rock cliff face, horizontal layered stones, "
            "dark cracks between rocks, muted cool grey palette, "
            "hand drawn anime game style, watercolor and ink, flat even lighting, uniform all-over, no border, "
            "no green, no vegetation"},
    {"name": "water", "seed": 9203,
     "pos": "(water texture:1.3), straight top-down view of a calm blue pond, mid blue water, "
            "thin light blue ripple arcs spread evenly all over, simple uniform pattern, "
            "hand drawn anime game style, watercolor and ink, flat lighting, no border, "
            "no lily pads, no flowers, no animals, no splashes"},
]

def build_wf(j):
    return {
        "1": {"class_type": "CheckpointLoaderSimple", "inputs": {"ckpt_name": "animagineXLV31_v31.safetensors"}},
        "2": {"class_type": "CLIPTextEncode", "inputs": {"text": j["pos"], "clip": ["1", 1]}},
        "3": {"class_type": "CLIPTextEncode", "inputs": {"text": NEG, "clip": ["1", 1]}},
        "4": {"class_type": "EmptyLatentImage", "inputs": {"width": 1024, "height": 1024, "batch_size": 1}},
        "5": {"class_type": "KSampler", "inputs": {
            "seed": j["seed"], "steps": 28, "cfg": 7.0,
            "sampler_name": "dpmpp_2m", "scheduler": "karras", "denoise": 1.0,
            "model": ["1", 0], "positive": ["2", 0], "negative": ["3", 0], "latent_image": ["4", 0]}},
        "6": {"class_type": "VAEDecode", "inputs": {"samples": ["5", 0], "vae": ["1", 2]}},
        "7": {"class_type": "SaveImage", "inputs": {"images": ["6", 0], "filename_prefix": "pimmo/tileset/fix_" + j["name"]}},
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
    pend[post(build_wf(j))] = j["name"]
    print("queued", j["name"], flush=True)

deadline = time.time() + 560
while pend and time.time() < deadline:
    time.sleep(5)
    for pid, name in list(pend.items()):
        h = history(pid)
        if not h:
            continue
        imgs = [im for nd in h.get("outputs", {}).values() for im in nd.get("images", []) if im.get("type") == "output"]
        if imgs:
            download(imgs[0], os.path.join(OUTDIR, name + ".png"))  # ueberschreibt die Vorlage
            print("OK ueberschrieben:", name, flush=True)
            del pend[pid]

if pend:
    print("TIMEOUT", list(pend.values()), flush=True); sys.exit(2)
print("FIX_FERTIG", flush=True)
