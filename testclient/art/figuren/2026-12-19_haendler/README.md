# NPC-Figur Block 2 (19.12.2026) — Händler: Stand + 4 Gehrichtungen

Zweite Sprite-Lieferung für Block 2 der Testscene (`Assetplanung_Testszene.md`
§5 C; Icons wurden am selben Tag geliefert: `../../icons/2026-12-19_icons/`,
Eintrag 51). Motiv und Design folgen `probe3_figuren.png` (§3): alter
Händler, weißes Haar und voller weißer Bart, kastanienrotes Halstuch,
cremefarbenes Hemd, hellbraune Lederschürze mit braunen Schulterriemen,
Gürteltasche, grüne Kniehosen, braune Schuhe.

**Lieferform ist ein Endgroessen-Blatt** (`figur_atlas.png`, Zelle 32×48) —
wie beim Objekt-Atlas und Icon-Blatt schneidet der Client Zellen und
skaliert die Assets nicht nach (§5 Schritt 8/9 der Tilefabrik-Doku).
Figurenmaß: **30 px** Endhöhe (`end_hoehe` in der Spec); Maßstab ist die
28-px-Spielfigur — `vorschau_proportion.png` stellt beide nebeneinander.
Das Schattenoval (Vorgabe §3 „Schattenoval wie in den Referenztafeln") malt
die Fabrik einheitlich in jede Zelle; die Einzel-PNGs tragen keins.

## Inhalt

| Datei | Inhalt |
|---|---|
| `figur_atlas.png` | **Hauptlieferung:** 5 Ansichten, 160×48, eine Reihe à Zelle 32×48, unten-Mitte, transparent (MD5 `db279f783aa3924ac653410556f1523e`) |
| `figur_atlas.json` | Manifest je Ansicht: `zelle` [Spalte, Zeile], Pixel `x`/`y` (absolut), `zeichnung`, dazu `haltung` (stand\|geh) und `blick` (s\|w\|e\|n) — die Client-Richtungszuordnung hängt an diesen Schlüsseln, nicht an Zellnummern |
| `vorschau_figuren.png` | je Ansicht 4×-Lupe mit Schattenoval + 1:1-Original |
| `vorschau_proportion.png` | 28-px-Referenzfigur neben allen fünf Ansichten (4×) |
| `haendler_*.png` | die fünf Einzel-Figuren in Zielhöhe 30 px (ohne Schatten) — Quelmaterial des Blatts |
| `roh/*.png` | die KI-Rohbilder exakt der verwendeten Läufe (768×1024, Provenienz; kein Rohbild für `geh_e` — das ist die Spiegelbildung) |

## Ansichten

| Schlüssel | Haltung | Blick | Weg |
|---|---|---|---|
| `haendler_stand` | Stand | Süden (zum Betrachter) | Text-Bild (Seed 851), Pergamentrolle in den Händen |
| `haendler_geh_s` | Geh | Süden | Bild-zu-Bild aus dem Stand (Seed 852, Denoise 0.50) |
| `haendler_geh_w` | Geh | West (links) | Text-Bild (Seed 853), Profilansicht |
| `haendler_geh_e` | Geh | Ost (rechts) | gespiegeltes Bild von `haendler_geh_w` (Fabrik, `zustand_bau = "spiegel"`) |
| `haendler_geh_n` | Geh | Norden (von hinten) | Text-Bild (Seed 855), Rückansicht |

§4 verlangt genau diesen Umfang („Stand + 4 Gehrichtungen"); mehr Animation
ist in §6 ausdrücklich ausgeschlossen.

## Provenienz (drei Runden, Protokolle `lauf1/lauf2/lauf3` im Auftragsordner)

Erzeugt über die Fabrik am Bildserver `192.168.1.70:8188` (flux1-schnell
Q6_K, 4 Schritte, cfg 1.0), Stil-Endung `stil_figur` (neue Klasse `figur`,
768×1024 Hochformat).

* **Runde 1:** Standbild per Text-Bild; die vier Gehrichtungen als
  Bild-zu-Bild-Paare auf dem Standbild (Denoise 0.35/0.45).
* **Runde 2:** Denoise auf 0.50/0.70 erhöht — **Befund: bei 4 Schritten
  dreht Bild-zu-Bild den Körper nicht um**, alle Ansichten blieben frontal
  (Identität dafür perfekt). Protokoll beider Runden in `.tmp/pimmo/assets13/fig/`.
* **Runde 3:** Richtungswechsel mit geteiltem Weg: `geh_s` bleibt mildes
  Paar (0.50 — Richtung stimmt, nur die Schrittbewegung soll ändern),
  `geh_w`/`geh_n` als eigene Text-Bilder mit wiederholtem Identitätsblock,
  `geh_e` als Spiegelpaar von `geh_w` (für denselben Charakter spiegelbild-konsistent,
  spart einen Bildlauf und hält die Seiten konsistent).

Restliche Unauffälligkeiten (bewusst hingenommen, Nacharbeit möglich):
Die Gehseiten tragen keine Pergamentrolle (sie ist nur im Standbild),
der Gang ist eine Schritt pose ohne Laufzyklus (§6-Schranke).

## Einsatzregeln (Client L12/L13)

* Zelle bei `(zelle[0]·32, zelle[1]·48)` schneiden; unten-Mitte ist der
  Kartenfußpunkt — derselbe Anker wie die 28-px-Platzhalterscheibe
  (`figuren_iso()`), der Austausch ist ein reiner Bildtausch.
* Blickschlüssel `s/w/e/n` auf die Bewegungsrichtung des Clients mappen;
  im Stand zeigt der Held nach Süden (Betrachterseite).
* Das Schattenoval ist Teil der Zelle — der Client malt kein eigenes mehr.

Artefakte des Auftrags (Logs, Rohblätter, Treiber):
`<Projektwurzel>/.tmp/pimmo/assets13/`.
