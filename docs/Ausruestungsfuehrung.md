# Andora – Ausrüstungsführung

**Status: beschlossen als Zielregel. Die Werte-Pipeline und die Slot-Ableitung
sind umgesetzt (§9, 14.12.2026); der Führungszustand selbst (Cooldown,
Wechselblock, Einstiegssperre) ist noch nicht implementiert.**

Dieses Dokument regelt, **welche ausgerüstete Ausrüstung gerade wirkt**.
Die Slot-Zuordnung (`inventory_system.md` §7) bleibt unberührt.

## 1. Grundprinzip

> **Ein Gegenstand kann ausgerüstet sein, ohne geführt zu werden.**

Geführt wird genau eine **Last**:

* eine Nahkampfwaffe in der Hauptwaffe (mit oder ohne Schild), oder
* eine Distanzwaffe im Distanzwaffenslot.

Nur die geführte Last liefert ihre Kampf- und Nutzungswerte sowie Fähigkeiten,
deren Wirkung an die **aktive Führung** gebunden ist (Angriff, waffengebundene
Fähigkeiten und Boni, Schild-Rüstungswert). Dies betrifft **alle** geführten
Gegenstände, nicht nur den Schild.

**Ausnahme:** Normale **Körperrüstung** (Kopf, Schultern, Brust, Beine …) wirkt
unabhängig davon, welche Last geführt wird.

## 2. Führungswechsel

Wechseln der geführten Last — **auch bloßes Ablegen ohne neue Last** — löst
einen **Cooldown von 2 Sekunden** aus:

* Die **verlassene** Last wird **sofort** inaktiv.
* Die **neue** Last wird erst **nach 2 Sekunden** wirksam.
* Während des Cooldowns sind Angriffe und Fähigkeiten der wechselnden Waffe
  gesperrt. **Nicht betroffen:** Aktionen ohne Bindung an die neue Last
  (Bewegung, Tranknutzung, Inventarverwaltung).
* Ein erneuter Wechsel während des laufenden Cooldowns ist **erlaubt** und
  startet die 2 Sekunden **neu** (zeitverzögert, nicht blockiert).
* Normale **Körperrüstung** bleibt während des Wechsels durchgehend wirksam.

Beispiele:

* Bogen → Schwert + Schild: Bogen sofort inaktiv; Schildbonus erst nach 2 s.
* Schwert + Schild → Bogen: Schildbonus sofort weg; Bogen nutzbar erst nach 2 s.

## 3. Invariante

Aus §2 folgt ohne gesondertes Verbot: **Bogen und aktiver Schild sind niemals
gleichzeitig wirksam.** Ein Bogenschütze kann durch Wechseln zwischen Bogen und
Schild keinen durchgehenden Rüstungswert erzwingen.

## 4. Serverautorität

Geführte Last und Cooldown sind ausschließlich serverseitiger Zustand. Der
Client sendet Wechselabsichten; er kann weder die geführte Last eigenmächtig
bestimmen noch den Cooldown verkürzen. Ein Wechsel ist ohne serverseitige
Zustimmung wirkungslos.

Die vom Client angezeigte 2-Sekunden-Animation ist reine Nachvollziehbarkeit;
der maßgebliche Timer läuft beim Server.

## 5. Persistenz und Login

Drei getrennte Ebenen:

* **Gespeicherte Ausrüstung** — welche Gegenstände getragen werden
  (bestehender Ausrüstungszustand).
* **Aktive Führung** — welche Last gerade wirken soll. Diese Zuordnung
  (Slot-Referenz) wird als Teil des Ausrüstungszustands serverseitig gespeichert;
  ohne sie wäre die Führung bei mehreren Optionen (z. B. Bogen **oder**
  Schwert+Schild) nicht eindeutig.
* **Wechselzeit** — der 2-Sekunden-Timer. Er ist **flüchtiger Runtime-Zustand**
  und wird nicht persistiert.

**Beim Login:**

* Die geführte Last wird aus dem serverseitigen Ausrüstungszustand bestimmt;
  der Client kann sie nicht setzen.
