# Iso-Terrain Block 1 (16.12.2026) — Gras/Erde/Wasser/Fels/**Sand** + Übergänge + Klippen

Zweiter vollständiger Geländedurchgang der Tilefabrik, **erster mit Sand** und
mit den vollständigen Kant-/Eck-Paaren (`Assetplanung_Testszene.md` §5 C:
Block 1 = Iso-Terrain-Komplettierung). Das ältere Set
(`../andora_anime_iso_tiles.png`, 12.11.) bleibt unverändert liegen und wird
weiterhin vom Testclient geladen — der Umstieg ist ein eigener Schritt
(`Tilefabrik.md` §9, `Roadmap.md` L12).

## Inhalt

| Datei | Inhalt |
|---|---|
| `iso_atlas.png` | 57 Kacheln in einer Zeile, je 64 px Breite + 2 px Steg, Höhe 72: Grund-/Kant-/Eck-Kacheln 64×32, Klippen 64×64, Sortierung nach Kachelname |
| `vorschau_kacheln.png` | dieselben Kacheln 4× vergrößert, beschriftet (Abnahme-Lesehilfe) |
| `roh/boden_<material>.png` | die fünf 1024²-Basis-Texturen vor der Scherung — Reproduzierbarkeit + Nachbau |

Kacheln je Material: Grundraute; je `uebergänge`-Paar 4 Kanten
(`min_u`/`max_u`/`min_v`/`max_v`) + 4 Ecken (`nw`/`ne`/`sw`/`se`), beidseitig
benannt (`kante_sand_auf_gras_*`, `kante_gras_auf_sand_*` …); dazu
`klippe_w`/`klippe_s`/`klippe_e` und `klippe_front` aus der FelsTextur.

## Entstehung (Weg ist das Werkzeug, nicht von Hand)

```
python3 tools/tilefabrik/tilefabrik.py \
  --spec tools/tilefabrik/specs/andora.toml \
  --out <arbeit> --only boden.gras,boden.erde,boden.wasser,boden.fels,boden.sand --all
```

* Bildserver: ComfyUI `192.168.1.70:8188`, `flux1-schnell-Q6_K.gguf`
  (4 Schritte, guidance 3.5) —.queue-Läufe 16.12., Protokolle in
  `.tmp/pimmo/assets11/lauf1.log`/`lauf2.log`.
* Seeds (Provenienz): gras `2127625899`, erde `633525948`, wasser
  `1705912469`, fels `34832081`, sand `166463897`.
* Nahtwerte nach dem Spiegel-`tex_tile`: lr-/tb-Verhältnis ≤ 1.7, also keine
  Naht (Schwellwert der Fabrik: 3).
* **Sand-Nachzug:** die erste Vorgabe („pale golden …") lieferte fast
  konturloses Cremeweiß und fiel gegen Gras/Erde zu hell aus; die Spec sagt
  jetzt wärmere Töne und dichtere Rillen — derselbe Seed, zweite Aufnahme.
  Der Nachzug ist in `specs/andora.toml` dokumentiert.

## Zustand

* Kanten, Ecken und Klippen sind geometrisch geprüft (2:1-Raute, harte
  Konturlinien, kein Bodenplättchen in der Rautenfläche) und liegen im
  Look der bestehenden Anime-Tusche-Aquarell-Linie.
* **Offen:** Wasserfall-Kanten (die Fabrik kennt noch keinen Wasserfall-Typ —
  eigener Code-Schritt, nicht nur eine Spec-Zeile), sowie die
  Klick-/Sehabnahme durch den Nutzer.
