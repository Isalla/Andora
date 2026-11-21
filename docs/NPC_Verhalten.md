# Andora – NPC-Steh- und Bewegungsverhalten (V1 + Monster V2)

**Status:** V1 eingebaut und geprüft — offline (Suite 1093/1093) **und** live auf
der Dev-Realm-State-DB (Gleichlauf-Auftrag: Doku zuerst, Code direkt danach);
Migration 031 ist dort angewendet, ein Produktionslauf läuft über den
Realm-eigenen Migrationsmechanismus. **Monster V2 (§§11–17): eingebaut und
offline geprüft** (Suite 1101/1101, 8 neue Tests); Migration 032 ist
mitgeführt, noch nicht produktiv angewendet (Dev-DB-Praxistest kann wie bei
V1 ergänzt werden).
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
Wetter-/Zeitplan-Kopplung, Sprachäußerungen. Von dieser Liste ist **Flucht für
Monster** inzwischen Teil II (§13, Monster V2); **Panik friedlicher Bürger**
bleibt geplant (§10 Punkt 1) und ist weiterhin nicht enthalten.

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

## 4. Content und Datenbank (Migrationen 031 + 032)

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
| `flee_below_pct` (032) | TINYINT NULL | Fluchtschwelle in Prozent max-HP (§13); gültig 1–99; NULL/0 → flieht nie; außerhalb 1–99 → Warnung + aus; Boss/Named ignoriert die Angabe (Warnung, bleibt aus) |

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

1. Jedes Verhaltens-Ziel (Wanderpunkt, Wegpunkt, Nachzieh-Ziel des Followers,
   wander-Zentrum bei Lager-Punkten) liegt höchstens **0,9 × leash_radius** von
   der je NPC eigenen Home-Position entfernt (Überschreitung wird projektiert) →
   Wandern kann niemals allein einen Evade/Return auslösen; Evade bleibt ein
   reines Kampf-Phänomen (§20). Flucht (§13) bewegt ausschließlich Richtung
   Home und kann die Leash ebenfalls nie überschreiten.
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

## 7. Mechanikwerte (Konfiguration V1, vorläufiges Balancing)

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

---

# Teil II — Monster-Verhalten V2

Teil II erweitert das Verhalten um **Rudel-Bewegung** (§§11–12), **Flucht bei
geringer Gesundheit** (§13) und **Respawn-Streuung** (§14). Alle Regeln bleiben
innerhalb der bestehenden Schichten: Kampf (§§18–21 Kampfsystem) hat Vorrang vor
Verhalten, Verhalten ändert weiterhin nie `hp`/`status`/`target_id`/
`claimed_by`/`attackable` — ausgesetzte Flucht (§13) ist als einzige Ausnahme
ein **Kampf-Schicht**-Merkmale und wird dort sauber eingeordnet.

## 11. Rudel-Patrouille (Kolonne)

Mehrere Spawns mit demselben `pack_id` laufen eine Patrouillen-Route nicht als
unabhängige Einzeltänzer, sondern als **Kolonne**:

* **Anführer** ist je Tick deterministisch der kleinste Instanz-Key unter den
  **lebenden** Pack-Mitgliedern mit `behavior = patrol`. Ist er tot oder
  verliert die Patrol-Konfiguration, rückt automatisch der nächstkleinere nach
  (kein persistierter Anführer, Neuberechnung je Tick).
* Der Anführer läuft die Route exakt nach §3 (Pausen je Wegpunkt, eigener RNG).
* **Follower** bewegen sich geradlinig auf die **aktuelle Position des
  Anführers** zu, sobald deren Abstand größer ist als `NPC_FOLLOW_SPACING`, und
  stehen sonst. Kein eigener Wegpunkt-Index, **kein RNG-Verbrauch**, keine
  eigenen Pausen — sie halten Anschluss und erben die Pausen des Anführers.
  Templobergrenze für den Anschluss ist die volle `move_speed` (sonst kann die
  Kolonne Löcher nie schließen).
* Das Nachzieh-Ziel wird wie jedes Verhaltens-Ziel auf **0,9 × eigener
  leash_radius** um die je Follower-eigene Home-Position begrenzt (§6.1). Bei
  sinnvoll gesetztem Content (Pack-Homes beieinander) greift die Begrenzung nie;
  ist sie nicht anwendbar, steht der Follower still statt die Leash zu
  verlassen.
* Im Kampf (eigenes `target_id`) pausiert das Folgen wie jedes Verhalten
  (§2.1); der Verband findet nach Kampfende/Rückkehr von selbst wieder
  zusammen.
* Spawns **ohne** `pack_id` verhalten sich exakt wie in V1 (jeder läuft seine
  Route allein) — V2 ist rein additiv.

## 12. Lager-Punkt (Wander-Rudel)

