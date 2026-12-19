# Item-Icons Block 2 (19.12.2026) — 16 Icons im 256er-Endgroessen-Blatt

Erste Icon-Lieferung der Tilefabrik für die Andora-Testscene
(`Assetplanung_Testszene.md` §5 C: Block 2 = Item-Icons + NPC-Sprites; hier
der Icon-Teil, NPC-Sprites folgen). Stilvorgabe ist §1.3 dort: Anime-Icons,
zeichentrickartig, Lichteinfall oben-links, freigestellt — aus der Spec-
Vorgabe `stil_icon` (`tools/tilefabrik/specs/andora.toml`), nicht je Prompt.

**Lieferform ist ein Endgroessen-Blatt** (`icon_atlas.png`, Raster 256×256
wie bei `Assetplanung` §4 gefordert: „Freisteller, 1 Raster“): Alle Icons
stehen bereits in ihrer Zielkante 256 px, mittig in ihrer Zelle — analog zum
Objekt-Atlas aus Block 1 (`../../sprites/2026-12-17_objekte/`): der Client
schneidet nur Zellen aus, er skaliert nicht.

## Inhalt

| Datei | Inhalt |
|---|---|
| `icon_atlas.png` | **Hauptlieferung:** 16 Icons, 1024×1024, Raster 4×4 à 256×256, mittig geankert, transparent (MD5 `6ed5fb232bab09b89c25cfb8bb476fe3`) |
| `icon_atlas.json` | Manifest je Icon: `zelle` [Spalte, Zeile], Pixel `x`/`y` (absolut im Blatt), `zeichnung` (Bildgröße), `reihe` (Einfüge-Reihenfolge) |
| `vorschau_icons.png` | dieselben 16 Icons auf Papierton, beschriftungslos (Abnahme-Lesehilfe, MD5 `be74361df42cf089daf1751d63f8da57`) |
| `<name>.png` | die 16 Einzel-Icons in Zielgröße (max. Kante 256) — Quelmaterial des Blatts, identischer Bildinhalt wie in der Zelle |
| `roh/icon_<name>.png` | die KI-Rohbilder exakt der verwendeten Runden (768×768, Provenienz) |

## Motive (Familien nach §1.3,Testszenen-Grundumfang nach §4)

| Icon | Familie / Zweck | Seed |
|---|---|---|
| `schwert`, `axt` | Dev-Waffen `tc_schwert`/`tc_axt` | 801 (2. Runde, s. u.), 802 |
| `schild`, `leder` | Dev-Rüstungsteile `tc_schild`/`tc_leder` | 804, 803 |
| `heiltrank` | Standard-Trank | 383329654 |
| `wolfsfell`, `wolfsfleisch`, `eberzahn` | Beute der Testmonstren (Material-Definitionen `wolf_hide`/`wolf_meat`/`boar_tusk`) | 805, 806, 807 |
| `goldbarren`, `edelstein` | Erze/Balken + Edelsteine | 808, 809 |
| `holzstamm` | Holz | 810 |
| `krauter` | Kräuter | 811 |
| `schriftrolle` | Schriftrollen/Briefe | 812 |
| `sack` | Säcke/Vorräte | 813 |
| `getreide` | Feldfrucht | 814 |
| `keramik` | Keramik/Handwerk | 815 |

## Provenienz

Erzeugt über die Fabrik (`--only icon.* --all`) am Bildserver
`192.168.1.70:8188` (flux1-schnell Q6_K, 4 Schritte, cfg 1.0), je Motiv
768×768, danach Freisteller (Weiß-Randflut + Alpha-Blur) und LANCZOS auf
Zielkante 256 — Konvention `docs/Tilefabrik.md` §5 Schritte 1–3 und 8.

* **Runde 1** (`lauf1.log`, 16 Jobs, Seeds wie in der Tabelle und Spec):
  alle Motive bis auf `schwert` übernommen.
* **Runde 2** (`lauf2_schwert.log`, nur `icon.schwert`, Seed 801): Runde 1
  zeigte neben dem Schwert einen freigestellten Hintergrundast; Prompt auf
  „one single short sword alone in the center, nothing else in frame“
  geschärft, neue Runde sauber. Nacharbeit: `schwert.png` aus demselben
  Rohbild mit weiterem Schwellwert (`min < 200` statt 195) nachgeschnitten —
  die Fabrik-Schwelle ließ einen Hauch Blattgrün an der Klingenschneide.

Der Heiltrank-Seed war in Runde 1 zufällig (383329654) und ist seitdem in
der Spec festgeschrieben; alle anderen Seeds stehen dort fest.

## Einsatzregeln (Client, L12/L13)

* Einsatzgröße ist das **Blatt**: Zelle bei `(zelle[0]·256, zelle[1]·256)`
  mit Größe 256×256 zuschneiden; das Manifest nennt zusätzlich Pixel-Offset
  und Zeichengröße, falls ein Slot den transparenten Rand abtrimmen will.
* Kein Nachskalieren der Atlas-Zelle auf Slotgröße — der Client skaliert die
  geschnittene 256er-Zelle beim Zeichnen auf die Slotkante (das ist
  Darstellung, keine Asset-Nachbearbeitung).
* Die Einzel-PNGs sind nur Bearbeitermaterial; für die Karte/UI immer das
  Blatt verwenden (eine Textur, ein Upload).

Artefakte des Auftrags (Logs, Lupen, Treiber):
`<Projektwurzel>/.tmp/pimmo/assets12/`.
