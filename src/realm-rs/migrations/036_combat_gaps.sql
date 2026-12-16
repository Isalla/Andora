-- 036_combat_gaps.sql — L5 Kampf-Lücken (docs/Kampfsystem.md §23, 16.12.2026)
--
-- Drei additive Objekte, ein Auftrag:
-- 1) `ability_definitions.damage_element`: Element-Tag für magischen
--    Direktschaden (§23.1). '' = ohne Tag; ability_definitions werden
--    NICHT neu besaitet — das Tagging der Probe-Fähigkeiten ist
--    Content-Betrieb.
-- 2) `item_definitions.skill_defense_shield|magic` und `set_key`
--    (§23.2/§23.3): Werte und Set-Zuordnung liefert der Content-Betrieb;
--    Defaults 0/NULL bedeuten „liefert nichts" (Bestandsschutz).
-- 3) `item_sets` + `item_set_bonuses`: Content-Tabellen der Set-Boni
--    (§23.3), analog den übrigen Content-Tabellen bewusst ohne Seed.

ALTER TABLE ability_definitions
  ADD COLUMN damage_element VARCHAR(32) NOT NULL DEFAULT '' AFTER effect_group;

ALTER TABLE item_definitions
  ADD COLUMN skill_defense_shield SMALLINT NOT NULL DEFAULT 0,
  ADD COLUMN skill_defense_magic SMALLINT NOT NULL DEFAULT 0,
  ADD COLUMN set_key VARCHAR(32) NULL;

CREATE TABLE IF NOT EXISTS item_sets (
  id      INT AUTO_INCREMENT PRIMARY KEY,
  set_key VARCHAR(32) NOT NULL UNIQUE,
  name    VARCHAR(64) NOT NULL
);

CREATE TABLE IF NOT EXISTS item_set_bonuses (
  id              INT AUTO_INCREMENT PRIMARY KEY,
  set_key         VARCHAR(32) NOT NULL,
  pieces_required SMALLINT    NOT NULL,
  bonus           JSON        NOT NULL,
  UNIQUE KEY uq_set_pieces (set_key, pieces_required),
  CONSTRAINT fk_set_bonus FOREIGN KEY (set_key)
    REFERENCES item_sets(set_key) ON DELETE CASCADE
);
