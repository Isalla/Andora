# Andora – NPC-Steh- und Bewegungsverhalten (V1)

**Status:** Eingebaut und geprüft — offline (Suite 1093/1093) **und** live auf der
Dev-Realm-State-DB (Gleichlauf-Auftrag: Doku zuerst, Code direkt danach).
Migration 031 ist dort angewendet; ein Produktionslauf läuft über den
Realm-eigenen Migrationsmechanismus.
**Stand:** 21.11.2026
**Zielsystem:** Rust-Realm (Autorität), Godot-3.6-Client (Darstellung), Content über
Spawn-Daten der Realm-DB
**Sprache der Projektdokumentation:** Deutsch

**Grundlagen:**
[Kampfsystem.md](Kampfsystem.md) (§§18–21 Gegnergrundregeln, Home-Zone/Evade,
Respawn/Aggroformen), [Boss-System.md](Boss-System.md) (§§2–3),
[Weltzeit_und_Wettersystem.md](Weltzeit_und_Wettersystem.md) (§15 Kreaturen-/
Sichtregeln), [Ki-NPC.md](Ki-NPC.md) (§8 Reisen — nur Richtung, kein Auftrag),
[exp1_Unterwelt.md](exp1_Unterwelt.md) (§§51–55 Patrouillen als Encounter-Design),
[Projekt-Status.md](Projekt-Status.md) (Eintrag 24: NPC-STATE je Tick)

---

## 1. Zweck und Abgrenzung

NPCs und Monster können **Stehverhalten** ausführen: Pausen (Idle), umherwandern
(Wander) und feste Routen ablaufen (Patrol). Das Verhalten ist
**serverautoritativ** im bestehenden `npc_tick` und macht friedliche Stadt-NPCs und
Monster lebendig, ohne eine zweite Bewegungs- oder Kampfschicht einzuführen.

Ausdrücklich **nicht** Bestandteil von V1 (siehe §10): Pfadfindung um Hindernisse,
Tages-/Nachtzeitpläne, Flucht/Panik, Annäherung an Spieler, NPC-zu-NPC-Abstand,
Wetter-/Zeitplan-Kopplung, Sprachäußerungen.

## 2. Einordnung in die bestehenden Regeln (Vorrang)

Das Verhalten ist der **niedrigprioritärste** Bewegungstreiber. Reihenfolge im Tick
(§§18–21 unverändert):

1. **Kampf hat Vorrang:** hat der NPC ein Ziel (`target_id` gesetzt), pausiert das
   Verhalten vollständig; Verfolgung/Angriff/Aggro laufen ausschließlich über die
   bestehenden Regeln.
2. **Evade/Return** (§20): unverändert ununterbrechbar, kein Verhalten während der
   Rückkehr.
3. **Tot/Respawn** (§21): unverändert; die Verhaltens-*Konfiguration* ist Content
   und bleibt, nach Respawn beginnt der NPC im Idle an der Home-Position.
4. **Verhalten** läuft nur für `status == Alive` **und** `target_id == None`.

Aggro-Erkennung (§18) geschieht **während** des Wanderns ganz normal: betritt ein
Spieler den (wetterreduzierten) Aggro-Radius eines aggressiven NPCs, endet das
Verhalten in diesem Tick und der Kampf beginnt. Ein friedlicher NPC
(`aggressive = false`) wandert, bis er angegriffen wird (`aggro_trigger`).
Kontext-Überschreibungen (§19) wirken weiterhin nur auf `attackable`/`aggressive`,
nicht auf das Verhalten.

## 3. Verhaltensmodell (Zustandsmaschine)

Je NPC gibt es zwei Laufzeit-Phasen:

* **Idle** – NPC steht still, wartet bis `next_move_at`.
* **Moving** – NPC bewegt sich geradlinig (kein Pfadfindung) mit
  Verhaltens-Geschwindigkeit zur Zielposition.

Übergänge:

* `Idle` und `now >= next_move_at` → Ziel bestimmen (Verhaltenstyp) → `Moving`.
* `Moving` und Ziel erreicht (Ankunfts-Epsilon) → `Idle`,
  `next_move_at = now + Zufallspause zwischen idle_min_ms und idle_max_ms`.

**Verhaltenstypen** (Content, je Spawn gesetzt):

| Typ | Bedeutung |
|---|---|
| `none` | kein Verhalten (Standard) — Händler, Quest-NPCs, Wachen auf festem Posten stehen still |
| `wander` | zufälliges Ziel im Wander-Kreis um die Home-Position, danach Pause |
| `patrol` | feste, zyklische Wegpunkt-Route; an jedem Wegpunkt eine Pause, dann weiter |

