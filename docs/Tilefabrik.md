# Andora – Tilefabrik (KI-gesteuerte Tileset-Erzeugung nach festen Vorgaben)

**Status: umgesetzt (14.12.2026); Iteration 1 nach Nutzerkritik: Stil auf
modernes 2020er-Cel-Shading gezogen, Uebergaenge als weiche Sieblinien
neu gebaut, Schatten-Plaketten per Prompt verbannt. Iteration 2:
Gebaeude-Baukasten §6 (Wand/Dach/Moebel als Einzelteile, Haus-Demo
`vorschau_haus.png`), Ufer als weiche Rang-Blendung, Karte mit organischen
Feldformen. Iteration 9 (17.12., Schritt E — Burg): Turm/Zinne/Tor als
neue Bauteil-Arten aus demselben Material-Vorrat (kein neues KI-Bild),
Montage-Demo `vorschau_burg.png`. Iteration 10 (17.12., Schritt F —
Karten): Biome-Abschnitte in der Spec + prozedurale Generatoren für
Flüsse, Seen und Küsten (Seed ⇒ Karte, kein neues KI-Bild), Demo
`vorschau_generatoren.png`. Iteration 11 (18.12., Schritt G — Höhlen):
Höhlen-Generator aus Seed-Rundwanderpfad mit synthetischen Wandmassen,
Entfernungsdunkelung und Stalagmiten; ein neues KI-Material (Höhlenboden),
Demo `vorschau_hoehlen.png`. Iteration 12 (18.12., Schritt D, Ausbau —
Kultur-Sets): Elfenzugang `wurzelanstieg` + zweiter Hüttentyp
`elfenspeicher`, Dörfer und Lager aus Seed-Positionen
(`_panel_elfendorf`/`_panel_nomadenlager`); zwei neue KI-Bilder,
Vier-Panels-Demo `vorschau_kulturen.png`. Iteration 13 (18.12., Schritt H —
Übergabe): Realm sendet beim Einstieg S2C 29 `WORLD` — Abschnitte als
`(biom, seed, art)`-Tupel statt Assetliste, Integer-Ableitung,
Handreichungs-Export `content/world/biome_andora.json` (Werkzeug ⇒ Realm +
L13-Client), Testclient zeigt Platzhalterfelder; Real-Renderer folgt als
L13. Iteration 14 (19.12., Schritt I — Terrain-Renderer, L13-Schnitt I):
der Testclient malt die WORLD-Abschnitte als echte Iso-Kacheln aus dem
ausgelieferten Block-1-Atlas (F9-Umschaltung, Autoshape, portierter
Karten-Generator; Parität Client↔Werkzeug zellgenau); Handreichung
Version 2 mit `rang`-Tabelle und eingefrorenem `terrain_atlas`-Block.
Schnitt II zu Schritt I (Iteration 15, 19.12. — M7): derselbe Renderer
erhält seinen Bewuchs — Flora-Deko der Biome-Listen aus dem
ausgelieferten Objekt-Atlas (MD5-geprüft, prozedural aus dem
Abschnitts-Seed, fensterunabhängig); Handreichung zusätzlich mit Block
`objekte_atlas`. Schnitt III zu Schritt I (Iteration 16, 19.12. — M8):
Klippen- und Wasserfall-Fronts nach neuer Fallkanten-Regel aus denselben
Atlas-Kacheln (rein darstellend, Parität unverändert 3000/3000).
Schnitt IV zu Schritt I (Iteration 17, 19.12. — M9): Server-Inhaltsübergabe
Siedlungen — der Realm sagt je Abschnitt deterministisch ein Dorf an
(additives WORLD-Feld `siedlungen`), der Client passt die Gebäude-/
Gegenstands-Motive des Objekt-Atlanten einpassend ein (Spirale, Rang ≥ 2,
keine Wandziele); Parität weiterhin 3000/3000.
Schnitt V zu Schritt I (Tiefen-Einbettung der Figuren, Iteration 18,
19.12. — M10): die Spieler-/NPC-Figuren zeichnen im selben
Sprite-Durchsatz des Renderers mit (Pull über `figuren_iso()`) — Bäume,
Häuser und Felsfronts verdecken sie tiefenrichtig; reine Darstellung,
Realm und Weltmodell unberührt.
Schnitt VI zu Schritt I (Renderlast-Fundament, Iteration 19, 19.12. —
M11): Weglass-Regel (unsichtbare Stücke werden nicht gezeichnet) und
Nachzeichnungs-Bremsung (neu nur bei Kamera-/Figuren-/Phasen-Änderung) —
bildgleich nachgewiesen (Alt- und Neu-Render bytegleiche PNGs), Pi4-Vorarbeit
nach `Clientdarstellung_und_Performance.md` § 5.**
**Block 2 Icon-Teil geliefert (Iteration 20, 19.12.): 16 Item-Icons 256×256
aus dem `[icon.*]`-Zweig — `icon_sheet()` legt sie als Endgroessen-Blatt
(`icon_atlas.png` + Manifest) ab (§ 5 Schritt 8), Lieferung
`testclient/art/icons/2026-12-19_icons/`; Sehabnahme Abschnitt W).**
**Block 2-Rest geliefert (Iteration 21, 19.12.): NPC-Figur Haendler nach
`probe3_figuren.png` — Stand + 4 Gehrichtungen als Endgroessen-Blatt 32×48
mit Fabrik-Schattenoval und Richtungs-Schluesseln im Manifest
(§ 5 Schritt 9; Seiten-/Rueckansicht als Textbilder, Gegenseite gespiegelt),
Lieferung `testclient/art/figuren/2026-12-19_haendler/`; Sehabnahme
Abschnitt X. Block 2 ist als Asset umfanglich fertig; der Client-Einbau
der Blätter folgt mit L12.**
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
stil_boden  = "modern anime game world art, 2020s … cel shading, …"
stil_sprite = "…, isolated on solid pure white background, object cut by bottom border, no ground/shadow, …"
stil_icon   = "…, game item icon, isolated on pure white background, …"
stil_wand   = "modern anime game environment art, 2020s cel-shaded …"

[boden.gras]          # 1024²-Basis-Textur → Rauten
prompt = "lush green grass meadow, …"
uebergaenge = ["erde", "wasser", "sand"]   # Kant-/Eck-Kacheln in beide Richtungen

[flora.eiche]         # Sprite auf Weiß → Freisteller, Anker unten-Mitte
prompt = "one single fantasy oak tree, …"
feld = [1, 1]         # Grundfläche in Kacheln (für späteren Fußabdruck/Schatten)

[gebaeude.cottage]    prompt = "…"   feld = [3, 2]
[gegenstand.brunnen]  prompt = "…"   feld = [2, 2]
[icon.heiltrank]      prompt = "…"   # 256×256 Zielkante

[bauteil.wand_fachwerk]                 # Baukasten §6: KI liefert nur Material
typ = "wand"   prompt = "… facade masonry section …"        # 1024×512
[bauteil.dach_ziegel]
typ = "dach"   prompt = "… shingle rows …"                   # 1024×512

[moebel.tisch]                          # Innenraum-Deko, Anker = Kachel
prompt = "one single round wooden tavern table …"   feld = [1, 1]
groesse = 26                            # Zielhoehe in Bildschirmpixeln (§6.6)

[moebel.truhe]                          # Zustandspaar (§6.5): Basis = geschlossen
quelle    = "refbild"                   # Bild aus Referenz-Editierung (App), kein Queue-Job
roh_datei = "moebel_truhe.png"          # liegt in roh/
groesse   = 18
[moebel.truhe_offen]                    # zweiter Zustand: dieselbe Truhe, Deckel auf
quelle    = "refbild"
roh_datei = "moebel_truhe_beute.png"    # aus dem geschlossenen Bild editiert
zustand_von = "moebel.truhe"
groesse   = 23                          # Korpus gemessen gleich wie Basis (§6.5/§6.6)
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

Schritte in `--queue`:

0. **Zustandspaare (Doku §6.5):** Einträge mit `zustand_von` (ohne
   `zustand_bau`) laufen im Zweitpass als **Bild-zu-Bild** (Denoising
   `starke`) aus dem bereits erzeugten Basisbild — Standpunkt und Umriss
   bleiben identisch, nur der Zustand ändert sich. Einträge mit
   `zustand_bau` (z. B. `zudeckeln`) sind reine Bauteile: sie laufen **nie**
   in die Warteschlange, sondern entstehen bei `--build` aus dem fertigen
   Basis-Sprite. Einträge mit `quelle = "refbild"` laufen ebenso **nie** in
   die Warteschlange: `--queue` und `--build` prüfen nur ihr Rohbild in
   `roh/` und übernehmen es auf den erwarteten Pfad (§6.5).

Schritte in `--build`:

1. **Boden**: je Material `seam_mirrored → tex_tile → shear_q` (4×-Feld);
   RAUTE erst zuletzt (`finish_q`) und dann weich runterskalieren.
   Übergangs-Kacheln (Atlas) als wellige Sieblinie entlang der Iso-Kante.
   Ausgabe `iso_atlas.png` + `vorschau_kacheln.png` (4×, beschriftet).

   1b. **Wasserfall** (Regel 16.12., Assetplanung §5 C — entsteht wie die
   Klippen aus dem vorhandenen Material, **kein** zusätzliches KI-Bild): wenn
   `fels` **und** `wasser` in der Spec stehen, baut die Fabrik zusätzlich

   * `wasserfall_lippe` (64×32) — Wasserraute, deren beide **vordere**
     Rautenkanten (SW-/SE-Kante) durch Fels ersetzt sind, darüber 1–2 px
     hell: das Wasser liegt sichtbar *auf* der Kante und fällt darüber weg.
   * `wasserfall_front` (64×64) plus `wasserfall_front_f1`/`_f2` — **drei
     Phasen** für die 3-Bild-Animation (§9): Träger ist exakt dieselbe
     Felsfront-Geometrie wie `klippe_front`, darin ein mittig stehendes
     Fallsband, das sich von 18 px (Sturz) auf 28 px (Aufprall) verjüngt;
     die obersten 4 px des Bands sind aufgehellt (Anströmung über die Kante). Das Band wird **vertikal** durch die ungescherte
     Wasser-Textur geschoben (Phase verschiebt den Zugriff, darum fällt das
     Wasser und rinnt nicht seitlich), beidseitig 2 px Kontaktschatten am
     Fels, 1 px helle Saumkante, unten 5 px Aufprall-Schaum.
   * `wasserfall_schaum` (64×32) — Becken am Fuß: Wasserraute mit Weißanteil,
     der zur Absturzseite (hinten) zunimmt, in drei welligen Bahnen.

   Alle fünf Kacheln haben **keinen Zufallsanteil** (kein `seed_von()` wie bei
   Kanten/Ecken): gleiches Rohmaterial → bitgleiche Kacheln, und die Phasen
   sind durch dieselbe Formel fest aneinander gekoppelt.