* Ist die gespeicherte Referenz ungültig (Slot leer, Gegenstand defekt oder nach
  Regeländerung unzulässig), greift ein sicherer Standard: Hauptwaffe, sonst
  keine Last. Bestehende Defekt-Entfernung beim Einstieg bleibt gelten.
* Die Wirksamkeit der geführten Last beginnt erst nach einer
  **2-Sekunden-Einstiegssperre**. Ein Spieler kann einen laufenden
  Führungswechsel **nicht** durch Logout/Login abkürzen.
* **Körperrüstung** ist während der Sperre durchgehend aktiv.

## 6. Zweck

* Flüssiger Wechsel zwischen Nah- und Fernkampf ohne Inventarzugriff.
* Verhindert das Ansammeln gleichzeitig wirkender Vorteile aus Slots, die als
  Ausrüstung koexistieren dürfen (kein Rüstungspuschen über einen nur
  angelegten Schild; kein Bogen+Schild-Dauer-Duo).

## 7. Nicht Teil dieses Dokuments

* Slot-Zulässigkeit und Kombinationsregeln (`inventory_system.md` §7).
* Reichweiten- und Angriffsdetails (`Kampfsystem.md`); das Prinzip
  „Fernkampf nur bis zu einer Distanz, darunter Nahkampfwaffe" folgt dort.
* Handgehaltene Lichtquellen (Fackel) — Expansion 1.
* Dual-Wielding-Freigabe je Klasse (Teil B, Klassensystem).
* Balancing: 2 Sekunden sind Ausgangswert; Anpassung nach Spieltests ohne
  Architekturumbau.

## 8. Kodierungshinweis (BESTAND)

> **Stand 14.12.2026:** Die Punkte „Ausrüstung wirkt heute nicht im Kampf",
> „Definitions-Werte … unausgewertet" und die fehlende Slot-Prüfung sind durch
> §9 erledigt. Offen bleiben Führungszustand, Führungs-Timer und die
> Persistenz der aktiven Last. Der Text unten bleibt als Bestand des
> Umsetzungsauftrags erhalten.

Der Bestand bietet die Führung **noch nirgends** an. Die Umsetzung berührt
deshalb mehr als einen einzigen Haken:

- **Ausrüstung wirkt heute nicht im Kampf.** Der Welt-Tick nutzt
  `cfg.weapon_damage`, `cfg.weapon_duration_ms` und `cfg.weapon_range` aus
  `CombatCfg` (`src/realm-rs/src/config.rs`, `combat/mod.rs`) – realmweite
  Platzhalterwerte, nicht die Werte der ausgerüsteten Waffe. Die Rüstung des
  Ziels kommt aus dem persistierten Feld `characters.combat_armor`
  (`src/realm-rs/src/db.rs`) bzw. `npcs.armor`, nicht aus ausgerüsteter Rüstung.
- **Definitions-Werte sind vorhanden, aber unausgewertet.** `base_damage`,
  `duration_ms`, `range`, `armor_value`, `attribute_bonuses` und `resistances`
  werden in `item.rs` validiert und über `load_item_definitions` geladen; kein
  Kampf-, Attributs- oder Regenerationspfad liest sie. `stats_active()` /
  `is_broken()` (`item.rs`) werden nur in Tests ausgewertet.
  → Die Werte-aus-der-Definition-Pipeline ist die Voraussetzung; die geführte
  Last ist der **Filter davor**, nicht ihr Ersatz. Beide gehören klar getrennt
  implementiert.
- **Kein Führungszustand.** `Player` kennt nur
  `inventory.equipped: HashMap<EquipSlot, ItemInstance>` und `combat:
  Option<CombatState>` (Ziel + letzter Angriff). Es gibt weder ein Feld für die
  geführte Last noch einen Führungs-Timer.
- **Timer-Vorbild:** `combat/cooldowns.rs` (`start`, `is_ready`,
  `to_epoch_ms`/`from_epoch_ms`, `reset_non_persistent`) sowie
  `Player.last_strike` (RAM-only, ohne Snapshot) zeigen die im Projekt übliche
  Form eines Runtime-Timers. Der Führungs-Coldown ist wie in §5 vorgesehen
  **nicht** zu persistieren: kein Snapshot-Feld, keine Migration, beim Login neu
  zu beginnen (§5 Einstiegssperre).
