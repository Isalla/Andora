// combat — Combat V1 (vertikaler Schnitt), Realm-autoritativ.
// Umgesetzt nach docs/Kampfsystem.md (§§1–7, 17): klassisches Targeting,
// manuell gestarteter/beendeter Auto-Grundangriff, Waffen-Duration,
// physische Trefferauflösung (Miss/Dodge/Parry/Block/Normal/Crit),
// Waffenschaden, Rüstungsreduktion mit Klassen-Caps.
//
// Alle Zahlenwerte sind VORLÄUFIGE Balancingwerte aus config.env
// (CombatCfg) und werden anhand späterer Praxistests angepasst.
// Die Trefferentscheidung ist eine reine Funktion mit injizierbarem,
// reproduzierbarem RNG — damit in Tests deterministisch testbar.
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use crate::config::{CombatCfg, LootCfg};
use crate::group::GroupManager;
use crate::progression::ProgressionCfg;
use crate::protocol::{s2c, Frame};
use crate::world::World;

pub mod ability;
pub mod aoe;
pub mod cooldowns;
pub mod effects;
pub mod equip;
pub mod events;
pub mod targeting;

/// Ergebnis einer physischen Trefferauflösung (docs/Kampfsystem.md §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitResult {
    Miss,
    Dodge,
    Parry,
    Block,
    Normal,
    Critical,
}

impl HitResult {
    /// Kompakter Schlüssel fürs Drahtformat (s2c::DAMAGE "hit"-Feld).
    pub fn key(&self) -> &'static str {
        match self {
            HitResult::Miss => "miss",
            HitResult::Dodge => "dodge",
            HitResult::Parry => "parry",
            HitResult::Block => "block",
            HitResult::Normal => "normal",
            HitResult::Critical => "crit",
        }
    }
}

/// Injektierbarer Zufallsgenerator (Traits erlauben Scripted/Seed-RNG).
pub trait CombatRng {
    /// Gleichverteilt in [0,1).
    fn next(&mut self) -> f64;
}

/// Deterministischer SplitMix64 (reproduzierbar; Produktion pro Start geseedet).
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Seed aus Systemzeit (kein fester Start, damit Kämpfe nicht über
    /// Neustarts hinweg vorhersagbar identisch sind).
    pub fn time_seed() -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
    }
}

impl CombatRng for SplitMix64 {
    fn next(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Rüstungs-Cap je Klasse (docs/Kampfsystem.md §7): Tank 50 %, Magier 20 %,
/// Sonstige (vorläufig) 30 %. Klassennamen aus dem DB-Attribut char_class;
/// legacy-Werte (Warrior/Mage) und deutsche Klassennamen werden erkannt.
pub fn class_cap(cfg: &CombatCfg, class: &str) -> u32 {
    let c = class.trim().to_lowercase();
    const TANK: &[&str] = &["krieger", "paladin", "kämpfer", "kampfer", "warrior"];
    const MAGE: &[&str] = &["magier", "hexer", "mentalist", "mage"];
    if TANK.contains(&c.as_str()) {
        cfg.armor_cap_tank
    } else if MAGE.contains(&c.as_str()) {
        cfg.armor_cap_mage
    } else {
        cfg.armor_cap_default
    }
}

/// Prozentuale physische Schadensreduktion aus Rüstung (vorläufig linear:
/// `armor_pct_per_point` Prozent je Rüstungspunkt, gedeckelt auf das
/// Klassen-Cap). Reine Funktion, testbar.
pub fn armor_reduction_pct(cfg: &CombatCfg, armor: i32, class_cap: u32) -> u32 {
    if armor <= 0 {
        return 0;
    }
    let raw = (armor as u32).saturating_mul(cfg.armor_pct_per_point);
    raw.min(class_cap)
}

// === Schadensreduktion durch Attribute und Fertigkeiten (A2) ===
// Zweite, von der Rüstung unabhängige Reduktionsschicht (Regelstelle
// docs/Kampfsystem.md §7): wirkt multiplikativ auf den nach Rüstungsreduktion
// verbleibenden Schaden und hat eigene Caps (physisch 50 %, magisch 15 %),
// unabhängig von den Klassen-Caps der Rüstungsschicht.

/// Schadensart für die Reduktionsschichten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DamageType {
    Physical,
    Magical,
}

/// Fertigkeitpunkte für die defensive Reduktion (Kampfsystem.md §4: Schilde
/// bzw. magische Fertigkeiten). Injizierbarer Input: die Kampfskill-Progression
/// (§4) ist noch nicht implementiert; seit L5 führt die Ausrüstung diese
/// Werte autoritativ (`item_definitions.skill_defense_*`, `Kampfsystem.md`
/// §23.2, geliefert über `equip::EquipCombatStats::skill_defense`). Die
/// Formel bleibt rein und vollständig getestet; ohne ausrüstende Werte
/// liefern die Aufrufer 0 (Bestandsverhalten).
#[derive(Debug, Clone, Copy, Default)]
pub struct SkillDefense {
    pub shield_points: u32,
    pub magic_points: u32,
}

/// Reine Funktion: Attribut-/Skill-Reduktion als Anteil (0.0..=Cap).
/// Reihenfolge gemäß Auftrag: Attributs-Grundwert → Ausdauer multiplikativ →
/// Fertigkeitpunkte additiv → Cap.
pub fn attribute_skill_reduction(
    attrs: &crate::attributes::Attributes,
    defense: SkillDefense,
    kind: DamageType,
) -> f64 {
    use crate::attributes as a;
    let base = match kind {
        DamageType::Physical => {
            attrs.strength.max(0) as f64 * a::PHYS_RED_PERMILLE_PER_STRENGTH / 1000.0
        }
        DamageType::Magical => {
            attrs.intelligence.max(0) as f64 * a::MAGIC_RED_PERMILLE_PER_INTELLIGENCE / 1000.0
        }
    };
    let endurance_mult =
        1.0 + attrs.endurance.max(0) as f64 * a::DEFENSE_RED_ENDURANCE_PERMILLE_PER_POINT / 1000.0;
    let skill_add = match kind {
        DamageType::Physical => {
            defense.shield_points as f64 * a::SHIELD_RED_PERMILLE_PER_POINT / 1000.0
        }
        DamageType::Magical => {
            defense.magic_points as f64 * a::MAGIC_SKILL_RED_PERMILLE_PER_POINT / 1000.0
        }
    };
    let cap = match kind {
        DamageType::Physical => a::DEFENSE_RED_CAP_PHYSICAL_PERCENT,
        DamageType::Magical => a::DEFENSE_RED_CAP_MAGIC_PERCENT,
    } / 100.0;
    (base * endurance_mult + skill_add).clamp(0.0, cap)
}

/// Wendet eine Reduktion (Anteil, bereits gecappt) serverautoritativ auf den
/// berechneten Schaden an: Rundung, nie unter 0.
pub fn apply_reduction(dmg: i32, reduction: f64) -> i32 {
    (dmg as f64 * (1.0 - reduction)).round().max(0.0) as i32
}

/// Dritte, multiplikative Reduktionsschicht (docs/Kampfsystem.md §23.1):
/// Ausrüstungs-Widerstand gegen den Element-Schlüssel eines magischen
/// Direktschadens. `resistances` trägt normalisierte Schlüssel
/// (`equip::EquipCombatStats`), `element` ist der normalisierte Tag der
/// Fähigkeitsdefinition (`` = kein Elementschaden → Reduktion 0). Der
/// Prozentwert der Summe wird am Unterhalb-Boden 0 (negative Widerstände
/// erhöhen den Schaden nicht) und am Cap `ELEMENTAL_RED_CAP_PERCENT`
/// begrenzt — eigenes Cap, unabhängig von Klassen- und §7-Caps.
pub fn elemental_reduction(
    resistances: &std::collections::BTreeMap<String, f64>,
    element: &str,
) -> f64 {
    if element.is_empty() {
        return 0.0;
    }
    let sum = resistances.get(element).copied().unwrap_or(0.0);
    let cap = crate::attributes::ELEMENTAL_RED_CAP_PERCENT / 100.0;
    (sum / 100.0).clamp(0.0, cap)
}

/// Physische Trefferauflösung (docs/Kampfsystem.md §5): reine Funktion mit
/// injizierbarem RNG. Reihenfolge: Miss → Dodge → Parry → Block → Normal/Crit.
/// Der Waffenskill reduziert die Miss-Chance (wesentlicher Bestandteil der
/// Trefferwahrscheinlichkeit, §4/§5). Block reduziert Schaden (kein volles
/// Ausweichen, §5). Rüstung reduziert den Schaden mit Klassen-Cap (§7).
#[allow(clippy::too_many_arguments)]
pub fn resolve_attack(
    cfg: &CombatCfg,
    rng: &mut dyn CombatRng,
    weapon_damage: i32,
    weapon_skill: u32,
    armor: i32,
    cap: u32,
    damage_permille: u32,
    crit_permille_bonus: u32,
) -> (HitResult, i32) {
    let base =
        (weapon_damage.max(0) as f64 * (1.0 + damage_permille as f64 / 1000.0)).round() as i32;
    let mut miss = cfg.hit_miss_permille;
    // Skill-Punkte über 1 verringern die Miss-Chance pro Punkt (vorläufig).
    let skill_bonus = weapon_skill
        .saturating_sub(1)
        .saturating_mul(cfg.skill_hit_bonus_permille);
    miss = miss.saturating_sub(skill_bonus);

    let dodge = cfg.hit_dodge_permille;
    let parry = cfg.hit_parry_permille;
    let block = cfg.hit_block_permille;
    let crit = cfg.hit_crit_permille.saturating_add(crit_permille_bonus);

    let roll = rng.next() * 1000.0;
    let result = if roll < miss as f64 {
        HitResult::Miss
    } else if roll < (miss + dodge) as f64 {
        HitResult::Dodge
    } else if roll < (miss + dodge + parry) as f64 {
        HitResult::Parry
    } else if roll < (miss + dodge + parry + block) as f64 {
        HitResult::Block
    } else if rng.next() * 1000.0 < crit as f64 {
        HitResult::Critical
    } else {
        HitResult::Normal
    };

    let dmg = match result {
        HitResult::Miss | HitResult::Dodge | HitResult::Parry => 0,
        HitResult::Block => {
            // Block reduziert Schaden, verhindert ihn nicht vollständig.
            let reduce = cfg.hit_block_reduce_percent.min(100) as i32;
            base * (100 - reduce) / 100
        }
        HitResult::Normal => base,
        HitResult::Critical => base * cfg.hit_crit_mult_percent.min(1000) as i32 / 100,
    };

    let reduction = armor_reduction_pct(cfg, armor, cap);
    let dmg = dmg * (100 - reduction as i32) / 100;
    (result, dmg.max(0))
}

/// Autoritativer Kampfzustand eines Spielers (einer pro Spieler in V1).
#[derive(Debug, Clone)]
pub struct CombatState {
    pub target_id: String,
    pub last_attack: Instant,
}

fn dist(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    (ax - bx).hypot(ay - by)
}

/// Welt-Tick des Kampfs (nach world_tick): verarbeitet alle bewaffneten
/// Auto-Angriffe. Ziel kann ein Spieler (Combat V1) oder ein NPC/Monster
/// (Combat V2) sein — ein gemeinsamer Kampfkern, keine separate Engine
/// (docs/Kampfsystem.md §21). Regeln (docs/Kampfsystem.md §§3, 7, 9, 13):
/// - Angriff läuft, solange ein gültiges, lebendes, erreichbares Ziel
///   besteht und die Waffen-Duration verstrichen ist.
/// - Außer Reichweite → Tick übersprungen, Angriff bleibt aktiv (pausiert).
/// - Ziel tot/weg → Auto-Angriff endet (auch für alle, die dasselbe Ziel
///   anvisieren). Bei 0 HP: KILL-Broadcast, HP nie unter 0.
/// - NPC-Ziele: nur wenn `attackable` und nicht in Evade/Return (§18/§20).
/// - Claim (Kampfsystem.md §2/Boss-System.md §2): erster gültiger Schaden
///   an freiem Monster verleiht den Claim; Einzelspieler → Spieler-ID,
///   Gruppenmitglied → "g:<id>" (Gruppensystem.md §8, Gruppe als Einheit).
/// - NPC-Tod: Status Dead, Respawn-Timer startet (respawn_after, §21),
///   Claim wird gelöscht; EXP (§7) wird an die aktiven Gruppenmitglieder
///   bzw. den Claim-Spieler verteilt. Loot-Tabelle wird am Sterbeort
///   als Boden-Loot gespawnt (Loot System V1; keine Tabelle → kein Loot).
/// - Quest V1 (§27.8 KILL, §27.16 Credit): der tatsächliche Einmaligkeits-
///   Übergang Alive→Dead (NOT jeder Tick with hp<=0) feeds the serverbestätigte
///   Monster-Tod into `QuestService.add_progress` for the documented Claim-/
///   positionsrecipients (group claim → active members within leader range,
///   player claim → that player, no claim → killer fallback — identical to the
///   EXP rule, §27.12: no additional Damage-/Assist-/Ownershiprule). Matching
///   is by stable Content-/Definitionskennung (`Npc.content_id`), only ACTIVE
///   quests with a matching `kill`-Objective receive delta 1; quantity/goal
///   logic is the existing `add_progress` (clamp at required). Pure RAM-
///   mutation — no DB I/O under the World lock (intermediate progress persists
///   at Quest-Checkpoints only, docs/Player_Persistenz.md §8).
/// - Sender: DAMAGE (+ hp via world_tick-STATE) und KILL an alle Sichtbaren.
pub fn combat_tick(
    world: &mut World,
    cfg: &CombatCfg,
    loot_cfg: &LootCfg,
    prog: &ProgressionCfg,
    groups: &GroupManager,
    quests: &crate::quest::QuestService,
    rng: &mut dyn CombatRng,
    now: Instant,
    wall_now: SystemTime,
    aofb: f64,
) {
    // 1) Bewaffnete Angriffe als Snapshot (vermeidet Borrow-Konflikte).
    let armed: Vec<(String, String, u32)> = world
        .players
        .values()
        .filter_map(|p| {
            p.combat
                .as_ref()
                .map(|c| (p.id.clone(), c.target_id.clone(), p.weapon_skill))
        })
        .collect();

    // tote Angreifer entwaffnen (tote greifen nicht an).
    for (aid, _, _) in &armed {
        if let Some(a) = world.players.get(aid) {
            if a.hp <= 0 {
                if let Some(a) = world.players.get_mut(aid) {
                    a.combat = None;
                }
            }
        }
    }

    /// Ziel-Art für die Ergebnisverarbeitung.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TargetKind {
        Player,
        Npc,
    }