2. **Sprites**: Freisteller per Flut_Füllen von den Rändern (Weiß→Alpha,
   Toleranz + De fringe 1 px), Beschnitt, Anker unten-Mitte; keine
   Schattenscheiben im Asset (Schatten ist Client-Sache).
   Gegen Bodenplatten hilft die **Bildvorgabe nicht zuverlässlich** (16.12.,
   drei Prompt-Runden für Fass/Brunnen/Marktstand — flux-schnell malt bei
   cfg 1.0 unabhängig von Negativ- *und* Positiv-Wortlaut einen Rasen-/
   Erdteller unters Objekt; auch Bild-zu-Bild mit Denoise 0,45/0,60 erhielt
   den Teller und verschob nebenbei die Pose). Also deterministische
   Nacharbeit, gestuft:
   * `standzonen_cleanup()` (alle Sprite-Ordner außer `icons/`): spaltenweise
     von der Unterseite; löscht nur kurzen Grün-/Schattenlauf (≤ 16 % Höhe),
     der auf festem Material steht oder frei in der Standzone hängt — ein
     Busch, dessen Laub bis unten grünt, bleibt unangetastet.
   * `tellerbereinigung()` (Einträge mit `teller = 1` in der Spec — aktuell
     nur die drei Tellermotive): Flut_Füllen **von innen** ab der Unterkante
     durch flache/grüne/kühl-schattige Bildpunkte, die Tintenkontur wirkt als
     Mauer; zweistufiger Start (Grün/Schatten ab 88 % Höhe, Flaches nur in
     den letzten 8 Zeilen), danach halbdurchsichtige Schleier und kleine
     freistehende Treibsel-Reste (≤ 0,9 %) in der Standzone. Über 35 %
     getroffener Bildpunkte wird die Nacharbeit verworfen und gewarnt.
3. **Bauteile** (§6): Wandtextur → Segmente an allen vier Rautenkanten
   (`nw/ne/sw/se`) je Variante (Standard/Fenster/Tür, Tür = offener
   Durchlass), Eckpfosten; Schindeltextur → Walm-Dachkappen für alle
   Grundflächen 2×2…4×4 (affine Dreiecksflächen, Anker = Fußpunkt Mitte).
   Ausgabe `bauteil/*.png`.
4. **Möbel**: wie Sprites, Zielordner `moebel/`; Sockel-Killer
   (`randbereinigung`) maskiert anhaftende Grasbüschel/Restschatten am
   unteren Rand. Zielhöhe im Spiel = `groesse` in Bildschirmpixeln (§6.6);
   Zustandspare skalieren einheitlich nach dem Basisbild.
   `zustand_bau`-Folgezustände (`zudeckeln`) werden hier geometrisch aus dem
   fertigen Basis-Sprite gerechnet.
5. **Prüfbilder** (das sieht der Nutzer ab): `vorschau_kacheln.png`,
   `vorschau_sprites.png`, `vorschau_karte.png` (Demo-Karte mit organisch
   geschwungenen Feldformen; Kanten-Regel: rangniedrigeres Material bleibt
   rein, höheres blendet weich ein + Schaumlinie an Wasser),
   `vorschau_haus.png` (Haus aus Einzelteilen: außen mit Dach / innen ohne
   Dach und vordere Wände), `vorschau_bauwerke.png` (prozedurale Montage
   aus demselben Teile-Vorrat, §7) und `vorschau_icons.png`.
6. **Seam-Check** automatisch: je Material Differenzmaß linker-vs-rechter
   und ober-vs-unterer Rand (Nachbarfortsetzung) — Wert > Schwellwert =
   Warnung im Protokoll.
7. **Objekt-Atlas in Endgroesse** (`objekt_atlas()`, Nutzer-Maß 17.12.): die
   fertigen Sprite werden **einmal** auf ihre Spielgröße gebracht und liegen
   danach als **ein 64×32-Kachelraster-Atlas** vor (`iso_objekte_atlas.png` +
   `.json`-Manifest), damit die Proportionen auf der Karte stimmen und der
   Client nicht nachskaliert. Maßstab ist die 28-px-Figur: je Motiv steht die
   Zielhöhe als `end_hoehe` in der Spec (Faustregeln aus dem Nutzerbeispiel:
   Fass = eine Kachel, Marktstand 3×3 Kacheln mittig mit NPC-Platz, Bäume
   4–5, Häuser 6–7 Figurenhöhen). Der Atlas-Block (`cells`) wird aus Höhe +
   Seitenverhältnis auf ganze Zellen aufgerundet, Inhalt unten-Mitte bundig
   gesetzt; Überstand nach oben ist eigene Blockhöhe, der Grundriss `feld`
   bleibt getrennt. Vorschau-Karten zeichnen die Endgroessen und stellen
   `referenzfigur()` (28 px) daneben — so ist der Größenfehler sofort sichtbar.
8. **Icon-Blatt in Endgroesse** (`icon_sheet()`, Iteration 20, 19.12., zu
   `Assetplanung` §4 „Freisteller, 1 Raster“): die fertigen Icons (Zielkante
   256, Schritt 3) liegen zusätzlich als **ein 256×256-Raster-Blatt** vor
   (`icon_atlas.png` + `.json`-Manifest, 4 Spalten, Icon mittig in seiner
   Zelle, transparent). Analog zum Objekt-Atlas gilt: Einsatzgröße ist das
   Blatt, der Client schneidet Zellen und skaliert die Assets nicht nach.
   Das Manifest trägt Zellindex, Pixel-Offset (absolut im Blatt) und
   Zeichengröße je Namen; eine Größenwache weist Icons > 256 px zurück.
9. **Figuren-Blatt in Endgroesse** (`figur_sheet()`, Iteration 21, 19.12.,
   Block 2-Rest): NPC-Figuren (Spec-Klasse `figur`, Stil-Endung `stil_figur`,
   Hochformat 768×1024) liegen wie das Icon-Blatt auf **einem**
   Endgroessen-Blatt — Zelle 32×48, Skalierung auf `end_hoehe` (Maßstab ist
   wieder die 28-px-Spielfigur; der Haendler traegt 30 px), unten-Mitte-Anker.
   Das **Schattenoval malt die Fabrik** einheitlich in die Zelle (die
   Bildlaeufe laufen schattenlos — `stil_figur`); Einsatzgroesse ist wieder
   das Blatt. Das Manifest traegt je Ansicht `haltung` (stand|geh) und
   `blick` (s|w|e|n), damit die Client-Richtungszuordnung nicht an
   Zellnummern haengt. **Richtungs-Pipeline:** Geh-Varianten derselben
   Blickrichtung sind milde Bild-zu-Bild-Paare des Standbilds
   (`zustand_von`, Denoise ~0.5); andere Blickrichtungen dreht Bild-zu-Bild
   bei 4 Schritten nicht um (Denoise bis 0.7 laesst die Frontalpose stehen —
   Befund 19.12.), also laufen Seiten- und Rueckansicht als eigene
   Textbilder mit wiederholtem Identitaetsblock; die **Gegenseite ist ein
   Spiegelpaar** (`zustand_bau = "spiegel"`): gespiegeltes Bild der
   generierten Seite — fuer denselben Charakter spiegelbild-konsistent und
   ein Bildlauf weniger.

Ablieferung: Rohbestand und fertige Blätter bleiben bis zur Abnahme im
Auftragsverzeichnis (`.tmp/pimmo/tilefabrik/…`); nach Freigabe wandern
Atlas + Sprite-PNGs bewusst in den Art-Bestand (`testclient/art/…`; wegen
`testclient/`-Gitignore gilt die bestehende Sicherungs-Regel aus
`Assetplanung_Testszene.md` §5 D).

## 6. Gebäude-Baukasten — Begehbar nach UO-Vorbild (Nutzer, 14.12.2026)

> **Räume sind ohne Kartenwechsel betretbar.** Wie in Ultima Online ist der
> Innenraum einfach *mehr derselben Welt*: eigene Boden-, Wand- und
> Möbel-Teile auf demselben Raster, kein separates Scene-Loading, kein
> Lade-Bildschirm. **Das Haus hat ein Dach; betritt der Spieler das
> Gebäude, verschwindet das Dach (und die vorderen Wände) und der
> Innenraum wird sichtbar.**

Bauregeln:

1. **Einzelteillbarkeit (verbindlich):** Wand, Boden und Einrichtung sind
   **getrennt platzierbare Teile** — kein Haus als ein großes
   Gemälde-Sprite.
   * Boden: ganz normale 64×32-Kacheln (Diele, Platte) — dieselbe
     Kachel-Maschine wie Außenböden.
   * Wand: Segment = eine Rautenkante (64 px), Varianten `standard`,
     `fenster`, `tuer` — bei `tuer` ein **holzgerahmter Durchgang mit dunklem
     Innenverlauf** in der Wand (kein Loch: das Türblatt ist ein eigenes
     Teil), dazu Eckpfosten; zwei Ausrichtungen (Nordkante, Ostkante).
   * Türblatt (`typ = "tuerblatt"`): **bewegliches Einzelteil** im Rahmen
     (Nutzer, 14.12.: „Türrahmen ja, fest gemalte Tür nein — sonst rennt man
     durch eine geschlossene Tür“). Derselbe Rauten-UV-Zuschnitt wie beim
     Wandsegment, identischer Anker; der Client öffnet/schließt es
     (`tuerblatt_segment`, eigene Rohbild-Senkrechttextur).
   * Dach: Kappe je Grundfläche als **echtes Walmdach**: die vier
     Traufecken liegen auf den Grundrissecken **auf Wandoberkante**, die
     Spitze steigt darüber auf; Anker = Grundrissmitte auf Traufebene, ~7 %
     Traufüberstand. Die vorderen Wände bleiben unter der Traufe sichtbar —
     von außen ein normales Haus (Nutzer, 14.12./15.12.; Fix in
     `dach_kappe`/`dach_kappe_felder`).
   * Möbel: Einzel-Sprites wie Deko, Anker = Kachelmitte.
2. **Geometrie deterministisch:** Die KI liefert nur **Material**
   (Fassaden-/Schindelseitenansicht, fugenlos horizontal; Möbel-Einzelbild).
   Wand-/Dachflächen rechnet das Bauprogramm als affin gescherte
   Parallelogramme bzw. Dreiecksflächen (2:1-Regel) — exakt rasterbündig,
   Nachbarteile fugen per Konstruktion.
3. **Sichtbarkeits-Vertrag (Client):** Befindet sich der Spieler im
   Gebäude, blendet der Client **Dach + die zwei vorderen Wände**
   (Süd-Ost/Süd-West) aus — der Innenraum bleibt vollständig sichtbar;
   Wände außerhalb bleiben stehen (UO-Fade). Sortierung weiter nach (x+y).
4. **Server:** kein Zonen-/Dungeon-Konzept nötig — ein Raum sind normale
   Kacheln desselben Gebiets; Begehbarkeit bleibt
   Wegfindungs-/Blockier-Info. Etwaige Protocol-/Blockable-Arbeit ist ein
   **eigener Auftrag**, nicht Teil der Fabrik.