* **wander-Ziel:** zufälliger Winkel, Radius quadratwurzelverteilt (gleichmäßige
  Flächendichte) im Rahmen `wander_radius` um (`home_x`, `home_y`).
* **patrol-Route:** Wegpunkte aus `patrol_json` der Reihe nach, **zyklisch**
  (nach dem letzten kommt der erste); der laufende Index ist reiner
  Runtime-Zustand und wird bei Rückkehr-Ankunft und beim Respawn auf 0 gesetzt.
* `behavior = none` ist der komplette Rückfall: jedes Verhalten endet sauber in
  „steht still“, sobald es deaktiviert oder unterbrochen wird.

## 4. Content und Datenbank (Migration 031)

Verhalten ist eine **Platzierungs-Eigenschaft** und sitzt daher ausschließlich auf
`monster_spawns` (nicht auf `monster_definitions` — derselbe Bürger-Typ kann an
einem Ort stehen und an einem anderen wandern). Alle neuen Spalten sind additiv
und NULL-bar; NULL bedeutet jeweils Default:

| Spalte | Typ | Regel |
|---|---|---|
| `behavior` | VARCHAR(16) NULL | `none` \| `wander` \| `patrol`; NULL → `none`; unbekannter Wert → Warnung beim Laden + `none` |
| `wander_radius` | DOUBLE NULL | Default: `min(home_radius, 0.9 × leash_radius)`; kleiner 0 → 0 + Warnung; größer als die Obergrenze → clampiert + Warnung |
| `idle_min_ms` | INT NULL | Default: Config (`NPC_IDLE_MIN_MS`); NULL-Anteile einzeln ersetzt |
| `idle_max_ms` | INT NULL | Default: Config (`NPC_IDLE_MAX_MS`); `min > max` → **vertauscht** + Warnung |
| `patrol_json` | TEXT NULL | JSON-Feld von `[x, y]`-Paaren (absolute Weltkoordinaten in Metern), z. B. `[[3,3],[8,3],[8,8]]`; **mindestens 2 gültige Punkte** erforderlich; Punkte außerhalb von 0,9 × `leash_radius` um Home werden mit Warnung verworfen; weniger als 2 Punkte bleiben → Warnung + `behavior = none` |

`monster_instances` (persistenter Runtime-Zustand) erhält **keine** neuen Spalten
(§8). Die Loader-Validierung erfolgt beim Realm-Start wie bei den übrigen
Content-Loader-Regeln: warnen, clamps/Verwerfungen anwenden, nie stillschweigend
Gameplay verändern; ein fehlerhaftes Verhalten macht den NPC nie unbenutzbar.

## 5. Blickrichtung (face) und Darstellung

* Während `Moving` zeigt `face` des NPCs in die Bewegungsrichtung
  (`atan2(dy, dx)`); im Idle und bei keiner Bewegung bleibt der letzte Wert stehen.
* Der NPC-Zweig von **SPAWN und STATE** trägt `face` — das Feld existiert im
  Protokoll bereits und war bisher konstant `0.0`. **Keine neuen Message-IDs,
  keine weiteren neuen Felder.**
* Der Client erhält NPC-STATE ohnehin jeden Tick (Eintrag 24 im Projekt-Status):
  serverseitiges Wandern ist **ohne Client-Änderung sichtbar**. Eine
  Blickrichtungs-/Lauf-Animation im Godot-Client ist spätere Deko und keine
  Voraussetzung.

## 6. Sicherheitsinvarianten (serverautoritativ)

1. Jedes Verhaltens-Ziel (Wanderpunkt, Wegpunkt) liegt höchstens
   **0,9 × leash_radius** von Home entfernt → Wandern kann niemals allein einen
   Evade/Return auslösen; Evade bleibt ein reines Kampf-Phänomen (§20).
2. Verhalten ändert **nie** `hp`, `status`, `target_id`, `claimed_by` oder
   `attackable`/`aggressive`.
3. Verhalten läuft nur bei `status == Alive` und `target_id == None`.
4. **RNG-Budget:** Zufallszahlen werden ausschließlich bei tatsächlichen
   Verhaltens-Entscheidungen verbraucht (neues Ziel, neue Pause). NPCs ohne
   aktives Verhalten (Typ `none`, im Kampf, returning, tot) verbrauchen **keine**
   Zufallszahlen — bestehende Combat-Tests bleiben bit-für-bit deterministisch.
5. Die Verhaltensschleife iteriert aufsteigend nach Instanz-Key (sortiert) —
   deterministische Reihenfolge über alle Ticks.
6. Bewegungsschritt und Ankunftsprüfung verwenden dieselben Helfer wie
   Evade/Return (`move_toward`, Home-Epsilon) — keine zweite Bewegungsmathematik.

