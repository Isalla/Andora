# Andora – Roadmap

**Zweck:** Ein zusammenhängender Arbeitsplan: Was hat der Bestand (Code im Repository),
was fehlt laut den Dokus, und in welcher Reihenfolge arbeiten wir die Lücken ab.
Die Detailstände je System stehen in `Projekt-Status.md` (Bestandsliste) und den
Fachdokumenten; dieses Dokument ist die **Reihenfolge**, nicht die Specification.

**Regeln:** Wie überall — erst Doku, dann Code, dann Commit. Ein Auftrag gilt als
erledigt, wenn sein Status in `Projekt-Status.md` nachgezogen ist und diese Roadmap
den Haken bekommt. Größenordnung grob: S < 1 Tag, M einige Tage, L Woche+.

---

## 1. Was wir haben (Kurzinventar, Stand 15.12.2026)

- **Account & Betrieb:** Auth-API (TOTP single-use, Rate-Limit normalisiert,
  Health-Listener gehärtet — Audits Phase 1 abgearbeitet), Loginserver, IPv4/IPv6
  Dual-Stack, Elternsystem + Verwaltung, Monitor-/Web-Panel, Andora-Agent,
  Coordinator; Spool-/Persistenz-Nachweise (P-11/P-12) erledigt.
- **Realm-Grundsystem:** Einstieg, Charakter, Chat, Serverautorität &
  Anti-Manipulation V1, Spielertod V1; Klassenbasis (Adventurer + 4 Grundklassen,
  Level-9-Wahl, L10-Progressions-Hook `faction_transition`), 7 Grundattribute
  (neutral Default 10), HP-/Mana-Regeneration.
- **Kampf:** Combat V1–V3 (Grundangriff, Fähigkeiten mit Cast/Kanal, Cooldowns),
  Reduktion durch Attribute/Fertigkeiten (Eintrag 23), Ausrüstungswerte-Pipeline +
  Slot-Ableitung (Eintrag 27); NPC-Verhalten V1 und Monster-Verhalten V2
  (Rudel/Lager/Flucht/Respawn).
- **Item-/Inventarwelt:** Item System V1, Inventory V1 (instanzgenaue Operationen,
  Instanz-Lifecycle, Haltbarkeit/Defekt), Ausrüstungs-Achsen `equip_subtype`/
  `handling` (Migration 029, Slot-Zuordnung aktiv), NPC-Händler, Heil-/Mana-Nutzung,
  Zwei-Charakter-Trade-Baustein + Dialog/Angebote (serverseitig).
- **Quest & Post:** Quest-Protokoll V1/V1.3, Durable Completion (Spool/Drain/
  Receipt), NPC-Freitext-Gespräch Realm↔Coordinator, Killquest-Vorarbeiten,
  Mail-System V1 (Rückerstattung real), Briefkästen als Weltobjekte mit
  Server-Positionen (M2).
- **Gruppen:** Gruppensystem V1 (Pull, Zielübernahme im Kampf).
- **Welt & Assets:** Iso-Baker; Tilefabrik mit Iterationen 1–8 — 51 Kacheln,
  10 Wand-Sorten in Familien, Walm-/Giebeldach, 2 Stockwerke, 223 Bauteile,
  Kultur-Sets Elfen (Baumhäuser + prozedurale Seilbrücken) und Nomaden (Zelte);
  Testkarten-Atlanten und -Vorschauen. **Asset-Block 1 geliefert (16./17.12.):
  Iso-Terrain-Atlas 62 Kacheln inkl. Sand + Wasserfall
  (`art/tileset/iso/2026-12-16_terrain/`) und acht Objekt-Sprites
  (`art/sprites/2026-12-17_objekte/`, Eintrag 38; Endgroessen-Atlas 64×32
  nach Nutzerkritik, Eintrag 39); Sehabnahme offen (K),
  Block 2 geliefert (19.12., Einträge 51/52: 16 Item-Icons als
  256er-Endgroessen-Blatt `art/icons/2026-12-19_icons/` und Händler-Figur
  Stand + 4 Gehrichtungen `art/figuren/2026-12-19_haendler/`, Iterationen
  20/21; Sehabnahmen W und X offen). **Burg-Baukasten (Iteration 9, 17.12., M1,
  Eintrag 40): Turm/Zinne/Tor prozedural aus dem bestehenden Quadermauer-Werk —
  `vorschau_burg.png`, Sehabnahme offen (L). Karten-Generatoren (Iteration 10,
  17.12., M2, Eintrag 41): Biome-TOML-Abschnitte + Flüsse/Seen/Küsten aus dem
  Seed — `vorschau_generatoren.png`, Sehabnahme offen (M). Höhlen-Generator
  (Iteration 11, 18.12., M3, Eintrag 42): Gänge aus Seed-Rundwanderpfad +
  Wandmassen + Stalagmiten, ein neues KI-Material — `vorschau_hoehlen.png`,
  Sehabnahme offen (N). Kultur-Set-Ausbau (Iteration 12, 18.12., M4, Eintrag 43):
  Elfenzugang + Speicher als zweiter Hüttentyp, Dörfer/Lager aus Seed-Positionen,
  zwei neue KI-Bilder — `vorschau_kulturen.png`, Sehabnahme offen (O).**
