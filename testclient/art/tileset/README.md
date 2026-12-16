# Andora – Anime-Tileset (64×64, RPG-Maker-MZ-Logik)

Handgezeichneter Anime-Look (Tusche + Aquarell), erzeugt über **ComfyUI**
(192.168.1.65:8188, Checkpoint *animagineXL 3.1*) und aus den generierten
Basis-Texturen deterministisch zu fugenlosen Autotile-Kacheln zusammengesetzt.
**Kein** fertig gerendertes Gesamtbild – jede Kachel ist 64×64 px und läuft
nahtlos in die Nachbar-Kacheln über.

> **Projektstatus (was fertig / was offen):** siehe `STATUS.md` in diesem Ordner.

## Dateien

| Datei | Inhalt |
|---|---|
| `andora_anime_tiles_64.png` | Atlas, 6 Spalten × 7 Reihen, exakt 64×64-Raster. Enthält die Spiel-Kacheln. |
| `andora_anime_tiles_vorschau.png` | Dieselben Kacheln 4× vergrößert **mit Namen** – nur zur Orientierung. |
| `andora_anime_demo_dorf.png` | Dorf aus `testclient/tc_world.gd` (Platz, Wege, Teich, Bäume) **nur** aus diesen Kacheln zusammengesetzt – Beweis, dass sie fugenlos passen. |
| `tree_tree_oak.png`, `tree_tree_pine.png`, `tree_tree_oak2.png` | Bäume als Einzel-Sprites mit Transparenz (Anker unten-Mitte). |

## Kachel-Bezeichnungen (Atlas, Row-major von links oben)

```
Reihe 0: grass_base   grass_var1  grass_var2  dirt_base   water_base  dirt_isle_n
Reihe 1: dirt_edge_n  dirt_edge_s dirt_edge_w dirt_edge_o  dirt_corner_nw  dirt_corner_no
Reihe 2: dirt_corner_sw dirt_corner_so water_edge_n water_edge_s water_edge_w water_edge_o
Reihe 3: water_corner_nw water_corner_no water_corner_sw water_corner_so cliff_face_top cliff_face
Reihe 4: cliff_face_bottom cliff_edge_n cliff_edge_s cliff_edge_w cliff_edge_o cliff_corner_nw
Reihe 5: cliff_corner_no cliff_corner_sw cliff_corner_so
Reihe 6: Baum Eiche   Baum Kiefer  Baum Birke   (Sprite-Zeile)
```

Benennungsschema (wie RPG-Maker-Autotiles):
* `*_base`  = reines Material, wiederholt sich in alle vier Richtungen nahtlos.
* `*_kante` / `*_edge_X` = geht zu Material **X** (n=oben, s=unten, w=links, o=rechts)
  mit welliger Tinten-Kante über.
* `*_ecke` / `*_corner_XY` = Übergang in einer Ecke.
* `cliff_*` = 1–2-stufige Klippe: `cliff_edge_*` = Plateau-Kante,
  `cliff_face`/`cliff_face_bottom` = gestapelte Felswand für die 2. Stufe.

## Füge-Regel

Alle Kacheln stammen aus denselben **periodisch gespiegelten** Basis-Texturen.
Eine Kachel zeigt an Seite X ihr Material bis exakt an den Rand – sie passt an
jede Nachbar-Kachel, die an derselben Seite dasselbe Material anlegt. Deshalb
funktioniert klassisches Autotile-Regelwerk:

* 4 Nachbarn gleiches Material → `*_base`
* 3 gleich / 1 anders → `*_edge_<Seite>`
* 2 rechtwinklig → `*_corner_<Seite><Seite>`
* 2 gegenüberliegend → zwei `*_edge` kombiniert

## Einbau ins Projekt – **GODOT 3** (Testclient fährt `driver_name="GLES2"`, Pi-3-kompatibel)

**Festgelegte Formate (Entscheidung 12.11.2026 nach Vergleich in `preview.html`):**
* Top-Down-Raster: **64×64**
* Iso-Raster: **64×32** (2:1) – die 32px-Variante (`small32/`) verwirft kantige
  Rautensäume und bleibt nur als Archiv/Fallback erhalten.