    // 2) Je Tick auswertbar? (noch lebendiges, erreichbares Ziel, Duration
    //    abgelaufen). Ergebnis wird je Angreifer aufgezeichnet.
    let mut outcomes: Vec<(String, String, f64, f64, HitResult, i32, TargetKind)> = Vec::new();
    for (aid, tid, skill) in &armed {
        let Some(a) = world.players.get(aid) else {
            continue;
        };
        let Some(c) = a.combat.as_ref() else {
            continue;
        };
        let Some(elapsed) = now.checked_duration_since(c.last_attack) else {
            continue;
        };
        // Ausrüstungswerte des Angreifers (`Ausruestungsfuehrung.md` §9.3):
        // die geführte Waffe führt Schaden/Intervall/Reichweite, ohne Waffe
        // bleibt der CombatCfg-Fallback (unbewaffnet). Kraft/Glück wirken aus
        // den effektiven Attributen (Basis + Ausrüstungsboni).
        let astats =
            equip::EquipCombatStats::from_player(a, &world.item_definitions, &world.set_bonuses);
        let duration_ms = astats.weapon_duration_ms.unwrap_or(cfg.weapon_duration_ms);
        let range = astats.weapon_range.unwrap_or(cfg.weapon_range);
        let weapon_damage = astats.weapon_damage.unwrap_or(cfg.weapon_damage);
        let damage_permille = crate::attributes::melee_damage_permille(astats.attrs.strength);
        let crit_bonus = crate::attributes::crit_bonus_permille(astats.attrs.luck);
        if elapsed < Duration::from_millis(duration_ms) {
            continue;
        }
        if let Some(t) = world.players.get(tid) {
            if t.hp <= 0 {
                // Ziel tot → Auto-Angriff beendet.
                if let Some(a) = world.players.get_mut(aid) {
                    a.combat = None;
                }
                continue;
            }
            if dist(a.x, a.y, t.x, t.y) > range {
                continue; // außer Reichweite: pausieren, Angriff bleibt aktiv.
            }
            // Verteidigerwerte aus effektiver Ausrüstung: combat_armor +
            // getragene Rüstungswerte, Ausdauer inkl. Boni.
            let dstats = equip::EquipCombatStats::from_player(
                t,
                &world.item_definitions,
                &world.set_bonuses,
            );
            let cap = class_cap(cfg, &t.char_class);
            let effective_armor =
                crate::attributes::effective_armor(dstats.armor, dstats.attrs.endurance);
            let (result, dmg) = resolve_attack(
                cfg,
                rng,
                weapon_damage,
                *skill,
                effective_armor,
                cap,
                damage_permille,
                crit_bonus,
            );
            // A2: Reduktionsschicht Attribute/Fertigkeiten (physisch) nach der
            // Rüstungsreduktion; die Attributanteile nutzen die effektiven
            // Werte, die Fertigkeitanteile liefert seit L5 die Ausrüstung
            // (Kampfsystem.md §23.2, Kampfskill-Progression §4 folgt).
            let defense = attribute_skill_reduction(
                &dstats.attrs,
                dstats.skill_defense,
                DamageType::Physical,
            );
            let dmg = apply_reduction(dmg, defense);
            outcomes.push((
                aid.clone(),
                tid.clone(),
                a.x,
                a.y,
                result,
                dmg,
                TargetKind::Player,
            ));
        } else if let Some(n) = world.npcs.get(tid) {
            // NPC-Ziel: nur attackable + nicht in Evade/Return (§18/§20).
            if n.status != crate::npc::NpcStatus::Alive || !n.effective_attackable() {
                if let Some(a) = world.players.get_mut(aid) {
                    a.combat = None;
                }
                continue;
            }
            if dist(a.x, a.y, n.x, n.y) > range {
                continue;
            }
            // NPCs nutzen denselben Kampfkern; Rüstungs-Cap: Default
            // (NPCs haben keine Klasse; vorläufig §7). Die Attribut/Skill-
            // Reduktionsschicht (A2) greift hier bewusst nicht: Monster-/
            // Boss-Rüstung ist nicht im Scope und Monster führen kein
            // Attributeschema. Angriffswerte (Schaden/Intervall/Reichweite/
            // Kraft/Glück) stammen wie beim PvP aus Ausrüstung (§9.3).
            let cap = cfg.armor_cap_default;
            let (result, dmg) = resolve_attack(
                cfg,
                rng,
                weapon_damage,
                *skill,
                n.armor,
                cap,
                damage_permille,
                crit_bonus,
            );
            outcomes.push((
                aid.clone(),
                tid.clone(),
                a.x,
                a.y,
                result,
                dmg,
                TargetKind::Npc,
            ));
        } else {
            // Ziel weg → Auto-Angriff beendet.
            if let Some(a) = world.players.get_mut(aid) {
                a.combat = None;
            }
        }
    }