`wander`-Mitglieder desselben Packs (`pack_id`, mindestens zwei Mitglieder)
wandern nicht um ihre je eigene Home-Position, sondern um einen gemeinsamen
**Lager-Punkt**: die Home-Position des **Anführers** (kleinster Spawn-Key des
Packs, unabhängig vom Status). Damit „wohnt“ ein Rudel sichtbar an einem Ort.

* Der Lager-Punkt wird beim Laden (Realm-Start) berechnet und ist damit
  reiner Lade-/RAM-Zustand — keine Migration, keine Persistenz.
* Die Zielwahl bleibt §3 (Winkel + √-verteilter Radius um den Lager-Punkt,
  RNG nur bei echten Entscheidungen); der resultierende Punkt wird auf die
  je NPC eigene 0,9 × leash-Grenze projektiert (§6.1), wenn der Lager-Punkt
  weit von der eigenen Home entfernt liegt.
* Solo-Spawns (kein Pack oder Pack mit nur einem Mitglied) behalten wie in V1
  die eigene Home-Position als Zentrum — V1-Verhalten bleibt unverändert.

## 13. Flucht bei geringer Gesundheit (`flee_below_pct`)

Gesetzte Content-Schwelle (§4) → der NPC **flieht**, wenn er im Kampf unter die
Schwelle gerät. Flucht ist ein **Kampf-Schicht**-Verhalten (kein
`BehaviorKind`, kein eigener Status):

* **Auslöser:** `status == Alive`, `target_id` gesetzt und
  `hp × 100 ≤ flee_below_pct × max_hp`.
* **Ablauf:** Bewegung geradlinig Richtung **Home** mit `move_speed ×
  NPC_FLEE_SPEED_FACTOR`; Angriffe sind unterdrückt, die Bewegung ersetzt die
  Verfolgung. `face` folgt der Bewegungsrichtung (§5).
* **Angegriffen bleiben ja:** Flucht ändert `attackable`, `target_id` und
  `claimed_by` **nicht**. Der Server beendet den Kampf nicht; ein Fliehender
  ist weiter ein gültiges Ziel.
* **Haften (sticky):** einmal ausgelöst, bleibt die Flucht erhalten, solange
  das Ziel existiert — Nachschaden wirft den NPC nicht zurück in den Angriff
  (kein Hin-und-Her-Oszillieren).
* **Ankunft an Home:** vollständiger Kampf-Reset **wie bei Evade/Return**
  (§20: volle HP-Regeneration, Effekte/Cooldowns weg, `target_id`/`no_link`
  weg, Verhalten in Idle, Patrol-Index 0). Das Flag wird zurückgesetzt.
* **Verlust des Ziels auf normalem Weg** (Leash-Evade, totes Ziel): es gelten
  unverändert die bestehenden Kampfregeln; das Flucht-Flag erlischt harmlos
  mit dem Kampf.
* **Boss/Named fliehen nie** (Sicherheit gegen Content-Versehen): beim Laden
  mit Warnung ignoriert — Boss-Reset-Regeln (`Boss-System.md`) bleiben die
  einzige Rückkehr-Mechanik für Bosse.
* **Evade/Return (§20) bleibt Vorrang:** ist der NPC bereits `Returning`,
  flieht er nicht zusätzlich; Flucht kann Evade weder auslösen noch
  unterbrechen.
* **Kein RNG-Verbrauch** (Schwellwert-Entscheidung ist deterministisch) und
  **kein neuer persistenter Zustand** — das Flucht-Flag ist RAM-only wie die
  übrige Laufzeit.
* Friedliche NPCs (`attackable = false`) ohne Kampfziel fliehen nicht von
  allein — ohne Ziel gibt es nichts, wovor sie flöhen. Die **Panik fliehender
  Bürger ohne Kampf** bleibt bewusst §10 Punkt 1 (Stadtverhalten, eigener
  Auftrag).

## 14. Respawn-Streuung

Beim Respawn (§21) erscheint der NPC nicht mehr exakt auf der Home-Position,
sondern an einem zufälligen Punkt innerhalb `home_radius` um Home:

* Punktverteilung wie beim Wandern: Winkel gleichverteilt, Radius
  √-verteilt, skaliert mit `NPC_RESPAWN_JITTER` (Anteil von `home_radius`;
  Faktor 0 → exakt Home wie bisher).
* Der Respawn ist eine echte Verhaltens-/Spawn-Entscheidung → hier **dürfen**
  Zufallszahlen verbraucht werden (genau zwei, in deterministischer Reihenfolge
  sortiert nach Instanz-Key).
* `home_radius = 0` oder Faktor 0 → kein RNG-Verbrauch, exakt Home
  (Boss-Claims/Instanz-Spawns bleiben damit punktscharf, wenn Content so
  gesetzt).
* Die Streuung bleibt innerhalb `home_radius` ≤ Leash-Grenze und verändert
  damit an keiner Sicherheitsinvariante (§6) etwas.

## 15. Determinismus und Kampf-Vorrang (Teil II)

