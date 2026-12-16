// combat/equip — Ausrüstungswerte im Kampf
// (docs/Ausruestungsfuehrung.md §9/§10, Aufträge 14.12./15.12.2026).
//
// A1 ist umgesetzt (§10): Die **geführte Last** filtert, was wirken darf —
// Hauptwaffe und Nebenhand gehören zur `main`-Last, die Distanzwaffe zur
// `ranged`-Last; ohne aktive Last (Cooldown, Einstiegssperre, `empty`,
// keine nutzbare Hauptwaffe) liefert kein Waffen-Slot Werte und die
// cfg-Unbewaffnet-Fallbacks greifen. Defekte Ausrüstung scheidet über
// `stats_active()` aus; Körperrüstung und übrige Slots wirken durchgehend
// (§2/§5). Die Werte-Berechnung selbst ist seit §9.3 unverändert.
//
// Rein abgeleitet: nichts wird persistiert, nichts gesendet. Berechnet wird
// pro Treffer aus Inventar + `world.item_definitions` (+ `world.set_bonuses`).
// Seit L5 liefert die Ausrüstung zusätzlich Widerstände (normalisierte
// Schlüssel), SkillDefense-Werte und Set-Boni — Regeln: docs/Kampfsystem.md
// §23.1–§23.3; die Werte wirken über die Verbraucherstellen in `mod.rs` und
// `ability.rs`.
use std::collections::{BTreeMap, HashMap};

use crate::attributes::{AttributeBonuses, Attributes};
use crate::combat::SkillDefense;
use crate::inventory::{EquipSlot, HandledLoad, InventoryState};
use crate::item::{
    is_valid_attribute, is_valid_resistance, ItemCategory, ItemDefinition, ItemInstance, ATTRIBUTES,
};
use crate::world::Player;

/// Slot, der die Last tragen muss (`main` → Hauptwaffe, `ranged` →
/// Distanzwaffe); `empty` trägt keinen Slot.
fn load_slot(load: HandledLoad) -> Option<EquipSlot> {
    match load {
        HandledLoad::Main => Some(EquipSlot::MainHand),
        HandledLoad::Ranged => Some(EquipSlot::RangedWeapon),
        HandledLoad::Empty => None,
    }
}

