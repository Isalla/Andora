# Objekt-Sprites Block 1 (17.12.2026) — Bäume, Gebäude, Deko in Iso-Ansicht

Erste Sprite-Lieferung der Tilefabrik für die Andora-Testscene
(`Assetplanung_Testszene.md` §5 C: Block 1 = Iso-Terrain + Objekt-Sprites).
Das Terrain dazu liegt nebenan in `../../tileset/iso/2026-12-16_terrain/`
(62 Kacheln inkl. Wasserfall).

**Lieferform ist ein Endgroessen-Atlas** (`iso_objekte_atlas.png`, Raster
64×32): Alle Objekte liegen bereits in ihrer Maß-Groesse im selben Tileset —
wie im RPG-Maker-Tileset, damit die Proportionen auf der Karte stimmen und
der Client nicht nachskalieren muss (Nutzer, 17.12.: „Alle Objekte müssen aus
einem 64×32-Tileset-Atlas kommen, ansonsten sieht die Welt nur falsch aus“).
Ein Fass ist eine Kachel groß, ein Marktstand 3×3 Kacheln mit Platz für einen
NPC in der Mitte.

## Inhalt

| Datei | Inhalt |
|---|---|
| `iso_objekte_atlas.png` | **Hauptlieferung:** alle acht Objekte in Endgroesse, 960×352, Raster 64×32, unten-Mitte im Block, transparent |
| `iso_objekte_atlas.json` | Manifest je Motiv: Pixel `x`/`y`, Blockbreite/-hoehe in Zellen (`zellen` [cx, cy, cols, rows]), `zeichnung` (Bildgroesse im Block), `feld` (Grundriss), `klasse` |
| `vorschau_karte.png` | Probekarte (Terrain-Set) mit allen acht in Endgroesse **und 28-px-Figuren als Proportions-Lineal** |
| `vorschau_sprites.png` | dieselben Endgroessen auf Papierton, beschriftet (Abnahme-Lesehilfe) |
| `<motiv>.png` | die bereinigten Sprite in Rohaufloesung (968–1024 px) — Quelmaterial des Atlas, fuer spaetere Nacharbeit |
| `roh/*.png` | die acht KI-Rohbilder exakt der verwendeten Runde (Provenienz) |

## Endgroessen (Spec-Schluessel `end_hoehe`, verbindlich in `specs/andora.toml`)

| Motiv | Feld (Kacheln) | Endhoehe | Vergleich zur 28-px-Figur | Atlasblock |
|---|---|---|---|---|
| `flora.eiche` | 1×1 | 130 px | ~4,5 (Krone ueberragt die Kachel — Iso-ueblich) | 2×5 |
| `flora.kiefer` | 1×1 | 150 px | ~5,4 | 2×5 |
| `flora.birke` | 1×1 | 120 px | ~4,3 | 1×4 |
| `gebaeude.cottage` | 3×2 | 176 px | ~6,3 | 3×6 |
| `gebaeude.taverne` | 3×3 | 208 px | ~7,4 | 4×7 |
| `gegenstand.brunnen` | 2×2 | 120 px | ~4,3 | 2×4 |
| `gegenstand.marktstand` | **3×3** | 150 px | ~5,4 (Nutzermaß: mittig Platz fuer NPC) | 3×5 |
| `gegenstand.fass` | 1×1 | 52 px | ~1,9 — „ein Fass = eine Kachel“ | 1×2 |

Die Blockgroesse leitet `objekt_atlas()` aus Endhoehe + Seitenverhaeltnis ab
(Zellen aufgerundet); `block` in der Spec ist optionaler Override.

## Entstehung (Weg ist das Werkzeug, nicht von Hand)

```
python3 tools/tilefabrik/tilefabrik.py \
  --spec tools/tilefabrik/specs/andora.toml \
  --out <arbeit> --all   # Läufe obj … obj4, 16.12.
```

Danach Atlas + Vorschauen aus dem selben Spec-Stand:
`objekt_atlas()` / `vorschau_sprites()` / `vorschau_karte(figuren=…)`
(Treiber `.tmp/pimmo/assets11/make_vorschauen.py`).

