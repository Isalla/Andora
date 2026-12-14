# Andora – Assetplanung Testszene (Referenzbilder → Assetklassen)

**Status: Konzept (14.12.2026). Das Grundprinzip ist gesetzt: Die Welt wird aus
Kacheln/Tilesets gebaut, kein Parallax (§1). Umsetzung der Assetlieferung erst
nach Freigabe der offenen Fragen in §5.**
Grundlage: die Referenzbild-Auslage in `.tmp/pimmo/anime-scene/` (14.12.2026),
der Art-Bestand in `testclient/art/` und die festen Entscheidungen aus
`testclient/art/tileset/STATUS.md` (12.11.2026). Stil-Obergrenze bleibt
`Clientdarstellung_und_Performance.md` (2D, vorgerendert/gezeichnet, Pi-tauglich).

## 1. Was die Referenzbilder festlegen

> **Grundprinzip (Nutzer, 14.12.2026): Die Welt wird später aus Kacheln
> gebaut — kein Parallax.** Jedes Welt-Asset muss kachelbar sein — Basistexturen
> plus Übergangs-Kacheln im 64×32-Raster, Objekte als rasterverankerte
> Einzel-Sprites; die gesamte sichtbare Welt entsteht aus dem Tileset plus
> Objekt-Sprites, **keine** gestapelten Panorama-/Parallax-Ebenen und **kein**
> großflächiges Hintergrundgemälde als Weltuntergrund. Gemälde (Stimmungsbilder,
> Proben wie `probe1_boden.png`) dienen ausschließlich als Portrait-, Konzept-
> oder Icon-Lieferung. Folge: der Tileset muss vollständig sein (alle Materialien
> + alle Übergänge + Wasser/Klippen-Seitenwände), damit eine Karte später rein
> aus Kacheln und platzierten Sprites bau-bar ist.

Die Auslage definiert drei getrennte Ebenen – sie sind **nicht** austauschbar:

1. **Grafikmuster / Look** (`Andora_ Eine lebendige Fantasywelt.png`,
   `Gemeinsam ins Abenteuer.png`, `ANDORA_Charactersheet.png`):
   einheitlicher Anime-Stil als Tonalitätsgeber — weiche Figuren, detailed
   Augen, cineastisches Licht, gemalte Hintergründe; In-Game-Welt =
   schlanke Figuren auf detailreicher, handgezeichneter 2D-Kachelwelt
   (Stimmungsbild-Panels 1 und 5: Porträt groß, Spielfigur klein).