5. **Zustandspaare (Nutzer, 14.12.2026):** „Truhe zu → Truhe auf“, „Tür zu →
   Tür auf“ sind **Sprite-Wechsel auf demselben Anker** — damit das für den
   Spieler wie eine Animation wirkt, müssen beide Bilder **exakt denselben
   Standpunkt, Umriss und Standfuß** haben. Erzeugt die Fabrik beide frei,
   dreht die KI das Objekt gern um 90° und der Wechsel wirkt wie ein fremdes
   Objekt. Drei Mechaniken, je nach Stärke des Zustandswechsels:
   * **Weiche Zustandsänderung** (Farbe/Deko): Spec `zustand_von = "…"` —
     Bild-zu-Bild aus dem Basisbild, `starke` 0.6–0.8 hält Standpunkt und
     Silhouette.
   * **Strukturelle Zustandsänderung per Referenz-Anweisung (Standard,
     vom Nutzer am 14.12. gefordert und belegt):** Spec `quelle = "refbild"`
     + `roh_datei = "…"`. Der zweite Zustand entsteht aus dem **ersten Bild
     plus Anweisung** in einem Referenz-Editier-Workflow der 3D-Studio-App
     („Edit Image with Flux2 Klein/Qwen Image Edit“) — dasselbe Objekt mit
     anderem Zustand, auch strukturell (Deckel auf/zu, Feuer aus). Ergebnis
     nach `roh/` laden (App-Datenpfad `Z:\Projekt\pimmo\…` ⇄ NAS) und von der
     Fabrik normal verarbeiten lassen. Der Fabrikserver (.70, flux1-schnell +
     VAE-Denoise) konnte das selbst bei 0,93 nicht — dort half mehr Denoise
     nicht; was fehlt, ist die Referenz-Injektion, nicht die Stärke.
     App-Exporte haben schwarzen Bildgrund — der Freisteller erkennt die
     Hintergrundfarbe jetzt adaptive am Randmedian.
   * **Deterministischer Ersatz (Fallback ohne KI):** `zustand_bau =
     "zudeckeln"` — das freigestellte Objekt wird analysiert, der dunkle
     Öffnungsstreifen gesucht und der Deckel um genau diese Höhe auf den
     Körper herabgeschoben; Körper, Stand und Anker bleiben Pixel für Pixel
     identisch. Baute den geschlossenen Zustand bis 14.12.; seit Refbild nur
     noch Rückfalloption.
   Maßstab: Refbild-Paare tragen je eine **eigene `groesse`**; sie wird so
   gewählt, dass die **Korpusfront** (detektorisch gemessen, Truhe 147:204 px)
   dem Basisbild entspricht — die offene Truhe ist mit 23 px Spielhöhe also
   korpusgleich mit der geschlossenen bei 18 px, nur der Deckel wächst.
   img2img-Paare skalieren weiter über `moebelskala` nach dem Basisbild.
6. **Proportionen (Nutzer, 14.12.2026):** Maßstab ist die Spielfigur
   (~28 px hoch). Möbel bekommen je Eintrag eine Zielhöhe in Bildschirmpixeln
   (`groesse`), nicht aus der Feldfläche hochgerechnet — eine Truhe ist kniehoch,
   ein Regal kopfhoch, sonst wirken Räume wie Puppenstuben.

7. **Außenwirkung (Nutzer, 14.12.2026):** „Von außen soll das Haus wie ein
   normales Haus aussehen; erst wenn man durch die Tür rein geht, sieht man
   das Innere.“ Daraus: Wandhöhe `WAND_H = 64` px (~2.3 Helden, kein
   Sockelbau), Walmdach auf Wandkopf (siehe 1.), Türblatt schließt den
   Rahmen von außen (siehe 1.), und die Innenansicht erscheint erst durch
   den Ausblend-Vertrag (siehe 3.) — Demo links/rechts in `vorschau_haus.png`.

## 7. Bau- und Landschafts-Sets — prozedurale Montage (Nutzer, 14.12.2026)

> Mehrere unterschiedliche Haus-/Hütten-Sets sowie Landschafts-Sets
> (Grasland, Wüste, Berge, Steppe, Sumpf, Morast, Höhlen), aus denen das
> Bauprogramm **prozedural** einzelne Bauwerke und Gegenden zusammensetzt —
> **kein zweites Haus und keine zweite Höhle sieht gleich aus**, aber alle
> teilen denselben Materialvorrat und dasselbe Raster.

Grundprinzip: Die KI liefert weiterhin **nur Materialien** (§2). Die
Abwechslung kommt aus der **Montage**, nicht aus neuen Bildern:

> **Stil-Vorbilder (Nutzer, 14.12., aus der App):** `roh/vorbild_markt.png`
> (Marktplatz-Szenenbild: Stände mit Streifendach, Karren, Fässer — Vorlage
> für das Set „Markt/Platz“) und zwei Grasland-Isoblätter in `roh/`
> (`1797…273277.png`, `1797…46310.png`: Pfade, Felskanten, Ufer) zeigen das
> Zielbild der Landschafts-Sets (§7 Schritt D). Es sind durchgehende
> Szenenbilder, keine Rasterkacheln — Bezug für Prompts und Montage, nicht
> direkt verbaubar.

1. **Bausatz (Set)** = ein Satz Teile in der Spec (`[set.x]` geplant):
   Wandmaterialien (Fachwerk, Stein, Lehm, Rinde …), Dachmaterial, Tür/Fenster,
   Grundflächen-Min/Max, Dachform (**Walm oder Giebel**), **Stockwerke (1–2)**,
   Turm ja/nein, Traufhöhe. Ein Dorf mischt mehrere Sets (Bauerndorf,
   Steinhäuser, Burg).
2. **Montageplan aus Seed:** Grundfläche, Materialwahl, Zahl und Lage von
   Türen/Fenstern, Dachform und -höhe werden deterministisch aus einem Seed
   gezogen (eigener Zufallsstrom je Bauwerk). Server sendet später nur
   `(set, seed, position)` — das Haus ist daraus bitgenau rekonstruierbar.
   Bereits umgesetzt: `vorschau_bauwerke.png` zeigt dieselben Teile in
   vier verschiedenen Zusammensetzungen.
3. **Burg/Gruppe:** höhere Wände, Zinnen als eigener Wandstreifen, Türme als
   1×1-/2×2-Segmente mit Pyramidendach, Torhaus = Türwand + Dachbrücke
   (folgen als eigene Bauteil-Arten).
4. **Landschafts-Sets (Biome):** je Biome Palette aus Bodenmaterialien +
   Übergangsregeln + Deko-Liste + Wabbel-Parameter der Feldformen
   (Schwellenwert-Rauschen wie bei der Teichküste) + Gewässerdichte.
   Andoras grüne Testkarte ist Biome 1; Wüste (Sand/Fels/Oase), Steppe
   (Gras-/Erde-Mischung), Sumpf/Morast (Wasser/Schlick/Sumpfgras + Totholz),
   Berge (Fels/Klippen/Schnee) und Höhlen (dunkler Felsboden,
   Stalagmiten-Deko, verengte Gänge) folgen als Spec-Abschnitte.
5. **Höhlen:** dasselbe Prinzip — Felswände als Baukasten, Decke =
   Nicht-Begehbar plus dunkle Randabdunkelung (Später Client), Gänge aus
   Seed-Rundwanderpfad; verschiedene Höhlen-Typen = andere Material-und
   Deko-Sets (Moos, Pilzadern, Kristalle sind neue Materialien, kein Code).

Reihenfolge der Schritte: A) Montage-Demo aus bestehenden Teilen
(umgesetzt), B) Giebeldach + Giebelwand-Dreiecke + zweites Stockwerk
(umgesetzt, Nutzer 15.12.: „ein Gebäude kann auch 2 Stockwerke haben
oder ein V-Dach“; Iteration 6 am 15.12. vom Nutzer angenommen: „fürs
erste ok nehmen wir, was die grafik angeht können wir später noch dran
feilen“), C) **Wand-Sorten und Variationen** (umgesetzt, Iteration 7 —
Nutzer 15.12.: „wir brauchen definitiv mehr sorten und variationen von
wänden, das sieht nach einem minimum aus“), D) **Kultur-Sets Elfen und
Nomaden** (Nutzer 15.12.: „Wir haben auch ein Elfen Volk in den Wäldern,
da müssen die häuser entsprechend aussehen und mit brücken verbunden
werden kleine hütten räume im baum stil und wir haben ein Volk das aus
Nomaden besteht die haben nur Zelte“, umgesetzt, Iteration 8), E) **Turm/Zinne/Tor**
(umgesetzt, Iteration 9 — Burg-Baukasten, Detail unten), F)
~~Biome-Sections + prozedurale Karten-Generatoren (Flüsse, Seen,
Küstenlinien)~~ (umgesetzt, Iteration 10 — Detail unten), G) ~~Höhlen-Generator~~
(umgesetzt, Iteration 11 — Detail unten), ~~Kultur-Set-Ausbau~~ (umgesetzt,
Iteration 12 — Ausbau-Block unter „Schritt D im Detail"), H) ~~Übergabe an
Server/Client (Seed
statt Assetliste im Protocol — eigener Auftrag)~~ (umgesetzt, Iteration 13 —
Detail unten). Der eigentliche Client-Renderer wird in L13-Teilschnitten
geliefert: ~~Terrain-Grundrenderer~~ (umgesetzt, Iteration 14 — Schritt I,
Detail unten), ~~Deko-Ebene Flora aus dem Objekt-Atlas~~ (umgesetzt,
Iteration 15 — Schritt I Schnitt II, Detail unten), ~~Klippen-/
Wasserfall-Ebene~~ (umgesetzt, Iteration 16 — Schritt I Schnitt III,
Detail unten), ~~gebäude-/gegenstand-Motive mit Server-Inhaltsübergabe~~
(umgesetzt, Iteration 17 — Schritt I Schnitt IV, Detail unten),
~~Tiefen-Einbettung der Platzhalter-Figuren~~ (umgesetzt, Iteration 18 —
Schritt I Schnitt V, Detail unten), ~~Renderlast-Fundament: Weglass-Regel
und Nachzeichnungs-Bremsung~~ (umgesetzt, Iteration 19 — Schritt I
Schnitt VI, Detail unten); Rest: Entity-Sprites (Block 2, ersetzt
die Scheiben an derselben Durchsatzstelle), Chunk-Texture-Batching
(Zielplattform-Test), Kampf-/Quest-UI).

Schritt D im Detail (Kultur-Sets): Völker sind keine neuen Bauteil-Arten,
sondern **Sets aus bestehenden Klassen** — das hält den Baukasten klein.
* **Elfen (Wald):** `flora.elfenbaum` (Riese mit Laubkuppel) und
  `gebaeude.elfenhuette` (gewachsene Holz-Kapsel mit Balkonring) werden
  auf einer **Plattformhöhe** (Konstante `ELFEN_PLAT_H`, ein Wert für die
  ganze Welt) zusammengesetzt: Hütte auf den Stamm, Laubkuppel dahinter.
  **Brücken sind prozedural**: ein Bohlenweg aus Dielen-Textur mit
  Seilen, verlegt zwischen zwei Plattform-Ankern im Raster (Länge =
  Kachelachse, Richtungen NE/NW); Höhe immer exakt `ELFEN_PLAT_H`, damit
  jede Kombination bündig schließt. Am Boden stehen Leiter/Wurzelanstieg
  als Zugang ~~(später)~~ (Iteration 12: `gegenstand.wurzelanstieg`). Sichtbarkeits-Vertrag wie beim Haus: beim Betreten
  blendet der Client Kuppel + vordere Wande.
* **Nomaden:** Zelte als Boden-Einzelteile (Anker unten-Mitte, wie
  Gegenstände): `zelt_klein` (Kegel), `zelt_mittel` (Firstzelt),
  `zelt_gross` (Jurte des Anführers) + `lagerfeuer` — das Lager entsteht
  prozedural aus Seed-Positionen. Die große Zeltbahn ist als künftiges
  begehbares Innere vorgemerkt (Teppich-Boden statt Dielen, gleiche
  Freischalt-Regel wie Häuser); V1 liefert sie als geschlossenes Zelt.
  Umsetzung (Iteration 8): `vorschau_kulturen.png` zeigt beide Sets —
  Elendorf mit drei Bäumen, Kapselhütten auf `ELFEN_PLAT_H = 84` px und
  prozeduralen Seilbrücken (Bohlenweg + Seillaennen + Pfosten, Länge aus
  Kachelachse); Nomadenlager auf Sand mit Jurte, zwei Firstzelten, zwei
  Kegzelten, Lagerfeuer und Fass. Die Hütten sitzen in der Laubkuppel
  (KI-Rohling bringt Stammfuß und Balkonring selbst mit), die Brücken
  schließen an den Balkonanlegern an.

