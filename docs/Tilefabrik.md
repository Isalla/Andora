# Andora – Tilefabrik (KI-gesteuerte Tileset-Erzeugung nach festen Vorgaben)

**Status: umgesetzt (14.12.2026); Iteration 1 nach Nutzerkritik: Stil auf
modernes 2020er-Cel-Shading gezogen, Uebergaenge als weiche Sieblinien
neu gebaut, Schatten-Plaketten per Prompt verbannt.**
Werkzeug: `tools/tilefabrik/` · Vorgaben: `tools/tilefabrik/specs/andora.toml` ·
Grundprinzip (Nutzer, 14.12.2026): **die Welt wird aus Kacheln gebaut, kein
Parallax** (`Assetplanung_Testszene.md` §1).

## 1. Zweck

Ein Programm, das aus **festen Vorgaben** (TOML-Spec) complete Assetklassen
erzeugt: Boden-Kacheln, Flora, Gebäude, Gegenstände, Icons. Die KI liefert
dabei nur das, was sie gut kann (Gemälde/Texturen/Einzelfreisteller); die
**Kachelgeometrie entsteht deterministisch** durch ein Bauprogramm. Damit ist
der Nachweis der Fugenlosigkeit konstruktiv gesichert, nicht dem Zufall des
Prompts überlassen.

## 2. Warum nicht „KI malt das ganze Tileset"

Bildmodelle malen keine exakte 2:1-Rautengeometrie und keine echten Nähte.
Das bewährte Muster (bestehend seit `testclient/art/tileset/`, Beweis:
`andora_anime_demo_dorf.png` und `iso/andora_anime_iso_demo.png`):

1. KI malt **fugenlos gemachte Basis-Textur** (1024², Draufsicht) bzw.
   **Einzelsprite auf Weiß** (Objekte/Bäume) bzw. **Icon auf Weiß**.
2. `seam_mirrored()` macht jede Textur hart periodisch (Spiegelung) — damit
   ist die Naht garantiert, egal was das Modell malt.
3. **Iso-Scherung**: Das periodische Feld wird im (u,v)-Raum zur
   64×32-Raute geschert; je zwei Nachbar-Rauten setzen sich aus exakt
   demselben Welttexturfeld zusammen → fugenlos per Konstruktion.
4. Übergangs-/Eck-Kacheln: weiche Sieblinie **entlang der Iso-Kante**
   (Bildraum-Maske mit welliger Störkurve + dünner Tinten-/Schaumlinie,
   über 4×-Supersample weich skaliert — kein Texturstreifen mehr); Klippen
   (Grundraute + Felsfront) aus denselben Texturen zusammengesetzt.
   Sprite-Grundregel (Nutzer, 14.12.2026): **keine eingezeichneten
   Schattenscheiben/Bodenplatten** — der Prompt erzwingt Kontakt am
   unteren Bildrand, der Schlagschatten kommt später vom Client.
5. Autotile-Logik im Client: Blob-artige Auswahl aus Grund/ Kant-/ Eck-
   Kacheln (Godot 3: eigen gebauter Iso-Renderer, `STATUS.md` §0.5).

## 3. Backend

ComfyUI direkt (kein Umweg über Aufträge): **192.168.1.70:8188**.
Modelle auf dem Server (Stand 14.12.2026, geprüft): `flux1-schnell-Q6_K.gguf`
(UnetLoaderGGUF) + `clip_l`/`t5xxl_fp8` (DualCLIPLoader, Typ flux) +
`ae.safetensors` (VAE); Sampling 4 Schritte, cfg 1.0, euler/simple,
FluxGuidance. Der alte AnimagineXL-Server **192.168.1.65 ist außer Betrieb**;
die Alt-Skripte unter `testclient/art/tileset/src/` verweisen noch darauf und
sind nur noch Archiv. Für Flux gilt: Negativ-Prompts wirken kaum (cfg 1.0) —
Qualität kommt aus klaren Positiv-Prompts; deshalb schreibt die Spec
Stilanker-Vorgaben in **jeden** Prompt hinein.

## 4. Vorgaben-Spec (verbindlich, `specs/andora.toml`)

