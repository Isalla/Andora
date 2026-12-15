-- 033_handled_load.sql — realm_state: geführte Last (docs/Ausruestungsfuehrung.md §10).
--
-- Additive NULLbare Spalte auf characters (Ausrüstungszustand, §5):
--   handled_load — 'main' | 'ranged' | 'empty' (NULL = nie gesetzt; dann
--     greift beim Einstieg der sichere Standard „Hauptwaffe, sonst keine
--     Last"). Die WECHSELZEIT (2-Sekunden-Timer) ist bewusst KEINE Spalte:
--     sie ist flüchtiger Runtime-Zustand und wird nie persistiert (§5).
--
-- Altbestand bleibt unverändert (NULL); geänderte Last wird ausschließlich
-- über den Persistenz-Snapshot geschrieben (write_inventory).
-- Additiv, nicht-destruktiv; kein Backfill.

ALTER TABLE characters ADD COLUMN IF NOT EXISTS handled_load VARCHAR(16) NULL;
