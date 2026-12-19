# Andora – Assetplanung Testszene (Referenzbilder → Assetklassen)

**Status: Freigegeben (Nutzer, 16.12.2026, §5). Das Grundprinzip ist gesetzt:
Die Welt wird aus Kacheln/Tilesets gebaut, kein Parallax (§1). Umsetzung läuft
in zwei Blöcken (§5 C); Frage A ist mit Befund beantwortet (§5 A).**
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
2. **Iso-Ansicht** (`demo_scr.jpg`, „Isometric Game Maps" — **16.12.
   korrigiert**, siehe §5 A): das echtes Iso-Raster in 2:1-Proportion ist hier
   die **Geometrie-Vorlage** für Grundrisse, Kantengrad und Seitenwände.
   Terrain-Klassen Gras, Erde/Pfad, Stein, Wasser, Sand, Fels — jeweils
   **Base + Übergänge**; Wasser/Felsklippen mit Seitenwänden (Erhöhung).
   Gebäude, Türme/Brunnen, Bäume, Büsche, Zäune und Schilder sind
   **Einzel-Sprites, keine Kacheln** (eigene Regel aus §1, kein Deckblatt-Zitat).
   Das bestätigt und ergänzt die bestehende Entscheidung „Iso endgültig 64×32"
   (STATUS.md §0.2). `demo_vci.jpg` ist dagegen eine **Icon-Tafel**
   („Village Craft Icons", 100 Icons 256×256) und gehört zu Ebene 3.
3. **Ressourcen-Icons** (`Preview_ava.jpg`, `demo_11/2/5/7/8/bb/vci`, Envato-Sets):
   Item-Icons **256×256 px**, gezeichnet, leicht glänzend, einheitlicher
   Lichteinfall oben-links, freigestellt. Abgedeckte Familien: Erze/Balken/
   Edelsteine, Hölzer/Balken, Kräuter/Blätter/Wurzeln, Nahrung/Fleisch/Fisch,
   Stoff/Leder/Fäden, Tränke/Kolben, Schriftrollen/Bücher, Werkzeuge/Werkbank,
   Truhen/Fässer/Säcke, Dorf-Stoff (Nutztier, Feldfrucht, Keramik).

> **Rechtlicher Rand (verbindlich):** die `demo_*`/`Preview_ava`-Bildtafeln
> sind **Wasserzeichen-Vorschauen kommerzieller Envato-Sets**. Sie sind als
> **Look- und Geometrie-Referenz** abgelegt, nicht als Liefermaterial — kein
> Pixel daraus darf ins Spiel. Ein „Starter-Pack" mit einer
> „free … Andora project use"-Formel ist auf **keiner** Tafel belegt und liegt
> in keinem Projektordner (§5 A): ohne tatsächlich bezogenes Paket gibt es kein
> externes Kachelmaterial, das übernommen werden dürfte — gebaut wird aus der
> eigenen Tilefabrik (§2, `Tilefabrik.md`).

## 2. Was bereits besteht (Bestand, gitig-nach `testclient/`-Ignorierung)

| Ebene | Bestand | Zustand |
|---|---|---|
| Top-Down-Kacheln | `art/tileset/andora_anime_tiles_64.png` (Atlas 6×7, 64×64, Autotile-Kanten/-Ecken, Klippen) | fertig, ComfyUI-Basis + deterministische Autotile-Komposition |
| Iso-Kacheln | alt: `art/tileset/iso/andora_anime_iso_tiles.png` (12.11.); **neu: `art/tileset/iso/2026-12-16_terrain/`** — Gras/Erde/Wasser/Fels/**Sand**, 4 Kanten + 4 Ecken je Übergang, Klippen + Front, Atlas 62 Kacheln | Terrain **vollständig** inkl. Wasserfall (Lippe/Front in 3 Phasen/Becken, §5 1b der Tilefabrik); der Testclient lädt seit Iteration 14 diesen Atlas und malt daraus den Iso-Boden (L13-Schnitt I, Nr. 45) |
| Iso-Objekte | alt: `art/tileset/iso/houses/` (Cottage, Taverna, Steinhaus, Marktstand, …); **neu: `art/sprites/2026-12-17_objekte/iso_objekte_atlas.png`** — acht Motive (Eiche/Kiefer/Birke, Cottage/Taverne, Brunnen/Marktstand/Fass) im **Endgroessen-Atlas** (Raster 64×32 + Manifest) | neuer Satz (17.12.), Maßstab 28-px-Figur: Fass 1 Kachel, Marktstand 3×3 mit NPC-Mitte; freigestellt ohne Bodenplatte, Anker unten-Mitte; Sehabnahme offen (`Abnahmen_und_Sichtests.md` K); der Testclient nutzt das Atlas seit den L13-Schnitten II/IV (Flora-Deko, Siedlungen; Nr. 46/48) |
| Blob-47-Wege/Teiche | `autotile47/`, `iso/blob47_*_iso.png` | vorhanden (32er + 64er) |
| Figuren/KI-Proben | Proben 1–3 (14.12., arc-orchestrator); **neu: `art/figuren/2026-12-19_haendler/`** — Händler als Iso-Figur (Stand + 4 Gehrichtungen, Endgroessen-Blatt 32×48, 30 px) | siehe §3; In-Game-Sprite seit 19.12. geliefert (Sehabnahme X) |
| Item-Icons | keine | **neu: `art/icons/2026-12-19_icons/icon_atlas.png`** — 16 Icons im 256er-Endgroessen-Blatt (Raster 4×4 à 256 + Manifest), Stil nach §1.3; Sehabnahme offen (`Abnahmen_und_Sichtests.md` W) |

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
| Ufer zu Wasser, Klippen/Wasserfall | Iso-Terrain | 64×32 + Seitenwand | wie Terrain | Sand + Übergänge + Wasserfall **seit 16.12.** (`2026-12-16_terrain/`) |
| Häuser, Marktstand, Taverna | Iso-Objekt-Sprite | 128–192 px Feld, Anker unten-Mitte, transparente PNG | AI-Einzelbild + Freisteller (arc-orchestrator-Pipeline) | teilw. |
| Brunnen, Zaun, Wegweiser, Büsche, Bäume | Iso-Objekt-Sprite | wie oben | wie oben | teilw. |
| Händler (NPC) — In-Game | Iso-Figuren-Sprite | Stand + 4 Gehrichtungen, 32–48 px hoch | eigener Sprite-Durchgang | **geliefert 19.12.** (Händler nach Probe 3, Endhöhe 30 px — Maß 28-px-Figur —, Endgroessen-Blatt `art/figuren/2026-12-19_haendler/`; Sehabnahme X) |
| Händler/Eber — Portrait/Cutscene | Anime-Illustration | 1024 px+, freigestellt | arc-orchestrator-Prompt-Pipeline (läuft) | Probe 3 |
| Item-Icons (Schwert, Axt, Leder, Schild, Heiltrank, Beute: Wolfsfell/-zahn/Eberzahn …) | Icon | **256×256**, transparent, einheitlicher Lichteinfall | ComfyUI-Einzelbilder, Freisteller, 1 Raster | **geliefert 19.12.** (16 Icons, Endgroessen-Blatt `art/icons/2026-12-19_icons/`; Sehabnahme W) |
| UI-Rahmen/Buttons | UI-Grafik | 9-Slice | eigene Runde, nicht Teil dieser Freigabe | offen |

Ikon-Umfang für die Testszene orientiert sich an den bestehenden Dev-Items
(`tc_schwert`, `tc_axt`, `tc_leder`, `tc_schild`, `hp_potion`) plus
Standard-Beute (`wolf_hide`, `wolf_meat`, `boar_tusk`) — dieselben Namen wie
in `item_definitions`, Icon-Pfad folgt späterem `item_properties`-Beschluss.

## 5. Entscheidungen (Nutzer, 16.12.2026)

* **A — Geometrie-Vorlage: „das Starter-Pack nehmen" — Befund: ein solches
  Pack gibt es nicht.** Beim Nachprüfen (16.12.) ist `demo_vci.jpg` **kein**
  Tileset-Deckblatt, sondern die Envato-Werbetafel **„Village Craft Icons"**
  (Titelzeile „100 icons — 256x256 pixels size"): eine Iso-Dorf-Illustration
  über Icon-Rastern. Kein Kachelraster mit Grund-/Kant-/Eck-Kacheln, kein
  Lizenztext, kein Andora-Bezug ist auf der Tafel sichtbar; die frühere
  Lesart in §1.2 und im Rechtsrand war **nicht belegt** (beides korrigiert).
  Eine Suche nach einem bezogenen Paket ergab nichts (`pimmo/`, `.share/`,
  `.tmp/pimmo/` — nur die Wasserzeichen-Vorschauen in
  `.tmp/pimmo/anime-scene/`, keine Archiv-/Lizenzdatei).
  **Ausführung deshalb:** Geometrie-Vorlage ist `demo_scr.jpg` (echtes
  Iso-Raster) als **abmesste Kantenvorlage** — Kachelformen werden nachgebaut,
  die Textur zeichnet die Tilefabrik selbst; kein Pixel wird übernommen
  (Rechtsrand). **Falls das echte Starter-Pack später vorliegt:** ablegen unter
  `.share/referenz/starterpack/` (Lesen nur für Mensch/Agent, kein Lade-Pfad),
  dann ersetzt es `demo_scr.jpg` in dieser Rolle.
* **B — Icon-Lieferweg: selbst generieren, über unseren ComfyUI.** Bestätigt
  und machbar: der Server ist erreichbar (`192.168.1.70:8188`, HTTP 200,
  16.12. geprüft; `Tilefabrik.md` §3), `stil_icon` und `[icon.*]` in
  `tools/tilefabrik/specs/andora.toml` sowie der Icon-Zweig der Fabrik
  (`build_sprites(..., "icons", 256)`) bestehen bereits. Die Envato-Icon-Sets
  (`demo_11`, `demo_vci`, `Preview_ava`, …) bleiben reine Optik-Referenz.
* **C — Reihenfolge: bestätigt.** **Block 1** = Iso-Terrain-Komplettierung
  (Sand, Wasserfall, fehlende Übergänge) **und** Objekt-Sprites in
  Referenz-Perspektive. **Block 2** = Item-Icons (256×256, Familien nach §1.3)
  und NPC-Sprites. **Stand 17.12.: Block 1 geliefert** — Terrain inkl. Sand
  und Wasserfall (`art/tileset/iso/2026-12-16_terrain/`, Atlas 62 Kacheln)
  und acht Objekt-Sprites (`art/sprites/2026-12-17_objekte/`, seit 17.12. als
  Endgroessen-Atlas 64×32 mit Proportions-Lineal-Vorschau, Eintrag 39); offen
  ist nur noch die Sehabnahme (Abschnitt K dort). **Stand 19.12.: Block 2
  geliefert** — Item-Icons als 256er-Endgroessen-Blatt mit 16 Motiven
  (`art/icons/2026-12-19_icons/`, Eintrag 51, Sehabnahme Abschnitt W) und
  NPC-Figur Händler (Stand + 4 Gehrichtungen,
  `art/figuren/2026-12-19_haendler/`, Eintrag 52, Sehabnahme Abschnitt X).
  Client-Einbau der beiden Blätter folgt mit L12.
* **D — Ablage: die Artefakte kommen ins Repo.** `testclient/` war bisher als
  Ganzes ignoriert, deshalb ist die Ausnahme in `.gitignore` jetzt
  `/testclient/*` + `!/testclient/art` (Git kann kein Kind wieder aufnehmen,
  solange das Elternverzeichnis selbst ignoriert ist). Versioniert ist damit
  der Art-Bestand `testclient/art/` (Atlas-/Sprite-PNGs, `README.md`,
  `STATUS.md`, die Archiv-Skripte unter `art/tileset/src/`); Godot-
  `.import`-Dateien bleiben durch die globale Regel `*.import` draußen.
  Neue Lieferungen: aus `.tmp/pimmo/<aufgabe>/` bewusst hierher kopieren.
  Die STATUS.md-Warnung („Entscheidung offen") ist damit erledigt.

## 6. Nicht Teil dieses Konzepts

Parallax-/Panorama-Hintergrundschichten für Welt-Szenen (grundsätzlich
ausgeschlossen, §1), Animationen/Spritesheets über die vier Gehrichtungen
hinaus, Sound,
Verpackung/Vertrieb von Asset-Sets, die Kampfreichweite-/Item-Werte-Logik
(Eintrag 27, erledigt) und jede Code-Änderung — Umsetzung ausschließlich
nach Freigabe von §5.
