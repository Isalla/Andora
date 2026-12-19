# Andora – offene Abnahmen und Sichtests

**Zweck:** Sammelpunkt aller Punkte, die **keine automatische Prüfung ersetzen
können**, weil sie ein Bild, einen laufenden Dienst oder zwei gleichzeitige
Verbindungen brauchen. Jede Aufgabennummer hält ihre Grenze ausdrücklich fest
(„Pi-Sehtest bleibt Nutzerabnahme"); diese Datei bündelt sie, damit **ein einziger
Abnahmetag** alle offenen Punkte abarbeitet und danach die Dokus nachgezogen
werden können.

**Stand:** 18.12.2026, `main` = Eintrag 44, Realm-Suite **1234/1234** offline grün;
offene Sehabnahmen K, L, M, N, O, P (Tilefabrik) plus die Abschnitt-3-Entscheidungen.
Diese Datei ist Arbeitsliste, keine Spezifikation — die Maßregel bleibt die
jeweils zitierte Nummer.

---

## 1. Vorbereitung (einmalig, vor dem ersten Punkt)

* [ ] **MariaDB-Dev-DB** `andora_world_dev` erreichbar, Migrationen bis **036**
      (`src/realm-rs/migrations/`) angewendet.
* [ ] **Login-Proxy (Go)** läuft; Realm (`andora-realm`) startet gegen dieselbe DB
      (`src/realm-rs/config.env.example` → `config.env`).
* [ ] **Testclient** (Godot 3.6.3, `testclient/`, **gitignored**): die Dateien
      müssen auf dem Abnahmerechner vorhanden sein — sie liegen nicht im Repo
      (`tc_main.gd`, `tc_chat.gd`, `tc_inventory.gd`, `tc_merchant.gd`,
      `tc_trade.gd`, `tc_world.gd`, `tc_post.gd`, `tc_parental.gd`, `tc_icons.gd`).
* [ ] **Zwei Instanzen** des Testclients startbereit (Handel, Spielertod,
      Gruppen-/Claim-Wege brauchen zwei gleichzeitige Verbindungen).
* [ ] **`I18N_ROOT`** (Realm-Umgebung): leer = Key-Resolver inaktiv (Punkt A2
      ist dann nicht prüfbar, Punkte A/B laufen unverändert). Für A2 auf das
      Repo-Verzeichnis `i18n/` setzen.
* [ ] **Quest-Content**: siehe Abschnitt 3 (Blocker — ohne gelöste NPC-Referenz
      startet der Realm mit `CONTENT_ROOT` gar nicht).
* [ ] Notizzettel je Punkt: **Abnahme / Abnahme mit Abweichung / Fehler**
      (Fehler hier eintragen, damit wir sie im selben Durchgang reparieren).

---

## 2. Abnahmepunkte zum Abhaken

### A — Lua-Systemzeile aus Content-Skripten (Nr. 36 / Auftrag L9)

* [ ] Quest angenommen → im Chat-Tab **„Alle"** erscheint genau eine Systemzeile
      („Auftrag angenommen: …"), Absender `system`, Kanal `system`.
* [ ] Quest abgegeben/abgeschlossen → genau eine Systemzeile („Auftrag erfüllt: …").
* [ ] **Kein** Frame für eine andere Quest: ein Event einer fremden Quest darf
      bildlich nichts auslösen.
* [ ] Spieler offline (zweiter Client ausloggen, dann Quest per Retry abschließen
      lassen) → **keine** nachgetragene Zeile beim nächsten Login (V1 verwirft).
* [ ] Log des Realm: eine Zeile `lua-service: Kaskade gestartet (N Quest-Skripte …)`
      und `lua-kaskade: aktiv (realm …)` beim Start.

Erwartung im Detail: `docs/Lua-Scripting-System.md` §24.4. Kein neuer Protocolldatensatz —
die Zeile nutzt den bestehenden `CHAT`-Frame, deshalb ist kein Client-Update nötig.

### A2 — Lokalisierte Systemzeile (`key` + `args`, Nr. 37 / Auftrag L10)

**Zustand:** noch **nicht abnehmbar** — vorgemerkt, weil zwei Dinge fehlen, die
keine Serverarbeit leisten kann. Punkte A und B sind davon **nicht** betroffen
(die senden `{text}` und laufen wie bisher).

* [ ] **Vorbedingung Client:** `testclient/tc_chat.gd` braucht einen `key`-Zweig
      (Frame-Felder `key`/`args` → `I18n.t(key, args)`; ohne Zweig zeigt der
      Client die Zeile schlicht nicht an). Client-Code liegt nicht im Repo.
* [ ] **Vorbedingung Inhalt:** ein Content-Skript muss `{key, args}` senden; kein
      versioniertes Skript tut das heute, und dafür einen Master-Key zu erfinden
      wäre ein unübersetzter Inhalt (L10-Maßstab: Grundgerüst ohne Texte).
* [ ] **Realm-Konfiguration:** `I18N_ROOT` auf das `i18n/`-Verzeichnis des Repos
      setzen (sonst ist der Resolver inaktiv und die Meldung wird abgelehnt) und
      im Startlog prüfen: `i18n: locale en = 423 keys …` plus je Locale eine
      Berichtzeile; mit kaputter `en.json` **startet der Realm nicht**.
* [ ] **Erwartung nach den Vorbedingungen:** im Client erscheint die **übersetzte**
      Zeile des gewählten Locales (Deutsch → `de.json`, fehlender Key → Englisch),
      nie ein roher Platzhalter wie `{name}` und nie der Key-Name selbst.
* [ ] **Negativprüfung (bewusst sichtbar):** Argument weglassen oder einen
      fremden Key senden → **keine** Zeile im Client, dafür eine
      `lua-request[…]: notice-Formverstoß …`-Zeile im Realm-Log. Das ist
      erwünschtes Verhalten (es wird nichts Ungeprüftes gesendet).

### B — Quest-Kette komplett (Nr. 33 / Auftrag L6)

* [ ] Annehmen am NPC (NAH-Regel), Abgeben am NPC, Questlog zeigt ACTIVE/COMPLETED.
* [ ] Fortschritt sichtbar bei allen vier Zieltypen: `kill`, `talk`, `collect`,
      `deliver`.
* [ ] Itembelohnung landet im Inventar (neue UUID), Deliver-Mengen sind entnommen,
      abgegebene Gegenstände sind abgetreten.
* [ ] Doppelabgabe abgelehnt (kein zweiter Belohnungsversand), Kapazitätsgate greift.
* [ ] Wiederholbare Quest (`tc_q_ore`) ist nach Abschluss erneut annehmbar.

### C — Post, Mail-Claims und Rückerstattung (Nr. 35 + 18g / Auftrag L7, Zugang Nr. 8c)

* [ ] Briefkasten in der Welt anklicken öffnet die Post (kein „Post"-Knopf nötig).
* [ ] Anhang abholen: Item + Idia erscheinen, Mail verschwindet aus der Liste.
* [ ] Zweimal abholen (zweiter Client / schnelles Wiederholen) → **kein**
      Doppelversand; die zweite Anfrage wird abgewiesen (`mail claim pending`).
* [ ] Harte Landung (Realm abschießen zwischen Annahme und Drain) → nach Neustart
      konvergiert der Fall auf **genau eine** Anwendung; die Ansicht bleibt
      konsistent, gelöste Fälle werden beim Login archiviert.
* [ ] Elternkontrolle-/Post-Oberflächen: keine leeren Panelzustände nach Logout/Login.

### D — Spielerhandel zwischen zwei Spielern (Nr. 34 + 15d/15e / Auftrag L8)

* [ ] Zwei Clients: Dialog öffnen, beidseitiges Angebot setzen, bestätigen.
* [ ] Nach dem Vollzug haben **beide** das richtige Inventar — ohne manuellen
      Reload (serverseitiger Push), auch nach Logout/Login (echter DB-Commit).
* [ ] `pending` ≠ Erfolg: während der Bestellung zeigt der Client keinen Erfolg.
* [ ] Abbruch/Fenster zu früh zu → keine Zustandsänderung.

### E — Spielertod und Wiederbelebung (Nr. 19)

* [ ] Tod: Bewegung gesperrt, Todesfenster sichtbar, kein Angriff mehr möglich.
* [ ] Manuelle Wiederbelebung durch Heiler wirkt (hp sichtbar, Bewegung wieder frei).
* [ ] Tod/Logout/Login: Zustand hält (keine frische Leiche, kein „hp unbekannt").

### F — NPC- und Monster-Verhalten (Nr. 24, 25, 26)

* [ ] NPC steht, wandert, patrouilliert wie konfiguriert; kein Zittern, kein
      Weglaufen außer geplant.
* [ ] **Rollenwechsel sofort im Bild**: Ein NPC, der die Rolle wechselt, ist
      unmittelbar danach als neue Rolle zu erkennen; Doppelklick auf einen Händler
      öffnet den Händler.
* [ ] Monster: Rudel folgt in Kolonne zum Lagerpunkt, Flucht verhält sich sinnvoll,
      Respawn gestreut (kein Klumpen zur selben Zeit am selben Ort).

### G — Inventar, Icons, Anordnung (Nr. 15f, 15g, 15h)

* [ ] Verschieben und Ausrüsten per Klick wirkt sofort und bleibt nach Login erhalten.
* [ ] Icons: pro Slot das richtige Symbol (Waffe/Rüstung/Trank/Proviant/Material/
      Schmuck/Quest), Platzhalter nur bei unbekannten Items.
* [ ] EQ2-Anordnung: Paperdoll mittig, Seiten-Slots, Raster — bedienbar, ohne
      Überlappung, Tooltip/Detail korrekt.

### H — Charakterauswahl und Konto (Nr. 4a)

* [ ] Nach Realm-Auswahl kommt die **kontogebundene** Charakterliste; ein anderer
      Account sieht keine fremden Charaktere.
* [ ] Charakteranlage mit Nachname + Aussehen (Nr. 31) zeigt die gewählte Darstellung
      im Spiel und nach erneutem Login (Mitprüfung, keine offene Grenze).

### I — Elternkontrolle (Nr. 8b)

* [ ] Verwaltungsoberfläche im Client lädt, Änderungen werden übernommen und sind
      nach Login noch da; ein fremder Account kann nichts setzen (403 bleibt).

### J — Dauerbeobachtung nebenbei (keine eigenen Punkte)

* [ ] Kein Frame-Drop, keine Textflut im Log, keine sichtbaren Hänger beim Tick.
* [ ] Wetterwechsel erscheint (Bestand), Chat-Kanäle filtern wie dokumentiert.

### K — Objekt-Sprites Block 1 (Nr. 38/39, Lieferung 17.12.2026)

Dateien: `testclient/art/sprites/2026-12-17_objekte/` — **Einsatzgröße ist der
Endgroessen-Atlas** `iso_objekte_atlas.png` (64×32-Raster, Manifest `.json`);
die Vorschauen liegen bei, die Karten-Vorschau enthält 28-px-Figuren als
Proportions-Lineal.

* [x] `vorschau_karte.png` (1:1!): Proportionen wirken wie im RPG-Maker-Satz —
      fass ≈ eine Kachel, marktstand 3×3-Kacheln mit Platz für eine Figur in
      der Mitte, brunnen 2×2, Bäume 4–5 und Häuser 6–7 Figurenhöhen; keine
      „riesigen Objekte" mehr, keine ablösende Schweben-Kante.
      **Vom Nutzer abgenommen am 17.12.** („jap sieht deutlich besser aus").
* [ ] `iso_objekte_atlas.png` + Manifest: je Motiv Blockgrenzen, Grundriss
      (`feld`) und unten-Mitte-Anker stimmig; kein angeschnittener Bildrand.
* [ ] `vorschau_sprites.png`: acht Motive wirken wie ein Satz (Licht von
      links-oben, Cel-Shading wie das Terrain-Set); keine Bodenplatte, kein
      Schlagschatten, kein Sage-/Lavendel-Teller mehr unter Bäumen und
      Gebäuden; Fußkanten (fass-Beine, marktstand-Theke, taverne-Sockel)
      ohne Schlieren und Härchen-Linien.
* [ ] Feincheck fass: Reifenzone unversehrt (GIMP-Korrektur darf dort nichts
      weggenommen haben) — Seitenanblick bei 3× Zoom.
* [ ] Nach L12 (Client schneidet aus dem Atlas): identischer Eindruck live
      auf dem Pi, Sortierung/Überdeckung von Bäumen vor Gebäuden stimmt.

### L — Burg-Baukasten Schritt E (Nr. 40, Tilefabrik-Iteration 9, 17.12.2026)

Dateien: `vorschau_burg.png` im Auftragsverzeichnis
`.tmp/pimmo/tilefabrik/` (Einzelteile `bauteil/*_tor.png`,
`bauteil/zinnen_*.png`, `bauteil/dach_pyr_*.png`, Brückenteil) —
Abnahme vor Einlagerung, nichts lädt/delivers den Baukasten ohne Freigabe.

* [ ] Gesamtblatt: vier Bauten (Wachturm, Bergfried, Mauerzug, Torhaus) wirken
      wie ein Satz im Stil des Bestands (Cel-Shading, Sieblinien, Material
      `wand_stein_quader`); kein neues KI-Bild im Spiel — alles Montage.
* [ ] Türme: Pyramidendächer sitzen mittig und bündig auf den Wandkränzen
      (1×1 und 2×2), Firsthöhe wirkt turmartig, nicht wie ein zu kleines Walm-Dach.
* [ ] Zinnenkranz: Zahn/Kerbe-Profil auf Mauerzug und Torjoch sauber lesbar,
      Kerben wirken wie Wehrgang-Schatten, keine Treppen-Stufenartefakte an den
      Rautenecken; Mauerplatte (Laufhöhe) schließt die Fuge zwischen vorderer
      und hinterer Zinnenreihe.
* [ ] Torwand: Spitzbogen offen (kein Türblatt), Durchgang dunkel mit
      Bodenlicht, Bogenrahmen steinern — wirkt begehbbar, nicht wie ein Fenster.
* [ ] Torhaus: zwei Flankentürme + Torjoch als **ein** Bauwerk lesbar;
      Dachbrücke liegt in TurmtTraufhöhe über dem Tor, Giebeldach deckt das
      Torjoch, Überstände der Türme verdecken die Brückenköpfe.
* [ ] Proportionen: Mauerzug/Türme relativ zur 28-px-Figur glaubwürdig
      (Mauer zwei Stockwerke, Türme drei) — Seitenvergleich mit
      `vorschau_bauwerke.png`.

### M — Karten-Generatoren Schritt F (Nr. 41, Tilefabrik-Iteration 10, 17.12.2026)

Dateien: `vorschau_generatoren.png` im Auftragsverzeichnis
`.tmp/pimmo/tilefabrik/` (Biome-Regeln in `tools/tilefabrik/specs/andora.toml`,
`[biom.*]`) — Abnahme vor jeder Server-Seite; Übergabe `(biom, seed, art)`
ins Protocol ist Schritt H (= L12), es existiert noch kein Generator-Code
im Realm.

* [ ] Gesamtblatt: alle vier Karten wirken wie ein Satz im Stil des Bestands
      (Cel-Shading-Böden, weiche Blenden, Schaumring am Wasser); kein neues
      KI-Bild, kein Kachel-artefakt an den Kartenrändern.
* [ ] Flusstal: der Lauf liest sich als **Fluss** (1–2 Kachel breites Bett,
      sandige Uferstreifen, Quellsee oben), nicht als See; Mäander und Breite
      wechseln, das Bett reißt nicht ab und klebt nicht an der Kartengrenze.
* [ ] Seen: mehrere Seen unterschiedlicher Größe, Ufer überall weich (Sandring),
      keine Treppel-Kanten; grünes Band (Erde-Hochland) sparsam, nicht fleckig.
* [ ] Küste: Küstenlinie läuft über die ganze Karte, Strandstreifen durchgehend,
      Meer wirkt wie Meer (nicht wie Überflutung); ein Binnensee im Binnenland
      ist erwünscht, darf die Küstenlinie aber nicht zerschneiden.
* [ ] Wüsten-Feld (gleiches Seed 11 wie das Seen-Feld): gleiches Relief, weniger Wasser,
      Sand statt Gras — „neues Biome = ein Spec-Abschnitt" sichtbar belegt.
* [ ] Deko: Bäume stehen auf Flachland, nicht im Wasser, Proportionen wie in
      `vorschau_karte.png` (Endgrößen der Spec).
* [ ] Bewertungsfrage an den Nutzer: reicht die Zerlegung **Biome × Bauart**
      (Server sendet später nur `(biom, seed, art)`), oder sollen weitere
      Bauarten dazu (Bergkamm mit Klippen/Wasserfall, Wiesenbach, Flussmündung)?

### N — Höhlen-Generator Schritt G (Nr. 42, Tilefabrik-Iteration 11, 18.12.2026)

Dateien: `vorschau_hoehlen.png` im Auftragsverzeichnis
`.tmp/pimmo/tilefabrik/` (Rohtextur `roh/boden_hoehle.png`, Regel in
`specs/andora.toml` `[biom.hoehle*]`) — Abnahme vor Server-Anschluss;
Übergabe ist Schritt H (= L12), beleuchtete Höhlen live gibt es noch nicht.

* [ ] Gesamtblatt: die vier Karten lesen sich als **innen** — helle begehbare
      Gänge und Hallen, eingefasst von dunklen Wandmassen; Stalagmiten
      stehen an den Wänden, nicht frei im Gang.
* [ ] Höhlenboden (das einzige neue KI-Bild): nasser Schotter, passt tonig zu
      Fels und Erde; kein Muster-Bruch an Kachelrändern, kein „Glitzer" billiger.
* [ ] Wände: dunkel aber mit sichtbarer Felsstruktur (kein einfarbiges
      Blau-Feld), helle Oberkante + dunkle Tropfkante zur Gangseite —
      Grenzen Gang/Wand sind auf einen Blick erkennbar.
* [ ] Gänge: 1–2 Kachel breit, mit Hallen; kein toter Endlos-Block, keine
      ausgeschnittene Rechteck-Ecke; der Randgürtel ist überall Wand.
* [ ] Seehöhlen (unten): Wasser steht in den Senken der Hallen, Schaumring
      wie an der Teichküste; Ufer = Grundfläche (kein Sand — darf so).
* [ ] Dunkelung: Gangmitte hell, zur Wand hin schattig — wirkt wie
      „Decke fehlt noch", nicht wie schmutziger Bildschirm.
* [ ] Proportionen: Stalagmiten relativ zur begehbaren Gangbreite glaubwürdig
      (ca. halbe Figurenhöhe).
* [ ] Bewertungsfrage: reichen trocken + Seehöhle als Typen, oder zuerst
      Kristall-/Pilzhöhle (neue `[boden.*]`/`[flora.*]`-Zeilen) vor L12?

### O — Kultur-Set-Ausbau Schritt D (Nr. 43, Tilefabrik-Iteration 12, 18.12.2026)

Dateien: `vorschau_kulturen.png` im Auftragsverzeichnis
`.tmp/pimmo/tilefabrik/` (Rohteile `roh/gebaeude_elfenspeicher.png`,
`roh/gegenstand_wurzelanstieg.png`) — Abnahme vor Server-Anschluss;
begehbares Zelt-Inneres und Elfen-Sichtbarkeit sind Client-Themen (H).

* [ ] Wurzelanstieg (neues KI-Bild): liest sich als Begehweg (Stufen
      erkennbar, Geländer plausibel), passt stilistisch zu Elfenbaum und
      -hütte; endet im Demo bündig an der Plattformkante, ohne diese zu
      überdecken.
* [ ] Elfenspeicher (neues KI-Bild): deutlich kleiner als die Wohnhütte,
      aber derselbe Wuchs (Stammfuß, Balkon, Tor) — auf einen Blick
      „zweiter Hüttentyp“, nicht „halbfertige Hütte“.
* [ ] Elendorf-Layouts (Seed 3 vs. 8): verschiedene Baumstellen und
      Huette/Speicher-Zuteilung, aber beide lesbar — Wohnhütte immer da,
      Brücken schließen an den Balkonen an, keine Brücke ins Leere.
* [ ] Nomadenlager (Seed 5 vs. 21): Feuer mittig, Jurte innen, First- und
      Kegzelte nach außen — Lager wirken gewachsen, nicht aufgereiht; keine
      überlappenden Zelte.
* [ ] Determinismus-Zusage: gleiche Seeds ⇒ gleiche Dörfer (stichprobenhaft
      nachvollziehbar, wenn du denselben Build nochmal läufst).
* [ ] Bewertungsfrage: Sind Zugang + Speicher als L11-Ausbau genug, oder
      soll vor L12 noch ein dritter Kulturtyp (z. B. Fischer/Weber-Set am
      Wasser) — je ein `[gebaeude.*]`-Abschnitt plus ein KI-Bild?
* [ ] Hinweis: `vorschau_karte.png` hat einen neuen MD5 — die beiden neuen
      Sprite erscheinen im Teile-Schauraum der Handmuster-Karte
      (bewusste Inhalts-Erweiterung, Kacheln unverändert). Ist das so
      gewollt, oder soll die Schauraum-Karte auf einen festen
      Bestands-Satz eingefroren werden?

---

### P — Welt-Übergabe Schritt H (Nr. 44, Tilefabrik-Iteration 13, 18.12.2026)

Dateien: Realm-Code `src/realm-rs/src/worldgen.rs` (+ `protocol.rs`,
`handlers.rs`, `config.rs`), Handreichung `content/world/biome_andora.json`,
Testclient `tc_world.gd`/`tc_main.gd`/`shared/protocol.gd` (die `.gd` des
Testclients sind repo-seitig gitignore-Ausnahme — die Änderungen liegen in
der lokalen Arbeitskopie). **Sichtest braucht einen neu gebauten und neu
gestarteten Realm** (`cargo build -j 1`, das Binary bettet die Handreichung
per `include_str!` ein) und den Testclient dieser Arbeitskopie.

* [ ] Nach dem Einstieg (WELCOME) erscheint die Welt in **25 farbigen
      Feldern** (5×5, je 24×20 m) mit Beschriftung `biom/art · seed`; der
      Spieler steht mittig im mittleren Feld. Randlinien schließen bündig
      (keine Lücken/Überlappungen).
* [ ] Die Konsolenzeile `[world] S2C WORLD: 25 Abschnitte, world_seed …`
      kommt genau einmal pro Einstieg (Push nach WEATHER).
* [ ] Biome-Farben lesenbar: andora grün, steppe oliv, wueste sandig,
      sumpf dunkelgrün — ein Feld pro Abschnitt, keine Höhlen-Felder.
* [ ] Determinismus: zweiter Einstieg an derselben Stelle ⇒ identische
      Tupel; Einstieg zwei Abschnitte weiter ⇒ Fenster verschoben, aber
      überlappende Abschnitte haben dieselben Tupel (Stichprobe).
* [ ] Bewertungsfrage: Abschnittsmaß 12×10 Kacheln (24×20 m) und
      Standard-`WORLD_SEED` 20261218 so gehalten, oder andere Werte?
* [ ] Entscheidungsfrage für L13: zieht der echte Client den Atlas
      direkt aus `iso_atlas.png` + Manifest (wie exportiert) — oder
      möchtest du vorher noch eine Zwischenvorschau (Standbild einer
      Generator-Karte als Godot-Szene)?
      *(Stand 19.12.: Der L13-Teilschnitt Nr. 45 beantwortet die Frage
      praktisch — der Client liest den ausgelieferten Atlas direkt und
      prüft vorher seine MD5; das Standbild liegt als `iso_ansicht.png`
      in `.tmp/pimmo/tilefabrik/m6_renderer/` bei Punkt Q.)*

---

### Q — Terrain-Renderer L13-Schnitt I (Nr. 45, Tilefabrik-Iteration 14, 19.12.2026)

Dateien: `testclient/tc_terrain.gd` (neu) und `tc_world.gd` (F9, Projektion,
Iso-Umschaltung) — beides lokale Arbeitskopie (`.gd` gitignored);
Handreichung `content/world/biome_andora.json` jetzt **Version 2**
(Rang-Tabelle + `terrain_atlas`-Block), Realm bettet sie neu ein
(`cargo build -j 1`). Der Atlas ist der **unverändert ausgelieferte**
Block-1-Atlas vom 16.12. (`testclient/art/tileset/iso/2026-12-16_terrain/`,
62 Kacheln, MD5 `44ac638d…`) — es wurde nichts an `testclient/art/`
geschrieben. Offline-Beweise (liegen bis zur Abnahme in
`.tmp/pimmo/tilefabrik/m6_renderer/`): Paritätslauf **3000/3000 Zellen
deckungsgleich** zwischen Client-Port und normativem Werkzeug-Generator
(Material und Kachel), Beweisbild `iso_ansicht.png` (echtes Godot-Rendering
des goldenen Fensters).

* [ ] Realm neu bauen und starten, Testclient dieser Arbeitskopie:
      Einstieg wie bisher (Vektorsicht mit Platzhalterfeldern unverändert).
* [ ] **F9** drücken: der Boden erscheint als zusammenhängende Iso-Fläche —
      Wasser bläulich, Strand sandig, Wiese grün; an den Ufern sitzen die
      Übergangskacheln **ohne Fugen und ohne versetzte Rauten**.
* [ ] Bewegung (WASD): Spieler bleibt Bildschirmmitte, Boden rollt unter ihm
      weg, Marker/Beschriftungen/Effekte sitzen weiter korrekt (Klick auf
      einen NPC trifft denselben, auch im Iso-Modus).
* [ ] Nochmal **F9**: zurück zur Vektorsicht (Raster, Platzhalterfelder,
      Abschnittsschilder sichtbar) — beide Ansichten wechselbar, ohne
      Neustart.
* [ ] Ausfallprüfung: Atlas-Datei kurz unlesbar machen (z. B. umbenennen),
      neu einsteigen, F9 probieren — der Client **bleibt sichtbar auf den
      Platzhalterfeldern** und meldet die MD5-Abweichung in der Konsole;
      Rückbenennen + erneuter Einstieg ⇒ Iso geht wieder.
* [ ] Vergleich mit dem Werkzeug: derselbe Abschnitt (z. B. das goldene
      Fenster, `WORLD_SEED` 20261218) — Wasser-/Landverteilung stimmt mit
      `vorschau_generatoren.png`-Charakter derselben Bauart überein
      (kein Pixelbild-Vergleich, dieselbe *Kartenform*).
* [ ] Bewertungsfrage: gefällt die Kachelästhetik so (die Rasterlinien
      gehören in die Atlas-Kacheln — bei Bedarf neue Atlas-Lieferung ohne
      Linien), und sollen als nächster L13-Schnitt die 64-px-Ebenen
      (Klippen + Wasserfall-Animation) zuerst kommen oder die
      Dekorations-Sprites (Bäume/Gebäude aus dem Objekt-Atlas)?
      *(Stand: die Dekorations-Sprites kamen sofort als Schnitt II
      nach — Punkt R; die 64-px-Ebenen bleiben als Option offen.)*

---

### R — Deko-Ebene L13-Schnitt II (Nr. 46, Tilefabrik-Iteration 15, 19.12.2026)

Dateien: `testclient/tc_terrain.gd` (Deko-Pfad, lokale Arbeitskopie) und
das Werkzeug (`export_handreichung` schreibt den neuen Block
`objekte_atlas` — Handreichung `content/world/biome_andora.json` enthält
jetzt PNG- und Manifest-MD5 des Objekt-Atlanten; Realm-Code unverändert,
nur die eingebettete JSON hat einen Zusatzschlüssel ⇒ Realm **neu bauen**
für den identischen Stand). Der Objekt-Atlas ist die **unverändert
ausgelieferte** Fassung vom 17.12. (`iso_objekte_atlas.png`, MD5
`7001abcf…`, Manifest `e22dc5bb…`) — kein Eingriff in `testclient/art/`.
Offline-Beweise (`.tmp/pimmo/tilefabrik/m6_renderer/`): Deko-Dumps zweier
unabhängiger Läufe **bytegleich** (Determinismus), 3×3-Fenster setzt in
den gemeinsamen Abschnitten **dieselben Bäume** wie das 25er-Fenster
(Fensterunabhängigkeit), Beweisbild `iso_ansicht_deko.png` (52 Setzungen
im goldenen Fenster: Birken im Sumpf, Kiefern in der Steppe,
Andora-Mix auf Wiese).

* [ ] Realm neu bauen und starten, Testclient dieser Arbeitskopie, F9:
      auf dem Flachland der Biome stehen Bäume — Andora mischt
      Eiche/Kiefer/Birke, Steppe nur Kiefern, Sumpf nur Birken, Wüste
      bleibt kahl; auf Wasser, Sand und Hochland steht nichts.
* [ ] Determinismus im Betrieb: zweiter Einstieg an derselben Stelle ⇒
      derselbe Bewuchs; zwei Abschnitte weiter ⇒ der Rand des neuen
      Fensters zeigt dieselben Bäume, die vorher am Rand standen
      (keine Neu-Auslosung beim Verschieben).
* [ ] Überlagerung: Bäume im Vordergrund verdecken korrekt welche
      dahinter; Marker/Beschriftungen bleiben über der Deko sichtbar.
* [ ] Ausfallprüfung: `iso_objekte_atlas.png` kurz umbenennen, neu
      einsteigen, F9 ⇒ **Boden ohne Bäume**, Konsole meldet die
      MD5-Abweichung; Rückbenennen ⇒ Deko wieder da.
* [ ] Bewertungsfragen: Dichte sichtbar genug? (Andora 12 %, Steppe 4 %,
      Sumpf 6 % der Flachlandkacheln — Werte stehen in der Spec und
      wandern über den Export in den Client.) Größenverhältnis Baum zu
      28-px-Figur passend, oder wirken die Flora-Motive zu hoch/klein?
* [ ] Richtungsfrage danach: Klippen-/Wasserfall-Ebenen (Regel wäre neue
      Festlegung, Kacheln liegen im Terrain-Atlas) oder erst die
      Gebäude-/Gegenstands-Motive samt Server-Inhaltsübergabe?
      *(Stand: die Klippen-/Wasserfall-Ebene kam sofort als Schnitt III
      nach — Punkt S; die Gebäude-/Gegenstands-Motive kamen mit der
      Server-Inhaltsübergabe als Schnitt IV nach — Punkt T.)*

---

### S — Klippen-/Wasserfall-Ebene L13-Schnitt III (Nr. 47, Tilefabrik-Iteration 16, 19.12.2026)

Dateien: nur `testclient/tc_terrain.gd` (Wand-Ebene, lokale Arbeitskopie) —
Werkzeug, Handreichung und Realm bleiben **unverändert**: die Regel ist
rein darstellend und baut auf dem Terrain-Atlas-Block aus Version 2 auf
(`klippe_front`, `wasserfall_front` + `_f1`/`_f2`, `wasserfall_schaum`;
Rasterhöhen stehen im Block, die Rang-Tabelle entscheidet über Fallkanten).
Festlegung § 7 „Schritt I, Schnitt III": Fallkante = Kappe Rang ≥ 3
(`gras`/`fels`/`platten`) vor Nachbar Rang ≤ 1 (`wasser`/`sand`), die Wand
hängt **unter** der Rautenoberkante der Kappe herab (Anker am ausgelieferten
Atlas pixelweise verifiziert); fallen beide Vorderkanten ins Wasser, malt
der animierte Fall (3 Phasen, 250 ms) und beide Nachbarzellen schäumen.
Die Material-/Kachel-Parität aus Schnitt I bleibt Messlatte — unverändert
3000/3000 nachgerechnet. Offline-Beweise (`.tmp/pimmo/tilefabrik/
m6_renderer/`): Wandlisten zweier Läufe **bytegleich**, das 3×3-Fenster
setzt in den gemeinsamen, randfreien Kappen **dieselben Wände**
(Fensterunabhängigkeit; Kappen der äußeren Süd-/Ost-Zeile sind von der
Randregel ausgenommen), Beweisbilder `iso_ansicht_klippe.png` +
`ausschnitt_fall.png` (125 Wand-Einträge im goldenen Fenster, darunter
7 Fälle;
sichtbarer Fall bei Kappe (−7, 2)).

* [ ] Realm bauen und starten, Testclient dieser Arbeitskopie, F9: an
      Küste und Seenrand stehen Felswände genau dort, wo Wiese direkt an
      Wasser oder Sand grenzt — **nicht** an sanften Wiese↔Erd-Übergängen;
      die Oberfläche der Kappen bleibt ihre normale Autoshape-Kachel.
* [ ] Wasserfall: eine Klippe, die beidseitig ins Wasser fällt, zeigt das
      hellblaue Fallsband in drei Phasen (250 ms-Bildwechsel), darunter
      schäumen die zwei Becken; Vergleichsbild `ausschnitt_fall.png`.
* [ ] Tiefenprobe: Bäume **auf** der Klippe stehen vor der Wand, Bäume im
      Tal **unter** ihr werden von ihr verdeckt; Marker/Beschriftungen
      bleiben über allem lesbar.
* [ ] Fensterprobe: zwei Schritte fahren ⇒ dieselben Wände an derselben
      Küste (keine Neu-Auslosung); am äußeren Fensterrand steht keine
      halbe Wand ins Unbekannte hinaus.
* [ ] Bewertungsfragen: wirkt die Steilküste zu oft (sie sitzt an jeder
      Wiese-am-Strand-Kante) oder passend? Hilft das Steinband beim Lesen
      von Höhenkanten, oder stört es die Fläche? Falls seltener gewünscht:
      Regelverschärfung „nur bei Rang-Abstand ≥ 3 zur Kappe" wäre eine
      neue Festlegung (dann entfällt Wiese↔Sand).
* [ ] Auslassung zur Kenntnis: `klippe_w|s|e` und `wasserfall_lippe`
      bleiben unbenutzt (eingebrannte Oberfläche bzw. erhöhtes Wasser —
      gehört einem echten Höhen-Renderer); ist das für Block-1-Optik ok?

---

### T — Siedlungen L13-Schnitt IV (Nr. 48, Tilefabrik-Iteration 17, 19.12.2026)

Dateien: `src/realm-rs/src/worldgen.rs` (Realm-Ableitung + WORLD-Feld,
drei neue Tests), `shared/protocol.gd` (Kommentar zum additiven Feld),
`testclient/tc_terrain.gd` (Einpass-Regel + vereinheitlichter
Sprite-Durchsatz, lokale Arbeitskopie) — Werkzeug, Handreichung,
Terrain-Atlas und Objekt-Atlas bleiben **unverändert**: die Siedlungen
nutzen ausschließlich Motive des ausgelieferten `objekte_atlas`-Blocks
(`cottage`, `taverne`, `marktstand`, `brunnen`, `fass`), kein neues
KI-Bild. Festlegung § 7 „Schritt I, Schnitt IV": der **Realm** sagt je
Abschnitt deterministisch an (Dichte `h % 7`, Wüste nie, drei
Montage-Pläne weiler/hof/marktflecken mit globalen Kacheln je Motiv) —
der Client rät nichts, er **passt ein**: Spiral-Suche (Erstpass (0,0),
Umkreis bis Radius 3), alle Grundriss-Zellen müssen Rang ≥ 2 haben und
frei von Wand-/Schaum-Zielen (Schnitt III) und fremden Grundrissen sein;
findet die Spirale nichts, entfällt die Gruppe komplett. Flora weicht
eingeplanten Grundrissen. Parität Material/Kachel bleibt Messlatte
(unverändert 3000/3000 nachgerechnet). Realm-Suite **1237/1237**
(neu: Überlappungsfreiheit der Pläne, Determinismus/Dichte/Bereich im
120×120-Fenster, goldenes Fenster mit 5 angesagten Gruppen — erste auf
Abschnitt (0,−2) „hof" und Kacheln (5,−18)/(8,−18)/(8,−17) festgepinnt).
Offline-Client-Nachweise (`.tmp/pimmo/tilefabrik/m6_renderer/`): Dumps
zweier Läufe **bytegleich** (inkl. Einpassung), randfreie Gruppe im
3×3-Fenster trägt dieselbe Schiebe, keine Flora auf einem Grundriss,
jede Grundrisszelle festes Land ohne Wandziel; Beweisbild
`iso_ansicht_siedlung.png` (Kamera auf dem Weiler bei Kachel (12, 12):
Cottage, Brunnen, Fass, umstellte Flora, rechts Rand mit Klippenwand
und Wasserfall). Im goldenen Fenster: **5 angesagt, 3 eingeplant** —
weiler (1,−1) und marktflecken (−1,1) fallen regelkonform aus (im
Verschiebe-Radius liegt immer Wasser oder Sand).

* [ ] Realm bauen und starten, Testclient dieser Arbeitskopie, F9:
      Dörfer stehen im Land — Cottage/Haus mit Fachwerk-Dach, Brunnen
      mit Holzgerüst, Fässer; Motive stehen **auf** ihrem Geländeraster
      (Unterkante auf der Südseite des Grundrisses), nicht schwimmend
      oder schwankend.
* [ ] Tiefenprobe: Bäume hinter dem Haus werden vom Haus verdeckt,
      Bäume davor stehen davor; an Klippenwänden bleibt die Wand sichtbar,
      kein Haus klebt auf einer herabhängenden Felsfront.
* [ ] Determinismus: zweiter Einstieg an derselben Stelle ⇒ dieselben
      Dörfer an derselben Stelle; kein Baum auf einem Grundriss.
* [ ] Dichte-Eindruck: im goldenen Fenster 5 Ansagen / 3 Orte — passt
      die Verteilung (≈ 14 % der Abschnitte), oder zu luftig/zu voll?
      Zwei Ansagen fielen dem Gelände zum Opfer: ist die Einpassung
      (starr, Radius 3, ganze Gruppe oder gar nichts) so in Ordnung,
      oder lieber Plan-Varianten mit kleinerem Grundriss?
* [ ] Größenvergleich: Haus und Brunnen zur 28-px-Figur und zu den
      Bäumen — wirken die Gebäude als Maßstab richtig, oder dominieren
      sie die 24×20-m-Abschnitte?
* [ ] Ausfallprüfung: `iso_objekte_atlas.png` umbenennen, neu einsteigen,
      F9 ⇒ Boden ohne Bäume **und** ohne Dörfer (beide Ebenen hängen am
     selben MD5-Block), Realm-Konsole unverändert; Rückbenennen ⇒ alles
      wieder da.
* [ ] Richtungsfrage danach: Entity-Sprites (Spieler/N/Monster im
      Iso-Bild) oder Kampf-/Quest-UI in finaler Form?
      *(Stand: die Tiefen-Einbettung der Platzhalter-Figuren kam sofort als
      Schnitt V nach — Punkt U; die echten Entity-Sprites aus Block 2
      ersetzen die Scheiben an genau dieser Durchsatzstelle.)*

---

### U — Tiefen-Einbettung der Figuren L13-Schnitt V (Nr. 49, Tilefabrik-Iteration 18, 19.12.2026)

Dateien: `testclient/tc_terrain.gd` (Figuren-Pull + Zeichnung im
Sprite-Durchsatz) und `testclient/tc_world.gd` (`figuren_iso()`,
Vektorpfad nur noch ohne F9) — **beides lokale Arbeitskopien (gitignored)**;
Realm, Protokoll, Werkzeug, Handreichung und beide Atlanten bleiben
**unverändert**: Es ist dieselbe Darstellung derselben Entities
(SPAWN/MOVE), nur tiefenrichtig. Festlegung § 7 „Schnitt V zu Schritt I\":
der Renderer holt sich die Figurenliste pro Draw über den Elternknoten
(Pull, wie die Kamerakopplung), Figurentiefe = Zelle der Kachelkoordinaten,
Einfädelung in den vereinheitlichten Sprite-Durchsatz (Gebäude → Deko →
Figur); Wände des Schnitts III bleiben **über** den Figuren (eine Figur in
einer Wandzelle steht vor der Felsfront). Nicht eingebettet, weil
Lesbarkeit über Verdeckung geht: Loot, Briefkästen, Schilder,
Schadenszahlen, Effekte, Wetter. Erscheinung unverändert: Scheiben in den
Serverfarben (eigen Blau, andere Rot, Monster rot, friedlich gelb mit
hellem Rand), HP-Balken 30×4, gelber Zielring. Offline-Nachweise
(`.tmp/pimmo/tilefabrik/m6_renderer/`): Standbild
`iso_ansicht_entitaeten.png` (MD5 `35fe0107…`) mit vier gestellten Figuren —
die hinterste liegt pixelgenau unter dem Kiefernstamm (0 rote Pixel im
Figurenfeld, nur Stamm-Braun), die eigene Figur steht mit Balken und
Zielring sichtbar **vor** dem Cottage, die friedliche gelbe frei auf der
Wiese, die blaue mit 30-%-Balken vor der Felsrandzelle; Regressionslauf:
Dumps zweier Läufe weiterhin bytegleich, Fenster probe fensterunabhängig,
Strukturwachen wahr, Deko 52 / Wände 125 / Siedlungen 3 Gruppen 9 Motive
unverändert, Parität **3000/3000**; Kompilierhärtung grün (fails=0).

* [ ] Realm starten, Testclient dieser Arbeitskopie, F9, über Wiese/Wald/
      Dorf laufen: Figuren werden von Bäumen, Häusern und Felswänden im
      Süden **verdeckt**, wenn sie dahinter stehen — und schieben sich
      vornüber, wenn man darunter tritt (kein Abreißen, kein Flackern).
* [ ] Balken und Zielring bleiben an der Figur, auch tiefenrichtig
      verdeckt der Balken mit (gehört zur Figur); Namen, Schadenszahlen,
      Loot- und Briefkasten-Marker bleiben **über allem** lesbar —
      absichtlich, ist das so in Ordnung?
* [ ] Bewegung: bei WASD-Lauf ziehen Körper + Balken rahmenrichtig mit
      (kein Nachlaufen, kein Stehenbleiben der Scheibe).
* [ ] Ausstieg: F9 zurück ⇒ Vektoransicht unverändert wie vor Schnitt V
      (Figuren, Balken, Ringe wie immer); zweites F9 ⇒ wieder iso.
* [ ] Maßstabs-Eindruck: 10/11-px-Scheiben zu Häusern, Bäumen und der
      28-px-Kachel — wirken Figuren und Dörfer zusammen stimmig, oder
      brauchen die Scheiben bis zu den Block-2-Sprites einen größeren
      Standfuß/Schatten?

---

### V — Renderlast-Fundament L13-Schnitt VI (Nr. 50, Tilefabrik-Iteration 19, 19.12.2026)

Dateien: `testclient/tc_terrain.gd` (Weglass-Regel, Nachzeichnungs-
Bremsung, Lastenzähler, Phasen-Anker) und `testclient/tc_world.gd`
(kein 60-Hz-Nachdrücken mehr) — **beides lokale Arbeitskopien
(gitignored)**; Realm, Protokoll, Werkzeug, Handreichung und Atlanten
bleiben **unverändert**, und auch das **Bild selbst ändert sich nicht**:
Die Entlastung ist nachgewiesen **bildgleich**. Festlegung § 7
„Schnitt VI zu Schritt I“ (Pi4-Vorgabe `Clientdarstellung_und_
Performance.md` § 5: 60/30-FPS-Ziel, Schutzmechanismus
„Chunk-Texture-Batching“): jeder Durchsatz prüft sein Rechteck exakt
gegen den Schirm — **nur völlig unsichtbare** Stücke entfallen; der
Renderer zeichnet nur noch, wenn Kamera, Figurenbestand, Fall-Phase
(4 Hz, nur bei sichtbarem Fall) oder Fenstergröße sich ändern.
Offline-Nachweise (`.tmp/pimmo/tilefabrik/m6_renderer/weglass_check.gd`):
Alt-Kopie (Iteration 18) und Neu-Zeichner rendern dieselbe Szene
(goldenes Fenster, vier gestellte Figuren, feste Phase) im selben
Prozess — **Rohpuffer bytegleich**, beide PNGs MD5 `35fe0107…`
(deckungsgleich mit dem M10-Beweisbild); Lastenbericht im Beweisfenster:
Boden **674/3000** Rauten, Wände 38/125, Sprites 10/61, Figuren 4/4 —
rund vier Fünftel der Boden-Zeichenarbeit entfallen; Bremsungsbericht:
90 Rahmen im Stand — **alt 90 Nachläufe, neu 0**, ein Kamerawechsel
löst sofort wieder einen aus; Regression: Deko-/Wand-/Siedlungs-Dumps
zweier Läufe weiterhin bytegleich, Fensterproben und Strukturwachen
wahr, Parität **3000/3000** unberührt; Kompilierhärtung grün.

* [ ] Realm starten, Testclient dieser Arbeitskopie, F9: die Welt sieht
      **aus wie vor Schnitt VI** (Beweis: die Bilder sind bytegleich) —
      trotzdem: beim Herumlaufen flüssiger? An den Kartenrändern dürfen
      **keine Löcher** im Boden erscheinen, wenn der Schirm größer wird
      oder die Kamera sich bewegt.
* [ ] Randprobe: bis an den Fensterrand scrollen/laufen — Kacheln,
      Bäume, Häuser und Wände wachsen **nahtlos** nach, kein Ruckeln,
      kein Flackern beim Wiedereintritt ins Bild.
* [ ] Wasserfallprobe: der animierte Fall im Bild wechselt weiter alle
      250 ms die Phase; steht er **außerhalb** des Bildes (weggelaufen),
      darf er stillstehen — und muss sofort weiterlaufen, sobald er
      wieder sichtbar wird.
* [ ] Standprobe: im Stand (kein Fall sichtbar) sollte der
      Terrain-Bildinhalt vollständig ruhig stehen — FPS rauf? Auf dem
      Entwicklerrechner per Anzeige, auf dem Pi4 später per Messung.
* [ ] Figurenprobe: andere Spieler bewegen sich, während **man selbst**
      steht — die Scheiben ziehen nach (Figuren-Fingerabdruck löst das
      Nachzeichnen aus), die eigene Welt bleibt dabei korrekt.
* [ ] Nach der Messung auf dem Pi4 (L14): reichen Weglassung + Bremsung,
      oder braucht es das eigentliche Chunk-Texture-Caching (dann:
      eigener Schnitt mit Zielplattform-Werten)?

### W — Item-Icons Block 2 (Nr. 51, Tilefabrik-Iteration 20, 19.12.2026)

Grundlage: `testclient/art/icons/2026-12-19_icons/` (Atlas 1024×1024,
16 Icons à 256-Zelle, `vorschau_icons.png`, README mit Provenienz).

* [ ] Blattrundblick: 16 Icons auf einem Blatt — einheitlicher Stil
      (Inkenline, Sättigung, Glanzlicht, Lichteinfall oben-links gemäß
      `Assetplanung` §1.3)? Auffällig: nicht jedes Motiv hat denselben
      Schlagschatten-Grad (Edelstein/Holz/Amphora mit Bodenschatten,
      Schwert/Kräuter ohne) — bewusst so in Ordnung?
* [ ] Einzelsicht 3×: `schwert.png` (Runde 2, Hintergrundast weg — sitzt
      an der Klingenschneide alles sauber?), `wolfsfell.png` (Prompt sagte
      "spread legs" — geliefert ist ein reines Fellstück ohne Läufe:
      als Beute-Icon annehmbar?), `sack.png`/`keramik.png` (sehr schmal —
      füllt die 256er-Zelle nur in Höhe, im Inventarschlitz okay?).
* [ ] Familien-Abdeckung: Genügen die 16 Motive für die Testscene
      (Dev-Items, Heiltrank, drei Beute-Arten, je ein Vertreter pro §1.3-
      Familie), oder fehlen konkrete Wünsche (z. B. Eisenbarren statt nur
      Gold, Broten/Käse fürs Wirtshaus)? Nachzüge laufen über `[icon.*]`.
* [ ] Live-Nachzug (nach L12/Inventar-UI): Der Client schneidet die
      256er-Zellen aus `icon_atlas.png` (Manifest `icon_atlas.json`) und
      skaliert nur beim Zeichnen auf die Slotkante — Icons im
      Inventar-/Laden-UI ohne Randflimmern oder Weichzeichnung sehen.

### X — NPC-Figur Block 2 (Nr. 52, Tilefabrik-Iteration 21, 19.12.2026)

Grundlage: `testclient/art/figuren/2026-12-19_haendler/` (Blatt 160×48,
Händler mit Stand + 4 Gehrichtungen, `vorschau_figuren.png`,
`vorschau_proportion.png`, README mit Provenienz dreier Runden).

* [ ] Wiedererkennung: Ist der Händler auf dem 30-px-Sprite als dieselbe
      Figur wie `probe3_figuren.png` lesbar (weißer Bart, kastanienrotes
      Halstuch, Lederschürze)?
* [ ] Proportion: `vorschau_proportion.png` — 30 px Händler neben 28-px-
      Spielfigur; passt das Größenverhältnis, oder lieber exakt 28 px?
* [ ] Richtungs-Set: Seiten-/Rückansicht wirken konsistent (gleiche
      Kleidung), aber der Bart ist seitlich als „weiße Niere" etwas
      klumpig — für eine Testscene in Ordnung oder Nachzug mit mehr Runden
      wert?
* [ ] Schattenoval: einheitlich unter allen Zellen (Fabrik) — beim
      Drüberscrollen über Terrain wirkt der Fußpunkt sauber? (erst mit
      L12-Einbau im Livebild sichtbar, Vorab-Blick aufs Blatt genügt)
* [ ] Umfang: §4 verlangt genau Stand + 4 Gehrichtungen; reicht für die
      Testscene, oder zweiter NPC (z. B. Wirt/Klient) erwünscht?

---

## 3. Vorbedingungen, die erst entschieden sein müssen

1. **Quest-Content blockiert den Start, wenn er eingeschaltet wird.** Die
   versionierten Testquests (`content/quests/tc_q_*.lua`) verweisen als
   `giver`/`turn_in`/Kill-Ziel auf den Platzhalter `TC_TEST_NPC`. Der
   Definitionsloader validiert diese Verweise gegen die tatsächlich geladenen
   NPC-/Monster-Content-IDs und bricht **alles oder nichts** ab
   (`quest.rs`: „giver verweist auf keine geladene NPC-Content-ID"), und ein
   Ladefehler lehnt den Realm-Start ab (bewusst: „kein halber Realm").
   `CONTENT_ROOT` ist standardmäßig **leer** (`config.env.example`), deshalb ist
   das heute kein Standardproblem — für Punkte **A** und **B** muss aber genau
   eines davon gelten:
   * [ ] **Entscheidung:** `TC_TEST_NPC` durch eine real existierende
         `npc_definitions.content_id` der Dev-DB ersetzen (Änderung am
         versionierten Testcontent), **oder**
   * [ ] **Entscheidung:** ein Dev-Seed setzt Giver-NPC + Zielmonster für die
         Testquests (Seed-Datei, Dev-DB nur).
2. **Mail-Inbound-Dienst** (`MAIL_INBOUND_SERVICE_ID`,
   `MAIL_INBOUND_SERVICE_SECRET`) muss laufen, sonst sind Punkte C nur teilweise
   prüfbar (Abholung ja, Rückerstattungsquelle nein — die Refund-Quelle gehört zur
   Crafting-Umsetzung, es existiert kein Crafting-System).
3. **Zwei Verbindungen** sind für D und E Pflicht (Claim-/Gruppenzuordnung ist
   mit einem Client nicht beweisbar).
4. **Offene Entscheidungen aus der Assetplanung** (`docs/Assetplanung_Testszene.md`
   §5, Fragen A–D: Starter-Pack-Geometrie, Icon-Beschaffung, Lieferreihenfolge,
   `.tmp`→`testclient/art/`-Backup) — keine Tests, aber nötig, bevor Punkt G mit
   echten statt prozeduralen Icons bewertet werden kann.

---

## 4. Nach der Abnahme

* [ ] Je Punkt hier auf „erledigt (Datum)" setzen und Abweichungen notieren.
* [ ] `docs/Projekt-Status.md`: die betroffenen Nummern (4a, 8b, 8c, 15f–15h, 19,
      24–26, 31, 33, 34, 35, 36, 37) von „Abnahme offen" auf „abgenommen" ziehen.
* [ ] `docs/Roadmap.md`: **L14** (Abnahme-Läufe) auf ✓, Suite-/Abnahmemaßstab
      aktualisieren.
* [ ] Bei Fehlern: neuer Auftrag pro Fehlergruppe, Doku zuerst — diese Datei
      führt die Liste, bis sie leer ist.
