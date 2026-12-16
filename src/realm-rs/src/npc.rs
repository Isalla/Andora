// npc — NPC-/Monster-Ebene (Combat V2), Realm-autoritativ.
// Umgesetzt nach docs/Kampfsystem.md §§18–21 und docs/Boss-System.md §§2–6:
//   - gemeinsamer, realm-autoritativer Kampfkern für Spieler UND NPC/Monster
//     (Schadensauflösung via combat::resolve_attack — keine separate Engine),
//   - getrennte Eigenschaften `attackable`/`aggressive` (Content-Schicht, §18),
//   - kontextabhängige Überschreibungen mit automatischem Auslaufen (§19),
//   - Home-Zone, Verfolgungsgrenzen, Evade/Return als Combat-Reset (§20),
//   - Respawn als Contentwert (§21), Aggro-Formen Solo/sozial/feste Gruppe (§21),
//   - Boss-Claim mit einheitlichem Evade/Return-Reset (Boss-System.md §§2–3).
//
// Alle Werte sind vorläufig und kommen aus Content-/DB-Daten (Definitionen &
// Spawns, Migration 009) plus config-NpcCfg-Mechanikwerten — keine festen
// Gameplaywerte im Kampfkern.
use std::time::{Instant, SystemTime};

use crate::combat::HitResult;
use crate::combat::{class_cap, resolve_attack, CombatRng};
use crate::config::{CombatCfg, NpcCfg};
use crate::db;
use crate::protocol::{s2c, Frame};
use crate::world::World;

fn dist(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    (ax - bx).hypot(ay - by)
}

fn move_toward(x: f64, y: f64, tx: f64, ty: f64, step: f64) -> (f64, f64) {
    let d = dist(x, y, tx, ty);
    if d <= 1e-9 {
        return (x, y);
    }
    let s = step.min(d);
    (x + (tx - x) / d * s, y + (ty - y) / d * s)
}

/// Kompakter Instanz-Schlüssel eines NPCs ("npc_<spawn_id>" — vermeidet
/// Kollision mit Charakter-IDs im geteilten Target-Namespace).
pub fn npc_id(spawn_id: i64) -> String {
    format!("npc_{spawn_id}")
}

/// Laufzustand eines NPCs (§20/§21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpcStatus {
    /// Am Leben, in Home-Zone (ggf. mit Ziel/Aggro).
    Alive,
    /// Tot; Respawn-Timer läuft (status persistent, übersteht Neustarts).
    Dead,
    /// Evade/Return: kehrt zur Home-Zone zurück, nicht angreifbar, kein
    /// Aggro, keine Angriffe (Combat-Reset, weder Tod noch Respawn).
    Returning,
}

impl NpcStatus {
    pub fn key(&self) -> &'static str {
        match self {
            NpcStatus::Alive => "alive",
            NpcStatus::Dead => "dead",
            NpcStatus::Returning => "returning",
        }
    }
}

/// Kontextabhängige Überschreibung (§19): überschreibt den Content-Grund-
/// zustand (attackable/aggressive) gezielt und läuft am Kontextende
/// (expires_at) automatisch aus. Kein Quest-/Dialogmodul nötig — ein
/// späteres System setzt dies; der Mechanismus samt Auslaufen ist hier.
#[derive(Debug, Clone)]
pub struct ContextOverride {
    pub attackable: Option<bool>,
    pub aggressive: Option<bool>,
    pub expires_at: Option<Instant>,
}

/// Verhaltenstyp (Content, je Spawn — docs/NPC_Verhalten.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BehaviorKind {
    /// Steht still (Standard; Händler, Quest-NPCs, feste Posten).
    None,
    /// Zufälliges Ziel im Wander-Kreis um Home, danach Standpause.
    Wander,
    /// Feste, zyklische Wegpunkt-Route mit Pause je Wegpunkt.
    Patrol,
}

/// Laufzeitphase des Verhaltens (docs/NPC_Verhalten.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BehaviorPhase {
    /// Steht still, wartet bis `next_move_at`.
    Idle,
    /// Bewegt sich geradlinig zur Zielposition.
    Moving,
}

/// Obergrenze des Verhaltensradius als Teil der Leash
/// (docs/NPC_Verhalten.md §6.1: Wandern löst nie allein Evade/Return aus).
pub const WANDER_LEASH_FACTOR: f64 = 0.9;

/// Stehverhalten: Content-Definition (Typ, Radius, Pausen, Route, Flucht-
/// schwelle) plus RAM-only-Laufzeit (Phase, Ziel, Timer, Patrol-Index,
/// Flucht-Flag) — docs/NPC_Verhalten.md §3/§8 und Teil II. Wird aus
/// `monster_spawns` (Migrationen 031 + 032) über `build_npcs` validiert
/// aufgebaut; die Laufzeit ist nie persistiert.
#[derive(Debug, Clone)]
pub struct BehaviorState {
    pub kind: BehaviorKind,
    /// Wander-Kreis-Radius um das Wander-Zentrum (bereits auf 0.9 × leash
    /// geclampt; Zentrum je nach Pack-Zugehörigkeit Home oder Lager-Punkt).
    pub wander_radius: f64,
    /// Standpause-Untergrenze in ms (min <= max, vom Loader ggf. vertauscht).
    pub idle_min_ms: u64,
    /// Standpause-Obergrenze in ms.
    pub idle_max_ms: u64,
    /// Patrol-Route (absolute Weltkoordinaten, nur gültige Wegpunkte).
    pub patrol_points: Vec<(f64, f64)>,
    /// Harte Obergrenze jedes Verhaltens-Ziels als Abstand von der je NPC
    /// eigenen Home-Position (0,9 × leash_radius; docs/NPC_Verhalten.md §6.1).
    /// Default unendlich, damit von Hand gesetzte Test-Fixtures nicht
    /// unbeabsichtigt clampt; `build_behavior` setzt immer den echten Wert.
    pub cap: f64,
    /// Wander-Zentrum (Solo: Home-Position; Wandern im Pack: Lager-Punkt =
    /// Home des Anführers, docs/NPC_Verhalten.md §12).
    pub camp: (f64, f64),
    /// Flucht-Schwelle in Prozent der Max-HP (Content, Migration 032;
    /// 0 = flieht nie; Boss/Named immer 0, docs/NPC_Verhalten.md §13).
    pub flee_pct: u8,
    // Laufzeit (RAM only)
    pub phase: BehaviorPhase,
    pub dest: Option<(f64, f64)>,
    pub next_move_at: Option<Instant>,
    pub patrol_index: usize,
    /// Aktive Flucht (Kampf-Schicht, docs/NPC_Verhalten.md §13): sticky,
    /// solange das Ziel existiert; wird vom Kampf-Zweig in `npc_tick`
    /// gesetzt/geprüft, vom Verhaltens-Zweig nie berührt.
    pub fleeing: bool,
}

impl Default for BehaviorState {
    fn default() -> Self {
        Self {
            kind: BehaviorKind::None,
            wander_radius: 0.0,
            idle_min_ms: 0,
            idle_max_ms: 0,
            patrol_points: Vec::new(),
            cap: f64::INFINITY,
            camp: (0.0, 0.0),
            flee_pct: 0,
            phase: BehaviorPhase::Idle,
            dest: None,
            next_move_at: None,
            patrol_index: 0,
            fleeing: false,
        }
    }
}

impl BehaviorState {
    fn idle_min(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.idle_min_ms)
    }

    /// Zufällige Standpause zwischen min und max — verbraucht GENAU einen
    /// RNG-Wert und nur bei echter Verhaltens-Entscheidung (§6.4).
    fn idle_roll(&self, rng: &mut dyn CombatRng) -> std::time::Duration {
        let r = rng.next().clamp(0.0, 1.0);
        let span = self.idle_max_ms.saturating_sub(self.idle_min_ms) as f64;
        std::time::Duration::from_millis((self.idle_min_ms as f64 + span * r) as u64)
    }

    /// Kampf-Reset (Respawn/Rückkehr-Ankunft): zurück in den Idle, Route von
    /// vorn, erste Standpause läuft ab `now` — OHNE RNG-Verbrauch
    /// (docs/NPC_Verhalten.md §2/§3). Bei Typ `none` wirkungslos harmlos.
    pub fn reset_idle(&mut self, now: Instant) {
        self.phase = BehaviorPhase::Idle;
        self.dest = None;
        self.patrol_index = 0;
        self.next_move_at = Some(now + self.idle_min());
    }
}

/// Statische Definition + Home-/Leash-Werte eines NPCs (Content-Schicht).
/// Wird aus monster_definitions + monster_spawns (Migration 009) gelesen.
#[derive(Debug, Clone)]
pub struct Npc {
    pub id: String,
    pub spawn_id: i64,
    /// Stable Content-/Definitionskennung (`monster_definitions.id`, Migration
    /// 009). Quest-`kill`-Ziels (`QuestObjective.target`) match THIS ID —
    /// never the Zufälligen Spawn-ID-Key (`id`) and never the Anzeigename
    /// (`name`) (docs/Quest-System.md §27.8/§27.16, Kill-Zurechnung).
    pub content_id: String,
    pub name: String,
    pub kind: String, // normal | named | boss
    pub attackable: bool,
    pub aggressive: bool,
    pub aggro_range: f64,
    pub attack_range: f64,
    pub attack_duration_ms: u64,
    pub weapon_damage: i32,
    pub weapon_skill: u32,
    pub armor: i32,
    pub max_hp: i32,
    pub move_speed: f64,
    pub respawn_ms: i64,
    pub faction: Option<String>,
    /// Normale EXP des Monsters (docs/Gruppensystem.md §7): 100 % werden
    /// beim Tod an die aktiven Gruppenmitglieder verteilt.
    pub exp_reward: i64,
    /// Gegnerlevel (docs/Erfahrung_und_Progressionssystem.md §7): Basis der
    /// Leveldifferenz für den EXP-Multiplikator beim Kill.
    pub level: u32,
    /// Loot-Tabelle (Loot System V1, Migration 017). None = kein Loot.
    pub loot_table_id: Option<i64>,
    pub pack_id: Option<String>,
    pub home_x: f64,
    pub home_y: f64,
    pub home_radius: f64,
    pub leash_radius: f64,
    // Runtime-Zustand
    pub status: NpcStatus,
    pub hp: i32,
    pub x: f64,
    pub y: f64,
    pub target_id: Option<String>,
    pub last_attack: Instant,
    pub no_link_since: Option<Instant>,
    pub return_started_at: Option<Instant>,
    /// Absolute Wallclock-Zeit (Epoch) für den Respawn (§21). Übersteht
    /// daher Realm-Neustarts (in DB persistiert).
    pub respawn_after: Option<SystemTime>,
    pub claimed_by: Option<String>,
    pub override_ctx: Option<ContextOverride>,
    /// Aktive Effekte (Buffs, Debuffs, DoT/HoT, Control, Combat V3).
    pub effects: Vec<crate::combat::effects::Effect>,
    /// Fähigkeits-Cooldowns (Combat V3): ability_id → ready_at.
    pub cooldowns: std::collections::BTreeMap<String, std::time::SystemTime>,
    /// Aktiver Cast-Zustand (Combat V3, für künftige NPC-AI).
    pub active_cast: Option<crate::combat::ability::ActiveCast>,
    /// Blickrichtung in Radiant — während `Moving` die Bewegungsrichtung,
    /// sonst zuletzt gesetzter Wert (docs/NPC_Verhalten.md §5); liegt auf
    /// SPAWN/STATE im NPC-Zweig (Feld existed vorher, war konstant 0.0).
    pub face: f64,
    /// Stehverhalten (Definition aus Content + RAM-Laufzeit,
    /// docs/NPC_Verhalten.md).
    pub behavior: BehaviorState,
}

impl Npc {
    /// Effektive Angreifbarkeit (Grundzustand, überschrieben durch Kontext).
    pub fn effective_attackable(&self) -> bool {
        self.override_ctx
            .as_ref()
            .and_then(|o| o.attackable)
            .unwrap_or(self.attackable)
    }

