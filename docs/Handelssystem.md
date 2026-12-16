# Andora – NPC-Händlerverkauf (Sell-/Buyback-History und Spiellayer)

## Status

**Implementiert (Händler-Spiellayer eingebaut; Content-Preise ausgenommen).**

Dieser Abschnitt definiert die Sell-/Buyback-History für an NPC-Händler
verkaufte Items sowie den serverseitigen Händler-Spiellayer
(`src/realm-rs/src/trade.rs`, Handler `handle_npc_talk`, Protokoll §13,
Umsetzung §14). Er ergänzt die bestehenden autoritativen Regeln:

* `inventory_system.md` – Inventar, Persistenz, Sicherheits-Puffer (§10/§11),
  Item-Lifecycle (§16)
* `item_properties.md` – Item-Eigenschaften, Bindung, Kategorien
* `Player_Persistenz.md` – Dirty-State, periodischer Player-Save, finaler
  Disconnect-/Shutdown-Save
* `Quest-System.md` §27.19 – Questitem-Verkäufe nach Questabbruch
* `Datenbank_Architektur.md` – Realm-Isolation, statische Händler-Grunddaten

Dieser Abschnitt ändert keine bestehenden Regeln. Er erfindet keine neuen
Gameplayregeln für Verkaufspreise, Händlerkategorien, Bindungsmechaniken,
Handelssteuern, AH oder Remote-Händler.

---

## 1. Grundregel

Andora erhält eine Sell-/Buyback-History für an NPC-Händler verkaufte Items.

Die History ist:

* **spielergebunden** – sie gehört zum Charakter (Session-Zustand), nicht zu
  einem bestimmten NPC-Händler
* **nicht händlergebunden** – ein bei NPC A verkauftes Item ist bei jedem
  anderen geeigneten NPC-Händler rückkaufbar
* **ausschließlich Runtime-State** der laufenden Player-Session
* **maximal 20 Verkaufseinträge** groß

Beispiel:

```text
Spieler verkauft ein Schwert bei NPC Borin.
→ Eintrag in die persönliche Buyback-History.

Spieler öffnet NPC Hilda (anderer Händler, andere Region).
→ Das Schwert ist dort weiterhin rückkaufbar.

Händlerwechsel setzt die History NICHT zurück.
```

Die History ist ein Konzept des laufenden Sessions, nicht der Welt:
Ein Chefhändler in Stadt A und ein Klein-Händler in Dorf B teilen
dieselbe persönliche Buyback-History desselben Spielers.

---

## 2. Lebensdauer

Die Sell-/Buyback-History bleibt während der laufenden Session erhalten.

Sie wird **nicht** gelöscht durch:

* Schließen des Händlerfensters
* Wechsel zu einem anderen Händler
* normalen Gebietswechsel
* Tod des Spielers

**Beim Ende der Player-Session / Logout wird die gesamte History verworfen.**

Sie wird **nicht** persistent gespeichert. Insbesondere **nicht** durch:

* periodischen Player-Save (Dirty-State)
* Disconnect-Save
* Graceful-Shutdown-Save

Nach einer neuen Session beginnt die Buyback-History leer.

(Analog zur Behandlung des Sicherheits-Puffers: `inventory_system.md` §11 –
temporärer Runtime-State, kein persistenter Speicher.)

---

## 3. Maximale Größe / FIFO

Die History enthält maximal die letzten **20 Verkäufe**.

Beim 21. Verkauf wird der **älteste** Eintrag verdrängt.

**FIFO-Prinzip:** Ältester Verkauf zuerst heraus. Keine andere Sortier- oder
Prioritätslogik.

Inhalt eines Verkaufseintrags:

* Referenz auf die verkaufte Item-/Stack-Identität (`item_id` der Definition
  plus individuelle `item_uuid` der Instanz)
* tatsächlich verkaufte Menge (`count`)
* vom Spieler erhaltenen Verkaufswert (in Gold)

Die genaue Rust-Datenstruktur wird nicht in diesem Dokumentationsauftrag
festgelegt.

---

## 4. Item-Lifecycle

Ein an einen NPC-Händler verkauftes Item gilt **nicht** sofort als endgültig
vernichtet, solange es noch Bestandteil der Buyback-History ist.