* Follower, Flucht und Lager-Punkte verbrauchen **keine** zusätzlichen
  Zufallszahlen; Streuung (Respawn) und wander-Zielwahl verbrauchen RNG nur an
  echten Entscheidungen (ergänzt §6.4).
* Alle neuen Schleifen (Pack-Auflösung, Follower, Respawn-Streuung) iterieren
  **sortiert nach Instanz-Key** (§6.5).
* Kampfschicht (§§18–21) bleibt in jeder Kombination Vorrang: Rudel-Patrouille
  und Lager-Wandern pausieren im Kampf vollständig; Flucht ist Teil der
  Kampf-Schicht und tut nichts, was Evade/Return oder Respawn verändert.
* `behavior = none` (Standard) konsumiert weiterhin **null** Zufallszahlen —
  unbeachtete NPCs können nicht unbemerkt Random ziehen.

## 16. Mechanikwerte (Konfiguration V2, vorläufiges Balancing)

| Schlüssel | Default | Bedeutung |
|---|---|---|
| `NPC_FLEE_SPEED_FACTOR` | 1.15 | Fluchttempo = `move_speed` × Faktor (etwas schneller als die Verfolgung, damit Flucht spürbar ist) |
| `NPC_FOLLOW_SPACING` | 2.5 | Follower-Abstand zum Anführer in Metern (darunter steht die Kolonne) |
| `NPC_RESPAWN_JITTER` | 0.5 | Respawn-Streuung als Anteil von `home_radius` (0 = exakt Home wie bisher) |

Die Werte sind Defaults; contentgetriebene Ausnahmen je Spawn bleiben möglich,
wo eine Spalte existiert (§4). Balancing folgt mit echten Praxistests.

## 17. Verifikation V2 (offline)

Reine Modultests in `npc.rs` (deterministisch, Scripted-RNG, keine DB):

1. **Kolonne:** Anführer läuft Route; Follower rückt auf `NPC_FOLLOW_SPACING`
   auf und steht danach; kein RNG-Verbrauch der Follower.
2. **Anführer-Ausfall:** fällt der kleinste Key weg (tot), übernimmt der
   nächste und die Route läuft weiter.
3. **Flucht-Auslösung:** unter Schwellwert mit Ziel → Bewegung Richtung Home,
   **kein** Angriff im selben Tick, `face` setzt sich.
4. **Flucht-Ankunft:** an Home voller Kampf-Reset (volle HP, Ziel weg, Idle,
   Patrol-Index 0); Flucht-Flag aus.
5. **Boss/Named-Guard:** `flee_below_pct` bei Boss/Named → Warnung + aus;
   `normal` behält den Wert.
6. **Loader-Grenzen:** Werte außerhalb 1–99 → Warnung + aus.
7. **Respawn-Streuung:** Faktor > 0 → Position innerhalb `home_radius`, genau
   zwei RNG-Werte verbraucht; Faktor 0 → exakt Home, null RNG.
8. **Lager-Punkt:** Pack-Wanderer haben den Anführer-Home als Zentrum; Ziel
   bleibt innerhalb der je eigenen Leash-Grenze; Solos behalten V1-Verhalten.
9. **Regression V1:** `behavior_none…`- und Combat-Tests bleiben bit-exakt
   (Fixtures nutzen `NPC_RESPAWN_JITTER = 0`).

**Umgesetzte Tests** (Namen in `npc.rs`): `pack_patrol_follower_closes_up_without_rng` (1),
`dead_leader_promotes_next_patrol_member` (2),
`flee_triggers_toward_home_and_suppresses_attack` (3),
`flee_arrival_at_home_fully_resets_combat` (4),
`build_npcs_validates_flee_content` (5 + 6, Loader-Grenzen mit),
`respawn_jitter_consumes_two_rng_within_home_radius` (7),
`respawn_without_jitter_stays_exact_and_uses_no_rng` (7 Gegenprobe),
`pack_wander_uses_camp_and_clamps_destination` (8).
Alle 8 Tests grün zusammen mit der Gesamt-Suite **1101/1101** (Vorlauf 1093).

**Grenzen:** wie in V1 — kein Client-Rendering-Beweis, Balancingwerte
vorläufig; ein Dev-DB-Praxistest (Rudel-Seed) kann wie bei V1 ergänzt werden,
ist für den Offline-Beweis aber nicht nötig.

## 18. Verifikation und Tests (offline)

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

## 19. Nichtziele und Grenzen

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
> beobachtet — §18 „Dev-DB-Praxistest“). Umsetzung: Migration
> `031_npc_behavior.sql`, Loader mit Validierung (`db.rs`),
> `build_behavior`/`behavior_step` mit Tick-Schritt 4.6 und
> Resets bei Respawn/Rückkehr (`npc.rs`), `face` auf SPAWN/STATE (`npc.rs`/
> `world.rs`), Config-Defaults (`config.rs`, `config.env.example`). Grenzen:
> kein Client-Rendering-Beweis, Balancingwerte vorläufig (Details
> `Projekt-Status.md` Eintrag 25).