    /// Effektive Aggressivität (Grundzustand, überschrieben durch Kontext).
    pub fn effective_aggressive(&self) -> bool {
        self.override_ctx
            .as_ref()
            .and_then(|o| o.aggressive)
            .unwrap_or(self.aggressive)
    }

    pub fn is_at_home(&self) -> bool {
        dist(self.x, self.y, self.home_x, self.home_y) <= self.home_radius
    }

    pub fn is_boss(&self) -> bool {
        self.kind == "boss"
    }
}

/// Default-Respawnzeit je Kategorie (§21, sofern Content nichts anderes
/// festlegt). Values in ms: normal=3min? — siehe §21: Questmonster 3min,
/// normales Monster 5min, Named 10min, besondere seltene Named/Bosse
/// individuell (Boss-System.md §6: z. B. 60min).
pub fn default_respawn_ms(kind: &str) -> i64 {
    match kind {
        "quest" => 180_000,
        "named" => 600_000,
        "boss" => 3_600_000,
        _ => 300_000, // normal
    }
}

/// Aggro-Trigger (§21): setzt das Aggro-Ziel des angegriffenen NPCs und
/// propagiert auf die Aggro-Formen — feste Gruppe/Rudel (gleicher pack_id)
/// tritt immer ein; soziale Aggro (gleiche Fraktion) innerhalb des
/// sozialen Aggro-Radius des angegriffenen NPCs.
pub fn aggro_trigger(world: &mut World, npc_id: &str, attacker_id: &str, npc_cfg: &NpcCfg) {
    let (faction, pack, ax, ay) = match world.npcs.get(npc_id) {
        Some(n) => (n.faction.clone(), n.pack_id.clone(), n.x, n.y),
        None => return,
    };
    let affected: Vec<String> = world
        .npcs
        .values()
        .filter(|n| {
            if n.status != NpcStatus::Alive {
                return false;
            }
            if n.id == npc_id {
                return true;
            }
            if let Some(p) = &pack {
                if n.pack_id.as_ref() == Some(p) {
                    return true;
                }
            }
            if let Some(f) = &faction {
                if n.faction.as_ref() == Some(f)
                    && dist(n.x, n.y, ax, ay) <= npc_cfg.social_aggro_radius
                {
                    return true;
                }
            }
            false
        })
        .map(|n| n.id.clone())
        .collect();
    for id in &affected {
        if let Some(n) = world.npcs.get_mut(id) {
            n.target_id = Some(attacker_id.to_string());
        }
    }
}

/// Content-Wert `behavior` parsen (docs/NPC_Verhalten.md §4): NULL/leer →
/// `none`; Groß-/Kleinschreibung egal; unbekannter Wert warnt und fällt auf
/// `none` zurück (stillstehen ist immer der sichere Zustand).
fn parse_behavior_kind(raw: Option<&str>, spawn_id: i64) -> BehaviorKind {
    let Some(t) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return BehaviorKind::None;
    };
    match t.to_ascii_lowercase().as_str() {
        "none" => BehaviorKind::None,
        "wander" => BehaviorKind::Wander,
        "patrol" => BehaviorKind::Patrol,
        other => {
            log::warn!(
                "Spawn {spawn_id}: unbekanntes behavior '{other}' → none (erlaubt: none|wander|patrol)"
            );
            BehaviorKind::None
        }
    }
}

/// Patrol-Route validieren (docs/NPC_Verhalten.md §4): JSON-Feld von
/// [x, y]-Paaren; ungültiges JSON → Warnung + leere Route; Punkte ohne
/// Endlichkeitswert oder außerhalb von `cap` (0.9 × leash) um Home werden
/// mit Warnung verworfen.
fn parse_patrol_points(spawn: &db::NpcSpawnRow, cap: f64) -> Vec<(f64, f64)> {
    let Some(raw) = spawn
        .patrol_json
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };
    let pts: Vec<[f64; 2]> = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            log::warn!(
                "Spawn {}: patrol_json ungültig ({e}) → keine Route (erwartet: [[x,y],[x,y],…])",
                spawn.id
            );
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for [x, y] in pts {
        if !x.is_finite() || !y.is_finite() {
            log::warn!(
                "Spawn {}: patrol-Wegpunkt [{x}, {y}] nicht endlich → verworfen",
                spawn.id
            );
            continue;
        }
        if dist(x, y, spawn.home_x, spawn.home_y) > cap {
            log::warn!(
                "Spawn {}: patrol-Wegpunkt ({x}, {y}) außerhalb von {} m um Home → verworfen",
                spawn.id,
                cap
            );
            continue;
        }
        out.push((x, y));
    }
    out
}

/// Verhaltens-Zustand aus Spawn-Content aufbauen (docs/NPC_Verhalten.md §4
/// und Teil II): Defaults aus `NpcCfg` (Pausen) bzw. Home-/Leash-Geometrie
/// (Radius, Kappe, Solo-Lagerpunkt), Clamps und Vertauschungen warnend,
/// Rückfall `none`. Die Laufzeit startet im Idle ohne Termin — der erste
/// Tick setzt die erste Standpause. `def_kind` steuert die Boss-/Named-
/// Flucht-Ausnahme (§13).
fn build_behavior(spawn: &db::NpcSpawnRow, npc_cfg: &NpcCfg, def_kind: &str) -> BehaviorState {
    let cap = spawn.leash_radius * WANDER_LEASH_FACTOR;
    let wander_radius = match spawn.wander_radius {
        Some(v) if v.is_finite() && v >= 0.0 => {
            if v > cap {
                log::warn!(
                    "Spawn {}: wander_radius {v} > 0.9 × leash ({cap}) → geclampt",
                    spawn.id
                );
            }
            v.min(cap)
        }
        Some(_) => {
            log::warn!(
                "Spawn {}: wander_radius negativ/ungültig → 0 (steht still)",
                spawn.id
            );
            0.0
        }
        None => spawn.home_radius.min(cap).max(0.0),
    };
    let mut idle_min = spawn
        .idle_min_ms
        .unwrap_or(npc_cfg.idle_min_ms as i64)
        .max(0) as u64;
    let mut idle_max = spawn
        .idle_max_ms
        .unwrap_or(npc_cfg.idle_max_ms as i64)
        .max(0) as u64;
    if idle_min > idle_max {
        log::warn!(
            "Spawn {}: idle_min_ms {idle_min} > idle_max_ms {idle_max} → vertauscht",
            spawn.id
        );
        std::mem::swap(&mut idle_min, &mut idle_max);
    }
    let mut kind = parse_behavior_kind(spawn.behavior.as_deref(), spawn.id);
    let mut patrol_points = parse_patrol_points(spawn, cap);
    if kind == BehaviorKind::Patrol && patrol_points.len() < 2 {
        log::warn!(
            "Spawn {}: patrol braucht >= 2 gültige Wegpunkte ({} übrig) → none",
            spawn.id,
            patrol_points.len()
        );
        patrol_points.clear();
        kind = BehaviorKind::None;
    }
    // Flucht-Schwelle (docs/NPC_Verhalten.md §13, Migration 032): gültig 1–99;
    // Boss/Named ignoriert die Angabe stets (Boss-Reset bleibt die einzige
    // Rückkehr-Mechanik, Boss-System.md).
    let mut flee_pct: u8 = 0;
    if let Some(v) = spawn.flee_below_pct {
        if !(1..=99).contains(&v) {
            log::warn!(
                "Spawn {}: flee_below_pct {v} außerhalb 1–99 → Flucht aus",
                spawn.id
            );
        } else if def_kind == "boss" || def_kind == "named" {
            log::warn!(
                "Spawn {}: flee_below_pct {v} bei Art '{def_kind}' ignoriert (flieht nie)",
                spawn.id
            );
        } else {
            flee_pct = v as u8;
        }
    }
    BehaviorState {
        kind,
        wander_radius,
        idle_min_ms: idle_min,
        idle_max_ms: idle_max,
        patrol_points,
        cap,
        camp: (spawn.home_x, spawn.home_y),
        flee_pct,
        ..Default::default()
    }
}

/// Baut aus Content (Definitions + Spawns, Migration 009 + 031 + 032) und dem
/// persistenten Zustand (monster_instances) die NPC-Instanzen.
///
/// State-Regeln (dokumentiert in docs/Kampfsystem.md §21/Boss-System.md §6):
///   - keine Zeile in monster_instances  → frische Instanz (Alive, volle HP,
///     Home-Position),
///   - status 'returning'                → nach Neustart weiterhin kehrend
///     (nur Bewegungsstatus, keine Aggro-Restaurierung),
///   - status 'dead'                     → Respawn-Timer bleibt erhalten;
///     abgelaufene Timer werden beim nächsten npc_tick aufgelöst,
///   - contentverändernde Felder
///     (attackable/aggressive/respawn_ms) ziehen Spawn-Overrides vor der
///     Definition, damit der Runtime-Zustand rekonstruierbar bleibt.
///
/// Verhaltensfelder (docs/NPC_Verhalten.md §4): der Loader validiert
/// warnend und klemmt/verwirft — ein fehlerhaftes Verhalten macht den NPC
/// nie unbenutzbar (Rückfall ist immer `none` = stillstehen).
pub fn build_npcs(
    defs: &[db::NpcDefRow],
    spawns: &[db::NpcSpawnRow],
    states: &[db::NpcStateRow],
    npc_cfg: &NpcCfg,
) -> std::collections::HashMap<String, Npc> {
    let defs: std::collections::HashMap<_, _> = defs.iter().map(|d| (d.id.clone(), d)).collect();
    let states: std::collections::HashMap<_, _> = states.iter().map(|s| (s.spawn_id, s)).collect();
    let mut npcs = std::collections::HashMap::new();
    for spawn in spawns {
        let Some(def) = defs.get(&spawn.monster_id) else {
            log::warn!("Monster {} ohne Definition übersprungen", spawn.monster_id);
            continue;
        };
        let respawn_ms = spawn
            .respawn_ms
            .or(def.respawn_ms)
            .unwrap_or_else(|| default_respawn_ms(&def.kind));
        let attackable = spawn.attackable.unwrap_or(def.attackable);
        let aggressive = spawn.aggressive.unwrap_or(def.aggressive);
        let behavior = build_behavior(spawn, npc_cfg, &def.kind);

        let mut n = Npc {
            id: npc_id(spawn.id),
            spawn_id: spawn.id,
            content_id: def.id.clone(),
            name: def.name.clone(),
            kind: def.kind.clone(),
            attackable,
            aggressive,
            aggro_range: def.aggro_range,
            attack_range: def.attack_range,
            attack_duration_ms: def.attack_duration_ms as u64,
            weapon_damage: def.weapon_damage,
            weapon_skill: def.weapon_skill as u32,
            armor: def.armor,
            max_hp: def.max_hp,
            move_speed: def.move_speed,
            respawn_ms,
            faction: def.faction.clone(),
            exp_reward: def.exp_reward,
            level: def.level,
            loot_table_id: def.loot_table_id,
            pack_id: spawn.pack_id.clone(),
            home_x: spawn.home_x,
            home_y: spawn.home_y,
            home_radius: spawn.home_radius,
            leash_radius: spawn.leash_radius,
            status: NpcStatus::Alive,
            hp: def.max_hp,
            x: spawn.home_x,
            y: spawn.home_y,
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
            behavior,
        };
        if let Some(st) = states.get(&spawn.id) {
            n.status = match st.status.as_str() {
                "dead" => NpcStatus::Dead,
                "returning" => NpcStatus::Returning,
                _ => NpcStatus::Alive,
            };
            n.hp = st.hp.min(n.max_hp);
            n.x = st.x;
            n.y = st.y;
            n.respawn_after = st.respawn_after_ms.and_then(|ms| {
                std::time::UNIX_EPOCH
                    .checked_add(std::time::Duration::from_millis(ms.max(0) as u64))
            });
            n.claimed_by = st.claimed_by.clone();
            if n.status == NpcStatus::Dead && n.respawn_after.is_none() {
                log::warn!(
                    "NPC {} tot ohne Respawn-Zeit → wird beim nächsten Tick wiederbelebt",
                    n.id
                );
            }
        }
        npcs.insert(n.id.clone(), n);
    }
    // Lager-Punkte für wandernde Packs (docs/NPC_Verhalten.md §12): Zentrum
    // ist die Home-Position des Anführers (kleinster Spawn-Key des Packs,
    // unabhängig vom Status). Solo-Spawns, Patrol-Packs und Packs mit nur
    // einem Mitglied behalten die eigene Home-Position (V1-Verhalten).
    let mut pack_members: std::collections::BTreeMap<String, Vec<i64>> = Default::default();
    for spawn in spawns {
        if let Some(p) = &spawn.pack_id {
            pack_members.entry(p.clone()).or_default().push(spawn.id);
        }
    }
    let mut camps: Vec<(String, (f64, f64))> = Vec::new();
    for n in npcs.values() {
        if n.behavior.kind != BehaviorKind::Wander {
            continue;
        }
        if let Some(members) = n.pack_id.as_ref().and_then(|p| pack_members.get(p)) {
            if let Some(&leader) = members.iter().min() {
                if members.len() >= 2 {
                    if let Some(l) = npcs.get(&npc_id(leader)) {
                        camps.push((n.id.clone(), (l.home_x, l.home_y)));
                    }
                }
            }
        }
    }
    for (id, camp) in camps {
        if let Some(n) = npcs.get_mut(&id) {
            n.behavior.camp = camp;
        }
    }
    npcs
}