Lebenszyklus des verkauften Items:

```text
Inventar
   ↓
Verkauf (Item verlässt das Inventar)
   ↓
Buyback-History (temporärer Runtime-State)
   ↓
   ├── Rückkauf → Item kehrt ins Inventar zurück
   │
   └── Endgültige Entfernung aus der History
       → Item gilt als endgültig vernichtet
```

Endgültige Entfernung aus der History erfolgt insbesondere:

* **Verdrängung:** Der Eintrag wird durch einen neueren Verkauf aus den
  20 Plätzen verdrängt (FIFO).
* **Session-Ende:** Logout, Disconnect oder Graceful Shutdown verwirft die
  gesamte History.

Erst dann gilt das darin befindliche Item gemäß der bestehenden
Item-Instanz-Lifecycle-Regel (`inventory_system.md` §16, Umsetzung §18) als
endgültig vernichtet: Die persistente `item_instances`-Zeile wird
kontrolliert entfernt — revisionsgebunden im Drain, in derselben Transaktion
wie Inventar, Idia und `persist_revision`, und nur wenn die UUID weder im
Snapshot-Inventar steht noch in der DB referenziert ist. Die Abkopplung
erfolgt über die Inventar-Anschlussstellen (`try_take_instance`,
`retired_uuid` aus `try_insert_instance`); die Sell-/Buyback-History selbst
bleibt dabei reiner Runtime-State (Abschnitt 10) und ist kein
Finalisierungsnachweis. Details regelt `inventory_system.md` §18; der
Händler-Spiellayer (Abschnitt 14) verdrahtet Verkauf, Buyback und
Lifecycle-Abkopplung.

---

## 5. Rückkauf

Ein Item kann aus der persönlichen Buyback-History bei einem **geeigneten**
normalen NPC-Händler zurückgekauft werden.

„Geeignet" bedeutet: Der NPC-Händler besitzt eine Händlerfunktion, die
Rückkäufe erlaubt (genaue Kategorisierung bleibt dem Implementierungsauftrag
vorbehalten; in diesem Dokumentationsauftrag wird keine Händlerkategorie
definiert).

**Rückkaufpreis:**

Der Rückkaufpreis entspricht dem Verkaufspreis, den der Spieler beim
ursprünglichen Verkauf erhalten hat.

Es wird **keine zusätzliche Rückkaufgebühr** festgelegt.

Keine konkreten Verkaufspreise, Rabatte, Ruf- oder Fraktionspreise werden in
diesem Dokumentationsauftrag erfasst (diese bleiben Autorität der späteren
Content-/Implementierungsebene).

Der Eintrag in der Buyback-History muss den für den Rückkauf benötigten
ursprünglichen Verkaufswert erhalten können (Feld wie `sell_gold_value`
im Eintrag).

---

## 6. Stacks

Bei verkauften Stack-Items muss die **tatsächlich verkaufte Menge** Teil
des Buyback-Eintrags sein.

Der Buyback-Eintrag muss die vollständige Identität und Menge des verkauften
Stacks erhalten können:

* Item-Definition (`item_id` der Definition)
* individuelle Instanz (`item_uuid`)
* tatsächlich verkaufte Stückzahl (`count`)
* erhaltenen Verkaufswert in Gold

Wird ein Stack teilweise verkauft (der Spieler behält einen Teil), enthält
der Buyback-Eintrag nur den verkauften Teil – nicht den Rest, der im
Inventar verblieben ist.

---

## 7. Verhalten bei vollem Inventar

Beim **Rückkauf** eines Items aus der Buyback-History gilt dasselbe Prinzip
wie beim normalen Loot: Ist nicht genügend Inventarkapazität vorhanden:

* Schlägt der Rückkauf **vollständig** fehl.
* Es wird **kein Gold** abgezogen.
* Das Item bleibt **unverändert** in der Buyback-History.
* Es gibt **keinen Teilrückkauf** aufgrund fehlenden Platzes.
* Der **Sicherheits-Puffer** (`inventory_system.md` §10/§11) wird **nicht**
  verwendet – Puffer und Buyback-History sind völlig unabhängige Systeme.

Der Spieler muss zuerst Inventarplatz schaffen und den Rückkauf erneut
versuchen.

---

## 8. Atomarität