- **Persistenz der aktiven Führung:** `character_equipment(char_id, slot,
  item_uuid)` (Migration 016) speichert nur Slot → Instanz. Die zusätzliche
  Slot-Referenz „das ist die aktive Last" ist datenmäßig noch nicht vorhanden;
  ihre Form (Spalte, Marker-Zeile, getrennte Tabelle) entscheidet der
  Umsetzungsauftrag und bleibt additiv.
- **Protokoll:** `equip`/`unequip` über C2S 22 `INVENTORY` sind bestehende
  Absichten (`src/realm-rs/src/inventory_actions.rs`, `shared/protocol.gd`).
  Der Führungswechsel ist eine **neue Absicht** ohne Gegenwert vom Client
  (Serverautorität, §4); Reason-Namen gehören in die bestehende stabile Liste
  von `InventoryReject::reason()` bzw. das Gegenergebnis. Ability-Pfad:
  waffengebundene Fähigkeiten müssen die Führung prüfen (§1), der bestehende
  Cooldown-Block `combat/ability.rs` prüft sie nicht.
- **Client (Teststand):** `testclient/tc_inventory.gd` zeigt 21
  Equipment-Slots, aber keine geführte Last und keine 2-Sekunden-Rückmeldung.

---

## 9. Umsetzung: Werte-Pipeline und Slot-Ableitung (14.12.2026)

Auftrag „Ausrüstungswerte im Kampf". Umgesetzt ist die **Werte-Pipeline** und
die **Slot-Ableitung aus den Achsen** (`inventory_system.md` §7.1). Der
Führungszustand (§2/§5) bleibt Auftrag A1.

### 9.1 Vorbehalt: ausgerüstet == geführt (seit A1 ersetzt, siehe §10)

~~Ohne Führungszustand gilt vorläufig: was ausgerüstet ist, wirkt.~~ Dieser
Abschnitt ist durch §10 (Auftrag A1, 15.12.2026) **ersetzt**: Die geführte
Last filtert jetzt, was wirken darf. Die Werte-Berechnung selbst ist
unverändert geblieben. Historisch (§9.1 a.F.): Hauptwaffe führte vor
Distanzwaffe, ohne Cooldown/Wechselblock/Einstiegssperre.

### 9.2 Slot-Ableitung (§7.1 aktivieren)

`inventory.rs`: `equip_slots_for(def)` leitet aus `category` +
`equip_subtype` + `handling` die erlaubten Slots ab (Regeltabelle §7.1,
einzige Quelle). `try_equip` prüft den gewünschten Slot dagegen; Abweichung
ist ein Fehler (`InventoryError::SlotMismatch` → Reason `wrong_slot`,
kanonischer Zielname aus `inventory_system.md` §7.2 — kein zweiter Name).
Double-Slots (Ohrring 1/2, Ring 1/2) akzeptieren beide Felder.
Essen/Trinken-Slots (§7.1 Nr. 20/21) bleiben offen: `try_equip` akzeptiert
weiter nur Weapon/Armor/Accessory; Auto-Consumables sind §8 dort und nicht
Teil dieses Auftrags.

### 9.3 Werte-Pipeline (`combat/equip.rs`)

Vor jedem Treffer berechnet der Server `EquipCombatStats` aus Inventar und
`world.item_definitions` — rein abgeleitet, nichts persistiert, Iteration in
Slot-Reihenfolge (deterministisch). Defekte Gegenstände scheiden aus.

| Wert | Quelle | Fallback |
|------|--------|----------|
| Grundschaden | Haupt-/Distanzwaffe: `effective_damage` (`base_damage` + Modifikator) | `cfg.weapon_damage` (unbewaffnet) |
| Angriffs-Intervall | Waffe: `duration_ms` (ms, direkt vergleichbar) | `cfg.weapon_duration_ms` |
| Reichweite | Waffe: `range` (Kacheln, `item_properties.md`) | `cfg.weapon_range` |
| Rüstung | `characters.combat_armor` + Σ `effective_armor` der aktiven Ausrüstung | wie bisher |
| Attribute | Basis + Σ `effective_attribute_bonus` (def + Modifikator), geklemmt auf ≥ 0 | wie bisher |
| Kappen | Klassen-Cap unverändert | — |