/// Expired Kontext-Überschreibungen auslaufen lassen (§19). Bei fehlendem
/// Ablaufdatum (None) läuft die Überschreibung nicht von selbst aus
/// (Kontextende löst später über das konkrete System aus).
pub fn expire_overrides(world: &mut World, now: Instant) {
    for n in world.npcs.values_mut() {
        let expired = n
            .override_ctx
            .as_ref()
            .and_then(|o| o.expires_at)
            .is_some_and(|e| now >= e);
        if expired {
            n.override_ctx = None;
        }
    }
}

/// verarbeitet den NPC/Combat-V2-Teil eines Welt-Ticks.
///
/// Reihenfolge (deterministisch, `now` + `wall_now` injizierbar):
///   1. Kontext-Überschreibungen auslaufen lassen (§19)
///   2. Respawn: tote NPCs, deren Timer abgelaufen ist, auferstehen lassen
///      (§21), mit Respawn-Streuung innerhalb home_radius (V2, §14)
///   3. Evade/Return: kehrenden NPCs bewegen; Ankunft = voller Reset (§20)
///   4. Aggro aus Entfernung + Verfolgung; Angriff aufs Ziel (§18/§21);
///      Flucht unter Content-Schwelle ersetzt Verfolgung/Angriff (V2, §13),
///      danach Stehverhalten: Idle/Wander/Patrol für Alive-NPCs ohne
///      Ziel (docs/NPC_Verhalten.md — niedrigprioritärster
///      Bewegungstreiber, läuft nur ohne Kampfziel)
///   5. Evade-Auslöser (Leash / ohne gültigen Kampfbezug) (§20)
///
/// NPC-Angriffe nutzen dieselbe Schadensauflösung wie Spieler
/// (resolve_attack) — kein separates Kampfsystem (§21 Schwierigkeit).
#[allow(clippy::too_many_arguments)]
pub fn npc_tick(
    world: &mut World,
    cfg: &CombatCfg,
    npc_cfg: &NpcCfg,
    rng: &mut dyn CombatRng,
    now: Instant,
    wall_now: SystemTime,
    tick_ms: u64,
    aofb: f64,
) {
    expire_overrides(world, now);

    // 2) Respawn — Keys sortiert, damit die Respawn-Streuung (V2, §14) ihre
    //    Zufallszahlen in deterministischer Reihenfolge verbraucht (§6.5).
    let mut respawn_ids: Vec<String> = world
        .npcs
        .values()
        .filter(|n| n.status == NpcStatus::Dead && n.respawn_after.is_some_and(|r| wall_now >= r))
        .map(|n| n.id.clone())
        .collect();
    respawn_ids.sort();
    for id in &respawn_ids {
        if let Some(n) = world.npcs.get_mut(id) {
            n.status = NpcStatus::Alive;
            n.hp = n.max_hp;
            n.x = n.home_x;
            n.y = n.home_y;
            n.target_id = None;
            n.no_link_since = None;
            n.return_started_at = None;
            n.respawn_after = None;
            n.claimed_by = None; // Boss neu → wieder frei claimbar.
            n.last_attack = now;
            // Combat V3: vollständiger Reset (Effekte, Cooldowns) (§20).
            crate::combat::effects::clear_all(&mut n.effects);
            crate::combat::cooldowns::reset_all(&mut n.cooldowns);
            n.active_cast = None;
            // Verhalten: an Home, Idle, Route von vorn (NPC_Verhalten §2/§3);
            // Flucht-Flag aus (§13).
            n.behavior.reset_idle(now);
            n.behavior.fleeing = false;
            // Respawn-Streuung (docs/NPC_Verhalten.md §14): zufälliger Punkt
            // innerhalb home_radius × Faktor — genau zwei RNG-Werte, und nur
            // dann, wenn Faktor und Radius > 0 (sonst bit-exakt alter Weg,
            // null RNG; home_radius = 0 hält Bosse punktscharf).
            let jitter = npc_cfg.respawn_jitter.clamp(0.0, 1.0);
            if jitter > 0.0 && n.home_radius > 0.0 {
                let ang = rng.next().clamp(0.0, 1.0) * std::f64::consts::TAU;
                let r = rng.next().clamp(0.0, 1.0).sqrt() * n.home_radius * jitter;
                n.x = n.home_x + ang.cos() * r;
                n.y = n.home_y + ang.sin() * r;
            }
        }
    }

    // 3) Evade/Return-Bewegung + Ankunft.
    let return_step = npc_cfg.return_speed * (tick_ms as f64 / 1000.0);
    let returners: Vec<String> = world
        .npcs
        .values()
        .filter(|n| n.status == NpcStatus::Returning)
        .map(|n| n.id.clone())
        .collect();
    let mut returned: Vec<String> = Vec::new();
    for id in &returners {
        if let Some(n) = world.npcs.get_mut(id) {
            let (nx, ny) = move_toward(n.x, n.y, n.home_x, n.home_y, return_step);
            n.x = nx;
            n.y = ny;
            if n.is_at_home() {
                n.status = NpcStatus::Alive;
                n.hp = n.max_hp; // volle HP-Regeneration
                n.target_id = None;
                n.no_link_since = None;
                n.return_started_at = None;
                n.claimed_by = None; // Claim vollständig gelöscht (§3.5)
                n.last_attack = now; // vollständiger Cooldown-Reset (§20)
                                     // Combat V3: vollständiger Reset (Effekte, Cooldowns) (§20).
                crate::combat::effects::clear_all(&mut n.effects);
                crate::combat::cooldowns::reset_all(&mut n.cooldowns);
                n.active_cast = None;
                // Verhalten: Rückkehr-Ankunft = Idle an Home, Patrol-Index 0
                // (docs/NPC_Verhalten.md §2.3); kein RNG-Verbrauch. Flucht
                // endet mit dem Kampf-Reset (§13).
                n.behavior.reset_idle(now);
                n.behavior.fleeing = false;
                returned.push(id.clone());
            }
        }
    }
    for id in &returned {
        broadcast_state(world, id, aofb);
    }

    // 4) Aggro aus Entfernung (+ defensives Einsteigen für Nicht-Aggressive
    //    wird über handle_attack/aggro_trigger gesetzt) + Verfolgung.
    let mut outcomes: Vec<(String, String, f64, f64, HitResult, i32)> = Vec::new();
    let ids: Vec<String> = world
        .npcs
        .values()
        .filter(|n| n.status == NpcStatus::Alive)
        .map(|n| n.id.clone())
        .collect();
    for id in &ids {
        // Kampfziel weg → Flucht-Flag erlischt harmlos (§13: es haftet nur,
        // solange das Ziel existiert; für die Dauer gilt: kein Zurück in den
        // Angriff durch Nachschaden).
        if let Some(n) = world.npcs.get_mut(id) {
            if n.target_id.is_none() {
                n.behavior.fleeing = false;
            }
        }
        // Immutable Read.
        let (has_target, want_aggro) = {
            let n = world.npcs.get(id).unwrap();
            (n.target_id.is_some(), n.effective_aggressive())
        };
            // 4a) Neues Aggroziel, falls aggressiv und Spieler im Aggro-Radius.
            if !has_target && want_aggro {
                // Kreaturenverhalten (docs/Weltzeit_und_Wettersystem.md §15): the
                // autoritative weather reduces the detection/aggro range (fog/storm
                // -> creatures notice the player later). Server-side rule; the
                // client never decides this.
                let (px, py, axr) = {
                    let n = world.npcs.get(id).unwrap();
                    (n.x, n.y, n.aggro_range * world.weather.aggro_factor())
                };
            let target: Option<String> = world
                .players
                .values()
                .filter(|p| p.hp > 0)
                .filter(|p| dist(p.x, p.y, px, py) <= axr)
                .min_by(|a, b| {
                    dist(a.x, a.y, px, py)
                        .partial_cmp(&dist(b.x, b.y, px, py))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|p| p.id.clone());
            if let Some(t) = target {
                if let Some(n) = world.npcs.get_mut(id) {
                    n.target_id = Some(t);
                }
            }
        }

        // 4b) Verfolgung/Angriff des Ziels.
        let action = {
            let n = world.npcs.get(id).unwrap();
            match n.target_id.as_ref() {
                Some(tid) => {
                    let target_exists = world.players.get(tid).is_some_and(|p| p.hp > 0);
                    if !target_exists {
                        // Ziel weg/tot → kein gültiger Kampfbezug.
                        (Some(tid.clone()), None)
                    } else {
                        let t = world.players.get(tid).unwrap();
                        let d = dist(n.x, n.y, t.x, t.y);
                        // Flucht (§13, Monster V2): unter der Content-Schwelle
                        // flieht der NPC Richtung Home statt zu verfolgen oder
                        // anzugreifen; attackable und target_id bleiben unverändert.
                        let flees = n.behavior.fleeing
                            || (n.behavior.flee_pct > 0
                                && (n.hp.max(0) as i64) * 100
                                    <= (n.behavior.flee_pct as i64) * n.max_hp.max(1) as i64);
                        if flees {
                            (n.target_id.clone(), Some(("flee".to_string(), false)))
                        } else if d <= n.attack_range {
                            let within = now
                                .checked_duration_since(n.last_attack)
                                .map(|e| {
                                    e >= std::time::Duration::from_millis(n.attack_duration_ms)
                                })
                                .unwrap_or(false);
                            (n.target_id.clone(), Some(("attack".to_string(), within)))
                        } else {
                            (n.target_id.clone(), Some(("chase".to_string(), false)))
                        }
                    }
                }
                None => (None, None),
            }
        };
        // (Some(tid), None): Ziel ungültig → kein gültiger Kampfbezug
        // zählen (kein Selbst-Evade im "kein Ziel"-Fall).
        if let (Some(_), None) = &action {
            if let Some(n) = world.npcs.get_mut(id) {
                n.no_link_since = Some(n.no_link_since.unwrap_or(now));
            }
        }
        match action {
            (Some(tid), Some((verb, strike))) => {
                if verb == "flee" {
                    // Flucht (docs/NPC_Verhalten.md §13): geradlinig Richtung
                    // Home mit Fluchttempo, kein Angriff; Ankunft = vollständiger
                    // Kampf-Reset wie bei Evade/Return (§20). Kein RNG, kein
                    // no_link-Zähler (der Kampf endet an Home oder durch Tod).
                    let mut arrived = false;
                    if let Some(n) = world.npcs.get_mut(id) {
                        n.behavior.fleeing = true;
                        let step =
                            n.move_speed * npc_cfg.flee_speed_factor * (tick_ms as f64 / 1000.0);
                        let (nx, ny) = move_toward(n.x, n.y, n.home_x, n.home_y, step);
                        let (ddx, ddy) = (nx - n.x, ny - n.y);
                        if ddx != 0.0 || ddy != 0.0 {
                            n.face = ddy.atan2(ddx);
                        }
                        n.x = nx;
                        n.y = ny;
                        if n.is_at_home() {
                            n.hp = n.max_hp; // volle Regeneration (§13/§20)
                            n.target_id = None;
                            n.no_link_since = None;
                            n.return_started_at = None;
                            n.claimed_by = None;
                            n.last_attack = now;
                            crate::combat::effects::clear_all(&mut n.effects);
                            crate::combat::cooldowns::reset_all(&mut n.cooldowns);
                            n.active_cast = None;
                            n.behavior.reset_idle(now);
                            n.behavior.fleeing = false;
                            arrived = true;
                        }
                    }
                    if arrived {
                        broadcast_state(world, id, aofb);
                    }
                } else if verb == "chase" {
                    // Bewegung aufs Ziel.
                    let step = {
                        let n = world.npcs.get(id).unwrap();
                        n.move_speed * (tick_ms as f64 / 1000.0)
                    };
                    if let Some(n) = world.npcs.get_mut(id) {
                        let t = world.players.get(&tid).map(|p| (p.x, p.y));
                        if let Some((tx, ty)) = t {
                            let (nx, ny) = move_toward(n.x, n.y, tx, ty, step);
                            n.x = nx;
                            n.y = ny;
                        }
                    }
                    // noch kein gültiger Kampfbezug (außer Reichweite).
                    if let Some(n) = world.npcs.get_mut(id) {
                        n.no_link_since = Some(n.no_link_since.unwrap_or(now));
                    }
                } else if strike {
                    // Angriff auflösen — gemeinsamer Kampfkern (§21).
                    let (ax, ay, skill, dmg_weapon) = {
                        let n = world.npcs.get(id).unwrap();
                        (n.x, n.y, n.weapon_skill, n.weapon_damage)
                    };
                    let (res, dmg) = {
                        let t = world.players.get(&tid).unwrap();
                        // Verteidigerwerte aus effektiver Ausrüstung
                        // (Ausruestungsfuehrung.md §9.3): getragene Rüstung
                        // und Attributboni wirken auch gegen Monsterschläge.
                        let dstats = crate::combat::equip::EquipCombatStats::from_player(
                            t,
                            &world.item_definitions,
                            &world.set_bonuses,
                        );
                        let cap = class_cap(cfg, &t.char_class);
                        let effective_armor = crate::attributes::effective_armor(
                            dstats.armor,
                            dstats.attrs.endurance,
                        );
                        let (res, raw) =
                            resolve_attack(cfg, rng, dmg_weapon, skill, effective_armor, cap, 0, 0);
                        // A2: Attribut-/Skill-Reduktion (physisch) des Spielers nach
                        // der Rüstungsreduktion — PvE-Pfad (docs/Kampfsystem.md §7);
                        // Fertigkeitanteile aus der Ausrüstung (§23.2).
                        let defense = crate::combat::attribute_skill_reduction(
                            &dstats.attrs,
                            dstats.skill_defense,
                            crate::combat::DamageType::Physical,
                        );
                        (res, crate::combat::apply_reduction(raw, defense))
                    };
                    outcomes.push((id.clone(), tid, ax, ay, res, dmg));
                    if let Some(n) = world.npcs.get_mut(id) {
                        n.last_attack = now;
                        n.no_link_since = None; // gültiger Kampfbezug
                    }
                } else {
                    // in Reichweite, aber innerhalb der Duration → gültiger
                    // Kampfbezug, kein Schlag.
                    if let Some(n) = world.npcs.get_mut(id) {
                        n.no_link_since = None;
                    }
                }
            }
            _ => {
                // Ziel ungültig oder abwesend: peile Evade/Ankunft an.
            }
        }
    }

    // 4.6) Stehverhalten (docs/NPC_Verhalten.md): nur Alive-NPCs ohne Ziel;
    //    Kampf (§18/§20) hat Vorrang — mit target_id pausiert das Verhalten
    //    vollständig. Deterministisch über aufsteigenden Instanz-Key;
    //    RNG nur bei echten Entscheidungen (§6.4/§6.5).
    //    Rudel-Patrouille (§11): Anführer je Pack ist der kleinste
    //    Instanz-Key unter den LEBENDEN Patrol-Mitgliedern; fällt er weg,
    //    rückt im nächsten Tick automatisch der nächste nach.
    let mut pack_patrol_leader: std::collections::BTreeMap<String, String> = Default::default();
    for n in world.npcs.values() {
        if n.status == NpcStatus::Alive
            && n.behavior.kind == BehaviorKind::Patrol
            && n.pack_id.is_some()
        {
            let p = n.pack_id.clone().unwrap_or_default();
            match pack_patrol_leader.get(&p) {
                Some(cur) if cur <= &n.id => {}
                _ => {
                    pack_patrol_leader.insert(p, n.id.clone());
                }
            }
        }
    }
    let mut behavior_ids: Vec<String> = world
        .npcs
        .values()
        .filter(|n| {
            n.status == NpcStatus::Alive
                && n.target_id.is_none()
                && n.behavior.kind != BehaviorKind::None
        })
        .map(|n| n.id.clone())
        .collect();
    behavior_ids.sort();
    for id in behavior_ids {
        // Follower in der Rudel-Patrouille: Anführer-Position mitgeben (der
        // Anführer läuft in sortierter Reihenfolge ggf. schon im selben Tick
        // voran — seine Position ist dann aktuell).
        let follow: Option<(f64, f64)> = {
            let n = world.npcs.get(&id).unwrap();
            match (&n.pack_id, n.behavior.kind) {
                (Some(p), BehaviorKind::Patrol) => pack_patrol_leader
                    .get(p)
                    .filter(|leader| *leader != &n.id)
                    .and_then(|l| world.npcs.get(l))
                    .filter(|l| l.status == NpcStatus::Alive)
                    .map(|l| (l.x, l.y)),
                _ => None,
            }
        };
        if let Some(n) = world.npcs.get_mut(&id) {
            behavior_step(n, npc_cfg, rng, now, tick_ms, follow);
        }
    }

    // 5) Evade-Auslöser (Leash / kein gültiger Kampfbezug) VOR Schadens-
    //    anwendung — so sind NPCs, die gerade ausweichen, nicht mehr Ziel
    //    desselben Ticks.
    let leashers: Vec<(String, bool)> = world
        .npcs
        .values()
        .filter(|n| n.status == NpcStatus::Alive)
        .filter_map(|n| {
            let away = dist(n.x, n.y, n.home_x, n.home_y) > n.leash_radius;
            let no_link = n.no_link_since.is_some_and(|s| {
                now.duration_since(s) >= std::time::Duration::from_millis(npc_cfg.no_link_ms)
            });
            (away || no_link).then(|| (n.id.clone(), away || no_link))
        })
        .collect();
    for (id, _) in &leashers {
        if let Some(n) = world.npcs.get_mut(id) {
            n.status = NpcStatus::Returning;
            n.return_started_at = Some(now);
            n.target_id = None;
            n.no_link_since = None;
            n.claimed_by = None; // Boss-Reset → Claim vollständig gelöscht.
        }
    }

    // 6) Schaden anwenden (NPC → Spieler) + Broadcasts.
    let mut kills: Vec<(String, String)> = Vec::new();
    let mut broadcasts: Vec<(String, f64, f64, Frame)> = Vec::new();
    for (aid, tid, ax, ay, result, dmg) in &outcomes {
        let killed = if let Some(t) = world.players.get_mut(tid) {
            t.hp = (t.hp - dmg).max(0);
            t.hp == 0
        } else {
            false
        };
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
    for (npc_id, pid) in &kills {
        let frame = Frame::new(
            0,
            s2c::KILL,
            serde_json::json!({"id": pid, "killer_id": npc_id}),
        );
        for p in world.players.values() {
            p.send(&frame);
        }
        // Combat V3: Tod → alle Effekte entfernen, Cast abbrechen,
        // nicht-persistente Cooldowns zurücksetzen (Ability-System.md §6).
        crate::combat::ability::on_death(world, pid, world.players.contains_key(pid));
        // Toten Spieler entwaffnen; NPC verliert das Ziel.
        if let Some(p) = world.players.get_mut(pid) {
            p.combat = None;
        }
        if let Some(n) = world.npcs.get_mut(npc_id) {
            n.target_id = None;
            n.no_link_since = Some(now); // kein Kampfbezug mehr
        }
    }
    // Alle Spieler entwaffnen, die einen toten Spieler anvisieren (parallel
    // zur Spieler-Kampflogik). NPC-Ziel wird bereits oben bedient.
    let dead_targets: Vec<String> = world
        .players
        .values()
        .filter(|p| {
            p.combat
                .as_ref()
                .and_then(|c| world.players.get(&c.target_id))
                .is_some_and(|t| t.hp <= 0)
        })
        .map(|p| p.combat.as_ref().unwrap().target_id.clone())
        .collect();
    for p in world.players.values_mut() {
        if p.hp <= 0
            || p.combat
                .as_ref()
                .map(|c| dead_targets.contains(&c.target_id))
                .unwrap_or(false)
        {
            p.combat = None;
        }
    }
}

/// Ein Verhaltens-Schritt eines NPCs (docs/NPC_Verhalten.md §3, Teil II).
///
/// Zustandsmaschine `Idle ⇄ Moving`:
///   - Idle ohne Zeitschranke (Neustart, Kampf-Reset) → Pause neu setzen,
///     kein RNG-Verbrauch;
///   - Idle mit abgelaufener Zeitschranke → neues Ziel entscheiden
///     (wander: 2 RNG-Werte für Winkel/Radius um den Lager-Punkt bzw. die
///     Home-Position; patrol: nächster Wegpunkt, zyklisch) → Moving,
///     Bewegung noch im selben Tick;
///   - Moving → geradliniger Schritt mit `move_speed × wander_speed_factor`;
///     `face` folgt der Bewegungsrichtung; Ankunft → Idle mit zufälliger
///     Standpause (1 RNG-Wert).
///
/// Rudel-Patrouille (§11): ist `follow` gesetzt, ist dieser NPC Follower
/// einer Kolonne — er läuft geradlinig auf die Anführer-Position zu, sobald
/// der Abstand größer als `NPC_FOLLOW_SPACING` ist, und steht sonst. Kein
/// eigener Routenindex, keine Pause, **kein RNG-Verbrauch**; das Ziel wird
/// auf die je eigene 0,9 × leash-Kappe begrenzt (§6.1).
///
/// Die Verhaltens-Ziele liegen durch Loader-Clamp (§4/§6) und Kappe-
/// Projektion stets innerhalb von 0.9 × leash_radius — Wandern löst niemals
/// allein Evade/Return aus.
fn behavior_step(
    n: &mut Npc,
    npc_cfg: &NpcCfg,
    rng: &mut dyn CombatRng,
    now: Instant,
    tick_ms: u64,
    follow: Option<(f64, f64)>,
) {
    let b = &mut n.behavior;
    if b.kind == BehaviorKind::None {
        return;
    }
    if let Some((lx, ly)) = follow {
        // Follower-Anschluss (§11): volle move_speed (sonst schließen sich
        // Löcher nie), Ziel auf die eigene Kappe projiziert; innerhalb des
        // Abstandes steht der Follower.
        let cap = b.cap;
        let (dx, dy) = {
            let dl = dist(lx, ly, n.home_x, n.home_y);
            if dl <= cap {
                (lx, ly)
            } else if dl > 1e-9 {
                (
                    n.home_x + (lx - n.home_x) / dl * cap,
                    n.home_y + (ly - n.home_y) / dl * cap,
                )
            } else {
                return;
            }
        };
        if dist(n.x, n.y, dx, dy) <= npc_cfg.follow_spacing {
            return;
        }
        let step = n.move_speed * (tick_ms as f64 / 1000.0);
        let (nx, ny) = move_toward(n.x, n.y, dx, dy, step);
        let (ddx, ddy) = (nx - n.x, ny - n.y);
        if ddx != 0.0 || ddy != 0.0 {
            n.face = ddy.atan2(ddx);
        }
        n.x = nx;
        n.y = ny;
        return;
    }
    if b.phase == BehaviorPhase::Idle {
        match b.next_move_at {
            // Frischer Idle (Neustart/Reset): erste Pause läuft — kein RNG.
            None => {
                b.next_move_at = Some(now + b.idle_min());
                return;
            }
            // Noch nicht dran: stillstehen, kein RNG.
            Some(t) if now < t => return,
            Some(_) => {}
        }
        // Entscheidung: neues Ziel gemäß Verhaltenstyp.
        let dest = match b.kind {
            BehaviorKind::Wander => {
                let ang = rng.next().clamp(0.0, 1.0) * std::f64::consts::TAU;
                // sqrt verteilt Punkte gleichmäßig über die Kreisfläche.
                let r = rng.next().clamp(0.0, 1.0).sqrt() * b.wander_radius;
                let (mut px, mut py) = (b.camp.0 + ang.cos() * r, b.camp.1 + ang.sin() * r);
                // Lager-Punkte (§12) können außerhalb der eigenen Kappe
                // liegen → Ziel auf 0,9 × leash um Home projektieren (§6.1).
                let dp = dist(px, py, n.home_x, n.home_y);
                if dp > b.cap && dp > 1e-9 {
                    px = n.home_x + (px - n.home_x) / dp * b.cap;
                    py = n.home_y + (py - n.home_y) / dp * b.cap;
                }
                (px, py)
            }
            BehaviorKind::Patrol => {
                if b.patrol_points.is_empty() {
                    // Defensive: build_behavior setzt `patrol` ohne Route auf
                    // none zurück — sollte nie eintreten, bleibt harmlos.
                    b.next_move_at = Some(now + b.idle_min());
                    return;
                }
                let (x, y) = b.patrol_points[b.patrol_index % b.patrol_points.len()];
                b.patrol_index = (b.patrol_index + 1) % b.patrol_points.len();
                (x, y)
            }
            BehaviorKind::None => return,
        };
        b.dest = Some(dest);
        b.phase = BehaviorPhase::Moving;
    }
    // Moving (auch direkt nach einer Entscheidung im selben Tick).
    if b.phase != BehaviorPhase::Moving {
        return;
    }
    let Some((dx, dy)) = b.dest else {
        b.phase = BehaviorPhase::Idle;
        return;
    };
    let step = n.move_speed * npc_cfg.wander_speed_factor * (tick_ms as f64 / 1000.0);
    let (nx, ny) = move_toward(n.x, n.y, dx, dy, step);
    let (ddx, ddy) = (nx - n.x, ny - n.y);
    if ddx != 0.0 || ddy != 0.0 {
        n.face = ddy.atan2(ddx);
    }
    n.x = nx;
    n.y = ny;
    // Ankunft (Schrittweite ≥ Restdistanz → move_toward landet exakt):
    // Idle mit neuer zufälliger Standpause.
    if dist(n.x, n.y, dx, dy) <= 1e-6 {
        n.x = dx;
        n.y = dy;
        b.phase = BehaviorPhase::Idle;
        b.dest = None;
        b.next_move_at = Some(now + b.idle_roll(rng));
    }
}

/// Broadcastet den aktuellen NPC-Zustand (SPAWN, falls noch nicht sichtbar,
/// plus STATE) an alle Spieler in AOFB (§20: auch "returning" sichtbar).
/// Tote NPCs sind unsichtbar (Despawn durch world_tick über Sichtbarkeit).
pub fn broadcast_state(world: &mut World, npc_id: &str, aofb: f64) {
    let Some(n) = world.npcs.get(npc_id) else {
        return;
    };
    let frame_state = Frame::new(
        0,
        s2c::STATE,
        serde_json::json!({
            "id": n.id,
            "x": n.x,
            "y": n.y,
            "face": n.face,
            "hp": n.hp,
            "max_hp": n.max_hp,
            "kind": n.kind,
            "status": n.status.key(),
            "aggro": n.target_id.is_some(),
            "claimed": n.claimed_by.is_some(),
        }),
    );
    for p in world.players.values() {
        if dist(p.x, p.y, n.x, n.y) <= aofb {
            p.send(&frame_state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::time::Duration;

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

    fn npc_cfg() -> NpcCfg {
        NpcCfg {
            social_aggro_radius: 15.0,
            no_link_ms: 5000,
            return_speed: 5.0,
            persist_interval_ms: 30000,
            wander_speed_factor: 0.4,
            idle_min_ms: 4000,
            idle_max_ms: 12000,
            flee_speed_factor: 1.15,
            follow_spacing: 2.5,
            // Fixtures halten die Streuung aus — bestehende Combat-/
            // Respawn-Tests bleiben dadurch bit-exakt (null RNG beim
            // Respawn); die Streuung selbst hat eigene Tests mit Faktor 1.
            respawn_jitter: 0.0,
        }
    }

    fn combat_cfg() -> CombatCfg {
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

    fn groups() -> crate::group::GroupManager {
        crate::group::GroupManager::new(crate::group::GroupCfg::default())
    }

    fn player(id: &str, hp: i32) -> (crate::world::Player, mpsc::UnboundedReceiver<String>) {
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
                char_class: "Adventurer".into(),
                appearance: Default::default(),
                class: crate::class::ClassStatus::Adventurer,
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

    fn npc(id: &str, x: f64, y: f64, kind: &str) -> Npc {
        Npc {
            id: id.into(),
            spawn_id: 0,
            content_id: id.into(),
            name: id.into(),
            kind: kind.into(),
            attackable: true,
            aggressive: true,
            aggro_range: 8.0,
            attack_range: 1.5,
            attack_duration_ms: 1500,
            weapon_damage: 20,
            weapon_skill: 1,
            armor: 0,
            max_hp: 100,
            move_speed: 4.0,
            respawn_ms: 300_000,
            faction: None,
            exp_reward: 100,
            level: 1,
            loot_table_id: None,
            pack_id: None,
            home_x: x,
            home_y: y,
            home_radius: 5.0,
            leash_radius: 15.0,
            status: NpcStatus::Alive,
            hp: 100,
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

    fn armed_player(p: &mut crate::world::Player, target: &str, now: Instant) {
        use crate::combat::CombatState;
        p.combat = Some(CombatState {
            target_id: target.into(),
            last_attack: now - Duration::from_millis(2000),
        });
    }

    fn insert(world: &mut World, n: Npc) {
        let id = n.id.clone();
        world.npcs.insert(id, n);
    }

    /// V1+V2: Spieler-Auto-Angriff auf NPC fällt auf denselben Kampfkern
    /// (resolve_attack), NPCs sind gültige Ziele (npc_id im Target-Namespace).
    #[test]
    fn player_can_attack_npc_and_npc_takes_damage() {
        let cfg = combat_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100);
        a.x = 0.0;
        a.y = 0.0;
        let mut n = npc("npc_1", 1.0, 0.0, "normal");
        n.respawn_ms = 1_000_000;
        insert(&mut w, n);
        let t1 = Instant::now();
        armed_player(&mut a, "npc_1", t1);
        w.players.insert("a".into(), a);
        crate::combat::combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t1 + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].hp, 0, "100-Schaden → tot");
        assert_eq!(
            w.npcs["npc_1"].status,
            NpcStatus::Dead,
            "NPC-Tod setzt Status Dead, kein Respawn im selben Tick"
        );
        assert!(
            w.npcs["npc_1"].respawn_after.is_some(),
            "Respawn-Timer (§21) startet bei Tod"
        );
    }

    /// §19: Kontext-Überschreibung (attackable/aggressive) läuft am
    /// Ablaufdatum automatisch aus; danach gilt wieder Content-Grundzustand.
    #[test]
    fn context_override_expires_on_schedule() {
        let mut w = World::new();
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.aggressive = false;
        n.attackable = false;
        insert(&mut w, n);
        let now = Instant::now();
        assert!(!w.npcs["npc_1"].effective_aggressive());
        assert!(!w.npcs["npc_1"].effective_attackable());
        w.npcs.get_mut("npc_1").unwrap().override_ctx = Some(ContextOverride {
            attackable: Some(true),
            aggressive: Some(true),
            expires_at: Some(now + Duration::from_millis(1000)),
        });
        assert!(w.npcs["npc_1"].effective_aggressive());
        assert!(w.npcs["npc_1"].effective_attackable());
        // Noch nicht abgelaufen → bleibt überschrieben.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(500),
            wall(),
            1,
            20.0,
        );
        assert!(w.npcs["npc_1"].override_ctx.is_some());
        // Abgelaufen → zurück auf Grundzustand.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(1500),
            wall(),
            1,
            20.0,
        );
        assert!(w.npcs["npc_1"].override_ctx.is_none());
        assert!(!w.npcs["npc_1"].effective_aggressive());
    }

    /// A2 (docs/Kampfsystem.md §7): Der PvE-Pfad — NPC schlägt Spieler — nutzt
    /// dieselbe Attribut-/Skill-Reduktionsschicht wie PvP, serverautoritativ
    /// nach der Rüstungsreduktion.
    #[test]
    fn npc_strike_is_reduced_by_defender_attributes() {
        let now = Instant::now();

        // Kontrolle: ohne Attributs-Reduktion voller Waffenschaden (20).
        let mut w = World::new();
        let (mut p, _rx) = player("p1", 100);
        p.x = 1.0;
        w.players.insert("p1".into(), p);
        let mut n = npc("npc_1", 0.0, 0.0, "normal"); // weapon_damage 20
        n.target_id = Some("p1".into());
        n.last_attack = now - Duration::from_millis(2000);
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(1),
            wall(),
            1,
            20.0,
        );
        assert_eq!(w.players["p1"].hp, 80, "Kontrolle: volle 20 Schaden");

        // Kraft 40 → 20 % Reduktion → 16 Schaden.
        let mut w = World::new();
        let (mut p, _rx) = player("p1", 100);
        p.x = 1.0;
        p.attributes.strength = 40;
        w.players.insert("p1".into(), p);
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.target_id = Some("p1".into());
        n.last_attack = now - Duration::from_millis(2000);
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            now + Duration::from_millis(1),
            wall(),
            1,
            20.0,
        );
        assert_eq!(
            w.players["p1"].hp, 84,
            "Kraft 40 → 16 statt 20 Schaden (Reduktion serverseitig)"
        );
    }

    /// §21 Boss: erster Schaden > 0 an einem freien Boss verleiht den Claim;
    /// andere Schadensverursacher übernehmen ihn nicht (nur der erste gilt).
    #[test]
    fn boss_claim_first_damage_wins_and_other_dps_does_not_steal() {
        let cfg = combat_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100);
        a.x = 0.0;
        let mut boss = npc("npc_boss", 1.0, 0.0, "boss");
        boss.max_hp = 1500;
        boss.hp = 1500;
        insert(&mut w, boss);
        let t1 = Instant::now();
        armed_player(&mut a, "npc_boss", t1);
        w.players.insert("a".into(), a);
        // Erster Schlag: a trifft (100).
        crate::combat::combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t1 + Duration::from_millis(10),
            wall(),
            20.0,
        );
        assert_eq!(
            w.npcs["npc_boss"].claimed_by.as_deref(),
            Some("a"),
            "erster Schadensverursacher erhält Boss-Claim (§2)"
        );
        // Zweiter Schlag: c trifft (100). Claim bleibt bei a.
        let (mut c, _) = player("c", 100);
        c.x = 0.0;
        armed_player(&mut c, "npc_boss", t1);
        w.players.insert("c".into(), c);
        crate::combat::combat_tick(
            &mut w,
            &cfg,
            &crate::config::LootCfg::default(),
            &crate::progression::ProgressionCfg::default(),
            &groups(),
            &crate::quest::QuestService::new(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t1 + Duration::from_millis(20),
            wall(),
            20.0,
        );
        assert_eq!(
            w.npcs["npc_boss"].claimed_by.as_deref(),
            Some("a"),
            "Claim wird nicht übernommen (§2)"
        );
        assert_eq!(w.npcs["npc_boss"].hp, 1300);
    }

    /// §20/§21: Evade/Return löscht den Boss-Claim vollständig (Reset),
    /// kein Respawn-Timer im Reset-Fall.
    #[test]
    fn boss_claim_cleared_on_evade_return_reset() {
        let cfg = combat_cfg();
        let npccfg = npc_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100);
        a.x = 30.0; // außerhalb Leash → kein gültiger Kampfbezug
        a.y = 30.0;
        let mut boss = npc("npc_boss", 10.0, 10.0, "boss");
        boss.max_hp = 1500;
        boss.hp = 1500;
        boss.claimed_by = Some("a".into()); // Boss war geclaimt
        boss.target_id = Some("a".into());
        boss.no_link_since = Some(Instant::now() - Duration::from_millis(10_000));
        insert(&mut w, boss);
        let t1 = Instant::now();
        armed_player(&mut a, "npc_boss", t1);
        w.players.insert("a".into(), a);
        // a steht weit außerhalb → kein gültiger Kampfbezug, Evade auslösen.
        npc_tick(
            &mut w,
            &cfg,
            &npccfg,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t1,
            wall(),
            100,
            20.0,
        );
        let boss = &w.npcs["npc_boss"];
        assert_eq!(boss.status, NpcStatus::Returning, "Evade (§20)");
        assert!(boss.claimed_by.is_none(), "Claim gelöscht (Reset)");
        assert!(
            boss.respawn_after.is_none(),
            "Reset erzeugt keinen Respawn-Timer (§20)"
        );
        assert!(boss.target_id.is_none(), "Reset entfernt Aggro");
        // Rückkehr: läuft zur Home-Position, Ankunft = voller Reset.
        let t3 = t1 + Duration::from_millis(5000);
        npc_tick(
            &mut w,
            &cfg,
            &npccfg,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t3,
            wall(),
            100,
            20.0,
        );
        let boss = &w.npcs["npc_boss"];
        assert_eq!(boss.status, NpcStatus::Alive, "Ankunft = voller Reset");
        assert_eq!(boss.hp, boss.max_hp, "volle HP-Regeneration (§20)");
    }

    /// §20: un-interruptierbarer Evade/Return — kehrende NPCs greifen nicht
    /// an und sind nie Ziel (weder Aggro noch Verfolgung).
    #[test]
    fn returning_npc_is_uninterruptible() {
        let cfg = combat_cfg();
        let npccfg = npc_cfg();
        let mut w = World::new();
        let (mut a, _) = player("a", 100);
        a.x = 50.5; // nah am NPC → Aggro wäre möglich, wenn er angriffe
        let mut n = npc("npc_1", 50.0, 0.0, "normal");
        n.status = NpcStatus::Returning; // bereits im Return
        n.hp = 50;
        n.home_x = 0.0; // weit weg → bleibt während des Tests Returning
        n.home_y = 0.0;
        insert(&mut w, n);
        let t1 = Instant::now();
        w.players.insert("a".into(), a);
        npc_tick(
            &mut w,
            &cfg,
            &npccfg,
            &mut ScriptedRng::from(&[0.8, 0.9]),
            t1,
            wall(),
            1,
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].status, NpcStatus::Returning);
        assert!(
            w.npcs["npc_1"].target_id.is_none(),
            "keine neue Aggro während des Return"
        );
    }

    /// §21 Respawn: Rückkehr dauert dann, wenn der Timestamp "in der
    /// Zukunft" liegt, aber abgelaufen ist → NPC aufersteht korrekt.
    #[test]
    fn respawn_after_persists_across_realm_restart() {
        // Zustand nach "Realm-Neustart": tot mit Rest-Timer.
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.status = NpcStatus::Dead;
        n.respawn_after = Some(wall() + Duration::from_millis(1000));
        let mut w = World::new();
        insert(&mut w, n);
        // Vor Ablauf kein Respawn.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            Instant::now(),
            wall() + Duration::from_millis(500),
            1,
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].status, NpcStatus::Dead);
        // Nach Ablauf Respawn (volle HP, an Home-Position, kein Claim).
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.8, 0.9]),
            Instant::now(),
            wall() + Duration::from_millis(2000),
            1,
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].status, NpcStatus::Alive);
        assert_eq!(w.npcs["npc_1"].hp, w.npcs["npc_1"].max_hp);
        assert_eq!(w.npcs["npc_1"].x, w.npcs["npc_1"].home_x);
        assert!(w.npcs["npc_1"].respawn_after.is_none());
        assert!(w.npcs["npc_1"].claimed_by.is_none());
    }

    /// §18: nicht angreifbare NPCs (attackable=false) werden nicht
    /// abgegriffen; kein Combat-Zustand entsteht.
    #[test]
    fn non_attackable_npc_rejects_start() {
        let mut w = World::new();
        let mut n = npc("npc_1", 1.0, 0.0, "normal");
        n.attackable = false;
        insert(&mut w, n);
        // Aggro-Trigger wird trotzdem nicht gesetzt (Handler prüft attackable).
        aggro_trigger(&mut w, "npc_1", "a", &npc_cfg());
        // Handler-Validierung: attackable=false → kein gültiger Start.
        let ok = w
            .npcs
            .get("npc_1")
            .is_some_and(|n| n.status == NpcStatus::Alive && n.effective_attackable());
        assert!(!ok);
    }

    // ------------------------------------------------------------------
    // Stehverhalten (docs/NPC_Verhalten.md)
    // ------------------------------------------------------------------

    /// Friedlicher Wander-NPC (wie ein Stadt-Bürger): move_speed 4.0 ×
    /// Faktor 0.4 → 1.6 m/s; Tick 100 ms → Schritt 0.16 m.
    fn wander_npc_with(idle_min_ms: u64, idle_max_ms: u64, at: Instant) -> Npc {
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.aggressive = false;
        n.attackable = false;
        n.behavior = BehaviorState {
            kind: BehaviorKind::Wander,
            wander_radius: 4.0,
            idle_min_ms,
            idle_max_ms,
            phase: BehaviorPhase::Idle,
            dest: None,
            next_move_at: Some(at),
            patrol_index: 0,
            ..Default::default()
        };
        n
    }

    fn def_row(id: &str) -> db::NpcDefRow {
        db::NpcDefRow {
            id: id.into(),
            name: id.into(),
            kind: "normal".into(),
            attackable: true,
            aggressive: true,
            aggro_range: 8.0,
            attack_range: 1.5,
            attack_duration_ms: 1500,
            weapon_damage: 10,
            weapon_skill: 1,
            armor: 0,
            max_hp: 100,
            move_speed: 4.0,
            respawn_ms: None,
            faction: None,
            exp_reward: 100,
            level: 1,
            loot_table_id: None,
        }
    }

    fn spawn_row(id: i64) -> db::NpcSpawnRow {
        db::NpcSpawnRow {
            id,
            monster_id: "m1".into(),
            zone_id: 0,
            home_x: 0.0,
            home_y: 0.0,
            home_radius: 5.0,
            leash_radius: 15.0,
            attackable: None,
            aggressive: None,
            respawn_ms: None,
            pack_id: None,
            behavior: None,
            wander_radius: None,
            idle_min_ms: None,
            idle_max_ms: None,
            patrol_json: None,
            flee_below_pct: None,
        }
    }

    /// §6.4: `none` bewegt nichts und verbraucht KEINE Zufallszahlen — ein
    /// Script-RNG ohne Werte würde bei jedem Zugriff panic("exhausted").
    #[test]
    fn behavior_none_moves_nothing_and_consumes_no_rng() {
        let mut w = World::new();
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.aggressive = false;
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            Instant::now() + Duration::from_secs(600),
            wall(),
            100,
            20.0,
        );
        assert_eq!((w.npcs["npc_1"].x, w.npcs["npc_1"].y), (0.0, 0.0));
    }

    /// §3 wander: erst Standpause, dann zufälliges Ziel im Kreis — Winkel-
    /// und Radius-Werte sind durch den Script-RNG exakt bestimmt; ein
    /// Bewegungsschritt läuft noch im Entscheidungs-Tick; `face` folgt der
    /// Richtung (§5).
    #[test]
    fn wander_waits_then_picks_destination_inside_radius() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = wander_npc_with(1000, 1000, t0);
        n.behavior.next_move_at = Some(t0 + Duration::from_millis(500));
        insert(&mut w, n);
        // Vor Ablauf der Pause: keine Bewegung, kein RNG (leerer Script-RNG).
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0 + Duration::from_millis(100),
            wall(),
            100,
            20.0,
        );
        assert_eq!((w.npcs["npc_1"].x, w.npcs["npc_1"].y), (0.0, 0.0));
        assert_eq!(w.npcs["npc_1"].behavior.phase, BehaviorPhase::Idle);
        // Nach der Pause: Winkel 0.25 × TAU = +Y, Radius sqrt(0.25) × 4 = 2.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.25, 0.25]),
            t0 + Duration::from_millis(600),
            wall(),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        let (dx, dy) = n.behavior.dest.expect("Ziel gewählt");
        assert!(
            dx.abs() < 1e-9 && (dy - 2.0).abs() < 1e-9,
            "Ziel (+Y, r=2), got {dx},{dy}"
        );
        assert!(
            dist(n.home_x, n.home_y, dx, dy) <= 4.0 + 1e-9,
            "Ziel innerhalb wander_radius (§6.1)"
        );
        assert!(
            (n.x - 0.0).abs() < 1e-9 && (n.y - 0.16).abs() < 1e-9,
            "got {}",
            n.y
        );
        assert!(
            (n.face - std::f64::consts::FRAC_PI_2).abs() < 1e-6,
            "face folgt der Bewegungsrichtung"
        );
    }

    /// §3: Ankunft im Moving → Idle mit neuer zufälliger Standpause
    /// (1 RNG-Wert: min 1000 + 2000 × 0.5 = 2000 ms).
    #[test]
    fn wander_arrival_switches_to_idle_with_new_pause() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = wander_npc_with(1000, 3000, t0);
        n.y = 1.0;
        n.behavior.phase = BehaviorPhase::Moving;
        n.behavior.dest = Some((0.0, 1.1));
        n.behavior.next_move_at = None;
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.5]),
            t0,
            wall(),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!(n.behavior.phase, BehaviorPhase::Idle);
        assert!(n.behavior.dest.is_none());
        assert!((n.y - 1.1).abs() < 1e-9, "Ziel wird exakt erreicht");
        assert_eq!(
            n.behavior.next_move_at,
            Some(t0 + Duration::from_millis(2000)),
            "neue Standpause aus idle_roll"
        );
    }

    /// §3 patrol: feste Route, Index rückt je Entscheidung weiter und wählt
    /// nach dem letzten Wegpunkt zyklisch den ersten.
    #[test]
    fn patrol_walks_route_cyclically() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.aggressive = false;
        n.attackable = false;
        n.behavior = BehaviorState {
            kind: BehaviorKind::Patrol,
            patrol_points: vec![(3.0, 0.0), (6.0, 0.0)],
            idle_min_ms: 0,
            idle_max_ms: 0,
            phase: BehaviorPhase::Idle,
            next_move_at: Some(t0),
            ..Default::default()
        };
        insert(&mut w, n);
        // Tick 1: Entscheidung Wegpunkt (3,0), Index → 1; Schritt 1.6 m.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            1000,
            20.0,
        );
        {
            let n = &w.npcs["npc_1"];
            assert_eq!(n.behavior.dest, Some((3.0, 0.0)));
            assert_eq!(n.behavior.patrol_index, 1);
            assert!((n.x - 1.6).abs() < 1e-9, "got {}", n.x);
        }
        // Tick 2: Restdistanz 1.4 < Schrittweite → Ankunft → Idle (Pause 0,
        // ein RNG-Wert für den Roll).
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.0]),
            t0 + Duration::from_millis(1000),
            wall(),
            1000,
            20.0,
        );
        assert_eq!(w.npcs["npc_1"].x, 3.0);
        assert_eq!(w.npcs["npc_1"].behavior.phase, BehaviorPhase::Idle);
        // Tick 3: nächster Wegpunkt (6,0), Index wählt zyklisch zurück auf 0.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0 + Duration::from_millis(2000),
            wall(),
            1000,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!(n.behavior.dest, Some((6.0, 0.0)));
        assert_eq!(
            n.behavior.patrol_index, 0,
            "zyklisch: nach dem letzten kommt der erste"
        );
    }

    /// §2: ein Kampfziel pausiert das Verhalten vollständig — die
    /// Combat-Verfolgung (§18/§20) läuft unverändert, Verhaltens-Ziel und
    /// -Zeitschranke bleiben unangetastet.
    #[test]
    fn combat_target_pauses_behavior_without_cancelling_it() {
        let t0 = Instant::now();
        let mut w = World::new();
        let (mut p, _rx) = player("p1", 100);
        p.x = 50.0;
        w.players.insert("p1".into(), p);
        let mut n = wander_npc_with(1000, 1000, t0);
        n.behavior.next_move_at = Some(t0); // Pause wäre abgelaufen
        n.target_id = Some("p1".into()); // aktives Kampfziel → Verhalten pausiert
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert!(
            (n.x - 0.4).abs() < 1e-9,
            "Verfolgung unverändert, got {}",
            n.x
        );
        assert_eq!(n.behavior.phase, BehaviorPhase::Idle);
        assert!(
            n.behavior.dest.is_none(),
            "keine Verhaltens-Entscheidung im Kampf"
        );
        assert_eq!(
            n.behavior.next_move_at,
            Some(t0),
            "Zeitschranke unangetastet"
        );
    }

    /// §2: Rückkehr-Ankunft = Idle an Home, Patrol-Index 0, neue Pause —
    /// ohne RNG-Verbrauch (leerer Script-RNG als Beweis).
    #[test]
    fn return_arrival_resets_behavior_to_idle_at_start() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = npc("npc_1", 5.0, 0.0, "normal");
        n.status = NpcStatus::Returning;
        n.behavior = BehaviorState {
            kind: BehaviorKind::Patrol,
            patrol_points: vec![(3.0, 0.0), (6.0, 0.0)],
            idle_min_ms: 2000,
            idle_max_ms: 2000,
            phase: BehaviorPhase::Moving,
            dest: Some((10.0, 10.0)),
            next_move_at: None,
            patrol_index: 2,
            ..Default::default()
        };
        insert(&mut w, n);
        // Return-Schritt 5 m/s × 1 s = 5 m → exakt Home → Ankunft = Reset.
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            1000,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!(n.status, NpcStatus::Alive);
        assert_eq!(n.behavior.phase, BehaviorPhase::Idle);
        assert!(n.behavior.dest.is_none());
        assert_eq!(
            n.behavior.patrol_index, 0,
            "Route beginnt nach Rückkehr von vorn"
        );
        assert_eq!(
            n.behavior.next_move_at,
            Some(t0 + Duration::from_millis(2000))
        );
    }

    /// §2: Respawn behält die Content-Konfiguration, startet aber Idle an
    /// Home mit frischer Pause — kein RNG.
    #[test]
    fn respawn_resets_behavior_and_keeps_content_config() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = npc("npc_1", 8.0, 0.0, "normal");
        n.status = NpcStatus::Dead;
        n.respawn_after = Some(wall());
        n.behavior = BehaviorState {
            kind: BehaviorKind::Wander,
            wander_radius: 4.0,
            idle_min_ms: 3000,
            idle_max_ms: 3000,
            phase: BehaviorPhase::Moving,
            dest: Some((8.0, 0.0)),
            next_move_at: Some(t0),
            patrol_index: 1,
            ..Default::default()
        };
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall() + Duration::from_millis(1),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!(n.status, NpcStatus::Alive);
        assert_eq!((n.x, n.y), (n.home_x, n.home_y), "Respawn an Home");
        assert_eq!(
            n.behavior.kind,
            BehaviorKind::Wander,
            "Content-Konfiguration bleibt"
        );
        assert_eq!(n.behavior.wander_radius, 4.0);
        assert_eq!(n.behavior.phase, BehaviorPhase::Idle);
        assert!(n.behavior.dest.is_none());
        assert_eq!(n.behavior.patrol_index, 0);
        assert_eq!(
            n.behavior.next_move_at,
            Some(t0 + Duration::from_millis(3000))
        );
    }

    /// §4: Loader-Validierung — unbekannte Typen, ungültiges JSON, zu
    /// wenige Wegpunkte, Radius-Clamp, Pausen-Vertauschung; Rückfall ist
    /// immer stillstehen, der NPC bleibt benutzbar.
    #[test]
    fn build_npcs_validates_behavior_content() {
        let defs = [def_row("m1")];
        let spawns = [
            {
                let mut s = spawn_row(1);
                s.behavior = Some("Spazieren".into());
                s
            },
            {
                let mut s = spawn_row(2);
                s.behavior = Some("wander".into());
                s
            },
            {
                let mut s = spawn_row(3);
                s.behavior = Some("wander".into());
                s.wander_radius = Some(50.0);
                s
            },
            {
                let mut s = spawn_row(4);
                s.behavior = Some("wander".into());
                s.wander_radius = Some(-2.0);
                s
            },
            {
                let mut s = spawn_row(5);
                s.idle_min_ms = Some(9000);
                s.idle_max_ms = Some(1000);
                s
            },
            {
                let mut s = spawn_row(6);
                s.behavior = Some("patrol".into());
                s.patrol_json = Some("[[3,0],[6,0]]".into());
                s
            },
            {
                let mut s = spawn_row(7);
                s.behavior = Some("patrol".into());
                s.patrol_json = Some("[[3,0],[20,0]]".into());
                s
            },
            {
                let mut s = spawn_row(8);
                s.behavior = Some("patrol".into());
                s.patrol_json = Some("quatsch".into());
                s
            },
        ];
        let built = build_npcs(&defs, &spawns, &[], &npc_cfg());
        let b = |id: i64| {
            built
                .get(&npc_id(id))
                .expect("Spawn gebaut")
                .behavior
                .clone()
        };
        assert_eq!(b(1).kind, BehaviorKind::None, "unbekanntes behavior → none");
        assert_eq!(
            b(2).wander_radius,
            5.0,
            "Default: min(home 5, 0.9×leash 13.5)"
        );
        assert_eq!(
            (b(2).idle_min_ms, b(2).idle_max_ms),
            (4000, 12000),
            "Config-Defaults"
        );
        assert_eq!(b(3).wander_radius, 13.5, "clamp auf 0.9 × leash");
        assert_eq!(b(4).wander_radius, 0.0, "negativ → 0");
        assert_eq!(
            (b(5).idle_min_ms, b(5).idle_max_ms),
            (1000, 9000),
            "min > max → vertauscht"
        );
        let p6 = b(6);
        assert_eq!(p6.kind, BehaviorKind::Patrol);
        assert_eq!(p6.patrol_points, vec![(3.0, 0.0), (6.0, 0.0)]);
        assert_eq!(
            b(7).kind,
            BehaviorKind::None,
            "< 2 gültige Wegpunkte → none"
        );
        assert!(
            b(7).patrol_points.is_empty(),
            "unbenutzbare Route wird geleert"
        );
        assert_eq!(b(8).kind, BehaviorKind::None, "ungültiges JSON → none");
    }

    /// §5: `face` liegt auf STATE (broadcast_state) — reine Darstellung,
    /// kein neuer Nachrichtentyp.
    #[test]
    fn broadcast_state_carries_face() {
        let mut w = World::new();
        let (p, mut rx) = player("a", 100);
        w.players.insert("a".into(), p);
        let mut n = npc("npc_1", 1.0, 0.0, "normal");
        n.face = 1.25;
        insert(&mut w, n);
        broadcast_state(&mut w, "npc_1", 20.0);
        let m = rx.try_recv().expect("STATE-Frame");
        assert!(m.contains("\"face\":1.25"), "face liegt auf STATE, got {m}");
    }

    // ------------------------------------------------------------------
    // Monster-Verhalten V2 (docs/NPC_Verhalten.md Teil II)
    // ------------------------------------------------------------------

    /// §11 Kolonne: der Follower rückt mit voller move_speed auf den
    /// Anführer auf (Tick 100 ms → 0,4 m), steht innerhalb des Abstandes
    /// still und verlässt nie die eigene Leash-Kappe — alles OHNE
    /// RNG-Verbrauch (leerer Script-RNG als Beweis).
    #[test]
    fn pack_patrol_follower_closes_up_without_rng() {
        let t0 = Instant::now();
        let patrol_idle_far = || BehaviorState {
            kind: BehaviorKind::Patrol,
            patrol_points: vec![(5.0, 0.0), (7.0, 0.0)],
            idle_min_ms: 4000,
            idle_max_ms: 4000,
            next_move_at: Some(t0 + Duration::from_secs(600)),
            ..Default::default()
        };
        // Szenario 1: Abstand 10 m > 2,5 m → ein Schritt von 0,4 m.
        let mut w = World::new();
        let mut leader = npc("npc_4", 10.0, 0.0, "normal");
        leader.pack_id = Some("p1".into());
        leader.behavior = patrol_idle_far();
        let mut follower = npc("npc_5", 0.0, 0.0, "normal");
        follower.pack_id = Some("p1".into());
        follower.behavior = patrol_idle_far();
        insert(&mut w, leader);
        insert(&mut w, follower);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            100,
            20.0,
        );
        assert!(
            (w.npcs["npc_5"].x - 0.4).abs() < 1e-9,
            "got {}",
            w.npcs["npc_5"].x
        );
        assert_eq!(w.npcs["npc_4"].x, 10.0, "Anführer in Idle-Pause");
        // Szenario 2: innerhalb NPC_FOLLOW_SPACING (2,5 m) → kein Schritt.
        let mut w = World::new();
        let mut leader = npc("npc_4", 1.0, 0.0, "normal");
        leader.pack_id = Some("p1".into());
        leader.behavior = patrol_idle_far();
        let mut follower = npc("npc_5", 0.0, 0.0, "normal");
        follower.pack_id = Some("p1".into());
        follower.behavior = patrol_idle_far();
        insert(&mut w, leader);
        insert(&mut w, follower);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            100,
            20.0,
        );
        assert_eq!((w.npcs["npc_5"].x, w.npcs["npc_5"].y), (0.0, 0.0));
        // Szenario 3: Anführer außerhalb der eigenen Kappe (2,0 m) → Ziel
        // wird auf die Kappe projektiert, der Follower überschreitet sie nie.
        // Hier gilt ein Abstand von 0,5 m (Konfig), damit der projektierte
        // Zielpunkt (2,0) außerhalb des Stehabstands liegt.
        let mut w = World::new();
        let mut leader = npc("npc_4", 20.0, 0.0, "normal");
        leader.pack_id = Some("p1".into());
        leader.behavior = patrol_idle_far();
        let mut follower = npc("npc_5", 0.0, 0.0, "normal");
        follower.pack_id = Some("p1".into());
        follower.behavior = BehaviorState {
            cap: 2.0,
            ..patrol_idle_far()
        };
        insert(&mut w, leader);
        insert(&mut w, follower);
        let mut cfg3 = npc_cfg();
        cfg3.follow_spacing = 0.5;
        npc_tick(
            &mut w,
            &combat_cfg(),
            &cfg3,
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            100,
            20.0,
        );
        let n = &w.npcs["npc_5"];
        assert!((n.x - 0.4).abs() < 1e-9, "Schritt zur Kappe, got {}", n.x);
        assert!(
            dist(n.home_x, n.home_y, n.x, n.y) <= 2.0 + 1e-9,
            "Kappe hält (§6.1)"
        );
    }

    /// §11: ist der kleinste Key tot, übernimmt der nächste lebende
    /// Patrol-Key und läuft die eigene Route weiter (Patrol-Entscheidung
    /// ohne RNG).
    #[test]
    fn dead_leader_promotes_next_patrol_member() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut first = npc("npc_1", 0.0, 0.0, "normal");
        first.pack_id = Some("p1".into());
        first.status = NpcStatus::Dead;
        first.behavior = BehaviorState {
            kind: BehaviorKind::Patrol,
            patrol_points: vec![(5.0, 0.0), (7.0, 0.0)],
            ..Default::default()
        };
        let mut second = npc("npc_2", 0.0, 0.0, "normal");
        second.pack_id = Some("p1".into());
        second.behavior = BehaviorState {
            kind: BehaviorKind::Patrol,
            patrol_points: vec![(5.0, 0.0), (7.0, 0.0)],
            next_move_at: Some(t0),
            ..Default::default()
        };
        insert(&mut w, first);
        insert(&mut w, second);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            1000,
            20.0,
        );
        let n = &w.npcs["npc_2"];
        assert_eq!(n.behavior.dest, Some((5.0, 0.0)), "übernimmt als Anführer");
        assert!(
            (n.x - 1.6).abs() < 1e-9,
            "Schritt 4.0 × 0.4 × 1 s, got {}",
            n.x
        );
    }

    /// §13: unter der Flucht-Schwelle mit aktivem Ziel flieht der NPC
    /// Richtung Home (Tempo move_speed × 1.15), greift NICHT an, behält
    /// Ziel und Angriffsbarkeit und dreht `face` in Fluchtrichtung.
    #[test]
    fn flee_triggers_toward_home_and_suppresses_attack() {
        let t0 = Instant::now();
        let mut w = World::new();
        let (mut p, _rx) = player("p1", 100);
        p.x = 8.3; // in Reichweite — ohne Flucht wäre hier ein Angriff
        w.players.insert("p1".into(), p);
        let mut n = npc("npc_1", 0.0, 0.0, "normal"); // Home (0,0), home_radius 5 …
        n.x = 8.0; // … NPC steht 8 m weg (außerhalb home_radius) und flieht
        n.hp = 20; // 20 % ≤ Schwelle 30 %
        n.target_id = Some("p1".into());
        n.last_attack = t0 - Duration::from_secs(10); // Angriffs-Cooldown frei
        n.behavior.flee_pct = 30;
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!(w.players["p1"].hp, 100, "kein Angriff während Flucht");
        assert!(
            (n.x - 7.54).abs() < 1e-9,
            "4.0 × 1.15 × 0.1 s Richtung Home, got {}",
            n.x
        );
        assert!(n.behavior.fleeing, "Flucht aktiv und sticky");
        assert_eq!(n.target_id.as_deref(), Some("p1"), "Ziel bleibt (§13)");
        assert!(n.attackable, "Fliehender bleibt angreifbar (§13)");
        assert!(
            (n.face - std::f64::consts::PI).abs() < 1e-6,
            "face in Fluchtrichtung (−X), got {}",
            n.face
        );
    }

    /// §13: Ankunft an Home = vollständiger Kampf-Reset wie bei Evade/Return
    /// (volle HP, Ziel weg, Idle, Flucht-Flag aus) — Broadcast inklusive.
    #[test]
    fn flee_arrival_at_home_fully_resets_combat() {
        let t0 = Instant::now();
        let mut w = World::new();
        let (mut p, _rx) = player("p1", 100);
        p.x = 0.5;
        w.players.insert("p1".into(), p);
        let mut n = npc("npc_1", 0.0, 0.0, "normal"); // Home (0,0) …
        n.x = 0.2; // … NPC steht knapp davor und landet im gleichen Tick
        n.hp = 10;
        n.target_id = Some("p1".into());
        n.behavior.flee_pct = 30;
        n.behavior.fleeing = true;
        // Idle-Terminal des Resets explizit setzen (Fixture-Default wäre 0):
        // Ankunft = Idle mit erster Standpause ab now (wie §3).
        n.behavior.idle_min_ms = 4000;
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[]),
            t0,
            wall(),
            1000,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!((n.x, n.y), (0.0, 0.0), "landet exakt an Home");
        assert_eq!(n.hp, n.max_hp, "volle Regeneration wie §20");
        assert!(n.target_id.is_none(), "Kampf endet an Home");
        assert!(!n.behavior.fleeing, "Flucht-Flag aus");
        assert_eq!(n.behavior.phase, BehaviorPhase::Idle);
        assert_eq!(
            n.behavior.next_move_at,
            Some(t0 + Duration::from_millis(4000))
        );
    }

    fn def_row_kind(id: &str, kind: &str) -> db::NpcDefRow {
        let mut d = def_row(id);
        d.kind = kind.into();
        d
    }

    /// §13/§4: Content-Validierung der Flucht-Schwelle — nur `normal`-Arten
    /// mit Wert 1–99 übernehmen; Boss/Named und Werte außerhalb warnen auf
    /// „flieht nie“ zurück.
    #[test]
    fn build_npcs_validates_flee_content() {
        let defs = [
            def_row_kind("m1", "normal"),
            def_row_kind("m2", "named"),
            def_row_kind("m3", "boss"),
        ];
        let mut s = |id: i64, monster: &str, flee: Option<i32>| {
            let mut r = spawn_row(id);
            r.monster_id = monster.into();
            r.flee_below_pct = flee;
            r
        };
        let spawns = [
            s(11, "m1", Some(30)),
            s(12, "m2", Some(30)),
            s(13, "m3", Some(30)),
            s(14, "m1", Some(150)),
            s(15, "m1", Some(-5)),
            s(16, "m1", Some(0)),
            s(17, "m1", None),
        ];
        let built = build_npcs(&defs, &spawns, &[], &npc_cfg());
        let f = |id: i64| {
            built
                .get(&npc_id(id))
                .expect("Spawn gebaut")
                .behavior
                .flee_pct
        };
        assert_eq!(f(11), 30, "normal übernimmt gültige Schwelle");
        assert_eq!(f(12), 0, "Named flieht nie");
        assert_eq!(f(13), 0, "Boss flieht nie");
        assert_eq!(f(14), 0, "> 99 → aus");
        assert_eq!(f(15), 0, "negativ → aus");
        assert_eq!(f(16), 0, "0 = aus wie NULL");
        assert_eq!(f(17), 0, "NULL = aus");
    }

    /// §14: Respawn-Streuung setzt genau zwei RNG-Werte und hält den Punkt
    /// innerhalb home_radius × Faktor (Winkel 0.25 × TAU = +Y,
    /// Radius √0.25 × 5 × 1 = 2.5).
    #[test]
    fn respawn_jitter_consumes_two_rng_within_home_radius() {
        let t0 = Instant::now();
        let mut cfg = npc_cfg();
        cfg.respawn_jitter = 1.0;
        let mut w = World::new();
        let mut n = npc("npc_1", 8.0, 0.0, "normal");
        n.status = NpcStatus::Dead;
        n.respawn_after = Some(wall());
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &cfg,
            &mut ScriptedRng::from(&[0.25, 0.25]),
            t0,
            wall() + Duration::from_millis(1),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!(n.status, NpcStatus::Alive);
        assert!((n.x - 8.0).abs() < 1e-9, "cos(π/2) ≈ 0, got {}", n.x);
        assert!((n.y - 2.5).abs() < 1e-9, "sin(π/2) × 2.5, got {}", n.y);
        assert!(
            dist(n.home_x, n.home_y, n.x, n.y) <= 5.0 + 1e-9,
            "innerhalb home_radius (§14)"
        );
    }

    /// §14/§6.4: Faktor 0 (und Radius 0) → exakt Home und KEIN RNG-Verbrauch
    /// (leerer Script-RNG als Beweis) — bit-exakter V1-Weg.
    #[test]
    fn respawn_without_jitter_stays_exact_and_uses_no_rng() {
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = npc("npc_1", 8.0, 0.0, "normal");
        n.status = NpcStatus::Dead;
        n.respawn_after = Some(wall());
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(), // Fixture-Default respawn_jitter = 0.0
            &mut ScriptedRng::from(&[]),
            t0,
            wall() + Duration::from_millis(1),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        assert_eq!((n.x, n.y), (n.home_x, n.home_y), "Faktor 0 = exakt Home");
        assert!(!n.behavior.fleeing, "Respawn löscht auch das Flucht-Flag");
    }

    /// §12: wandernde Pack-Mitglieder bekommen die Home des Anführers als
    /// Lager-Punkt; Solos behalten die eigene Home. Ein Ziel außerhalb der
    /// eigenen Kappe wird auf 0,9 × leash projektiert (§6.1/§12).
    #[test]
    fn pack_wander_uses_camp_and_clamps_destination() {
        let defs = [def_row("m1")];
        let mut mk = |id: i64, hx: f64, hy: f64, pack: Option<&str>| {
            let mut r = spawn_row(id);
            r.behavior = Some("wander".into());
            r.home_x = hx;
            r.home_y = hy;
            r.pack_id = pack.map(str::to_string);
            r
        };
        let spawns = [
            mk(21, 10.0, 10.0, Some("p1")),
            mk(22, 14.0, 10.0, Some("p1")),
            mk(23, 0.0, 0.0, None),
        ];
        let built = build_npcs(&defs, &spawns, &[], &npc_cfg());
        let camp = |id: i64| built.get(&npc_id(id)).expect("Spawn gebaut").behavior.camp;
        assert_eq!(camp(21), (10.0, 10.0), "Anführer: eigene Home");
        assert_eq!(
            camp(22),
            (10.0, 10.0),
            "Pack-Mitglied: Lager = Anführer-Home"
        );
        assert_eq!(camp(23), (0.0, 0.0), "Solo: eigene Home wie V1");
        // Projektion: fernes Lager (100,100), Kappe 13,5 → das Ziel liegt auf
        // der Kappe in Richtung Lager (45°), nie dahinter (§6.1/§12).
        let t0 = Instant::now();
        let mut w = World::new();
        let mut n = npc("npc_1", 0.0, 0.0, "normal");
        n.aggressive = false;
        n.behavior = BehaviorState {
            kind: BehaviorKind::Wander,
            wander_radius: 5.0,
            idle_min_ms: 1000,
            idle_max_ms: 1000,
            cap: 13.5,
            camp: (100.0, 100.0),
            next_move_at: Some(t0),
            ..Default::default()
        };
        insert(&mut w, n);
        npc_tick(
            &mut w,
            &combat_cfg(),
            &npc_cfg(),
            &mut ScriptedRng::from(&[0.0, 0.0]),
            t0,
            wall(),
            100,
            20.0,
        );
        let n = &w.npcs["npc_1"];
        let (dx, dy) = n.behavior.dest.expect("Ziel gewählt");
        let on_cap = 13.5 / 2.0_f64.sqrt(); // 45°-Richtung, exakt auf der Kappe
        assert!(
            (dx - on_cap).abs() < 1e-9 && (dy - on_cap).abs() < 1e-9,
            "auf die Kappe projektiert, got {dx},{dy}"
        );
        assert!(
            dist(n.home_x, n.home_y, dx, dy) <= 13.5 + 1e-9,
            "Kappe hält (§6.1)"
        );
    }
}