* Speicher ist auf dem Pi keiner der Engpässe: ETC1-Kompression (projektweit
  aktiv) schrumpft alle Tilesets auf < 1 MB; wichtig ist stattdessen ein
  **kleiner interner Viewport** (z. B. 480×270–640×360 mit Integer-Stretch),
  weil die Pi-3-Fillrate der begrenzer Faktor ist.

### Quadratisch (empfohlen für den Pi-Testclient)
1. `andora_anime_tiles_64.png` bzw. `autotile47/*_blob47_64.png` ins Projekt
   ziehen (`.import` erzeugt Godot selbst; bei Bedarf ETC1 aktivieren).
2. TileSet-Resource → Textur → *Texture Regions* `64×64`.
3. **Autotile anlegen**: im TileSet-Editor „Create a Autotile“,
   Tile-Size 64×64, **Bitmask-Modus „3x3 minimal“** (= das 47-Kachel-System,
   identisch zur Regel in `blob47_mapping.txt`). Für die Blob-Blätter
   (`6 Spalten × 8 Reihen`) die Bitmasken je Kachel zuweisen (Vorschau-Datei
   listet die Werte) – oder `*_blob47_template12x4.png` nehmen: dieses Blatt
   liegt exakt in der offiziellen Godot-Template-Anordnung (12×4, Zelle
   Sp. 10/Re. 1 leer).
4. Malen: im TileMap-Editor den Autotile-Dubbelklick-Kompressor verwenden –
   Godot wählt Kanten/Ecken automatisch.
5. Bäume als Y-sortierte `Sprite`-Ebene über der TileMap (`tree_*.png`,
   Anker unten-Mitte), nicht als Boden-Tile.

### Iso (64×32) – Sonderweg unter Godot 3 nötig
Godot 3 hat **kein eingebautes isometrisches TileMap-System** (`cell_quadrant`
ist nur ein Rest-For); erst **Godot 4.3+** bietet `Tile Shape = Isometric` –
Godot 4 läuft aber **nicht auf dem Pi 3** (braucht GLES 3/Vulkan). Für den
Pi-Client also:
* Boden-Raster weiterhin logisch als `(x, y)`-Grid halten (Autotile-Logik wie
  oben), die Rauten-Kacheln aus `iso/` sind dieselben 47/Standard-Fälle –
  nur eben als 64×32-Raute gezeichnet.
* Rendering per **eigenem Zeichnen** im Stil von `tc_world.gd`
  (`draw_texture_rect` + Projektion `px = (x−y)·32, py = (x+y)·16`,
  hinternach-vorn-Reihenfolge `x+y` aufsteigend) oder über gepoolte
  `Sprite`-Knoten. Die Mathe ist 1:1 in `preview.html` (Tab „Live-Malen“,
  Iso-Modi) vorgeführt und übertragbar.
* Objekte/Bäume zusätzlich nach Höhe des Fußpunkts sortieren (Y-Sort).

Die Kacheln sind bewusst ohne harten Rand/Schatten gezeichnet, damit sie sich
wie RPG Maker MZ zu einer durchgehenden Fläche kombinieren lassen.

## Blob-Autotiling (47 Kacheln pro Material) – Unterordner `autotile47/`

Das „47-Blob“-Prinzip (RPG Maker MZ / Godot *Match Corners and Sides*): statt
separater edge/corner-Kacheln gibt es **pro Material genau 47 Kacheln – eine für
jede Nachbarschafts-Kombination**. Man malt einfach Weg-Material auf die Karte,
die Engine wählt selbständig die richtige Kante/Rundung.

**Bitmaske** (8 Nachbarzellen, Kachel selbst immer `X`):

```
128(NW) | 1(N) | 2(NO)
 64(W)  |  X   | 4(O)
 32(SW) | 16(S)| 8(SO)
```

Kanonische Regel (Godot „3x3 minimal“): ein **Eck-Bit zählt nur, wenn beide
angrenzenden Seiten-Bits gesetzt sind** → aus 256 möglichen Mustern werden
exakt **47** verschiedene. Diese 47 sind vollständig im Set enthalten.

