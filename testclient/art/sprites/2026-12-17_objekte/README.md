# Objekt-Sprites Block 1 (17.12.2026) — Bäume, Gebäude, Deko in Iso-Ansicht

Erste Sprite-Lieferung der Tilefabrik für die Andora-Testscene
(`Assetplanung_Testszene.md` §5 C: Block 1 = Iso-Terrain + Objekt-Sprites).
Das Terrain dazu liegt nebenan in `../../tileset/iso/2026-12-16_terrain/`
(62 Kacheln inkl. Wasserfall).

## Inhalt

| Datei | Motiv (Spec-Schlüssel) | Klasse · Feld | Roh-Runde · Seed |
|---|---|---|---|
| `eiche.png` | `flora.eiche` | flora · 1×1 | obj2 · 704 |
| `kiefer.png` | `flora.kiefer` | flora · 1×1 | obj · 704 |
| `birke.png` | `flora.birke` | flora · 1×1 | obj · 715 |
| `cottage.png` | `gebaeude.cottage` | gebaeude · 3×2 | obj3 · 713 |
| `taverne.png` | `gebaeude.taverne` | gebaeude · 3×3 | obj2 · 703 |
| `brunnen.png` | `gegenstand.brunnen` | gegenstand · 2×2 | obj4 · 709 |
| `marktstand.png` | `gegenstand.marktstand` | gegenstand · 2×2 | obj4 · 710 |
| `fass.png` | `gegenstand.fass` | gegenstand · 1×1 | obj4 · 721 |
| `vorschau_sprites.png` | alle acht auf Papierton, beschriftet | Abnahme-Lesehilfe | — |
| `vorschau_karte.png` | Probekarte aus dem Terrain-Set + alle acht Sprite verankert | Abnahme-Lesehilfe | — |
| `roh/*.png` | die acht Rohbilder exakt der verwendeten Runde | Provenienz | — |

Wasserfall und Kacheln gehören zum Terrain-Set, nicht hierher.

## Entstehung (Weg ist das Werkzeug, nicht von Hand)

```
python3 tools/tilefabrik/tilefabrik.py \
  --spec tools/tilefabrik/specs/andora.toml \
  --out <arbeit> --all   # Läufe obj … obj4, 16.12.
```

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

* Anker **unten-Mitte** auf Kachelmittelpunkt; Sprite-Unterkannte = Standkante
  (keine Bodenplatte, kein Schlagschatten im PNG — Schatten ist Client-Sache,
  `Tilefabrik.md` §5.2).
* Zielbreite bei Einsatz: `(fx + fy) · 32 px`; Höhe folgt dem Seitenverhältnis.
  Die PNGs bleiben in Rohauflösung — Skalierung übernimmt der Client (L12).
* Kein Client lädt diese Ordner bisher; der Einstieg ist L12.

## Zustand

* Alle acht Motive freigestellt, Standkante ohne Bodenplatte;
  Vorschauen siehe oben.
* **Offen:** Klick-/Sehabnahme durch den Nutzer
  (`docs/Abnahmen_und_Sichtests.md`, Abschnitt Objekt-Sprites).
