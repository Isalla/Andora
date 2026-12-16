-- 035_char_creation_stage2.sql — realm_state: Charaktererstellung Stufe 2
-- (docs/Charaktererstellung_und_Charakterdarstellung.md, Abschnitt
-- „Umsetzung Charaktererstellung Stufe 2 (L4)", 16.12.2026).
--
-- Drei Objekte, ein Auftrag:
-- 1) Appearance-Spalten an `characters` (additiv, nicht-destruktiv;
--    Defaults nur als Bestandsschutz für vorhandene Zeilen — die Anlage
--    schreibt die geprüften Client-Werte ausdrücklich).
-- 2) `account_surnames`: realmlokaler, accountgebundener Nachname
--    (die accounts-Tabelle der Auth-DB wird von Realm-Seite nie
--    geschrieben). Ein Satz je Account, einmalig setzbar; kein Seed.
-- 3) `character_start_kits`: Content-Tabelle je Realm analog dem
--    Händlerkatalog (Migration 022) — welche Rasse welche Starter-
--    Gegenstände erhält, pflegt der Content-Betrieb. Bewusst KEIN
--    Seed: bis Achsen-Content existiert (Festlegung (j)) bleibt die
--    Tabelle leer und die Anlage vergibt nichts.

ALTER TABLE characters
  ADD COLUMN gender VARCHAR(8) NOT NULL DEFAULT '',
  ADD COLUMN body SMALLINT NOT NULL DEFAULT 0,
  ADD COLUMN face SMALLINT NOT NULL DEFAULT 0,
  ADD COLUMN hair SMALLINT NOT NULL DEFAULT 0,
  ADD COLUMN hair_color SMALLINT NOT NULL DEFAULT 0,
  ADD COLUMN skin SMALLINT NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS account_surnames (
  account_id INT NOT NULL PRIMARY KEY,
  surname VARCHAR(32) NOT NULL,
  created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS character_start_kits (
  race VARCHAR(16) NOT NULL,
  class VARCHAR(16) NOT NULL,
  item_id VARCHAR(48) NOT NULL,
  quantity INT NOT NULL,
  PRIMARY KEY (race, class, item_id),
  CONSTRAINT fk_start_kit_item FOREIGN KEY (item_id) REFERENCES item_definitions(id) ON DELETE CASCADE
);