## 7. Mechanikwerte (Konfiguration, vorläufiges Balancing)

Neue Werte in `NpcCfg` (Realm-`config.env`, übersteuerbar, keine
Architekturwerte):

| Schlüssel | Default | Bedeutung |
|---|---|---|
| `NPC_WANDER_SPEED_FACTOR` | 0.4 | Verhaltens-Geschwindigkeit = `move_speed` × Faktor (Wander und Patrol) |
| `NPC_IDLE_MIN_MS` | 4000 | Untergrenze der Standpause (Default, wenn Content nichts setzt) |
| `NPC_IDLE_MAX_MS` | 12000 | Obergrenze der Standpause (Default, wenn Content nichts setzt) |

Die Content-Spalten (§4) überschreiben die Defaults je Spawn. Die Werte sind
bewusst conservative Defaults: langsameres Gleiten als Kampf-/Fluchtbewegung,
sichtbare Pausen dazwischen. Balancing folgt mit echten Praxistests.

## 8. Persistenz

* **Definition** (Typ, Radius, Pausen, Route): wie alle Content-Felder beim
  Realm-Start aus der DB geladen.
* **Laufzeit** (Idle/Moving, Ziel, `next_move_at`, Patrol-Index): **RAM only**,
  analog zu `no_link_since`/`return_started_at` — nicht persistiert, keine neue
  Migration auf `monster_instances`.
* **Position** persistiert bereits über den bestehenden periodischen
  NPC-State-Flush: Nach einem Neustart steht der NPC an seiner letzten Position
  und beginnt im Idle (neue erste Pause); tote NPCs verhalten sich exakt wie
  bisher (Respawn an Home).
* Kein Restore von Kampf- oder Verhaltens*fortschritt* über Neustarts — bewusst,
  da beides rein darstellendes Stehverhalten ist.

## 9. Wetter und Weltzeit

Wetter beeinflusst in V1 weiterhin **nur** Aggro-Radius und Sicht
(§15 der Weltzeit-Doku) — **keine** Verhaltensregeln. Wetter-/tageszeitabhängiges
Verhalten (Sturm stoppt Wanderer, Markt nachts geschlossen) ist geplant (§10
Punkt 2) und benötigt den Weltzeit-Kalender als Input; keine vorweggenommene
Regel.

## 10. Geplante Stadt-/Weltverhalten (nicht V1, kein Umsetzungsauftrag)

Die Reihenfolge ist Vorschlag, keine Festlegung:

1. **Panik/Flucht:** friedliche Bürger fliehen (eigener Laufzustand `Fleeing`)
   für eine Dauer, wenn im Umkreis Kampf beginnt; kein Schaden, kein Aggro.
2. **Tages-/Nachtzeitplan:** Verknüpfung mit `Weltzeit_und_Wettersystem.md` —
   feste Orte je Tageszeit (Markt → Gasthaus), Requires-Schedule-Content und
   einfachen Zielwechsel; Richtung already in `Ki-NPC.md` §8.
3. **Fester Stehposten mit Blickrichtung:** Händler/Bankverkäufer schauen konstant
   zu ihrem Stand (feste `face` im Idle) — kleine Content-Erweiterung
   (`stand_face`).
4. **Umblicken:** gelegentliche kleine `face`-Drehungen im Idle (reine Deko,
   kein Bewegungseffekt).
5. **Begrüßung/Spruch bei Nahbereich:** NPC sendet `NPC_TEXT`-Kurzsätze, wenn ein
   Spieler in seinen Bereich eintritt (Cooldown je Spieler); braucht eine kleine
   Protokoll-Erweiterung (Grund „npc_say“) und Content-Textbausteine.
6. **Separation/Überlappungsschutz:** benachbarte wandernde NPCs halten
   Mindestabstand oder weichen aus (O(n²) — erst bei echten Menschenmengen).
7. **Sitz-/Arbeitszustände** (Gasthaus, Schmied): reine Client-Darstellung ohne
   Serverzustand, wenn gewünscht.
8. **Folger/Begleiter:** eigenes Thema (Gruppen-/Companion-Dokumente), kein
   NPC-Stehverhalten.

## 11. Verifikation und Tests (offline)

Reine Modultests in `npc.rs` (deterministisch, Scripted-RNG, keine DB):

1. `none`: keine Bewegung, **kein** RNG-Verbrauch (Kampf-RNG-Budget unverändert).
2. `wander`: nach Ablauf der Idle-Pause erste Entscheidung; Ziel innerhalb
   `wander_radius` um Home.
3. `wander`: Ankunft → Idle mit neuer Zeitschranke; Bewegung mit
   `move_speed × Faktor`.