    // 3) Schaden anwenden (eigene Schleife, keine konkurrierenden Borrows).
    //    Broadcasts werden erst nach den Mutations gesammelt und versendet.
    let mut kills: Vec<(String, String)> = Vec::new();
    let mut broadcasts: Vec<(String, f64, f64, Frame)> = Vec::new();
    // Loot am Sterbeort (Loot System V1): (loot_table_id, claim, x, y).
    let mut npc_loot: Option<(Option<i64>, Option<String>, f64, f64)> = None;
    for (aid, tid, ax, ay, result, dmg, target_kind) in &outcomes {
        if let Some(a) = world.players.get_mut(aid) {
            if let Some(c) = a.combat.as_mut() {
                c.last_attack = now;
            }
            // Maßgeblich für den Angriffstakt ist der tatsächlich ausgeführte
            // Schlag, nicht eine eingegangene Absicht. Nur dieser Tick
            // schreibt den Zeitpunkt; `handle_attack` liest ihn.
            a.last_strike = Some(now);
        }
        let killed = match target_kind {
            TargetKind::Player => {
                if let Some(t) = world.players.get_mut(tid) {
                    t.hp = (t.hp - dmg).max(0);
                    // §6/§39: HP-Änderung (Schaden) → Komponente `Resources`
                    // dirty (Stufe B).
                    t.mark_dirty(crate::persist::PersistComponent::Resources);
                    // DAMAGE carries no HP (STATE does): own STATE to the
                    // owner so the HP display stays server-authoritative.
                    t.send(&crate::world::own_state_frame(&t));
                    t.hp == 0
                } else {
                    false
                }
            }
            TargetKind::Npc => {
                let was_alive = world
                    .npcs
                    .get(tid)
                    .is_some_and(|n| n.status == crate::npc::NpcStatus::Alive);
                if let Some(n) = world.npcs.get_mut(tid) {
                    if was_alive && n.status == crate::npc::NpcStatus::Alive {
                        // Claim (Kampfsystem.md §2): erster gültiger Schaden
                        // an freiem Monster. Gruppenmitglied → Gruppe als
                        // Einheit (Gruppensystem.md §8).
                        if n.claimed_by.is_none() && *dmg > 0 {
                            n.claimed_by = Some(
                                groups
                                    .group_of(aid)
                                    .map(crate::group::encode_group_claim)
                                    .unwrap_or_else(|| aid.clone()),
                            );
                        }
                        n.hp = (n.hp - dmg).max(0);
                        if n.hp == 0 {
                            // EXP (§7): Claim + Level vor dem Löschen festhalten.
                            let exp_reward = n.exp_reward;
                            let monster_level = n.level;
                            let claim = n.claimed_by.clone();
                            // Quest-Kill-Credit: stable Content-ID (never the
                            // Zufälligen Spawn-Key or the Anzeigename).
                            let content_id = n.content_id.clone();
                            // Loot am Sterbeort (Loot System V1).
                            npc_loot = Some((n.loot_table_id, claim.clone(), n.x, n.y));
                            n.status = crate::npc::NpcStatus::Dead;
                            n.target_id = None;
                            n.no_link_since = None;
                            // Respawn: Contentwert (§21) — Definition-Wert
                            // oder Default je Kategorie, scaled by the autoritative
                            // weather (docs/Weltzeit_und_Wettersystem.md §15: a
                            // Spawn-Condition; storm/fog only DELAY respawns,
                            // never instant-spawn — factor >= 1.0).
                            let respawn_ms =
                                (n.respawn_ms.max(0) as f64 * world.weather.respawn_factor())
                                    .round() as u64;
                            n.respawn_after = Some(wall_now + Duration::from_millis(respawn_ms));
                            // Monster-Tod: Claim ungültig.
                            n.claimed_by = None;
                            award_monster_exp(
                                world,
                                groups,
                                exp_reward,
                                monster_level,
                                &claim,
                                aid,
                                prog,
                            );
                            credit_quest_kill_progress(
                                world,
                                quests,
                                groups,
                                &content_id,
                                claim,
                                aid,
                            );
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
        };
        if let Some((loot_table_id, claim, lx, ly)) = npc_loot.take() {
            crate::loot::spawn_npc_loot(world, loot_table_id, &claim, lx, ly, loot_cfg, now, rng);
        }
        let hit = result.key();
        broadcasts.push((
            aid.clone(),
            *ax,
            *ay,
            Frame::new(
                0,
                s2c::DAMAGE,
                serde_json::json!({"id": tid, "amount": dmg, "from_id": aid, "hit": hit}),
            ),
        ));
        if killed {
            kills.push((aid.clone(), tid.clone()));
        }
    }
    for (aid, ax, ay, frame) in &broadcasts {
        for p in world.players.values() {
            if p.id == *aid || dist(p.x, p.y, *ax, *ay) <= aofb {
                p.send(frame);
            }
        }
    }

    // 4) Tode: KILL broadcasten; Angreifer, deren Ziel tot ist, entwaffnen &
    //    tote Spieler selbst entwaffnen.
    for (aid, tid) in &kills {
        let frame = Frame::new(
            0,
            s2c::KILL,
            serde_json::json!({"id": tid, "killer_id": aid}),
        );
        for p in world.players.values() {
            p.send(&frame);
        }
        // Combat V3: Tod → alle Effekte entfernen, Cast abbrechen,
        // nicht-persistente Cooldowns zurücksetzen (Ability-System.md §6).
        ability::on_death(world, tid, world.players.contains_key(tid));
        // Blackboard: jeder (inkl. des Killers), der dieses Ziel anvisiert,
        // beendet seinen Auto-Angriff; der Tote greift nicht weiter an.
        for p in world.players.values_mut() {
            let targets_dead = p
                .combat
                .as_ref()
                .map(|c| c.target_id == *tid)
                .unwrap_or(false);
            if targets_dead || p.id == *tid {
                p.combat = None;
            }
        }
    }
}

/// Gruppensystem V1 §7 + Progressionssystem V1 (§7 Leveldifferenz, §12
/// Rested-EXP): Monster-EXP an die Empfänger —
/// - Claim der Gruppe → aktive Mitglieder (online + in Reichweite) teilen;
/// - Claim eines Spielers → dieser erhält 100 %;
/// - Kein Claim → Killer erhält 100 % (Fallback).
///
/// Gesamt-EXP = exp_reward × Leveldifferenz-Multiplikator, wobei als
/// Berechnungslevel das höchste Level der berechtigten Empfänger zählt.
/// Anschließend gleichmäßige Teilung (deterministischer Rest,
/// split_exp_equally). Der persönliche Anteil erhält danach den Rested-Bonus
/// (max. +50 %, Poolverzehr). Empfänger, die nicht (mehr) online sind,
/// erhalten nichts. An einer Kappe wird nichts gewährt (kein Toast).
#[allow(clippy::too_many_arguments)]
fn award_monster_exp(
    world: &mut World,
    groups: &GroupManager,
    exp_reward: i64,
    monster_level: u32,
    claim: &Option<String>,
    fallback_killer: &str,
    prog: &ProgressionCfg,
) {
    let exp_reward = exp_reward.max(0);
    if exp_reward == 0 {
        return;
    }
    let recipients: Vec<String> = match claim {
        Some(c) if crate::group::is_group_claim(c) => {
            if let Some(gid) = crate::group::decode_group_claim(c) {
                let positions: HashMap<String, (f64, f64)> = world
                    .players
                    .iter()
                    .map(|(id, p)| (id.clone(), (p.x, p.y)))
                    .collect();
                groups.active_members(gid, &positions, groups.cfg.range)
            } else {
                Vec::new()
            }
        }
        Some(pid) => vec![pid.clone()],
        None => vec![fallback_killer.to_string()],
    };
    if recipients.is_empty() {
        return;
    }
    // Berechnungslevel (§7): höchstes Level der berechtigten Empfänger.
    let highest = recipients
        .iter()
        .filter_map(|pid| world.players.get(pid).map(|p| p.level))
        .max()
        .unwrap_or(1);
    let permille = crate::progression::level_diff_permille(prog, monster_level, highest);
    let total_leveled = exp_reward * i64::from(permille) / 1000;
    if total_leveled <= 0 {
        return; // 0 %-Zone bzw. Rundung auf 0: keine EXP-Gutschrift.
    }
    let amounts = crate::group::split_exp_equally(total_leveled, recipients.len());
    for (pid, amt) in recipients.iter().zip(&amounts) {
        if let Some(p) = world.players.get_mut(pid) {
            let mut progress = p.progression_state();
            let out = progress.grant_kill_exp(prog, *amt);
            let free_attr_points = progress.free_attr_points;
            p.apply_progression(progress);
            if out.plain_exp <= 0 && out.rested_bonus <= 0 && out.levels_gained == 0 {
                continue; // an der Kappe: nichts gewährt (kein Toast).
            }
            let total = out.plain_exp + out.rested_bonus;
            p.send(&Frame::new(
                0,
                s2c::GROUP_TOAST,
                serde_json::json!({"text": format!("+{total} EXP"), "kind": "exp"}),
            ));
            if out.levels_gained > 0 {
                p.send(&Frame::new(
                    0,
                    s2c::LEVELUP,
                    serde_json::json!({
                        "level": out.final_level,
                        "free_attr_points": free_attr_points
                    }),
                ));
            }
        }
    }
}

/// Quest V1 Kill-Credit (docs/Quest-System.md §27.8 „KILL: Fortschritt
/// entsteht ausschließlich aus einem vom Realm bestätigten Gegner-Tod",
/// §27.16 positionsrule): called ONLY at the actual Einmaligkeits-Übergang
/// Alive→Dead in `combat_tick` — never on subsequent hp<=0-Ticks, never from
/// a Clientbehauptung (no C2S-Questmessage exists; §27.8).
///
/// Recipients follow the EXISTING documented Claim-/positionsrules —
/// identical to `award_monster_exp` (§7/§27.16): group claim `g:<gid>` →
/// active members (online + within the 100 m leader range; a gestorbener
/// Spieler still inside the area keeps Credit, a teleported one outside gets
/// keinen); player claim → that player; no claim → killer fallback. §27.12:
/// no additional Damage-/Assist-/Ownershiprules are invented here.
///
/// For every recipient: only ACTIVE quests with a `kill`-Objective whose
/// `target` equals the stable Content-/Definitionskennung (`content_id`)
/// receive delta 1 via `QuestService.add_progress` — the existing quantity/
/// goal logic (clamp at `required`, `met` only on the new fulfillment).
/// Pure RAM-mutation: no DB I/O under the World lock (intermediate progress
/// persists at Quest-Checkpoints only, docs/Player_Persistenz.md §8).
#[allow(clippy::too_many_arguments)]
fn credit_quest_kill_progress(
    world: &mut World,
    quests: &crate::quest::QuestService,
    groups: &GroupManager,
    content_id: &str,
    claim: Option<String>,
    fallback_killer: &str,
) {
    let recipients: Vec<String> = match claim {
        Some(c) if crate::group::is_group_claim(&c) => {
            if let Some(gid) = crate::group::decode_group_claim(&c) {
                let positions: HashMap<String, (f64, f64)> = world
                    .players
                    .iter()
                    .map(|(id, p)| (id.clone(), (p.x, p.y)))
                    .collect();
                groups.active_members(gid, &positions, groups.cfg.range)
            } else {
                Vec::new()
            }
        }
        Some(pid) => vec![pid.to_string()],
        None => vec![fallback_killer.to_string()],
    };
    for pid in recipients {
        let Some(p) = world.players.get_mut(&pid) else {
            continue;
        };
        for (quest_id, state) in p.quests.iter_mut() {
            if state.state != crate::quest::QuestState::Active {
                continue;
            }
            let Some(def) = quests.find_definition(quest_id) else {
                continue;
            };
            for o in &def.objectives {
                if o.kind == crate::quest::ObjectiveType::Kill && o.target == content_id {
                    if let Err(e) = quests.add_progress(quest_id, state, o.id.as_str(), 1) {
                        log::warn!("Quest-Kill-Credit {pid}/{quest_id}: {e}");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use tokio::sync::mpsc;

    /// Scripted-RNG: liefert exakt die vorgegebenen Werte (deterministisch).
    struct ScriptedRng(VecDeque<f64>);
    impl ScriptedRng {
        fn from(v: &[f64]) -> Self {
            Self(v.iter().copied().collect())
        }
    }
    impl CombatRng for ScriptedRng {
        fn next(&mut self) -> f64 {
            self.0.pop_front().expect("scripted rng exhausted")
        }
    }

    /// Feste Wallclock für deterministische Respawn-Tests.
    fn wall() -> SystemTime {
        SystemTime::UNIX_EPOCH
    }

    fn test_cfg() -> CombatCfg {
        CombatCfg {
            weapon_skill_id: "schwerter".into(),
            weapon_damage: 100,
            weapon_duration_ms: 2000,
            weapon_range: 2.0,
            hit_miss_permille: 100,
            hit_dodge_permille: 100,
            hit_parry_permille: 50,
            hit_block_permille: 100,
            hit_crit_permille: 100,
            hit_crit_mult_percent: 150,
            hit_block_reduce_percent: 50,
            armor_pct_per_point: 2,
            armor_cap_tank: 50,
            armor_cap_mage: 20,
            armor_cap_default: 30,
            skill_hit_bonus_permille: 5,
        }
    }

    fn groups() -> GroupManager {
        GroupManager::new(crate::group::GroupCfg::default())
    }

    fn player(
        id: &str,
        hp: i32,
        class: &str,
    ) -> (crate::world::Player, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            crate::world::Player {
                id: id.into(),
                name: id.into(),
                x: 0.0,
                y: 0.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp,
                max_hp: hp,
                lang: "de".into(),
                account_id: 0,
                session_id: String::new(),
                entities: Default::default(),
                last_activity: Instant::now(),
                tx,
                char_class: class.into(),
                appearance: Default::default(),
                class: crate::class::ClassStatus::from_db_name(class),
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
                cooldowns: std::collections::BTreeMap::new(),
                active_cast: None,
                learned_abilities: std::collections::HashSet::new(),
                sitting: false,
                attributes: Default::default(),
                max_hp_base: hp,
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
            },
            rx,
        )
    }

    #[test]
    fn splitmix64_is_deterministic_and_in_unit_range() {
        let mut a = SplitMix64::new(42);
        let mut b = SplitMix64::new(42);
        let seq_a: Vec<f64> = (0..5).map(|_| a.next()).collect();
        let seq_b: Vec<f64> = (0..5).map(|_| b.next()).collect();
        assert_eq!(seq_a, seq_b);
        for v in &seq_a {
            assert!((0.0..1.0).contains(v));
        }
    }

    #[test]
    fn miss_dodge_parry_deal_no_damage() {
        let cfg = test_cfg();
        // 0.00 → miss (0..100)
        let (r, d) = resolve_attack(&cfg, &mut ScriptedRng::from(&[0.0]), 100, 1, 0, 30, 0, 0);
        assert_eq!(r, HitResult::Miss);
        assert_eq!(d, 0);
        // 0.15 → dodge (100..200)
        let (r, d) = resolve_attack(&cfg, &mut ScriptedRng::from(&[0.15]), 100, 1, 0, 30, 0, 0);
        assert_eq!(r, HitResult::Dodge);
        assert_eq!(d, 0);
        // 0.24 → parry (200..250)
        let (r, d) = resolve_attack(&cfg, &mut ScriptedRng::from(&[0.24]), 100, 1, 0, 30, 0, 0);
        assert_eq!(r, HitResult::Parry);
        assert_eq!(d, 0);
    }

    #[test]
    fn block_reduces_damage_no_full_evade() {
        let cfg = test_cfg();
        // 0.30 → block (250..350), Basis 100, Reduktion 50 %
        let (r, d) = resolve_attack(&cfg, &mut ScriptedRng::from(&[0.30]), 100, 1, 0, 30, 0, 0);
        assert_eq!(r, HitResult::Block);
        assert_eq!(d, 50);
    }

    #[test]
    fn normal_hit_full_damage_without_armor() {
        let cfg = test_cfg();
        // 0.80 trifft (nach 0..350), Krit-Wurf 0.90 → Normal.
        let (r, d) = resolve_attack(
            &cfg,
            &mut ScriptedRng::from(&[0.80, 0.90]),
            100,
            1,
            0,
            30,
            0,
            0,
        );
        assert_eq!(r, HitResult::Normal);
        assert_eq!(d, 100);
    }

    #[test]
    fn critical_hit_multiplies() {
        let cfg = test_cfg();
        let (r, d) = resolve_attack(
            &cfg,
            &mut ScriptedRng::from(&[0.80, 0.05]),
            100,
            1,
            0,
            30,
            0,
            0,
        );
        assert_eq!(r, HitResult::Critical);
        assert_eq!(d, 150);
    }

    #[test]
    fn weapon_skill_reduces_miss_chance() {
        let mut cfg = test_cfg();
        cfg.hit_dodge_permille = 0;
        cfg.hit_parry_permille = 0;
        cfg.hit_block_permille = 0;
        // 0.097 (97‰): bei Skill 1 (Miss 100) → verfehlt.
        let (r, _) = resolve_attack(&cfg, &mut ScriptedRng::from(&[0.097]), 100, 1, 0, 30, 0, 0);
        assert_eq!(r, HitResult::Miss);
        // Skill 2 → Miss 95, 0.097 trifft (Krit-Wurf 0.9 → Normal).
        let (r, _) = resolve_attack(
            &cfg,
            &mut ScriptedRng::from(&[0.097, 0.9]),
            100,
            2,
            0,
            30,
            0,
            0,
        );
        assert_eq!(r, HitResult::Normal);
    }

    #[test]
    fn armor_reduction_respects_class_cap() {
        let cfg = test_cfg();
        // Tank: 15 Rüstung → 30 % Reduktion (2 %/Pkt), ca. 70.
        let (_, d) = resolve_attack(
            &cfg,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            100,
            1,
            15,
            50,
            0,
            0,
        );
        assert_eq!(d, 70);
        // Tank: viel Rüstung → Cap 50 %.
        let (_, d) = resolve_attack(
            &cfg,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            100,
            1,
            999,
            50,
            0,
            0,
        );
        assert_eq!(d, 50);
        // Magier: 999 Rüstung → Cap 20 %.
        let (_, d) = resolve_attack(
            &cfg,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            100,
            1,
            999,
            20,
            0,
            0,
        );
        assert_eq!(d, 80);
    }

    fn armed_player(player: &mut crate::world::Player, target: &str, now: Instant) {
        player.combat = Some(CombatState {
            target_id: target.into(),
            last_attack: now - Duration::from_millis(2000),
        });
    }

    // --- Schadensreduktion durch Attribute und Fertigkeiten (A2, §7) ---

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn attrs(strength: i32, intelligence: i32, endurance: i32) -> crate::attributes::Attributes {
        crate::attributes::Attributes {
            strength,
            intelligence,
            endurance,
            ..Default::default()
        }
    }

    #[test]
    fn strength_reduces_only_physical_damage() {
        // Kraft 40 → 40 × 0,5 % = 20 % physisch; Intelligenz-Wirkung: keine.
        let a = attrs(40, 0, 0);
        let phys = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical);
        let magic = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Magical);
        assert!(approx(phys, 0.20), "physisch: {phys}");
        assert!(approx(magic, 0.0), "magisch: {magic}");
        // Umgekehrter Fall: Intelligenz 30 → 30 × 0,3 % = 9 % magisch.
        let a = attrs(0, 30, 0);
        let magic = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Magical);
        let phys = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical);
        assert!(approx(magic, 0.09), "magisch: {magic}");
        assert!(approx(phys, 0.0), "physisch: {phys}");
    }

    #[test]
    fn endurance_multiplies_the_attribute_reduction() {
        // Kraft 40 → 20 %; Ausdauer 50 → ×1,10 → 22 %.
        let a = attrs(40, 0, 50);
        let r = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical);
        assert!(approx(r, 0.22), "erwartet 0.22, bekommen {r}");
        // Reiner Ausdauer-Wert ohne Grundreduktion bleibt 0 (Multiplikator auf 0).
        let a = attrs(0, 0, 50);
        let r = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical);
        assert!(approx(r, 0.0), "erwartet 0.0, bekommen {r}");
    }

    #[test]
    fn skill_points_add_after_the_endurance_multiplier() {
        // Reihenfolge aus docs/Kampfsystem.md §7: Attribut → Ausdauer → Skills.
        // Kraft 40, Ausdauer 50 → 0,22; Schild 20 Pkt → +0,10 → 0,32.
        let a = attrs(40, 0, 50);
        let defense = SkillDefense {
            shield_points: 20,
            magic_points: 0,
        };
        let r = attribute_skill_reduction(&a, defense, DamageType::Physical);
        assert!(approx(r, 0.32), "erwartet 0.32, bekommen {r}");
        // Würden die Punkte vor dem Multiplikator addiert, wäre es 0,33.
        assert!(!approx(r, 0.33));
    }

    #[test]
    fn magic_skill_points_add_to_magical_reduction() {
        // Intelligenz 30 → 9 %; Ausdauer 50 → ×1,10 → 9,9 %;
        // magische Skills 40 Pkt → 40 × 0,125 % = +5 % → 14,9 % (unter Cap 15 %).
        let a = attrs(0, 30, 50);
        let defense = SkillDefense {
            shield_points: 0,
            magic_points: 40,
        };
        let r = attribute_skill_reduction(&a, defense, DamageType::Magical);
        assert!(approx(r, 0.149), "erwartet 0.149, bekommen {r}");
    }

    #[test]
    fn reduction_is_capped_per_damage_type() {
        // Physisches Cap 50 %.
        let a = attrs(999, 0, 999);
        let r = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical);
        assert!(approx(r, 0.50), "Cap physisch: {r}");
        // Magisches Cap 15 % — deutlich unter dem physischen Cap.
        let a = attrs(0, 999, 999);
        let r = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Magical);
        assert!(approx(r, 0.15), "Cap magisch: {r}");
        // Skillpunkte können das Cap nicht anheben.
        let defense = SkillDefense {
            shield_points: 10_000,
            magic_points: 10_000,
        };
        let a = attrs(40, 40, 40);
        let phys = attribute_skill_reduction(&a, defense, DamageType::Physical);
        let magic = attribute_skill_reduction(&a, defense, DamageType::Magical);
        assert!(approx(phys, 0.50), "Cap physisch mit Skills: {phys}");
        assert!(approx(magic, 0.15), "Cap magisch mit Skills: {magic}");
    }