| Datei | Inhalt |
|---|---|
| `autotile47/dirt_blob47_64.png`, `water_blob47_64.png` | 47 Kacheln je Material (6×8-Raster, aufsteigend nach Bitmaske), Hintergrund je Kachel = volle Grasfläche → jede Kombination fugenlos. |
| `autotile47/dirt_blob47_template12x4.png` (+ water) | Dieselben 47 Kacheln in der **klassischen Godot-3-Template-Anordnung** (12×4, Zelle Spalte 10/Reihe 1 leer) – passt zu Tutorial-Vorlagen und Import-Tools. |
| `autotile47/dirt_blob47_vorschau.png` | 2× vergrößert, je Kachel Index + Bitmaske-Dezimalwert. |
| `autotile47/blob47_mapping.txt` | Tabelle: Index → Bitmaske → 3×3-Schaubild (`#`=Nachbar Material, `X`=eigene Kachel). |
| `autotile47/blob47_demo_wege.png` | Geschwungener Weg + Teich, **nur „gemalt“** – kein Kachel-Handling von Hand. |
| `iso/dirt_blob47_iso.png`, `iso/water_blob47_iso.png` | Iso-Version (Rauten 64×32, gleiche 47er-Reihenfolge; Seiten = Rauten-Hälften). |
| `iso/blob47_demo_wege_iso.png` | Dieselbe Demo in 2:1-Iso. |

### Einbau (Godot 3)
1. Atlas (z. B. `dirt_blob47_64.png`) als TileSet-Quelle einbinden.
2. Autotile mit **Bitmask-Modus „3x3 minimal“** anlegen (Godot-3-Editor:
   *Create a Autotile*, 64×64) – das ist exakt das 47er-System.
3. Jeder Kachel ihre Bitmaske geben (Werte in `dirt_blob47_vorschau.png` /
   `blob47_mapping.txt`). Arbeitssparender: das Blatt
   `dirt_blob47_template12x4.png` liegt schon in der offiziellen
   Godot-Template-Anordnung, dann entspricht Zell-Position = Vorlage.
4. Malen: Godots Autotile-Auswahl ergänzt Ränder, Ecken und Ausläufer
   automatisch; für die Gras-Grundfläche eine eigene volle Gras-Kachel
   (Anker: `html_assets/grass64.png` oder Atlas-Kachel `grass_base`).

Unter Godot 4.3+ (nur Desktop, **nicht** Pi 3) alternativ: Terrain-Set mit
Modus „Match Corners and Sides“ – verbindet dieselben Kacheln automatisch.

Fürs eigenständige Matching im Code (z. B. Iso-Selbstzeichner): Nachbarbits
sammeln → Eck-Bits maskieren (nur wenn beide Seiten gesetzt) → Wert in
`blob47_mapping.txt` nachschlagen (JS-Referenzimplementierung in
`preview.html`).

## Iso-Variante (2:1-Rauten, Ultima-Online-Stil) – Unterordner `iso/`

Für echte isometrische Ansicht ist das Raster **64 px breit × 32 px hoch**
(2:1), nicht 64×64. Deshalb liegt in `iso/` eine Parallelversion desselben
Stils aus denselben ComfyUI-Texturen:

| Datei | Inhalt |
|---|---|
| `iso/andora_anime_iso_tiles.png` | Iso-Atlas, 4 Spalten × 6 Reihen, Rauten 64×32 (Klippen 64×64). |
| `iso/andora_anime_iso_vorschau.png` | 4× vergrößert, mit Namen. |
| `iso/andora_anime_iso_demo.png` | Dorf aus `tc_world.gd` in 2:1-Iso – nur aus diesen Rauten gebaut. |

Iso-Kacheln:
* `grass` / `dirt` / `water` / `rock` – Basis-Rauten (außen transparent, 64×32).
* `<material>_edge_min_u|max_u|min_v|max_v` – Naht zu Gras entlang einer Iso-Achse
  (`u` = nach rechts-unten, `v` = nach links-unten).