Ein erfolgreicher Rückkauf darf **keinen** inkonsistenten Zustand hinterlassen:

| Fehlerfall | Erlaubt? |
|---|---|
| Item im Inventar, kein Gold abgezogen | **Nein** |
| Gold abgezogen, Item nicht im Inventar | **Nein** |
| Item dupliziert (Buyback-Eintrag bleibt zusätzlich) | **Nein** |
| Buyback-Eintrag ohne erfolgreichen Rückkauf entfernt | **Nein** |
| Gold ohne Item in der Buyback-History | **Nein** |

Der Rückkauf muss als **atomarer Vorgang** (RAM-Änderung + DB-Transaktion)
statisch garantiert werden.

Die konkrete technische Transaktions-/RAM-Implementierung (Transaktionsgrenze
im DB-Bereich, Analogie zum atomaren Questabschluss in `Quest-System.md`
§27.26) bleibt einem späteren Coding-Auftrag vorbehalten.

---

## 9. Abgrenzung zum Inventory-Buffer

Inventory-Buffer und Buyback-History sind **zwei unterschiedliche**
temporäre Player-Systeme:

| Eigenschaft | Inventory-Buffer | Buyback-History |
|---|---|---|
| Zweck | Technischer Sicherheitsbereich (§10/§11 `inventory_system.md`) | Gameplay-/Komfortfunktion für versehentlich verkaufte Items |
| Inhalt | Defekte Equipment-Items bei vollem Inventar | Verkaufte Items, die vom Spieler zurückgekauft werden können |
| Persistenz | Keine (wird nicht gespeichert) | Keine (wird nicht gespeichert) |
| Session-Ende | Verworfen | Verworfen |
| Aktive Nutzung | Kein aktiver Spielerzugriff (nur automatisches Ablegen/Entfernen) | Aktiver Rückkauf über Händlerfenster |

Die Buyback-History darf den Inventory-Buffer **nicht** verwenden.
Die beiden Systeme bleiben in Implementation und Semantik vollständig
getrennt.

---

## 10. Player-Persistenz

Die Sell-/Buyback-History ist **ausdrücklich keine** persistente
Player-Komponente:

* Sie wird **nicht** Teil des Dirty-State / 15-Minuten-Player-Saves
  (`Player_Persistenz.md`).
* Sie wird **nicht** beim Graceful Shutdown persistiert.
* Sie wird **nicht** beim Disconnect-Save persistiert.

Persistente Änderungen, die durch den eigentlichen Verkauf oder den
Rückkauf entstehen (Inventaränderung, Goldänderung, Item-Instanz-Lifecycle),
müssen später technisch korrekt behandelt werden – die Sell-/Buyback-History
selbst gehört aber nicht zur persistenzpflichtigen Datenmenge.

---

## 11. Nicht festgelegt (in diesem Dokumentationsauftrag)

In diesem Abschnitt werden **keine** neuen Regeln festgelegt für:

* konkrete Händlerpreise / Verkaufsformeln
* Händlerkategorien (sofern noch nicht separat dokumentiert)
* Ruf- / Fraktionsrabatte
* Verkaufsverbote (Soulbound, Questitems – siehe `Quest-System.md` §27.19)
* Remote-Händler
* Auktionshaus (`Auktionshaus und Marktplatz`)
* Handelssteuern
* Client-UI oder Protokoll-Messages
* maximale Buyback-Preise oder Mengen

Bestehende Regeln hierzu bleiben unverändert autoritativ.

---

## 12. Bezug zu bestehender Dokumentation

| Dokument | Bezug |
|---|---|
| `inventory_system.md` §11 | Sicherheits-Puffer als analoger temporärer Runtime-State (nicht persistiert) |
| `inventory_system.md` §16 | Item-Instanz-Lifecycle: Endgültig vernichtete Iteminstanzen → kontrollierte Persistenzentfernung |
| `item_properties.md` | Verkäufe als Verwendungsart von Gegenständen; Bindungsregeln für Verkäufe |
| `Quest-System.md` §27.19 | Questitems nach Abbruch: an geeignete NPC-Händler verkäuflich, ohne konkrete Preisvorgaben |
| `Player_Persistenz.md` | Sell-/Buyback-History ausdrücklich nicht Teil der Dirty-/Persistenzkomponenten |
| `Datenbank_Architektur.md` | Händler-Grunddaten als statische Realm-Definitionen (Realm-DB); Verkäufe als realmgebundene Operation |