    #[test]
    fn negative_or_missing_attributes_never_heal_damage() {
        // Negativwerte (Test-/Debug-Zustand) dürfen die Reduktion nicht
        // unter 0 drücken — sonst würde Schaden verstärkt.
        let a = attrs(-50, -50, -50);
        let phys = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical);
        let magic = attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Magical);
        assert!(approx(phys, 0.0), "physisch: {phys}");
        assert!(approx(magic, 0.0), "magisch: {magic}");
        // Ohne Attribute und ohne Skills: unveränderter Schaden.
        let a = crate::attributes::Attributes::default();
        assert!(approx(
            attribute_skill_reduction(&a, SkillDefense::default(), DamageType::Physical),
            0.0
        ));
    }

    // ── L5: Element-Schicht (Kampfsystem.md §23.1) ─────────────────────────

    #[test]
    fn elemental_reduction_ohne_tag_und_ohne_treffer_wirkt_nicht() {
        let mut r = std::collections::BTreeMap::new();
        r.insert("fire".to_string(), 50.0);
        assert!(approx(elemental_reduction(&r, ""), 0.0));
        assert!(
            approx(elemental_reduction(&r, "frost"), 0.0),
            "anderes Element greift nicht"
        );
    }

    #[test]
    fn elemental_reduction_cap_und_unterhalb_boden() {
        let mut r = std::collections::BTreeMap::new();
        r.insert("fire".to_string(), 50.0);
        r.insert("doom".to_string(), 90.0);
        r.insert("hex".to_string(), -25.0);
        assert!(approx(elemental_reduction(&r, "fire"), 0.5));
        assert!(
            approx(elemental_reduction(&r, "doom"), 0.6),
            "Cap 60 % (§23.1 Punkt 5), unabhängig von §7-Caps"
        );
        assert!(
            approx(elemental_reduction(&r, "hex"), 0.0),
            "negative Widerstände erhöhen den Schaden nicht"
        );
    }

    #[test]
    fn apply_reduction_rounds_and_never_goes_negative() {
        assert_eq!(apply_reduction(100, 0.20), 80);
        assert_eq!(apply_reduction(100, 0.0), 100);
        assert_eq!(apply_reduction(35, 0.09), 32); // 31,85 → gerundet 32
        assert_eq!(apply_reduction(3, 0.15), 3); // 2,55 → gerundet 3
        assert_eq!(apply_reduction(100, 0.50), 50);
        assert_eq!(apply_reduction(100, 1.0), 0);
        assert_eq!(apply_reduction(0, 0.5), 0);
        // Über 1 hinaus darf kein negativer Schaden entstehen.
        assert_eq!(apply_reduction(100, 1.5), 0);
    }

    /// Integration: die Reduktionsschicht greift im Tick erst NACH der
    /// Rüstungsreduktion und wirkt serverautoritativ auf den gesetzten HP-Wert.
    #[test]
    fn tick_applies_attribute_reduction_after_armor() {
        let cfg = test_cfg(); // weapon_damage 100

        // Vergleichsfall ohne Attributs-Reduktion: 100 Schaden.
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            Instant::now() + Duration::from_millis(1),
            wall(),
            20.0,
        );
        assert_eq!(w.players["b"].hp, 900, "Kontrolle: volle 100 Schaden");

        // Kraft 40 → 20 % Reduktion → 80 Schaden.
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, mut rb) = player("b", 1000, "Warrior");
        b.x = 1.0;
        b.attributes.strength = 40;
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        let now = Instant::now();
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(1),
            wall(),
            20.0,
        );
        assert_eq!(w.players["b"].hp, 920, "Kraft 40 → 80 statt 100 Schaden");
        // Der Broadcast zeigt densen autoritativen Wert wie der Weltzustand.
        let msgs = drain(&mut rb);
        assert!(
            msgs.iter()
                .any(|m| m.contains("\"type\":5") && m.contains("\"amount\":80")),
            "DAMAGE mit reduziertem Betrag: {msgs:?}"
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("\"type\":4") && m.contains("\"hp\":920")),
            "STATE trägt bestätigte HP: {msgs:?}"
        );
    }

    /// Rüstung und Attributs-Schicht sind multiplikativ hintereinander
    /// (20 % Rüstung + 20 % Kraft → 100 × 0,8 × 0,8 = 64).
    #[test]
    fn armor_and_attribute_reduction_multiply() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        b.armor = 10; // 10 Pkt × 2 % = 20 % Rüstungsreduktion
        b.attributes.strength = 40; // + 20 % eigene Schicht
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            Instant::now() + Duration::from_millis(1),
            wall(),
            20.0,
        );
        assert_eq!(w.players["b"].hp, 936, "erwartet 64 Schaden");
    }

    fn drain(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
        let mut v = Vec::new();
        while let Ok(m) = rx.try_recv() {
            v.push(m);
        }
        v
    }

    #[test]
    fn auto_attack_duration_gates_follow_ups() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a.x = 0.0;
        let (mut b, mut rb) = player("b", 1000, "Mage"); // überlebt mehrere Treffer
        b.x = 1.0;
        let now = Instant::now();
        armed_player(&mut a, "b", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);

        // Erster Angriff sofort (Duration als abgelaufen gesetzt).
        let t1 = now + Duration::from_millis(1);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t1,
            wall(),
            20.0,
        );
        let msgs = drain(&mut rb);
        assert_eq!(msgs.len(), 2, "DAMAGE-Broadcast + own STATE (own HP) erwartet");
        assert!(
            msgs.iter().any(|m| m.contains("\"type\":5") && m.contains("\"amount\":100")),
            "DAMAGE present"
        );
        assert!(
            msgs.iter().any(|m| m.contains("\"type\":4") && m.contains("\"hp\":900")),
            "own STATE carries server-confirmed HP: {msgs:?}"
        );
        assert_eq!(w.players["b"].hp, 900);

        // Noch innerhalb der Duration → kein Folgeangriff.
        let t2 = t1 + Duration::from_millis(1000);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t2,
            wall(),
            20.0,
        );
        assert!(
            drain(&mut rb).is_empty(),
            "kein Angriff vor Duration-Ablauf"
        );
        assert!(w.players["a"].combat.is_some(), "Auto-Angriff bleibt aktiv");

        // Nach der Duration → Folgeangriff.
        let t3 = t1 + Duration::from_millis(2000);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t3,
            wall(),
            20.0,
        );
        assert_eq!(drain(&mut rb).len(), 2, "DAMAGE + own STATE per follow-up hit");
    }

    #[test]
    fn out_of_range_pauses_but_keeps_state() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a.x = 0.0;
        let (mut b, mut rb) = player("b", 100, "Mage");
        b.x = 100.0; // weit außerhalb der Waffen-Reichweite (2 m).
        let now = Instant::now();
        armed_player(&mut a, "b", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);

        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert!(drain(&mut rb).is_empty());
        assert!(
            w.players["a"].combat.is_some(),
            "außer Reichweite bleibt bewaffnet"
        );
    }

    #[test]
    fn invalid_or_dead_target_ends_auto_attack() {
        let cfg = test_cfg();
        // Ziel existiert nicht → entwaffnen.
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let now = Instant::now();
        armed_player(&mut a, "ghost", now);
        w.players.insert("a".into(), a);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert!(
            w.players["a"].combat.is_none(),
            "verschwundenes Ziel beendet Angriff"
        );

        // Ziel tot → entwaffnen.
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (b, _) = player("b", 0, "Mage");
        armed_player(&mut a, "b", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert!(w.players["a"].combat.is_none());
    }

    #[test]
    fn death_clamps_hp_and_broadcasts_kill_and_disarms_all() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, mut ra) = player("a", 100, "Warrior");
        let (c, mut rc) = player("c", 100, "Warrior"); // dritter Beobachter
        let (b, mut rb) = player("b", 40, "Mage"); // 40 HP < 100 Schaden
        let (mut d, _) = player("d", 100, "Mage"); // weiterer Angreifer auf b
        let now = Instant::now();
        armed_player(&mut a, "b", now);
        armed_player(&mut d, "b", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        w.players.insert("c".into(), c);
        w.players.insert("d".into(), d);

        // Beide Angreifer treffen b für je 100 → b stirbt beim ersten Treffer.
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9, 0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );

        assert_eq!(w.players["b"].hp, 0, "HP nie unter 0");
        assert!(
            w.players["a"].combat.is_none(),
            "Ziel tot → Killer entwaffnet"
        );
        assert!(
            w.players["d"].combat.is_none(),
            "alle Angreifer auf b entwaffnet"
        );
        let rm = drain(&mut rb);
        assert!(
            rm.iter().any(|m| m.contains("\"type\":6")),
            "KILL an Ziel: {rm:?}"
        );
        assert!(rm
            .iter()
            .any(|m| m.contains("\"type\":5") && m.contains("\"amount\":100")));
        let rc_msgs = drain(&mut rc);
        assert!(
            rc_msgs.iter().any(|m| m.contains("\"type\":6")),
            "KILL an Beobachter"
        );
        let ra_msgs = drain(&mut ra);
        assert!(
            ra_msgs.iter().any(|m| m.contains("\"type\":6")),
            "KILL an Killer selbst"
        );
    }

    #[test]
    fn dead_attacker_does_not_attack() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 0, "Warrior");
        let (b, mut rb) = player("b", 100, "Mage");
        let now = Instant::now();
        armed_player(&mut a, "b", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert!(drain(&mut rb).is_empty());
        assert!(
            w.players["a"].combat.is_none(),
            "toter Angreifer entwaffnet"
        );
    }

    #[test]
    fn exp_group_claim_split_among_active_only() {
        let mut w = World::new();
        let t = Instant::now();
        let mut gm = GroupManager::new(crate::group::GroupCfg::default());
        let gid = gm.create_group("a", t).unwrap();
        gm.invite(gid, "a", "b", t).unwrap();
        gm.accept_invite(gid, "b", t).unwrap();
        gm.invite(gid, "a", "c", t).unwrap();
        gm.accept_invite(gid, "c", t).unwrap();
        gm.on_disconnect("c", t);
        // a (Leiter) bei 0,0; b bei 5,0 → beide aktiv. c ist offline.
        let mut a = player("a", 1, "Warrior").0;
        let mut b = player("b", 1, "Mage").0;
        a.x = 0.0;
        a.y = 0.0;
        b.x = 5.0;
        b.y = 0.0;
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);

        super::award_monster_exp(
            &mut w,
            &gm,
            100,
            1,
            &Some(crate::group::encode_group_claim(gid)),
            "x",
            &crate::progression::ProgressionCfg::default(),
        );
        assert_eq!(w.players["a"].exp, 50);
        assert_eq!(w.players["b"].exp, 50);
    }

    #[test]
    fn exp_solo_claim_and_no_claim_fallback() {
        let mut w = World::new();
        let gm = groups();
        let (a, _) = player("a", 1, "Warrior");
        w.players.insert("a".into(), a);

        // Solo-Claim → 100 % an den Claim-Spieler (Monster-Level = Char-Level).
        super::award_monster_exp(
            &mut w,
            &gm,
            40,
            1,
            &Some("a".into()),
            "x",
            &crate::progression::ProgressionCfg::default(),
        );
        assert_eq!(w.players["a"].exp, 40);

        // Kein Claim → Fallback auf den Killer (100 %).
        super::award_monster_exp(
            &mut w,
            &gm,
            10,
            1,
            &None,
            "a",
            &crate::progression::ProgressionCfg::default(),
        );
        assert_eq!(w.players["a"].exp, 50);
    }

    /// Leveldifferenz (§7): höheres Monster → Multiplikator am Kill.
    #[test]
    fn exp_level_diff_applies_to_award() {
        let mut w = World::new();
        let gm = groups();
        let (a, _) = player("a", 1, "Warrior");
        w.players.insert("a".into(), a);
        w.players.get_mut("a").unwrap().level = 8;
        // Monster 5 Level höher (8+5=13, diff +5 → 125 %), ad hoc 125 EXP.
        super::award_monster_exp(
            &mut w,
            &gm,
            100,
            13,
            &None,
            "a",
            &crate::progression::ProgressionCfg::default(),
        );
        assert_eq!(w.players.get("a").unwrap().exp, 125);
    }

    // ── Quest V1 Kill-Credit (docs/Quest-System.md §27.8/§27.16) ──────────
    //
    // These tests drive the REAL combat path: `combat_tick` processes the
    // server-confirmed Monster-Tod (the actual Einmaligkeits-Übergang
    // Alive→Dead) and feeds `QuestService.add_progress` for the documented
    // Claim-/positionsempfängers. Quest-Definitions come from a FIXTURE
    // registered here — NOT a hartcodierte Testquest in the normal Realm-
    // Start (the Quest-Content-/Definition-Loader stays open, §27.9/§27.15).
    // Direct Service-Tests live in quest.rs::tests; the end-to-end
    // production path (dispatch → combat_tick) lives in net.rs::tests.

    use crate::quest::{
        CharacterObjectiveProgress,
        CharacterQuestState,
        ObjectiveType,
        QuestDefinition,
        QuestObjective,
        QuestService,
        QuestState,
    };

    /// Quest-Fixture: „Töte <required> <content>." — ACTIVE-Objective `o_kill`
    /// with the stable Content-ID as `target`.
    fn kill_quest(content: &str, required: u32) -> QuestService {
        let mut svc = QuestService::new();
        svc.register(QuestDefinition {
            id: "q_kill_test".into(),
            giver: None,
            turn_in: None,
            rewards: crate::quest::RewardBundle { exp: 0, idia: 0, items: Vec::new() },
            title_key: "quest.test_kill.title".into(),
            description_key: "quest.test_kill.description".into(),
            objectives: vec![QuestObjective {
                id: "o_kill".into(),
                kind: ObjectiveType::Kill,
                target: content.into(),
                required,
            }],
            min_level: 1,
            requires: Vec::new(),
            weather: Vec::new(),
            repeatable: false,
        })
            .unwrap();
        svc
    }

    /// Monster-Instance with a stable Content-ID (never matched via Spawn-Key
    /// or Anzeigename).
    fn monster(content_id: &str, spawn_id: i64, hp: i32, x: f64, y: f64) -> crate::npc::Npc {
        crate::npc::Npc {
            id: crate::npc::npc_id(spawn_id),
            spawn_id,
            content_id: content_id.into(),
            name: "Testmonster".into(),
            kind: "normal".into(),
            attackable: true,
            aggressive: false,
            aggro_range: 8.0,
            attack_range: 1.5,
            attack_duration_ms: 1500,
            weapon_damage: 10,
            weapon_skill: 1,
            armor: 0,
            max_hp: hp,
            move_speed: 4.0,
            respawn_ms: 300_000,
            faction: None,
            exp_reward: 0,
            level: 1,
            loot_table_id: None,
            pack_id: None,
            home_x: x,
            home_y: y,
            home_radius: 5.0,
            leash_radius: 15.0,
            status: crate::npc::NpcStatus::Alive,
            hp,
            x,
            y,
            target_id: None,
            last_attack: Instant::now(),
            no_link_since: None,
            return_started_at: None,
            respawn_after: None,
            claimed_by: None,
            override_ctx: None,
            effects: Vec::new(),
            cooldowns: std::collections::BTreeMap::new(),
            active_cast: None,
            face: 0.0,
            behavior: Default::default(),
        }
    }

    /// Puts a fresh ACTIVE kill-Quest (progress 0) into the Player-Zustand.
    fn with_active_kill_quest(p: crate::world::Player) -> crate::world::Player {
        let mut p = p;
        p.quests.insert(
            "q_kill_test".into(),
            CharacterQuestState {
                quest_id: "q_kill_test".into(),
                state: QuestState::Active,
                progress: vec![CharacterObjectiveProgress {
                    objective_id: "o_kill".into(),
                    current: 0,
                }],
                started_at_ms: Some(1),
                completed_at_ms: None,
            },
        );
        p
    }

    fn quest_progress(w: &World, pid: &str) -> u32 {
        w.players
            .get(pid)
            .and_then(|p| p.quests.get("q_kill_test"))
            .map(|s| s.progress.iter().find(|x| x.objective_id == "o_kill").map(|x| x.current).unwrap_or(0))
            .unwrap_or(0)
    }

    #[test]
    fn realm_confirmed_death_credits_matching_active_kill_objective() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a = with_active_kill_quest(a);
        a.x = 0.0;
        let now = Instant::now();
        let n = monster("wolf", 1, 100, 1.0, 0.0);
        armed_player(&mut a, "npc_1", now);
        w.players.insert("a".into(), a);
        w.npcs.insert(n.id.clone(), n);
        let svc = kill_quest("wolf", 5);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].status, crate::npc::NpcStatus::Dead);
        assert_eq!(quest_progress(&w, "a"), 1, "serverbestätigte Tod → +1");
    }

    #[test]
    fn wrong_monster_content_credits_nothing() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a = with_active_kill_quest(a);
        a.x = 0.0;
        let now = Instant::now();
        // Monster-Content "boar" ≠ Quest-Target "wolf" (Spawn-Key/Anzeigename
        // are never the match key).
        let n = monster("boar", 1, 100, 1.0, 0.0);
        armed_player(&mut a, "npc_1", now);
        w.players.insert("a".into(), a);
        w.npcs.insert(n.id.clone(), n);
        let svc = kill_quest("wolf", 5);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].status, crate::npc::NpcStatus::Dead);
        assert_eq!(quest_progress(&w, "a"), 0, "falscher Monstertyp → kein Fortschritt");
    }

    #[test]
    fn non_active_quest_receives_no_progress() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a.x = 0.0;
        // AVAILABLE (not accepted) → no ACTIVE-Zustand.
        a.quests.insert(
            "q_kill_test".into(),
            CharacterQuestState {
                quest_id: "q_kill_test".into(),
                state: QuestState::Available,
                progress: vec![CharacterObjectiveProgress {
                    objective_id: "o_kill".into(),
                    current: 0,
                }],
                started_at_ms: None,
                completed_at_ms: None,
            },
        );
        let (mut b, _) = player("b", 100, "Warrior");
        b.x = 0.0;
        // COMPLETED → also no further progress.
        b.quests.insert(
            "q_kill_test".into(),
            CharacterQuestState {
                quest_id: "q_kill_test".into(),
                state: QuestState::Completed,
                progress: vec![CharacterObjectiveProgress {
                    objective_id: "o_kill".into(),
                    current: 5,
                }],
                started_at_ms: Some(1),
                completed_at_ms: Some(2),
            },
        );
        let now = Instant::now();
        let n = monster("wolf", 1, 100, 1.0, 0.0);
        armed_player(&mut a, "npc_1", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        w.npcs.insert(n.id.clone(), n);
        let svc = kill_quest("wolf", 5);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(quest_progress(&w, "a"), 0, "AVAILABLE → kein Fortschritt");
        assert_eq!(quest_progress(&w, "b"), 5, "COMPLETED → unchanged");
    }

    #[test]
    fn repeated_ticks_after_death_never_credit_again() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a = with_active_kill_quest(a);
        a.x = 0.0;
        let now = Instant::now();
        let n = monster("wolf", 1, 100, 1.0, 0.0);
        armed_player(&mut a, "npc_1", now);
        w.players.insert("a".into(), a);
        w.npcs.insert(n.id.clone(), n);
        let svc = kill_quest("wolf", 5);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(quest_progress(&w, "a"), 1);
        // Further Ticks: the NPC stays Dead (hp<=0) — the Credit is bound to
        // the Einmaligkeits-Transition, NOT to every Tick with hp<=0.
        for i in 0..3 {
            combat_tick(
                &mut w,
                &cfg,
                &crate::config::LootCfg::default(),
                &crate::progression::ProgressionCfg::default(),
                &groups(),
                &svc,
                &mut ScriptedRng::from(&[0.8, 0.9]),
                now + Duration::from_millis(20 + i),
                wall(),
                20.0,
            );
        }
        assert_eq!(quest_progress(&w, "a"), 1, "kein double-Credit after Tod");
    }

    #[test]
    fn kill_progress_clamps_at_required_via_existing_logic() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a = with_active_kill_quest(a);
        a.x = 0.0;
        let now = Instant::now();
        // required = 1, two matching Monsters die → progress stays 1
        // (existing add_progress clamp + `met` only on the new fulfillment).
        let m1 = monster("wolf", 1, 100, 1.0, 0.0);
        let m2 = monster("wolf", 2, 100, 1.5, 0.0);
        armed_player(&mut a, "npc_1", now);
        w.players.insert("a".into(), a);
        w.npcs.insert(m1.id.clone(), m1);
        w.npcs.insert(m2.id.clone(), m2);
        let svc = kill_quest("wolf", 1);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(quest_progress(&w, "a"), 1);
        // Re-arm on the second Monster (first Tod entwaffnet a).
        armed_player(&mut w.players.get_mut("a").unwrap(), "npc_2", now);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(2001),
            wall(),
            20.0,
        );
        assert_eq!(quest_progress(&w, "a"), 1, "Zielgrenze: clamped at required");
    }

    #[test]
    fn group_claim_credits_only_members_in_leader_range() {
        let cfg = test_cfg();
        let mut w = World::new();
        let t = Instant::now();
        let mut gm = GroupManager::new(crate::group::GroupCfg::default());
        let gid = gm.create_group("a", t).unwrap();
        gm.invite(gid, "a", "b", t).unwrap();
        gm.accept_invite(gid, "b", t).unwrap();
        gm.invite(gid, "a", "c", t).unwrap();
        gm.accept_invite(gid, "c", t).unwrap();
        // a (Leiter) 0,0; b 5,0 (in range, but DEAD hp=0 — §27.16 keeps
        // Credit while inside the area); c 150,0 (outside 100 m → keinen).
        for (id, x, hp) in [("a", 0.0, 100), ("b", 5.0, 0), ("c", 150.0, 100)] {
            let (mut p, _) = player(id, hp, "Warrior");
            p = with_active_kill_quest(p);
            p.x = x;
            w.players.insert(id.into(), p);
        }
        let now = Instant::now();
        let mut n = monster("wolf", 1, 100, 1.0, 0.0);
        // Claim already owned by the GROUP (first damage earlier, §2/§8).
        n.claimed_by = Some(crate::group::encode_group_claim(gid));
        armed_player(&mut w.players.get_mut("a").unwrap(), "npc_1", now);
        w.npcs.insert(n.id.clone(), n);
        let svc = kill_quest("wolf", 5);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &gm,
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(quest_progress(&w, "a"), 1, "Leiter in Range → Credit");
        assert_eq!(quest_progress(&w, "b"), 1, "toter Member in Range → Credit (§27.16)");
        assert_eq!(quest_progress(&w, "c"), 0, "outside 100 m → keinen Credit");
    }

    #[test]
    fn solo_claim_credits_claim_player_not_the_killer() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a = with_active_kill_quest(a);
        a.x = 0.0;
        let (mut b, _) = player("b", 100, "Warrior");
        b = with_active_kill_quest(b);
        b.x = 0.0;
        let now = Instant::now();
        let mut n = monster("wolf", 1, 100, 1.0, 0.0);
        // Claim owned by a (first valid damage earlier); b lands the killing
        // blow → Credit follows the Claim, not the Killer (§2/§7/§27.16).
        n.claimed_by = Some("a".into());
        armed_player(&mut b, "npc_1", now);
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        w.npcs.insert(n.id.clone(), n);
        let svc = kill_quest("wolf", 5);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(quest_progress(&w, "a"), 1, "Claim-Spieler → Credit");
        assert_eq!(quest_progress(&w, "b"), 0, "Killer ohne Claim → keinen");
    }

    /// Documented fallback of the SAME Credit-Rule as `award_monster_exp`
    /// (§7): no Claim → the Killer receives the Credit. Direct call of the
    /// Credit-Function (the branch is defensive: any valid killing damage
    /// already sets a Claim in `combat_tick`).
    #[test]
    fn no_claim_falls_back_to_the_killer_credit() {
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a = with_active_kill_quest(a);
        w.players.insert("a".into(), a);
        let svc = kill_quest("wolf", 5);
        credit_quest_kill_progress(
            &mut w,
            &svc,
            &groups(),
            "wolf".into(),
            None,
            "a",
        );
        assert_eq!(quest_progress(&w, "a"), 1, "no Claim → Killer fallback");
    }

    // ── Loader-Verbindung: Definition via Content-Pfad → Kill-Credit ──────
    //
    /// The Questdefinition comes from the DOCUMENTED Content-Pfad
    /// (`<root>/quests/*.lua` via the Lua-Sandbox/ScriptManager,
    /// `QuestService::load_quest_definitions`) — NOT from a hartcodierte
    /// Testquest — and the production `combat_tick` Kill-Credit then
    /// advances it. Short-lived temp-Dir (ai_jobs „Temporäre Dateien").
    #[test]
    fn loaded_fixture_definition_credits_kill_via_content_loader() {
        use std::fs;
        use std::path::Path;
        let root = std::env::temp_dir()
            .join("pimmo-lua-quest-combat-load")
            .join(std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string());
        let dir = root.join("quests");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("q_wolfcull.lua"),
            r#"return {
    id = "q_wolfcull",
    title_key = "quest.q_wolfcull.title",
    description_key = "quest.q_wolfcull.description",
    requirements = { level = 1 },
    objectives = {
        { id = "o_wolves", type = "kill", target = "wolf", required = 2 },
    },
}"#,
        )
            .unwrap();

        let mut content_monsters = std::collections::HashSet::new();
        content_monsters.insert("wolf".into());
        let content = crate::quest::ContentIndex {
            monsters: content_monsters,
            items: std::collections::HashSet::new(),
        };
        let mut svc = crate::quest::QuestService::new();
        let n = svc.load_quest_definitions(&root, &content).unwrap();
        assert_eq!(n, 1, "one Definition via Content-Pfad");

        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        a.x = 0.0;
        // ACTIVE-Zustand for the LOADED Quest (progress entry matches).
        a.quests.insert(
            "q_wolfcull".into(),
            crate::quest::CharacterQuestState {
                quest_id: "q_wolfcull".into(),
                state: crate::quest::QuestState::Active,
                progress: vec![crate::quest::CharacterObjectiveProgress {
                    objective_id: "o_wolves".into(),
                    current: 0,
                }],
                started_at_ms: Some(1),
                completed_at_ms: None,
            },
        );
        let now = Instant::now();
        let n_m = monster("wolf", 1, 100, 1.0, 0.0);
        armed_player(&mut a, "npc_1", now);
        w.players.insert("a".into(), a);
        w.npcs.insert(n_m.id.clone(), n_m);
        combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &svc,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(10),
            wall(),
            20.0,
        );
        let prog = w.players["a"].quests.get("q_wolfcull").unwrap().progress[0].current;
        assert_eq!(prog, 1, "loaded Definition + serverconfirmed Tod → +1");
    }

    // --- Ausrüstungswerte im Kampf (docs/Ausruestungsfuehrung.md §9.3) ---

    fn sword_item(
        base_damage: Option<f64>,
        duration_ms: Option<i64>,
        range: Option<f64>,
    ) -> crate::item::ItemDefinition {
        let mut d =
            crate::item::ItemDefinition::new("schw", "Schwert", crate::item::ItemCategory::Weapon);
        d.equip_subtype = Some("sword".into());
        d.handling = Some("one_handed".into());
        d.base_damage = base_damage;
        d.duration_ms = duration_ms;
        d.range = range;
        d
    }

    fn chest_item(id: &str, armor_value: Option<f64>) -> crate::item::ItemDefinition {
        let mut d = crate::item::ItemDefinition::new(id, id, crate::item::ItemCategory::Armor);
        d.equip_subtype = Some("chest".into());
        d.handling = Some("none".into());
        d.armor_value = armor_value;
        d
    }

    fn equip(
        w: &mut World,
        pid: &str,
        def: crate::item::ItemDefinition,
        slot: crate::inventory::EquipSlot,
        uuid: &str,
    ) {
        let item_id = def.item_id.clone();
        w.item_definitions.insert(item_id.clone(), def);
        let inst =
            crate::item::ItemInstance::new(uuid, &item_id, crate::item::ItemModifiers::default());
        w.players
            .get_mut(pid)
            .unwrap()
            .inventory
            .equipped
            .insert(slot, inst);
    }

    fn tick_once(w: &mut World, cfg: &CombatCfg, now: Instant, at: Duration) {
        combat_tick(
            w,
            cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + at,
            wall(),
            20.0,
        );
    }

    #[test]
    fn wielded_weapon_replaces_cfg_damage() {
        let cfg = test_cfg(); // weapon_damage 100
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        equip(
            &mut w,
            "a",
            sword_item(Some(25.0), None, None),
            crate::inventory::EquipSlot::MainHand,
            "u-w",
        );
        let now = Instant::now();
        // armed_player nutzt last_attack = jetzt − 2000 ms.
        tick_once(&mut w, &cfg, now, Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 975, "Waffenschaden 25 statt cfg 100");
    }

    #[test]
    fn weapon_without_base_damage_falls_back_to_cfg() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        // Stab ohne base_damage (NULL): kein erfundener Wert → cfg-Fallback.
        equip(
            &mut w,
            "a",
            sword_item(None, None, None),
            crate::inventory::EquipSlot::MainHand,
            "u-w",
        );
        tick_once(&mut w, &cfg, Instant::now(), Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 900, "unbewaffneter cfg-Schaden");
    }

    #[test]
    fn weapon_duration_gates_the_tick() {
        let cfg = test_cfg(); // 2000 ms
        let now = Instant::now();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        armed_player(&mut a, "b", now); // last_attack = jetzt − 2000 ms
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        equip(
            &mut w,
            "a",
            sword_item(Some(25.0), Some(5000), None),
            crate::inventory::EquipSlot::MainHand,
            "u-w",
        );
        // elapsed = 2001 ms < 5000 ms Waffen-Intervall → kein Schlag.
        tick_once(&mut w, &cfg, now, Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 1000, "langsame Waffe bremst den Takt");
        // elapsed = 5001 ms → der Schlag der langsamen Waffe trifft.
        tick_once(&mut w, &cfg, now, Duration::from_millis(3001));
        assert_eq!(w.players["b"].hp, 975, "nach Ablauf des Waffenintervalls");
    }

    #[test]
    fn fast_weapon_strikes_before_cfg_duration() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        equip(
            &mut w,
            "a",
            sword_item(Some(25.0), Some(500), None),
            crate::inventory::EquipSlot::MainHand,
            "u-w",
        );
        tick_once(&mut w, &cfg, Instant::now(), Duration::from_millis(1));
        assert_eq!(
            w.players["b"].hp, 975,
            "schnelle Waffe schlägt trotz cfg-2000"
        );
    }

    #[test]
    fn weapon_range_reaches_further_than_cfg() {
        let cfg = test_cfg(); // Reichweite 2.0
        let mk = |range: Option<f64>| -> World {
            let mut w = World::new();
            let (mut a, _) = player("a", 100, "Warrior");
            let (mut b, _) = player("b", 1000, "Warrior");
            b.x = 5.0;
            armed_player(&mut a, "b", Instant::now());
            w.players.insert("a".into(), a);
            w.players.insert("b".into(), b);
            equip(
                &mut w,
                "a",
                sword_item(Some(25.0), None, range),
                crate::inventory::EquipSlot::MainHand,
                "u-w",
            );
            w
        };
        let mut w = mk(Some(10.0));
        tick_once(&mut w, &cfg, Instant::now(), Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 975, "Waffenreichweite 10 trifft auf 5");
        let mut w = mk(None);
        let now = Instant::now();
        tick_once(&mut w, &cfg, now, Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 1000, "ohne Waffe: cfg-Reichweite 2");
        assert!(w.players["a"].combat.is_some(), "Angriff pausiert nur");
    }

    #[test]
    fn equipped_defender_armor_counts_in_pvp() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        // 20 Rüstung → 40 % Reduktion (2 %/Pkt, Kappa 50 %) → 60 Schaden.
        equip(
            &mut w,
            "b",
            chest_item("brust", Some(20.0)),
            crate::inventory::EquipSlot::Chest,
            "u-c",
        );
        tick_once(&mut w, &cfg, Instant::now(), Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 940, "getragene Rüstung mindert");
    }

    #[test]
    fn equipment_attribute_bonus_feeds_damage() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        let (mut b, _) = player("b", 1000, "Warrior");
        b.x = 1.0;
        a.attributes.strength = 20; // +10 % aus Basisattribut
        armed_player(&mut a, "b", Instant::now());
        w.players.insert("a".into(), a);
        w.players.insert("b".into(), b);
        equip(
            &mut w,
            "a",
            sword_item(Some(25.0), None, None),
            crate::inventory::EquipSlot::MainHand,
            "u-w",
        );
        // +20 Kraft per Rüstung → effektiv 40 → +20 % → 25 × 1,2 = 30.
        let mut brust = chest_item("brust", None);
        brust.attribute_bonuses.insert("strength".into(), 20.0);
        equip(
            &mut w,
            "a",
            brust,
            crate::inventory::EquipSlot::Chest,
            "u-c",
        );
        tick_once(&mut w, &cfg, Instant::now(), Duration::from_millis(1));
        assert_eq!(w.players["b"].hp, 970, "Bonus Kraft wirkt in der Formel");
    }

    #[test]
    fn npc_target_uses_wielded_weapon_damage() {
        let cfg = test_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100, "Warrior");
        armed_player(&mut a, "npc_1", Instant::now());
        w.players.insert("a".into(), a);
        let n = monster("wolf", 1, 100, 1.0, 0.0);
        w.npcs.insert(n.id.clone(), n);
        equip(
            &mut w,
            "a",
            sword_item(Some(25.0), None, None),
            crate::inventory::EquipSlot::MainHand,
            "u-w",
        );
        tick_once(&mut w, &cfg, Instant::now(), Duration::from_millis(1));
        assert_eq!(w.npcs["npc_1"].hp, 75, "PvE nutzt denselben Waffenschaden");
    }
}