4. `patrol`: zyklische Wegpunkt-Reihenfolge inkl. Neubeginn beim ersten Punkt.
5. Aggro/Aktivität: gesetztes `target_id` stoppt Verhaltensbewegung im selben
   Tick; Verfolgung unverändert (§18/§20).
6. Evade/Return aus dem Wandern: Rückkehr wie bisher; Ankunft → Idle,
   Patrol-Index 0.
7. Respawn: NPC steht an Home, Verhalten idle (Konfiguration bleibt Content).
8. Loader/Build (`build_npcs`): unbekannte `behavior`, `patrol_json` mit < 2
   gültigen Punkten, `idle_min_ms > idle_max_ms` (Vertauschung),
   `wander_radius`-Clamp auf 0,9 × leash, Wegpunkte außerhalb der Leash.
9. `face` folgt der Bewegungsrichtung und erreicht SPAWN/STATE.
10. Migrationsbestand: 031 lückenlos eingesammelt (Bestandstest erweitert).

**Grenzen der Offline-Verifikation:** kein Client-Rendering-Beweis, keine
visuelle Abnahme; Balancingwerte vorläufig. Ein Seed von Test-Stadt-NPCs
(wandernder Bürger, patrouillierende Wache) ist Dev-Content wie der vorhandene
Händler-Seed und keine Produktionsmigration.

### Dev-DB-Praxistest (21.11.2026, nach der Offline-Verifikation)

Auf der Testumgebungs-DB (`andora_char_dev`, Realm-State-DB der
`.tmp/testclient-env`-Umgebung) live nachgewiesen:

1. Realm-Start wendet Migration 031 über den eigenen Migrationsmechanismus an
   (`db_version` 30 → 31, Protokoll „031_npc_behavior.sql angewendet“).
2. Seed (`.tmp/pimmo/npc-behavior/seed-npc-behavior.sql`, idempotent): Bürgerin
   Alva `wander`, Wächter Torin `patrol` (Route `(8,6)→(14,6)→(14,12)→(8,12)`,
   Pausen 1500–3500 ms), ein Bürger mit absichtlich ungültigem
   `behavior='spazieren'`.
3. Zweiter Start: Startwarnung „Spawn 11: unbekanntes behavior ’spazieren’ →
   none“ — der NPC bleibt benutzbar und steht still (Rückfall live bestätigt).
4. Über den periodischen NPC-State-Flush in `monster_instances` beobachtet:
   Bürgerin wandert innerhalb `wander_radius` (max. Abstand gemessen ≈ 2,3 m
   von 3 m), Wächter läuft die Route ab (`y=6`-Achse: 9,56 → 12,20), ungültiger
   Spawn bewegt sich nicht; alle bleiben `alive` — kein Evade durch Wandern
   (§6.1 live bestätigt).

Hinweis zur Beobachtung: Der Persistenz-Flush (30 s) kann bei ~30 s
Patrol-Zyklusdauer einen Stroboskopeffekt erzeugen (Stichproben erscheinen
unbewegt) — dichtere Stichproben oder der Testclient zeigen die Bewegung.

## 12. Nichtziele und Grenzen

* Keine Hindernis-Pfadfindung — der Server führt keine Gebäudekollision;
  geradlinige Wege können Deko optisch schneiden (Darstellungsfrage des Clients).
* Kein clientautoritatives Verhalten, keine Interpolationsverpflichtung.
* Keine neuen Protocol-IDs; keine neuen S2C-Felder außer `face` im
  NPC-Zweig von SPAWN/STATE.
* Kein Lua-/Content-Studio-Zugriff auf Verhaltensfelder (Contentpflege zunächst
  über die Spawn-Tabellen wie bei allen übrigen Spawn-Werten).

---

> **Umsetzungsstand:** Realm-seitig eingebaut; offline-geprüft (Suite
> **1093/1093** grün, Vorlauf 1083; 10 neue Tests: 9 Verhaltens-Tests in `npc.rs`
> plus `npc_state_carries_face` in `world.rs`) **und live auf der Dev-DB**
> (Migration 031 über den Realm-Mechanismus angewendet; wandernder Bürger,
> patrouillierende Wache und Fail-soft-Rückfall bei ungültigem `behavior`
> beobachtet — §11 „Dev-DB-Praxistest“). Umsetzung: Migration
> `031_npc_behavior.sql`, Loader mit Validierung (`db.rs`),
> `build_behavior`/`behavior_step` mit Tick-Schritt 4.6 und
> Resets bei Respawn/Rückkehr (`npc.rs`), `face` auf SPAWN/STATE (`npc.rs`/
> `world.rs`), Config-Defaults (`config.rs`, `config.env.example`). Grenzen:
> kein Client-Rendering-Beweis, Balancingwerte vorläufig (Details
> `Projekt-Status.md` Eintrag 25).