- **Client:** Grundgerüst + Stufe-1-Testclient (Godot 3.6, gitignored: Welt,
  Inventar/EQ2-Anordnung, Händler, Spielerhandel-Panel (Eintrag 34), Quest-Panel, Post, Karte, Tod).
- **Grundgerüste (mehr nicht):** Lua-Content-Scripting Runtime-Basis **und**
  Realm-Anbindung V1 (Eintrag 36: erste Events + eine freigegebene Aktion),
  Protokoll-/i18n-Module, Voice (vorgesehen), Telemetrie (Konzept).

Suite-Maßstab: Realm offline **1224/1224** grün (Stand Eintrag 37).

## 2. Was fehlt (Lückenkarte aus den Dokus)

| # | Lücke | Quelle | Größe |
|---|-------|--------|-------|
| L1 | ~~rassische Startattribut-Verteilung~~ — **umgesetzt** (Eintrag 22): Migration 030 seeded die Matrix aus `Attribute_und_Regeneration.md` §2 wortgleich, die Charakteranlage liest sie über die RAM-Kopie `world.race_start_attributes` (`db::load_race_start_attributes` → `start_attributes_from`, geprüfter Test) | `Attribute_und_Regeneration.md` §2 | ✓ |
| L2 | ~~A1 geführte Last~~ — **umgesetzt** (Eintrag 29, 15.12.): Wechselabsicht C2S 24 + S2C 28, 2-s-Wechselzeit (flüchtig), Einstiegssperre, Wirksamkeitsfilter in `combat/equip.rs` (Invariante §3 gilt jetzt), Referenz in `characters.handled_load` (Migration 033, Spool-Pfad); Umsetzung in `Ausruestungsfuehrung.md` §10 | `Ausruestungsfuehrung.md` §2/§5/§10 | ✓ |
| L3 | ~~Klassenwechsel per Trainer~~ — **Trainerpfad umgesetzt** (Eintrag 30, 15.12.): Rolle `npc_class_trainers` (Migration 034) + NPC_TALK-Aktionen `class_offers`/`class_choose` (Regeln unverändert in `try_class_choice`, Persistenz über Spool; `Klassensystem.md` „Umsetzung Klassentrainer“). **Offen** bleiben Fraktions-/Zonensystem (Hook `faction_transition`) und Unterklassen | `Projekt-Status.md` 5, `Klassensystem.md` | ✓ (Trainer) |
| L4 | ~~Charaktererstellung Stufe 2~~ — **umgesetzt** (Eintrag 31, 16.12.): Nachname `account_surnames` (Migration 035, einmalig, Endpunkt `POST /account/surname`) + Appearance (sechs Spalten, optionales Anlage-Objekt, SPAWN additiv) + Start-Kit-Mechanik `character_start_kits` (**ohne Seed** — Content offen, Festlegung (j)) | `Projekt-Status.md` 22 | ✓ |
| L5 | ~~Kampflücken~~ — **umgesetzt** (Eintrag 32, 16.12.): Regeln in `Kampfsystem.md` §23, Datenbasis Migration 036 (`skill_defense_*`, `set_key`, `item_sets`/`item_set_bonuses`, `damage_element` — **alle unbesaitet**, Werte pflegt der Content-Betrieb). Dritte, multiplikative Element-Schicht (Cap 60 %), Ausrüstungs-SkillDefense speist die §7-Formel, kumulative Set-Stufen, Cleanse/Dispel als neue Effektarten; Claim war bereits vollständig implementiert (§23.5 hält nur den Bestand fest) | `Ausruestungsfuehrung.md` §9.4/§9.5, `Kampfsystem.md` §23 | ✓ |
| L6 | ~~Quest-Kette ganz zumachen~~ — **umgesetzt** (Eintrag 33, 16.12.): Regeln in `Quest-System.md` §27.29. COLLECT/DELIVER als Lebendprüfung gegen den Inventarzustand, TALK-Credit binär an allen validierten Dialogpfaden, Itembelohnungen `rewards.items` im Loader und im Durable-Abschlussauftrag (Deliver-Entnahme, `handed_in`-Abtreten, Kapazitätsgate) — **ohne Migration, ohne Seeds** (Belohnungen sind Content). 18e dynamische/Gruppen-/Gildenquests bleibt bewusst Nur-Konzept (kein Code, keine Regel erfunden) | `Projekt-Status.md` 18 | ✓ |
| L7 | ~~Mail-System: Integration teilweise verifiziert, Freigabe ausstehend~~ — **umgesetzt** (Eintrag 35, 16.12.): Die 18g-Konvergenzlücke ist real und geschlossen: Mail-Claim-Bestellungen dürfen von normaler Persistenz nicht mehr überholt werden (dritter Abhängigkeitsschutz analog Trade/Quest), tragen Charakter + beide Revisionen im Dateinamen, und ein gelöster Quarantänefall wird beim Beitritt bei `database_revision >= target` archiviert — der deterministische Commit-ID wird damit für genau einen konvergierenden Neuversuch frei (Regeln: `Player_Persistenz.md` §43; `Coordinator.md` §23-Pointer). Suite **1200/1200** (4 neue Drain-Tests). Offen bleiben bewusst: `insert_refund_mail`-Verdrahtung gehört zur Crafting-Umsetzung (serverseitiges Crafting-System existiert nicht — kein erfundener Datenpfad) und der Pi-Sehtest als Nutzerabnahme | `Projekt-Status.md` 18g/35 | ✓ |
| L8 | ~~Spielerhandel: Ausführung/Vollzug nach Dialog+Angebot + Teststand-Aktionen fehlt der End-to-End-Pfad~~ — **umgesetzt** (Eintrag 34, 16.12.): Die Serverseite war mit 15e bereits vollständig eingebaut und geprüft (Commit über `persist::commit_validated_trade`, Inventar-Folgestand an beide Parteien, 18 Modul- + 4 Dispatch-Tests) — die Lücke lag im aktuellen Testscene: neues Panel `testclient/tc_trade.gd` + Verdrahtung in `tc_main.gd` (Kontextmenü „Handel", C2S 21/Absichten, S2C 22/Events, `pending` ≠ Erfolg, Inventar über bestehenden S2C-23-Push) + `selected_for_trade()` in `tc_inventory.gd` + i18n `tc_tr_*`. Kein Server-Code, keine Protokolländerung, keine Migration; Headless 33/33. Live-Zweiverbindungsabnahme bleibt L14 | `Projekt-Status.md` 15d/15e | ✓ |
| L9 | ~~Lua Content Scripting: nur Runtime-Basis, kein einziges echtes Content-Skript~~ — **umgesetzt** (Eintrag 36, 16.12.): Realm-Anbindung V1 nach `Lua-Scripting-System.md` §24 — eigener Service-Thread „andora-lua" mit Worker-Pool hinter begrenzten Kanälen (Realm wartet **nie** auf Lua, führt Lua **nie** unter dem World-Lock aus), erste Events aus realer produktiver Quelle (`quest_accepted` an der dauerhaften Annahme, `quest_completed` am COMMIT des Abschlusses; beide `Droppable`), Request-Ausführung über **geschlossene Freigabeliste** (einzige ausgeführte Aktion `notice` = Systemzeile an den Spieler des Eventkontexts, keine Protokolländerung, keine Migration), Handler-Auflösung auch als Environment-Funktion → eine Datei trägt Definition **und** Verhalten; `content/quests/tc_q_*.lua` sind die ersten versionierten Content-Skripte. Suite **1210/1210**. Offen bleiben bewusst: `npc_killed` (Kill-Kredit liegt in `combat_tick` unter World-Lock), Watchdog/Telemetrie (Stufen 4/5), Hot-Reload, weitere Domänen, Pi-Sehtest als Nutzerabnahme | `Lua-Scripting-System.md` | ✓ |
| L10 | ~~Protokoll-/i18n-Module: Grundgerüst, keine übersetzten Inhalte~~ — **umgesetzt** (Eintrag 37, 16.12.): serverseitiger **Key-Resolver** nach `i18n/README.md` — der Realm lädt nur den Master `i18n/en.json` als Key-Katalog und ist autoritativ darüber, *welcher* Key in eine Spielermeldung gehört; `notice` hat damit zwei Formen (`{text}` wie bisher, `{key, args}` neu) und sendet Key + Argumente im bestehenden `CHAT`-Frame — **keine Protokollversion, keine übersetzten Inhalte erfunden**. `I18N_ROOT` leer = inaktiv | `i18n/README.md`, `Projekt-Status.md` 11/37 | M |
| L11 | Weltinhalte: ~~Türme/Zinnen/Torhaus~~ + ~~Biome-Sections + Kartengeneratoren (Flüsse, Seen, Küsten)~~ + ~~Höhlen-Generator~~ + ~~Kultur-Set-Ausbau (Elfenzugang, Speicher, Seed-Lager)~~ — **komplett geliefert 17./18.12.** (Iterationen 9–12, Einträge 40/41/42/43, M1–M4; Sehabnahmen L, M, N und O offen) | `Tilefabrik.md` §7 | ✓ (Rest: Übergabe = L12, geliefert 18.12., Eintrag 44) |
| L12 | ~~Asset-Übergabe an Server/Client: Seed statt Assetliste im Protocol~~ — **geliefert 18.12.** (Iteration 13, Eintrag 44, M5): Realm pusht beim Einstieg S2C 29 `WORLD` als `(biom, seed, art)`-Tupel, Integer-Ableitung, Handreichung `content/world/biome_andora.json`, Testclient zeigt Platzhalterfelder | `Tilefabrik.md` §7 H, `architecture.md` | ✓ (echter Client = L13) |
| L13 | Echter Client: ~~Terrain-Grundrenderer (Iso-Boden aus Handreichung v2 + ausgeliefertem Atlas, Autoshape, F9)~~ + ~~Deko-Ebene Flora (Objekt-Atlas, prozedural, fensterunabhängig)~~ + ~~Klippen-/Wasserfall-Ebene (Fallkanten-Regel, animierte Fälle, rein darstellend)~~ + ~~Gebäude-/Gegenstands-Motive mit Server-Inhaltsübergabe (WORLD-Feld `siedlungen`, Realm-Ableitung, Einpass-Regel)~~ + ~~Tiefen-Einbettung der Platzhalter-Figuren (Pull über `figuren_iso()`, ein Durchsatz mit Flora/Siedlungen)~~ + ~~Renderlast-Fundament (Weglass-Regel + Nachzeichnungs-Bremsung, bildgleich nachgewiesen; Pi4 nach `Clientdarstellung_und_Performance.md` § 5)~~ — **Teilschnitte I–VI geliefert 19.12.** (Iterationen 14/15/16/17/18/19, Einträge 45/46/47/48/49/50, M6/M7/M8/M9/M10/M11; Sehabnahmen Punkte Q, R, S, T, U und V; Parität Client↔Werkzeug 3000/3000 Zellen, Deko/Wände/Siedlungen deterministisch + fensterunabhängig, Figuren tiefenrichtig, Bildgleichheit der Entlastung bytegleich; Suite 1237); Rest: Entity-Sprite-Einbau (Icon-/Figuren-Blätter geliefert, Einträge 51/52), Chunk-Texture-Batching (Zielplattform), Dekor-Feinschliff, Kampfdarstellung, Führungs-Feedback, Quest-/Handels-/Post-UI in finaler Form | `Clientdarstellung_und_Performance.md`, `Tilefabrik.md` §7 I | L (Schnitte I–VI: Q, R, S, T, U, V offen) |
| L14 | Abnahme-Läufe: Test-Pi-Prüfungen (8b/8c), grafische Abnahme 4a — **Sammelliste steht: `Abnahmen_und_Sichtests.md`** (alle offenen Sichtests, Vorbereitung, Erwartung; Vorbedingungen dort Abschnitt 3) | `Projekt-Status.md`, `Abnahmen_und_Sichtests.md` | S |
| L15 | Voice, Telemetrie-Implementierung, Wetter V1.1-Offene-Punkte | `Projekt-Status.md` 7, `Telemetrie_und_Analyse.md`, `ANDORA-WEATHER_V1.md` | später |

Entschiedene Asset-Fragen (Nutzer, 16.12.): `Assetplanung_Testszene.md` §5 —
A Geometrie-Vorlage (Befund: ein „Andora-Starter-Pack" existiert nicht, Vorlage
ist die Iso-Tafel `demo_scr.jpg`), B Icons selbst über den eigenen ComfyUI,
C Reihenfolge (Block 1 Iso-Terrain + Objekt-Sprites, Block 2 Icons + NPC),
D Artefakte ins Repo (`testclient/art/` per `.gitignore`-Ausnahme versioniert).
**Block 1 ist geliefert (16./17.12., Eintrag 38)** — es fehlt die Sehabnahme
(Abschnitt K dort); **Block 2 ist geliefert (19.12., Einträge 51/52 —
Item-Icons und Händler-Figur; Sehabnahmen W und X). Die Serverseite von L11/L12 ist
geliefert (L12, Eintrag 44 — S2C 29 WORLD); der echte Client-Renderer steht
in den L13-Schnitten I–VI (Einträge 45–50); offen sind die Sehabnahmen
K–X und der Client-Einbau der Icon-/Figuren-Blätter (L12);
die Pi- und Sichtest-Punkte stehen gebündelt in `Abnahmen_und_Sichtests.md` (L14).

## 3. Die Reihenfolge

**Phase 1 — Charakter und Kampf vollständig machen (Server).** Alles hier ist bereits
in den Dokus spezifiziert; es fehlt nur die Umsetzung im Realm.

1. **L1 rassische Startattribute** — ✓ umgesetzt mit Eintrag 22 (Nachweis in der
   Lückenkarte); entry-5-Text war veraltet.
2. **L2 A1 geführte Last** — ✓ umgesetzt 15.12. (Eintrag 29); macht die
   Ausrüstungspipeline komplett (§3-Invariante gilt jetzt).
3. **L3 Klassenwechsel + Trainer** — ✓ Trainerpfad umgesetzt 15.12. (Eintrag 30);
   Fraktions-/Zonensystem bleibt eigener Punkt (Hook steht).
4. **L4 Charaktererstellung Stufe 2** — ✓ umgesetzt 16.12. (Eintrag 31); setzt L1
   voraus (Werte beim Anlegen). Kit-Content bleibt eigener Schritt (Festlegung (j)).
5. **L5 Kampf-Lücken** — ✓ umgesetzt 16.12. (Eintrag 32); Doku zuerst
   (`Kampfsystem.md` §23), dann Code. Element-/Set-/SkillDefense-Werte und die
   Cleanse-/Dispel-Fähigkeiten selbst bleiben Content-Betrieb (Tabellen
   bewusst unbesaitet); die Kampfskill-Progression (§4, Fertigkeitpunkte durch
   Steigern) bleibt eigener Punkt — seit L5 liefert die Ausrüstung die Werte.

**Phase 2 — Inhalte zuschnüren (Server).** Bestehende Systeme fertig machen statt
neue anfangen: L6 Quest-Kette (**✓ umgesetzt 16.12.**, Eintrag 33 — Doku zuerst
in `Quest-System.md` §27.29, dann Code; Item-/Belohnungswerte bleiben
Content-Betrieb), L7 Mail-Freigabe (**✓ umgesetzt 16.12.**, Eintrag 35 —
Claim-Drain-Konvergenz geschlossen: Aufhol-Sperre, Attribution, Selbstheilung;
Regeln in `Player_Persistenz.md` §43), L8 Handels-Vollzug (**✓ umgesetzt 16.12.**,
Eintrag 34 — Serverseite war fertig; End-to-End-Pfad im Teststand geschlossen,
Regeln in `Handelssystem.md` §16), L9 Lua-Realm-Anbindung (**✓ umgesetzt 16.12.**,
Eintrag 36 — Kaskade läuft im Realm, erste Events aus realer Quelle, `notice` als
einzige freigegebene Aktion; `content/quests/` sind jetzt versionierte
Content-Skripte) und L10 i18n-Grundgerüst (**✓ umgesetzt 16.12.**, Eintrag 37 —
Realm prüft Systemzeilen-Keys gegen den Master `i18n/en.json` und sendet `key` +
`args`; übersetzte Inhalte sind damit bewusst **nicht** geschaffen). Damit ist
Phase 2 serverseitig durch; weiter mit **L11** (Weltinhalte, Phase 3). Vorher
sind die offenen Nutzerabnahmen in `Abnahmen_und_Sichtests.md` dran, und die
Quest-Content-Entscheidung dort (Abschnitt 3) blockiert L9/L6-Live-Tests.

**Phase 3 — Welt bauen (Tilefabrik → Server).** L11 Türme/Tore und Biome-Sections +
prozedurale Kartengeneratoren, L12 Übergabe (Seed ins Protocol), dann Höhlen und
Kultur-Ausbau. Diese Phase erzeugt erst die Welt, auf der die Testszene läuft.
**Erster Schritt geliefert (17.12., M1, Eintrag 40):** Türme/Zinnen/Torhaus als
Burg-Baukasten (Iteration 9, `vorschau_burg.png`, Sehabnahme Punkt L offen).
**Zweiter Schritt geliefert (17.12., M2, Eintrag 41):** Biome-Abschnitte in der
Spec + prozedurale Generatoren für Flüsse, Seen und Küsten (Iteration 10,
`vorschau_generatoren.png`, Sehabnahme Punkt M offen).
**Dritter Schritt geliefert (18.12., M3, Eintrag 42):** Höhlen-Generator
(Iteration 11, Seed-Rundwanderpfad + Wandmassen + Stalagmiten,
`vorschau_hoehlen.png`, Sehabnahme Punkt N offen).
**Vierter Schritt geliefert (18.12., M4, Eintrag 43):** Kultur-Set-Ausbau
(Iteration 12, Elfen-Zugang `wurzelanstieg` + zweiter Hüttentyp
`elfenspeicher`, Dörfer und Lager aus Seed-Positionen,
`vorschau_kulturen.png`, Sehabnahme Punkt O offen) — **L11 ist damit
werkzeugseitig durch**.
**Übergabe geliefert (18.12., M5, Eintrag 44):** L12 — der Realm sagt beim
Einstieg Oberflächen-Abschnitte als `(biom, seed, art)`-Tupel an (S2C 29
`WORLD`, rein integer abgeleitet), das Werkzeug exportiert die gemeinsame
Handreichung `content/world/biome_andora.json`, der Testclient stellt
Platzhalterfelder dar (Sehabnahme Punkt P offen). **Damit ist Phase 3
abgeschlossen** — es folgt Phase 4 (L13 echter Client-Renderer aus
Handreichung + Atlas).

**Phase 4 — Client und Betrieb.** L13 echter Client (baut auf L12 auf), L14
Abnahmefahrten (Test-Pi, grafische Abnahme), L15 Voice/Telemetrie/Wetter.

Begründung der Reihenfolge: Phase 1 ist reine Server-Arbeit an spezifizierten Regeln
(kein Design-Risiko), verfeinert den Charakter- und Kampfkern, und alles Folgende
(Start-Items, Kampf-Lücken, Client-Darstellung) hängt an genau diesen Grundlagen.

## 4. Pflege

- Erledigt: Eintrag in `Projekt-Status.md` (neue Nummer), Haken hier, Datum dazu.
- Neue Ideen landen erst hier in der passenden Phase, bevor Code entsteht.
- Reihenfolge-Änderungen sind erlaubt, wenn der Nutzer sie wünscht — dann diesen
  Abschnitt mitschreiben.
