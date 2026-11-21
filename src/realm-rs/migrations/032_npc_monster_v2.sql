-- 032_npc_monster_v2.sql — realm_state: Monster-Verhalten V2
-- (docs/NPC_Verhalten.md Teil II).
--
-- Additive Flucht-Spalte auf monster_spawns (Platzierungs-Schicht, analog zu
-- 031 — dieselbe Wolf-Art kann an einem Ort weichen und an einem anderen
-- stellen):
--   flee_below_pct — Flucht unter dieser Prozentzahl der Max-HP, NUR im
--                    Kampf mit aktivem Ziel (docs/NPC_Verhalten.md §13).
--                    Gültig 1–99; NULL/0 → flieht nie; außerhalb → Warnung
--                    beim Laden + aus. Boss/Named ignoriert die Angabe
--                    (Warnung) — Boss-Reset bleibt die einzige
--                    Rückkehr-Mechanik (Boss-System.md).
--
-- Die übrigen V2-Werte sind KEINE Content-Spalten: Follower-Abstand,
-- Fluchttempo und Respawn-Streuung sind globale Mechanik-Defaults
-- (NpcCfg, docs/NPC_Verhalten.md §16). Das Flucht-Flag selbst ist
-- RAM-only-Laufzeit (wie 031 keine neuen monster_instances-Spalten).
-- MariaDB: ADD COLUMN IF NOT EXISTS bleibt idempotent (wie 011/018/031).

ALTER TABLE monster_spawns ADD COLUMN IF NOT EXISTS flee_below_pct TINYINT NULL;