Die Berechnung fließt in beide Richtungen: Angriff (Schaden/Intervall/
Reichweite aus der Waffe, Kraft/Glücks-Boni aus den effektiven Attributen)
und Verteidigung (effektive Rüstung inkl. Ausrüstung, Ausdauer/Intelligenz
der Reduktionsschichten aus den effektiven Attributen; magischer
Direktschaden in `ability.rs` ebenso). **Monster/Ziele ohne Inventar bleiben
unverändert** (`npcs.armor`, keine Attributs-/Skill-Schicht — wie bisher).

### 9.4 ausdrücklich nicht umgesetzt

- ~~**SkillDefense bleibt 0.** Die Fertigkeitenspalten (Schild-/magische
  Skills) liefert die Kampfskill-Progression (§4, `Kampfsystem.md`); für
  Ausrüstung existiert **kein spezifiziertes Feld** — weder
  `weapon_skill_defense` noch Set-Boni sind in `item_properties.md` oder
  `inventory_system.md` definiert. Nach dem Grundsatz „kein erfundener
  Datenpfad" (Eintrag 23) wird nichts ergänzt, was keine Regel hat.~~
  **Feld und Lieferpfad sind seit 16.12.2026 festgelegt**
  (`Kampfsystem.md` §23.2/§23.3, `item_properties.md`): Item-Feld
  `skill_defense` und Set-Boni über `item_sets`/`item_set_bonuses`
  (unbesaitet); Umsetzung in §9.5.
- ~~**`resistances` ohne Verbraucher.** Es gibt keine Elementschadensarten;
  die Widerstands-Boni bleiben bis dahin ungelesen (Stand wie zuvor).~~
  **Verbraucher festgelegt 16.12.2026** (`Kampfsystem.md` §23.1):
  Elementschaden ist magischer Direktschaden mit Element-Tag
  (`ability_definitions.damage_element`); Widerstände aus der Ausrüstung
  wirken als dritte Reduktionsschicht. Umsetzung in §9.5.
- **Regeneration und andere Attributspfade außerhalb des Kampfes** bleiben
  unberücksichtigt: nur die Kampfpfade lesen die effektiven Werte.
- ~~**Führung (A1):** Zustand, 2-Sekunden-Cooldown, Wechselblock,
  Einstiegssperre, Persistenz der aktiven Last und Server-Wechselabsicht.~~
  **Umgesetzt — siehe §10.**
- **Content-Seed der Achsen** für Dev-Items (`tc_schwert` …): liegt in der
  Entwicklungs-DB, wird als separater Schritt nachgezogen (§7.1-Pflicht
  nach Eintrag 21: ohne Achsen überspringt der Loader diese Definitionen).

### 9.5 Umsetzung L5: Werte-Zulauf für Elemente, SkillDefense und Sets (16.12.2026)

Regelstellen sind `Kampfsystem.md` §23.1–§23.3 und
`item_properties.md`. Die Ausrüstungsseite liefert — unverändert rein
abgeleitet, nichts persistiert, nichts gesendet:

- **`EquipCombatStats` wächst um drei Felder** (Ort bleibt `combat/equip.rs`):
  `resistances` (normalisierte Schlüssel → Summe der effektiven Werte aus
  Definition + Instanz-Modifier, Punktnummer 3/4 in §23.1),
  `skill_defense` (Summen `shield`/`magic` über alle wirkenden Gegenstände
  mit Feld, §23.2) und die Set-Auswertung als Teil derselben Schleife.
- **Set-Zählung und -Aktivierung** nutzen genau die Gegenstände, die im
  selben Resolutionsschritt Werte liefern (inklusive A1-Lastfilter): „was
  Werte liefert, zählt als Set-Teil" (§23.3 Punkt 13). Kumulative Stufen,
  gültige Payload-Familien sind `armor`, `attributes`, `resistances`,
  `skill_defense` — unbekannte Schlüssel verwerfen die Stufe nicht das Set.
