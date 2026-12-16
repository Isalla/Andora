# STATUS Art-Arbeiten „Andora-Dorf" (Tileset / ComfyUI) – Stand 12.11.2026

Zweck dieser Datei: später exakt nachvollziehen können, **was schon vorhanden
und lauffähig ist** und **was noch offen ist**. Die Detail-Legenden zu den
Kacheln selbst stehen in `README.md` (gleicher Ordner).

Wichtig (Stand 12.11.): `/testclient/` stand in der `.gitignore` → **alle hier
dokumentierten Dateien waren NICHT versioniert.**
**Erledigt 16.12.2026:** Nutzerentscheidung „Artefakte ins Repo"
(`docs/Assetplanung_Testszene.md` §5 D) — die Regel ist jetzt `/testclient/*`
mit Ausnahme `!/testclient/art`, dieser Ordner ist versioniert. Der
Client-Code daneben (`testclient/*.gd`) bleibt weiterhin draußen.

---

## 0. Feste Entscheidungen

1. **Zielhardware:** Raspberry Pi 3–5. Projekt bleibt **Godot 3 + GLES2**
   (Godot 4 läuft nicht auf dem Pi 3).
2. **Raster:** Iso endgültig **64×32** (vom Nutzer nach Vergleich in
   `preview.html` so beschlossen – 32×16 wirkte zu kantig). Top-Down bleibt
   **64×64**. Die 32px-Bausätze in `small32/` bleiben als Archiv/Fallback.