/// Nutzbarkeit einer Last (§10.2): Slot belegt, Definition geladen,
/// Kategorie Waffe, `stats_active()` (Defekte scheiden aus).
pub fn is_load_usable(
    inventory: &InventoryState,
    defs: &HashMap<String, ItemDefinition>,
    load: HandledLoad,
) -> bool {
    let Some(slot) = load_slot(load) else {
        return true; // empty ist immer wählbar (§2: Ablegen ohne neue Last)
    };
    inventory
        .equipped
        .get(&slot)
        .map(|inst| {
            defs.get(&inst.item_id)
                .map(|def| def.category == ItemCategory::Weapon && inst.stats_active())
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

/// A1 (§10.2): die bei `now` **wirkende** Last — ein Resolutionsschritt.
///
/// 1. Cooldown/Einstiegssperre aktiv ⇒ keine Last.
/// 2. Gespeicherte Referenz nutzbar ⇒ sie wirkt.
/// 3. Referenz ungültig oder nie gesetzt ⇒ sicherer Standard
///    „Hauptwaffe, sonst keine Last" (§5).
/// 4. `empty` ⇒ keine Last bis zum ausdrücklichen Wechsel.
pub fn active_handled(
    inventory: &InventoryState,
    defs: &HashMap<String, ItemDefinition>,
    now: std::time::SystemTime,
) -> Option<HandledLoad> {
    if let Some(ready_at) = inventory.handled_ready_at {
        if now < ready_at {
            return None;
        }
    }
    match inventory.handled_load {
        Some(HandledLoad::Empty) => None,
        Some(load @ (HandledLoad::Main | HandledLoad::Ranged)) => {
            if is_load_usable(inventory, defs, load) {
                Some(load)
            } else if is_load_usable(inventory, defs, HandledLoad::Main) {
                Some(HandledLoad::Main)
            } else {
                None
            }
        }
        None => {
            if is_load_usable(inventory, defs, HandledLoad::Main) {
                Some(HandledLoad::Main)
            } else {
                None
            }
        }
    }
}

/// Eine geprüfte Set-Bonus-Stufe (docs/Kampfsystem.md §23.3, Punkt 12).
/// Nur die vier erlaubten Wertefamilien; Werte sind bei Registrierung ≥ 0.
#[derive(Debug, Clone, Default)]
pub struct SetBonus {
    pub armor: i64,
    /// Attributboni mit normalisierten (kleingeschriebenen) Attributschlüsseln.
    pub attributes: BTreeMap<String, f64>,
    /// Widerstandsboni mit normalisierten Elementschlüsseln.
    pub resistances: BTreeMap<String, f64>,
    pub skill_shield: i64,
    pub skill_magic: i64,
}

/// Bonus-Payload einer Stufe (`item_set_bonuses.bonus`, JSON). Unbekannte
/// Schlüssel verwirft die Deserialisierung (fail-closed, §23.3 Punkt 12);
/// Zahlenwerte werden gegen die Value-Grenzen der Item-Felder geprüft.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
struct SetBonusJson {
    armor: i64,
    attributes: BTreeMap<String, f64>,
    resistances: BTreeMap<String, f64>,
    skill_defense: SkillDefenseJson,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
struct SkillDefenseJson {
    shield: i64,
    magic: i64,
}

/// Registry der geladenen Set-Boni (Migration 036, Content ohne Seed):
/// normalisierter `set_key` → Stufen, nach Stückzahl aufsteigend sortiert.
#[derive(Debug, Clone, Default)]
pub struct SetBonuses {
    tiers: BTreeMap<String, Vec<(u32, SetBonus)>>,
}

impl SetBonuses {
    /// Rows (`set_key`, `pieces_required`, `bonus`-JSON) → Registry.
    /// Fail-closed wie der Item-Loader: eine ungültige Stufe scheidet mit
    /// Warnung aus, die übrigen bleiben. Doppelte Stufen desselben Sets
    /// (Ordnungsprinzip: erste Zeile gewinnt) werden übersprungen.
    pub fn from_rows(rows: impl IntoIterator<Item = (String, i16, String)>) -> (Self, Vec<String>) {
        let mut tiers: BTreeMap<String, Vec<(u32, SetBonus)>> = BTreeMap::new();
        let mut warnings = Vec::new();
        for (raw_key, pieces, bonus_json) in rows {
            let key = raw_key.trim().to_ascii_lowercase();
            if !is_valid_resistance(&key) {
                warnings.push(format!(
                    "Set-Bonus: ungültiger set_key '{raw_key}'; übersprungen"
                ));
                continue;
            }
            if !(2..=8).contains(&pieces) {
                warnings.push(format!(
                    "Set-Bonus {key}: pieces_required {pieces} außerhalb 2..=8; übersprungen"
                ));
                continue;
            }
            let bonus = match SetBonusJson::parse(&bonus_json) {
                Ok(b) => b,
                Err(e) => {
                    warnings.push(format!("Set-Bonus {key}/{pieces}: {e}; übersprungen"));
                    continue;
                }
            };
            let slot = tiers.entry(key.clone()).or_default();
            if slot.iter().any(|(p, _)| *p == pieces as u32) {
                warnings.push(format!(
                    "Set-Bonus {key}: doppelte Stufe {pieces}; übersprungen"
                ));
                continue;
            }
            slot.push((pieces as u32, bonus));
        }
        for tiers_of_set in tiers.values_mut() {
            tiers_of_set.sort_by_key(|(p, _)| *p);
        }
        (Self { tiers }, warnings)
    }

    /// Anzahl registrierter Stufen (Start-Protokollierung).
    pub fn stage_count(&self) -> usize {
        self.tiers.values().map(Vec::len).sum()
    }

    /// Alle Stufen, die bei `count` getragenen Teilen wirken (kumulativ,
    /// §23.3 Punkt 14). Deterministisch: Stufen aufsteigend nach Stückzahl.
    fn active(&self, set_key: &str, count: u32) -> impl Iterator<Item = &SetBonus> {
        self.tiers.get(set_key).into_iter().flat_map(move |tiers| {
            tiers
                .iter()
                .filter(move |(pieces, _)| *pieces <= count)
                .map(|(_, bonus)| bonus)
        })
    }
}

impl SetBonusJson {
    /// JSON → geprüfte Stufe. Fehlertext ohne Content-Auszüge (stabil).
    fn parse(json: &str) -> Result<SetBonus, String> {
        let raw: SetBonusJson =
            serde_json::from_str(json).map_err(|_| "Bonus-Payload ungültig".to_string())?;
        if raw.armor < 0 {
            return Err("armor negativ".into());
        }
        if raw.skill_defense.shield < 0 || raw.skill_defense.magic < 0 {
            return Err("skill_defense negativ".into());
        }
        if !raw.attributes.keys().all(|k| is_valid_attribute(k)) {
            return Err("unbekanntes Attribut im Set-Bonus".into());
        }
        if !raw.resistances.keys().all(|k| is_valid_resistance(k)) {
            return Err("unbekannter Resistenzschlüssel im Set-Bonus".into());
        }
        Ok(SetBonus {
            armor: raw.armor,
            attributes: raw
                .attributes
                .into_iter()
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v))
                .collect(),
            resistances: raw
                .resistances
                .into_iter()
                .map(|(k, v)| (k.trim().to_ascii_lowercase(), v))
                .collect(),
            skill_shield: raw.skill_defense.shield,
            skill_magic: raw.skill_defense.magic,
        })
    }
}

/// Aus Equipment + Definitionen abgeleitete Kampfswerte eines Spielers.
#[derive(Debug, Clone)]
pub struct EquipCombatStats {
    /// Basisattribute + Ausrüstungsboni (über `Attributes::effective`,
    /// negative Endergebnisse auf 0 geklemmt).
    pub attrs: Attributes,
    /// `characters.combat_armor` + Σ effektiver `armor_value` der aktiven
    /// Ausrüstung + Set-Rüstung (mindestens 0).
    pub armor: i32,
    /// Grundschaden der geführten Waffe (`base_damage` + Modifikator);
    /// `None` = unbewaffnet oder Waffe ohne Grundschaden → cfg-Fallback.
    pub weapon_damage: Option<i32>,
    /// Angriffs-Intervall der geführten Waffe (ms); `None` → cfg-Fallback.
    pub weapon_duration_ms: Option<u64>,
    /// Reichweite der geführten Waffe in Kacheln; `None` → cfg-Fallback.
    pub weapon_range: Option<f64>,
    /// Effektive Widerstände nach normalisiertem Elementschlüssel
    /// (Definition + Instanz-Modifier, Kampfsystem.md §23.1). Verbraucher
    /// ist die Element-Schicht in `ability.rs`.
    pub resistances: BTreeMap<String, f64>,
    /// Fertigkeitewerte der §7-Reduktionsschicht aus Ausrüstung und
    /// aktiven Set-Boni (§23.2); Verbraucher in `mod.rs`/`ability.rs`.
    pub skill_defense: SkillDefense,
}

impl EquipCombatStats {
    /// Leitet die Kampfswerte her. Iteration über das `BTreeMap` der
    /// ausgerüsteten Gegenstände (Slot-Reihenfolge, deterministisch);
    /// Definitionen ohne Loader-Eintrag scheiden aus (fail-closed wie im
    /// Rest des Kampfkerns). Set-Boni wirken aus `sets` auf Basis dessen,
    /// was in derselben Iteration Werte liefert (§23.3 Punkt 13).
    pub fn from_player(
        player: &Player,
        defs: &HashMap<String, ItemDefinition>,
        sets: &SetBonuses,
    ) -> Self {
        // A1 (§10.2): ein Resolutionsschritt entscheidet, welche Last wirkt.
        let now = std::time::SystemTime::now();
        let active = active_handled(&player.inventory, defs, now);
        // f64-Summen je Attribut (ATTRIBUTES-Reihenfolge), Rundung am Ende.
        let mut bonus_sums = [0.0_f64; 7];
        let mut armor_sum = 0.0_f64;
        // L5: Widerstände (normalisierter Schlüssel → Summe) und
        // SkillDefense-Summen; Set-Teile zählen, die Werte liefern.
        let mut resistances: BTreeMap<String, f64> = BTreeMap::new();
        let mut skill_shield: i64 = 0;
        let mut skill_magic: i64 = 0;
        let mut set_counts: BTreeMap<String, u32> = BTreeMap::new();
        let mut main_hand: Option<(&ItemDefinition, &ItemInstance)> = None;
        let mut ranged: Option<(&ItemDefinition, &ItemInstance)> = None;
        for (slot, inst) in &player.inventory.equipped {
            let Some(def) = defs.get(&inst.item_id) else {
                continue;
            };
            if !inst.stats_active() {
                continue;
            }
            // A1-Filter (§10.2): Waffen-Slots liefern Werte nur mit ihrer
            // aktiven Last. Nebenhand (Schild) gehört zur Hauptwaffenlast —
            // bei `ranged` oder ohne Last wirkt ihr Panzerwert NICHT
            // (Invariante §3: kein Bogen+Schild-Dauer-Duo).
            let belongs = match slot {
                EquipSlot::MainHand | EquipSlot::OffHand => active == Some(HandledLoad::Main),
                EquipSlot::RangedWeapon => active == Some(HandledLoad::Ranged),
                _ => true,
            };
            if !belongs {
                continue;
            }
            for (i, key) in ATTRIBUTES.iter().enumerate() {
                bonus_sums[i] += inst.effective_attribute_bonus(def, key);
            }
            if def.armor_value.is_some() {
                armor_sum += inst.effective_armor(def);
            }
            // §23.1: beide Schlüsselquellen (Definition + Instanz-Modifier)
            // zusammenführen; der effektive Wert bleibt je Originalschlüssel
            // ein eigener Beitrag, normalisiert wird nur der Vergleich.
            for key in def
                .resistances
                .keys()
                .chain(inst.modifiers.resistance_modifiers.keys())
            {
                *resistances
                    .entry(key.trim().to_ascii_lowercase())
                    .or_insert(0.0) += inst.effective_resistance(def, key);
            }
            // §23.2: SkillDefense liefern die Definitions-Spalten (bewusst
            // keine Instanz-Modifier); negative Werte hätte validate() nicht
            // durchgelassen, die Summen sind damit nicht-negativ.
            skill_shield += i64::from(def.skill_defense_shield);
            skill_magic += i64::from(def.skill_defense_magic);
            // §23.3: gezählt wird, was Werte liefert — dieselbe Bedingung.
            if let Some(set_key) = &def.set_key {
                *set_counts.entry(set_key.clone()).or_insert(0) += 1;
            }
            if def.category == ItemCategory::Weapon {
                match slot {
                    EquipSlot::MainHand => main_hand = Some((def, inst)),
                    EquipSlot::RangedWeapon => ranged = Some((def, inst)),
                    _ => {}
                }
            }
        }
        // §23.3: kumulative Stufen je Set (Sortierung aufsteigend, BTreeMap
        // über set_keys — deterministisch unabhängig von der Ladezeitachse).
        for (set_key, count) in &set_counts {
            for bonus in sets.active(set_key, *count) {
                armor_sum += bonus.armor as f64;
                for (i, key) in ATTRIBUTES.iter().enumerate() {
                    bonus_sums[i] += bonus.attributes.get(*key).copied().unwrap_or(0.0);
                }
                for (k, v) in &bonus.resistances {
                    *resistances.entry(k.clone()).or_insert(0.0) += v;
                }
                skill_shield += bonus.skill_shield;
                skill_magic += bonus.skill_magic;
            }
        }
        let bonuses = AttributeBonuses {
            strength: bonus_sums[0].round() as i32,
            constitution: bonus_sums[1].round() as i32,
            dexterity: bonus_sums[2].round() as i32,
            intelligence: bonus_sums[3].round() as i32,
            wisdom: bonus_sums[4].round() as i32,
            luck: bonus_sums[5].round() as i32,
            endurance: bonus_sums[6].round() as i32,
        };
        // A1: der Filter above lässt je höchstens eine Waffenlast zu —
        // `or` ist nur noch Determinismus-Fallback, keine Regel mehr.
        let weapon = main_hand.or(ranged);
        let (weapon_damage, weapon_duration_ms, weapon_range) = match weapon {
            Some((def, inst)) => (
                // base_damage NULL = die Waffe steuert keinen Grundschaden
                // bei → unbewaffnet-Fallback aus CombatCfg.
                def.base_damage
                    .map(|_| inst.effective_damage(def).round() as i32),
                def.duration_ms.filter(|d| *d > 0).map(|d| d as u64),
                def.range.filter(|r| *r > 0.0),
            ),
            None => (None, None, None),
        };
        EquipCombatStats {
            attrs: player.attributes.effective(&bonuses),
            armor: (player.armor as f64 + armor_sum).max(0.0).round() as i32,
            weapon_damage,
            weapon_duration_ms,
            weapon_range,
            resistances,
            skill_defense: SkillDefense {
                shield_points: u32::try_from(skill_shield.max(0)).unwrap_or(u32::MAX),
                magic_points: u32::try_from(skill_magic.max(0)).unwrap_or(u32::MAX),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{BindingState, ItemModifiers};
    use crate::world::Player;
    use std::time::Instant;
    use tokio::sync::mpsc;

    /// Minimal-Player (Literal wie combat/mod.rs-Tests; `tx` braucht ein
    /// eigenes Kanalende, das hier ungenutzt verwaisen darf).
    fn test_player() -> Player {
        let (tx, _rx) = mpsc::unbounded_channel();
        Player {
            id: "p1".into(),
            name: "p1".into(),
            x: 0.0,
            y: 0.0,
            face: 0.0,
            ping_ms: 0,
            zone_id: 0,
            hp: 100,
            max_hp: 100,
            lang: "de".into(),
            account_id: 0,
            session_id: String::new(),
            entities: Default::default(),
            last_activity: Instant::now(),
            tx,
            char_class: "Krieger".into(),
            appearance: Default::default(),
            class: crate::class::ClassStatus::from_db_name("Krieger"),
            faction_transition: false,
            level: 1,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 0,
            idia: 0,
            armor: 0,
            weapon_skill: 1,
            combat: None,
            last_strike: None,
            mana: 50,
            max_mana: 50,
            effects: Vec::new(),
            cooldowns: Default::default(),
            active_cast: None,
            learned_abilities: Default::default(),
            sitting: false,
            attributes: Default::default(),
            max_hp_base: 100,
            max_mana_base: 50,
            hp_regen_bonus: 0.0,
            mana_regen_bonus: 0.0,
            hp_regen_carry: 0.0,
            mana_regen_carry: 0.0,
            inventory: Default::default(),
            quests: Default::default(),
            dirty: Default::default(),
            persist_generation: 0,
            persist_revision: 0,
        }
    }

    fn weapon_def(id: &str, subtype: &str, handling: &str) -> ItemDefinition {
        let mut def = ItemDefinition::new(id, id, ItemCategory::Weapon);
        def.equip_subtype = Some(subtype.to_string());
        def.handling = Some(handling.to_string());
        def
    }

    fn armor_def(id: &str, subtype: &str, handling: &str) -> ItemDefinition {
        let mut def = ItemDefinition::new(id, id, ItemCategory::Armor);
        def.equip_subtype = Some(subtype.to_string());
        def.handling = Some(handling.to_string());
        def
    }

    fn inst(item_id: &str, uuid: &str) -> ItemInstance {
        ItemInstance {
            item_uuid: uuid.to_string(),
            item_id: item_id.to_string(),
            count: 1,
            durability_current: None,
            durability_max: None,
            binding: BindingState::Tradeable,
            creator_id: None,
            modifiers: ItemModifiers::default(),
        }
    }

    #[test]
    fn leer_equipment_liefert_nur_basis_und_keine_waffe() {
        let p = test_player();
        let s = EquipCombatStats::from_player(&p, &HashMap::new(), &SetBonuses::default());
        assert_eq!(s.weapon_damage, None);
        assert_eq!(s.weapon_duration_ms, None);
        assert_eq!(s.weapon_range, None);
        assert_eq!(s.armor, p.armor);
        assert_eq!(s.attrs.strength, p.attributes.strength);
    }

    #[test]
    fn waffe_liefert_schaden_intervall_reichweite_mit_modifikator() {
        let mut def = weapon_def("schw", "sword", "one_handed");
        def.base_damage = Some(12.0);
        def.duration_ms = Some(1500);
        def.range = Some(3.0);
        let defs: HashMap<String, ItemDefinition> =
            [(def.item_id.clone(), def)].into_iter().collect();
        let mut p = test_player();
        let mut i = inst("schw", "u1");
        i.modifiers = ItemModifiers {
            damage_modifier: 3.0,
            ..Default::default()
        };
        p.inventory.equipped.insert(EquipSlot::MainHand, i);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, Some(15), "Grundschaden + Modifikator");
        assert_eq!(s.weapon_duration_ms, Some(1500));
        assert_eq!(s.weapon_range, Some(3.0));
    }

    #[test]
    fn waffe_ohne_base_damage_ist_unbewaffnet() {
        let def = weapon_def("stab", "staff", "two_handed"); // base_damage NULL
        let defs: HashMap<String, ItemDefinition> =
            [(def.item_id.clone(), def)].into_iter().collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("stab", "u1"));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, None, "cfg-Fallback, kein erfundener Wert");
    }

    #[test]
    fn hauptwaffe_fuehrt_ohne_gespeicherte_referenz() {
        let mut bogen = weapon_def("bogen", "bow", "ranged");
        bogen.base_damage = Some(30.0);
        bogen.duration_ms = Some(500);
        let mut schw = weapon_def("schw", "sword", "one_handed");
        schw.base_damage = Some(9.0);
        let defs: HashMap<String, ItemDefinition> =
            [(bogen.item_id.clone(), bogen), (schw.item_id.clone(), schw)]
                .into_iter()
                .collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::RangedWeapon, inst("bogen", "ub"));
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("schw", "u1"));
        // Nie gesetzte Referenz ⇒ sicherer Standard „Hauptwaffe, sonst
        // keine Last" (§10.2) — der Bogen mit den höheren Werte wirkt nicht.
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, Some(9));
        assert_eq!(s.weapon_duration_ms, None);
    }

    #[test]
    fn distanzlast_ohne_wechsel_ist_nicht_gefuehrt() {
        let mut bogen = weapon_def("bogen", "bow", "ranged");
        bogen.base_damage = Some(22.0);
        let defs: HashMap<String, ItemDefinition> =
            [(bogen.item_id.clone(), bogen)].into_iter().collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::RangedWeapon, inst("bogen", "ub"));
        // §10.2: ohne Hauptwaffe und ohne gespeicherte Referenz greift
        // „sonst keine Last" — der Bogen wirkt erst nach Wechselabsicht.
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, None, "Bogen allein ist nicht automatisch geführt");
    }

    #[test]
    fn ausdrueckliche_distanzlast_wirkt() {
        let mut bogen = weapon_def("bogen", "bow", "ranged");
        bogen.base_damage = Some(22.0);
        let defs: HashMap<String, ItemDefinition> =
            [(bogen.item_id.clone(), bogen)].into_iter().collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::RangedWeapon, inst("bogen", "ub"));
        p.inventory.handled_load = Some(HandledLoad::Ranged);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, Some(22));
    }

    #[test]
    fn rustung_und_schild_erhoehen_panzerung() {
        let mut brust = armor_def("brust", "chest", "none");
        brust.armor_value = Some(40.0);
        let mut schild = armor_def("schild", "shield", "off_hand");
        schild.armor_value = Some(25.0);
        // Der Schild gehört zur Hauptwaffenlast (§10.1) — ohne nutzbare
        // Hauptwaffe ist keine Last aktiv und der Schild wirkt nicht mit.
        let schw = weapon_def("schw", "sword", "one_handed");
        let defs: HashMap<String, ItemDefinition> = [
            (brust.item_id.clone(), brust),
            (schild.item_id.clone(), schild),
            (schw.item_id.clone(), schw),
        ]
        .into_iter()
        .collect();
        let mut p = test_player();
        p.armor = 10; // characters.combat_armor bleibt Basis
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("brust", "uc"));
        p.inventory
            .equipped
            .insert(EquipSlot::OffHand, inst("schild", "us"));
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("schw", "u1"));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.armor, 75);
    }

    #[test]
    fn invariante_bogen_schild_nie_gleichzeitig() {
        // §3/§10.2: bei geführter Distanzlast scheidet der Schild vollständig
        // aus — kein Bogen+Schild-Dauer-Duo, kein Rüstungspuschen.
        let mut bogen = weapon_def("bogen", "bow", "ranged");
        bogen.base_damage = Some(22.0);
        let mut schw = weapon_def("schw", "sword", "one_handed");
        schw.base_damage = Some(9.0);
        let mut schild = armor_def("schild", "shield", "off_hand");
        schild.armor_value = Some(25.0);
        let mut brust = armor_def("brust", "chest", "none");
        brust.armor_value = Some(40.0);
        let defs: HashMap<String, ItemDefinition> = [
            (bogen.item_id.clone(), bogen),
            (schw.item_id.clone(), schw),
            (schild.item_id.clone(), schild),
            (brust.item_id.clone(), brust),
        ]
        .into_iter()
        .collect();
        let mut p = test_player();
        p.armor = 10;
        p.inventory
            .equipped
            .insert(EquipSlot::RangedWeapon, inst("bogen", "ub"));
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("schw", "u1"));
        p.inventory
            .equipped
            .insert(EquipSlot::OffHand, inst("schild", "us"));
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("brust", "uc"));
        p.inventory.handled_load = Some(HandledLoad::Ranged);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, Some(22), "Bogen führt");
        assert_eq!(s.armor, 50, "Körperrüstung wirkt, Schild nicht");
    }

    #[test]
    fn wechsel_cooldown_schliest_erst_nach_zwei_sekunden() {
        // Laufender Cooldown (§10.2 Schritt 1): keine Last wirkt — Waffe und
        // Schild fallen weg, Körperrüstung bleibt, Waffenwerte auf Fallback.
        let mut schw = weapon_def("schw", "sword", "one_handed");
        schw.base_damage = Some(9.0);
        let mut schild = armor_def("schild", "shield", "off_hand");
        schild.armor_value = Some(25.0);
        let defs: HashMap<String, ItemDefinition> =
            [(schw.item_id.clone(), schw), (schild.item_id.clone(), schild)]
                .into_iter()
                .collect();
        let mut p = test_player();
        p.armor = 10;
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("schw", "u1"));
        p.inventory
            .equipped
            .insert(EquipSlot::OffHand, inst("schild", "us"));
        p.inventory.handled_load = Some(HandledLoad::Main);
        p.inventory.handled_ready_at =
            Some(std::time::SystemTime::now() + std::time::Duration::from_secs(2));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, None, "neue Last erst nach 2 s wirksam");
        assert_eq!(s.armor, 10, "Schild der wechselnden Last sofort inaktiv");
        // Abgelaufener Stichtag gibt die Last wieder frei.
        p.inventory.handled_ready_at =
            Some(std::time::SystemTime::now() - std::time::Duration::from_millis(1));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, Some(9));
        assert_eq!(s.armor, 35);
    }

    #[test]
    fn ausdruecklich_abgelegt_laesst_die_hauptwaffe_ruhen() {
        let mut schw = weapon_def("schw", "sword", "one_handed");
        schw.base_damage = Some(9.0);
        let defs: HashMap<String, ItemDefinition> =
            [(schw.item_id.clone(), schw)].into_iter().collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("schw", "u1"));
        p.inventory.handled_load = Some(HandledLoad::Empty);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, None, "empty bis zum ausdrücklichen Wechsel");
    }

    #[test]
    fn ungueltige_referenz_faellt_auf_hauptwaffe_zurueck() {
        // Referenz `ranged`, aber kein Bogen mehr geführt (§10.2 Schritt 3):
        // sicherer Standard Hauptwaffe, sonst keine Last.
        let mut schw = weapon_def("schw", "sword", "one_handed");
        schw.base_damage = Some(9.0);
        let defs: HashMap<String, ItemDefinition> =
            [(schw.item_id.clone(), schw)].into_iter().collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::MainHand, inst("schw", "u1"));
        p.inventory.handled_load = Some(HandledLoad::Ranged);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.weapon_damage, Some(9));
    }

    #[test]
    fn defekte_ausruestung_scheidet_aus() {
        let mut brust = armor_def("brust", "chest", "none");
        brust.armor_value = Some(40.0);
        let defs: HashMap<String, ItemDefinition> =
            [(brust.item_id.clone(), brust)].into_iter().collect();
        let mut p = test_player();
        let mut i = inst("brust", "uc");
        i.durability_current = Some(0);
        i.durability_max = Some(50);
        p.inventory.equipped.insert(EquipSlot::Chest, i);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.armor, 0, "defekt wirkt nicht (stats_active)");
    }

    #[test]
    fn attributboni_wirken_auf_effektive_attribute() {
        let mut brust = armor_def("brust", "chest", "none");
        brust.attribute_bonuses.insert("strength".to_string(), 4.0);
        brust.attribute_bonuses.insert("luck".to_string(), 2.0);
        let defs: HashMap<String, ItemDefinition> =
            [(brust.item_id.clone(), brust)].into_iter().collect();
        let mut p = test_player();
        p.attributes.strength = 30;
        p.attributes.luck = 10;
        p.attributes.constitution = 0;
        let mut i = inst("brust", "uc");
        i.modifiers = ItemModifiers {
            attribute_modifiers: [("strength".to_string(), 1.5)].into_iter().collect(),
            ..Default::default()
        };
        p.inventory.equipped.insert(EquipSlot::Chest, i);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.attrs.strength, 36, "4 (def) + 1,5 (mod) → +6 gerundet");
        assert_eq!(s.attrs.luck, 12);
        assert_eq!(s.attrs.constitution, 0);
    }

    #[test]
    fn negative_bonussummen_klemmen_auf_null() {
        let mut brust = armor_def("amulett_fluch", "chest", "none");
        brust
            .attribute_bonuses
            .insert("endurance".to_string(), -10.0);
        let defs: HashMap<String, ItemDefinition> =
            [(brust.item_id.clone(), brust)].into_iter().collect();
        let mut p = test_player();
        p.attributes.endurance = 3;
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("amulett_fluch", "uc"));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.attrs.endurance, 0, "geklemt wie bei Verteilung");
    }

    #[test]
    fn fehlende_definition_ignoriert() {
        let mut p = test_player();
        p.armor = 5;
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("galt_frueher", "u9"));
        let s = EquipCombatStats::from_player(&p, &HashMap::new(), &SetBonuses::default());
        assert_eq!(s.armor, 5);
        assert_eq!(s.weapon_damage, None);
    }

    // ── L5: Widerstände, SkillDefense, Set-Boni (Kampfsystem.md §23) ────────

    #[test]
    fn widerstaende_sammeln_normalisiert_aus_definition_und_instanz() {
        // §23.1: Definition + Instanz-Modifier fließen zusammen; Schlüssel
        // werden normalisiert („Fire" und „fire" sind derselbe Schlüssel).
        let mut def = armor_def("panzer", "chest", "none");
        def.resistances.insert("Fire".into(), 10.0);
        def.resistances.insert("frost".into(), 20.0);
        let defs: HashMap<String, ItemDefinition> =
            [(def.item_id.clone(), def)].into_iter().collect();
        let mut p = test_player();
        let mut i = inst("panzer", "u1");
        i.modifiers.resistance_modifiers.insert("fire".into(), 5.0);
        p.inventory.equipped.insert(EquipSlot::Chest, i);
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.resistances.get("fire"), Some(&15.0));
        assert_eq!(s.resistances.get("frost"), Some(&20.0));
        assert_eq!(
            s.resistances.len(),
            2,
            "keine Doppelkontakte je Normalschlüssel"
        );
    }

    #[test]
    fn skill_defense_addiert_ueber_wirkende_gegenstaende() {
        // §23.2: alle wirkenden Gegenstände mit Werten liefern, ohne
        // Slot-Whitelist; Summen speisen die §7-Formel.
        let mut brust = armor_def("brust", "chest", "none");
        brust.skill_defense_shield = 3;
        brust.skill_defense_magic = 2;
        let mut helm = armor_def("helm", "helm", "none");
        helm.skill_defense_shield = 1;
        helm.skill_defense_magic = 1;
        let defs: HashMap<String, ItemDefinition> =
            [("brust".to_string(), brust), ("helm".to_string(), helm)]
                .into_iter()
                .collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("brust", "u1"));
        p.inventory
            .equipped
            .insert(EquipSlot::Head, inst("helm", "u2"));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.skill_defense.shield_points, 4);
        assert_eq!(s.skill_defense.magic_points, 3);
    }

    fn wolf_boni() -> SetBonuses {
        // Stufen bewusst rückwärts (4 vor 2) und gemischt Groß-/Kleinschreibung:
        // Sortierung und Normalisierung sind Teil der Regel (§23.3).
        let rows = vec![
            ("Wolf".to_string(), 4i16, r#"{"armor": 7}"#.to_string()),
            (
                "wolf".to_string(),
                2i16,
                r#"{"armor": 5, "attributes": {"strength": 2}, "resistances": {"Fire": 10}, "skill_defense": {"shield": 1, "magic": 2}}"#
                    .to_string(),
            ),
        ];
        let (sets, warnings) = SetBonuses::from_rows(rows);
        assert!(warnings.is_empty(), "erwartete keine Warnung: {warnings:?}");
        sets
    }

    fn setz_ruestung(id: &str, subtype: &str, set_key: &str) -> ItemDefinition {
        let mut def = armor_def(id, subtype, "none");
        def.set_key = Some(set_key.to_string());
        def
    }

    #[test]
    fn set_boni_wirken_ab_stueckzahl_und_kumulativ() {
        let a = setz_ruestung("k_a", "chest", "wolf");
        let b = setz_ruestung("k_b", "legs", "wolf"); // die Loader-Normalisierung erprobt wolf_boni
        let c = setz_ruestung("k_c", "feet", "wolf");
        let d = setz_ruestung("k_d", "hands", "wolf");
        let defs: HashMap<String, ItemDefinition> = [
            ("k_a", a.clone()),
            ("k_b", b.clone()),
            ("k_c", c.clone()),
            ("k_d", d.clone()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let sets = wolf_boni();

        // Ein Teil: keine Stufe erreicht — verhält sich wie vor L5.
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("k_a", "u1"));
        let s = EquipCombatStats::from_player(&p, &defs, &sets);
        assert_eq!(s.armor, p.armor);
        assert!(s.resistances.is_empty());
        assert_eq!(s.skill_defense.shield_points, 0);

        // Zwei Teile: nur Stufe 2 wirkt.
        p.inventory
            .equipped
            .insert(EquipSlot::Legs, inst("k_b", "u2"));
        let s = EquipCombatStats::from_player(&p, &defs, &sets);
        assert_eq!(s.armor, p.armor + 5);
        assert_eq!(s.attrs.strength, p.attributes.strength + 2);
        assert_eq!(s.resistances.get("fire"), Some(&10.0));
        assert_eq!(s.skill_defense.shield_points, 1);
        assert_eq!(s.skill_defense.magic_points, 2);

        // Vier Teile: Stufen 2 und 4 kumulativ (Rüstung 5 + 7).
        p.inventory
            .equipped
            .insert(EquipSlot::Feet, inst("k_c", "u3"));
        p.inventory
            .equipped
            .insert(EquipSlot::Hands, inst("k_d", "u4"));
        let s = EquipCombatStats::from_player(&p, &defs, &sets);
        assert_eq!(s.armor, p.armor + 12);
    }

    #[test]
    fn set_zaehlt_nur_gegeneiste_mit_geladener_definition() {
        // Fail-closed wie im Rest: ohne Definitionseintrag liefert der
        // Gegenstand keine Werte — und zählt damit auch nicht als Set-Teil.
        let mut a = setz_ruestung("k_a", "chest", "wolf");
        a.armor_value = Some(4.0);
        let defs: HashMap<String, ItemDefinition> = [(a.item_id.clone(), a)].into_iter().collect();
        let sets = wolf_boni();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("k_a", "u1"));
        p.inventory
            .equipped
            .insert(EquipSlot::Legs, inst("k_unbekannt", "u2"));
        let s = EquipCombatStats::from_player(&p, &defs, &sets);
        assert_eq!(s.armor, p.armor + 4, "nur die geladene Rüstung wirkt");
        assert!(s.resistances.is_empty(), "Stufe 2 nie erreicht");
    }

    #[test]
    fn setbonuses_from_rows_scheidet_ungueltiges_fail_closed_aus() {
        let rows = vec![
            ("wolf".to_string(), 2i16, r#"{"armor": 5}"#.to_string()),
            ("wolf".to_string(), 2i16, r#"{"armor": 9}"#.to_string()),
            ("rotzahn".to_string(), 1i16, r#"{"armor": 5}"#.to_string()),
            ("barghest".to_string(), 9i16, r#"{}"#.to_string()),
            ("schlüssel".to_string(), 2i16, r#"{}"#.to_string()),
            ("direwolf".to_string(), 2i16, "kein json".to_string()),
            ("shadow".to_string(), 2i16, r#"{"armor": -1}"#.to_string()),
            ("fenrir".to_string(), 2i16, r#"{"zucker": 1}"#.to_string()),
            (
                "grim".to_string(),
                2i16,
                r#"{"attributes": {"moxie": 1}}"#.to_string(),
            ),
            (
                "nacht".to_string(),
                3i16,
                r#"{"resistances": {"a b": 1}}"#.to_string(),
            ),
        ];
        let (sets, warnings) = SetBonuses::from_rows(rows);
        // Nur die erste wolf-Stufe überlebt; jede andere Zeile warnt.
        assert_eq!(sets.stage_count(), 1);
        assert_eq!(
            warnings.len(),
            9,
            "eine Warnung je Verwerfung: {warnings:?}"
        );
        assert_eq!(sets.active("wolf", 2).count(), 1);
    }

    #[test]
    fn ohne_setzeilen_ist_die_pipeline_wie_vor_l5() {
        // Bestandsinvariante: leere Registry ⇒ Resistances/SkillDefense nur
        // aus den eigenen Item-Feldern, Rüstung ohne Set-Anteil.
        let mut def = armor_def("panzer", "chest", "none");
        def.armor_value = Some(6.0);
        let defs: HashMap<String, ItemDefinition> =
            [(def.item_id.clone(), def)].into_iter().collect();
        let mut p = test_player();
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("panzer", "u1"));
        let s = EquipCombatStats::from_player(&p, &defs, &SetBonuses::default());
        assert_eq!(s.armor, p.armor + 6);
        assert!(s.resistances.is_empty());
        assert_eq!(s.skill_defense.shield_points, 0);
        assert_eq!(s.skill_defense.magic_points, 0);
    }
}