- **Rundung** bleibt, wie sie ist: Attributsummen runden am Ende
  (Bestandsregel), Widerstands- und SkillDefense-Summen werden
  ungerundet durchgereicht und erst in den Formeln verrechnet.
- **Verbraucher:** `combat/mod.rs` (physischer Pfad: `shield`-Anteil statt
  Default) und `combat/ability.rs` (magischer Direktschaden: `magic`-Anteil
  plus neue Element-Schicht nach der §7-Reduktion). NPC-Ziele bleiben von
  beiden Schichten ausgenommen (Bestandsausnahme).
- **Loader:** `item_definitions` erhält die Spalten `skill_defense_shield`,
  `skill_defense_magic` und `set_key`, `ability_definitions` die Spalte
  `damage_element` (Migration `036_combat_gaps.sql`). Die
  Set-Definitionen (`item_sets`, `item_set_bonuses`) lädt der Start wie die
  übrigen Content-Tabellen; ungültige Stufen scheiden mit Warnung aus.

---

## 10. Umsetzung A1: geführte Last, Wechsel-Cooldown, Einstiegssperre (15.12.2026)

Auftrag A1 (§2/§5) ist umgesetzt. Die Werte-Berechnung aus §9.3 bleibt
unverändert; **neu gefiltert wird, was als geführt gilt**.

### 10.1 Datenmodell

- **`HandledLoad`** (kanonische Werte klein): `main` = Hauptwaffenlast
  (Hauptwaffe + Schild/Nebenhand als Paar), `ranged` = Distanzlast,
  `empty` = ausdrücklich abgelegt (Wechsel ohne neue Last nach §2).
- **Gespeicherte Referenz** liegt am Ausrüstungszustand, wörtlich gemäß §5:
  `InventoryState.handled_load: Option<HandledLoad>` (`None` = nie gesetzt).
  Persistenz: Spalte `characters.handled_load VARCHAR(16) NULL`
  (Migration `033_handled_load.sql`); sie fließt im vollständigen
  Persistenz-Snapshot mit (`InventoryState` serialisiert das Feld additiv,
  `#[serde(default)]` — Alt-Snapshots bleiben lesbar und lassen die Spalte
  unberührt, Analogie `P-18`-Cooldowns).
- **Wechselzeit** ist flüchtig: `InventoryState.handled_ready_at:
  Option<SystemTime>` mit `#[serde(skip)]` — nie Datei, nie DB (§5).

### 10.2 Welche Last wirkt (ein Resolutionsschritt, Ort `combat/equip.rs`)

Mit `now = SystemTime::now()` und **nutzbarer** Slotbedingung (Slot belegt,
Definition geladen, Kategorie Waffe, `stats_active()` — defekte Gegenstände
scheiden aus wie bisher):

1. `handled_ready_at` liegt in der Zukunft ⇒ **keine Last wirkt** (Cooldown
   oder Einstiegssperre). Körperrüstung und alle übrigen Slots wirken
   durchgehend (§2/§5).
2. Gespeicherte Referenz `main`/`ranged` und Slot nutzbar ⇒ sie wirkt.
3. Referenz ungültig oder nie gesetzt ⇒ sicherer Standard **Hauptwaffe,
   sonst keine Last** (§5 wortgetreu; eine Distanzwaffe wird nicht
   automatisch geführt).
4. Referenz `empty` ⇒ keine Last, bis der Spieler ausdrücklich wechselt.

**Filterwirkung auf §9.3:** Waffen-Schaden/-Intervall/-Reichweite liefert
nur die aktive Last. Bei `ranged` scheiden Hauptwaffe **und Nebenhand**
(Rüstungs- und Attributwerte des Schildes inklusive) vollständig aus —
damit gilt die Invariante §3 (kein Bogen+Schild-Dauer-Duo, kein
Rüstungspuschen). Bei `main` scheidet die Distanzwaffe aus. Ohne aktive
Last fallen Schaden/Intervall/Reichweite auf den cfg-Unbewaffnet-Fallback.
Körperrüstung, Schmuck und alle Nicht-Waffen-Slots sind von der Führung
unberührt; Attributboni führen nur mit ihrer eigenen Last.