* `<material>_corner_nw|ne|sw|se` – Innenecke.
* `cliff_w` / `cliff_s` / `cliff_e` – Plateau-Kante mit Felsfront (64×64).
* `cliff_face` – Felswand-Segment zum Stapeln für die 2. Höhenstufe.

Iso-Achsen: **u = nach rechts-unten, v = nach links-unten**; die
`min/max_u`- und `min/max_v`-Kanten entsprechen den vier Raupendiagonalen.
Rendering unter Godot 3 = eigenes Zeichnen bzw. Sprite-Pool (siehe Abschnitt
„Iso (64×32) – Sonderweg unter Godot 3 nötig“); einen eingebauten
Iso-TileMap-Modus gibt es erst ab Godot 4.3 (`Tile Shape = Isometric`,
Cell Size `64×32`) – auf dem Pi 3 läuft Godot 4 allerdings nicht.
Bauweise: jede Raute ist eine **Scherung** der periodischen Textur im (u,v)-Raum,
dadurch setzt sich jede Kachel aus demselben Welt-Texturfeld zusammen und benachbarte
Rauten greifen fugenlos ineinander (Autotile-Logik, analog zum quadratischen Set).

### 3D-Platten-Look + Haus-Sprites (`html_assets/iso3d/`, `iso/houses/`)

Nach dem Würfel-/Teller-Vorbild des Referenz-Bogens wirken Iso-Böden leicht
erhöht: unter jeder Graskante sitzt eine dunkle **Seitenwand** plus schmale
**grüne Überhang-Lippe**. Das ist nur ein Zusatzband auf den bestehenden
Blob47-Masken – Autotile-Logik, Nahtverhalten und Kachelreihenfolge (6×8,
ORDER wie in `blob47_mapping.txt`) bleiben identisch.

| Datei | Inhalt |
|---|---|
| `html_assets/iso3d/dirt_blob47_iso3d.png` | Weg-Platten, 47 Kacheln 64×32, transparent |
| `html_assets/iso3d/water_blob47_iso3d.png` | Wasser-Platten mit Uferkante, dito |
| `iso/iso3d_blob47_tiles.png` | beide Blätter als Galerie (dirt oben, water unten) |
| `iso/houses/house_cottage.png` | Reethaus, Freisteller mit Schlagschatten-Oval |
| `iso/houses/house_tavern.png` | 2-stöckige Taverne (Fachwerk) |
| `iso/houses/house_stone.png` | Steinhaus mit Schieferdach |
| `iso/houses/stall_market.png` | Marktstand, gestreifte Markise |
| `iso/houses/houses_sheet.png` | alle vier nebeneinander (Schnellvergleich) |
| `iso/andora_iso_demo_3d.png` | Dorf-Demo: 3D-Böden + Häuser + Bäume, y-sortiert |

Einbau: Böden wie oben (Blob47-Matching, nur anderer Atlas); Häuser als
einzelne Sprites mit **Anker unten-Mitte auf der Rautenmitte** des Fußpunkt-
Kachel, zusammen mit Bäumen in einer nach `x+y` (Fußpunkt) aufsteigend
sortierten Objekt-Ebene zeichnen. Erzeuger: `src/comfy_houses.py` (Originale,
in `src/` archiviert) → `src/build_3d.py` (Freisteller, Atlasse, Demo).

## Ursprungs-Prompts (ComfyUI)

* Basis-Texturen (1024², txt2img, `dpmpp_2m/karras`, steps 28, cfg 7):
  Gras/Erde/Fels/Wasser als „flat top-down texture, hand drawn anime game
  style, watercolor and ink, uniform all-over, no border“.
* Bäume: „one single tree, hand drawn anime game sprite, thick ink outline,
  watercolor, isolated on pure white background“ → per Freisteller (Randfarbe-
  Floodfill + Component-Analyse) transparent gemacht.
* Kanten/Ecken/Klippen werden nicht generiert, sondern **programmatisch** aus
  den Texturen geschnitten (wellige Sinus-Grenze, 1 volle Periode je Kachel =
  seitlich fugenlos) – nur so bleibt das Set wirklich combosicher.