* Bildserver: ComfyUI `192.168.1.70:8188`, `flux1-schnell-Q6_K.gguf`
  (4 Schritte, guidance 3.5, cfg 1.0).
* Seeds (Provenienz, verifiziert aus `lauf.log` der Runden): vier
  Bildrunden am 16.12. (`obj`→`obj4`), Seed je Runde +1 — übernommen ist je
  Motiv die letzte gute Aufnahme (Runde und Seed in der Tabelle; `objekte/roh/`
  enthält exakt diese Bilder).
* Fabrik-Nacharbeit (§5 Schritt 2): Freisteller, `standzonen_cleanup()` für
  alle Sprite, `tellerbereinigung()` für die drei `teller = 1`-Motive
  (brunnen/marktstand/fass).

## 17.12.-Nachzug (einmalige Korrektur außerhalb der Fabrik)

* **Proportionen (Nutzerkritik nach Blick auf die Karte):** die erste
  Vorschau stellte Sprite mit der Bauhilfs-Heuristik `spritehoehe()`
  (z. B. `70·(fx+fy)` für Gebäude) dar — Fass 72 px, Cottage 350 px,
  Taverne 420 px neben einer 28-px-Figur: alles wirkte riesig.
  Antwort: Endgroessen **in die Spec** (`end_hoehe`, Tabelle oben), Atlas-
  Funktion `objekt_atlas()` in der Fabrik, Vorschau-Karte zeichnet Endgroessen
  und stellt 28-px-Referenzfiguren daneben. Die Einzel-PNGs bleiben als
  Quelmaterial in Rohaufloesung liegen; **Einsatzgröße ist der Atlas.**
* **Fass-Kontaktschlieren:** die Farbfläche des Rohbildes ließ sich nicht
  zuverlässig fassen — Korrektur per **GIMP 3** (MCP-Brücke): zusammenhängende
  Farbauswahl (`gimp-image-select-contiguous-color`) an vier Seeds im Fußbereich,
  Kaskade geleert, Reifenzone (y 444–556) nachweislich unverändert gelassen.
  Danach numpy-Feinregeln: Beinzwischenraum, grüner Grasfransen-Saum,
  weiße Kleckse, kühl-halbtransparente Härchen-Reste (y ≥ 540).
* **Blass-Sage-/Lavendel-Teller** unter birke/cottage/taverne und Reststreifen am
  marktstand: `tellerbereinigung()` erkennt nur dunkle Tintenkonturen; diese
  flachen, hellen Plaketten wurden mit einer gerichteten Farb-Kaskade
  (Sage/Lavendel/Grün, Kaskade von Luft unten ausgehend) außerhalb der Fabrik
  entfernt. Grenzen der Automatik sind in `docs/Tilefabrik.md` §5 Schritt 2
  nachgezogen.

## Einsatzregeln (gelieferter Zustand)

* **Atlas ist die Einsatzgröße:** Motivblock aus `iso_objekte_atlas.png` nach
  Manifest schneiden; keine Nachskalierung im Client.
* Anker **unten-Mitte des Blocks** auf Kachelmittelpunkt; Sprite-Unterkannte =
  Standkante (keine Bodenplatte, kein Schlagschatten im PNG — Schatten ist
  Client-Sache, `Tilefabrik.md` §5.2). Der Grundriss `feld` bestimmt, welche
  Kacheln belegt sind; der Block darf nach oben ueber die Grundrisskacheln
  hinausragen (Iso-Hoehe).
* marktstand: Grundriss 3×3 Kacheln — die mittlere Kachel ist beim Belegen
  freizuhalten (Platz fuer den NPC/Verkaeufer, Nutzer 17.12.).
* Kein Client lädt diese Ordner bisher; der Einstieg ist L12.

## Zustand

* Alle acht Motive freigestellt, Standkante ohne Bodenplatte; Atlas +
  Vorschauen in Endgroesse (Tabelle oben).
* **Offen:** Klick-/Sehabnahme durch den Nutzer
  (`docs/Abnahmen_und_Sichtests.md`, Abschnitt K).