2. **Iso-Ansicht** (`demo_vci.jpg`, „Andora Isometric Starter Tileset"):
   Raster **64×32 px (2:1-Raute)**, Terrain-Klassen Gras, Erde/Pfad, Stein,
   Wasser, Sand, Fels — jeweils **Base + Übergänge**; Wasser/Felsklippen mit
   Seitenwänden (Erhöhung). Gebäude, Türme/Brunnen, Bäume, Büsche, Zäune und
   Schilder sind **Einzel-Sprites, keine Kacheln** (Deckblatt sagt es
   ausdrücklich). Das bestätigt und ergänzt die bestehende Entscheidung
   „Iso endgültig 64×32" (STATUS.md §0.2).
3. **Ressourcen-Icons** (`Preview_ava.jpg`, `demo_11/2/5/7/8/bb/vci`, Envato-Sets):
   Item-Icons **256×256 px**, gezeichnet, leicht glänzend, einheitlicher
   Lichteinfall oben-links, freigestellt. Abgedeckte Familien: Erze/Balken/
   Edelsteine, Hölzer/Balken, Kräuter/Blätter/Wurzeln, Nahrung/Fleisch/Fisch,
   Stoff/Leder/Fäden, Tränke/Kolben, Schriftrollen/Bücher, Werkzeuge/Werkbank,
   Truhen/Fässer/Säcke, Dorf-Stoff (Nutztier, Feldfrucht, Keramik).

> **Rechtlicher Rand (verbindlich):** die `demo_*`/`Preview_ava`-Bildtafeln
> sind **Wasserzeichen-Vorschauen kommerzieller Envato-Sets**. Sie sind als
> **Look-Referenz** abgelegt, nicht als Liefermaterial — kein Pixel daraus
> darf ins Spiel. Das `demo_vci`-Deckblatt bewirbt zusätzlich ein
> „Starter-Pack" mit „Free for personal and Andora project use"; ob dieses
> konkret bezogen wird, entscheidet der Nutzer (§5 Frage A).

## 2. Was bereits besteht (Bestand, gitig-nach `testclient/`-Ignorierung)

| Ebene | Bestand | Zustand |
|---|---|---|
| Top-Down-Kacheln | `art/tileset/andora_anime_tiles_64.png` (Atlas 6×7, 64×64, Autotile-Kanten/-Ecken, Klippen) | fertig, ComfyUI-Basis + deterministische Autotile-Komposition |
| Iso-Kacheln | `art/tileset/iso/andora_anime_iso_tiles.png` + Vorschau: Gras/Erde/Wasser/Fels, dirt-/water-edge/corner, cliff_n/o/e + side | Grundmenge da; **Sand fehlt**, Wasserfall-Kanten fehlen |
| Iso-Objekte | `art/tileset/iso/houses/` (Cottage, Taverna, Steinhaus, Marktstand, …) | erster Satz; Stil/Perspektive noch nicht gegen die Referenz abgenommen |
| Blob-47-Wege/Teiche | `autotile47/`, `iso/blob47_*_iso.png` | vorhanden (32er + 64er) |
| Figuren/KI-Proben | Proben 1–3 (14.12., arc-orchestrator) | siehe §3 |
| Item-Icons | keine | **fehlt komplett** |

## 3. Einordnung der drei Proben vom 14.12.

* `probe1_boden.png` (Dorfplatz, top-down 1024×1024): Look passt zur
  Tinte+Aquarell-Linie, **Projektion aber daneben** — die Welt ist auf Iso
  64×32 festgelegt (§1.2, STATUS.md §0.2). Als Gemälde/Moodboard-Bild
  verwendbar, nicht als Kachelvorlage; AI-Auswürfe sind ohnehin nie
  fugenlos — Kacheln entstehen weiter aus Basis-Textur + Autotile-Komposition.
* `probe2_gebaeude.png` (Haus/Brunnen/Marktstand, Seitenansicht):
  Formen und Farben passen, Perspektive ist Seitenriss statt Iso-Dreiviertel.
  Als **Form-Referenz** für die Objekt-Sprites brauchbar.
* `probe3_figuren.png` (Händler + Eber aufrecht, Charakterdesign): gültig als
  **Konzept/Portrait-Vorbild** (Ebene 1). Für die In-Game-Iso-Figur braucht es
  einen eigenen kleinen Sprite-Durchgang (fixe Blickrichtung, kurze Beine,
  Schattenoval wie in den Referenztafeln).

Konsequenz: Stil „freigegeben-ish", Probe 1 in der Projektion verworfen,
Asset-Produktion läuft über die Klassen in §4.

## 4. Element → Asset-Klasse (Testszene)

| Szenen-Element | Klasse | Format | Weg | Bestand |
|---|---|---|---|---|
| Dorfplatz-Untergrund | Iso-Terrain | 64×32, Base + Kanten/Ecken | ComfyUI-Basis → Autotile-Komposition (bestehende Kette) | teilw. (Gras/Erde) |
| Wege, Teich | Iso-Terrain (Blob-47) | 64×32, 3×3-Minimal | bestehen, Stil gegen Referenz prüfen | ja |
| Ufer zu Wasser, Klippen/Wasserfall | Iso-Terrain | 64×32 + Seitenwand | wie Terrain; **Sand + Wasserfall neu** | fehlend (Sand) |
| Häuser, Marktstand, Taverna | Iso-Objekt-Sprite | 128–192 px Feld, Anker unten-Mitte, transparente PNG | AI-Einzelbild + Freisteller (arc-orchestrator-Pipeline) | teilw. |
| Brunnen, Zaun, Wegweiser, Büsche, Bäume | Iso-Objekt-Sprite | wie oben | wie oben | teilw. |
| Händler (NPC) — In-Game | Iso-Figuren-Sprite | Stand + 4 Gehrichtungen, 32–48 px hoch | eigener Sprite-Durchgang | offen |
| Händler/Eber — Portrait/Cutscene | Anime-Illustration | 1024 px+, freigestellt | arc-orchestrator-Prompt-Pipeline (läuft) | Probe 3 |
| Item-Icons (Schwert, Axt, Leder, Schild, Heiltrank, Beute: Wolfsfell/-zahn/Eberzahn …) | Icon | **256×256**, transparent, einheitlicher Lichteinfall | ComfyUI-Einzelbilder, Freisteller, 1 Raster | **fehlt** |
| UI-Rahmen/Buttons | UI-Grafik | 9-Slice | eigene Runde, nicht Teil dieser Freigabe | offen |

Ikon-Umfang für die Testszene orientiert sich an den bestehenden Dev-Items
(`tc_schwert`, `tc_axt`, `tc_leder`, `tc_schild`, `hp_potion`) plus
Standard-Beute (`wolf_hide`, `wolf_meat`, `boar_tusk`) — dieselben Namen wie
in `item_definitions`, Icon-Pfad folgt späterem `item_properties`-Beschluss.

## 5. Entscheidungen vor der Umsetzung (bitte freigeben)

* **A — Geometrie-Vorlage:** das beworbene „Andora-Starter-Pack"
  (`demo_vci`, Lizenz ausdrücklich „free … Andora project use") als
  **Kanten-/Übergangs-Vorlage** nutzen (Kachelformen nachbauen, Textur
  selbst zeichnen) — oder ohne Vorlage rein auf Basis des bestehenden
  Iso-Grundsatzes arbeiten?
* **B — Icon-Lieferweg:** Icons selbst generieren (ComfyUI/arc, Look gemäß
  §1.3) — die Envato-Sets bleiben reine Optik-Referenz. (Empfohlen; Kauf
  externer Sets wäre eine Beschaffungsentscheidung des Nutzers.)
* **C — Reihenfolge:** erster Lieferblock = Iso-Terrain-Komplettierung
  (Sand, Wasserfall, Übergänge) + Objekt-Sprites in Referenz-Perspektive;
  Icons und NPC-Sprites zweiter Block. Einverstanden?
* **D — Ablage:** Ergebnisse wandern aus `.tmp/pimmo/anime-scene/` bewusst in
  den Bestand (`testclient/art/…`); da `testclient/` gitig ist, bleibt
  wie bisher gesondert zu entscheiden, ob Artefakte ins Repo sollen
  (STATUS.md warnt bereits davor).

## 6. Nicht Teil dieses Konzepts

Parallax-/Panorama-Hintergrundschichten für Welt-Szenen (grundsätzlich
ausgeschlossen, §1), Animationen/Spritesheets über die vier Gehrichtungen
hinaus, Sound,
Verpackung/Vertrieb von Asset-Sets, die Kampfreichweite-/Item-Werte-Logik
(Eintrag 27, erledigt) und jede Code-Änderung — Umsetzung ausschließlich
nach Freigabe von §5.
