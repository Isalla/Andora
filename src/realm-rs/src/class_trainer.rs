// class_trainer — Klassentrainer: Angebot und Grundklassenwahl (L3)
// (docs/Klassensystem.md, Abschnitt „Umsetzung Klassentrainer“, 15.12.2026).
//
// Die zwei NPC_TALK-Aktionen `class_offers` und `class_choose` hängen an
// der bestehenden NPC_TALK/NPC_TEXT-Leitung (keine neue Protokoll-ID). Die
// Klassenregeln selbst liegen ausschließlich in `class.rs`
// (`try_class_choice`, unverändert); dieses Modul prüft NPC-Rolle
// (`world.trainer_spawns`, Migration 034), Reichweite (gleicher cfg-Wert
// wie beim Handel) und Zustand, und übersetzt Ergebnisse in stabile
// reasons. Der Client sendet nur Kennungen und Absicht.
//
// Persistenz: Erfolg markiert die Komponente `Progression` dirty — die
// Führung läuft über den bestehenden Spool/Snapshot-Pfad
// (`write_character_class` schreibt im normalen Snapshot mit); kein
// direkter DB-Schreibpfad, `save_character_class` bleibt ungenutzt.
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::class::{ClassStatus, ClassChoiceResult, TutorialPhase, CLASS_CHOICE_LEVEL};
use crate::npc::NpcStatus;
use crate::protocol::{s2c, Frame};
use crate::world::Shared;

/// Stabil antwortbarer Grundklassenname: ausschließlich der exakte
/// kanonische Name (fail-closed). Das tolerante `from_db_name`-Nach-
/// schlagen gilt hier bewusst NICHT — der Client wählt Kennungen, keine
/// Schreibvarianten.
fn canonical_choice(raw: &str) -> Option<ClassStatus> {
    ClassStatus::BASE_CLASSES
        .into_iter()
        .find(|c| c.canonical_db_name() == raw)
}

/// Tutorial-Phase → kanonischer Grundklassenname (Angebot/Anzeige).
fn phase_name(ph: TutorialPhase) -> &'static str {
    ph.to_status().canonical_db_name()
}

/// Tutorial-Phasen, die ein Abenteurer bis `level` durchlebt hat, in
/// Erlebungsreihenfolge (levelabgeleitet, docs/Klassensystem.md §1–4).
fn experienced_phases(level: u32) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for l in 1..=level.min(8) {
        if let Some(ph) = ClassStatus::Adventurer.tutorial_phase(l) {
            let name = phase_name(ph);
            if out.last() != Some(&name) {
                out.push(name);
            }
        }
    }
    out
}

fn reject(tx: &mpsc::UnboundedSender<String>, seq: i64, action: &str, npc_id: &str, reason: &str) {
    let _ = tx.send(
        Frame::new(
            seq,
            s2c::NPC_TEXT,
            json!({"ok": false, "action": action, "npc_id": npc_id, "reason": reason}),
        )
        .encode(),
    );
}

fn dist(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    ((ax - bx) * (ax - bx) + (ay - by) * (ay - by)).sqrt()
}