3. **Wege/Teiche:** Blob-47-System („3x3 minimal"), weil Malen statt
   Kachel-Auswahl.
4. **Performance-Hebel auf dem Pi 3:** kleiner interner Viewport
   (480×270–640×360, Integer-Stretch) + `TileMap`/Custom-Draw statt
   `_draw()`-Vektorfläche; Texturspeicher ist dank ETC1 irrelevant.
5. **Iso-Rendering unter Godot 3:** kein eingebautes Iso-TileMap (kommt erst
   in Godot 4.3) → eigenes Zeichnen (`draw_texture_rect`,
   `px=(x−y)·32, py=(x+y)·16`, Sortierung `x+y` aufsteigend) wie in
   `preview.html` demonstriert.

---

## 1. Was vorhanden ist (FERTIG und geprüft)

### 1.1 Arbeitsweise (Grundsatzentscheidung, bewährt)
Diffusionsmodelle können keine fugenlosen Autotile in *einem* Bild erzeugen.
Deshalb:
1. **ComfyUI erzeugt nur Basis-Texturen** (Gras, Erde, Fels, Wasser) und
   Baum-Sprites (reiner weißer Hintergrund → Freisteller).
2. **Alle Kacheln werden deterministisch per Python (PIL/numpy) gesetzt**
   (Spiegel-Trick für Periodizität, Sinus-Säume, Klippenbänder).
   → Jede Kachelebene ist reproduzierbar aus `src/`-Skripten neu baubar.

### 1.2 ComfyUI-Anbindung (funktionsfähig)
- Server: `http://192.168.1.65:8188` (v0.36.0, RTX 3080 Ti, 12 GB VRAM).
- Verwendetes Checkpoint: **`animagineXLV31_v31.safetensors`**, 1024²,
  `dpmpp_2m`/`karras`, steps 28, cfg 7.
- API-Muster (Jobs posten, History pollern, `/view` laden):
  `src/comfy_tileset_tex.py` (Erzeugung) und `src/comfy_tex_fix.py`
  (Korrekturdurchläufe, überschreibt Vorlage).
- Serverseitige Ausgabe-Subordner: `pimmo/tileset/`, `pimmo/dorf_iso/`.
- Lokal (ARM-Debian): `python3` mit PIL (`python3-pil` via apt) + numpy;
  Arbeitsverzeichnis `/tmp/opencode/` (flüchtig!).

### 1.3 Basis-Texturen (Archiv in `src/`, Arbeitskopie `/tmp/opencode/tileset_src/`)
`grass.png`, `dirt.png`, `rock.png`, `water.png` (+ Nachbearbeitung im
Build-Skript: Farbverlaufs-Flattening; Wasser→blaue Luminanz-Rampe;
Fels aufhellen ×1.30+14) sowie `tree_oak.png`, `tree_pine.png`,
`tree_oak2.png` (ungefreistellt, weißer Hintergrund).

### 1.4 Quadratisches Set 64×64 (Top-Down / RPG-Maker-MZ-Logik)
Dateien im Hauptordner, gebaut von `src/build_tileset.py`:
- `andora_anime_tiles_64.png` – Atlas 6 Sp. × 7 Re. (Gras/Varianten, Erde,
  Wasser, Kanten/Ecken, Klippen 1–2 Stufen, Baum-Sprite-Reihe).
- `andora_anime_tiles_vorschau.png` – 4×, beschriftet.
- `andora_anime_demo_dorf.png` – Dorf aus `tc_world.gd` **nur** aus diesen
  Kacheln gefügt (Fugen-Beweis, inkl. Klippen-Plateau).
- `tree_tree_oak.png`, `tree_tree_pine.png`, `tree_tree_oak2.png` –
  freigestellte Bäume (Halo entfernt, Anker unten-Mitte).
Legende + Godot-Hinweise: `README.md`.

### 1.5 Iso-Set 64×32 (2:1-Rauten, UO-Stil) – `iso/`
Gebaut von `src/build_iso_tileset.py`:
- `andora_anime_iso_tiles.png` (Atlas 4×6), `andora_anime_iso_vorschau.png`
  (beschriftet), `andora_anime_iso_demo.png` (Dorf in Iso, nur aus Rauten).
- Kacheln: `grass/dirt/water/rock`, `<mat>_edge_min|max_u/v`,
  `<mat>_corner_nw|ne|sw|se`, `cliff_w|cliff_s|cliff_e` (Felsfront 64×64),
  `cliff_face` (Stapelung 2. Stufe).
- Prinzip: Scherung der periodischen Textur im (u,v)-Raum → benachbarte
  Rauten greifen fugenlos ineinander.

### 1.6 Blob-Autotiling 47 Kacheln/Material – `autotile47/` (+ Iso in `iso/`)
Gebaut von `src/build_blob47.py` (Stand heute, nach Regelkorrektur):
- Materialien **dirt** und **water**; je Kachel Hintergrund = volle Grasfläche
  (deshalb passt JEDE Kombination).
- `dirt_blob47_64.png`, `water_blob47_64.png` – 6×8, aufsteigend nach Maske.
- `dirt_blob47_template12x4.png`, `water_blob47_template12x4.png` – gleiche
  47 Kacheln in **offizieller Godot-3-Template-Reihenfolge** (12×4, Zelle
  Sp.10/Re.1 leer). Reihenfolge per Pixelanalyse aus
  `autotile_template_3x3_minimal.png` (Godot-Docs 3.4) ausgelesen und gegen
  die eigene kanonische Liste validiert (identisch, 47 eindeutig).
- `dirt_blob47_vorschau.png`, `water_blob47_vorschau.png` – je Kachel
  Index + Bitmaske.
- `blob47_mapping.txt` – Index → Maske → 3×3-Schaubild.
- `blob47_demo_wege.png` – Weg+Teich-Demo „nur gemalt".
- Iso: `iso/dirt_blob47_iso.png`, `iso/water_blob47_iso.png` (Rauten,
  6×8-Anordnung), `iso/blob47_demo_wege_iso.png`.
- **Regel (verifiziert):** Eck-Bit zählt nur, wenn BEIDE angrenzenden
  Seiten-Bits gesetzt sind (Godot „3x3 minimal") → 47 Fälle.
  Bitgewichte: N=1, NO=2, O=4, SO=8, S=16, SW=32, W=64, NW=128.
- Blob-Form: Gauß-Distanzfeld über 3×3-Nachbarschaft, wellige Schwelle →
  organische runde Säume; an Material-Material-Grenzen randlos durchgehend.

### 1.7 Vollbild-Experimente (verworfen, nur Referenz) – `testclient/art/dorf_iso/`
8 fertig generierte Dorf-Gesamtbilder (animagineXL/animeVision/curio25D/
toonyouJP, Runden v1/v2) – vom Nutzer abgelehnt („kein fertig generiertes
Bild"). Als Stilreferenz behalten.

### 1.8 Versionsvergleich & 32px-Archiv (Pi-Runde, 12.11.)
- **`preview.html`** (Tileset-Ordner): lokale Vergleichsseite – Galerien
  64px/32px mit Zoom + **Live-Mal-Editor** (eckig/Iso × 64/32, Blob47-Regel
  identisch zu Godot „3x3 minimal", Bitmasken-Anzeige). Entscheidung Iso=64×32
  ist damit gefallen (siehe Abschnitt 0).
- `small32/`: Blob47 32×32 + Iso 32×16 Atlasse, Iso-Basis/Klippen 32px,
  Dorf-Demos (eckig + iso) – **Archiv/Fallback**, nicht die Wunschvariante.
- `html_assets/`: Gras-Kacheln (64/32, eckig/iso) + Iso-Blob47-Atlasse mit
  transparentem Grund (`*_t.png`) für preview.html.
- Skripte: `src/build_32.py`, `src/make_iso_transparent.py`.

### 1.9 3D-Platten-Look + Häuser (12.11., nach Referenz-Bogen „Andora Iso")
- **3D-Look** = jede Boden-Raute wirkt als leicht erhöhte Platte: unter jeder
  Graskante liegt eine dunkle **Seitenwand** (bei Weg: Erden-Braun; bei
  Wasser: Ufer-Schatten) plus 1-px **grüne Überhang-Lippe**. Rein additiv zur
  bestehenden Blob47-Maske → **Nähte und Autotile-Logik unverändert**.
- Atlasse: `html_assets/iso3d/{dirt,water}_blob47_iso3d.png` (transparent,
  6×8, je 47 Kacheln) – dieselbe ORDER wie alle anderen Blob47-Blätter.
  Galerie: `iso/iso3d_blob47_tiles.png`.
- **Häuser/Objekte** (ComfyUI `src/comfy_houses.py`, Freisteller wie Bäume,
  Schatten-Ovale einkomponiert) in `iso/houses/`:
  `house_cottage` (Reetdach), `house_tavern` (2-stöckig, Fachwerk; 2. Anlauf
  seed 9112 – erster war eine Fassaden-Nahaufnahme), `house_stone`
  (2. Anlauf seed 9131 – erster stand auf Erdhügel), `stall_market`
  (Marktstand, rot-cremestreifende Markise). Collage: `houses_sheet.png`.
  - **Korrektur 1. Nachschau:** Häuser „schwebten" – drei Ursachen:
    (a) Freisteller-Regel `helles_neutral (cmax>180, Δ<62)` fraß zusammen mit
    `MinFilter(5)` die hellen Fundamente/sockel weg, (b) Schatten-Oval lag
    12 px unter der Basis (Luftspalt sichtbar), (c) Demo-Einsetzpunkt
    py+32−h+10 setzte die Basis zu tief/vor die Raute.
    Jetzt: Oval-Mitte 2 px unter Fundamentkante (schmiegt sich an, Haus
    verdeckt den hinteren Teil), Erosion entfernt, nur echtes
    Hintergrundweiß (cmax>232, Δ<24) wird geflutet, Hausfuß sitzt auf
    Rautenmitte+4 (paste `py+32−h`, PAD=12 in der Zelle).
- **Demo**: `iso/andora_iso_demo_3d.png` – Plaza/Wege/Teich im 3D-Look,
  Häuser + Bäume y-sortiert (`x+y` aufsteigend), Fußpunkt-Anker.
- Erzeuger: `src/build_3d.py` (Alles obige in einem Lauf; braucht
  `tree_*.png` + `html_assets/grass_iso64.png` + Haus-Originale in
  `/tmp/opencode/tileset_src/`).
- `preview.html`: neuer Reiter **„3D-Look + Häuser"** (Galerie, Vergleich
  flach vs. 3D) und Mal-Modus **„Iso 64×32 · 3D-Platten-Look"** (`i64d`,
  jetzt Standard beim Öffnen).

---

## 2. Wie man alles neu baut (Rebuild)

```sh
# 0) ComfyUI muss laufen (nur nötig, falls Basis-Texturen NEU erzeugt werden):
python3 testclient/art/tileset/src/comfy_tileset_tex.py
python3 testclient/art/tileset/src/comfy_tex_fix.py    # Korrektur grass/water/rock
python3 testclient/art/tileset/src/comfy_houses.py     # Haus-/Stall-Originale (weiß)

# 1) Arbeitskopie der Basis-Texturen anlegen (Pfade in den Skripten zeigen auf
#    /tmp/opencode/tileset_src – dieser Ordner ist FLÜCHTIG):
mkdir -p /tmp/opencode/tileset_src
cp testclient/art/tileset/src/{grass,dirt,rock,water}.png /tmp/opencode/tileset_src/
# (Baum-Originale tree_*.png ebenfalls dort vorhanden lassen;
#  Haus-Originale house_*/stall_market.png sind ebenfalls in src/ archiviert)

# 2) Sets bauen (Reihenfolge egal, alle lesen nur src-Texturen):
python3 testclient/art/tileset/src/build_tileset.py     # quadratisch 64x64 + Bäume
python3 testclient/art/tileset/src/build_iso_tileset.py # Iso-Rauten 64x32
python3 testclient/art/tileset/src/build_blob47.py      # Blob47 quadratisch + iso + Demos
python3 testclient/art/tileset/src/make_iso_transparent.py  # transparent Iso-Atlasse (für preview.html)
python3 testclient/art/tileset/src/build_32.py          # 32px-Archiv (small32/) + html_assets/
python3 testclient/art/tileset/src/build_3d.py          # 3D-Platten-Iso + Haus-Freisteller + 3D-Demo
```
Ausgabeziele (fest verdrahtet): `testclient/art/tileset/`, darunter `iso/`,
`autotile47/`, `small32/`, `html_assets/`.

---

## 3. OFFEN / noch nicht gemacht

### 3.1 Godot-Integration (nichts davon erledigt; Anleitung jetzt Godot-3-korrekt)
- **`tc_world.gd` rendert das Dorf weiterhin als Vektorzeichnung**
  (`_draw_deco`, SCALE=22). Es existiert **kein** TileSet-Asset (`.tres`),
  keine importierte Textur und keine TileMap im Testclient.
- README ist auf **Godot 3** umgeschrieben (Autotile „3x3 minimal" für
  Blob47; Iso nur via Eigenzeichnung). Die Umsetzung selbst ist offen:
  - quadratisch: Blob47-Atlas + Autotile-Bitmasken in Godot anlegen und
    Malen testen
  - iso: Zeichenpfad in `tc_world.gd` (oder `tc_map.gd`) von Rechtecken auf
    `draw_texture_rect` mit Iso-Projektion umstellen
- Bäume gehören als Y-sortierte Sprite-Ebene über die Boden-TileMap.
- Für Matching im Code statt Terrain: Nachschlagetabelle `autotile47/blob47_mapping.txt`.

### 3.2 Objekt-Sprites (im selben Stil zu erzeugen)
**Erledigt (12.11.):** Häuser (Cottage/Taverne/Stein), Marktstand → `iso/houses/`
(siehe 1.9). **Weiter offen**, aus `tc_world.gd` nötig für ein komplettes Dorf:
- Brunnen (-2,-3)
- Briefkästen (Positionen `DECO_MAILBOXES`)
- Tierkoppel-Zaun (6..16, -9..-1) **mit Torlücke x 9..11** + Pfosten/Tor
- Wegweiser/Schild (0,-5.5), Klee-Teichdekoration (~-4,-13), lila Blumen
- Je in zwei Varianten ratsam: Top-Down (quadratisch) und Iso (Standfläche =
  Raute 64×32, Anker unten-Mitte der Raute).

### 3.3 Tileset-Ergänzungen (offene Ideas/Mängel)
- **Iso-Blob47 als Template-12×4** fehlt (iso gibt es nur in 6×8-Anordnung).
- **Klippen im Blob47-Kontext**: Klippen liegen als separate Kacheln vor
  (quadratisch + iso), aber nicht als 47er-System (bewusst – Höhenstufen
  sind kein „Mal-Material"). Ungeklärt: gewünschte Höhen-Logik im Iso-Modus
  (Ebenen/Versatz) nie in Godot durchgespielt.
- Wasser hat **keine Animation** (kein 2–4-Frame-Welle), Gras nur 1 Variante
  im Blob-Set (Muster wirkt durch Spiegel-Trick gleichmäßig/regelmäßig).
- Weg-Material „Steinpflaster" o. Ä. als drittes Blob-Material nicht vorhanden
  (nur dirt/water).
- AnimeVision-Checkpoint lieferte einmal ein unscharfes txt2img-Ergebnis –
  animagineXL 3.1 ist hier das verlässliche Modell.

### 3.4 Organisation
- ~~`testclient/art/` ist git-ignoriert – Entscheidung offen~~ **erledigt
  16.12.2026:** Repo-Ausnahme `/testclient/*` + `!/testclient/art` gewaehlt.
- `/tmp/opencode/`-Arbeitskopien sind flüchtig; Skripte könnten auf
  `src/`-Pfade umgestellt werden (kleine Änderung, bisher nicht erledigt).

---

## 4. Entscheidungen & Lehren (Kurzfassung)

| Thema | Entscheidung/Lernstand |
|---|---|
| Autotile-Baubarkeit | nur Basis-Texturen generieren, Kacheln programmatisch setzen |
| Periodizität | Spiegel-Trick (linke Hälfte = gespiegelte rechte) → mathematisch nahtlos; Wellensäume mit exakt 1 Sinusperiode je Kachelbreite |
| Prompting | „seamless tileable"-Wording erzeugte abstrakte Blobs → weglassen; Inhalt + Nachbearbeitung schlägt Prompt-Tricks |
| Bäume | weißer Hintergrund + Floodfill-Freisteller vom Rand; harter Alpha (>0.5→0.92) gegen Halo auf Gras |
| Blob47-Regel | Ecke nur bei BEIDEN Seiten gesetzt (korrigiert; per Godot-Template verifiziert) |
| Template-Reihenfolge | offizielle Godot-3-Vorlage per Pixelanalyse ausgelesen, identisch zur eigenen kanonischen Liste |
| Iso-Raster | 64×32 (2:1) richtig – „32×64"-Angabe war dieselbe Zahl als Höhe×Breite |

## 5. Historie
1. Vollbild-Dorf-Generierung (2 Runden à 4 Modelle) → verworfen (`dorf_iso/`).
2. Quadratisches 64×64-Autotile-Set + Bäume + Demo (`src/build_tileset.py`).
3. Iso-Variante 64×32 (Scherungs-Prinzip) + Iso-Demo (`src/build_iso_tileset.py`).
4. Blob-47-System für dirt/water, quadratisch + iso, inkl. Template-Anordnung;
   dabei Kanonisierungs-Regel korrigiert und gegen offizielles Godot-Template
   validiert (`src/build_blob47.py`).
5. **Pi-Zielplattform (12.11.): 32px-Varianten + HTML-Vorschau.**
   - Erkenntnis: Projekt läuft auf **Godot 3 mit GLES2** → Pi 3 kompatibel;
     Speicher ist dank ETC1 kein Engpass, Fillrate schon (kleiner Viewport!).
     README-Hinweise „Godot 4 TileMap/Terrain" sind deshalb auf Godot 3
     „Autotile-Bitmaske 3x3 minimal" umzuschreiben (OFFEN, s. 3.1).
   - Neu: `src/build_32.py` erzeugt `small32/` (Blob47 eckig 32×32, Blob47
     Iso 32×16, Iso-Basis+Klippen 32px, Dorf-Demos eckig+Iso) und
     `html_assets/` (Gras-Kacheln für den Editor).
   - Neu: `preview.html` im Tileset-Ordner – im Browser per Doppelklick
     öffnen: Reiter „Entscheidungs-Hilfe", Galerien 64px/32px, und ein
     **Live-Mal-Editor** (Modi: eckig/Iso × 64/32, Pinsel Erde/Wasser,
     rechte Maustaste löscht) – zeigt die identische Blob47-Regel wie später
     Godot („3x3 minimal").
   - Neu: `src/make_iso_transparent.py` (Iso-Atlasse mit transparentem
     Hintergrund für den Editor; nach jedem Blob47-Bau erneut ausführen!).
   - Zwischenergebnis: Iso 32×16 wirkt deutlich kantiger als 64×32
     (Treppen an den Rautensäumen); eckig 32×32 bleibt brauchbar.
     **Entcheidung offen, dafür ist preview.html da.**
6. **Entscheidung Iso=64×32 + 3D-Platten-Look + Häuser (12.11.).**
   - Nutzervergleich in preview.html → Iso bleibt 64×32 (Abschnitt 0).
   - Godot-3-Fakt recherchiert: Iso-TileMap erst ab Godot 4.3, Godot 4 läuft
     nicht auf Pi 3 → README/STATUS auf Godot-3-Eigenzeichenpfad umgestellt.
   - Referenz-Bogen („Andora Iso 32×16") ausgewertet: Würfel-/Teller-Look
     übernommen, deren Nicht-Fugenhaftigkeit & Raster aber verworfen.
   - `src/build_3d.py`: Iso-Blob47 mit Seitenwand + Überhang-Lippe,
     Haus-Freisteller, 3D-Dorf-Demo; `src/comfy_houses.py` für die Originale
     (2 Retries: Taverne seed 9112, Steinhaus seed 9131).
   - preview.html: Reiter „3D-Look + Häuser" + Mal-Modus `i64d` (Standard).