### 10.3 Wechselabsicht und Frames

- **C2S 24 `LOAD`** — `{load: "main"|"ranged"|"empty"}`. Reine Absicht;
  der Client kann nie Werte setzen, nur diese drei Kanonisierungen.
- **S2C 28 `LOAD_RESULT`** — `{ok, load?, reason?, ready_in_ms?}`; `seq`
  ist Korrelation wie bei INVENTORY_RESULT. Stabile reasons:
  `invalid_load` (unbekannter Wert), `load_unavailable` (Zielslot führt
  keine nutzbare Waffe), `already_handled` (Ziel == gespeicherte
  Referenz, kein Wechsel, kein Cooldown).
- Erfolg: gespeicherte Referenz = Ziel, verlassene Last **sofort** inaktiv,
  `handled_ready_at = now + 2 s`, Dirty-Markierung der Komponente
  `Inventory` (Ausrüstungszustand, §5) über den bestehenden Spool-Pfad —
  kein direkter DB-Schreibpfad. Ein erneuter Wechsel während des
  Cooldowns startet die 2 Sekunden neu (§2, zeitverzögert statt blockiert).
- **Login:** nach dem Inventar-Laden wird `handled_ready_at = now + 2 s`
  gesetzt (Einstiegssperre; Logout/Login kürzt einen laufenden Wechsel
  nicht). Die Wirksamkeit beginnt danach gemäß §10.2.
- Angriffe während des Cooldowns laufen unbewaffnet (Fallback) — gesperrt
  ist das Führen der neuen Last, nicht das Sich-Bewegen/Trinken/Verwalten
  (§2). Fähigkeiten haben derzeit keine Waffenbindung (`Ability-System.md`,
  Combat V3): Der Fähigkeits-Sperrteil von §2 ist damit gegenstandslos,
  bis waffengebundene Fähigkeiten spezifiziert sind.

### 10.4 ausdrücklich nicht umgesetzt

- Keine Anzeigefelder der Führung im S2C 23 INVENTORY (Client-Darstellung
  folgt mit dem echten Client, `Roadmap.md` Phase 4).
- Kein automatischer Lastwechsel beim An-/Ablegen von Ausrüstung: Eine
  An- oder Ablege-Aktion ist keine Wechselabsicht; §10.2 regelt, was wirkt.

### 10.5 Abgrenzungen bei der Fertigstellung (15.12.2026)

- **Wechsel im Tod ist erlaubt.** Die Führungsabsicht ist eine
  Verwaltungsaktion wie eine Inventarbewegung; die Bewegungs- und
  Angriffssperre im Tod (`Kampfsystem.md` §13) bleibt davon unberührt
  bestehen. Die neue Last wirkt ohnehin erst nach ihrem Stichtag.
- **Kein eigener Rate-Limit-Pfad:** C2S 24 fällt wie REVIVE und INVENTORY
  in die strengste MsgClass `Rare` (fail-closed, `security.rs`).
- **Ablage auf dem Selben ist kein Wechsel:** Ziel == gespeicherte
  Referenz antwortet `already_handled` und startet keinen Cooldown —
  damit kann der Client den Timer nicht durch Doppelklick verlängern.
- **Testnachweis:** Suite **1139/1139** offline (Vorlauf 1126; 13 neue
  Prüfungen: 5 in `combat/equip.rs` zur Wirksamkeitsermittlung, 8 in
  `handlers.rs` zur Wechselabsicht inkl. Invariante §3 und
  Cooldown-Neustart beim erneuten Wechsel).


*Verwandte Dokumente: `inventory_system.md` (§7 Slot-Zulässigkeit und
Kombinationsregeln, §9 Equipment-Boni nur aus aktiven Items, §12 Haltbarkeit),
`item_properties.md` (Ausrüstungs-Achsen, Waffen- und Rüstungswerte),
`Kampfsystem.md` (Grundangriff, Rüstungsreduktion), `Ability-System.md`
(waffengebundene Fähigkeiten), `Serverautoritaet_und_Anti-Manipulation_V1.md`
(Aktion statt Endwert).*
