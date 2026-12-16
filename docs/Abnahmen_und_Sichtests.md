# Andora – offene Abnahmen und Sichtests

**Zweck:** Sammelpunkt aller Punkte, die **keine automatische Prüfung ersetzen
können**, weil sie ein Bild, einen laufenden Dienst oder zwei gleichzeitige
Verbindungen brauchen. Jede Aufgabennummer hält ihre Grenze ausdrücklich fest
(„Pi-Sehtest bleibt Nutzerabnahme"); diese Datei bündelt sie, damit **ein einziger
Abnahmetag** alle offenen Punkte abarbeitet und danach die Dokus nachgezogen
werden können.

**Stand:** 16.12.2026, `main` = `2033ef4`, Realm-Suite **1210/1210** offline grün.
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
      24–26, 31, 33, 34, 35, 36) von „Abnahme offen" auf „abgenommen" ziehen.
* [ ] `docs/Roadmap.md`: **L14** (Abnahme-Läufe) auf ✓, Suite-/Abnahmemaßstab
      aktualisieren.
* [ ] Bei Fehlern: neuer Auftrag pro Fehlergruppe, Doku zuerst — diese Datei
      führt die Liste, bis sie leer ist.
