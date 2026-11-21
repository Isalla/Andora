-- 031_npc_behavior.sql — realm_state: NPC-Steh- und Bewegungsverhalten V1
-- (docs/NPC_Verhalten.md).
--
-- Additive Verhaltens-Spalten auf monster_spawns (Platzierungs-Schicht —
-- Verhalten ist eine Eigenschaft der Platzierung, nicht der Definition):
--   behavior       — none | wander | patrol (NULL → none; unbekannter Wert
--                    beim Laden: Warnung + none)
--   wander_radius  — Wander-Kreis um Home in Metern (NULL →
--                    min(home_radius, 0.9 × leash_radius); größer → clampiert)
--   idle_min_ms    — Standpause-Untergrenze (NULL → Config NPC_IDLE_MIN_MS;
--                    min > max → vertauscht + Warnung)
--   idle_max_ms    — Standpause-Obergrenze (NULL → Config NPC_IDLE_MAX_MS)
--   patrol_json    — Patrol-Route als JSON-Feld von [x, y]-Paaren (absolute
--                    Weltkoordinaten in Metern, z. B. [[3,3],[8,3],[8,8]]);
--                    Wegpunkte außerhalb von 0.9 × leash_radius um Home
--                    verwirft der Loader mit Warnung; < 2 gültige Punkte →
--                    Warnung + behavior = none
--
-- monster_instances (persistenter Runtime-Zustand) erhält bewusst KEINE
-- neuen Spalten: Verhaltensphase, Ziel, Timer und Patrol-Index bleiben
-- RAM-Zustand und starten nach Realm-Neustart im Idle an der persistierten
-- Position (docs/NPC_Verhalten.md §8).
-- MariaDB: ADD COLUMN IF NOT EXISTS bleibt idempotent (wie 011/018).

ALTER TABLE monster_spawns ADD COLUMN IF NOT EXISTS behavior      VARCHAR(16) NULL;
ALTER TABLE monster_spawns ADD COLUMN IF NOT EXISTS wander_radius DOUBLE      NULL;
ALTER TABLE monster_spawns ADD COLUMN IF NOT EXISTS idle_min_ms   INT         NULL;
ALTER TABLE monster_spawns ADD COLUMN IF NOT EXISTS idle_max_ms   INT         NULL;
ALTER TABLE monster_spawns ADD COLUMN IF NOT EXISTS patrol_json   TEXT        NULL;