Schritt D, Ausbau (Iteration 12, 18.12. — M4): die zwei offenen Zusagen des
Schritts — **Elfenzugang** und **prozedurale Seed-Positionen** — sind jetzt
drin, dazu ein zweiter Elfen-Hüttentyp:

* **Zugang `gegenstand.wurzelanstieg`** (ein neues KI-Bild): Wurzelfolie mit
  Trittstufen, Boden-Anker unten-Mitte wie die Zelte. Im Demo auf
  `ELFEN_PLAT_H + 14` px skaliert, damit die oberste Wurzel bündig an der
  Plattformkante endet; steht vor dem Stammfuß des Baums, den die Hütte
  bewohnt. Eine prozedurale SeilLeiter bleibt möglich, ist aber nicht nötig.
* **Zweiter Hüttentyp `gebaeude.elfenspeicher`** (ein neues KI-Bild):
  kompakter Speicher-Kolben auf derselben `ELFEN_PLAT_H` — weil Höhe eine
  Konstante ist, schließen Brücken an ihm genauso bündig an wie an der
  Hütte (kein neuer Anker-Mechanismus). Weitere Hüttentypen je Kultur =
  je eine `[gebaeude.*]`-/`[gegenstand.*]`-Zeile in der Spec.
* **Lager und Dörfer aus Seed-Positionen**: `_panel_elfendorf(seed, …)` setzt drei
  Bäume (Mindestabstand im Raster, Baumhöhen-Skalen 0,92–1,08), weist jedem per
  Seed Hütte oder Speicher zu und verlegt Brücken zwischen allen Plattformen
  in Kachelnähe; `_panel_nomadenlager(seed, …)` stellt das Lagerfeuer in die Mitte
  und die Zelte in einer besetzten Ring-Zuteilung darum (Jurte innen,
  Firstzelte mittlere Ringhälfte, Kegzelte Rand, Fass dazu). Gleiches Seed ⇒
  gleiches Lager — dieselbe Determinismus-Regel wie die Karten aus F/G.
* **Prüfblatt**: `vorschau_kulturen.png` zeigt jetzt **vier Panels**
  (2×2): je zwei Elendorfer und zwei Nomadenlager mit verschiedenen Seeds.
* **Grenze:** Begehbares Zelt-Innere und Elfen-Sichtbarkeits-Vertrag bleiben
  Client-Themen (Schritt H); die Dörfer sind Werkzeuge-Demos, kein Server-
  Generator.

Schritt B im Detail: Die Dachform ist ein Parameter von `dach_kappe`
(`form = "walm" | "giebel"`). Beim **Giebel** läuft der First parallel zu
einer Kantenrichtung; die zwei Trapezflächen neigen zur Traufe, an den
Giebelenden steht je ein **Wand-Dreieck** (Giebelwand, Material =
Wandtextur) vom Wandkopf bis zum First. Die Traufe bleibt auf
Wandoberkante, der First steigt `rh` darüber. **Stockwerke** stapeln
denselben Wandkranz (`stockwerke = 1 | 2`): die Obergeschoss-Wände sitzen
um `WAND_H` höher, das Dach entsprechend um `stockwerke · WAND_H`; die
Tür bleibt im Erdgeschoss, Fenster dürfen oben wiederholt werden. Der
Grundriss, die Möbel und der Innenraum der Demo bleiben das Erdgeschoss
(der Client blendet Obergeschoss/Dach beim Betreten aus). Die
sichtbare Giebelwand wird **prozedural** gemalt (Putzgrund in der
Mittellage der Wandtextur, darauf Fachwerk-Balken: Rand, Riegel, Stuhl,
Streben) — texturbasiertes Sampling kippt bei kleinem Grundriss zu
breiigen Streifen; so passt sich der Giebel jedem Wandmaterial an.
Grüne Moos-Sprenkel aus den KI-Rohbildern wäscht `dach_tex_feld`/
`wand_tex_feld` vor dem Kacheln per Nachbarschaftsmittelwert heraus.

Schritt C im Detail: Jede Wand-Sorte ist ein `[bauteil.wand_*]`-Abschnitt
und erzeugt automatisch alle vier Rautenseiten × Varianten
(Standard/Fenster/Tür), passt zu beiden Dachformen und färbt die
prozeduralen Giebel ein — neue Sorte = neue TOML-Zeile, kein Code.
Der Nutzer will die Familien **Holz, Stein, Fachwerk** (15.12.: „holz und
stein dazu fachwerk als wände“); je drei Sorten im Bestand: Holz =
Stamm (`wand_block`) und Vertikalbrett (`wand_bretter`) plus Fachwerk als
Holzbausparten, Stein = Bruchmauerwerk (`wand_stein`), Feldstein-
Bruchstein (`wand_bruchstein`), feine Quader (`wand_stein_quader`), Fachwerk
= klassisch (`wand_fachwerk`) und dicht gezimmerte Altform
(`wand_fachwerk_alt`). Zusätzlich in der Spec als Biome-Reserve:
Backstein (`wand_backstein`), Lehm/Adobe (`wand_lehm`, Wüste) und Verputz
(`wand_putz`). Mit Dach- und Bodenvariationen wächst so das Haus- und
Biome-Toolkit ohne neue Bauteil-Arten.

Schritt E im Detail (Burg-Baukasten, Iteration 9, 17.12. — M1):
Turm, Zinne und Tor sind **neue Bauteil-Arten am bestehenden Material**,
kein einziges neues KI-Bild (Prinzip §7: Abwechslung aus der Montage).

* **Burg-Mauer = Wand-Sorte mit `burg = 1`** (Spec-Flag, aktuell
  `wand_stein_quader` — „höhere Wände, Zinnen“): solche Wände erzeugen in
  `build_bauteile` zusätzlich zwei Teilfamilien. Neue Sorte als Burgmauer
  = eine TOML-Zeile mit `burg = 1`, kein Code.
* **Torwand** — Wandvariante `tor` je Seite: breiter Spitzbogen-Durchlass
  (Durchgang dunkel mit Bodenlicht, steiniger Bogenrahmen, **kein
  Türblatt** — das Tor steht offen, der Durchgang ist Sichtachse).
* **Zinnenkranz** — eigener Wandstreifen `zinnen_{wand}_{seite}` wie ein
  Wandsegment an der Rautenkante, aber nur `ZINN_H = 22` px hoch:
  gezackte Kopfzone (Zähne aus der Wandtextur, Kerben halb so hoch und
  kalt abgedunkelt = Wehrgang-Schatten), helle Tropfkante auf jedem Zahn,
  Tinten-Silhouette. Er sitzt **über dem letzten Stockwerk** und ersetzt
  dort das Dach — Mauerzüge und Burgringe bekommen ihn als Abschluss.
* **Turm** = bestehender Wandring mit mehr Stockwerken (die Hausregel §6
  „Stockwerke“ trägt den Turm, Tür/Fenster-Varianten funktionieren wie
  gehabt) + **Pyramidendach** (`form = "pyramide"` wie Walm, aber First
  in der Spitze und deutlich steiler) für die quadratischen Türme 1×1,
  2×2 und 3×3 — `dach_pyr_{n}x{n}`.
* **Torhaus** = Türwand + Dachbrücke (Montage in einem Bild): zwei 1×1-
  Türme flankieren ein Torjoch (Kerbseite = `tor`-Wand, Zinnenkranz
  obenauf); zwischen den Turmköpfen liegt die **Dachbrücke** — ein
  Dielensteg auf Traufhöhe, steinerne Wehrbrüstung an beiden
  Längsseiten, kleines Giebeldach (Grundriss 3×1) als Überdeckung. Sie ist reines
  Zusammensetzen: Dielen-Bodenfeld (aus `boden.dielen`), Wandtextur für
  die Brüstung, Giebelkappe aus dem Dachmaterial.
* **Montage-Demo `vorschau_burg.png`** (vier Bauten, Seed-Regel wie §7
  Punkt 2 — gleiches Seed ⇒ gleiches Bauwerk): Wachturm (1×1, 2 St.,
  Pyramidendach), Bergfried (2×2, 3 St., Pyramidendach), Mauerzug (3×1,
  2 St., Zinnenkranz ohne Dach) und das Torhaus mit Dachbrücke.
  Protokoll/Server bleiben unberührt: Die Übergabe `(set, seed,
  position)` ist Schritt H (= L12).

Schritt F im Detail (Biome + Kartengeneratoren, Iteration 10, 17.12. — M2):
Karten entstehen **prozedural aus einem Seed**; die KI liefert weiterhin nur
Materialien (§2) — kein einziges neues KI-Bild, keine neue Kachelart.

* **Biome-Sections in der Spec** (`[biom.andora]`, `[biom.steppe]`,
  `[biom.wueste]`, `[biom.sumpf]`): jedes Biome ist **ein TOML-Abschnitt,
  kein Code** — `materialien` (Flachland → Hochland, nur vorhandene
  Boden-Materialien), `wasser`/`strand` (Wasser- und Ufermaterial, `strand`
  darf leer sein), `pegel` (Höhe, unter der Wasser steht = Gewässerdichte),
  `strand_breite`, Rausch-Parameter `skala`/`oktaven`/`kurve` (Wabbel-
  Parameter der Feldformen, §7 Punkt 4) und `deko` (Sprite-Schlüssel wie
  `flora.eiche`, die auf dem Flachland-Material streuen). Neue Biome mit
  vorhandenem Material = ein Abschnitt; neues Material = eine `[boden.*]`-
  Zeile (§5-Mechanik unverändert).
* **Höhenfeld-Generator** `karten_generator(seed, biom, art, …)` ->
  Feldkarte `(x, y) -> material`: deterministischer Wert-Rausch-`fbm`
  (Gitter + Smoothstep, vier Oktaven, Seed zerlegt sich in unabhängige
  Teilströme) als Relief; die drei **Bauarten** setzen das Wasser:
  `seen` = Relief unter `pegel` läuft voll (Seen unterschiedlicher Größen),
  `kueste` = Relief kippt mit der Ost-West-Neigung, die Küstenlinie
  rauscht aus dem Rauschen, plus Binnensee, `fluss` = gewundenes Flussband
  (Integrationslauf mit Rausch-Lenkung, Breite rauscht, Quellsee am Lauf-
  anfang) durchs Relief. Danach überall dieselbe Land-Regel: **Strand-Ring**
  (alle Landkacheln innerhalb `strand_breite` am Wasser werden `strand`) und
  Materialband nach Höhe — flachlandbetont verschoben (Höhe hoch 2,4, Hochland
  bleibt selten). Bänder nutzen nur **flachentaugliche** Materialien: Klippen-
  risse wie `fels` sind von oben falsch, ein Berg-Biome bekommt dafür erst
  eine eigene `[boden.*]`-Zeile (neues Material, kein Code). Die Blenden müssen nichts Neues: Ufer, Flussufer
  und Dünenkante entstehen durch die bestehende Rang-Blendung (Wasser
  schäumt, Sand rückt weich ein), Kanten- und Eckkacheln greifen wie gehabt.