/// Behandlung der beiden Klassenaktionen (Routing in handlers.rs).
/// Gates in dieser Reihenfolge: Verbindung → NPC existiert → Trainerrolle
/// → NPC lebendig → Spieler lebendig → Reichweite.
/// Alle Antworten laufen über S2C 8 NPC_TEXT mit `seq`-Korrelation.
pub async fn handle(
    shared: &Shared,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &Value,
    pickup_radius: f64,
) {
    let action = data
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let npc_id = data
        .get("npc_id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let mut world = shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    // — Gates (beide Aktionen gemeinsam) —
    let Some(npc) = world.npcs.get(&npc_id) else {
        reject(tx, seq, &action, &npc_id, "unknown_npc");
        return;
    };
    if !world.trainer_spawns.contains(&npc.spawn_id) {
        if let Some(me) = world.players.get(&pid) {
            crate::security::log_reject(
                Some(me),
                conn_id,
                &crate::security::RejectInfo {
                    reason: "trainer_not_a_trainer".into(),
                    msg_type: crate::protocol::c2s::NPC_TALK,
                    detail: format!("action={action}"),
                },
                0,
            );
        }
        reject(tx, seq, &action, &npc_id, "not_a_trainer");
        return;
    }
    if npc.status != NpcStatus::Alive {
        reject(tx, seq, &action, &npc_id, "npc_unavailable");
        return;
    }
    let Some(player) = world.players.get(&pid) else {
        return;
    };
    if player.hp <= 0 {
        reject(tx, seq, &action, &npc_id, "character_dead");
        return;
    }
    if dist(player.x, player.y, npc.x, npc.y) > pickup_radius {
        reject(tx, seq, &action, &npc_id, "out_of_range");
        return;
    }

    if action == "class_offers" {
        // Reine Information aus serverseitigem Zustand — keine Mutation.
        let payload = json!({
            "ok": true, "action": action, "npc_id": npc_id,
            "level": player.level, "choice_level": CLASS_CHOICE_LEVEL,
            "chosen": player.class.is_base_class(),
            "current": player.class.canonical_db_name(),
            "tutorial": player.class.tutorial_phase(player.level).map(phase_name),
            "experienced": experienced_phases(player.level),
            "classes": ClassStatus::BASE_CLASSES.iter().map(|c| json!({
                "class": c.canonical_db_name(),
                "name": c.display_name(),
                "attributes": [c.primary_attributes().0, c.primary_attributes().1],
            })).collect::<Vec<Value>>(),
        });
        let _ = tx.send(Frame::new(seq, s2c::NPC_TEXT, payload).encode());
        return;
    }

    // — class_choose —
    let raw = data
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let Some(chosen) = canonical_choice(&raw) else {
        reject(tx, seq, &action, &npc_id, "invalid_class");
        return;
    };
    let Some(player) = world.players.get_mut(&pid) else {
        return;
    };
    match crate::class::try_class_choice(&mut player.class, player.level, chosen) {
        ClassChoiceResult::Ok => {
            // Tutorial endet automatisch (levelabgeleitet); der kanonische
            // Name wandert ins DB-Feld, dirty führt über den Spool.
            player.char_class = chosen.canonical_db_name().to_string();
            player.last_activity = std::time::Instant::now();
            player.mark_dirty(crate::persist::PersistComponent::Progression);
            let _ = tx.send(
                Frame::new(
                    seq,
                    s2c::NPC_TEXT,
                    json!({
                        "ok": true, "action": action, "npc_id": npc_id,
                        "class": chosen.canonical_db_name(), "name": chosen.display_name(),
                        "level": player.level,
                    }),
                )
                .encode(),
            );
        }
        ClassChoiceResult::ErrBelowLevel => {
            reject(tx, seq, &action, &npc_id, "below_level");
        }
        ClassChoiceResult::ErrAlreadyChosen => {
            reject(tx, seq, &action, &npc_id, "already_chosen");
        }
        // Von diesem Pfad unerreichbar (nur kanonische Grundklassen
        // passieren `canonical_choice`); bleibt als Regel-Rückfall stabil.
        ClassChoiceResult::ErrInvalidClass => {
            reject(tx, seq, &action, &npc_id, "invalid_class");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};
    use std::time::Instant;

    fn trainer_npc(spawn_id: i64, x: f64, y: f64) -> crate::npc::Npc {
        crate::npc::Npc {
            id: crate::npc::npc_id(spawn_id),
            spawn_id,
            content_id: crate::npc::npc_id(spawn_id),
            name: format!("Meister_{spawn_id}"),
            kind: "named".into(),
            attackable: false,
            aggressive: false,
            aggro_range: 0.0,
            attack_range: 0.0,
            attack_duration_ms: 0,
            weapon_damage: 0,
            weapon_skill: 0,
            armor: 0,
            max_hp: 100,
            move_speed: 0.0,
            respawn_ms: 0,
            faction: None,
            exp_reward: 0,
            level: 1,
            loot_table_id: None,
            pack_id: None,
            home_x: x,
            home_y: y,
            home_radius: 1.0,
            leash_radius: 1.0,
            status: crate::npc::NpcStatus::Alive,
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
            cooldowns: BTreeMap::new(),
            active_cast: None,
            face: 0.0,
            behavior: Default::default(),
        }
    }

    fn test_player(
        id: &str,
        x: f64,
        y: f64,
        level: u32,
        class: ClassStatus,
        hp: i32,
    ) -> (crate::world::Player, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (
            crate::world::Player {
                id: id.into(),
                name: id.into(),
                x,
                y,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp,
                max_hp: 100,
                lang: "de".into(),
                account_id: 0,
                session_id: String::new(),
                entities: HashSet::new(),
                last_activity: Instant::now(),
                tx,
                char_class: class.canonical_db_name().into(),
                appearance: Default::default(),
                class,
                faction_transition: false,
                level,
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
                cooldowns: BTreeMap::new(),
                active_cast: None,
                learned_abilities: HashSet::new(),
                attributes: Default::default(),
                max_hp_base: 100,
                max_mana_base: 50,
                sitting: false,
                hp_regen_bonus: 0.0,
                mana_regen_bonus: 0.0,
                hp_regen_carry: 0.0,
                mana_regen_carry: 0.0,
                inventory: crate::inventory::InventoryState::new(8),
                quests: BTreeMap::new(),
                dirty: Default::default(),
                persist_generation: 0,
                persist_revision: 0,
            },
            rx,
        )
    }

    /// Welt mit Trainer-Spawn 5 (lebendig, bei 1.5/0.0) und Spieler „a“
    /// direkt daneben (conn 7). Gibt geteilte Welt plus behaltene
    /// Eigentümer-Kanäle zurück; Antworten laufen über den ctx-Kanal.
    async fn fixture(
        level: u32,
        class: ClassStatus,
        hp: i32,
    ) -> (Shared, mpsc::UnboundedReceiver<String>) {
        let shared = crate::world::new_shared();
        let keep = {
            let mut w = shared.lock().await;
            let (p, prx) = test_player("a", 1.0, 0.0, level, class, hp);
            w.players.insert("a".into(), p);
            w.npcs
                .insert(crate::npc::npc_id(5), trainer_npc(5, 1.5, 0.0));
            w.trainer_spawns.insert(5);
            w.by_conn.insert(7, "a".into());
            prx
        };
        (shared, keep)
    }

    fn npc_text(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<(i64, Value)> {
        let mut out = Vec::new();
        while let Ok(raw) = rx.try_recv() {
            let f: Frame = serde_json::from_str(&raw).expect("Frame lesbar");
            if f.msg_type == s2c::NPC_TEXT {
                out.push((f.seq, f.data));
            }
        }
        out
    }

    const R: f64 = 3.0;

    #[tokio::test]
    async fn offer_lists_base_classes_with_canonical_names() {
        let (shared, _keep) = fixture(7, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            7,
            3,
            &json!({"action": "class_offers", "npc_id": crate::npc::npc_id(5)}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, 3, "seq-Korrelation");
        let v = &frames[0].1;
        assert_eq!(v["ok"], true);
        assert_eq!(v["choice_level"], 9);
        assert_eq!(v["chosen"], false);
        assert_eq!(v["tutorial"], "Mage", "L7–8 erlebt Magier-Phase");
        assert_eq!(
            v["experienced"],
            json!(["Fighter", "Scout", "Priest", "Mage"]),
            "Phasen in Erlebungsreihenfolge"
        );
        let classes = v["classes"].as_array().unwrap();
        assert_eq!(classes.len(), 4);
        assert_eq!(classes[0]["class"], "Fighter");
        assert_eq!(classes[0]["name"], "Kämpfer");
        assert_eq!(classes[0]["attributes"], json!(["Strength", "Constitution"]));
        assert_eq!(classes[3]["class"], "Scout");
    }

    #[tokio::test]
    async fn choose_requires_canonical_base_name() {
        // Alias-Schreibweisen (wie beim Laden toleriert) sind keine Wahl.
        let (shared, _keep) = fixture(9, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        for bad in ["krieger", "Fighter ", "fighter", "Adventurer", ""] {
            handle(
                &shared,
                &tx,
                7,
                1,
                &json!({"action": "class_choose", "npc_id": crate::npc::npc_id(5), "class": bad}),
                R,
            )
            .await;
        }
        let frames = npc_text(&mut rx);
        assert_eq!(frames.len(), 5);
        for (_, v) in &frames {
            assert_eq!(v["reason"], "invalid_class", "Antwort: {v}");
        }
        let w = shared.lock().await;
        assert!(matches!(w.players["a"].class, ClassStatus::Adventurer));
    }

    #[tokio::test]
    async fn choose_below_level_is_rejected_and_keeps_adventurer() {
        let (shared, _keep) = fixture(8, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            7,
            2,
            &json!({"action": "class_choose", "npc_id": crate::npc::npc_id(5), "class": "Mage"}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        assert_eq!(frames[0].1["reason"], "below_level");
        let w = shared.lock().await;
        assert!(matches!(w.players["a"].class, ClassStatus::Adventurer));
        assert!(!w.players["a"]
            .dirty
            .is_dirty(crate::persist::PersistComponent::Progression));
    }

    #[tokio::test]
    async fn choose_permanently_replaces_adventurer_and_marks_dirty() {
        let (shared, _keep) = fixture(9, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            7,
            11,
            &json!({"action": "class_choose", "npc_id": crate::npc::npc_id(5), "class": "Scout"}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        assert_eq!(frames[0].1["ok"], true);
        assert_eq!(frames[0].1["class"], "Scout");
        assert_eq!(frames[0].1["name"], "Kundschafter");
        let w = shared.lock().await;
        let p = &w.players["a"];
        assert!(matches!(p.class, ClassStatus::Scout));
        assert_eq!(p.char_class, "Scout", "kanonischer DB-Name");
        assert!(p.class.tutorial_phase(p.level).is_none(), "Tutorial endet");
        assert!(p
            .dirty
            .is_dirty(crate::persist::PersistComponent::Progression));
    }

    #[tokio::test]
    async fn second_choice_is_already_chosen() {
        // Kein Respec: die zweite Wahl (auch dieselbe Klasse) scheitert.
        let (shared, _keep) = fixture(12, ClassStatus::Fighter, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            7,
            1,
            &json!({"action": "class_choose", "npc_id": crate::npc::npc_id(5), "class": "Mage"}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        assert_eq!(frames[0].1["reason"], "already_chosen");
        let w = shared.lock().await;
        assert!(matches!(w.players["a"].class, ClassStatus::Fighter));
    }

    #[tokio::test]
    async fn npc_without_trainer_role_is_not_a_trainer() {
        let (shared, _keep) = fixture(9, ClassStatus::Adventurer, 100).await;
        {
            let mut w = shared.lock().await;
            w.trainer_spawns.clear();
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            7,
            1,
            &json!({"action": "class_choose", "npc_id": crate::npc::npc_id(5), "class": "Mage"}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        assert_eq!(frames[0].1["reason"], "not_a_trainer");
        let w = shared.lock().await;
        assert!(matches!(w.players["a"].class, ClassStatus::Adventurer));
    }

    #[tokio::test]
    async fn unknown_npc_dead_player_and_range_are_gated() {
        let (shared, _keep) = fixture(9, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        // 1) unbekannter NPC
        handle(
            &shared,
            &tx,
            7,
            1,
            &json!({"action": "class_offers", "npc_id": "999"}),
            R,
        )
        .await;
        // 2) toter Trainer
        {
            let mut w = shared.lock().await;
            if let Some(n) = w.npcs.get_mut(&crate::npc::npc_id(5)) {
                n.status = crate::npc::NpcStatus::Dead;
            }
        }
        handle(
            &shared,
            &tx,
            7,
            2,
            &json!({"action": "class_offers", "npc_id": crate::npc::npc_id(5)}),
            R,
        )
        .await;
        // 3) Spieler tot
        {
            let mut w = shared.lock().await;
            if let Some(n) = w.npcs.get_mut(&crate::npc::npc_id(5)) {
                n.status = crate::npc::NpcStatus::Alive;
            }
            w.players.get_mut("a").unwrap().hp = 0;
        }
        handle(
            &shared,
            &tx,
            7,
            3,
            &json!({"action": "class_offers", "npc_id": crate::npc::npc_id(5)}),
            R,
        )
        .await;
        // 4) zu weit entfernt
        {
            let mut w = shared.lock().await;
            w.players.get_mut("a").unwrap().hp = 100;
            w.players.get_mut("a").unwrap().x = 50.0;
        }
        handle(
            &shared,
            &tx,
            7,
            4,
            &json!({"action": "class_offers", "npc_id": crate::npc::npc_id(5)}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        let reasons: Vec<&str> = frames
            .iter()
            .map(|(_, v)| v["reason"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(
            reasons,
            vec!["unknown_npc", "npc_unavailable", "character_dead", "out_of_range"]
        );
    }

    #[tokio::test]
    async fn offer_works_below_choice_level_as_pure_information() {
        // Das Angebot ist auch vor L9 erlaubt — es ändert nichts.
        let (shared, _keep) = fixture(3, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            7,
            5,
            &json!({"action": "class_offers", "npc_id": crate::npc::npc_id(5)}),
            R,
        )
        .await;
        let frames = npc_text(&mut rx);
        assert_eq!(frames[0].1["ok"], true);
        assert_eq!(frames[0].1["tutorial"], "Scout", "L3–4 = Schützenphase");
        assert_eq!(frames[0].1["experienced"], json!(["Fighter", "Scout"]));
        let w = shared.lock().await;
        assert!(matches!(w.players["a"].class, ClassStatus::Adventurer));
    }

    #[tokio::test]
    async fn unknown_connection_stays_silent() {
        let (shared, _keep) = fixture(9, ClassStatus::Adventurer, 100).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(
            &shared,
            &tx,
            999,
            1,
            &json!({"action": "class_offers", "npc_id": crate::npc::npc_id(5)}),
            R,
        )
        .await;
        assert!(npc_text(&mut rx).is_empty());
    }
}