---

## 13. Händlerprotokoll (NPC_TALK/NPC_TEXT, eingebaut)

`NPC_TALK` (C2S 6) trägt `{npc_id, action, item_id?, item_uuid?, history_id?, count?}` mit `action` = `open`/`buy`/`sell`/`buyback`. IDs unverändert (`protocol.rs`, `shared/protocol.gd` numerisch identisch).

Zusätzlich verwendet die Quest-Erweiterung dieselben Nachrichten-IDs mit
`action = quest_offers/quest_accept` und optionalem `quest_id` (Vertrag:
`Quest-System.md` §27.27). Diese Aktionen werden vor dem Händlerzweig
getrennt behandelt; Händlerpreise, Kauf/Verkauf/Buyback, Nutzdaten und
Antworten dieses Abschnitts bleiben unverändert. NPC-Questgeber werden über
stabile Content-ID zugeordnet; die Händlerrolle bleibt wie bisher spawnbezogen.

* `open` `{npc_id}`: Antwort mit Sortiment (`offers`: je `{item_id, name, buy_price, sell_price}`, `null` = nicht angeboten/nicht angenommen) und aktueller History.
* `buy` `{npc_id, item_id, count}`: Kauf aus unbegrenztem Angebot zu `buy_price × count` (geprüfte Arithmetik).
* `sell` `{npc_id, item_uuid, count}`: Verkauf einer konkreten Inventar-Instanz (Voll- oder Teilmenge) zu `sell_price × count`.
* `buyback` `{npc_id, history_id}`: Rückkauf des vollständigen History-Eintrags zum erhaltenen Gesamtbetrag. `history_id` ist die verkaufte Instanz-UUID (je Session eindeutig); kein Teilrückkauf, keine Mengenangabe.

Erfolg antwortet `NPC_TEXT` mit `{ok: true, action, npc_id, merchant_name, idia, history[]}` plus je Aktion `offers`/`item_id`/`item_uuid`/`count`/`total_price`. Ablehnung antwortet `{ok: false, action?, reason}` mit stabilem `reason` (`unknown_action`, `unknown_npc`, `not_a_merchant`, `merchant_unavailable`, `out_of_range`, `offer_unavailable`, `no_sell_price`, `invalid_quantity`, `not_in_inventory`, `not_enough_items`, `bound_item`, `quest_item_protected`, `quest_data_unavailable`, `price_overflow`, `insufficient_idia`, `inventory_full`, `history_expired`). `quest_data_unavailable` bedeutet: Eine ACTIVE Quest ist ohne registrierte Definition nicht auf Itemschutz prüfbar — der Verkauf wird kontrolliert abgelehnt (fail-closed), statt Schutzlosigkeit anzunehmen. Clientpreise und behauptete Endwerte sind nicht maßgeblich; `seq` ist Korrelation und wird zurückgespiegelt (wiederholte gültige Absichten sind weitere Operationen). Mutierende Aktionen (`buy`/`sell`/`buyback`) pushen danach den Eigentümer-Stand per S2C 23 `INVENTORY` (`seq` 0, nur an den Eigentümer); `open` pusht nicht.

## 14. Händler-Spiellayer (Umsetzung, eingebaut)

Kern ist `trade::attempt_trade` (reine World-Mutation, unter der ausführenden World-Sperre; Ownership löst der Handler davor auf):