* **Vorhandene Mal-Mechanik wird geteilt**: der Fliesen-Maler aus
  `vorschau_karte` ist als `kacheln_malen(canvas, feld, tiles, qf, pos)`
  ausgegliedert; Handmuster-Karte und Generator-Karten malen **denselben
  Code** — die Generator-Vorschau beweist damit zugleich, dass die Kacheln
  eine generierte Welt bauen. Deko-Sprites stehen per Seed-Zufall auf dem
  Flachland-Material (Endgröße aus der Spec, Malreihenfolge nach Iso-Tiefe).
* **Montage-Demo `vorschau_generatoren.png`** (vier Karten, je 12×10
  Kacheln): Andora-Flusstal (Seed 7), Andora-Seen (Seed 11), Andora-Küste
  (Seed 5) und — Selbes Seed 11, anderes Biome — Wüsten-Seen: gleiches
  Relief, weniger Wasser (niedriger `pegel`), Sand statt Gras; das zeigt
  Biome × Generator als **unabhängige Achsen**. Gleiches Seed ⇒ bitgleich
  dieselbe Karte (Server sendet später nur `(biom, seed, art)` — Schritt H).
* **Grenze:** Die Generatoren laufen im Werkzeug und beweisen die Kacheln;
  der Server-Generator (Übergabe ins Protocol) bleibt Schritt H. Die
  Handmuster-Demo `vorschau_karte.png` bleibt unverändert erhalten
  (Abnahme-Punkt K referenziert sie).

Schritt G im Detail (Höhlen-Generator, Iteration 11, 18.12. — M3):
Höhlen nutzen **dieselbe Generator-Maschine wie Schritt F** — Biome-Abschnitt,
Seed ⇒ Karte. Ein einziges **neues KI-Material** kommt dazu (`[boden.hoehle]`,
nasser dunkler Höhlenschotter — KI liefert Materialien, §2), alles andere ist
Montage aus dem Bestand:

