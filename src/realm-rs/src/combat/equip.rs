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
// pro Treffer aus Inventar + `world.item_definitions`. SkillDefense und
// Resistances bleiben bewusst außerhalb (kein spezifiziertes Feld bzw. kein
// Verbraucher — §9.4, Grundsatz „kein erfundener Datenpfad").
use std::collections::HashMap;

use crate::attributes::{AttributeBonuses, Attributes};
use crate::inventory::{EquipSlot, HandledLoad, InventoryState};
use crate::item::{ItemCategory, ItemDefinition, ItemInstance, ATTRIBUTES};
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

/// Aus Equipment + Definitionen abgeleitete Kampfswerte eines Spielers.
#[derive(Debug, Clone)]
pub struct EquipCombatStats {
    /// Basisattribute + Ausrüstungsboni (über `Attributes::effective`,
    /// negative Endergebnisse auf 0 geklemmt).
    pub attrs: Attributes,
    /// `characters.combat_armor` + Σ effektiver `armor_value` der aktiven
    /// Ausrüstung (mindestens 0).
    pub armor: i32,
    /// Grundschaden der geführten Waffe (`base_damage` + Modifikator);
    /// `None` = unbewaffnet oder Waffe ohne Grundschaden → cfg-Fallback.
    pub weapon_damage: Option<i32>,
    /// Angriffs-Intervall der geführten Waffe (ms); `None` → cfg-Fallback.
    pub weapon_duration_ms: Option<u64>,
    /// Reichweite der geführten Waffe in Kacheln; `None` → cfg-Fallback.
    pub weapon_range: Option<f64>,
}

impl EquipCombatStats {
    /// Leitet die Kampfswerte her. Iteration über das `BTreeMap` der
    /// ausgerüsteten Gegenstände (Slot-Reihenfolge, deterministisch);
    /// Definitionen ohne Loader-Eintrag scheiden aus (fail-closed wie im
    /// Rest des Kampfkerns).
    pub fn from_player(player: &Player, defs: &HashMap<String, ItemDefinition>) -> Self {
        // A1 (§10.2): ein Resolutionsschritt entscheidet, welche Last wirkt.
        let now = std::time::SystemTime::now();
        let active = active_handled(&player.inventory, defs, now);
        // f64-Summen je Attribut (ATTRIBUTES-Reihenfolge), Rundung am Ende.
        let mut bonus_sums = [0.0_f64; 7];
        let mut armor_sum = 0.0_f64;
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
            if def.category == ItemCategory::Weapon {
                match slot {
                    EquipSlot::MainHand => main_hand = Some((def, inst)),
                    EquipSlot::RangedWeapon => ranged = Some((def, inst)),
                    _ => {}
                }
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
        let s = EquipCombatStats::from_player(&p, &HashMap::new());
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
        assert_eq!(s.weapon_damage, None, "neue Last erst nach 2 s wirksam");
        assert_eq!(s.armor, 10, "Schild der wechselnden Last sofort inaktiv");
        // Abgelaufener Stichtag gibt die Last wieder frei.
        p.inventory.handled_ready_at =
            Some(std::time::SystemTime::now() - std::time::Duration::from_millis(1));
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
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
        let s = EquipCombatStats::from_player(&p, &defs);
        assert_eq!(s.attrs.endurance, 0, "geklemt wie bei Verteilung");
    }

    #[test]
    fn fehlende_definition_ignoriert() {
        let mut p = test_player();
        p.armor = 5;
        p.inventory
            .equipped
            .insert(EquipSlot::Chest, inst("galt_frueher", "u9"));
        let s = EquipCombatStats::from_player(&p, &HashMap::new());
        assert_eq!(s.armor, 5);
        assert_eq!(s.weapon_damage, None);
    }
}
