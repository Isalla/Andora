-- 034_class_trainers.sql — realm_state: Klassentrainer-Rolle
-- (docs/Klassensystem.md, Umsetzung Klassentrainer / Roadmap L3).
--
-- Reine Rollentabelle analog `npc_merchants` (Migration 022): die Rolle
-- hängt an der PLATZIERUNG (monster_spawns), nicht an der Definition.
-- Welche Spawns Trainer sind, pflegt der Content-Betrieb je RealmDB —
-- deshalb bewusst KEIN Seed (keine erfundene Platzierung).
--
-- FK ON DELETE CASCADE räumt die Rolle eines entfernten Spawns mit weg;
-- der Start-Loader (`db::load_class_trainers`) verwirft unbekannte
-- Spawn-IDs nicht (sie können nicht existieren — FK), Leerkosten: NULL.

CREATE TABLE IF NOT EXISTS npc_class_trainers (
  spawn_id INT NOT NULL PRIMARY KEY,
  CONSTRAINT fk_class_trainer_spawn FOREIGN KEY (spawn_id) REFERENCES monster_spawns(id) ON DELETE CASCADE
);