```toml
[server]
comfy    = "http://192.168.1.70:8188"
steps    = 4            # flux-schnell
guidance = 3.5

[vorgaben]
stil_boden  = "hand drawn anime game style, watercolor and ink, …"
stil_sprite = "…, isolated on pure white background, no shadow, …"
stil_icon   = "…, game item icon, isolated on pure white background, …"

[boden.gras]          # 1024²-Basis-Textur → Rauten
prompt = "lush green grass meadow, …"
uebergaenge = ["erde", "wasser", "sand"]   # Kant-/Eck-Kacheln in beide Richtungen

[flora.eiche]         # Sprite auf Weiß → Freisteller, Anker unten-Mitte
prompt = "one single fantasy oak tree, …"
feld = [1, 1]         # Grundfläche in Kacheln (für späteren Fußabdruck/Schatten)

[gebaeude.cottage]    prompt = "…"   feld = [3, 2]
[gegenstand.brunnen]  prompt = "…"   feld = [2, 2]
[icon.heiltrank]      prompt = "…"   # 256×256 Zielkante
```

Neue Vorgabe = neuer Abschnitt, **kein Code**. `seed` optional je Eintrag
(reproduzierbar), sonst spec-stabiler Hash aus dem Abschnittsnamen.

## 5. Werkzeug (`tools/tilefabrik/tilefabrik.py`, Python 3, PIL+numpy, ohne Pakete)

```
tilefabrik.py --spec specs/andora.toml --out <ARBEITSDIR> [Optionen]
  --only boden.sand,flora.eiche   nur diese Einträge
  --queue     Spec → Comfy-Workflows → Rohbilder in <ARBEITSDIR>/roh/
  --build     <ARBEITSDIR>/roh/ → Kacheln/Atlanten/Vorschauen (offline, deterministisch)
  --all       beides (Standard)
  --dry-run   nur Jobs auflisten (Prompts, Größen, Server) — nichts senden
```

Schritte in `--build`:

1. **Boden**: je Material `seam_mirrored → tex_tile → iso_shear → Raute`;
   je Spec-Übergang vier Kant- + vier Eck-Kacheln; Klippen wie Bestand.
   Ausgabe `iso_tiles.png` (Atlas) + `iso_vorschau.png` (4×, beschriftet).
2. **Sprites**: Freisteller per Flut_Füllen von den Rändern (Weiß→Alpha,
   Toleranz + De fringe 1 px), Beschnitt, Anker unten-Mitte; Schatten oval
   erst im Client/Composer, nicht im Asset.
3. **Prüfbilder** (das sieht der Nutzer ab): `vorschau_kacheln.png`,
   `vorschau_sprites.png` (alle Objekte auf Pergament), `vorschau_karte.png`
   (zusammengesetzte Demo-Karte: Platz/Wege/Teich/Sandstrand/Klippe +
   platzierte Sprites — der Fugen-Nachweis als Ganzbild).
4. **Seam-Check** automatisch: je Material Differenzmaß linker-vs-rechter
   und ober-vs-unterer Rand (Nachbarfortsetzung) — Wert > Schwellwert =
   Warnung im Protokoll.

Ablieferung: Rohbestand und fertige Blätter bleiben bis zur Abnahme im
Auftragsverzeichnis (`.tmp/pimmo/tilefabrik/…`); nach Freigabe wandern
Atlas + Sprite-PNGs bewusst in den Art-Bestand (`testclient/art/…`; wegen
`testclient/`-Gitignore gilt die bestehende Sicherungs-Regel aus
`Assetplanung_Testszene.md` §5 D).

## 6. Abgrenzung

* Kein Parallax, keine Panorama-Ebenen (`Assetplanung_Testszene.md` §1).
* Envato-Vorschauen bleiben Look-Referenz, nie Liefermaterial (§1 Rand).
* Client-Renderer (Godot-3-Iso-Map) und Editor-Maloberfläche sind eigene
  Themen; hier entsteht nur das **Asset-Material** (Atlas, Raster, Übergänge).
* Animationen (Wasser 3 Frames, Blätter-Wiegen) folgen als eigener Schritt,
  wenn der Look steht.