* **Wand = synthetische Kachel** `hoehlenwand`: die bestehende Fels-Textur
  von oben, dunkel-blau-grau geschoben, mit Tintenrand — gebaut in
  `build_boden`, kein KI-Bild. Sie ist **nicht begehbar**; die Decke bleibt
  später Client (= „Nicht-Begehbar plus dunkle Randabdunkelung", §7 Punkt 5),
  andoras Vorschau zeigt stattdessen die **Entfernungsdunkelung**: Boden-
  kacheln werden mit wachsender Wandnähe sanft abgedunkelt.
* **Gänge aus Seed-Rundwanderpfad** `hoehlen_generator(seed, biom, …)`:
  ein Wanderer mit Rausch-Lenkung gräbt 1–2 Kachel breite Gänge, in
  Abständen öffnen sich **Hallen** (Wabbel-Blobs, `hallen`-Dichte im
  Biome-Abschnitt); nicht gebuddelte Kacheln sind Wand. Der Randgürtel
  bleibt stehen — die Karte zeigt Höhlen-Innenraum, ein Welt-Portal ist
  Schritt H.
* **Wasser** = Pfützen Seen in Hallen: Grundflächen-Kacheln unter
  Rauschschwelle `pegel` werden zu `wasser` (Ufer = Grundfläche, kein
  Strand); die Schaum-Randung der Rang-Blendung arbeitet mit.
* **Stalagmiten** sind eine **werkzeug-eigene Deko-Art** (`stalagmit_part()`:
  verjüngter Streifen aus der Wandtextur, Tinten-Silhouette, helle
  Tropfkante — Mechanik wie die Zinnen aus Schritt E), sie stehen per Seed
  auf Grundfläche direkt an Wänden. Weitere Höhlen-Typen (Moos, Pilzadern,
  Kristalle) sind je ein neuer Biome-Abschnitt plus `[boden.*]`/`[flora.*]`-
  Zeile — neue Materialien, kein Code (§7 Punkt 5).
* **Biome-Abschnitte:** `[biom.hoehle]` (trocken: kaum Wasser) und
  `[biom.hoehle_see]` (Seenhallen: hoher `pegel`) — zwei Kartentypen aus
  einem Generator, wieder **eine TOML-Stelle pro Typ**.
* **Montage-Demo `vorschau_hoehlen.png`**: vier Karten (je 12×10),
  trockene Gänge (Seed 7), Labyrinth (Seed 31), zwei Seehallen (Seed 12, 44)
  — mit Wänden, Dunkelung und Stalagmiten.
* **Grenze:** Welt-Anschluss/Übergabe (Schritt H) und echte Beleuchtung
  (Client) offen.

Schritt H im Detail (Übergabe — Seed statt Assetliste, Iteration 13,
18.12. — M5 = L12): das Protocol kannte nie eine Assetliste (Begriff nur in
den Docs) und der Realm erzeugte nie Karteninhalt — dieser Schritt **baut
die Brücke**: der Realm wird zum Ansager von Welt-Abschnitten, der Client
(der echte Renderer folgt in L13) bezieht alles Weitere aus Werkzeug-Export.

* **Neue Nachricht S2C 29 `WORLD`** (Push, seq 0, beim Einstieg direkt nach
  `WEATHER`; Muster: additiv wie 26, keine C2S-Antwort):
  `{world_seed, tile_m, section:{w,h}, origin:{i,j}, cols, rows,
  sections:[{i,j,biom,seed,art}, …]}` — row-major ab `origin`. `biom` ist
  der Biome-Key des Werkzeugs (`andora`, `wueste`, …), `seed` die
  Abschnitts-Saat, `art` die Bauart (`seen|kueste|fluss` für
  Karten-Generatoren, `hof` für Höhlen). **Der Server schickt Tupel, niemals
  Kacheln, Dateinamen oder Asset-Listen** — Weltinhalt =
  `(biom, seed, art)`; Darstellung bleibt Client (§ `architecture.md`:
  „Realm liefert Spielzustand, Client entscheidet die Darstellung").
* **Raummaß-Vertrag** (steht auch im Export, damit L13 identisch rechnet):
  Abschnitt 12×10 Kacheln, 1 Kachel = 2,0 m (`tile_m`), Einstieg-Fenster =
  Radius 2 um die Spielerkachel (`floor(koordinate/tile_m)`) ⇒ 5×5 = 25
  Abschnitte. `world_seed` kommt aus `config.env` (`WORLD_SEED`, Standard
  20261218), Radius über `WORLD_RADIUS`.
* **Abschnitts-Ableitung ist reines Integer-Hashen** (kein Floating-Point —
  damit sprachübergreifend bitgenau): pro Sektion `(i, j)` ein
  splitmix64-Finalizer über `world_seed + i·0x9E3779B97F4A7C15 +
  j·0xC2B2AE3D27D4EB4F` (u64, wrap-around); Biome-Index = `h mod K` über den
  nach Key **sortierten** Karten-Biomen, Bauart-Index = `(h ≫ 32) mod A`,
  Abschnitts-Seed = `splitmix64(h ^ 0xD1B54A32D192ED03) & 0x1F_FFFF_FFFF_FFFF`
  (53-Bit-Maske, damit der Seed als JSON-Zahl double-sicher beim Client
  ankommt). Höhlen-Biome
  (Generator `hoehlen`) sind für Oberflächen-Fenster ausgeschlossen. Die
  Ableitung ist die **Standardsetzung des Servers**; gesendet werden die
  fertigen Tupel, sodass Sonder-Abschnitte (Quest-Gebiete) später gezielt
  überschrieben werden können, ohne das Protocol zu ändern.
* **Registry-Handreichung vom Werkzeug:** `tilefabrik.py --build` schreibt
  `handreichung_andora.json` — Biome-Tabelle aus den `[biom.*]`-Abschnitten
  (`generator`, `arten`, Materialien, Rausch- und Deko-Parameter),
  Raummaß-Vertrag, Hash-Formel als Text und MD5 der Auslieferungen
  (`iso_atlas.png`, `iso_objekte_atlas.json`). Installierte Fassung:
  `content/world/biome_andora.json`; **der Realm bettet sie per
  `include_str!` ein** (offline-testbar, versioniert, kein Laufzeit-IO;
  nach Spec-Änderung: Export kopieren + Realm neu bauen). Der L13-Client
  liest **dieselbe** Datei — ein Export, zwei Verbraucher.
* **Testclient (nur Konsum-Beweis, kein Renderer):** `shared/protocol.gd`
  spiegelt ID 29; `tc_main.gd` nimmt `WORLD` an, `tc_world.gd` setzt die
  Abschnitte als **Platzhalter-Felder** (je Biome eine Farbe, Randlinien,
  Beschriftung `biom/art/seed`) auf die bestehende Platzhalterwelt — Sicht-
  bar ist die Übergabe, gemalt wird sie in L13.
* **Normativ bleibt das Werkzeug:** die Feld-Generatoren
  (`karten_generator`/`hoehlen_generator`) wandern **nicht** in den Realm —
  der Server braucht heute keine Kollisionsfelder, und die
  Float-Rausch-Bitgenauigkeit über Sprachgrenzen ist bewusst **kein**
  Übergabe-Vertrag (Integer-Tupel sind es). Ein Goldener-Test fixt die
  25er-Fenster des Standard-Seeds; Parität Client↔Werkzeug prüft L13.
* **Grenze:** echter Iso-Renderer (L13), Sonder-Abschnitte aus der DB,
  Portal/Übergang in Höhlen-Sektionen, Biome-Heißwechsel ohne Neubau.

Schritt I im Detail (L13-Teilschnitt Terrain-Renderer, Iteration 14,
19.12. — M6): L13 ist in der Roadmap breit formuliert (Kampfdarstellung,
Führungs-Feedback, Quest-/Handels-/Post-UI in finaler Form) und wird in
Teilschnitten geliefert. **Dieser erste Teilschnitt malt den Boden**:
der Testclient ersetzt die Platzhalterfelder der WORLD-Übergabe durch
echte Iso-Kacheln aus dem ausgelieferten Atlas — ohne neuen
Server-Vertrag, ohne neue KI-Bilder (§ 7 Grundregel), ohne Eingriff in
`testclient/art/` (Auslieferungen laufen weiterhin über den Nutzer,
Abnahme Punkt P).

* **Atlas-Index-Vertrag (Handreichung Version 2):** der ausgelieferte
  Block-1-Atlas (`testclient/art/tileset/iso/2026-12-16_terrain/
  iso_atlas.png`, 62 Kacheln in einer Zeile, je 64 px + 2 px Steg,
  Höhe 72) liegt in **alphabetischer Kachelnamen-Reihenfolge** — wie ihn
  das Werkzeug speichert. Die 62 Namen sind amtlich rekonstruiert:
  Werkzeug-Stand `6990744` (16.12.) mit Spec von dort, aber ohne die
  Roh-Texturen von `dielen`/`platten` (die gab es am Auslieferungstag
  noch nicht — sie wurden übersprungen, deshalb 62 statt 64); die ersten
  und letzten Atlaspositionen decken sich bildlich mit den beschrifteten
  Zellen des ausgelieferten `vorschau_kacheln.png` (Atlas und Vorschau
  stammen aus Läufen desselben Namensbestands). Die Export-Datei
  `content/world/biome_andora.json` enthält ab Version 2 den festen
  Block `terrain_atlas` (`datei`, `md5`, `kacheln` mit Name + Raster
  64×32/64×64) plus die Rang-Tabelle (`rang`) des Ufer-Systems; der
  Realm liest die zusätzlichen Schlüssel ignorant (Value-Parsing),
  der Client prüft die Atlas-MD5 vor dem ersten Strich und fällt bei
  Abweichung sichtbar auf die Platzhalterfelder zurück. Neue
  Atlas-Auslieferungen ersetzen den Block bei der Übergabe (Punkt P).
* **Feld-Parität (Client↔Werkzeug):** der Client portiert
  `karten_generator` wörtlich (`hash1`/`hash2`/`rausch_1d`/`fbm_feld`,
  Band- und Spiegelungsregeln, `seed_von` = SHA-256[0:8] über dem
  UTF-8-Text) auf IEEE-doubles — Godot 3 rechnet `float` als double und
  holt `sin`/`atan2`/`hypot`/`pow` aus demselben glibc wie Python. Die
  Übereinstimmung ist **kein Protocol-Vertrag** (§ 7 Schritt H), sondern
  eine geprüfte Eigenschaft: der Offline-Paritätsnachweis vergleicht das
  Materialgitter des Clients mit dem des Werkzeugs für das goldene
  Fenster (25 Abschnitte à 12×10) und meldet Zellentellungen; Ziel 0.
* **Autoshape-Entscheidungstafel (diskrete Atlas-Kacheln):** pro Kachel
  mit Material `m` gelten — wie im Werkzeug-Maler — die vier Kanten-
  nachbarn (`min_u` = x−1, `max_u` = x+1, `min_v` = y−1, `max_v` = y+1)
  und vier Ecknachbarn (`nw` = (−1,−1) … `se` = (+1,+1)) als „flacher",
  wenn ihr Rang (`rang`-Tabelle) niedriger ist. Genau ein flacher
  Kantennachbar ⇒ `kante_<nm>_auf_<m>_<d>`; nur ein flacher Ecknachbar (seine
  zwei Seitenkanten sind nicht flach) ⇒ `ecke_<nm>_auf_<m>_<c>`; mehrere
  Einbauten ⇒ der flachste Werkstoff, eine Kantenkachel an seiner
  ersten Richtung (Ecke, wenn nur Ecken flach sind); fehlt die
  Kombination im Atlas (kein Übergangspaar) oder liegt die Zelle am
  Außenrand des Weltfensters (Nachbarn fehlen) ⇒ Grundraute `<m>`. Das
  ist die **diskrete** Regel; die
  Pixel-Blendung des Werkzeug-Malers wird nicht übernommen (der Atlas
  trägt die Übergänge als fertige Kacheln).
* **Iso-Projektion (Eigenzeichnung nach `tileset/STATUS.md` § 0.5):**
  Kachelkoordinaten `fx = x_m/tile_m`, `fy = y_m/tile_m`;
  `px = (fx − fy)·32`, `py = (fx + fy)·16` relativ zur Kameraposition
  (Kamera = eigener Spieler, wie bisher), Sortierung `fx + fy`
  aufsteigend, Zeichnen per `draw_texture_rect_region` aus dem Atlas
  (Region: Index·66, y = 8 bei 32-er / 4 bei 64-er Raster). 64-er
  Klippen-/Wasserfallkacheln verankern die Raute in der unteren Bildhälfte
  (`rect.position = zentrum + (−32, −48)`), damit sie auf einer Linie
  mit den Grundrauten stehen. Umschalten der Ansicht im Testclient mit
  **F9**: Iso-Boden unter denselben Weltkoordinaten (Klick-Inverse
  mitprojiziert), Vektorgrund (Wiese/Raster/Platzhalterfelder/Vektor-
  deco) dann deaktiviert — Entity-Marker und Beschriftungen bleiben
  richtig positioniert, bis spätere L13-Schnitte sie zu Sprites machen.
* **Grenze dieses Schnitts:** nur Oberflächen-Biome (`generator =
  karten`), nur Grund/Kante/Ecke; Klippen- und Wasserfall-Ebenen,
  Dekorations-Sprites, Objekt-Atlas, entity-Sprites, Kampf-/Quest-UI
  und Performance-Optimierung (Chunk-Batching, `RENDER_CAP`) folgen in
  den L13-Folgeschnitten.

Schnitt II zu Schritt I (Deko-Ebene, Iteration 15, 19.12. — M7): der
Iso-Boden bekommt seinen Bewuchs. Gemalt werden die **flora-Dekos der
Biome-Listen** (`deko` + `deko_dichte` je Biom, bereits in der
Handreichung) aus dem **unverändert ausgelieferten Objekt-Atlas**
(`testclient/art/sprites/2026-12-17_objekte/iso_objekte_atlas.png` +
Manifest `.json`, 8 Motive, Auslieferung 17.12. — kein neues KI-Bild,
kein Eingriff in `testclient/art/`).

* **Atlas-Vertrag im Client (Handreichung-Version 2, Zusatzblock):**
  `export_handreichung` schreibt zusätzlich den Block `objekte_atlas` —
  Pfad + MD5 von PNG **und** Manifest, Rasterzelle, Ankerwort und die
  je Motiv relevanten Manifestfelder (`zeichnung` = Endgröße in
  Spiel-Pixeln, `feld` = Grundriss, `klasse`). Der Client prüft beide
  MD5 vor dem ersten Deko-Strich; fehlt der Block oder weicht eine MD5
  ab, bleibt die Deko-Ebene aus (Boden und Platzhalter unverändert).
* **Montage-Regel (clientseitig, kein Werkzeug-Paritätsvertrag):** das
  Werkzeug-Demo stellt Deko mit einem **globalen Zufallsstrom pro
  Karte** (`default_rng(seed_von("karte:…"))` — numpy-intern, über
  Sprachgrenzen nicht portierbar, und bei Fensteränderung würde sich
  die ganze Deko eines Abschnitts verschieben). Der Client ersetzt die
  Strom-Folge durch eine **zellige Hash-Regel** mit demselben Kern wie
  die Abschnitts-Ableitung (splitmix64, wie `worldgen.rs`): Standplatz
  ist jede Kachel, deren Material gleich `materialien[0]` (Flachland)
  ist — wie im Werkzeug-Prüfblatt; gesetzt wird, wenn
  `sm64(seed, x, y) mod 10000 < deko_dichte·10000`, Typ = Motiv
  `sm64(…) mod len(deko)` aus der Biome-Liste. Die Regel ist
  abschnittslokal und **fensterunabhängig**: dasselbe Seed ergibt
  dieselben Bäume, egal wie groß das Ansichtsfenster ist. Nachgewiesen
  wird **Determinismus** (zwei Dump-Läufe bytegleich) und
  **Fensterunabhängigkeit**: ein Fenster-Test (25 ↔ 9 Abschnitte) setzt
  in den gemeinsamen Abschnitten dieselben Dekos (der Kachelrand am
  Außenrand bleibt davon laut Randregel aus Schnitt I unberührt).
* **Verankerung und Reihenfolge:** Motivnamen = letzter Punkt-Abschnitt
  des Deko-Schlüssels (`flora.eiche` → `eiche`); nur Grundriss 1×1 in
  diesem Schnitt (alle drei Flora-Motive; gebäude-/gegenstand-Motive
  kommen mit der Server-Inhaltsübergabe). Anker wie im Manifest
  (`unten-mitte-block`) auf die Standkachel: Sprite mittig über der
  Raute, Unterkante 4 px unter deren unterer Ecke (werkzeuggleich:
  `pos.y + TH + 4 − h`); gezeichnet **nach** dem Boden, sortiert
  `fx + fy` aufsteigend, bei Gleichheit nach `fx` — dieselbe
  Überlagerungsregel wie im Werkzeug-Prüfblatt.
* **Grenze dieses Schnitts:** nur Biome-Deko aus den `deko`-Listen;
  Klippen-/Wasserfall-Ebenen (deren Kacheln liegen im Terrain-Atlas,
  aber eine Regel dafür existiert im Werkzeug **nicht** — sie wäre
  eigene Festlegung), Dörfer/Lager, Entity-Sprites und Kampf-UI bleiben
  Folgeschnitte.

Schnitt III zu Schritt I (Klippen- und Wasserfall-Ebene, Iteration 16,
19.12. — M8): die Fels- und Wasser-Kacheln des Terrain-Atlanten bekommen
ihre **eigene Festlegung** — im Werkzeug existiert keine Regel dafür
(die Kacheln stehen dort nur im Atlas und auf dem Prüfblatt). Die Ebene
ist rein **darstellend**: sie ändert kein Materialfeld, keine Kachelwahl
und keinen Raummaß-Vertrag; die Paritätszusage aus Schnitt I bleibt
unberührt bestehen.

* **Klippen-Regel (Fallkante):** eine Zelle trägt eine Felswand, wenn ihr
  Materialrang **≥ 3** (`fels`, `platten`, `gras` — Rangtafel der
  Handreichung) ist und ihr **vorderer** Nachbar (SW = `max_v`-Seite
  `(x, y+1)`, SE = `max_u`-Seite `(x+1, y)`) Rang **≤ 1** hat (`wasser`,
  `sand`): die Wiese fällt dort sichtbar ins Wasser oder auf den Strand
  ab (Steilküste). Rückwärtige Kanten bekommen nie eine Wand — sie sind
  im 2.5D-Standbild verdeckt. Am Fensteraußenrand (Nachbar fehlt) gilt
  wie in Schnitt I: keine Wand, kein Raten.
* **Kacheln:** gemalt wird das **unverändert ausgelieferte**
  `klippe_front` (64 px, reine Felsfront ohne Oberfläche — deshalb zu
  jedem Grundwerkstoff passend und paritätssicher: die Oberfläche der
  Kappe bleibt ihre Autoshape-Kachel aus Schnitt I). Die Front sitzt
  **unter** der Raute der Kappe; eigener Mal-Durchsatz mit Anker
  „Kacheloberkante = Rautenoberkante" (Geometrie pixelweise am
  ausgelieferten Atlas verifiziert: undurchsichtig ab Zeile 16 an den
  Rautenschenkeln, ab 32 an der Spitze). Fällt nur **eine** Vorderkante,
  wird die Atlas-Region auf die betroffene **Halbseite** beschnitten
  (SW = linke 32 px, SE = rechte 32 px). Die gebackenen `klippe_w|s|e`
  (Oberfläche `gras` eingebrannt) und die `wasserfall_lippe` (setzt
  erhöhtes Wasser voraus) bleiben in diesem Schnitt unbenutzt — sie
  gehören einem echten Höhen-Renderer.
* **Wasserfall-Regel:** fallen **beide** Vorderkanten einer Kappe ins
  `wasser` (Nachbarn links wie rechts Rang 0), ersetzt der animierte
  Fall die reine Wand: `wasserfall_front` in den drei ausgelieferten
  Phasen (`_f1`/`_f2`; Phase = `TICKS / 250 ms mod 3`, § 5 1b), und die
  beiden Wasser-Nachbarzellen bekommen das Becken `wasserfall_schaum`
  (64×32, volle Raute über die Wassergrundkachel gemalt). Einzelsturz
  ins Wasser bleibt reine Wand (das mittige Fallsband verträgt keinen
  Halbseiten-Schnitt).
* **Malreihenfolge:** Boden wie bisher (sortiert `fx+fy`, bei Gleichheit
  `fx`), danach die **Wand-Ebene**, sortiert nach der Tiefe des
  **besetzten Nachbarfelds** (`x+y` des Tropfziels, dann `x`, dann Art:
  Fall-Band vor Schaum-Becken), zuletzt die Deko-Ebene aus Schnitt II.
  Effekt: eine Wand überdeckt Boden und Bäume des Nachbaranliegers, ein
  Baum **auf** der Klippe steht vor ihr, und Wände südlicher Kappen
  schieben sich korrekt vor die ihrer Nachbarn.
* **Nachweis statt Parität** (wie Schnitt II): die Regel ist determiniert
  aus dem Materialfeld — nachgewiesen werden Determinismus (zwei
  Dump-Läufe der Wandliste bytegleich) und ein Beweisbild mit echten
  Abbruchkanten; die Material-/Kachel-Parität aus Schnitt I wird
  unverändert erneut gemessen (muss 3000/3000 bleiben).
* **Grenze dieses Schnitts:** nur Fallkanten Rang ≥ 3 auf Rang ≤ 1 mit
  den Front-Kacheln; `klippe_w|s|e`, `wasserfall_lippe`, echte
  Höhenstufen (angehobene Plateaus), Dörfer/Lager, Entity-Sprites und
  Kampf-UI bleiben Folgeschnitte.

Schnitt IV zu Schritt I (Server-Inhaltsübergabe Siedlungen, Iteration 17,
19.12. — M9): die **Gebäude-/Gegenstands-Motive** des Objekt-Atlanten
bekommen ihren Inhalt vom **Server** — der Realm sagt je Abschnitt
deterministisch eine Siedlung an (Motiv + Kachel), der Client malt sie
aus dem bereits exportierten `objekte_atlas`-Block. Anders als Deko und
Wände ist das keine reine Darstellungsregel des Renderers, sondern ein
**zusätzliches WORLD-Feld**: der Server ist die Autorität darüber, was
steht (ein künftiger Begehungs-/NPC-Schnitt knüpft daran an, der Client
rätselt nichts).

* **Realm-Ableitung (`worldgen.rs`, neu):** `siedlung(abschnitts_seed, x0, y0,
  sw, sh, biom)` — zweistufiger splitmix64 über den Abschnitts-Seed der
  Tupel-Ableitung: Dichte `h % 7 == 0` (jede siebte Stelle, ≈ 14 % der
  Nicht-Wüsten-Abschnitte), Wüste fällt immer raus (im Werkzeug-Demo steht
  dort nichts); Typ aus `h >> 8 mod 3`. Drei fest verdrahtete Montage-Pläne (serverseitige
  Konstante, Motive + cell-Offsets **ohne Überlappung** per Konstruktion):
  `weiler` = cottage(0,0)+brunnen(4,0)+fass(0,3); `hof` =
  cottage(0,0)+fass(3,0)+fass(3,1); `marktflecken` = taverne(0,0)+
  marktstand(4,0)+brunnen(1,4). Ursprungszelle der Siedlung wieder aus
  dem Hash, so dass der größte Grundriss (7×6 Zellen) immer **im
  Abschnitt** bleibt (Rand 1 Zelle). Der Realm kennt das Relief nicht und
  prüft **kein** Gelände — er sagt nur Lage und Bestand an.
* **Protokoll (additiv, Muster `mailboxes`):** WORLD (29) bekommt das
  neue Feld `siedlungen: [{id, i, j, motive: [{motiv, x, y}]}]` (x, y =
  globale Kacheln des Motivs; `id` = fortlaufend in Fenster-Reihenfolge,
  nur Client-Gruppenkey). Kein neuer Frame, keine neue ID, kein
  Decoder-Zwang: fehlendes Feld = keine Siedlungen (alter Client-Stand
  unverändert).
* **Client (Einpass-Regel, darstellend):** der Renderer schiebt eine
  angelieferte Siedlung als **Gruppe** über dasselbe Spiral-Suchmuster
  (Erstpass (0,0), dann Umkreis aufsteigend), bis **alle**
  Grundriss-Zellen (aus `objekte_atlas.feld`) baubar sind: Materialrang
  ≥ 2 und die Zelle ist **kein** Wand-/Schaum-Ziel aus Schnitt III (eine
  herabhängende Felsfront oder ein Fallschaum-Becken überdeckt sonst das
  Haus). Radius 3; findet die Spirale nichts, entfällt die Siedlung
  komplett (kein halbfertiger Ort). Die Einpassung ist **determiniert**:
  gleiche WORLD-Daten ⇒ gleiche Verschiebung, offline nachgewiesen
  (zwei Dump-Läufe bytegleich).
* **Verankerung/Tiefe:** Motiv-Anker wie im Manifest
  (`unten-mitte-block`): Sprite-Unterkante unten-mittig auf der **Süd-
  raute** des Grundrisses (Zelle `(x+b−1, y+t−1)`, Unterkante 4 px unter
  deren unterer Ecke — deko-gleich); gezeichnet im **vereinheitlichten
  Sprite-Durchsatz** mit der Flora-Deko: Tiefe = Süd-Ecke des
  Grundrisses (`x+y+b+t−2`), bei Gleichheit `x`, bei Gleichheit zuerst
  das Gebäude, dann die Deko. Flora **auf** Grundrisszellen der
  Siedlung unterdrückt (der Brunnen steht nicht im Baum).
* **Nachweise:** Realm-Unit-Tests (Determinismus, Dichte im Großfenster,
  Grundrisse im Abschnitt, Typverteilung), goldenes Fenster gepinnt;
  Client-Dumps zweier Läufe bytegleich; Fensterunabhängigkeit der
  Einpassung für Gruppen mit ≥ 3 Zellen Sicherheitsabstand zum
  Fensterrand; Beweisbild mit Siedlungen.
* **Grenze dieses Schnitts:** nur diese drei Montage-Pläne aus den fünf
  Gebäude-/Gegenstands-Motiven; **Begehbarkeit** (Türen, Interiors, NPC-
  Besetzung), Dörfer aus der Werkzeug-Kultur-Demo (Elfendorf/Nomaden-
  lager als eigenständige Pläne) und Entity-Sprites bleiben Folge-
  schnitte — die Ansage `siedlungen` ist dafür bereits offen.

Schnitt V zu Schritt I (Tiefen-Einbettung der Entitäten, Iteration 18,
19.12. — M10): die Iso-Ansicht bekommt ihre **bewohnte Tiefe** — die
Spieler- und NPC-Figuren (Platzhalter-Scheiben, bis Block-2-Sprites
kommen) zeichnen **im vereinheitlichten Sprite-Durchsatz des
Terrain-Renderers mit**, nicht mehr darüber. Kein neues Bild, kein
Realm-Eingriff: es ist reine Darstellung derselben Entities, die der
Realm ohnehin ansagt (SPAWN/MOVE).

* **Bezugsregel (Pull, Muster `camera_world`):** der Terrain-Renderer
  fragt in jedem Draw-Aufruf die Figurenliste beim Elternknoten über
  `figuren_iso()` ab (derselbe Kopplungsweg, über den er schon die
  Kameraposition bezieht) — die Welt weiß, **wer** wo steht, der
  Renderer entscheidet **wann in der Tiefe**. Ohne diesen Knoten
  (Offline-Harness, F9 aus) bleibt alles beim Alten.
* **Figurenbestand:** eigene Figur und andere Spieler (Scheibe r 10,
  eigen Blau, andere Rot), NPCs (Scheibe r 11, Farbe nach Serverflag
  `attackable`, friedlich mit hellem Rand) samt HP-Balken und
  Ziel-Markierung (gelber Ring r 15) — dieselbe Erscheinung wie im
  Vektor-Modus, nur eben tiefenrichtig. Balken/Regel bleiben wie gehabt
  (Spieler immer, NPCs bei Ziel oder Schaden).
* **Nicht eingebettet (Lesbarkeitsregel):** Loot-Punkte, Briefkästen,
  Abschnitts-/Briefkasten-Schilder, Schadenszahlen, Kampf-Effekte und
  Wetter bleiben als Marker und Overlays **über allem** — eingebettet
  wird die Figur mit ihrem Balken, nicht die Beschriftung.
* **Tiefe:** Figurentiefe = Zelle der Kachelkoordinaten
  (`floor(x/tile_m) + floor(y/tile_m)`), Einfädelung in die
  Bestandskette des Sprite-Durchsatzes (Tiefe, dann Ziel-x, dann Art
  Gebäude 0 / Deko 1 / **Figur 2**, dann y, dann Key) — die Figur steht
  vor dem Sprite **ihrer** Zelle, wird von Südrückern (Haus/Baum mit
  größerer Tiefe) verdeckt und zeichnet nach den Wänden des Schnitts III
  (sie steht vor einer Felsfront, die in ihre Zelle hängt).
* **Betrieb:** im Iso-Modus zieht `tc_world` den Renderer pro Frame
  nach (bestehende Kamerakopplung) — Körper und Balken laufen rahmenrichtig
  mit, kein Nachziehen eigener Art.
* **Nachweise:** Kompilierhärtung; Standbild mit vier gestellten Figuren
  (hinter einer Kiefer verdeckt, vor dem Cottage sichtbar, vor der
  Felsfront sichtbar, eigene Figur mittig mit Balken und Zielring);
  Parität/Dumps unberührt (Figuren sind Live-Zustand, nicht Weltmodell —
  an `dump_felder` und `deko_check` ändert sich nichts, beide laufen als
  Regression erneut grün).
* **Grenze dieses Schnitts:** nur die Platzhalter-Figuren; echte
  Entity-Sprites (Block 2: NPC-/Monster-Motive) ersetzen sie später an
  genau dieser Durchsatzstelle, Begehbarkeit/Interiors und Kampf-UI
  bleiben Folgeschnitte.

Schnitt VI zu Schritt I (Renderlast-Fundament, Iteration 19, 19.12. —
M11): die Iso-Ansicht ist jetzt voll bewohnt — Grund genug, sie für den
Pi4 bezahlbar zu machen. Zwei Regeln ( verbindliche Vorgabe
`Clientdarstellung_und_Performance.md` § 5: 60/30-FPS-Ziel,
Schutzmechanismus „Chunk-Texture-Batching“; Code-Kommentar seit
Iteration 14: „Pi4-Optimierung … später“): **Weglass-Regel** und
**Nachzeichnungs-Bremsung**. Kein Realm-, Protokoll-, Werkzeug-,
Atlas- oder Weltmodell-Eingriff — geändert wird nur, *wie* gezeichnet.

* **Weglass-Regel (Schirmtrennung):** jeder Durchsatz prüft sein
  Rechteck vor dem Zeichnen gegen den Viewport — **nur völlig
  unsichtbare** Objekte entfallen (exakte Rechteckprobe ohne Toleranz:
  das Bild bleibt bitgleich, was im Bild liegt, liegt im Bild).
  Boden-Rauten scheiden schon bei der Zellen-Sammlung aus (konservativer
  Rand: x ±64, y ±96 px, denn der Atlas kennt nur Höhen 32/64 px) — das
  spart Sortierarbeit und Kachelnamenssuche gleich mit.
* **Nachzeichnungs-Bremsung (Änderungs-Zug statt 60-Hz-Drück):**
  bisher drückte `tc_world` den Renderer in der Iso-Ansicht jeden Frame
  neu — auch im Stand. Jetzt entscheidet der Renderer selbst
  (`_process`): er zieht Kameraposition und Fingerabdruck der Figuren
  beim Elternknoten und zeichnet neu, **wenn der sich bewegt hat** —
  oder wenn die Wasserfall-Phase weitergerückt ist (4 Hz, und nur,
  solange ein Fall sichtbar ist; ein weggecullter Fall animiert nicht
  weiter). `set_world` und der F9-Umschalter behalten ihren direkten
  Auslöser. Vektor-Modus (Elternknoten meldet `_view_iso()` falsch):
  der Renderer zeichnet und fragt nichts ab.
* **Lastenzähler (Messgrundlage, Pi4):** der Renderer zählt die
  tatsächlich gezeichneten Stücke je Durchsatz in vier Zählern und gibt
  sie mit `zeichen_lasten()` heraus — Messgrundlage für das spätere
  Chunk-Texture-Batching und die `perf_mode`-Stufen, deren Werte hier
  nicht festgelegt werden (§ 5: testbasiert, Zielplattform).
* **Phasen-Anker für Nachweise:** `_fall_name()` akzeptiert die
  Harness-Überschreibung `phasen_takt` (Standard −1 = Betrieb nach
  Wanduhr) — die einzige Zeichnungs-Änderung aus Verifizierbarkeit; ohne
  feste Phase wäre kein Pixelvergleich zweier Stände möglich.
* **Nachweise:** Kompilierhärtung; **Pixelgleichheit**: Alt-Kopie
  (Iteration 18, nur Phasen-Anker und Zähler nachgezogen) und Neu-Zeichner
  rendern dieselbe Szene (goldenes Fenster, vier gestellte Figuren,
  feste Phase) im selben Godot-Prozess — Rohpuffer bytegleich
  (`weglass_check.gd`; Bilder `iso_weglass_alt.png` und
  `iso_weglass_neu.png`, beide MD5 `35fe0107…` — deckungsgleich mit dem
  M10-Beweisbild `iso_ansicht_entitaeten.png`); Lastenbericht:
  gezeichnet vs. vorhanden je Ebene (im Standbild-Fenster: Boden
  674/3000 Rauten, Wände 38/125, Sprites 10/61, Figuren 4/4);
  Bremsungsbericht: 90 Rahmen im Stand mit fester Phase — alt 90
  Nachläufe (60-Hz-Drück), neu **0**, und ein Kamerawechsel löst
  sofort wieder genau einen aus; Regression: Deko-/Wand-/
  Siedlungs-Dumps zweier Läufe weiterhin bytegleich, Fensterproben und
  Strukturwachen wahr, Parität **3000/3000** unberührt.
* **Grenze dieses Schnitts:** kein Chunk-Texture-Caching (das eigentliche
  Chunk-Texture-Batching gehört auf die Zielplattform gemessen — hier
  entsteht nur die Messgrundlage), keine `perf_mode`-Werte (offen, § 5),
  keine Änderung an der Vektorwelt außerhalb der Iso-Ansicht.

## 8. Lieferstand

* **Iso-Terrain, vollständigster Durchgang: `testclient/art/tileset/iso/
  2026-12-16_terrain/`** (16.12.). Fünf Materialien (Gras, Erde, Wasser, Fels,
  **Sand** — Sand war vorher nirgends vorhanden), 57 Kacheln: Grundrauten, je
  Spec-Übergang 4 Kanten + 4 Ecken in beiden Richtungen, dazu
  `klippe_w|s|e` + `klippe_front`. Provenienz (Server, Seeds, Nahtwerte,
  Sand-Nachzug) steht in der `README.md` dort. Seit Iteration 14 lädt der
  Testclient diesen Atlas und zeichnet daraus den Iso-Boden (L13-Schnitt I,
  § 7 Schritt I; MD5-geprüft, F9); seit Iteration 16 nutzt er darin auch
  die `klippe_front`- und `wasserfall_*`-Kacheln für die Klippen-/
  Wasserfall-Ebene (§ 7 Schritt I, Schnitt III); seit Iteration 17 sagt der
  Realm zusätzlich Siedlungen an (WORLD-Feld `siedlungen`, § 7 Schnitt IV);
  seit Iteration 18 bettet der Renderer in denselben Durchsatz auch die
  Figuren der Welt tiefenrichtig ein (§ 7 Schnitt V); seit Iteration 19
  zeichnet er entlastet — nur Sichtbares und nur bei Änderung
  (§ 7 Schnitt VI, Bildgleichheit bytegenau nachgewiesen) — Werkzeug und
  Terrain-Atlas dafür unverändert.
* **Wasserfall ebenda** (16.12., zweiter Bauschritt): `wasserfall_lippe`,
  `wasserfall_front` in drei Phasen, `wasserfall_schaum` — Regel §5 1b,
  materialisiert im selben Atlas (62 Kacheln), ohne neues KI-Bild.
* **Objekt-Sprites, Block 1: `testclient/art/sprites/2026-12-17_objekte/`**
  (17.12.). Acht Motive in Referenz-Perspektive — `flora.eiche/kiefer/birke`,
  `gebaeude.cottage/taverne`, `gegenstand.brunnen/marktstand/fass` — aus vier
  Bildrunden am 16.12. (`obj`→`obj4`, Seeds und aufgenommene Runde in der
  `README.md` dort; `roh/` enthält genau die verwendeten Rohbilder).
  Fabrik-Nacharbeit: Freisteller + `standzonen_cleanup()` überall,
  `tellerbereinigung()` bei den drei `teller = 1`-Motiven. **Grenze der
  Automatik (17.12. nachgezogen):** helle, flache Sage-/Lavendel-Plaketten
  (birke/cottage/taverne) und die Kontakt-Schlieren am fass ließ sie unangetastet
  — Nacharbeit außerhalb der Fabrik (GIMP-Fernsteuerung mit zusammenhängender
  Farbauswahl; gerichtete Farb-Kaskade von Luft aus; Protokoll im Liefer-README).
  **Lieferform nach Nutzerkritik vom selben Tag (`Projekt-Status.md` Nr. 39):**
  Endgroessen-Atlas `iso_objekte_atlas.png` (Raster 64×32, Manifest `.json`) —
  Zielhöhen `end_hoehe` in der Spec, Grundriss marktstand auf 3×3 mit
  NPC-Mitte gesetzt; die Einzel-PNGs bleiben Rohauflösung-Quellmaterial.
  Seit Iteration 15 lädt der Testclient dieses Atlas für die Flora-Deko
  (§ 7 Schnitt II); seit Iteration 17 malt er daraus auch die vom Server im
  WORLD-Feld `siedlungen` angesagten Gebäude-/Gegenstands-Motive
  (§ 7 Schnitt IV) — die Platzhalter-Vektorwelt bleibt ohne F9 unverändert.
* **Handreichung für Server und Client (L12, 18.12., Iteration 13):**
  `--build` schreibt zusätzlich `handreichung_andora.json` ins
  Arbeitsverzeichnis; die installierte Fassung liegt versioniert im Repo als
  `content/world/biome_andora.json` (der Realm bettet sie per `include_str!`
  ein, der L13-Client liest dieselbe Datei). Inhalt: Biome-Tabelle der
  `[biom.*]`-Abschnitte, Raummaß-Vertrag, Ableitungs-Formel, MD5 der
  Auslieferungen — byte-deterministisch, Details §7 „Schritt H im Detail".
  **Version 2 (Iteration 14):** zusätzlich die Rang-Tabelle `rang` des
  Ufersystems (dieselbe wie im Werkzeug-Maler, jetzt eine Modulkonstante)
  und der eingefrorene Block `terrain_atlas` — die 62 Kachelnamen des
  ausgelieferten Block-1-Atlanten in Atlas-Reihenfolge mit Raster und
  Datei-MD5; der Client prüft die MD5 vor dem ersten Strich und malt nur
  bei Deckung (Details §7 „Schritt I im Detail"). Der Realm liest die
  zusätzlichen Schlüssel ignorant (Value-Parsing, Suite unverändert).
* **Item-Icons, Endgroessen-Blatt: `testclient/art/icons/2026-12-19_icons/`**
  (19.12., Iteration 20 — Block 2 Icon-Teil). 16 Icons (Spec-Abschnitte
  `[icon.*]`, Seeds 801–815 + Heiltrank): Dev-Items Schwert/Axt/Leder/Schild,
  Heiltrank, Beute Wolfsfell/-fleisch/Eberzahn und je ein Vertreter der
  §1.3-Familien Erze/Edelsteine/Holz/Kräuter/Schriftrollen/Säcke/Feldfrucht/
  Keramik. Blatt `icon_atlas.png` (1024×1024, Raster 4×4 à 256) +
  `icon_atlas.json` (§ 5 Schritt 8), Einzel-PNGs in Zielgröße und
  KI-Rohbilder 768 (`roh/`) als Quelmaterial; Provenienz zweier Runden
  (Schwert in Runde 2 neu: Hintergrundast, Prompt geschärft, nachgeschnitten)
  im README dort. Sehabnahme offen (`Abnahmen_und_Sichtests.md` Abschnitt W).
* **NPC-Figur, Endgroessen-Blatt: `testclient/art/figuren/2026-12-19_haendler/`**
  (19.12., Iteration 21 — Block 2-Rest). Händler nach Probe-3-Design
  (`probe3_figuren.png`): Stand + 4 Gehrichtungen (§4-Umfang; mehr ist in §6
  ausgeschlossen), Endhöhe 30 px neben der 28-px-Spielfigur, Blatt 160×48
  (Zelle 32×48) mit Fabrik-Schattenoval und `haltung`/`blick` im Manifest
  (§ 5 Schritt 9). Drei Produktionsrunden: Bild-zu-Bild dreht den Körper bei
  4 Schritten nicht (Runden 1/2 frontal — Befund dokumentiert), deshalb
  Seiten-/Rückansicht als Textbilder mit Identitätsblock, Ost-Ansicht als
  Spiegelpaar der West-Ansicht. README dort mit Provenienz und
  Einsatzregeln. Sehabnahme offen (`Abnahmen_und_Sichtests.md` Abschnitt X).
* **Offen nach Block 1:** Sehabnahme der Objekt-Sprites durch den Nutzer
  (`Abnahmen_und_Sichtests.md` Abschnitt K). **Block 2:** Item-Icons und
  NPC-Figur geliefert (vorherige zwei Punkte); Client-Einbau der Blätter
  folgt mit L12.
  **Deko-Ebene (Iteration 15, M7):** der
  Terrain-Renderer des Testclients malt die Flora-Dekos der Biome aus
  diesem Atlas (MD5-geprüft, Grundriss 1×1, prozedural aus dem
  Abschnitts-Seed — § 7 „Schritt I, Schnitt II"); größere Motive
  bleiben bis zur Server-Inhaltsübergabe unbeteiligt.

## 9. Abgrenzung

* Kein Parallax, keine Panorama-Ebenen (`Assetplanung_Testszene.md` §1).
* Envato-Vorschauen bleiben Look-/Geometrie-Referenz, nie Liefermaterial
  (§1 Rand). Geometrie-Vorlage für Kanten und Übergänge ist die Iso-Tafel
  `demo_scr.jpg` („Isometric Game Maps"); ein „Andora-Starter-Pack", wie es die
  Assetplanung am 14.12. vermutete, existiert nicht — Befund und Begründung in
  `Assetplanung_Testszene.md` §5 A (16.12.).
* Der Output ist versionierter Bestand: `testclient/art/` ist seit 16.12. per
  `.gitignore`-Ausnahme im Repo (§5 Ausgabe, `Assetplanung_Testszene.md` §5 D).
* Client-Renderer (Godot-3-Iso-Map) und Editor-Maloberfläche sind eigene
  Themen; hier entsteht nur das **Asset-Material** (Atlas, Raster, Übergänge).
* Animationen (Wasser 3 Frames, Blätter-Wiegen) folgen als eigener Schritt,
  wenn der Look steht.