* Je Aktion: NPC-Existenz, Händlerrolle (Katalog je Spawn, Migration 022), lebendiger Zustand, Reichweite zur bestehenden Interaktionsreichweite (`LOOT_PICKUP_RADIUS`, dokumentierte Wiederverwendung: Interaktionsradius für Weltobjekte).
* Kauf: Angebot + `buy_price` vorhanden, Menge > 0, geprüfter Gesamtpreis, ausreichendes Idia, volle Kapazität (`fits`).
* Verkauf: UUID eindeutig im Basis-/Tascheninventar (Equipment/Puffer/leer/mehrdeutig → `not_in_inventory`), ausreichende Menge, NPC-Verkäuflichkeit (Instanzenstatus UND Definitionsregel `tradeable`, nicht ungeprüft mit Spielerhandel-`can_trade` gleichgesetzt), Questschutz mit fail-closed-Dreiwegeunterscheidung: keine ACTIVE Quest → normale Prüfung; alle ACTIVEen Quests auflösbar → Sammel-/Bringziele geschützt (`Quest-System.md` §27.19; nach Abbruch/Abschluss frei, §27.20); mindestens eine ACTIVE Quest ohne Definition → kontrollierte Ablehnung `quest_data_unavailable` (fehlende Definition ist nicht „kein geschütztes Item"). Loader-Voraussetzung: Questzuordnungen werden beim Einstieg zuverlässig geladen (einsteigungsverweigernd bei Fehler); ein produktiver Questdefinitions-Loader existiert nicht — das wird hier nicht behauptet. Hinterlegter `sell_price`, geprüfter Gesamtpreis und Idia-Raum.
* Buyback: Eintrag per `history_id` vorhanden (verbraucht → `history_expired`), Definition bekannt, ausreichendes Idia, volle Kapazität — händlerübergreifend ohne Angebotszwang.
* Mutation gemeinsam oder gar nicht: Entnahme per `try_take_instance` (Teilentnahme erhält Eigenschaften, neue UUID), Idia-Buchung mit geprüfter Arithmetik, History-Eintrag mit vollständigem Exemplar (FIFO 20), Lifecycle-Verrechnung (`reconcile_after_take`/`reconcile_after_insert`, `retired_uuid`), `Inventory`+`Idia` dirty. Ablehnung verändert nichts (kein Dirty, keine History-/Lifecycle-Mutation). Keine separate unrevisionierte DB-Löschung: Instanzzeilen fallen ausschließlich über den revisionsgebundenen Drain (`inventory_system.md` §18).

Nicht Teil dieses Auftrags: Händler-Content-Erstellung (Preise/Sortimente pflegt der Content-Betrieb je RealmDB, keine Seed-Preise in Migration 022), Godot-Client-UI. Spielerhandel (Player-to-Player) folgt in §15.

## 15. Spielerhandel: Dialog und Angebote (eingebaut)

Serverseitiger Spielerhandel (`src/realm-rs/src/player_trade.rs`) auf dem bestehenden recovery-sicheren Zwei-Charakter-Persistenzbaustein (`persist::commit_trade`, `docs/Player_Persistenz.md` „Trade-Ausnahme"). Es gibt keine zweite Commit-/Recovery-Implementierung: der finale Austausch läuft ausschließlich über `TradeCommitRequest` und den bestehenden Commit-Pfad.

Spielregeln:

* Handelsreichweite 5 m (vorhandener Interaktionsradius `LOOT_PICKUP_RADIUS`, keine neue Reichweitenkonstante).
* Höchstens ein Handelsdialog je Charakter, einschließlich Einladung.
* Einladungen verfallen nach 60 Sekunden (monotone Zeit, `Instant`); der Server-Tick bereinigt auch ohne weitere Nachrichten, jede Dialogoperation prüft die Frist faul mit.
* Jede tatsächliche Angebotsänderung erhöht die eindeutige Angebotsversion und invalidiert BEIDE Bestätigungen; identische Wiederholung ist ein No-Op. Bestätigung gilt ausschließlich für die aktuelle Angebotsversion (veraltete Version → `stale_version`).
* Offene Dialoge reservieren weder Items noch Idia; beim Abschluss werden sämtliche Voraussetzungen erneut serverseitig geprüft.
* Angebote enthalten ausschließlich eigene Instanz-UUIDs mit Menge plus angebotene Idia. Doppelte UUIDs, ungültige Mengen und negative Idia werden abgelehnt (`invalid_offer`); Bindung wird anhand Definition UND Instanz geprüft (`bound_item`); Equipment, Puffer und Fremd-UUIDs liefern `item_unavailable` (Rucksäcke sind Struktur ohne veräußerbares Container-Exemplar).
* QuestItem-Kategorie ist zwischen Spielern immer gesperrt — auch nach Questabbruch (strenger als der NPC-Verkauf). Zusätzlich gilt der bestehende ACTIVE-Questschutz (`trade::active_quest_item_ids`); unauflösbare ACTIVE-Definitionen bleiben fail-closed (`quest_data_unavailable`).
* Disconnect, Takeover, Tod und Reichweitenverlust brechen den noch nicht verbindlich gestarteten Handel ab und informieren den Partner (`disconnect`/`takeover`/`death`/`out_of_range`/`partner_unavailable`/`invite_expired`). Einladungsfrist ohne Nachrichten bereinigt der Tick.
* Sobald der Commit-Pfad vorbereiteten Inhalt verbindlich festhält, verwirft Dialog-Cancel nichts (`cancel_deferred`, `commit_in_progress`); Pending, Wiederaufnahme und Recovery folgen ausschließlich dessen bestehendem Vertrag (Erfolg erst nach bestätigter Spool-Dauerhaftigkeit und gemeinsamer RAM-Übernahme; unklare Veröffentlichung → `pending`/`trade_pending`, keine falsche Erfolgs- oder Rücknahmemeldung). Abgelehnter Abschluss verändert weder Inventar, Idia, Lifecycle noch Dirty-State.
* Wiederholte Nachrichten (einschließlich gleicher `seq`) erzeugen keinen zweiten Commit: deterministische Commit-Kennung (`ptd<dialog>v<version>`) plus Receipt-Dedup des bestehenden Pfads; späte Duplikate nach Abschluss antworten stabil `no_dialog`.
* Keine Gebühren, kein NPC-Buyback, kein Echtgeld, keine neue Parental-Regel, keine Auktionshaus-Anbindung. Keine Persistenz offener Dialoge (reiner Runtime-State).

Protokoll (`protocol.rs` + `shared/protocol.gd`, numerisch identisch): C2S 21 `PLAYER_TRADE` mit `{action, dialog_id?, target_id?, items?, idia?, version?}` (`action` = `request`/`accept`/`decline`/`offer`/`confirm`/`cancel`; `items` = Liste aus `{item_uuid, count}`); S2C 22 `PLAYER_TRADE` mit `{ok, action?, event?, reason?, dialog_id?, dialog?, commit_id?, idia?}`. C2S-Whitelist ergänzt; Klassifizierung `Rare` (strengstes Limit, fail-closed Default); `seq` bleibt ausschließlich Korrelation und wird zurückgespiegelt. Stabile Gründe siehe `PlayerTradeReject::reason` (u. a. `unknown_action`, `unknown_player`, `unknown_target`, `self_trade`, `out_of_range`, `dialog_busy`, `no_dialog`, `not_participant`, `not_invited`, `not_open`, `invite_expired`, `stale_version`, `invalid_offer`, `item_unavailable`, `not_enough_items`, `bound_item`, `quest_item_protected`, `quest_data_unavailable`, `definition_unavailable`, `insufficient_idia`, `idia_overflow`, `trade_commit_pending`, `commit_in_progress`, `trade_commit_failed`, `trade_pending`, `actor_dead`, `partner_unavailable`).

Zustände (`DialogState`): `invited` → `open` → `committing` → (entfernt bei Erfolg) bzw. `pending` bei unklarer Veröffentlichung. Beide Seiten erhalten die aktuelle gemeinsame Angebotssicht (`dialog`: Stand, Version, Parteien, Angebote mit Definition/Menge/Idia, Bestätigungen); keine fremden Inventar- oder Kontodaten — Erfolgsmeldungen enthalten je Partei nur deren eigenen neuen Idia-Stand.

Abbruchnähte: `disconnect_conn`/`commit_login` (Takeover) in `world.rs`, `on_death` (`combat/ability.rs`), `handle_move` plus Server-Tick (`player_trade_tick` in `main.rs`, Einladungsfrist + Standprüfung). Bestehende Gate-Reihenfolge (Gate → World, nie World-Sperre über Datei-/DB-Awaits) ist eingehalten: Dialogoperationen sind await-frei unter einer World-Sperre, der Commit läuft über `persist::commit_validated_trade` nach Freigabe der Sperre.

Prüf-/Vorbereitungspfad (verbindlich): Nach beidseitiger Bestätigung baut `confirm_dialog` die Commit-Absicht unter der World-Sperre (Version, Bestätigungen, Eigentümer, Reichweite, Freeze-Freiheit, Eigentum/Bindung/Questschutz, Idia-Arithmetik) und friert die Version ein. Der bestehende Commit-Pfad erwirbt danach beide Charakter-Gates und prüft unter derselben World-Sperre, unter der `prepare_trade` die verbindlichen Nachzustände baut, erneut: Dialogversion und beide Bestätigungen, aktuelle Eigentümer und Teilnahme, online/lebend/Reichweite, Bindung anhand Definition UND Instanz, QuestItem-Sperre und ACTIVE-Questschutz (einschließlich `quest_data_unavailable`), Eigentum, Mengen und Idia (`player_trade::validate_binding_preparation`, synchroner Validator ohne Await). Inventarmechanik — Eigentumsplatzierung, Idia-Erhalt, vollständige Kapazität, Split/Merge — prüft `prepare_trade` atomar in derselben Sperre unmittelbar danach; zwischen Nachprüfung und Vorbereitung liegt kein Await und keine Sperrfreigabe. Ablehnung erfolgt ohne wirtschaftliche Mutation und ohne vorbereiteten Trade. Nach verbindlicher Vorbereitung bleibt die bestehende Pending-/Recovery-Pflicht unverändert maßgeblich (keine erneute Validierung von retained Inhalt).

Zustellung: Erfolgs- und Pending-Meldungen nach dem Commit-Await erreichen die aktuell zuständige Verbindung des Charakters (Takeover-sicher, analog zu Partner-Pushes); `seq` bleibt Korrelation der ursprünglichen Anfrage.

Nachweise: 18 Modul-Tests in `player_trade.rs` (Einladung/Busy/Timeout deterministisch über explizite `Instant`-Werte ohne Sleeps; Angebots-/Versions-/Bestätigungsregeln; sämtliche Angebots-/Bindungs-/Quest-/Idia-Ablehnungen; Abbruchpfade inkl. Retention; Commit-Erfolg über den echten Pfad mit modelliertem Datei-Spool im Tempdir; Kein-Teilmutations-Fälle mit Vorher-/Nachher-Snapshots; Pending-Wiederherstellung über identischen Retry; Fenster-Disconnect; verbindliche Nachprüfung mit sieben geänderten Voraussetzungen zwischen Confirm und Vorbereitung — Reichweite, Tod, fehlendes Item, Idia, Bindung, ACTIVE-Quest, unauflösbare ACTIVE-Definition, Versionsverfälschung — je ohne Mutation und ohne vorbereiteten Trade; `accept` meldet totem Auslöser `actor_dead`) plus 4 Dispatch-Tests in `net.rs` (voller Tausch mit `seq`-Korrelation und Partner-Pushes, Inventar-Folgestand S2C 23 je Partei nach bestätigtem Commit — mit Nr. 15f nachgezogen, stabile Ablehnungen, Takeover während des Commit-Awaits: Ergebnis an der aktuellen Verbindung mit `seq`-Echo, kein zweiter Commit). Modellierte Anteile: Datei-Spool im Tempdir (keine MariaDB), erfundene Fixture-Definitionen — ausdrücklich Modelle, keine echte DB-/Crash-Verifikation. Grenzen: keine Persistenz offener Dialoge (reiner Runtime-State; Neustart verwirft Dialoge, Spool-Receipts bleiben inhaltsgeprüft und kollidieren nur laut); kein Godot-UI (Teststand inzwischen §16; finaler Client bleibt L13); keine realen SQL-/Crash-Garantien. Status: `docs/Projekt-Status.md` Nr. 15e.

## 16. Spielerhandel im Teststand (Umsetzung, eingebaut)

Ergänzung zu §15 (Auftrag L8): End-to-End-Pfad des Spielerhandels im aktuellen Testscene-Client. Die Serverseite ist unverändert §15 maßgeblich — kein Server-Code, keine Protokolländerung, keine Migration; die Ausführung/der Vollzug nach beidseitiger Bestätigung war mit 15e bereits eingebaut und nachgeprüft.

Module (Testclient ist gitignored; die i18n-Schlüssel liegen im Repo): `testclient/tc_trade.gd` (Panel, im Code aufgebaut, Muster `tc_questlog.gd`), Verdrahtung in `testclient/tc_main.gd`, Auswahls-Zugriff `selected_for_trade()` in `testclient/tc_inventory.gd`, Texte `tc_tr_*` in `i18n/de.json`/`i18n/en.json`. Das Legacy-Panel `testclient/trade_ui.gd` gehört weiterhin ausschließlich zur Altszene `test_realm` und bleibt unangetastet.

Pfad (beide Seiten):

* Einstieg: Rechtsklick auf einen anderen Spieler → Kontextmenüpunkt „Handel" → C2S 21 `{action: "request", target_id}`. Eine angezeigte Entfernung ist rein informativ aus dem Weltstand; ob der Handel zustande kommt, entscheidet der Server (`out_of_range` und alle weiteren Gründe werden nur angezeigt).
* Eingehende Einladung (Event `invited`) öffnet das Panel selbst; `accept`/`decline` senden die jeweilige Absicht mit der Dialogkennung, beide Seiten erhalten `opened`.
* Angebot: nimmt die aktuelle Inventarauswahl — ausschließlich Basis/Taschen (`selected_for_trade()` liefert Equipment grundsätzlich nicht, da es nach §15 immer `item_unavailable` wäre) — mit Menge (1…99) und Idia ≥ 0. Der Client prävalidiert weder Eigentum noch Bindung noch Questschutz noch Reichweite; er sendet nur die Absicht und zeigt den Servergrund.
* Bestätigung: sendet `confirm` ausschließlich mit der zuletzt serverbestätigten Angebotsversion; ohne bekannte Version geht keine Absicht weg, lokal wird nie erhöht. Wiederholte Bestätigungen sind normale Nachrichten (`stale_version` entscheidet der Server). Abbruch sendet `cancel`.
* Panelzustände werden ausschließlich aus Server-Payloads gezeichnet: Angebotsicht `dialog` (Stand, Version, Parteien, Angebote je Partei mit Itemnamen/Menge und Idia, Bestätigungsmarken je Partei) sowie die Events `invited`, `opened`, `declined`, `cancelled`, `expired`, `aborted` (je mit Grund), `pending` (unklare Veröffentlichung — ausdrücklich kein Erfolg) und `committed` (Commit-Kennung und ausschließlich das eigene neue Idia). Der Client simuliert keinen Inventar- oder Idia-Vollzug: der neue Stand kommt beidseitig über den bestehenden S2C-23-`INVENTORY`-Push in die bestehende Inventar-Route.
* Panel schließen lässt den Dialog unangetastet (Server-seitig laufen weiter: Einladungsfrist und Standprüfung über den Tick); Verbindungs-Abbruch/Logout setzt nur die Sicht zurück.

Nachweise: Headless-Prüfstand `testclient/check_tc_trade.gd` (Godot 3.6.3, projektlokal, ohne Live-Server): **33/33 Prüfungen bestanden** — geprüft: Payload je Absicht (`request`-Ziel, `accept`/`decline`/`cancel`-Kennung, Angebots-UUID/Menge/Idia, `confirm`-Versionsbindung), Kein-Absicht-Fälle (ohne Dialog, ohne Auswahl, ohne Version), Angebotsicht-Rendering mit Bestätigungsmarken und Parteilabels, Eventbehandlung `pending` ≠ Erfolg und `committed` nur mit Servermeldung, Reset bei `no_dialog`/`not_participant` und bei Abbruch-Events, Übernahme der Auswahl aus dem Inventar-Accessor, HUD-/Schließen-Verhalten ohne Dialog-Entwertung. Der Godot-3-Aufruf braucht einen X-Handle (kein `--headless` in 3.x): kopflos über `Xvnc` + `--no-window --audio-driver Dummy`. Kein Godot-Skriptfehler im Haupt-Szenen-Smoke-Test nach der Verdrahtung. Trade-Logik selbst bleibt unverändert (§15 maßgeblich; serverseitig 18 Modul- + 4 Dispatch-Tests inkl. Inventar-Push an beide Parteien). Grenzen: Live-Zweiverbindungsabnahme auf laufendem Realm (zwei Testclient-Instanzen, echter DB-Commit) steht aus — wie bisher Sache der Abnahme-Läufe (Test-Pi); finale Client-Optik bleibt L13. Status: `docs/Projekt-Status.md` Nr. 34.
