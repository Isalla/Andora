// handlers — Spielnachrichten (Port von src/realm handlers/*).
// HELLO: Handoff- UND Session-Prüfung (Zielkette Login → Realm; fail-closed,
// sonst wäre die Elternkontrolle über Session-Löschung umgehbar).
// MOVE: Speed-Cap. CHAT: Eltern-Gate + AOFB-Broadcast. HEARTBEAT: SYNC-ACK.
use std::sync::Arc;
use std::time::Instant;

use sqlx::{MySql, Pool};
use tokio::sync::mpsc;

use crate::auth_api::AuthApi;
use crate::combat::CombatState;
use crate::combat::ability::AbilityRegistry;
use crate::config::{CombatCfg, Config, NpcCfg};
use crate::db;
use crate::group::{self, GroupManager, SharedGroups};
use crate::npc::aggro_trigger;
use crate::parental::{self, SharedParental};
use crate::protocol::{s2c, Frame};
use crate::world::{apply_move, close_conn, ensure_visible, truncate_chat, Player, Shared, World};
use crate::attributes;

pub struct Ctx {
    pub cfg: Arc<Config>,
    pub db: Pool<MySql>,
    pub auth: AuthApi,
    pub shared: Shared,
    pub parental: SharedParental,
    pub registry: AbilityRegistry,
    pub groups: SharedGroups,
    /// Realm -> Coordinator-Anbindung (KI-Jobs; job_type "npc"). Arc-shared;
    /// production = live signed client, offline Nachweise = modelled transport.
    pub coordinator: std::sync::Arc<crate::conversation::CoordinatorClient>,
    /// Quest V1 (docs/Quest-System.md §27): zentrale serverseitige
    /// Quest-Komponente. Registerspieldefinitionen (internes V1.1-Format);
    /// Spielerzustand wird aus der Tabelle `quests` geladen/persistiert.
    /// Arc-shared: derselben Definition-Autorität serves the Handler-Pfad
    /// here and the Tick-Loop (`combat_tick` Kill-Credit, §27.8/§27.16).
    pub quest: std::sync::Arc<crate::quest::QuestService>,
    /// Modelladapter nur für Offline-Handler-/Dispatch-Nachweise.
    #[cfg(test)]
    pub quest_accept_store: Option<Arc<dyn crate::npc_quest::AcceptStore>>,
    /// Explicit Zeitgrenze um den **jeamlig** Questannahme-Persistenzversuch
    /// (Acquire + SQL + COMMIT). Production: `QUEST_ACCEPT_IO_TIMEOUT`; offline
    /// Nachweise inject een gestoerte (kurzen) Tokio-Zeit-Limit. Reused by
    /// Annahme, Retry, Logout/Takeover und Shutdown. Kene globale Pool-
    /// Verhaltensänderung (cf. `net.rs:31` acquire-Default).
    pub quest_io_timeout: std::time::Duration,
    /// Stufe-B-Persistenz: Spool + Status (Recovery/Ready/Degraded). Wird im
    /// HELLO-Guard (Recovering → Login blockiert) und beim finalen
    /// Disconnect-Save genutzt.
    pub persist: std::sync::Arc<crate::spool::PersistRuntime>,
}

fn get_str(data: &serde_json::Value, key: &str) -> String {
    data.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

/// Einstiegsprüfung (fail-closed), sobald die Auth-API konfiguriert ist:
/// 1) gültiger, realm-gebundener Einmal-Handoff (wird verbraucht),
/// 2) gültige Session (Auth-API), deren account_id IDENTISCH dem
///    Handoff-Account ist.
/// Ohne beides verweigert der Realm den Einstieg — sonst könnte ein
/// Spieler seine Session löschen/lösen und die Elternkontrolle
/// (Playtime, Puffer, Force-Logout) umgehen.
/// Gibt das Account-ID zurück; bei Auth-API-Fehlern, ungültigem
/// Handoff, fehlender/ungültiger Session oder Account-Discrepanz Err.
/// Ohne konfigurierte Auth-API (Entwicklung/Test) ist das ein No-Op
/// (account_id 0, wie bisher).
pub async fn verify_entry(
    auth: &AuthApi,
    realm_id: u32,
    handoff: &str,
    session_id: &str,
) -> Result<u32, String> {
    if !auth.enabled() {
        return Ok(0);
    }
    if handoff.is_empty() {
        return Err("handoff required".into());
    }
    let h = auth.validate_handoff(handoff).await.map_err(|e| {
        log::error!("HELLO handoff validate: {e}");
        "handoff_unavailable".to_string()
    })?;
    let Some(h_account) = h.account_id.filter(|a| *a != 0) else {
        return Err("handoff_invalid".to_string());
    };
    if !h.valid || h.realm_id != Some(realm_id) {
        return Err("handoff_invalid".to_string());
    }
    if session_id.is_empty() {
        return Err("session required".into());
    }
    let s = auth.validate_session(session_id).await.map_err(|e| {
        log::error!("HELLO session validate: {e}");
        "session_unavailable".to_string()
    })?;
    if !s.valid || s.account_id != Some(h_account) {
        return Err("session_invalid".to_string());
    }
    Ok(h_account)
}

/// Einheitliche externe Ablehnung des Charakterzugriffs beim Realm-Einstieg.
/// Ungültige, nicht gefundene und fremde `character_id` sowie
/// Datenbankfehler sind für den Client bewusst nicht unterscheidbar, damit der
/// Ablehnungsfall keine Ownership-Information preisgibt. Intern unterscheiden
/// die Logzeilen den technischen Grund, ohne Session-ID, Token oder andere
/// Zugangsdaten zu übernehmen.
const CHARACTER_UNAVAILABLE: &str = "character unavailable";

/// Löst das Ergebnis des Charakter-Lookups fail-closed auf.
///
/// `Ok(Some(_))` wird durchgereicht; `Ok(None)` (kein Datensatz für `id` und
/// `account_id`) und `Err` (Datenbankfehler) ergeben beide dieselbe externe
/// Ablehnung. Kein Schreibzugriff, keine Charakteranlage.
pub fn resolve_character_lookup(
    lookup: Result<Option<db::Character>, String>,
) -> Result<db::Character, String> {
    match lookup {
        Ok(Some(c)) => Ok(c),
        Ok(None) => {
            log::info!("HELLO abgelehnt: kein Character für die angegebene character_id");
            Err(CHARACTER_UNAVAILABLE.to_string())
        }
        Err(e) => {
            log::error!("HELLO load character: {e}");
            Err(CHARACTER_UNAVAILABLE.to_string())
        }
    }
}

/// Bedingtes Parental-Cleanup nach einem Fehler **vor** `commit_login`.
///
/// Detacht **nur**, wenn für den Charakter kein Owner existiert. Grund: bei einem
/// Takeover existiert der Owner der verdrängten Sitzung, und `parental::attach`
/// hat den Elternzustand bereits ersetzt. Ein unbedingtes `detach` würde dort
/// die Elternkontrolle einer weiterhin verbundenen Sitzung entfernen — ein
/// Eingriff in den autoritativen Zustand, den AUTH-03A schützt.
///
/// Der World-Lock wird gescoped und **vor** dem `detach`-Await freigegeben;
/// es wird kein Lock über einen Await gehalten.
///
/// Gibt `true` zurück, wenn der Elternzustand entfernt wurde.
async fn detach_if_unowned(
    parental: &parental::SharedParental,
    shared: &crate::world::Shared,
    char_id: &str,
) -> bool {
    let has_owner = {
        let world = shared.lock().await;
        crate::world::conn_of(&world, char_id).is_some()
    };
    if has_owner {
        return false;
    }
    parental::detach(parental, char_id).await;
    true
}

/// Outcome-abhängige RAM-Anwendung nach der Login-Abrechnung.
///
/// **Rein:** kein Lock, kein DB-Zugriff, keine Persistenzwirkung. Liefert
/// `(neuer rested_pool, Reconciliation nötig)`.
///
/// Grundlagen (docs/Security.md `P-32`, docs/Login_Realm_Architektur.md):
/// * `Registered` — es existiert **kein** vorheriger autoritativer RAM-Player.
///   Der neu registrierte Player muss exakt den Wert tragen, der unmittelbar
///   zuvor gemeinsam mit `logout_at = NULL` abgerechnet wurde. Eine
///   Dirty-Markierung wäre hier falsch: sie könnte einen abweichenden
///   Kandidatenwert zurückschreiben.
/// * `Adopted` / `Takeover` — der bestehende RAM-Player bleibt autoritativ.
///   Ein **positives** Delta (der Offline-Zuwachs) wird additiv angewandt; ein
///   **negatives** Delta aus dem DB-Kandidaten (Kappung nach
///   `Erfahrung_und_Progressionssystem.md` §12.3) wird **nie** angewandt, weil
///   er den autoritativen RAM-Stand verschlechtern würde.
/// * `Refreshed` — keine erneute Gutschrift, keine Kandidatenkappung.
///
/// `delta > 0` ist die Mehrzahl der Fälle additiv und damit gegenüber einer
/// zwischenzeitlichen Spielmutation (Kill-EXP verbraucht den Pool über
/// `apply_progression`) verträglich. Die Signed-Form deckt zusätzlich den
/// Kappungsfall ab, in dem `credited < c.rested_pool`.
///
/// `true` als zweiter Rückgabewert bedeutet: die DB hält nach der Abrechnung
/// `credited`, der autoritative RAM-Player `pool` — der nächste Snapshot muss
/// den RAM-Stand in die DB bringen. Das dient **ausschließlich** der
/// Reconciliation des `rested_pool` und ist **kein** Retry für `logout_at`;
/// der Reset ist bereits in derselben Transaktion geschrieben.
fn apply_login_settlement(
    outcome: crate::world::CommitOutcome,
    ram_pool: i64,
    delta: i64,
    credited: i64,
) -> (i64, bool) {
    use crate::world::CommitOutcome as Outcome;
    let pool = match outcome {
        Outcome::Registered => credited,
        Outcome::Adopted | Outcome::Takeover { .. } if delta > 0 => ram_pool.saturating_add(delta),
        Outcome::Adopted | Outcome::Takeover { .. } | Outcome::Refreshed => ram_pool,
    };
    (pool, pool != credited)
}

/// Eine Item-Instanz als Eigentümer-JSON: vollständige Instanzdaten
/// (UUID, Definition, Menge, Haltbarkeit, Bindung, Modifier) plus
/// aufgelöster Anzeigename aus den World-Definitionen (Fallback: item_id).
fn instance_json(world: &World, inst: &crate::item::ItemInstance) -> serde_json::Value {
    let mut v = serde_json::to_value(inst).unwrap_or(serde_json::Value::Null);
    let name = world
        .item_definitions
        .get(&inst.item_id)
        .map(|d| d.name.clone())
        .unwrap_or_else(|| inst.item_id.clone());
    if let serde_json::Value::Object(ref mut m) = v {
        m.insert("name".to_string(), serde_json::Value::String(name));
    }
    v
}

/// INVENTORY-Zustandspayload (S2C 23, Eigentümer-Sicht): vollständiger eigener
/// Inventarzustand (Basis-Slots mit Index, Rucksäcke mit Inhalt,
/// Equipment mit kanonischem Slot-Schlüssel) plus Idia-Stand.
/// Ausschließlich RAM-Stand, keine DB. Der Sicherheits-Puffer ist kein
/// Bestandteil (flüchtiger Runtime-State, docs/inventory_system.md §11).
/// Fehlt der Spieler (Disconnect-Race), kommt ein leerer Stand mit idia 0.
fn inventory_state_payload(world: &World, pid: &str) -> serde_json::Value {
    let Some(p) = world.players.get(pid) else {
        return serde_json::json!({
            "ok": true, "idia": 0, "base_slots": 0,
            "slots": [], "bags": [], "equipment": {},
        });
    };
    let slots: Vec<serde_json::Value> = p
        .inventory
        .base_slots
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            s.as_ref().map(
                |inst| serde_json::json!({"slot": i as i64, "item": instance_json(world, inst)}),
            )
        })
        .collect();
    let base_slots = p.inventory.base_slots.len() as i64;
    let bags: Vec<serde_json::Value> = p
        .inventory
        .bags
        .iter()
        .map(|b| {
            let bs: Vec<serde_json::Value> = b
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    s.as_ref().map(|inst| {
                        serde_json::json!({"slot": i as i64, "item": instance_json(world, inst)})
                    })
                })
                .collect();
            serde_json::json!({"bag_id": b.bag_id, "name": b.name, "slot_count": b.slots.len() as i64, "slots": bs})
        })
        .collect();
    let mut equipment = serde_json::Map::new();
    for (slot, inst) in &p.inventory.equipped {
        equipment.insert(slot.as_db().to_string(), instance_json(world, inst));
    }
    serde_json::json!({
        "ok": true,
        "idia": p.idia,
        "base_slots": base_slots,
        "slots": slots,
        "bags": bags,
        "equipment": equipment,
    })
}

/// WELCOME-`you`-Anteil aus dem autoritativen RAM-Player: Kennung, Name,
/// Position plus eigene Startwerte (Mana, max. Mana, Level). Feldnamen wie
/// im Player; nur für den Eigentümer bestimmt (WELCOME geht an dessen
/// Verbindung).
fn welcome_you(p: &crate::world::Player) -> serde_json::Value {
    serde_json::json!({
        "id": p.id,
        "name": p.name,
        "x": p.x,
        "y": p.y,
        "mana": p.mana,
        "max_mana": p.max_mana,
        "level": p.level,
    })
}

/// WELCOME-`mailboxes`-Anteil (additiv, Migration 028): die beim Start
/// geladenen, danach unveränderlichen Briefkasten-Positionen
/// (`[{id,x,y},...]`). Reine Positionsangabe — der Server prüft weiterhin
/// keine Reichweite, keinen Bestand und keine Berechtigung, Mail-Inhalte
/// laufen ausschließlich über die bestehende Mail-API (18g). Bei leerer
/// Tabelle ist die Liste leer; das Feld wird nie weggelassen, damit der
/// Client die Quellenregel eindeutig anwenden kann (leer/fehlend → lokaler
/// `DECO_MAILBOXES`-Fallback des Testclients).
fn welcome_mailboxes(world: &crate::world::World) -> serde_json::Value {
    serde_json::json!(
        world
            .mailbox_locations
            .iter()
            .map(|m| serde_json::json!({ "id": m.id, "x": m.x, "y": m.y }))
            .collect::<Vec<_>>()
    )
}

/// HELLO: Einstieg mit Handoff-Token (Zielkette), Charakter laden,
/// Elternkontrolle anhängen, WELCOME + Nachbar-Spawns.
///
/// Reihenfolge (AUTH-03, docs/Login_Realm_Architektur.md „Verbindungs-
/// Einzigkeit und Takeover“): ALLE falliblen Schritte laufen VOR dem Commit.
/// Erst danach verändert `world::commit_login` die Verbindungszuordnung:
/// Erstlogin registriert den Player, ein zweiter Login übernimmt den
/// bestehenden RAM-Zustand (kein Überschreiben durch einen älteren
/// DB-Snapshot), entmachtet die alte `conn_id` und signalisiert erst danach
/// deren Closer. Gibt bei Ablehnung Err(reason) zurück (Verbindung schließen).
pub async fn handle_hello(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) -> Result<(), String> {
    let raw_char_id = get_str(data, "char_id");
    // Charakter-ID fail-closed validieren (docs/Login_Realm_Architektur.md
    // Abschnitt 6): ausschließlich die kanonische Dezimaldarstellung einer
    // positiven Datenbank-ID. Aliase ("1", "01", "+1", " 1") werden
    // abgelehnt, damit Gate-, World- und DB-Lookup nie unterschiedliche
    // Schlüssel bilden. Die Prüfung läuft VOR Persistence-Gate, World-Zugriff
    // und Datenbankzugriff.
    let char_id_db = db::parse_character_id(&raw_char_id).map_err(|reason| {
        log::info!("HELLO abgelehnt: character_id ungültig ({reason})");
        CHARACTER_UNAVAILABLE.to_string()
    })?;
    // Kanonische Darstellung: identischer Schlüssel für Gate, World und DB.
    let char_id = char_id_db.to_string();
    // Stufe B Login-Guard (docs/Player_Persistenz.md §34/§36/§37): Solange
    // der Realm im Startup-Recovery ist (Recovering), wird der HELLO-Einstieg
    // VERWEIGERT (Login blockiert — kein Spieler betritt einen Realm, dessen
    // Spool noch nicht vollständig auf die DB gedrained ist). Bei `Degraded`
    // ist der Einstieg erlaubt (Realm läuft, Drain retryt periodisch).
    if ctx.persist.status() == crate::spool::PersistStatus::Recovering {
        return Err("realm still recovering (Spool-Recovery) — retry later".into());
    }
    let lang = {
        let l = get_str(data, "lang");
        if l.is_empty() {
            "de".to_string()
        } else {
            l
        }
    };
    let session_id = get_str(data, "session_id");
    let handoff = get_str(data, "handoff_token");

    // Eintritt nur mit gültigem, realm-gebundenem Handoff UND gültiger,
    // account-identischer Session, sobald die Auth-API konfiguriert ist
    // (fail-closed; ohne wäre die Elternkontrolle umgehbar). Der Handoff
    // wird dabei verbraucht (einmalig).
    let account_id = verify_entry(&ctx.auth, ctx.cfg.realm_id, &handoff, &session_id).await?;

    // AUTH-03: Serialisierungsgrenze gegen den Logout-Commit einer ALTEN
    // Verbindung derselben `char_id`. Bestehendes per-player-Gate (identisch
    // zum Persistenz-Gate, `Spool::player_gate`), geholt VOR der ersten
    // World-Sperre und VOR dem ersten DB-Zugriff und gehalten bis über den
    // Commit. Damit ist die Reihenfolge garantiert:
    //   alter Logout-Write  <  Offline-Abrechnung(logout_at = NULL)  <  Commit
    // Der Login wartet also auf einen laufenden Logout-Write, berechnet die
    // Rested-Zeit aus dem echten Logout-Zeitpunkt der beendeten Sitzung und
    // setzt die Spalte danach selbst zurück — ein verspäteter Logout-Write der
    // alten Sitzung kann die aktive Sitzung nicht mehr markieren.
    // FIX: resolve an outstanding quest acceptance for this character over the
    // SAME idempotent persist-path BEFORE the takeover gate. A possibly-committed
    // ACTIVE is thus never raced or overwritten; under permanent DB failure the
    // acceptance stays pending and the `quests`-Table remains the authority when
    // the character is loaded below (no unsafe Gate release, no false ACTIVE).
    if let Err(e) = crate::npc_quest::retry_quest_acceptances(
        crate::npc_quest::build_accept_store(ctx),
        &ctx.persist,
        ctx.shared.clone(),
        Some(&[char_id.clone()]),
        ctx.quest_io_timeout,
    )
    .await {
        log::error!("login quest acceptance deferred: {e}");
    }
    let _logout_gate = ctx.persist.player_gate(&char_id).await.lock_owned().await;

    // AUTH-03 (Takeover): Die neue Verbindung darf erst übernehmen, wenn
    // ALLE falliblen Vorprüfungen erfolgreich waren. Der Ownership-Nachweis
    // gegen einen bereits aktiven RAM-Player wird deshalb VOR jedem
    // DB-Zugriff geprüft (fail-closed): ein fremder Account darf den
    // Charakter nicht einmal laden.
    {
        let world = ctx.shared.lock().await;
        crate::world::ensure_takeover_allowed(&world, &char_id, account_id)?;
    }

    // Charakter ausschließlich lesend laden und fail-closed auflösen: kein
    // Treffer (fehlend oder fremder Account) und Datenbankfehler führen beide
    // zur selben externen Ablehnung, damit keine Ownership-Information
    // preisgegeben wird. Es wird kein Charakter angelegt.
    let c = resolve_character_lookup(db::load_character(&ctx.db, account_id, char_id_db).await)?;

    // P-30/§43: Bereits DB-bestätigt abgelöste Fälle best-effort archivieren —
    // **vor** der Verfügbarkeitsprüfung, damit ein selbstheilender Fall den
    // Beitritt nicht sperren kann, obwohl er nach §33/§43 längst freigegeben
    // ist (notwendig u. a. für attribuierte Mail-Claim-Fälle: Freigabe bei
    // `database_revision >= target`, docs/Player_Persistenz.md §43). Ebenso für
    // Altbestände und Fälle, deren erfolgreicher Drain vor Einführung der
    // Archivlogik lag. Gate-frei, weil `player_gate` bereits gehalten wird.
    // Ein Archivierungsfehler ist **nur** eine Betreiberwarnung; die
    // Sperrentscheidung unten prüft unverändert fail-closed.
    let _ = ctx
        .persist
        .archive_resolved_quarantine_cases_inner(&c.id, c.persist_revision);

    // P-30 (docs/Player_Persistenz.md §33): Quarantäne-Sperre ist
    // **charakterbezogen**. Sie läuft unter dem bereits gehaltenen
    // `player_gate` (siehe oben), nach erfolgreichem Ownership-Load und vor
    // jedem RAM-Aufbau. Ein ungelöster Fall sperrt ausschließlich diesen
    // Charakter; andere Charaktere desselben Kontos bleiben spielbar.
    //
    // `CheckFailed` bedeutet: der Bestand war nicht zuverlässig lesbar. Dann
    // wird **fail-closed** für genau diesen Charakter abgelehnt — sonst könnte
    // bei einem Prüfversagen eine ältere DB-Zeile geladen werden. Das ist
    // keine Sanktion und keine dauerhafte Sperre.
    match ctx
        .persist
        .evaluate_character_availability(&c.id, c.persist_revision)
    {
        crate::spool::CharacterAvailability::Available => {}
        crate::spool::CharacterAvailability::SaveRecoveryPending => {
            return Err(crate::spool::SAVE_RECOVERY_PENDING.to_string());
        }
        crate::spool::CharacterAvailability::CheckFailed => {
            return Err(crate::spool::SAVE_RECOVERY_CHECK_FAILED.to_string());
        }
    }

    // AUTH-03 (Restzustand nach Disconnect): Liegt im Spool ein NEUERER
    // Snapshot als die gerade geladene DB-Zeile, ist der DB-Stand veraltet
    // (der Spool-Batch ist noch nicht gedraint). Dann darf KEIN aus der
    // DB-Zeile gebauter Player registriert werden — sonst würde der zuletzt
    // autoritative Zustand überschrieben. Fail-closed: Login abweisen, der
    // periodische Drain zieht nach, ein späterer Versuch gelingt.
    let pending = ctx.persist.pending_revision(&c.id);
    if crate::world::db_row_is_stale(c.persist_revision, pending.clone()) {
        if let Err(ref e) = pending {
            log::error!("HELLO pending revision {char_id}: {e}");
        }
        return Err("character state still in spool — retry later".into());
    }

    let weapon_skill = db::load_weapon_skill(&ctx.db, &c.id, &ctx.cfg.combat.weapon_skill_id).await;
    let learned_abilities: std::collections::HashSet<String> =
        db::load_character_abilities(&ctx.db, &c.id)
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();
    // Inventory V1: Inventar + Rucksäcke + Equipment laden; serverseitig
    // defektes Equipment (0 Haltbarkeit) beim Einstieg entfernen
    // (docs/inventory_system.md §10/§12). Fehler am Laden => leeres
    // Inventar (Fallback wie save_position, kein Login-Abbruch).
    let mut inventory = db::load_inventory(&ctx.db, &c.id, ctx.cfg.inventory.base_slots as usize)
        .await
        .unwrap_or_else(|e| {
            log::error!("HELLO load inventory: {e}");
            crate::inventory::InventoryState::new(ctx.cfg.inventory.base_slots as usize)
        });
    let broken_moved = {
        let world = ctx.shared.lock().await;
        inventory.remove_broken_equipment(&world.item_definitions)
    };
    // A1 Einstiegssperre (docs/Ausruestungsfuehrung.md §10.3): Wirksamkeit
    // der geführten Last beginnt erst nach 2 Sekunden; ein Logout/Login
    // kürzt einen laufenden Führungswechsel nicht. Der Stichtag ist
    // flüchtig (§5) und wird nie Teil von Snapshot oder DB.
    inventory.handled_ready_at =
        Some(std::time::SystemTime::now() + std::time::Duration::from_secs(2));
    // Rested-EXP (docs/Erfahrung_und_Progressionssystem.md §12): einmalige
    // Berechnung beim Login aus dem letzten Logout-Zeitpunkt. Hier wird
    // **nur berechnet** — der Write erfolgt als atomare Offline-Abrechnung
    // unmittelbar vor `commit_login` (siehe dort), damit ein fehlschlagender
    // Einstieg weder `logout_at` zurücksetzt noch eine Gutschrift bucht.
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let credited = crate::progression::apply_offline_rested(
        &ctx.cfg.progression,
        c.level,
        c.rested_pool,
        c.logout_at,
        now_secs,
    );
    // Signed: `apply_offline_rested` kappt auf `max_pool`; ist der geladene
    // Pool bereits überfüllt, ist `credited < c.rested_pool` und `delta` negativ.
    let delta = credited - c.rested_pool;
    // Quest V1 (§13): persistierte Spieler-Questzustände (ACTIVE/COMPLETED/
    // FAILED) laden. Fehler am Laden => leerer Questzustand (Fallback wie
    // save_position, kein Login-Abbruch). HIDDEN/AVAILABLE sind abgeleitet
    // (§27.5) und liegen nie in der Tabelle `quests`.
    //
    // Sicherheitsaudit (V1.2a, §27.26-Doppelabschluss-Schutz): Ein nicht
    // zuverlässig geladener Questzustand darf NICHT als "Spieler hat keine
    // Quests" behandelt werden (der Spieler könnte eine bereits COMPLETED
    // Quest erneut annehmen oder eine zweite Belohnung erwirken). Deshalb
    // FAIL-CLOSED: Wie bei load_character wird der Einstieg abgelehnt,
    // statt mit leerem Questzustand weiterzuspielen.
    let quests: std::collections::BTreeMap<String, crate::quest::CharacterQuestState> = ctx
        .quest
        .load_for_character(&ctx.db, &c.id)
        .await
        .map_err(|e| {
            log::error!("HELLO load quests: {e}");
            "quest state unavailable"
        })?
        .into_iter()
        .map(|s| (s.quest_id.clone(), s))
        .collect();
    // `P-18`: Laufende Ability-Cooldowns laden. Sie sind absolute Ablaufzeitpunkte
    // und müssen Logout/Reconnect überdauern; Offline-Zeit zählt normal mit
    // (ein abgelaufener Zeitpunkt gibt die Fähigkeit sofort frei).
    //
    // FAIL-CLOSED wie der Questzustand: Ein nicht zuverlässig lesbarer
    // Cooldown-Stand darf NICHT als „der Charakter hat keine Cooldowns"
    // behandelt werden — das würde laufende Cooldowns zurücksetzen und die
    // Zusage aus docs/Player_Persistenz.md §23 aufheben. Daher wird der Einstieg
    // abgelehnt statt mit leerer Map fortzusetzen.
    let cooldowns: std::collections::BTreeMap<String, std::time::SystemTime> =
        db::load_character_cooldowns(&ctx.db, &c.id)
            .await
            .map_err(|e| {
                log::error!("HELLO load cooldowns: {e}");
                "cooldown state unavailable"
            })?;
    let me = Player {
        id: c.id.clone(),
        name: c.name.clone(),
        x: c.x,
        y: c.y,
        face: 0.0,
        ping_ms: 0,
        zone_id: 0,
        hp: c.hp,
        max_hp: c.hp,
        mana: c.mana,
        max_mana: c.mana_max,
        // `lang` wird zusätzlich an die ConnectionFields des Commits
        // übergeben (dort frisch gesetzt) — deshalb hier klonen.
        lang: lang.clone(),
        account_id,
        session_id: session_id.clone(),
        entities: Default::default(),
        last_activity: Instant::now(),
        tx: tx.clone(),
        char_class: c.char_class.clone(),
        // Appearance aus dem Charakter-Datensatz (L4); Bestandscharaktere
        // lesen als „nicht gesetzt" und SPAWNen mit leeren Werten.
        appearance: c.appearance.clone(),
        class: c.class,
        faction_transition: c.faction_transition,
        level: c.level,
        armor: c.armor,
        exp: c.exp,
        free_attr_points: c.free_attr_points,
        // Ungecrediteter DB-Stand: der Kandidat ist noch nicht autoritativ,
        // die Gutschrift erfolgt nach der Abrechnung über
        // `apply_login_settlement` (bei `Registered` auf `credited` gesetzt).
        rested_pool: c.rested_pool,
        idia: c.idia,
        weapon_skill,
        combat: None,
        last_strike: None,
        effects: Vec::new(),
        cooldowns,
        active_cast: None,
        learned_abilities,
        attributes: attributes::Attributes {
            strength: c.strength,
            constitution: c.constitution,
            dexterity: c.dexterity,
            intelligence: c.intelligence,
            wisdom: c.wisdom,
            luck: c.luck,
            endurance: c.endurance,
        },
        max_hp_base: c.hp,
        max_mana_base: c.mana_max,
        sitting: false,
        hp_regen_bonus: 0.0,
        mana_regen_bonus: 0.0,
        hp_regen_carry: 0.0,
        mana_regen_carry: 0.0,
        inventory,
        quests,
        dirty: Default::default(),
        persist_generation: 0,
        persist_revision: c.persist_revision,
    };
    let mut me = me;
    attributes::recompute_max_resources(&mut me);

    // Elternkontrolle VOR dem Commit: BLOCKED am Login -> Einstieg verweigert.
    // Wichtig für Takeover: schlägt der Attach fehl, wurde noch NICHTS
    // übergeben — die bisherige Eigentümer-Verbindung bleibt unangetastet
    // (fail-closed, keine zwei Eigentümer).
    if let Err(reason) = parental::attach(&ctx.parental, tx, &c.id, account_id, &session_id).await {
        parental::detach(&ctx.parental, &c.id).await;
        return Err(reason);
    }

    // ── Offline-Abrechnung (docs/Login_Realm_Architektur.md, „Offline-
    // Abrechnung unmittelbar vor dem Commit") ───────────────────────────
    // Gutschrift und Zurücksetzen von `logout_at` werden gemeinsam und
    // unteilbar in EINER Transaktion geschrieben (`db::save_progression`).
    // Position: nach allen falliblen Vorprüfungen, unmittelbar vor dem Commit.
    // Schlägt sie fehl, wird der Login NICHT committet: `logout_at` und der
    // noch nicht konsumierte Offline-Zeitraum bleiben erhalten. Der Disconnect
    // kann das nicht reparieren (er setzt `logout_at = now`), deshalb Abbruch.
    // Kein World-Lock während des Awaits.
    if let Err(e) = db::save_progression(
        &ctx.db,
        &c.id,
        account_id,
        c.level,
        c.exp,
        c.free_attr_points,
        credited,
        None,
    )
    .await
    {
        log::error!("HELLO settlement {char_id}: {e}");
        detach_if_unowned(&ctx.parental, &ctx.shared, &c.id).await;
        return Err("character settlement unavailable".into());
    }

    // ── Commit (AUTH-03) ────────────────────────────────────────────────
    // EINZIGER Punkt, der `by_conn` (Berechtigung zur Spiellogik) verändert.
    // Alle falliblen Schritte (Auth, Charakterprüfung, Questzustand,
    // Elternkontrolle, Offline-Abrechnung) liegen davor. Der Aufruf ist unter
    // der World-Sperre atomar: beim Takeover wird die alte `conn_id` ZUERST
    // entmachtet, dann die neue eingesetzt; der bestehende RAM-Player bleibt
    // maßgeblich.
    let outcome = {
        let mut world = ctx.shared.lock().await;
        crate::world::commit_login(
            &mut world,
            conn_id,
            me,
            crate::world::ConnectionFields {
                tx: tx.clone(),
                session_id: session_id.clone(),
                lang: lang.clone(),
            },
        )
    };
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(reason) => {
            // Commit abgelehnt: nur aufräumen, was diese Verbindung selbst
            // angehängt hat. Ein aktiver Eigentümer behält Player UND
            // Eltern-State.
            detach_if_unowned(&ctx.parental, &ctx.shared, &c.id).await;
            return Err(reason);
        }
    };

    // Der Login ist damit fachlich zustande gekommen (P-32). Die gebuchte
    // Gutschrift wird jetzt auf den **autoritativen** RAM-Player angewandt:
    // ein await-freier World-Lock-Block, der einzige RAM-Schreibpunkt nach
    // dem Commit. `reconcile` markiert die Progression dirty, damit der nächste
    // Snapshot den RAM-Stand in die DB bringt — es ist ausschließlich die
    // Reconciliation von `rested_pool`, kein Retry für `logout_at`.
    {
        let mut world = ctx.shared.lock().await;
        if let Some(p) = world.players.get_mut(&c.id) {
            let (pool, reconcile) = apply_login_settlement(outcome, p.rested_pool, delta, credited);
            p.rested_pool = pool;
            if reconcile {
                p.mark_dirty(crate::persist::PersistComponent::Progression);
            }
        }
    }
    if let crate::world::CommitOutcome::Takeover { old_conn_id } = outcome {
        // Eigentümerwechsel abgeschlossen: erst JETZT den vorhandenen Closer
        // der verdrängten Verbindung signalisieren (kein neuer Mechanismus).
        {
            let mut world = ctx.shared.lock().await;
            close_conn(&mut world, old_conn_id);
        }
        // Normales INFO-Ereignis, keine Roh-IP (docs/Security.md AUTH-03).
        crate::security::log_takeover(account_id, &c.id, old_conn_id, conn_id);
    }

    // Automatic Refund-Pickup (Mail-V1 §23): pending system-refund mails for
    // this character are delivered via the shared Runtime-Commit-Service under
    // the held login Gate (Gate-assuming finish_mail_claim). Idempotent across
    // re-login/recovery (deterministic commit_id + durable receipt). Non-fatal:
    // a deferred claim converges via the periodic retry / next Login; the refund
    // (escrow row) is never lost. Runs BEFORE the INVENTORY push so the Client
    // sees the delivered items.
    match crate::mail::pickup_refund_mails_for_login(
        ctx.persist.spool(),
        &ctx.shared,
        &ctx.db,
        char_id_db as u64,
        &ctx.cfg.combat.weapon_skill_id,
    )
    .await {
        Ok(n) if n > 0 => log::info!("HELLO {char_id}: {n} refund mails delivered"),
        Ok(_) => {}
        Err(e) => log::error!("HELLO mail-claim pickup {char_id}: {e}"),
    }

    // Serverseitige Entfernung defekten Equipments beim Einstieg persistent
    // nachschreiben (Fehler nur loggen — kein Login-Abbruch). Nur beim
    // Erstlogin: bei einem Takeover ist der RAM-Inventarstand maßgeblich und
    // darf nicht durch den (älteren) DB-Stand zurückgeschrieben werden.
    if outcome == crate::world::CommitOutcome::Registered && broken_moved > 0 {
        log::info!("HELLO {char_id}: {broken_moved} defekte Equipment-Items entfernt");
        let inventory = {
            let world = ctx.shared.lock().await;
            world.players.get(&c.id).map(|p| p.inventory.clone())
        };
        if let Some(ref inv) = inventory {
            if let Err(e) = db::save_inventory(&ctx.db, &c.id, inv).await {
                log::error!("HELLO save inventory: {e}");
            }
        }
    }

    // WELCOME aus dem autoritativen RAM-Zustand (nicht aus dem DB-Kandidaten):
    // beim Takeover ist der RAM-Stand maßgeblich. `mailboxes` ist das additive
    // Positions-Feld (Migration 028): dieselbe World-Sicht, kein zusätzlicher
    // Frame, keine neue Protokoll-ID; bei leerer Tabelle eine leere Liste.
    let (you, mailboxes) = {
        let world = ctx.shared.lock().await;
        let p = world.players.get(&c.id).ok_or("gone".to_string())?;
        (welcome_you(p), welcome_mailboxes(&world))
    };
    tx.send(
        Frame::new(
            seq,
            s2c::WELCOME,
            serde_json::json!({"you": you, "mailboxes": mailboxes}),
        )
        .encode(),
    )
    .map_err(|_| "send failed".to_string())?;

    // INVENTORY-Erststand (S2C 23, Eigentümer-Sicht): vollständiger
    // Inventarzustand + Idia aus dem autoritativen RAM, direkt nach WELCOME.
    // Push (seq 0), kein zweiter WELCOME-Antwortframe.
    {
        let world = ctx.shared.lock().await;
        let payload = inventory_state_payload(&world, &c.id);
        let _ = tx.send(Frame::new(0, s2c::INVENTORY, payload).encode());
    }

    // A1 Führungsstand unaufgefordert beim Einstieg (S2C 28 LOAD_RESULT,
    // Push seq 0, docs/Ausruestungsfuehrung.md §10.3): gespeicherte
    // Referenz (`load`), die daraus ermittelte wirkende Last (`active`)
    // und die verbleibende Einstiegssperre. Der Client stellt nur dar —
    // der maßgebliche Timer läuft beim Server (§4).
    {
        let world = ctx.shared.lock().await;
        if let Some(p) = world.players.get(&c.id) {
            let now = std::time::SystemTime::now();
            let active =
                crate::combat::equip::active_handled(&p.inventory, &world.item_definitions, now);
            let ready_in_ms = p
                .inventory
                .handled_ready_at
                .and_then(|t| t.duration_since(now).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let _ = tx.send(
                Frame::new(
                    0,
                    s2c::LOAD_RESULT,
                    serde_json::json!({
                        "ok": true,
                        "load": p.inventory.handled_load.map(|l| l.as_db()),
                        "active": active.map(|l| l.as_db()),
                        "ready_in_ms": ready_in_ms,
                    }),
                )
                .encode(),
            );
        }
    }

    // Current autoritative weather (S2C 26 WEATHER, Push seq 0): the joining
    // player receives the confirmed realm state on world-join (docs §13). The
    // client only represents it; it never decides the state.
    {
        let world = ctx.shared.lock().await;
        let _ = tx.send(world.weather.frame().encode());
    }

    // Seedbasierte Welt-Übergabe (S2C 29 WORLD, Push seq 0, L12): der Realm
    // sagt die Oberflächen-Abschnitte um den Einstiegspunkt als
    // (biom, seed, art)-Tupel an — nie Kacheln, Dateinamen oder Assetlisten
    // (docs/Tilefabrik.md §7 „Schritt H im Detail"). Der Client stellt dar
    // und bezieht alles Weitere aus derselben Handreichung
    // (content/world/biome_andora.json); die Kachelfeld-Ableitung ist Sache
    // des Werkzeugs/Renderers, nicht dieses Frames.
    {
        let (sx, sy) = {
            let world = ctx.shared.lock().await;
            match world.players.get(&c.id) {
                Some(p) => (p.x, p.y),
                None => (0.0, 0.0),
            }
        };
        let _ = tx.send(crate::worldgen::frame(&ctx.cfg.world, sx, sy).encode());
    }

    // Own HP initial state (S2C 4 STATE, owner only): HP comes ONLY via STATE
    // (WELCOME/VITALS never carry HP) — without this push the Client would
    // show uninitialized values after login. Push (seq 0), same frame shape
    // as on MOVE. Mana/Level are already initialized in WELCOME (`you`).
    {
        let world = ctx.shared.lock().await;
        crate::world::push_own_state(&world, &c.id);
    }

    // Gebiets-Kollegen: Spieler spawnen (SPAWN + STATE) und umgekehrt.
    {
        let mut world = ctx.shared.lock().await;
        let (mx, my) = {
            let me = world.players.get(&c.id).ok_or("gone".to_string())?;
            (me.x, me.y)
        };
        let others: Vec<String> = world
            .players
            .values()
            .filter(|q| q.id != c.id && (q.x - mx).hypot(q.y - my) <= ctx.cfg.aofb_radius)
            .map(|q| q.id.clone())
            .collect();
        for oid in others {
            let other = world.players.remove(&oid).unwrap();
            let mut me = world.players.remove(&c.id).unwrap();
            ensure_visible(&mut me, &other);
            me.entities.insert(oid.clone());
            world.players.insert(oid, other);
            world.players.insert(c.id.clone(), me);
        }
    }

    // Gruppensystem §9: Reconnect — Mitgliedschaft/Leitung zurücksetzen,
    // Gruppe darüber informieren.
    let gid = {
        let mut groups = ctx.groups.lock().await;
        let gid = groups.group_of(&c.id);
        if gid.is_some() {
            groups.on_reconnect(&c.id, Instant::now());
        }
        gid
    };
    if let Some(gid) = gid {
        let world = ctx.shared.lock().await;
        let groups = ctx.groups.lock().await;
        broadcast_group_info(&world, &groups, gid);
    }
    Ok(())
}

/// MOVE: Position serverseitig validiert (Speed-Cap, keine Teleports).
pub async fn handle_move(
    shared: &Shared,
    conn_id: u64,
    data: &serde_json::Value,
    tick_ms: u64,
    trade_radius: f64,
) {
    let (dx, dy) = match data.get("dir").and_then(|v| v.as_array()) {
        Some(a) if a.len() >= 2 => (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)),
        _ => (
            data.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0),
            data.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0),
        ),
    };
    let mut world = shared.lock().await;
    let pid = match world.by_conn.get(&conn_id) {
        Some(pid) => pid.clone(),
        None => return,
    };

    let moving = (dx.abs() > f64::EPSILON || dy.abs() > f64::EPSILON)
        && !crate::combat::effects::is_rooted(
            &world.players.get(&pid).map(|p| &p.effects).unwrap_or(&Vec::new()),
        );

    // Spielertod V1 (docs/Kampfsystem.md §13): ein serverseitig toter
    // Charakter (hp <= 0) bewegt sich nicht — die Absicht wird verworfen,
    // BEVOR Position, Aktivität oder Cast-Zustand angefasst werden. Damit
    // hilft auch wiederholtes SENDEN von MOVE nichts (keine Umgehung), und
    // die bestehende Root-/Effect-/Speed-Prüfung bleibt unverändert wirksam.
    // Fachlich unzulässige Absicht: kein Sicherheits-Zähler (log_reject …, 0).
    if world.players.get(&pid).is_some_and(|me| me.hp <= 0) {
        let me = world.players.get(&pid);
        crate::security::log_reject(
            me,
            conn_id,
            &crate::security::RejectInfo {
                reason: "character_dead".into(),
                msg_type: crate::protocol::c2s::MOVE,
                detail: String::new(),
            },
            0,
        );
        return;
    }

    if let Some(me) = world.players.get_mut(&pid) {
        if !moving {
            return;
        }
        let (x, y) = apply_move(me.x, me.y, dx, dy, tick_ms);
        me.x = x;
        me.y = y;
        me.mark_dirty(crate::persist::PersistComponent::Position);
        me.last_activity = Instant::now();
        me.send(&crate::world::own_state_frame(&me));
    }

    // Cast-Unterbrechung durch Bewegung (Ability-System.md §3;
    // Kampfsystem.md §9: Zauber werden durch Bewegung unterbrochen).
    let had_cast = world.players.get(&pid).map(|p| p.active_cast.is_some()).unwrap_or(false);
    if moving && had_cast {
        if let Some(event) = crate::combat::ability::interrupt_cast(&mut world, &pid) {
            crate::combat::ability::broadcast_combat_event(&world, 0.0, 0.0, 0.0, &event);
        }
    }

    // Spielerhandel: Reichweitenverlust bricht nicht verbindlich gestartete
    // Dialoge ab und informiert den Partner (docs/Handelssystem.md §15).
    let notes = crate::player_trade::sweep_stand(&mut world, trade_radius);
    crate::player_trade::send_notes(&world, &notes);
}

/// Wiederbelebung V1 (docs/Kampfsystem.md §§13–14): manuelle Rückkehr eines
/// toten Charakters an den serverseitigen Rückkehrpunkt.
///
/// Der Client sendet ausschließlich die Absicht (leeres Payload, C2S 23) —
/// HP- oder Positionsangaben vom Client gibt es im Vertrag nicht und werden
/// nie gelesen. Maßstab ist allein der autoritative RAM-Zustand unter der
/// World-Sperre:
/// 1. Sitzung: nur der Eigentümer der Verbindung (by_conn) handelt.
/// 2. Tod: hp <= 0 ist Voraussetzung — einem lebendigen Charakter nützt die
///    Absicht nichts (kein Gratis-Heilpfad, kein Teleport), Ablehnung `not_dead`.
/// 3. Rückkehrpunkt: kommt aus der Realm-Konfiguration (config::DeathCfg,
///    Herkunft: Startpunkt der characters-Tabelle) und muss endlich sein;
///    sonst kontrollierte Ablehnung `respawn_unavailable`.
/// 4. Erst NACH allen Prüfungen ändern Position und HP; HP geht exakt auf
///    `max_hp` (kein Überlauf), nicht auf einen vom Client genannten Wert.
/// 5. Zustände: laufender Angriff/Cast werden beendet (wie beim Tod),
///    Dirty-Markierung von `Position` + `Resources` über den bestehenden
///    Persistenzpfad (kein direkter DB-Schreibpfad).
/// 6. Bestätigung: eigenes STATE (S2C 4, autoritative Position/HP) an den
///    Eigentümer plus S2C 27 REVIVE_RESULT {ok:true}; `seq` nur Korrelation.
/// 7. Nachbarn erhalten die neue Position über den normalen AOFB-Tick.
///
/// Idempotent: eine zweite Anforderung nach erfolgreicher Wiederbelebung fällt
/// auf Prüfung 2 zurück (`not_dead`) und verändert nichts mehr.
pub async fn handle_revive(
    shared: &Shared,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    cfg: &crate::config::DeathCfg,
) {
    let mut world = shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    // Ergebnis-Antwort anforderungsbezogen (seq-Echo), Zustandsänderungen
    // ausschließlich über das eigene STATE.
    let reject = |reason: &str| {
        let _ = tx.send(
            Frame::new(
                seq,
                s2c::REVIVE_RESULT,
                serde_json::json!({"ok": false, "reason": reason}),
            )
            .encode(),
        );
    };
    let Some(me) = world.players.get_mut(&pid) else {
        return;
    };
    // 2) Nur Tote können wiederbelebt werden.
    if me.hp > 0 {
        crate::security::log_reject(
            Some(me),
            conn_id,
            &crate::security::RejectInfo {
                reason: "revive_not_dead".into(),
                msg_type: crate::protocol::c2s::REVIVE,
                detail: String::new(),
            },
            0,
        );
        reject("not_dead");
        return;
    }
    // 3) Rückkehrpunkt VOR jeder Änderung prüfen (keine Teiländerung).
    if !cfg.respawn_x.is_finite() || !cfg.respawn_y.is_finite() {
        crate::security::log_reject(
            Some(&*me),
            conn_id,
            &crate::security::RejectInfo {
                reason: "revive_bad_respawn".into(),
                msg_type: crate::protocol::c2s::REVIVE,
                detail: String::new(),
            },
            0,
        );
        reject("respawn_unavailable");
        return;
    }
    // 3b) Gültige HP-Obergrenze: ohne positives max_hp gäbe es keinen
    //     wiederhergestellten Wert — kontrollierte Ablehnung statt erfundenem
    //     HP-Wert, HP und Position bleiben unverändert.
    if me.max_hp <= 0 {
        crate::security::log_reject(
            Some(&*me),
            conn_id,
            &crate::security::RejectInfo {
                reason: "revive_bad_max_hp".into(),
                msg_type: crate::protocol::c2s::REVIVE,
                detail: String::new(),
            },
            0,
        );
        reject("revive_unavailable");
        return;
    }
    // 4) Änderung: exakt max_hp, Position auf den Rückkehrpunkt,
    //    Blickrichtung bleibt.
    me.hp = me.max_hp;
    me.x = cfg.respawn_x;
    me.y = cfg.respawn_y;
    // 5) Kampf-/Cast-Zustände klar abgrenzen (der Tod hat sie bereits gelöst;
    //    hier bleibt nichts Laufendes zurück).
    me.combat = None;
    me.active_cast = None;
    me.last_activity = Instant::now();
    me.mark_dirty(crate::persist::PersistComponent::Position);
    me.mark_dirty(crate::persist::PersistComponent::Resources);
    // 6) Autoritativer Zustand an den Eigentümer, dann Erfolgs-Antwort.
    let frame = crate::world::own_state_frame(me);
    me.send(&frame);
    let _ = tx.send(Frame::new(seq, s2c::REVIVE_RESULT, serde_json::json!({"ok": true})).encode());
}

/// A1 geführte Last (docs/Ausruestungsfuehrung.md §10.3): die einzige
/// Wechselabsicht `{load: "main"|"ranged"|"empty"}`. Der Server prüft die
/// Ziel-Last (nutzbare Waffe im Zielslot — geladene Definition, Kategorie
/// Waffe, nicht defekt), übernimmt sie, setzt die verlassene Last **sofort**
/// außer Wirksamkeit und startet den 2-Sekunden-Wechselzeitpunkt als
/// flüchtigen Runtime-Zustand (§5: nie Datei, nie DB). Kein direkter
/// DB-Schreibpfad: die gespeicherte Referenz gehört zum Ausrüstungszustand
/// und läuft mit der Dirty-Markierung der Komponente `Inventory` über den
/// bestehenden Spool-Pfad. Erneuter Wechsel während des Cooldowns ist
/// erlaubt und startet die 2 Sekunden neu (§2).
pub async fn handle_load(
    shared: &Shared,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    use crate::inventory::HandledLoad;

    let mut world = shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let reject = |reason: &str| {
        let _ = tx.send(
            Frame::new(
                seq,
                s2c::LOAD_RESULT,
                serde_json::json!({"ok": false, "reason": reason}),
            )
            .encode(),
        );
    };
    let Some(me) = world.players.get(&pid) else {
        return;
    };
    // 1) Nur die drei kanonischen Kleinstwerte sind Wechselabsichten.
    let raw = data.get("load").and_then(|v| v.as_str()).unwrap_or("");
    let Some(target) = HandledLoad::from_db(raw) else {
        crate::security::log_reject(
            Some(me),
            conn_id,
            &crate::security::RejectInfo {
                reason: "load_invalid_load".into(),
                msg_type: crate::protocol::c2s::LOAD,
                detail: raw.chars().take(32).collect(),
            },
            0,
        );
        reject("invalid_load");
        return;
    };
    // 2) Ziel == gespeicherte Referenz ⇒ kein Wechsel, kein Cooldown (§2).
    if me.inventory.handled_load == Some(target) {
        reject("already_handled");
        return;
    }
    // 3) Ziel-Last nutzbar? `empty` (Ablegen ohne neue Last) ist immer
    //    wählbar; main/ranged verlangen eine nutzbare Waffe im Zielslot.
    if !crate::combat::equip::is_load_usable(&me.inventory, &world.item_definitions, target) {
        crate::security::log_reject(
            Some(me),
            conn_id,
            &crate::security::RejectInfo {
                reason: "load_unavailable".into(),
                msg_type: crate::protocol::c2s::LOAD,
                detail: target.as_db().into(),
            },
            0,
        );
        reject("load_unavailable");
        return;
    }
    // 4) Übernahme: Referenz speichern, verlassene Last sofort inaktiv
    //    (die Wirksamkeitsermittlung in combat/equip.rs liest den Stichtag),
    //    Wechselzeit flüchtig.
    let Some(me) = world.players.get_mut(&pid) else {
        return;
    };
    me.inventory.handled_load = Some(target);
    me.inventory.handled_ready_at =
        Some(std::time::SystemTime::now() + std::time::Duration::from_secs(2));
    me.last_activity = Instant::now();
    me.mark_dirty(crate::persist::PersistComponent::Inventory);
    // 5) Antwort: der Server ist die maßgebliche Uhr (§4); `ready_in_ms`
    //    ist informationelle Nachvollziehbarkeit, nicht die Autorität.
    let _ = tx.send(
        Frame::new(
            seq,
            s2c::LOAD_RESULT,
            serde_json::json!({"ok": true, "load": target.as_db(), "ready_in_ms": 2000}),
        )
        .encode(),
    );
}

/// ATTACK (Combat V1 + V2): Auto-Grundangriff starten oder beenden.
/// Payload: {target_id} = starten, {stop: true} = beenden.
/// Realm-autoritativ validiert: Ziel existiert, ist nicht selbst, lebt
/// und liegt in Waffen-Reichweite. Ziel kann ein Spieler (V1) oder ein
/// NPC/Monster (V2) sein. NPCs werden nur angegriffen, wenn sie
/// `attackable` sind und nicht in Evade/Return (Combat V2, §18/§20).
/// Gültige Starts bewaffnen den Angriff; der erste Schlag folgt sofort
/// (Duration als abgelaufen gesetzt), alle weiteren im Duration-Takt
/// (siehe combat::combat_tick). Ein gültiger Angriff auf einen NPC löst
/// dessen (defensives) Aggro aus (§21 Aggro-Formen).
pub async fn handle_attack(
    shared: &Shared,
    conn_id: u64,
    data: &serde_json::Value,
    cfg: &CombatCfg,
    npc_cfg: &NpcCfg,
) {
    let mut world = shared.lock().await;
    let pid = match world.by_conn.get(&conn_id) {
        Some(pid) => pid.clone(),
        None => return,
    };
    // Stop: bewaffneten Angriff beenden (immer erlaubt).
    if data.get("stop").and_then(|v| v.as_bool()).unwrap_or(false) {
        if let Some(me) = world.players.get_mut(&pid) {
            me.combat = None;
        }
        return;
    }
    let target_id = data.get("target_id").and_then(|v| v.as_str()).unwrap_or("");
    if target_id.is_empty() || target_id == pid {
        return;
    }
    // Ist das Ziel ein NPC? (Target-Namespace: "npc_<spawn_id>").
    let is_npc = world.npcs.contains_key(target_id);
    // Validierung (immutable): Ziel existiert, nicht tot, in Reichweite,
    // Angreifer lebt. NPCs zusätzlich: attackable + nicht in Evade/Return.
    // Serverautorität V1: Ein serverseitig toter Angreifer (hp <= 0) darf
    // keinen gültigen Angriff ausführen — auch wenn ein manipulierter Client
    // lokal 140000 HP anzeigt und weiter Angriffe sendet. Die Aktion wird
    // verworfen (+ Auffälligkeit geloggt); der Raid/Dungeon läuft für alle
    // anderen normal weiter (kein Instanzabbruch).
    let attacker_dead = world.players.get(&pid).is_some_and(|me| me.hp <= 0);
    if attacker_dead {
        let me = world.players.get(&pid);
        crate::security::log_reject(
            me,
            conn_id,
            &crate::security::RejectInfo {
                reason: "attacker_dead".into(),
                msg_type: crate::protocol::c2s::ATTACK,
                detail: format!("target={target_id}"),
            },
            0,
        );
        return;
    }
    // Validierung (immutable): Ziel existiert, nicht tot, in Reichweite,
    // Angreifer lebt. NPCs zusätzlich: attackable + nicht in Evade/Return.
    // Reichweite und Intervall kommen aus der geführten Waffe, ohne Waffe
    // aus CombatCfg (docs/Ausruestungsfuehrung.md §9.3).
    let (atk_range, atk_duration_ms) = {
        match world.players.get(&pid) {
            Some(me) => {
                let astats = crate::combat::equip::EquipCombatStats::from_player(
                    me,
                    &world.item_definitions,
                    &world.set_bonuses,
                );
                (
                    astats.weapon_range.unwrap_or(cfg.weapon_range),
                    astats.weapon_duration_ms.unwrap_or(cfg.weapon_duration_ms),
                )
            }
            None => (cfg.weapon_range, cfg.weapon_duration_ms),
        }
    };
    let valid = {
        let me = match world.players.get(&pid) {
            Some(me) => me,
            None => return,
        };
        if me.hp <= 0 {
            false
        } else if is_npc {
            world.npcs.get(target_id).is_some_and(|n| {
                n.status == crate::npc::NpcStatus::Alive
                    && n.effective_attackable()
                    && (me.x - n.x).hypot(me.y - n.y) <= atk_range
            })
        } else {
            world
                .players
                .get(target_id)
                .is_some_and(|t| t.hp > 0 && (me.x - t.x).hypot(me.y - t.y) <= atk_range)
        }
    };
    if !valid {
        return; // kein Kampfzustand, kein Schaden.
    }
    if is_npc {
        // Defensives/soziales Aggro auslösen (§21) — NPC verteidigt sich
        // bzw. die feste Gruppe/Fraktion steigt ein.
        aggro_trigger(&mut world, target_id, &pid, npc_cfg);
    }
    let now = Instant::now();
    if let Some(me) = world.players.get_mut(&pid) {
        // Serverautomatik: Der Angriffstakt ist eine Eigenschaft des
        // Charakters, nicht der Absicht und nicht des Zieles. Maßgeblich ist
        // der zuletzt TATSÄCHLICH ausgeführte Schlag (`last_strike`, nur vom
        // Tick geschrieben); ein erneutes Eintreffen derselben Absicht — mit
        // gleicher oder neuer `seq`, gleiches oder anderes Ziel, nach Stop
        // oder nach Zieltod — setzt ihn nicht zurück und schaltet keinen
        // zusätzlichen Sofortschlag frei. Ohne bisherigen Schlag (erstmalige
        // Aktivierung in dieser RAM-Existenz) gilt der dokumentierte
        // Sofortschlag: die Duration gilt als bereits abgelaufen.
        //
        // Die Absicht selbst bleibt vollständig gewahrt: Ziel, Reichweite und
        // Lebendigkeit wurden oben bereits validiert, `combat` wird hier
        // bewaffnet; `seq` ist an dieser Stelle nicht verfügbar und nicht
        // erforderlich (Korrelation, keine Berechtigung).
        let cadence_from = me.last_strike.unwrap_or_else(|| {
            now.checked_sub(std::time::Duration::from_millis(atk_duration_ms))
                .unwrap_or(now)
        });
        me.combat = Some(CombatState {
            target_id: target_id.to_string(),
            last_attack: cadence_from,
        });
    }
}

/// ABILITY (Combat V3): Fähigkeit auslösen.
/// Payload: {ability_id, target_id?, x?, y?}
/// Realm-autoritativ: Cast-Management, Mana, Cooldown, Effekte.
pub async fn handle_ability(
    ctx: &Ctx,
    conn_id: u64,
    data: &serde_json::Value,
) {
    let ability_id = get_str(data, "ability_id");
    if ability_id.is_empty() {
        return;
    }
    let target_id = {
        let t = get_str(data, "target_id");
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    };
    let ground_x = data.get("x").and_then(|v| v.as_f64());
    let ground_y = data.get("y").and_then(|v| v.as_f64());

    // Eigentümer-Auflösung **unter derselben World-Sperre**, die die
    // Fähigkeitenausführung schützt (B-1): zwischen Auflösung und Mutation
    // darf kein anderer Pfad `by_conn` ändern (Takeover, Entmachtung). Ein
    // früherer eigener Lock-Lookup veraltete genau in diesem Fenster; der
    // veraltete Zwischenwert entfällt dadurch vollständig. Fehlt die
    // Zuordnung, wird ohne Wirkung zurückgekehrt — kein Violation-Zähler,
    // kein Disconnect, kein Ban.
    let mut world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let now = std::time::Instant::now();
    let wall_now = std::time::SystemTime::now();

    // Sende-Resultat an den Casting-Spieler zurück.
    let events = crate::combat::ability::start_ability(
        &mut world,
        &ctx.registry,
        &pid,
        &ability_id,
        target_id.as_deref(),
        ground_x,
        ground_y,
        now,
        wall_now,
    );

    let (caster_x, caster_y) = world
        .players
        .get(&pid)
        .map(|p| (p.x, p.y))
        .unwrap_or((0.0, 0.0));
    // Serverautorität V1: Ablehnungen (u. a. toter Caster — ein manipulierter
    // Client ignoriert ggf. den Todeszustand und castet weiter) verändern den
    // Zustand nicht; sie werden nur verworfen (+ Auffälligkeit geloggt).
    for event in &events {
        if let crate::combat::events::CombatEvent::AbilityResult {
            outcome: crate::combat::events::AbilityOutcome::Failed,
            reason: Some(reason),
            ability_id,
            ..
        } = event
        {
            crate::security::log_reject(
                world.players.get(&pid),
                conn_id,
                &crate::security::RejectInfo {
                    reason: reason.clone().into(),
                    msg_type: crate::protocol::c2s::ABILITY,
                    detail: format!("ability={ability_id}"),
                },
                0,
            );
            break;
        }
    }
    for event in &events {
        crate::combat::ability::broadcast_combat_event(
            &world, caster_x, caster_y, ctx.cfg.aofb_radius, event,
        );
    }
}

/// CHAT: Eltern-Gate, 240-Zeichen-Cap, AOFB-Broadcast (+ Echo an selbst).
pub async fn handle_chat(
    parental: &SharedParental,
    shared: &Shared,
    groups: crate::group::SharedGroups,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
    aofb_radius: f64,
) {
    let pid = {
        let world = shared.lock().await;
        match world.by_conn.get(&conn_id) {
            Some(pid) => pid.clone(),
            None => return,
        }
    };
    if !parental::chat_allowed(parental, &pid).await {
        let _ = tx.send(
            Frame::new(
                seq,
                s2c::PARENTAL_RESULT,
                serde_json::json!({"ok": false, "reason": "chat_locked"}),
            )
            .encode(),
        );
        return;
    }
    let text = data.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let text = truncate_chat(text);
    if text.is_empty() {
        return;
    }
    let channel = data
        .get("channel")
        .and_then(|v| v.as_str())
        .unwrap_or("local");
    let world = shared.lock().await;
    let Some(me) = world.players.get(&pid) else {
        return;
    };
    let payload = Frame::new(
        0,
        s2c::CHAT,
        serde_json::json!({"from": me.name, "channel": channel, "text": text}),
    )
    .encode();
    if channel == "group" {
        // Gruppensystem V1: the group channel is distance-independent —
        // delivery ONLY to actual members of the sender's group
        // (serverseitig GroupManager, never the radius broadcast). A
        // non-member cannot use the channel (no group → nothing sent).
        let g = groups.lock().await;
        let Some(gid) = g.group_of(&pid) else {
            return;
        };
        // Sender: own message exactly once (Echo, like the other channels).
        let _ = tx.send(payload.clone());
        for mid in g.member_ids(gid) {
            if mid == pid {
                continue;
            }
            if let Some(o) = world.players.get(&mid) {
                let _ = o.tx.send(payload.clone());
            }
        }
        return;
    }
    for o in world.players.values() {
        if o.id == pid {
            // Der Sender ist aus dem Radius-Broadcast ausgeschlossen: er
            // erhaelt unten das direkte Echo genau einmal (kein Doppel).
            // Zugehoerigkeit: pid stammt aus der verbindungseigenen
            // by_conn-Zuordnung (Ownership), nicht aus der Nachricht.
            continue;
        }
        if (o.x - me.x).hypot(o.y - me.y) > aofb_radius {
            continue;
        }
        let _ = o.tx.send(payload.clone());
    }
    let _ = tx.send(payload);
}

// ── Gruppensystem V1 (docs/Gruppensystem.md §§1–9) ──────────────────────

/// GROUP_INFO-Payload: Mitgliedsdaten (id, name, class, level, hp, mp,
/// online, is_leader, in_range, effects) + leader_id. in_range = online
/// UND innerhalb cfg.range um den aktuellen Leiter (§3, Mittelpunkt).
fn group_info_json(
    world: &World,
    groups: &GroupManager,
    group_id: u64,
) -> Option<serde_json::Value> {
    let group = groups.get_group(group_id)?;
    let leader_pos = world.players.get(&group.leader_id).map(|p| (p.x, p.y));
    let members: Vec<serde_json::Value> = group
        .members
        .values()
        .map(|m| {
            let p = world.players.get(&m.player_id);
            let (x, y) = p.map(|p| (p.x, p.y)).unwrap_or((0.0, 0.0));
            let in_range = leader_pos.is_some_and(|(lx, ly)| {
                (lx - x).hypot(ly - y) <= groups.cfg.range
            });
            let effects: Vec<&str> = p
                .map(|p| {
                    p.effects
                        .iter()
                        .filter(|e| e.kind.tickable())
                        .map(|e| e.kind.key())
                        .collect()
                })
                .unwrap_or_default();
            serde_json::json!({
                "id": m.player_id,
                "name": p.map(|p| p.name.as_str()).unwrap_or(""),
                "class": p.map(|p| p.char_class.as_str()).unwrap_or(""),
                "level": p.map(|p| p.level).unwrap_or(0),
                "hp": p.map(|p| p.hp).unwrap_or(0),
                "max_hp": p.map(|p| p.max_hp).unwrap_or(0),
                "mp": p.map(|p| p.mana).unwrap_or(0),
                "max_mp": p.map(|p| p.max_mana).unwrap_or(0),
                "online": m.online,
                "is_leader": group.leader_id == m.player_id,
                "in_range": m.online && in_range,
                "effects": effects,
            })
        })
        .collect();
    Some(serde_json::json!({
        "group_id": group.id,
        "leader_id": group.leader_id,
        "members": members,
    }))
}

fn broadcast_group_info(world: &World, groups: &GroupManager, group_id: u64) {
    let Some(info) = group_info_json(world, groups, group_id) else {
        return;
    };
    let frame = Frame::new(0, s2c::GROUP_INFO, info).encode();
    for pid in groups.member_ids(group_id) {
        if let Some(p) = world.players.get(&pid) {
            let _ = p.tx.send(frame.clone());
        }
    }
}

fn group_toast(world: &World, groups: &GroupManager, group_id: u64, text: &str) {
    let frame = Frame::new(
        0,
        s2c::GROUP_TOAST,
        serde_json::json!({"text": text, "kind": "group"}),
    )
    .encode();
    for pid in groups.member_ids(group_id) {
        if let Some(p) = world.players.get(&pid) {
            let _ = p.tx.send(frame.clone());
        }
    }
}

fn send_invite_s2c(world: &World, target_id: &str, group_id: u64, from_id: &str, from_name: &str) {
    if let Some(p) = world.players.get(target_id) {
        let _ = p.tx.send(
            Frame::new(
                0,
                s2c::GROUP_INVITE_S2C,
                serde_json::json!({
                    "group_id": group_id,
                    "from_id": from_id,
                    "from_name": from_name,
                }),
            )
            .encode(),
        );
    }
}

/// §2: Leiter lädt einen (online) Spieler ein. S2C-Einladung an Ziel.
pub async fn handle_group_invite(ctx: &Ctx, conn_id: u64, data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let mut groups = ctx.groups.lock().await;
    let Some(gid) = groups.group_of(&pid) else {
        return;
    };
    if !groups.is_leader(&pid) {
        return;
    }
    let target_id = get_str(data, "target_id");
    if target_id.is_empty()
        || target_id == pid
        || !world.players.contains_key(&target_id)
    {
        return;
    }
    if groups.invite(gid, &pid, &target_id, Instant::now()).is_ok() {
        let leader_name = world
            .players
            .get(&pid)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        send_invite_s2c(&world, &target_id, gid, &pid, &leader_name);
        let text = format!("{leader_name} hat {target_id} eingeladen");
        group_toast(&world, &groups, gid, &text);
    }
}

/// §2: Einladung annehmen/ablehnen. {group_id, accept}
pub async fn handle_group_invite_react(ctx: &Ctx, conn_id: u64, data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let mut groups = ctx.groups.lock().await;
    let group_id = data.get("group_id").and_then(|v| v.as_u64()).unwrap_or(0);
    if group_id == 0 {
        return;
    }
    let accept = data.get("accept").and_then(|v| v.as_bool()).unwrap_or(false);
    if accept {
        if groups.accept_invite(group_id, &pid, Instant::now()).is_ok() {
            group_toast(&world, &groups, group_id, "Ein Spieler ist der Gruppe beigetreten");
            broadcast_group_info(&world, &groups, group_id);
        }
    } else if groups.reject_invite(group_id, &pid).is_ok() {
        group_toast(&world, &groups, group_id, "Eine Einladung wurde abgelehnt");
    }
}

/// §3: Mitglied schlägt Spieler vor (Leiter entscheidet). {target_id}
pub async fn handle_group_suggest(ctx: &Ctx, conn_id: u64, data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
let mut groups = ctx.groups.lock().await;
    // Nur Leiter lädt ein. Ein Gruppenloser gründet die Gruppe mit der
    // ersten Einladung; ein (Nicht-Leiter-)Mitglied darf nicht einladen.
    let gid = if groups.is_leader(&pid) {
        match groups.group_of(&pid) {
            Some(gid) => gid,
            None => return,
        }
    } else {
        if groups.group_of(&pid).is_some() {
            return;
        }
        match groups.create_group(&pid, Instant::now()) {
            Ok(gid) => gid,
            Err(_) => return,
        }
    };
    let target_id = get_str(data, "target_id");
    if target_id.is_empty() || target_id == pid || !world.players.contains_key(&target_id) {
        return;
    }
    if groups.propose(gid, &pid, &target_id).is_ok() {
        let member_name = world
            .players
            .get(&pid)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let text = format!("{member_name} schlägt {target_id} vor");
        group_toast(&world, &groups, gid, &text);
    }
}

/// §3: Leiter entscheidet über Vorschlag. {target_id, accept}
pub async fn handle_group_suggest_decide(ctx: &Ctx, conn_id: u64, data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let mut groups = ctx.groups.lock().await;
    let Some(gid) = groups.group_of(&pid) else {
        return;
    };
    if !groups.is_leader(&pid) {
        return;
    }
    let target_id = get_str(data, "target_id");
    let accept = data.get("accept").and_then(|v| v.as_bool()).unwrap_or(false);
    if target_id.is_empty() {
        return;
    }
    if accept {
        if !world.players.contains_key(&target_id) {
            groups.reject_proposal(gid, &pid, &target_id).ok();
            return;
        }
        if groups.approve_proposal(gid, &pid, &target_id, Instant::now()).is_ok() {
            let leader_name = world
                .players
                .get(&pid)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            send_invite_s2c(&world, &target_id, gid, &pid, &leader_name);
            let text = format!("{leader_name} schickt {target_id} eine Einladung");
            group_toast(&world, &groups, gid, &text);
        }
    } else if groups.reject_proposal(gid, &pid, &target_id).is_ok() {
        let text = format!("Der Vorschlag für {target_id} wurde abgelehnt");
        group_toast(&world, &groups, gid, &text);
    }
}

/// §2: Mitglied verlässt Gruppe (Leiter muss erst übertragen).
pub async fn handle_group_leave(ctx: &Ctx, conn_id: u64, _data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let mut groups = ctx.groups.lock().await;
    let Some(gid) = groups.group_of(&pid) else {
        return;
    };
    if let Err(group::GroupError::LeaderCannotLeave) = groups.leave(gid, &pid, Instant::now()) {
        group_toast(&world, &groups, gid, "Leiter muss zuerst die Leitung übertragen");
        return;
    }
    let name = world
        .players
        .get(&pid)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    let text = format!("{name} hat die Gruppe verlassen");
    group_toast(&world, &groups, gid, &text);
    broadcast_group_info(&world, &groups, gid);
    // Self-confirmation to the leaving player (no longer a member, so the
    // member-broadcast above skips him): distinct kind lets the Client
    // clear his group view without inventing anything locally.
    if let Some(p) = world.players.get(&pid) {
        let _ = p.tx.send(
            Frame::new(
                0,
                s2c::GROUP_TOAST,
                serde_json::json!({"text": text, "kind": "left"}),
            )
            .encode(),
        );
    }
}

/// §2: Leiter entfernt Mitglied. {target_id}
pub async fn handle_group_kick(ctx: &Ctx, conn_id: u64, data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let mut groups = ctx.groups.lock().await;
    let Some(gid) = groups.group_of(&pid) else {
        return;
    };
    if !groups.is_leader(&pid) {
        return;
    }
    let target_id = get_str(data, "target_id");
    if target_id.is_empty()
        || groups.kick(gid, &pid, &target_id, Instant::now()).is_err()
    {
        return;
    }
    let text = format!("{target_id} wurde aus der Gruppe entfernt");
    group_toast(&world, &groups, gid, &text);
    broadcast_group_info(&world, &groups, gid);
    // Self-confirmation to the kicked player (removed from the member list
    // before the broadcasts): distinct kind "kicked" clears his group view.
    if let Some(p) = world.players.get(&target_id) {
        let _ = p.tx.send(
            Frame::new(
                0,
                s2c::GROUP_TOAST,
                serde_json::json!({"text": text, "kind": "kicked"}),
            )
            .encode(),
        );
    }
}

/// §2: Leiter überträgt Leitung. {target_id}
pub async fn handle_group_transfer(ctx: &Ctx, conn_id: u64, data: &serde_json::Value) {
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let mut groups = ctx.groups.lock().await;
    let Some(gid) = groups.group_of(&pid) else {
        return;
    };
    if !groups.is_leader(&pid) {
        return;
    }
    let target_id = get_str(data, "target_id");
    if target_id.is_empty() || groups.transfer_leader(gid, &pid, &target_id).is_err() {
        return;
    }
    let text = format!("{target_id} ist jetzt Gruppenleiter");
    group_toast(&world, &groups, gid, &text);
    broadcast_group_info(&world, &groups, gid);
}

/// PICKUP {loot_id} (Loot System V1): Boden-Loot-Drop aufnehmen.
/// Lock-Reihenfolge wie im Tick-Loop: erst World (shared), dann Groups.
/// PICKUP {loot_id} (Loot System V1): Aufnahmeabsicht serverseitig prüfen
/// und IMMER beantworten — Erfolg oder stabile Ablehnung, jeweils mit dem
/// aktuellen Eigentümer-Inventarstand (S2C INVENTORY). Keine stille Aufnahme:
/// Der Client zeigt ausschließlich bestätigte Serverzustände.
pub async fn handle_pickup(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    let loot_id = get_str(data, "loot_id");
    if loot_id.is_empty() {
        return;
    }
    let mut world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let groups = ctx.groups.lock().await;
    // Serverseitig Sammel-/Pickupreach (docs/Weltzeit_und_Wettersystem.md §15):
    // the autoritative weather scales the loot pickup radius (rain/fog/storm
    // reduce gathering reach). The client never decides this; the server checks
    // it against its own RAM state. A local LootCfg copy carries the effective
    // radius so the global config stays untouched.
    let loot_cfg = {
        let mut c = ctx.cfg.loot.clone();
        c.pickup_radius = c.pickup_radius * world.weather.pickup_factor();
        c
    };
    let result = crate::loot::attempt_pickup(
        &mut world,
        &pid,
        &groups,
        &loot_id,
        Instant::now(),
        &loot_cfg,
    );
    if !world.players.contains_key(&pid) {
        return;
    }
    let mut v = inventory_state_payload(&world, &pid);
    v["loot_id"] = serde_json::Value::String(loot_id);
    let (ok, reason): (bool, Option<&str>) = match result {
        crate::loot::PickupResult::PickedUp => (true, None),
        crate::loot::PickupResult::Missing => (false, Some("unknown_loot")),
        crate::loot::PickupResult::NotClaimed => (false, Some("not_claimed")),
        crate::loot::PickupResult::OutOfRange => (false, Some("out_of_range")),
        crate::loot::PickupResult::CommitPending => (false, Some("trade_commit_pending")),
    };
    v["ok"] = serde_json::Value::Bool(ok);
    if let Some(r) = reason {
        v["reason"] = serde_json::Value::String(r.to_string());
    }
    let _ = tx.send(Frame::new(seq, s2c::INVENTORY, v).encode());
}

/// SPEND_ATTRIBUTE {attribute} (Serverautorität V1): einen freien
/// Attributpunkt serverautoritativ ausgeben.
///
/// Der Client übermittelt NUR die Aktion (welches Attribut). Der Server:
/// 1. bestimmt den Charakter aus dem serverseitigen Zustand,
/// 2. prüft die verfügbaren Punkte (free_attr_points, RAM — nie Clientwerte),
/// 3. erhöht das Attribut intern um genau +1,
/// 4. reduziert den freien Punkt,
/// 5. sendet ATTRIBUTE_RESULT mit dem neuen Stand,
/// 6. persistiert über die bestehende Spool-Architektur (dirty-Flag).
/// Ein lokal manipuliertes `strength = 999` ist bedeutungslos.
pub async fn handle_spend_attribute(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    let attribute = get_str(data, "attribute");
    let mut world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let Some(me) = world.players.get_mut(&pid) else {
        return;
    };
    match crate::security::spend_attribute_point(me, &attribute) {
        Ok(()) => {
            let me = &world.players[&pid];
            let a = &me.attributes;
            let _ = tx.send(
                Frame::new(
                    seq,
                    s2c::ATTRIBUTE_RESULT,
                    serde_json::json!({
                        "ok": true, "attribute": attribute.trim().to_lowercase(),
                        "strength": a.strength, "constitution": a.constitution,
                        "dexterity": a.dexterity, "intelligence": a.intelligence,
                        "wisdom": a.wisdom, "luck": a.luck, "endurance": a.endurance,
                        "free_attr_points": me.free_attr_points,
                    }),
                )
                .encode(),
            );
        }
        Err(e) => {
            let reason = e.reason();
            crate::security::log_reject(
                world.players.get(&pid),
                conn_id,
                &crate::security::RejectInfo {
                    reason: reason.into(),
                    msg_type: crate::protocol::c2s::SPEND_ATTRIBUTE,
                    detail: format!("attribute={attribute}"),
                },
                0,
            );
            let _ = tx.send(
                Frame::new(
                    seq,
                    s2c::ATTRIBUTE_RESULT,
                    serde_json::json!({"ok": false, "reason": reason}),
                )
                .encode(),
            );
        }
    }
}

/// AUCTION_BUY {auction_id} (Serverautorität V1, Anschluss-Stub): Der Client
/// übermittelt NUR die gewünschte Auktion. Der Server ermittelt selbst
/// Existenz, Aktivität, Preis, Käufer-Gold (RAM), Eigentum und Gültigkeit.
///
/// V1-Stand: Es existiert noch kein Auktionshaus-State im Realm (keine
/// auction-Tabellen/kein AH-Modul — siehe docs/Auktionshaus und Marktplatz).
/// Deshalb wird JEDER Kauf aktuell mit `auction_unavailable` abgelehnt
/// (fail-closed, kein Gold-/Item-Transfer), statt Clientwerten zu vertrauen.
/// Die reine Validierungslogik (Preis/Gold/Eigentum aus Serverwerten) liegt
/// in `crate::security::validate_auction_buy` und ist unit-getestet; sobald
/// das Auktionshaus-State existiert, wird der Lookup dort angeschlossen
/// (Aufrufstelle unten markiert) — kein Protokollumbau nötig.
pub async fn handle_auction_buy(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    let auction_id = data
        .get("auction_id")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    let player = world.players.get(&pid);
    // V1: kein AH-State → Angebot serverseitig unbekannt → ablehnen.
    // Später: `let offer = ah_state.lookup(auction_id)` hier einsetzen und
    // `validate_auction_buy(&pid, player.idia, offer.as_ref())` prüfen.
    let err = crate::security::validate_auction_buy(
        &pid,
        player.map(|p| p.idia).unwrap_or(0),
        None,
    )
    .expect_err("ohne AH-State ist kein Kauf gültig");
    crate::security::log_reject(
        player,
        conn_id,
        &crate::security::RejectInfo {
            reason: err.reason().into(),
            msg_type: crate::protocol::c2s::AUCTION_BUY,
            detail: format!("auction_id={auction_id}"),
        },
        0,
    );
    let _ = tx.send(
        Frame::new(
            seq,
            s2c::CHAT,
            serde_json::json!({"from": "", "channel": "system",
                "text": "Auktionshaus ist derzeit nicht verfügbar."}),
        )
        .encode(),
    );
}

/// NPC_TALK {npc_id, action, item_id?, item_uuid?, history_id?, count?}
/// (NPC-Händler, docs/Handelssystem.md §13): `action` ist `open`, `buy`,
/// `sell` oder `buyback`. Preise, Eigentum, Mengen und Gold stammen aus
/// Serverwerten; Clientpreise und behauptete Endwerte sind bedeutungslos.
/// `seq` ist Korrelation und wird zurückgespiegelt; wiederholte gültige
/// Absichten sind weitere Operationen (kein Dedup).
///
/// Ablauf: Ownership unter der World-Sperre auflösen (verloren → stiller
/// Rückzug ohne Antwort und ohne Mutation), dann `trade::attempt_trade`
/// (validieren + atomar übernehmen). Erfolg antwortet `NPC_TEXT` mit dem
/// resultierenden Währungs-/Historyzustand, Ablehnung mit stabilem `reason`.
/// Zusätzlich: `quest_offers`/`quest_accept` mit `quest_id?` auf denselben
/// Nachrichten-IDs, getrennt vom Händlerzweig (Quest-System.md §27.27).
pub async fn handle_npc_talk(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    if get_str(data, "action").as_str() == "talk" {
        crate::conversation::handle(ctx, tx, conn_id, seq, data).await;
        return;
    }
    if matches!(
        get_str(data, "action").as_str(),
        "quest_offers" | "quest_accept"
    ) {
        crate::npc_quest::handle(ctx, tx, conn_id, seq, data).await;
        return;
    }
    // L3 Klassentrainer (docs/Klassensystem.md): Angebot und Wahl laufen
    // auf derselben NPC_TALK/NPC_TEXT-Leitung, Reichweite wie beim Handel.
    if matches!(
        get_str(data, "action").as_str(),
        "class_offers" | "class_choose"
    ) {
        crate::class_trainer::handle(
            &ctx.shared,
            tx,
            conn_id,
            seq,
            data,
            ctx.cfg.loot.pickup_radius,
        )
        .await;
        return;
    }
    if matches!(get_str(data, "action").as_str(), "quest_turn_ins" | "quest_turn_in") {
        crate::npc_quest::handle_turn_in(ctx, tx, conn_id, seq, data).await;
        return;
    }
    let action = match crate::trade::TradeAction::parse(&get_str(data, "action")) {
        Some(a) => a,
        None => {
            send_trade_reject(tx, seq, None, crate::trade::TradeReject::UnknownAction);
            return;
        }
    };
    let req = crate::trade::TradeRequest {
        npc_id: get_str(data, "npc_id"),
        action,
        item_id: get_str(data, "item_id"),
        item_uuid: get_str(data, "item_uuid"),
        history_id: get_str(data, "history_id"),
        count: data.get("count").and_then(|v| v.as_i64()).unwrap_or(0),
    };
    let mut world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    if !world.players.contains_key(&pid) {
        return;
    }
    match crate::trade::attempt_trade(
        &mut world,
        &ctx.quest,
        ctx.cfg.loot.pickup_radius,
        &pid,
        &req,
    ) {
        Ok(out) => {
            let _ = tx.send(
                Frame::new(
                    seq,
                    s2c::NPC_TEXT,
                    crate::trade::success_payload(&out),
                )
                .encode(),
            );
            // Mutierende Aktionen (buy/sell/buyback) pushen den neuen
            // Eigentümer-Stand (S2C INVENTORY, seq 0 als Push);
            // open verändert nichts und braucht keinen Push.
            if out.action != crate::trade::TradeAction::Open {
                let payload = inventory_state_payload(&world, &pid);
                let _ = tx.send(Frame::new(0, s2c::INVENTORY, payload).encode());
            }
        }
        Err(reject) => {
            crate::security::log_reject(
                world.players.get(&pid),
                conn_id,
                &crate::security::RejectInfo {
                    reason: reject.reason().into(),
                    msg_type: crate::protocol::c2s::NPC_TALK,
                    detail: format!("action={}", req.action.as_str()),
                },
                0,
            );
            send_trade_reject(tx, seq, Some(req.action.as_str()), reject);
        }
    }
}

/// INVENTORY {action, item_uuid?, target_area?, target_slot?, target_bag?,
/// count?, slot?} (Teststand-Inventar, docs/inventory_system.md §19):
/// `action` ist `move`, `equip`, `unequip` oder `use`. Der Client sendet
/// ausschließlich Absichten; Eigentum (aktuelle Ownership), Quell-/Zielslot,
/// Kapazität, Item-/Ausrüstungsregeln und Handelssperren prüft
/// `inventory_actions::attempt_inventory_action` unter der World-Sperre.
/// `seq` ist Korrelation und wird zurückgespiegelt; wiederholte gültige
/// Absichten sind weitere Operationen (kein Dedup).
///
/// Ablauf: Ownership unter der World-Sperre auflösen (verloren → stiller
/// Rückzug ohne Antwort und ohne Mutation). Erfolg antwortet S2C 25
/// INVENTORY_RESULT (`ok:true`) und pusht danach den Eigentümer-Stand per
/// S2C 23 INVENTORY (seq 0); Ablehnung antwortet nur S2C 25 (`ok:false` +
/// stabiler `reason`, keine Mutation, kein Push nötig — der bestätigte
/// Stand gilt weiter).
pub async fn handle_inventory(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    use crate::inventory_actions::{
        attempt_inventory_action, parse_request, reject_payload, success_payload,
    };
    let req = match parse_request(data) {
        Ok(req) => req,
        Err(reject) => {
            let action = crate::inventory_actions::InventoryAction::parse(&get_str(data, "action"));
            let _ = tx.send(
                Frame::new(seq, s2c::INVENTORY_RESULT, reject_payload(action, reject)).encode(),
            );
            return;
        }
    };
    let action = req.action;
    let mut world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    if !world.players.contains_key(&pid) {
        return;
    }
    match attempt_inventory_action(&mut world, &pid, &req, std::time::SystemTime::now()) {
        Ok(out) => {
            let _ = tx.send(Frame::new(seq, s2c::INVENTORY_RESULT, success_payload(&out)).encode());
            // A confirmed Heil-/Manatrank changes HP and/or Mana: the Client
            // reads those ONLY from server frames (STATE carries own HP,
            // VITALS own Mana) — no local prediction, no new UI.
            if action == crate::inventory_actions::InventoryAction::Use {
                if let Some(p) = world.players.get(&pid) {
                    let _ = tx.send(
                        Frame::new(
                            0,
                            s2c::STATE,
                            serde_json::json!({
                                "id": p.id, "x": p.x, "y": p.y, "face": p.face,
                                "hp": p.hp, "max_hp": p.max_hp,
                            }),
                        ).encode(),
                    );
                    let _ = tx.send(crate::world::vitals_frame(p.mana, p.max_mana, p.level).encode());
                }
            }
            // Bestätigter Folgestand (Eigentümer-Sicht, seq 0 als Push);
            // Ablehnungen brauchen keinen Push (nichts geändert).
            let payload = inventory_state_payload(&world, &pid);
            let _ = tx.send(Frame::new(0, s2c::INVENTORY, payload).encode());
        }
        Err(reject) => {
            crate::security::log_reject(
                world.players.get(&pid),
                conn_id,
                &crate::security::RejectInfo {
                    reason: reject.reason().into(),
                    msg_type: crate::protocol::c2s::INVENTORY,
                    detail: format!("action={}", action.as_str()),
                },
                0,
            );
            let _ = tx.send(
                Frame::new(
                    seq,
                    s2c::INVENTORY_RESULT,
                    reject_payload(Some(action), reject),
                )
                .encode(),
            );
        }
    }
}

/// NPC_TEXT-Ablehnung im Händler-Antwortmuster (unbekannte Aktion ohne
/// Aktionsfeld, sonst mit).
fn send_trade_reject(
    tx: &mpsc::UnboundedSender<String>,
    seq: i64,
    action: Option<&str>,
    reject: crate::trade::TradeReject,
) {
    let mut v = serde_json::json!({"ok": false, "reason": reject.reason()});
    if let Some(a) = action {
        v["action"] = serde_json::Value::String(a.to_string());
    }
    let _ = tx.send(Frame::new(seq, s2c::NPC_TEXT, v).encode());
}

/// PLAYER_TRADE (Spielerhandel, docs/Handelssystem.md §15): Dialog und
/// Angebote auf dem bestehenden Zwei-Charakter-Commit. `seq` bleibt
/// Korrelation und wird nur zurückgespiegelt (kein Idempotenz-Dedup auf
/// Wire-Ebene; wiederholte Bestätigungen erzeugen durch deterministische
/// Commit-Kennung plus Receipt-Dedup keinen zweiten Commit).
pub async fn handle_player_trade(
    ctx: &Ctx,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    use crate::player_trade::{
        accept_dialog, cancel_dialog, commit_failed, commit_succeeded, commit_uncertain,
        confirm_dialog, decline_dialog, failure_payload, request_dialog, send_notes, set_offer,
        DialogOffer, PlayerTradeAction, PlayerTradeReject,
    };
    let action = match PlayerTradeAction::parse(&get_str(data, "action")) {
        Some(a) => a,
        None => {
            let _ = tx.send(
                Frame::new(
                    seq,
                    s2c::PLAYER_TRADE,
                    serde_json::json!({"ok": false, "reason": PlayerTradeReject::UnknownAction.reason()}),
                )
                .encode(),
            );
            return;
        }
    };
    // Aktionsbezogene Eingaben werden vor der World-Sperre aus dem JSON
    // gelöst (reine Parsierung; fachliche Prüfung läuft unter der Sperre).
    enum Input {
        Request { target: String },
        Bare,
        Offer { offer: Result<DialogOffer, ()> },
        Confirm { version: Option<u64> },
    }
    let input = match action {
        PlayerTradeAction::Request => Input::Request {
            target: get_str(data, "target_id"),
        },
        PlayerTradeAction::Accept | PlayerTradeAction::Decline | PlayerTradeAction::Cancel => {
            Input::Bare
        }
        PlayerTradeAction::Offer => Input::Offer {
            offer: parse_trade_offer(data),
        },
        PlayerTradeAction::Confirm => Input::Confirm {
            version: data.get("version").and_then(|v| v.as_u64()),
        },
    };
    let dialog_id = get_str(data, "dialog_id");
    let now = Instant::now();
    let radius = ctx.cfg.loot.pickup_radius;
    let mut world = ctx.shared.lock().await;
    let Some(pid) = world.by_conn.get(&conn_id).cloned() else {
        return;
    };
    if !world.players.contains_key(&pid) {
        return;
    }
    let outcome = match input {
        Input::Request { target } => {
            if target.is_empty() {
                Err(crate::player_trade::DialogFailure::reject(
                    PlayerTradeReject::UnknownTarget,
                ))
            } else {
                request_dialog(&mut world, now, radius, &pid, &target)
            }
        }
        Input::Bare => match action {
            PlayerTradeAction::Accept => accept_dialog(&mut world, now, radius, &pid, &dialog_id),
            PlayerTradeAction::Decline => decline_dialog(&mut world, now, &pid, &dialog_id),
            _ => cancel_dialog(&mut world, now, &pid, &dialog_id),
        },
        Input::Offer { offer } => match offer {
            Ok(offer) => set_offer(
                &mut world, &ctx.quest, now, radius, &pid, &dialog_id, &offer,
            ),
            Err(()) => Err(crate::player_trade::DialogFailure::reject_on(
                PlayerTradeReject::InvalidOffer,
                &dialog_id,
            )),
        },
        Input::Confirm { version } => match version {
            Some(v) => confirm_dialog(&mut world, &ctx.quest, now, radius, &pid, &dialog_id, v),
            None => Err(crate::player_trade::DialogFailure::reject_on(
                PlayerTradeReject::StaleVersion,
                &dialog_id,
            )),
        },
    };
    match outcome {
        Ok(out) => {
            if let Some(msg) = out.actor_msg {
                let _ = tx.send(Frame::new(seq, s2c::PLAYER_TRADE, msg).encode());
            }
            send_notes(&world, &out.partner_msgs);
            // Beidseitig bestätigt: finaler Austausch ausschließlich über
            // den bestehenden Zwei-Charakter-Commit. Die World-Sperre wird
            // vor den Datei-/DB-Awaits freigegeben (Gate → World).
            if let Some(request) = out.commit {
                let commit_id = request.commit_id.clone();
                // Verbindliche Nachprüfung (Version, Bestätigungen,
                // Eigentümer, Alive-/Reichweitenstand, Bindung, Questschutz,
                // Eigentum/Mengen/Idia) unter den erworbenen Gates und
                // derselben Sperre wie die Vorbereitung; Inventarmechanik und
                // Kapazität prüft der bestehende Pfad atomar danach.
                let version = world
                    .player_trade_dialogs
                    .get(&dialog_id)
                    .map(|d| d.version)
                    .unwrap_or(0);
                let dialog_id_c = dialog_id.clone();
                let req_c = request.clone();
                let validate = move |w: &crate::world::World| {
                    crate::player_trade::validate_binding_preparation(
                        w,
                        &ctx.quest,
                        radius,
                        &dialog_id_c,
                        version,
                        &req_c,
                    )
                };
                drop(world);
                let result = crate::persist::commit_validated_trade(
                    ctx.persist.spool(),
                    &ctx.shared,
                    request,
                    validate,
                )
                .await;
                let mut world = ctx.shared.lock().await;
                match result {
                    Ok(()) => {
                        // Erfolg erst nach bestätigter Spool-Dauerhaftigkeit
                        // und gemeinsamer RAM-Übernahme (Vertrag des
                        // Commit-Pfads).
                        match commit_succeeded(&mut world, &dialog_id) {
                            Some((cid, balances)) => {
                                for (party, idia) in balances {
                                    let payload = serde_json::json!({
                                        "ok": true, "action": action.as_str(),
                                        "event": "committed",
                                        "dialog_id": dialog_id,
                                        "commit_id": cid,
                                        "idia": idia,
                                    });
                                    // Zustellung über die aktuell zuständige
                                    // Verbindung des Charakters (Takeover-
                                    // sicher, analog zu Partner-Pushes); `seq`
                                    // bleibt Korrelation der Anfrage.
                                    send_to_current(&world, tx, &party, &pid, seq, payload);
                                    // INVENTORY-Folgestand je Partei
                                    // (Eigentümer-Sicht, seq 0 als Push):
                                    // erst nach bestätigtem Commit, nie bei
                                    // Pending — Pending ist kein Erfolg.
                                    let inv = inventory_state_payload(&world, &party);
                                    if let Some(p) = world.players.get(&party) {
                                        p.send(&Frame::new(0, s2c::INVENTORY, inv));
                                    }
                                }
                            }
                            None => {
                                // Dialog während des Commits entfallen (kein
                                // Zweiteffekt): idempotentes Erfolgs-Echo an
                                // die aktuelle Verbindung des Auslösers.
                                let payload = serde_json::json!({
                                    "ok": true, "action": action.as_str(),
                                    "event": "committed", "dialog_id": dialog_id,
                                });
                                send_to_current(&world, tx, &pid, &pid, seq, payload);
                            }
                        }
                    }
                    Err(e) => {
                        log::error!("player trade commit {commit_id} failed: {e}");
                        if world.prepared_trades.contains_key(&commit_id) {
                            // Unklare Veröffentlichung: als pending
                            // behandeln; keine falsche Erfolgs- oder
                            // Rücknahmemeldung. Die bestehende
                            // Wiederherstellungspflicht läuft weiter.
                            if let Some(parties) = commit_uncertain(&mut world, &dialog_id) {
                                for party in parties {
                                    let payload = serde_json::json!({
                                        "ok": true, "action": action.as_str(),
                                        "event": "pending",
                                        "reason": PlayerTradeReject::TradePending.reason(),
                                        "dialog_id": dialog_id,
                                        "commit_id": commit_id,
                                    });
                                    send_to_current(&world, tx, &party, &pid, seq, payload);
                                }
                            }
                        } else if let Some((actor_msg, partners)) =
                            commit_failed(&mut world, &pid, &dialog_id)
                        {
                            let _ = tx.send(Frame::new(seq, s2c::PLAYER_TRADE, actor_msg).encode());
                            send_notes(&world, &partners);
                        } else {
                            let _ = tx.send(
                                Frame::new(
                                    seq,
                                    s2c::PLAYER_TRADE,
                                    serde_json::json!({
                                        "ok": false, "action": action.as_str(),
                                        "reason": PlayerTradeReject::NoDialog.reason(),
                                        "dialog_id": dialog_id,
                                    }),
                                )
                                .encode(),
                            );
                        }
                    }
                }
            }
        }
        Err(failure) => {
            crate::security::log_reject(
                world.players.get(&pid),
                conn_id,
                &crate::security::RejectInfo {
                    reason: failure.reason.reason().into(),
                    msg_type: crate::protocol::c2s::PLAYER_TRADE,
                    detail: format!("action={}", action.as_str()),
                },
                0,
            );
            let _ = tx.send(
                Frame::new(seq, s2c::PLAYER_TRADE, failure_payload(&failure, action)).encode(),
            );
            send_notes(&world, &failure.partner_msgs);
        }
    }
}

/// Stellt eine Commit-Folgemeldung über die aktuell zuständige Verbindung
/// eines Charakters zu (Takeover-sicher, analog zu Partner-Pushes): Der
/// Auslöser erhält sie mit dem `seq`-Echo seiner ursprünglichen Anfrage,
/// alle anderen mit `seq` 0. Ist der Charakter weg, fällt die Sendung an den
/// mitgegebenen Verbindungssender zurück (toter Kanal, wirkungslos).
fn send_to_current(
    world: &crate::world::World,
    tx: &mpsc::UnboundedSender<String>,
    party: &str,
    actor: &str,
    seq: i64,
    payload: serde_json::Value,
) {
    let out_seq = if party == actor { seq } else { 0 };
    if let Some(p) = world.players.get(party) {
        p.send(&Frame::new(out_seq, s2c::PLAYER_TRADE, payload));
    } else {
        let _ = tx.send(Frame::new(out_seq, s2c::PLAYER_TRADE, payload).encode());
    }
}

/// Löst ein Angebots-Payload (`items: [{item_uuid, count}]`, `idia`) rein
/// syntaktisch auf. Fachliche Prüfung (Eigentum/Bindung/Quest/Mengen)
/// läuft unter der World-Sperre in `player_trade::set_offer`.
fn parse_trade_offer(data: &serde_json::Value) -> Result<crate::player_trade::DialogOffer, ()> {
    use crate::player_trade::{DialogOffer as Offer, OfferedItem as Entry, MAX_OFFER_ITEMS};
    let idia = data.get("idia").and_then(|v| v.as_i64()).unwrap_or(0);
    let items = data.get("items").and_then(|v| v.as_array()).ok_or(())?;
    if items.len() > MAX_OFFER_ITEMS {
        return Err(());
    }
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let uuid = it
            .get("item_uuid")
            .and_then(|v| v.as_str())
            .ok_or(())?
            .to_string();
        let count = it.get("count").and_then(|v| v.as_i64()).ok_or(())?;
        out.push(Entry {
            item_uuid: uuid,
            count,
        });
    }
    Ok(Offer { items: out, idia })
}

/// HEARTBEAT → SYNC-ACK (plus Ping-/Aktivitäts-Update).
pub async fn handle_heartbeat(
    shared: &Shared,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    seq: i64,
    data: &serde_json::Value,
) {
    {
        let mut world = shared.lock().await;
        if let Some(pid) = world.by_conn.get(&conn_id).cloned() {
            if let Some(me) = world.players.get_mut(&pid) {
                me.last_activity = Instant::now();
                if let Some(ping) = data.get("ping_ms").and_then(|v| v.as_f64()) {
                    if ping >= 0.0 && ping < 10000.0 {
                        me.ping_ms = ping.round() as u32;
                    }
                }
            }
        }
    }
    let _ = tx.send(Frame::new(seq, s2c::SYNC, serde_json::json!({"ack_seq": seq})).encode());
}

#[cfg(test)]
pub(crate) mod tests {
    // Lokal-HTTP-Stub für die signierten Auth-API-Aufrufe: canned
    // JSON-Responses für /handoff/validate und /session/validate,
    // konfigurierbar pro Test (Signature wird im Test nicht geprüft).

    use super::*;
    use crate::auth_api::AuthApi;
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    struct StubState {
        handoff_resp: String,
        handoff_status: u16,
        session_resp: String,
        session_status: u16,
        /// Canned-Antwort für `POST /parental/status` (Elternkontrolle am
        /// Login). Vorher lieferte der Stub für diesen Pfad `unknown path`,
        /// wodurch `parental::attach` immer mit `status_unavailable` scheiterte
        /// und der Zustand nach einem Attach nicht beobachtbar war.
        parental_resp: String,
        parental_status: u16,
    }

    async fn start_stub(handoff_resp: &str, session_resp: &str) -> AuthApi {
        start_stub_status(handoff_resp, 200, session_resp, 200).await
    }

    /// Stub mit zusätzlich konfigurierbarer Elternkontroll-Antwort.
    async fn start_stub_with_parental(
        handoff_resp: &str,
        session_resp: &str,
        parental_resp: &str,
    ) -> AuthApi {
        start_stub_full(handoff_resp, 200, session_resp, 200, parental_resp, 200).await
    }

    async fn start_stub_status(
        handoff_resp: &str,
        handoff_status: u16,
        session_resp: &str,
        session_status: u16,
    ) -> AuthApi {
        start_stub_full(
            handoff_resp,
            handoff_status,
            session_resp,
            session_status,
            PARENTAL_ON,
            200,
        )
        .await
    }

    /// Elternkontrolle aktiv, Chat gesperrt: `parental::chat_allowed` ist dann
    /// genau dann `false`, wenn ein Zustand für den Charakter existiert —
    /// damit ist das Anlegen bzw. Entfernen des Zustands beobachtbar.
    const PARENTAL_ON: &str = r#"{"enabled":true,"chat_allowed":false}"#;

    #[allow(clippy::too_many_arguments)]
    async fn start_stub_full(
        handoff_resp: &str,
        handoff_status: u16,
        session_resp: &str,
        session_status: u16,
        parental_resp: &str,
        parental_status: u16,
    ) -> AuthApi {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let state = StubState {
            handoff_resp: handoff_resp.to_string(),
            session_resp: session_resp.to_string(),
            session_status,
            handoff_status,
            parental_resp: parental_resp.to_string(),
            parental_status,
        };
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    break;
                };
                let (r, mut w) = tokio::io::split(sock);
                let h_resp = state.handoff_resp.clone();
                let h_status = state.handoff_status;
                let s_resp = state.session_resp.clone();
                let s_status = state.session_status;
                let p_resp = state.parental_resp.clone();
                let p_status = state.parental_status;
                tokio::spawn(async move {
                    let mut br = tokio::io::BufReader::new(r);
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let n = br.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if String::from_utf8_lossy(&buf).contains("\r\n\r\n") || buf.len() > 8192 {
                            break;
                        }
                    }
                    let reqhead = String::from_utf8_lossy(&buf);
                    let path = reqhead
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("");
                    let (resp, status) = if path == "/handoff/validate" {
                        (h_resp, h_status)
                    } else if path == "/session/validate" {
                        (s_resp, s_status)
                    } else if path == "/parental/status" {
                        (p_resp, p_status)
                    } else {
                        (r#"{"error":"unknown path"}"#.to_string(), 200)
                    };
                    let raw = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        resp.len(),
                        resp
                    );
                    let _ = w.write_all(raw.as_bytes()).await;
                });
            }
        });
        api(&format!("http://{addr}"))
    }

    fn api(url: &str) -> AuthApi {
        AuthApi::new(&crate::config::AuthApiConfig {
            url: url.to_string(),
            service_id: "realm-de1-service".into(),
            secret: "s3cret".into(),
        })
        .expect("authapi client")
    }

    const HANDOFF_OK: &str = r#"{"valid":true,"account_id":7,"realm_id":42}"#;
    const HANDOFF_DEAD: &str = r#"{"valid":false,"account_id":null,"realm_id":null}"#;
    const HANDOFF_RELM: &str = r#"{"valid":true,"account_id":7,"realm_id":9}"#;
    const SESSION_OK: &str = r#"{"valid":true,"account_id":7,"expires_at":"2030-01-01T00:00:00Z"}"#;
    const SESSION_DEAD: &str = r#"{"valid":false,"account_id":null,"expires_at":null}"#;
    const SESSION_OTHER: &str =
        r#"{"valid":true,"account_id":8,"expires_at":"2030-01-01T00:00:00Z"}"#;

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
            respawn_jitter: 0.0,
        }
    }

    /// Testkontext für die fail-closed-Prüfungen des HELLO-Einstiegs: Auth-API
    /// bewusst deaktiviert (`verify_entry` -> Konto 0), Datenbank als nicht
    /// erreichbarer Lazy-Pool. Ein gültiger Canonical-`char_id` erreicht damit
    /// nachweisbar Gate und World-Logik; jeder DB-Zugriff schlägt fehl.
    /// Gespiegelt aus `net::tests::test_ctx`.
    pub(crate) async fn test_ctx() -> std::sync::Arc<Ctx> {
        use std::collections::HashMap;
        let dir = std::env::temp_dir().join(format!(
            "andora-realm-hello-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let env = HashMap::<String, String>::new();
        let cfg = std::sync::Arc::new(crate::config::Config {
            realm_id: 1,
            ws_port: 3001,
            health_port: 3002,
            ws_bind_host: String::new(),
            health_bind_host: String::new(),
            tick_ms: 100,
            aofb_radius: 20.0,
            render_cap: 64,
            ollama_url: String::new(),
            auth_api: crate::config::AuthApiConfig {
                url: String::new(),
                service_id: String::new(),
                secret: String::new(),
            },
            coordinator: crate::config::CoordinatorConfig {
                url: String::new(),
                service_id: String::new(),
                secret: String::new(),
            },
            mail_inbound: crate::config::MailInboundConfig {
                service_id: String::new(),
                secret: String::new(),
            },
            realm_db: crate::config::DbConfig {
                host: "127.0.0.1".into(),
                port: 3306,
                user: "u".into(),
                password: "p".into(),
                database: "realm_state_test".into(),
            },
            migrations_dir: String::new(),
            content_root: String::new(),
            i18n_root: String::new(),
            allow_destructive: false,
            combat: crate::config::combat_config(&env),
            npc: crate::config::npc_config(&env),
            group: crate::config::group_config(&env),
            inventory: crate::config::inventory_config(&env),
            loot: crate::config::loot_config(&env),
            progression: crate::config::progression_config(&env),
            persist: crate::config::persist_config(&env),
            weather: crate::config::WeatherCfg::default(),
            death: crate::config::DeathCfg::default(),
            world: crate::config::WorldCfg::default(),
            races: crate::config::RacesCfg::default(),
            security: crate::config::security_config(&env)
                .expect("Testkonfiguration ohne SEC_*-Fehler"),
        });
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(300))
            .connect_lazy("mysql://u:p@127.0.0.1:3306/realm_state_test")
            .unwrap();
        let auth = AuthApi::new(&cfg.auth_api).unwrap();
        test_ctx_with_auth(cfg, db, dir, auth).await
    }

    /// Testkontext mit frei wählbarer Auth-API. Notwendig für die Elternkontrolle:
    /// `parental::attach` legt den Zustand nur bei **aktivierter** Auth-API an
    /// (`account_id != 0`), sonst kehrt es sofort zurück.
    async fn test_ctx_with_auth(
        cfg: std::sync::Arc<crate::config::Config>,
        db: sqlx::MySqlPool,
        dir: std::path::PathBuf,
        auth: AuthApi,
    ) -> std::sync::Arc<Ctx> {
        let _ = &dir;
        let shared = crate::world::new_shared();
        let parental = crate::parental::new_shared(auth.clone());
        let groups = crate::group::new_shared_groups(cfg.group.clone());
        let persist = std::sync::Arc::new(
            crate::spool::PersistRuntime::new(&dir, &cfg.combat.weapon_skill_id).unwrap(),
        );
        std::sync::Arc::new(Ctx {
            cfg,
            db,
            auth,
            shared,
            parental,
            registry: crate::combat::ability::AbilityRegistry::new(),
            groups,
            quest: std::sync::Arc::new(crate::quest::QuestService::new()),
            quest_accept_store: None,
            quest_io_timeout: std::time::Duration::from_millis(20),
            coordinator: std::sync::Arc::new(crate::conversation::CoordinatorClient::modelled()),
            persist,
        })
    }

    fn p30_temp_dir(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d =
            std::env::temp_dir().join(format!("realmrs-p30-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn p30_snapshot(id: &str, rev: i64) -> crate::persist::PersistSnapshot {
        crate::persist::PersistSnapshot {
            player_id: id.to_string(),
            persist_revision: rev,
            captured_at_ms: 1_700_000_000_000 + rev,
            x: 1.0,
            y: 1.0,
            level: 1,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 0,
            idia: 0,
            hp: 100,
            mana: 50,
            attributes: Default::default(),
            char_class: "Adventurer".into(),
            faction_transition: false,
            weapon_skill: 1,
            learned_abilities: vec![],
            // `P-18`: `None` = Altformat ohne Cooldown-Feld; der Cooldown-Bestand
            // bleibt bei diesen Fixtures unberührt.
            cooldowns: None,
            // Item-Lifecycle: `None` = Altformat ohne Lifecycle-Feld.
            item_lifecycle: None,
            inventory: crate::inventory::InventoryState::default(),
            generation: 0,
            dirty: crate::persist::PersistDirty::default(),
        }
    }

    fn hello_frame(char_id: &str) -> serde_json::Value {
        serde_json::json!({
            "t": "hello",
            "char_id": char_id,
            "lang": "de",
            "session_id": "sess-1",
            "handoff_token": "h",
        })
    }

    /// RAM-Player **mit** Owner-Zuordnung. `insert_foreign_player` setzt nur
    /// `players`; für den Owner-Nachweis braucht es zusätzlich `by_conn`, weil
    /// `world::conn_of` ausschließlich `by_conn` auswertet.
    async fn insert_owned_player(ctx: &Ctx, conn_id: u64, player_id: &str) {
        insert_foreign_player(ctx).await;
        ctx.shared
            .lock()
            .await
            .by_conn
            .insert(conn_id, player_id.to_string());
    }

    /// Minimales `db::Character` für die Auflösungslogik.
    fn character_stub(id: &str) -> db::Character {
        db::Character {
            id: id.to_string(),
            name: "hero".into(),
            x: 0.0,
            y: 0.0,
            level: 1,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 0,
            logout_at: None,
            idia: 0,
            persist_revision: 0,
            hp: 100,
            char_class: "Adventurer".into(),
            appearance: Default::default(),
            class: crate::class::ClassStatus::Adventurer,
            faction_transition: false,
            armor: 0,
            mana: 50,
            mana_max: 50,
            race: "Mensch".into(),
            strength: 10,
            dexterity: 10,
            intelligence: 10,
            constitution: 10,
            wisdom: 10,
            luck: 10,
            endurance: 10,
        }
    }

    /// RAM-Player mit fremder `account_id` unter der `char_id` "1" — damit
    /// wird der Ownership-Check für den Account 0 (deaktivierte Auth-API)
    /// unterscheidbar.
    async fn insert_foreign_player(ctx: &Ctx) {
        let (ptx, _prx) = mpsc::unbounded_channel();
        let mut world = ctx.shared.lock().await;
        world.players.insert(
            "1".to_string(),
            crate::world::Player {
                id: "1".into(),
                name: "hero".into(),
                x: 0.0,
                y: 0.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 100,
                max_hp: 100,
                lang: "de".into(),
                account_id: 7,
                session_id: "sess-other".into(),
                entities: Default::default(),
                last_activity: std::time::Instant::now(),
                tx: ptx,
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
                cooldowns: Default::default(),
                active_cast: None,
                learned_abilities: Default::default(),
                attributes: Default::default(),
                max_hp_base: 100,
                max_mana_base: 50,
                sitting: false,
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
        );
    }

    // ---- P-31: fail-closed Charakter-Lookup (kein Create im Login-Pfad) ----

    /// Die kanonische Dezimaldarstellung einer positiven DB-ID wird akzeptiert;
    /// der Wert ist der i32-Wert der Spalte `characters.id INT` (1..=2147483647).
    #[test]
    fn character_id_accepts_canonical_positive_db_id() {
        for (raw, expected) in [
            ("1", 1i32),
            ("7", 7),
            ("42", 42),
            ("1000", 1000),
            ("2147483646", 2147483646),
            ("2147483647", 2147483647),
        ] {
            assert_eq!(
                db::parse_character_id(raw),
                Ok(expected),
                "kanonische ID {raw} muss akzeptiert werden"
            );
            // Nach erfolgreicher Prüfung genau eine kanonische Darstellung:
            // der Gate-/World-/DB-Schlüssel ist `value.to_string()`.
            assert_eq!(
                expected.to_string(),
                raw,
                "Schlüssel muss der kanonischen Darstellung entsprechen"
            );
        }
    }

    /// 0, negative Werte, Nicht-Zahlen, Whitespace, Vorzeichen, nichtkanonische
    /// Aliase und Werte außerhalb des DB-ID-Typs werden abgelehnt. Aliase
    /// derselben ID erzeugen damit keinen zweiten Gate-/Lookup-Schlüssel.
    #[test]
    fn character_id_rejects_non_canonical_zero_negative_and_overflow() {
        // 0 und negative Werte (Positivitätsgrenze).
        assert_eq!(db::parse_character_id("0"), Err("not-positive"));
        // Nicht-Zahlen, Whitespace, Vorzeichen, Dezimalstellen.
        for raw in [
            "abc", "1a", "a1", "1.0", "0x1", "1e3", "١", "1_0", "NaN", "inf", "--1", "1\n", "1\t",
        ] {
            assert_eq!(
                db::parse_character_id(raw),
                Err("not-canonical"),
                "{raw:?} muss nichtkanonisch abgelehnt werden"
            );
        }
        // Whitespace und Vorzeichen (auch mit führendem Null-Alias).
        for raw in [
            "", " ", " 1", "1 ", " 1 ", "\t1", "+1", "-1", "+0", "-0", " -1", "+ 1", "++1", "--1",
        ] {
            let reason = db::parse_character_id(raw);
            assert!(
                matches!(
                    reason,
                    Err("not-canonical") | Err("empty") | Err("not-positive")
                ),
                "{raw:?} muss abgelehnt werden, war {reason:?}"
            );
        }
        // Nichtkanonische Aliase derselben ID.
        for raw in ["01", "007", "000", "0001", "041"] {
            assert_eq!(
                db::parse_character_id(raw),
                Err("not-canonical"),
                "Alias {raw:?} muss abgelehnt werden"
            );
        }
        // Überlauf und Werte außerhalb des Spaltentyps (MariaDB INT, signed).
        for raw in [
            "2147483648",
            "2147483649",
            "4294967295",
            "4294967296",
            "9223372036854775807",
            "18446744073709551615",
            "99999999999999999999",
        ] {
            assert_eq!(
                db::parse_character_id(raw),
                Err("out-of-range"),
                "{raw} liegt außerhalb des DB-ID-Typs"
            );
        }
        // Sehr lange Ziffernfolgen: kein Panik-Verhalten.
        let long = "1".repeat(512);
        assert_eq!(db::parse_character_id(&long), Err("out-of-range"));
        let zeros = format!("0{}", "0".repeat(512));
        assert_eq!(db::parse_character_id(&zeros), Err("not-canonical"));
    }

    /// Der Ablehnungsgrund enthält niemals die rohe, untrusted Eingabe.
    #[test]
    fn character_id_rejection_reason_does_not_echo_input() {
        for raw in [" 1\n", "abc", "+1", "2147483648", "0", ""] {
            let reason = db::parse_character_id(raw).unwrap_err();
            assert!(
                !reason.contains(raw.trim()) || raw.is_empty(),
                "Grund {reason:?} darf die Eingabe {raw:?} nicht wiedergeben"
            );
            assert!(
                reason.len() <= 16,
                "Grund muss ein statisches Kurzwort sein"
            );
        }
    }

    /// NotFound und DB-Fehler werden intern unterschieden, extern aber
    /// identisch abgelehnt: kein Ownership-Leak, kein Fallback-Create.
    #[test]
    fn character_lookup_maps_not_found_and_db_error_to_same_external_rejection() {
        // Treffer wird durchgereicht.
        let found = resolve_character_lookup(Ok(Some(character_stub("1")))).unwrap();
        assert_eq!(found.id, "1");
        // Kein Treffer (fehlend ODER fremder Account: die Abfrage filtert nach
        // id UND account_id) -> generische Ablehnung.
        let not_found = resolve_character_lookup(Ok(None)).unwrap_err();
        // DB-Fehler -> dieselbe generische Ablehnung.
        let db_error =
            resolve_character_lookup(Err("Charakter laden: pool timeout".into())).unwrap_err();
        assert_eq!(not_found, db_error);
        assert_eq!(not_found, CHARACTER_UNAVAILABLE);
        // Kein Zeichen des Charakters und kein Create-Hinweis im Fehler.
        assert!(!not_found.contains("create"), "kein Create-Fallback");
        assert!(
            !not_found.contains("char_id"),
            "keine ID-Information im Fehler"
        );
    }

    /// Ungültige, nichtkanonische und überlaufende `char_id` werden abgelehnt,
    /// BEVOR Gate, World und Datenbank berührt werden: mit einem RAM-Player
    /// unter "1" (fremder Account) ist der Ownership-Fehler nur erreichbar,
    /// wenn die ID die Vorprüfung passiert.
    #[tokio::test]
    async fn hello_rejects_non_canonical_char_id_before_gate_world_and_db() {
        for raw in [
            "",
            "0",
            "-1",
            "+1",
            "01",
            "007",
            " 1",
            "1 ",
            "1.0",
            "abc",
            "1a",
            "2147483648",
            "99999999999",
            "1\n",
            "  1",
        ] {
            let ctx = test_ctx().await;
            insert_foreign_player(&ctx).await;
            let (tx, mut _rx) = mpsc::unbounded_channel();
            let err = handle_hello(&ctx, &tx, 42, 1, &hello_frame(raw))
                .await
                .unwrap_err();
            assert_eq!(
                err, CHARACTER_UNAVAILABLE,
                "char_id {raw:?} muss generisch abgelehnt werden"
            );
            // Kein Takeover/Ownership-Fehler -> World-Logik wurde nicht erreicht.
            assert_ne!(err, "character is owned by another account");
            // Kein Player-Zustand und keine Verbindungszuordnung entstanden.
            let world = ctx.shared.lock().await;
            assert_eq!(world.players.len(), 1, "nur der vorbestehende Player");
            assert!(world.by_conn.is_empty(), "keine by_conn-Zuordnung");
            assert_eq!(
                world.players.get("1").unwrap().account_id,
                7,
                "Ownership des vorbestehenden Players unverändert"
            );
        }
    }

    /// Eine gültige kanonische `char_id` passiert die Vorprüfung und erreicht
    /// nachweisbar die Ownership-Prüfung gegen den RAM-World-Zustand. Der
    /// Alias "01" erreicht sie nicht — derselbe numerische Wert erzeugt also
    /// genau einen Gate-/Lookup-Schlüssel.
    #[tokio::test]
    async fn hello_with_canonical_char_id_reaches_ownership_check() {
        let ctx = test_ctx().await;
        ctx.persist.set_status(crate::spool::PersistStatus::Ready);
        insert_foreign_player(&ctx).await;
        let (tx, _rx) = mpsc::unbounded_channel();
        // Kanonisch: erreicht die World-/Takeover-Logik.
        assert_eq!(
            handle_hello(&ctx, &tx, 42, 1, &hello_frame("1"))
                .await
                .unwrap_err(),
            "character is owned by another account"
        );
        // Alias: wird vorher fail-closed abgelehnt.
        assert_eq!(
            handle_hello(&ctx, &tx, 42, 1, &hello_frame("01"))
                .await
                .unwrap_err(),
            CHARACTER_UNAVAILABLE
        );
        // Der vorbestehende Player bleibt unangetastet (kein RAM-Überschreiben,
        // keine Entmachtung eines fremden Players).
        let world = ctx.shared.lock().await;
        assert_eq!(world.players.len(), 1);
        assert_eq!(world.players.get("1").unwrap().account_id, 7);
        assert_eq!(world.by_conn.len(), 0);
    }

    // ===== P-30: charakterbezogene Quarantäne-Sperre im Eintrittspfad =====

    /// Die HELLO-Entscheidung wird ausschließlich aus der serverseitigen
    /// Bestandsbewertung abgeleitet und in stabile Gründe übersetzt. Ein
    /// nicht kanonischer Einzelfall sperrt niemanden, ein Scanfehler sperrt
    /// ausschließlich den angefragten Charakter.
    #[test]
    fn p30_availability_maps_to_stable_server_side_reasons() {
        use crate::spool::CharacterAvailability as A;
        let dir = p30_temp_dir("p30h1");
        let s = std::sync::Arc::new(crate::spool::PersistRuntime::new(&dir, "ws").unwrap());
        // Leerer Bestand.
        assert_eq!(s.evaluate_character_availability("42", 1), A::Available);
        // Kanonischer, ungelöster Fall.
        std::fs::write(
            dir.join("quarantine")
                .join("open")
                .join("1700000000000-42-r17.json--malformed.json"),
            "{x}",
        )
        .unwrap();
        assert_eq!(
            s.evaluate_character_availability("42", 16),
            A::SaveRecoveryPending
        );
        // Anderer Charakter bleibt spielbar.
        assert_eq!(s.evaluate_character_availability("7", 16), A::Available);
        // DB-bestätigt abgelöst.
        assert_eq!(s.evaluate_character_availability("42", 17), A::Available);
        // Scanfehler ⇒ CheckFailed, keine Zuordnung.
        std::fs::remove_dir_all(dir.join("quarantine").join("open")).unwrap();
        assert_eq!(s.evaluate_character_availability("42", 1), A::CheckFailed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Die Ablehnungsgründe sind exakt und tragen keine Leerzeichen, keine ID,
    /// keine Revision, keinen Pfad und keinen Rohfehler.
    #[test]
    fn p30_rejection_reasons_are_exact_and_data_free() {
        assert_eq!(crate::spool::SAVE_RECOVERY_PENDING, "save_recovery_pending");
        assert_eq!(
            crate::spool::SAVE_RECOVERY_CHECK_FAILED,
            "save_recovery_check_failed"
        );
        for grund in [
            crate::spool::SAVE_RECOVERY_PENDING,
            crate::spool::SAVE_RECOVERY_CHECK_FAILED,
        ] {
            assert!(!grund.contains(' '), "keine Leerzeichen: {grund}");
            assert!(!grund.contains('/'), "kein Pfad: {grund}");
            assert!(!grund.contains(".json"), "kein Dateiname: {grund}");
            assert!(
                !grund.chars().any(|c| c.is_ascii_digit()),
                "keine ID: {grund}"
            );
        }
    }

    /// Ein einzelner nicht kanonischer Einzelfall erzeugt **keine**
    /// Charaktersperre und **keine** Konto-/Realm-Sperre.
    #[test]
    fn p30_single_non_canonical_file_blocks_nobody() {
        use crate::spool::CharacterAvailability as A;
        let dir = p30_temp_dir("p30h2");
        let s = std::sync::Arc::new(crate::spool::PersistRuntime::new(&dir, "ws").unwrap());
        let open = dir.join("quarantine").join("open");
        std::fs::write(open.join("handgelegt.json"), "{y}").unwrap();
        for pid in ["7", "8", "9"] {
            assert_eq!(
                s.evaluate_character_availability(pid, 1),
                A::Available,
                "{pid} bleibt spielbar"
            );
        }
        assert_eq!(s.unattributed_quarantine_count(), Some(1));
        // Der Einzelfall bleibt zur Analyse erhalten.
        assert!(open.join("handgelegt.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ein Scanfehler sperrt weder Konto noch Realm: nur der angefragte
    /// Charakter wird fail-closed abgelehnt, der Realm-Zustand bleibt Ready.
    #[test]
    fn p30_scan_error_is_character_scoped_and_never_global() {
        use crate::spool::CharacterAvailability as A;
        let dir = p30_temp_dir("p30h3");
        let s = std::sync::Arc::new(crate::spool::PersistRuntime::new(&dir, "ws").unwrap());
        s.set_status(crate::spool::PersistStatus::Ready);
        std::fs::remove_dir_all(dir.join("quarantine").join("open")).unwrap();
        assert_eq!(s.evaluate_character_availability("8", 1), A::CheckFailed);
        // Kein globaler Sperrzustand: Runtime bleibt Ready (Login möglich).
        assert_eq!(s.status(), crate::spool::PersistStatus::Ready);
        assert_eq!(s.unattributed_quarantine_count(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// HELLO hält das per-character Gate über die Bestandsprüfung hinweg:
    /// während das Gate gehalten wird, sieht `pending_revision` einen
    /// wartenden Batch und der Charakter wäre fail-closed. Kein Sleep: der
    /// Nachweis läuft über eine kontrollierte Reihenfolge.
    #[tokio::test]
    async fn p30_hello_holds_gate_while_pending_spool_batch_is_visible() {
        let dir = p30_temp_dir("p30h4");
        let s = std::sync::Arc::new(crate::spool::PersistRuntime::new(&dir, "ws").unwrap());
        let snap = p30_snapshot("42", 18);
        s.spool().write_batch(&snap).unwrap();
        let guard = s.player_gate("42").await.lock_owned().await;
        // Unter dem Gate: der wartende Batch ist sichtbar ⇒ fail-closed.
        assert_eq!(s.pending_revision("42"), Ok(Some(18)));
        assert!(crate::world::db_row_is_stale(17, s.pending_revision("42")));
        // Ein zweiter Versuch am selben Gate wartet (nicht reentrant).
        let s2 = s.clone();
        let waiter = tokio::spawn(async move {
            let _held = s2.player_gate("42").await.lock_owned().await;
            "durch"
        });
        // Deterministisch: der Wartende kann erst nach dem Freigeben laufen.
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "Gate ist nicht reentrant");
        drop(guard);
        assert_eq!(waiter.await.unwrap(), "durch");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Ein anderer Charakter desselben Kontos ist **nicht** vom Gate oder vom
    /// Quarantänefall des gesperrten Charakters betroffen.
    #[tokio::test]
    async fn p30_other_character_of_same_account_is_playable() {
        let dir = p30_temp_dir("p30h5");
        let s = std::sync::Arc::new(crate::spool::PersistRuntime::new(&dir, "ws").unwrap());
        std::fs::write(
            dir.join("quarantine")
                .join("open")
                .join("1700000000000-8-r30.json--malformed.json"),
            "{x}",
        )
        .unwrap();
        use crate::spool::CharacterAvailability as A;
        let a = s.player_gate("8").await;
        let b = s.player_gate("9").await;
        assert!(
            !a.same_gate(&b),
            "verschiedene Charaktere, verschiedene Gates"
        );
        let _held = a.lock_owned().await;
        assert_eq!(
            s.evaluate_character_availability("8", 1),
            A::SaveRecoveryPending
        );
        assert_eq!(s.evaluate_character_availability("9", 1), A::Available);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Erreicht die kanonische ID Gate, World- und DB-Schritt, und ist der
    /// Charakterzugriff nicht verfügbar, endet der Einstieg fail-closed: kein
    /// Player im World-State, keine Verbindungszuordnung, kein Progressionseintrag.
    ///
    /// Der Test deckt den **Err-Zweig** von `resolve_character_lookup` ab (der
    /// Test-Pool erreicht kein MariaDB: `pool timed out while waiting for an
    /// open connection`). Der **Ok(None)-Zweig** — fehlender oder fremder
    /// Datensatz — ist in `character_lookup_maps_not_found_and_db_error_to_
    /// same_external_rejection` auf der Entscheidungslogik abgedeckt. Die
    /// MariaDB-Integration (Treffer mit passendem `account_id`, NotFound ohne
    /// INSERT) bleibt eine ausdrücklich benannte Testlücke.
    // ---- P-32: atomare Offline-Abrechnung vor dem Owner-Commit ----

    /// N3 — die outcome-abhängige RAM-Anwendung ist **rein** und damit ohne
    /// MariaDB vollständig prüfbar. `true` als zweiter Wert bedeutet: die DB
    /// hält nach der Abrechnung einen anderen Wert als der RAM-Player und die
    /// Progression wird dirty markiert, damit der nächste Snapshot den
    /// RAM-Stand in die DB bringt (Reconciliation, **kein** `logout_at`-Retry).
    #[test]
    fn login_settlement_is_outcome_dependent() {
        use crate::world::CommitOutcome as O;
        let takeover = O::Takeover { old_conn_id: 7 };

        // (1) Registered: exakt `credited`, kein Delta, keine Reconciliation —
        // auch wenn der Kandidatenwert abweicht (darf nicht zurückgeschrieben
        // werden).
        assert_eq!(
            apply_login_settlement(O::Registered, 90, 0, 90),
            (90, false)
        );
        assert_eq!(
            apply_login_settlement(O::Registered, 50, -100, 100),
            (100, false)
        );
        assert_eq!(
            apply_login_settlement(O::Registered, 7, 40, 47),
            (47, false)
        );

        // (2)/(3) Adopted/Takeover, positives Delta: additiv, dirty nur bei
        // verbleibender Abweichung zum DB-Wert.
        assert_eq!(apply_login_settlement(O::Adopted, 50, 40, 90), (90, false));
        assert_eq!(apply_login_settlement(takeover, 50, 40, 90), (90, false));
        assert_eq!(apply_login_settlement(O::Adopted, 60, 40, 90), (100, true));
        assert_eq!(apply_login_settlement(takeover, 60, 40, 90), (100, true));

        // (4)/(5) Adopted/Takeover, negatives Delta (Kappung aus dem
        // DB-Kandidaten): RAM bleibt autoritativ, Reconciliation markiert.
        assert_eq!(
            apply_login_settlement(O::Adopted, 50, -100, 100),
            (50, true)
        );
        assert_eq!(apply_login_settlement(takeover, 50, -100, 100), (50, true));

        // (6) RAM bereits gleich dem DB-Wert: keine unnötige Mutation.
        assert_eq!(apply_login_settlement(O::Adopted, 90, 0, 90), (90, false));
        assert_eq!(apply_login_settlement(takeover, 90, 0, 90), (90, false));

        // (7) Refreshed: keine zweite Gutschrift, keine Kandidatenkappung;
        // eine bestehende Divergenz wird nicht dauerhaft stehen gelassen.
        assert_eq!(apply_login_settlement(O::Refreshed, 30, 40, 90), (30, true));
        assert_eq!(apply_login_settlement(O::Refreshed, 90, 0, 90), (90, false));
    }

    /// N3 (6) am echten Player: `reconcile == false` bedeutet keine
    /// `mark_dirty`, also keine Generationserhöhung und kein Dirty-Bit.
    #[tokio::test]
    async fn login_settlement_marks_dirty_only_on_divergence() {
        let (ptx, _prx) = mpsc::unbounded_channel();
        let mut player = crate::world::Player {
            id: "1".into(),
            name: "hero".into(),
            x: 0.0,
            y: 0.0,
            face: 0.0,
            ping_ms: 0,
            zone_id: 0,
            hp: 100,
            max_hp: 100,
            lang: "de".into(),
            account_id: 7,
            session_id: "sess-1".into(),
            entities: Default::default(),
            last_activity: std::time::Instant::now(),
            tx: ptx,
            char_class: "Adventurer".into(),
            appearance: Default::default(),
            class: crate::class::ClassStatus::Adventurer,
            faction_transition: false,
            level: 1,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 90,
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
            attributes: Default::default(),
            max_hp_base: 100,
            max_mana_base: 50,
            sitting: false,
            hp_regen_bonus: 0.0,
            mana_regen_bonus: 0.0,
            hp_regen_carry: 0.0,
            mana_regen_carry: 0.0,
            inventory: Default::default(),
            quests: Default::default(),
            dirty: Default::default(),
            persist_generation: 0,
            persist_revision: 0,
        };

        // RAM (90) == DB (90): keine Reconciliation, keine Dirty-Markierung.
        let (pool, reconcile) = apply_login_settlement(
            crate::world::CommitOutcome::Adopted,
            player.rested_pool,
            0,
            90,
        );
        assert_eq!((pool, reconcile), (90, false));
        if reconcile {
            player.mark_dirty(crate::persist::PersistComponent::Progression);
        }
        assert_eq!(player.persist_generation, 0, "keine Generationserhöhung");
        assert!(!player
            .dirty
            .is_dirty(crate::persist::PersistComponent::Progression));

        // RAM (50) != DB (100) nach negativer Kandidatenkorrektur: Reconciliation.
        player.rested_pool = 50;
        let (pool, reconcile) = apply_login_settlement(
            crate::world::CommitOutcome::Adopted,
            player.rested_pool,
            -100,
            100,
        );
        assert_eq!((pool, reconcile), (50, true));
        player.rested_pool = pool;
        player.mark_dirty(crate::persist::PersistComponent::Progression);
        assert_eq!(player.rested_pool, 50, "RAM bleibt autoritativ");
        assert_eq!(player.persist_generation, 1);
        assert!(player
            .dirty
            .is_dirty(crate::persist::PersistComponent::Progression));
    }

    /// N2a/N2b — das bedingte Parental-Cleanup läuft **nur** ohne Owner.
    #[tokio::test]
    async fn parental_cleanup_runs_only_without_owner() {
        let ctx = test_ctx().await;
        // N2a: kein Owner im World-State -> Cleanup wird ausgeführt.
        assert!(detach_if_unowned(&ctx.parental, &ctx.shared, "1").await);
        // N2b: Owner vorhanden -> KEIN Cleanup (Takeover-Fall: der Elternzustand
        // gehört der weiterhin verbundenen Sitzung).
        insert_owned_player(&ctx, 77, "1").await;
        assert!(!detach_if_unowned(&ctx.parental, &ctx.shared, "1").await);
    }

    /// N2c — mit aktivem `parental::attach`: der Zustand existiert danach nur
    /// ohne Owner nicht mehr. Beobachtung über den bestehenden `pub`-Accessor
    /// `parental::chat_allowed` (Elternkontrolle aktiv + Chat gesperrt ⇒
    /// `false`, solange ein Zustand existiert).
    #[tokio::test]
    async fn parental_state_removed_only_without_owner_after_attach() {
        let auth = start_stub_with_parental(HANDOFF_OK, SESSION_OK, PARENTAL_ON).await;
        let dir = std::env::temp_dir().join(format!(
            "andora-realm-parental-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut env = std::collections::HashMap::<String, String>::new();
        let cfg = std::sync::Arc::new(crate::config::Config {
            realm_id: 1,
            ws_port: 3001,
            health_port: 3002,
            ws_bind_host: String::new(),
            health_bind_host: String::new(),
            tick_ms: 100,
            aofb_radius: 20.0,
            render_cap: 64,
            ollama_url: String::new(),
            auth_api: crate::config::AuthApiConfig {
                url: String::new(),
                service_id: String::new(),
                secret: String::new(),
            },
            coordinator: crate::config::CoordinatorConfig {
                url: String::new(),
                service_id: String::new(),
                secret: String::new(),
            },
            mail_inbound: crate::config::MailInboundConfig {
                service_id: String::new(),
                secret: String::new(),
            },
            realm_db: crate::config::DbConfig {
                host: "127.0.0.1".into(),
                port: 3306,
                user: "u".into(),
                password: "p".into(),
                database: "realm_state_test".into(),
            },
            migrations_dir: String::new(),
            content_root: String::new(),
            i18n_root: String::new(),
            allow_destructive: false,
            combat: crate::config::combat_config(&env),
            npc: crate::config::npc_config(&env),
            group: crate::config::group_config(&env),
            inventory: crate::config::inventory_config(&env),
            loot: crate::config::loot_config(&env),
            progression: crate::config::progression_config(&env),
            persist: crate::config::persist_config(&env),
            weather: crate::config::WeatherCfg::default(),
            death: crate::config::DeathCfg::default(),
            world: crate::config::WorldCfg::default(),
            races: crate::config::RacesCfg::default(),
            security: crate::config::security_config(&env)
                .expect("Testkonfiguration ohne SEC_*-Fehler"),
        });
        let db = sqlx::mysql::MySqlPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(300))
            .connect_lazy("mysql://u:p@127.0.0.1:3306/realm_state_test")
            .unwrap();
        let ctx = test_ctx_with_auth(cfg, db, dir, auth).await;
        let _ = &mut env;

        let (tx, _rx) = mpsc::unbounded_channel();
        // Echter Attach: legt den Elternzustand an (Auth aktiv, Konto 7).
        crate::parental::attach(&ctx.parental, &tx, "1", 7, "sess-1")
            .await
            .expect("attach mit Stub-Antwort muss erfolgreich sein");
        assert!(
            !crate::parental::chat_allowed(&ctx.parental, "1").await,
            "Zustand nach attach vorhanden"
        );

        // Ohne Owner: Cleanup entfernt den Zustand.
        assert!(detach_if_unowned(&ctx.parental, &ctx.shared, "1").await);
        assert!(
            crate::parental::chat_allowed(&ctx.parental, "1").await,
            "Zustand nach Cleanup entfernt"
        );

        // Zweiter Attach, diesmal mit vorhandenem Owner: Zustand bleibt.
        crate::parental::attach(&ctx.parental, &tx, "1", 7, "sess-1")
            .await
            .expect("attach");
        insert_owned_player(&ctx, 77, "1").await;
        assert!(!detach_if_unowned(&ctx.parental, &ctx.shared, "1").await);
        assert!(
            !crate::parental::chat_allowed(&ctx.parental, "1").await,
            "Zustand bleibt bei vorhandenem Owner erhalten"
        );
    }

    /// N1-Struktur: der Settlement-Aufruf und die Fehler-Rückkehr liegen VOR
    /// dem Commit-Block. Ohne Datenbank ist der Settlement-Fehlerpfad selbst
    /// nicht auslösbar (`load_character` ist der erste DB-Zugriff und scheitert
    /// am nicht erreichbaren Pool) — das ist eine MariaDB-Testlücke und wird
    /// hier nur als Reihenfolge-Invariante belegt.
    #[test]
    fn settlement_precedes_commit_in_source_order() {
        let src = include_str!("handlers.rs");
        let settle = src
            .find("HELLO settlement {char_id}")
            .expect("Settlement-Fehlerbehandlung vorhanden");
        let commit = src
            .find("crate::world::commit_login(")
            .expect("Commit-Aufruf vorhanden");
        assert!(
            settle < commit,
            "Settlement muss vor dem Commit liegen (Zeilenlage)"
        );
    }

    #[tokio::test]
    async fn hello_fails_closed_when_character_lookup_is_unavailable() {
        let ctx = test_ctx().await;
        ctx.persist.set_status(crate::spool::PersistStatus::Ready);
        let (tx, _rx) = mpsc::unbounded_channel();
        // Auth deaktiviert -> Konto 0; kein RAM-Player für "1" -> kein
        // Ownership-Konflikt; der DB-Lookup schlägt fehl (kein MariaDB im Test).
        assert_eq!(
            handle_hello(&ctx, &tx, 42, 1, &hello_frame("1"))
                .await
                .unwrap_err(),
            CHARACTER_UNAVAILABLE
        );
        let world = ctx.shared.lock().await;
        assert!(world.players.is_empty(), "kein Player im World-State");
        assert!(world.by_conn.is_empty(), "kein Realm-Commit");
    }

    /// WELCOME-Initialzustand: `welcome_you` liefert Kennung, Name, Position
    /// plus Startwerte (Mana, max. Mana, Level) aus dem RAM-Player — dieselben
    /// Feldnamen wie im Player, keine DB.
    #[test]
    fn welcome_you_carries_initial_vitals() {
        let (ptx, _prx) = mpsc::unbounded_channel();
        let p = crate::world::Player {
            id: "1".into(),
            name: "hero".into(),
            x: 2.0,
            y: 3.0,
            face: 0.0,
            ping_ms: 0,
            zone_id: 0,
            hp: 90,
            max_hp: 100,
            lang: "de".into(),
            account_id: 7,
            session_id: "sess-1".into(),
            entities: Default::default(),
            last_activity: std::time::Instant::now(),
            tx: ptx,
            char_class: "Adventurer".into(),
            appearance: Default::default(),
            class: crate::class::ClassStatus::Adventurer,
            faction_transition: false,
            level: 4,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 0,
            idia: 0,
            armor: 0,
            weapon_skill: 1,
            combat: None,
            last_strike: None,
            mana: 30,
            max_mana: 60,
            effects: Vec::new(),
            cooldowns: Default::default(),
            active_cast: None,
            learned_abilities: Default::default(),
            attributes: Default::default(),
            max_hp_base: 100,
            max_mana_base: 60,
            sitting: false,
            hp_regen_bonus: 0.0,
            mana_regen_bonus: 0.0,
            hp_regen_carry: 0.0,
            mana_regen_carry: 0.0,
            inventory: Default::default(),
            quests: Default::default(),
            dirty: Default::default(),
            persist_generation: 0,
            persist_revision: 0,
        };
        let v = welcome_you(&p);
        assert_eq!(v["id"], "1");
        assert_eq!(v["name"], "hero");
        assert_eq!(v["x"], 2.0);
        assert_eq!(v["y"], 3.0);
        assert_eq!(v["mana"], 30, "Start-Mana aus dem RAM-Stand");
        assert_eq!(v["max_mana"], 60);
        assert_eq!(v["level"], 4, "Stufe aus dem RAM-Stand");
    }

    /// D1 (alleiniger Offline-Nachweis der WELCOME-Erzeugung): Der
    /// WELCOME-`mailboxes`-Anteil enthält genau die Seed-Positionen der
    /// ausgelieferten Migration 028 — ohne Datenbank über denselben Pfad wie
    /// der Start (Seed-Zeilen → `mailbox_locations_from_rows` → World-Feld →
    /// `welcome_mailboxes`).
    #[test]
    fn welcome_mailboxes_carries_exactly_the_seed_positions() {
        let mut world = crate::world::World::new();
        let rows = crate::db::mailbox_seed_tests::shipped_seed_rows();
        assert_eq!(rows.len(), 4, "Seed = 4 Zeilen wie DECO_MAILBOXES");
        world.mailbox_locations = crate::db::mailbox_locations_from_rows(rows);
        let v = welcome_mailboxes(&world);
        let arr = v.as_array().expect("mailboxes ist eine Liste");
        assert_eq!(arr.len(), 4);
        for (id, x, y) in crate::db::mailbox_seed_tests::DECO_SEED {
            let hit = arr
                .iter()
                .find(|e| e["id"] == id)
                .unwrap_or_else(|| panic!("Seed-Position {id:?} im WELCOME-Anteil"));
            assert_eq!(hit["x"], x, "{id:?} pos_x wortgleich");
            assert_eq!(hit["y"], y, "{id:?} pos_y wortgleich");
            assert_eq!(hit.as_object().map(|o| o.len()), Some(3), "nur id/x/y");
        }
    }

    /// Leere Tabelle: `mailboxes` ist die leere Liste — das Feld wird nicht
    /// weggelassen, sonst könnte der Client die Quellenregel nicht von
    /// „Server ohne Bestand“ unterscheiden.
    #[test]
    fn welcome_mailboxes_empty_table_sends_empty_list() {
        let world = crate::world::World::new();
        assert!(world.mailbox_locations.is_empty());
        let v = welcome_mailboxes(&world);
        assert_eq!(v, serde_json::json!([]), "leere Liste, kein Feldweglassen");
        // Und im Rahmenpayload: Feld vorhanden, `you` unberührt.
        let payload = serde_json::json!({"you": {"id": "1"}, "mailboxes": v});
        assert!(payload.get("mailboxes").is_some());
        assert_eq!(payload["mailboxes"].as_array().unwrap().len(), 0);
    }

    /// Struktur-Invariante (Produktionsquelle, Muster `include_str!`): Der
    /// WELCOME-Frame in `handle_hello` setzt exakt `you` + `mailboxes`
    /// zusammen — kein dritter Frame, keine neue Protokoll-ID, keine weitere
    /// WELCOME-Komposition.
    #[test]
    fn welcome_frame_payload_composes_you_and_mailboxes() {
        let src = include_str!("handlers.rs");
        assert!(
            src.contains(
                "s2c::WELCOME,\n            serde_json::json!({\"you\": you, \"mailboxes\": mailboxes})"
            ),
            "WELCOME-Payload = {{you, mailboxes}} im bestehenden s2c::WELCOME-Frame"
        );
        // Genau eine solche Komposition in der Produktionsquelle (der
        // Test-Find-String ist escaped und zählt nicht mit).
        assert_eq!(
            src.matches("\"mailboxes\": mailboxes").count(),
            1,
            "genau eine WELCOME-Komposition mit mailboxes"
        );
    }

    /// Struktur-Invariante der L12-Einstiegskette (Produktionsquelle, Muster
    /// `include_str!`): nach dem WEATHER-Push folgt genau ein WORLD-Push aus
    /// `worldgen::frame` mit der Spielerposition — kein dritter Karten-Frame,
    /// keine Assetliste im Handler. Die concat-Zerlegung verhindert, dass der
    /// Suchstring sich selbst in diesem Test findet.
    #[test]
    fn world_push_follows_weather_in_hello() {
        let src = include_str!("handlers.rs");
        let wx = "world.weather.frame()";
        let wd = concat!("worldgen::frame(&ctx.", "cfg.world, sx, sy)");
        let iw = src.find(wx).expect("WEATHER-Push im Einstiegspfad");
        let id_ = src.find(wd).expect("WORLD-Push im Einstiegspfad");
        assert_eq!(src.matches(wd).count(), 1, "genau ein WORLD-Push");
        assert!(iw < id_, "WORLD folgt direkt nach WEATHER (Reihenfolge)");
        // Nach WEATHER darf nur der WORLD-Block folgen, nicht ein weiterer
        // Frame eigener Art vor dem INVENTORY-Folgepfad.
        assert!(src[iw..id_].contains("S2C 29 WORLD"), "Kommentarblock als Anker");
    }

    #[tokio::test]
    async fn entry_requires_handoff_and_matching_session() {
        let auth = start_stub(HANDOFF_OK, SESSION_OK).await;
        assert_eq!(verify_entry(&auth, 42, "h", "s").await, Ok(7));
    }

    #[tokio::test]
    async fn entry_fails_without_handoff_or_session() {
        let auth = start_stub(HANDOFF_OK, SESSION_OK).await;
        assert_eq!(
            verify_entry(&auth, 42, "", "s").await,
            Err("handoff required".into())
        );
        assert_eq!(
            verify_entry(&auth, 42, "h", "").await,
            Err("session required".into())
        );
    }

    #[tokio::test]
    async fn entry_fails_on_dead_tokens_or_mismatched_account() {
        let a = start_stub(HANDOFF_DEAD, SESSION_OK).await;
        assert_eq!(
            verify_entry(&a, 42, "h", "s").await,
            Err("handoff_invalid".into())
        );
        let a = start_stub(HANDOFF_RELM, SESSION_OK).await;
        assert_eq!(
            verify_entry(&a, 42, "h", "s").await,
            Err("handoff_invalid".into())
        );
        let a = start_stub(HANDOFF_OK, SESSION_DEAD).await;
        assert_eq!(
            verify_entry(&a, 42, "h", "s").await,
            Err("session_invalid".into())
        );
        let a = start_stub(HANDOFF_OK, SESSION_OTHER).await;
        // Session gültig, gehört aber zu einem anderen Account.
        assert_eq!(
            verify_entry(&a, 42, "h", "s").await,
            Err("session_invalid".into())
        );
    }

    #[tokio::test]
    async fn entry_fails_closed_on_authapi_transport_errors() {
        // Kein Listener: Connect-Refusal auf 127.0.0.1 (reservierter Port
        // 1 ist garantiert unverbindbar).
        let auth = api("http://127.0.0.1:1");
        assert_eq!(
            verify_entry(&auth, 42, "h", "s").await,
            Err("handoff_unavailable".into())
        );
        // Auth-API erreichbar, aber Session-Call mit HTTP-Fehler
        // (z. B. 503): Einstieg bleibt verwehrt.
        let auth = start_stub_status(HANDOFF_OK, 200, SESSION_DEAD, 503).await;
        assert_eq!(
            verify_entry(&auth, 42, "h", "s").await,
            Err("session_unavailable".into())
        );
    }

    #[test]
    fn entry_noop_without_authapi() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let auth = api("");
            assert_eq!(verify_entry(&auth, 42, "h", "s").await, Ok(0));
        });
    }

    #[tokio::test]
    async fn attack_start_stop_and_validation() {
        let shared = crate::world::new_shared();
        let cfg = CombatCfg {
            weapon_skill_id: "schwerter".into(),
            weapon_damage: 10,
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
        };
        // Welt mit zwei Spielern aufbauen (a bei 0,0; b bei 1,0 → in Reichweite).
        {
            let mut w = shared.lock().await;
            let (ta, _) = mpsc::unbounded_channel();
            let (tb, _) = mpsc::unbounded_channel();
            w.players.insert(
                "a".into(),
                crate::world::Player {
                    id: "a".into(),
                    name: "a".into(),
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
                    tx: ta,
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
                    effects: std::vec::Vec::new(),
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    learned_abilities: std::collections::HashSet::new(),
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
                },
            );
            w.players.insert(
                "b".into(),
                crate::world::Player {
                    id: "b".into(),
                    name: "b".into(),
                    x: 1.0,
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
                    tx: tb,
                    char_class: "Mage".into(),
                    appearance: Default::default(),
                    class: crate::class::ClassStatus::Mage,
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
                    effects: std::vec::Vec::new(),
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    learned_abilities: std::collections::HashSet::new(),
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
                },
            );
            w.by_conn.insert(7, "a".into());
        }

        // Ungültig: Ziel existiert nicht → kein Kampfzustand.
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"target_id": "ghost"}),
            &cfg,
            &npc_cfg(),
        )
        .await;
        assert!(shared.lock().await.players["a"].combat.is_none());

        // Ungültig: sich selbst anvisieren → kein Kampfzustand.
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"target_id": "a"}),
            &cfg,
            &npc_cfg(),
        )
        .await;
        assert!(shared.lock().await.players["a"].combat.is_none());

        // Gültig: b in Reichweite → bewaffnet.
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"target_id": "b"}),
            &cfg,
            &npc_cfg(),
        )
        .await;
        {
            let w = shared.lock().await;
            let c = w.players["a"].combat.as_ref().expect("bewaffnet");
            assert_eq!(c.target_id, "b");
        }

        // Stop → Kampf beendet.
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"stop": true}),
            &cfg,
            &npc_cfg(),
        )
        .await;
        assert!(shared.lock().await.players["a"].combat.is_none());
    }

    #[tokio::test]
    async fn attack_out_of_range_is_rejected() {
        let shared = crate::world::new_shared();
        let cfg = crate::config::combat_config(&Default::default()); // Reichweite 2 m
        {
            let mut w = shared.lock().await;
            let (ta, _) = mpsc::unbounded_channel();
            let (tb, _) = mpsc::unbounded_channel();
            w.players.insert(
                "a".into(),
                crate::world::Player {
                    id: "a".into(),
                    name: "a".into(),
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
                    tx: ta,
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
                    effects: std::vec::Vec::new(),
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    learned_abilities: std::collections::HashSet::new(),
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
                },
            );
            w.players.insert(
                "b".into(),
                crate::world::Player {
                    id: "b".into(),
                    name: "b".into(),
                    x: 50.0,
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
                    tx: tb,
                    char_class: "Mage".into(),
                    appearance: Default::default(),
                    class: crate::class::ClassStatus::Mage,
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
                    effects: std::vec::Vec::new(),
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    learned_abilities: std::collections::HashSet::new(),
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
                },
            );
            w.by_conn.insert(7, "a".into());
        }
        // b steht 50 m entfernt → kein gültiger Start.
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"target_id": "b"}),
            &cfg,
            &npc_cfg(),
        )
        .await;
        assert!(shared.lock().await.players["a"].combat.is_none());
    }

    #[tokio::test]
    async fn movement_marks_position_dirty_but_stop_does_not() {
        let shared = crate::world::new_shared();
        {
            let mut w = shared.lock().await;
            let (ta, _) = mpsc::unbounded_channel();
            w.players.insert(
                "a".into(),
                Player {
                    id: "a".into(),
                    name: "a".into(),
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
                    tx: ta,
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
                    effects: std::vec::Vec::new(),
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    learned_abilities: std::collections::HashSet::new(),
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
                },
            );
            w.by_conn.insert(7, "a".into());
        }
        // Gültige Bewegung → serverseitig neue Position + Position-dirty.
        handle_move(
            &shared,
            7,
            &serde_json::json!({"dir": [1.0, 0.0]}),
            1000,
            5.0,
        )
        .await;
        {
            let w = shared.lock().await;
            let p = &w.players["a"];
            assert!(p.x > 0.0, "Bewegung ändert die Position");
            assert!(p.dirty.is_dirty(crate::persist::PersistComponent::Position));
            assert_eq!(p.persist_generation, 1);
        }
        // Stopp (Richtung 0) → keine RAM-Mutation, kein neuer Dirty-Write.
        {
            let mut w = shared.lock().await;
            w.players
                .get_mut("a")
                .unwrap()
                .dirty
                .clear(crate::persist::PersistComponent::Position);
        }
        handle_move(
            &shared,
            7,
            &serde_json::json!({"dir": [0.0, 0.0]}),
            1000,
            5.0,
        )
        .await;
        {
            let w = shared.lock().await;
            let p = &w.players["a"];
            assert!(!p.dirty.is_dirty(crate::persist::PersistComponent::Position));
            assert_eq!(p.persist_generation, 1);
        }
    }

    // AUTH-03: Nach der Entmachtung erreicht kein Frame der alten Verbindung
    // die Spiellogik mehr — der Player-Zustand bleibt unverändert.
    #[tokio::test]
    async fn frames_of_displaced_connection_do_not_change_player_state() {
        let shared = crate::world::new_shared();
        {
            let mut w = shared.lock().await;
            let (ta, _ra) = mpsc::unbounded_channel();
            let old = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 1.0,
                y: 2.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 100,
                max_hp: 100,
                lang: "de".into(),
                account_id: 7,
                session_id: "sess-1".into(),
                entities: Default::default(),
                last_activity: Instant::now(),
                tx: ta,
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
                effects: std::vec::Vec::new(),
                cooldowns: std::collections::BTreeMap::new(),
                active_cast: None,
                learned_abilities: std::collections::HashSet::new(),
                attributes: Default::default(),
                max_hp_base: 100,
                max_mana_base: 50,
                sitting: false,
                hp_regen_bonus: 0.0,
                mana_regen_bonus: 0.0,
                hp_regen_carry: 0.0,
                mana_regen_carry: 0.0,
                inventory: Default::default(),
                quests: Default::default(),
                dirty: Default::default(),
                persist_generation: 0,
                persist_revision: 3,
            };
            w.players.insert("hero".into(), old);
            w.by_conn.insert(7, "hero".into());
        }
        // Takeover durch conn 8 (wie commit_login es im HELLO tut).
        let (new_tx, _rx) = mpsc::unbounded_channel();
        {
            let mut w = shared.lock().await;
            let outcome = crate::world::commit_login(
                &mut w,
                8,
                crate::world::Player {
                    id: "hero".into(),
                    name: "hero".into(),
                    x: 900.0,
                    y: 900.0,
                    face: 0.0,
                    ping_ms: 0,
                    zone_id: 0,
                    hp: 1,
                    max_hp: 100,
                    lang: "de".into(),
                    account_id: 7,
                    session_id: "sess-2".into(),
                    entities: Default::default(),
                    last_activity: Instant::now(),
                    tx: new_tx,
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
                    effects: std::vec::Vec::new(),
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    learned_abilities: std::collections::HashSet::new(),
                    attributes: Default::default(),
                    max_hp_base: 100,
                    max_mana_base: 50,
                    sitting: false,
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
                crate::world::ConnectionFields {
                    tx: mpsc::unbounded_channel().0,
                    session_id: "sess-2".into(),
                    lang: "de".into(),
                },
            )
            .unwrap();
            assert_eq!(
                outcome,
                crate::world::CommitOutcome::Takeover { old_conn_id: 7 }
            );
        }
        // Alte Verbindung (7) ist entmachtet: MOVE/ATTACK verändern nichts …
        handle_move(
            &shared,
            7,
            &serde_json::json!({"dir": [1.0, 0.0], "x": 500.0, "y": 500.0}),
            100,
            5.0,
        )
        .await;
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"target_id": "hero"}),
            &crate::config::combat_config(&Default::default()),
            &npc_cfg(),
        )
        .await;
        let w = shared.lock().await;
        let p = &w.players["hero"];
        assert_eq!((p.x, p.y), (1.0, 2.0), "RAM-Zustand wurde verändert");
        assert_eq!(p.hp, 100);
        assert!(p.combat.is_none());
        assert!(!p.dirty.any());
        assert_eq!(p.persist_generation, 0);
        assert_eq!(p.persist_revision, 3);
        // … und die neue Verbindung ist die einzige berechtigte.
        assert!(!w.by_conn.contains_key(&7));
        assert!(crate::world::is_owner(&w, 8, "hero"));
        assert_eq!(w.by_conn.len(), 1);
    }

    // ---- NPC-Handel: handle_npc_talk (Antwortformen am Handler) ----
    //
    // Diese Tests rufen den echten Handler mit gehaltenem Antwortkanal auf
    // und prüfen Drahtformat plus Zustand. Das Routing (Typ 6 → Handler)
    // belegen die Dispatch-Tests in net.rs; die Fachlogik ist in trade.rs
    // direkt getestet.

    /// Händlerwelt: Spieler "held" (0,0, 500 Idia, 5 Tränke), Händler npc_5
    /// (1,0) mit Trank-Sortiment, Eigentümer-Verbindung 7.
    pub(crate) async fn insert_trade_setup(ctx: &Ctx) {
        use std::collections::{BTreeMap, HashSet};
        let (ptx, _prx) = mpsc::unbounded_channel();
        let mut world = ctx.shared.lock().await;
        let mut p = crate::world::Player {
            id: "held".into(),
            name: "held".into(),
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
            entities: HashSet::new(),
            last_activity: std::time::Instant::now(),
            tx: ptx,
            char_class: "Adventurer".into(),
            appearance: Default::default(),
            class: crate::class::ClassStatus::Adventurer,
            faction_transition: false,
            level: 5,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 0,
            idia: 500,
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
        };
        let mut def = crate::item::ItemDefinition::new(
            "hp_potion",
            "Heiltrank",
            crate::item::ItemCategory::Potion,
        );
        def.max_stack = 20;
        let r = p.inventory.try_add(&def, 5);
        assert_eq!(r.remainder, 0);
        world.players.insert("held".into(), p);
        world.by_conn.insert(7, "held".into());
        world.npcs.insert(
            "npc_5".into(),
            crate::npc::Npc {
                id: "npc_5".into(),
                spawn_id: 5,
                content_id: "npc_5".into(),
                name: "Borin".into(),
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
                home_x: 1.0,
                home_y: 0.0,
                home_radius: 1.0,
                leash_radius: 1.0,
                status: crate::npc::NpcStatus::Alive,
                hp: 100,
                x: 1.0,
                y: 0.0,
                target_id: None,
                last_attack: std::time::Instant::now(),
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
            },
        );
        world.item_definitions.insert("hp_potion".into(), def);
        let mut catalog = crate::trade::MerchantCatalog::default();
        catalog.merchants.insert(5);
        catalog.offers.insert(
            (5, "hp_potion".into()),
            crate::trade::MerchantOffer {
                buy_price: Some(10),
                sell_price: Some(4),
            },
        );
        world.merchant_catalog = catalog;
    }

    /// NPC_TEXT-Antworten aus dem gehaltenen Kanal (nur Typ 8).
    fn npc_text_frames(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            let f: crate::protocol::Frame = serde_json::from_str(&m).expect("Frame lesbar");
            if f.msg_type == crate::protocol::s2c::NPC_TEXT {
                out.push(f.data);
            }
        }
        out
    }

    #[tokio::test]
    async fn npc_talk_open_answers_offers_and_history() {
        let ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            41,
            &serde_json::json!({"npc_id": "npc_5", "action": "open"}),
        )
        .await;
        let frames = npc_text_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        let v = &frames[0];
        assert_eq!(v["ok"], true);
        assert_eq!(v["action"], "open");
        assert_eq!(v["offers"].as_array().unwrap().len(), 1);
        assert_eq!(v["offers"][0]["item_id"], "hp_potion");
        assert_eq!(v["offers"][0]["buy_price"], 10);
        assert_eq!(v["history"].as_array().unwrap().len(), 0);
        assert_eq!(v["idia"], 500);
    }

    #[tokio::test]
    async fn npc_talk_buy_sell_buyback_roundtrip_answers_state() {
        let ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        // Kauf 2 Tränke (seq 1).
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            1,
            &serde_json::json!({
                "npc_id": "npc_5", "action": "buy", "item_id": "hp_potion", "count": 2
            }),
        )
        .await;
        // Verkauf 3 Tränke (seq 2): Stack UUID aus dem RAM lesen.
        let uuid = ctx
            .shared
            .lock()
            .await
            .players["held"]
            .inventory
            .base_slots[0]
            .as_ref()
            .unwrap()
            .item_uuid
            .clone();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            2,
            &serde_json::json!({
                "npc_id": "npc_5", "action": "sell", "item_uuid": uuid, "count": 3
            }),
        )
        .await;
        // Buyback (seq 3): verkaufte UUID aus der Verkauf-Antwort lesen
        // (Teilentnahme trägt eine neue UUID, der Rest behält seine).
        let sold_uuid = {
            let mut got = String::new();
            while let Ok(m) = rx.try_recv() {
                let f: crate::protocol::Frame = serde_json::from_str(&m).unwrap();
                if f.msg_type == crate::protocol::s2c::NPC_TEXT {
                    if let Some(u) = f.data.get("item_uuid").and_then(|v| v.as_str()) {
                        got = u.to_string();
                    }
                }
            }
            got
        };
        assert!(!sold_uuid.is_empty(), "Verkauf antwortet die entnommene UUID");
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            3,
            &serde_json::json!({"npc_id": "npc_5", "action": "buyback", "history_id": sold_uuid}),
        )
        .await;
        let frames = npc_text_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["ok"], true);
        assert_eq!(frames[0]["item_uuid"], sold_uuid);
        // Endstand: 5 + 2 gekauft − 3 verkauft + 3 zurück = 7 Tränke;
        // Gold: 500 − 20 + 12 − 12 = 480.
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["held"].inventory.count_of("hp_potion"), 7);
        assert_eq!(w.players["held"].idia, 480);
        assert!(w.sell_history["held"].is_empty());
    }

    #[tokio::test]
    async fn npc_talk_unknown_action_rejected_without_state() {
        let ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            9,
            &serde_json::json!({"npc_id": "npc_5", "action": "feilschen"}),
        )
        .await;
        let frames = npc_text_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["ok"], false);
        assert_eq!(frames[0]["reason"], "unknown_action");
        assert!(frames[0].get("action").is_none());
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["held"].idia, 500);
        assert!(!w.players["held"].dirty.any());
    }

    #[tokio::test]
    async fn npc_talk_reject_carries_reason_and_seq() {
        let ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        // 200 Tränke à 10 = 2000 > 500 Gold.
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            77,
            &serde_json::json!({
                "npc_id": "npc_5", "action": "buy", "item_id": "hp_potion", "count": 200
            }),
        )
        .await;
        let frames = npc_text_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["ok"], false);
        assert_eq!(frames[0]["action"], "buy");
        assert_eq!(frames[0]["reason"], "insufficient_idia");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["held"].idia, 500);
        assert_eq!(w.players["held"].inventory.count_of("hp_potion"), 5);
    }

    #[tokio::test]
    async fn npc_talk_without_ownership_sends_nothing() {
        let ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        // Verbindung 8 besitzt niemanden (Eigentümer ist 7).
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            8,
            1,
            &serde_json::json!({
                "npc_id": "npc_5", "action": "buy", "item_id": "hp_potion", "count": 1
            }),
        )
        .await;
        assert!(npc_text_frames(&mut rx).is_empty(), "keine Antwort ohne Ownership");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["held"].idia, 500);
        assert_eq!(w.players["held"].inventory.count_of("hp_potion"), 5);
    }

    #[tokio::test]
    async fn npc_talk_rejects_active_quest_item() {
        let mut ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        // Quest mit Sammelziel quest_relic registrieren + ACTIVE setzen.
        // Fixture-Definition (Testkontext only — der Content-/Quest-Loader
        // bleibt offen, §27.9/§27.15; kein hartcodierte Testquest im Realm-
        // Start). Arc-shared: der Service wird built BEFORE the Ctx exists.
        let relic_svc = {
            let mut svc = crate::quest::QuestService::new();
            svc.register(crate::quest::QuestDefinition {
                id: "q_relic".into(),
                giver: None,
                turn_in: None,
                rewards: crate::quest::RewardBundle { exp: 0, idia: 0, items: Vec::new() },
                title_key: "t".into(),
                description_key: "d".into(),
                objectives: vec![crate::quest::QuestObjective {
                    id: "o1".into(),
                    kind: crate::quest::ObjectiveType::Collect,
                    target: "hp_potion".into(),
                    required: 3,
                }],
                min_level: 1,
                requires: vec![],
                weather: Vec::new(),
                repeatable: false,
            }).unwrap();
            svc
        };
        Arc::get_mut(&mut ctx)
            .expect("eindeutiger Testkontext")
            .quest = Arc::new(relic_svc);
        {
            let mut w = ctx.shared.lock().await;
            w.players.get_mut("held").unwrap().quests.insert(
                "q_relic".into(),
                crate::quest::CharacterQuestState {
                    quest_id: "q_relic".into(),
                    state: crate::quest::QuestState::Active,
                    progress: vec![],
                    started_at_ms: None,
                    completed_at_ms: None,
                },
            );
        }
        let uuid = ctx
            .shared
            .lock()
            .await
            .players["held"]
            .inventory
            .base_slots[0]
            .as_ref()
            .unwrap()
            .item_uuid
            .clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            1,
            &serde_json::json!({
                "npc_id": "npc_5", "action": "sell", "item_uuid": uuid, "count": 1
            }),
        )
        .await;
        let frames = npc_text_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["reason"], "quest_item_protected");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["held"].inventory.count_of("hp_potion"), 5);
    }

    #[tokio::test]
    async fn npc_talk_rejects_sale_with_unresolvable_quest() {
        // ACTIVE Quest ohne registrierte Definition (kein Content-Loader):
        // Questschutz nicht prüfbar → kontrollierte Ablehnung mit
        // verständlichem Grund, ohne Mutation.
        let ctx = test_ctx().await;
        insert_trade_setup(&ctx).await;
        {
            let mut w = ctx.shared.lock().await;
            w.players.get_mut("held").unwrap().quests.insert(
                "q_fremd".into(),
                crate::quest::CharacterQuestState {
                    quest_id: "q_fremd".into(),
                    state: crate::quest::QuestState::Active,
                    progress: vec![],
                    started_at_ms: None,
                    completed_at_ms: None,
                },
            );
        }
        let uuid = ctx
            .shared
            .lock()
            .await
            .players["held"]
            .inventory
            .base_slots[0]
            .as_ref()
            .unwrap()
            .item_uuid
            .clone();
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            1,
            &serde_json::json!({
                "npc_id": "npc_5", "action": "sell", "item_uuid": uuid, "count": 1
            }),
        )
        .await;
        let frames = npc_text_frames(&mut rx);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["ok"], false);
        assert_eq!(frames[0]["action"], "sell");
        assert_eq!(frames[0]["reason"], "quest_data_unavailable");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["held"].inventory.count_of("hp_potion"), 5);
        assert_eq!(w.players["held"].idia, 500);
        assert!(!w.players["held"].dirty.any());
        assert!(w.sell_history.get("held").map(|h| h.is_empty()).unwrap_or(true));
    }

    // ================= conversation (action "talk") =================
    // Freier NPC-Gesprach at the Handler-/Coordinator-Pfad. KI-/Transport-
    // answers are MODELLIERT (offline; no live KI service assumed).

    async fn conv_npc_setup(ctx: &Ctx) {
        ctx.shared.lock().await.npcs.insert("npc_9".into(), conv_npc("npc_9", 1.0));
        ctx.shared.lock().await.npcs.insert("npc_far".into(), conv_npc("npc_far", 100.0));
    }

    fn conv_npc(id: &str, x: f64) -> crate::npc::Npc {
        crate::npc::Npc {
            id: id.into(),
            spawn_id: 0,
            content_id: id.into(),
            name: "Borin".into(),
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
            home_y: 0.0,
            home_radius: 1.0,
            leash_radius: 1.0,
            status: crate::npc::NpcStatus::Alive,
            hp: 100,
            x,
            y: 0.0,
            target_id: None,
            last_attack: std::time::Instant::now(),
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

    #[tokio::test]
    async fn conv_valid_answers_ki_text() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hello there"}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], true);
        assert_eq!(f[0]["action"].as_str().unwrap(), "talk");
        assert_eq!(f[0]["source"].as_str().unwrap(), "ki");
        assert!(f[0]["conversation_id"].as_str().unwrap().starts_with("conv-"));
        assert!(f[0]["text"].as_str().unwrap().contains("Modelled"));
    }

    #[tokio::test]
    async fn conv_talk_credits_quest_talk_objective_binary() {
        // §27.29 Punkt 2: Der freie NPC-Gesprächspfad creditet talk-Ziele
        // binär (erste validierte Interaktion erfüllt vollständig); ein
        // abgewiesener Gesprächsversuch (out_of_range) creditet nicht.
        let mut ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        let mut svc = crate::quest::QuestService::new();
        let talk_def = |id: &str, target: &str, required: u32| crate::quest::QuestDefinition {
            id: id.into(),
            giver: None,
            turn_in: None,
            title_key: format!("{id}.t"),
            description_key: format!("{id}.d"),
            objectives: vec![crate::quest::QuestObjective {
                id: "t".into(),
                kind: crate::quest::ObjectiveType::Talk,
                target: target.into(),
                required,
            }],
            min_level: 1,
            requires: Vec::new(),
            weather: Vec::new(),
            repeatable: false,
            rewards: crate::quest::RewardBundle::default(),
        };
        svc.register(talk_def("qtalk", "npc_9", 3)).unwrap();
        svc.register(talk_def("tfar", "npc_far", 1)).unwrap();
        let s1 = svc
            .accept("qtalk", None, 1, &std::collections::HashSet::new())
            .unwrap();
        let s2 = svc.accept("tfar", None, 1, &std::collections::HashSet::new()).unwrap();
        Arc::get_mut(&mut ctx).unwrap().quest = std::sync::Arc::new(svc);
        {
            let mut w = ctx.shared.lock().await;
            let p = w.players.get_mut("1").unwrap();
            p.quests.insert("qtalk".into(), s1);
            p.quests.insert("tfar".into(), s2);
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], true);
        assert_eq!(
            ctx.shared.lock().await.players["1"].quests["qtalk"].progress[0].current,
            3,
            "erste validierte Interaktion erfüllt binär (required, nicht +1)"
        );
        // Abgelehnte Interaktion (außerhalb der Reichweite) creditet nicht.
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            43,
            &serde_json::json!({"npc_id": "npc_far", "action": "talk", "text": "hi"}),
        )
        .await;
        while rx.try_recv().is_ok() {}
        assert_eq!(
            ctx.shared.lock().await.players["1"].quests["tfar"].progress[0].current,
            0,
            "out_of_range zählt nicht als Dialog"
        );
    }

    #[tokio::test]
    async fn conv_unknown_npc_rejected() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            9,
            &serde_json::json!({"npc_id": "npc_missing", "action": "talk", "text": "hi"}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], false);
        assert_eq!(f[0]["reason"].as_str().unwrap(), "unknown_npc");
    }

    #[tokio::test]
    async fn conv_out_of_range_rejected() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            9,
            &serde_json::json!({"npc_id": "npc_far", "action": "talk", "text": "hi"}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], false);
        assert_eq!(f[0]["reason"].as_str().unwrap(), "out_of_range");
    }

    #[tokio::test]
    async fn conv_input_too_long_rejected_no_ki() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        let long = "x".repeat(501);
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            9,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": long}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], false);
        assert_eq!(f[0]["reason"].as_str().unwrap(), "input_too_long");
    }

    #[tokio::test]
    async fn conv_ownership_lost_sends_nothing() {
        let ctx = test_ctx().await;
        conv_npc_setup(&ctx).await;
        // NO by_conn -> Ownership lost -> stiller Rückzug.
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            9,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        )
        .await;
        assert!(npc_text_frames(&mut rx).is_empty());
    }

    #[tokio::test]
    async fn conv_queue_full_falls_back_locally() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        ctx.coordinator.set_model("QUEUE_FULL", "COMPLETED", "");
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], true);
        assert_eq!(f[0]["source"].as_str().unwrap(), "fallback");
        assert_eq!(f[0]["text"].as_str().unwrap(), crate::conversation::FALLBACK_TEXT);
    }

    #[tokio::test]
    async fn conv_timeout_falls_back_locally() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        ctx.coordinator.set_model("QUEUED", "TIMEOUT", "");
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx,
            &tx,
            7,
            42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        )
        .await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], true);
        assert_eq!(f[0]["source"].as_str().unwrap(), "fallback");
        assert_eq!(f[0]["text"].as_str().unwrap(), crate::conversation::FALLBACK_TEXT);
    }

    // A — two messages, same connection, SAME seq -> distinct server-side jobs,
    // each correctly correlated (conversation_id differs; seq stays correlation).
    #[tokio::test]
    async fn conv_same_seq_distinct_jobs() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx, &tx, 7, 42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "one"}),
        ).await;
        handle_npc_talk(
            &ctx, &tx, 7, 42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "two"}),
        ).await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 2);
        let a = f[0]["conversation_id"].as_str().unwrap();
        let b = f[1]["conversation_id"].as_str().unwrap();
        assert!(a.starts_with("conv-") && b.starts_with("conv-"));
        assert!(a != b, "same seq must not collide into one job");
    }

    // A — identity collision must NEVER adopt an old/foreign result.
    #[tokio::test]
    async fn conv_collision_never_adopts_foreign_result() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        // Coordinator reports the job already exists (collision) -> no poll/adopt.
        ctx.coordinator.set_model("JOB_EXISTS", "COMPLETED", "OLD-FOREIGN-RESULT");
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx, &tx, 7, 42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        ).await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], true);
        assert_eq!(f[0]["source"].as_str().unwrap(), "fallback");
        assert_eq!(f[0]["text"].as_str().unwrap(), crate::conversation::FALLBACK_TEXT);
        assert_ne!(f[0]["text"].as_str().unwrap(), "OLD-FOREIGN-RESULT");
    }

    // B — never-answering transport ends within the total deadline -> fallback.
    #[tokio::test]
    async fn conv_deadline_falls_back() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        ctx.coordinator.set_model("QUEUED", "HANG", "");
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx, &tx, 7, 42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        ).await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], true);
        assert_eq!(f[0]["source"].as_str().unwrap(), "fallback");
        assert_eq!(f[0]["text"].as_str().unwrap(), crate::conversation::FALLBACK_TEXT);
    }

    // C — parental communication lock: no transport/KI request, unique rejection.
    #[tokio::test]
    async fn conv_parental_locked_no_ki() {
        let ctx = test_ctx().await;
        insert_owned_player(&ctx, 7, "1").await;
        conv_npc_setup(&ctx).await;
        crate::parental::seed_chat_locked(&ctx.parental, "1").await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx, &tx, 7, 42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        ).await;
        let f = npc_text_frames(&mut rx);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0]["ok"], false);
        assert_eq!(f[0]["reason"].as_str().unwrap(), "chat_locked");
    }

    // Ownership/Takeover: by_conn maps conn to a pid that is not a live player
    // -> no request, no answer.
    #[tokio::test]
    async fn conv_takeover_no_request() {
        let ctx = test_ctx().await;
        insert_foreign_player(&ctx).await; // players has "1"
        ctx.shared.lock().await.by_conn.insert(7, "ghost".into()); // reassigned owner
        conv_npc_setup(&ctx).await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_npc_talk(
            &ctx, &tx, 7, 42,
            &serde_json::json!({"npc_id": "npc_9", "action": "talk", "text": "hi"}),
        ).await;
        assert!(npc_text_frames(&mut rx).is_empty());
    }

    // ── Spielertod V1 (docs/Kampfsystem.md §§13–14) ─────────────────────────
    //
    // Bewegungssperre für Tote plus manuelle Wiederbelebung am serverseitigen
    // Rückkehrpunkt. Der Client sendet ausschließlich Absichten; Rückkehrpunkt,
    // HP und Position bestimmt allein der Server.

    /// Spieler mit wählbaren HP/Position; die Eigentümerschaft (by_conn) setzen
    /// die Tests ausdrücklich selbst.
    fn death_player(
        w: &mut crate::world::World,
        id: &str,
        hp: i32,
        x: f64,
        y: f64,
    ) -> mpsc::UnboundedReceiver<String> {
        let (ptx, prx) = mpsc::unbounded_channel();
        w.players.insert(
            id.into(),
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
                entities: std::collections::HashSet::new(),
                last_activity: std::time::Instant::now(),
                tx: ptx,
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
                cooldowns: Default::default(),
                active_cast: None,
                learned_abilities: std::collections::HashSet::new(),
                attributes: Default::default(),
                max_hp_base: 100,
                max_mana_base: 50,
                sitting: false,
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
        );
        prx
    }

    fn death_cfg(x: f64, y: f64) -> crate::config::DeathCfg {
        crate::config::DeathCfg {
            respawn_x: x,
            respawn_y: y,
        }
    }

    /// (seq, data) aller Frames eines Typs aus einem Kanal.
    fn frames_of(
        rx: &mut mpsc::UnboundedReceiver<String>,
        msg_type: i64,
    ) -> Vec<(i64, serde_json::Value)> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            let f: crate::protocol::Frame = serde_json::from_str(&m).expect("Frame lesbar");
            if f.msg_type == msg_type {
                out.push((f.seq, f.data));
            }
        }
        out
    }

    fn revive_results(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<(i64, serde_json::Value)> {
        frames_of(rx, crate::protocol::s2c::REVIVE_RESULT)
    }

    #[tokio::test]
    async fn living_player_moves_but_dead_player_does_not() {
        let shared = crate::world::new_shared();
        let mut rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 100, 0.0, 0.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        // 1) Lebend: Bewegung ändert Position + own STATE an den Eigentümer.
        handle_move(
            &shared,
            7,
            &serde_json::json!({"dir": [1.0, 0.0]}),
            1000,
            5.0,
        )
        .await;
        let moved = shared.lock().await.players["a"].x;
        assert!(moved > 0.0, "Lebender bewegt sich");
        assert!(frames_of(&mut rx, crate::protocol::s2c::STATE)
            .iter()
            .any(|(_, d)| d["x"].as_f64() == Some(moved)));

        // 2) Tot: dieselbe Absicht ändert NICHTS — auch nicht wiederholt
        //    (keine Umgehung durch MOVE-Spam).
        {
            let mut w = shared.lock().await;
            w.players.get_mut("a").unwrap().hp = 0;
            // Dirty-Stand der lebenden Bewegung zurücksetzen.
            w.players
                .get_mut("a")
                .unwrap()
                .dirty
                .clear(crate::persist::PersistComponent::Position);
        }
        for _ in 0..5 {
            handle_move(
                &shared,
                7,
                &serde_json::json!({"dir": [1.0, 0.0]}),
                1000,
                5.0,
            )
            .await;
        }
        let w = shared.lock().await;
        let p = &w.players["a"];
        assert_eq!(p.x, moved, "Toter bewegt sich nicht");
        assert_eq!(p.hp, 0);
        assert!(
            !p.dirty.is_dirty(crate::persist::PersistComponent::Position),
            "abgelehnte Bewegung markiert keine Position dirty"
        );
        drop(w);
        assert!(
            frames_of(&mut rx, crate::protocol::s2c::STATE).is_empty(),
            "abgelehnte Bewegung sendet keinen Zustandsframe"
        );
    }

    #[tokio::test]
    async fn dead_player_cannot_start_attack_but_can_revive() {
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 0.0, 0.0);
            death_player(&mut w, "b", 100, 1.0, 0.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        // 3) Toter Angreifer: kein Kampfzustand (bestehende Sperre).
        handle_attack(
            &shared,
            7,
            &serde_json::json!({"target_id": "b"}),
            &crate::config::combat_config(&Default::default()),
            &crate::config::npc_config(&Default::default()),
        )
        .await;
        assert!(shared.lock().await.players["a"].combat.is_none());

        // 4) Derselbe tote Charakter darf die Wiederbelebung anfordern.
        let (tx, mut ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 42, &death_cfg(3.0, -4.0)).await;
        let res = revive_results(&mut ctx_rx);
        assert_eq!(res.len(), 1, "genau eine Antwort");
        assert_eq!(res[0].1["ok"], serde_json::json!(true));
        // seq ist ausschließlich Korrelation.
        assert_eq!(res[0].0, 42);
    }

    #[tokio::test]
    async fn revive_restores_hp_at_server_return_point() {
        let shared = crate::world::new_shared();
        let mut rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 47.0, -13.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, _ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 1, &death_cfg(3.0, -4.0)).await;
        {
            let w = shared.lock().await;
            let p = &w.players["a"];
            // 5) HP exakt auf den gültigen Maximalwert.
            assert_eq!(p.hp, 100, "HP auf max_hp");
            // 6) serverseitiger Rückkehrpunkt, nicht der Todesort.
            assert_eq!((p.x, p.y), (3.0, -4.0), "Rückkehrpunkt statt Todesort");
            // Persistenz über den bestehenden Pfad (kein direkter DB-Schreiber).
            assert!(p.dirty.is_dirty(crate::persist::PersistComponent::Position));
            assert!(p
                .dirty
                .is_dirty(crate::persist::PersistComponent::Resources));
        }
        // Autoritative Bestätigung: eigenes STATE trägt Position UND HP.
        let state = frames_of(&mut rx, crate::protocol::s2c::STATE);
        assert_eq!(state.len(), 1);
        let d = &state[0].1;
        assert_eq!(d["id"], serde_json::json!("a"));
        assert_eq!(d["x"], serde_json::json!(3.0));
        assert_eq!(d["y"], serde_json::json!(-4.0));
        assert_eq!(d["hp"], serde_json::json!(100));
        assert_eq!(d["max_hp"], serde_json::json!(100));
    }

    #[tokio::test]
    async fn living_player_cannot_abuse_revive_as_heal_or_teleport() {
        let shared = crate::world::new_shared();
        let mut rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 30, 12.0, 9.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, mut ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 7, &death_cfg(0.0, 0.0)).await;
        let res = revive_results(&mut ctx_rx);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1["ok"], serde_json::json!(false));
        assert_eq!(res[0].1["reason"], serde_json::json!("not_dead"));
        {
            let w = shared.lock().await;
            let p = &w.players["a"];
            assert_eq!(p.hp, 30, "kein Gratis-Heilpfad");
            assert_eq!((p.x, p.y), (12.0, 9.0), "kein Teleport für Lebende");
            assert!(!p.dirty.any(), "Ablehnung markiert nichts dirty");
        }
        assert!(frames_of(&mut rx, crate::protocol::s2c::STATE).is_empty());
    }

    #[tokio::test]
    async fn repeated_revive_requests_have_no_stacking_effect() {
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 47.0, -13.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, mut ctx_rx) = mpsc::unbounded_channel();
        for seq in 1..=3 {
            handle_revive(&shared, &tx, 7, seq, &death_cfg(3.0, -4.0)).await;
        }
        let res = revive_results(&mut ctx_rx);
        assert_eq!(res.len(), 3);
        assert_eq!(res[0].1["ok"], serde_json::json!(true));
        for (_, d) in &res[1..] {
            assert_eq!(d["ok"], serde_json::json!(false));
            assert_eq!(d["reason"], serde_json::json!("not_dead"));
        }
        let w = shared.lock().await;
        let p = &w.players["a"];
        assert_eq!(p.hp, 100, "HP bleibt bei max_hp (kein Stapeln)");
        assert_eq!((p.x, p.y), (3.0, -4.0));
        // Nur der erste Durchlauf hat mutationiert: zwei markierte Komponenten.
        assert_eq!(p.persist_generation, 2, "genau zwei Mutationen");
    }

    #[tokio::test]
    async fn invalid_return_point_changes_nothing() {
        // 9) Kein gültiger Rückkehrpunkt → kontrollierte Ablehnung, DER Tod
        //    bleibt unverändert zurück (weder HP noch Position teiländeriert).
        let shared = crate::world::new_shared();
        let mut rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 47.0, -13.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, mut ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 9, &death_cfg(f64::NAN, 0.0)).await;
        let res = revive_results(&mut ctx_rx);
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].1["ok"], serde_json::json!(false));
        assert_eq!(res[0].1["reason"], serde_json::json!("respawn_unavailable"));
        {
            let w = shared.lock().await;
            let p = &w.players["a"];
            assert_eq!(p.hp, 0);
            assert_eq!((p.x, p.y), (47.0, -13.0));
            assert!(!p.dirty.any());
        }
        assert!(frames_of(&mut rx, crate::protocol::s2c::STATE).is_empty());

        // Ohne positives max_hp ebenfalls keine Änderung (kein erfundener Wert).
        {
            let mut w = shared.lock().await;
            w.players.get_mut("a").unwrap().max_hp = 0;
        }
        let (tx2, mut ctx_rx2) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx2, 7, 10, &death_cfg(0.0, 0.0)).await;
        let res2 = revive_results(&mut ctx_rx2);
        assert_eq!(res2[0].1["ok"], serde_json::json!(false));
        assert_eq!(res2[0].1["reason"], serde_json::json!("revive_unavailable"));
        let w = shared.lock().await;
        assert_eq!(w.players["a"].hp, 0);
        assert_eq!((w.players["a"].x, w.players["a"].y), (47.0, -13.0));
    }

    #[tokio::test]
    async fn revive_snapshot_carries_hp_and_return_position() {
        // 10) Persistenz/Konsistenz: der Snapshot des bestehenden Spool-Pfads
        //     trägt die wiederhergestellten Werte — kein Speichern als tot am
        //     Todesort und kein lebendig-am-Todesort-Widerspruch.
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 47.0, -13.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, _ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 1, &death_cfg(3.0, -4.0)).await;
        let w = shared.lock().await;
        let snap = crate::persist::build_snapshot(
            &w.players["a"],
            false,
            &crate::item_lifecycle::ItemLifecycle::default(),
            "test-runtime",
        )
        .expect("Snapshot möglich")
        .expect("Dirty-State erzeugt Snapshot");
        assert_eq!(snap.hp, 100, "Snapshot-HP wiederhergestellt");
        assert_eq!(snap.x, 3.0);
        assert_eq!(snap.y, -4.0);
        assert!(snap
            .dirty
            .is_dirty(crate::persist::PersistComponent::Position));
        assert!(snap
            .dirty
            .is_dirty(crate::persist::PersistComponent::Resources));
    }

    #[tokio::test]
    async fn revive_without_session_changes_nothing() {
        // Sitzung: ohne by_conn-Zuordnung erreicht die Absicht keinen Charakter.
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 47.0, -13.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        shared.lock().await.by_conn.remove(&7);
        let (tx, mut ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 1, &death_cfg(3.0, -4.0)).await;
        assert!(revive_results(&mut ctx_rx).is_empty());
        let w = shared.lock().await;
        assert_eq!(w.players["a"].hp, 0);
        assert_eq!((w.players["a"].x, w.players["a"].y), (47.0, -13.0));
    }

    #[tokio::test]
    async fn dead_player_still_cannot_move_after_failed_revive() {
        // Bewegungs- und Wiederbelebungssperre greifen zusammen: eine abgelehnte
        // Wiederbelebung lässt den toten Charakter handlungsunfähig.
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 47.0, -13.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, _ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 1, &death_cfg(f64::INFINITY, 0.0)).await;
        handle_move(
            &shared,
            7,
            &serde_json::json!({"dir": [1.0, 0.0]}),
            1000,
            5.0,
        )
        .await;
        let w = shared.lock().await;
        assert_eq!((w.players["a"].x, w.players["a"].y), (47.0, -13.0));
        assert_eq!(w.players["a"].hp, 0);
    }

    #[tokio::test]
    async fn confirmed_revive_enables_movement_again() {
        // Nach bestätigter Wiederbelebung ist normale Bewegung wieder möglich —
        // der Server entscheidet, nicht der Client.
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 0, 0.0, 0.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, _ctx_rx) = mpsc::unbounded_channel();
        handle_revive(&shared, &tx, 7, 1, &death_cfg(0.0, 0.0)).await;
        handle_move(
            &shared,
            7,
            &serde_json::json!({"dir": [1.0, 0.0]}),
            1000,
            5.0,
        )
        .await;
        let w = shared.lock().await;
        assert!(
            w.players["a"].x > 0.0,
            "nach Wiederbelebung wieder beweglich"
        );
    }

    #[test]
    fn dead_move_rejection_uses_a_stable_data_free_reason() {
        // Stabiler Grund der Bewegungsablehnung im Tod, ohne Positions-/
        // Koordinatenangaben (Datenschutz wie bei allen Reject-Logs).
        let line = crate::security::reject_log_line(
            None,
            7,
            &crate::security::RejectInfo {
                reason: "character_dead".into(),
                msg_type: crate::protocol::c2s::MOVE,
                detail: String::new(),
            },
            0,
        );
        assert!(line.contains("reason=character_dead"), "Log: {line}");
        assert!(line.contains("type=2"), "MOVE-Typ im Log: {line}");
    }

    #[test]
    fn revive_rate_limit_is_the_strict_rare_class() {
        // Wiederbelebung fällt in die strengste Klasse (fail-closed wie alle
        // nicht ausdrücklich klassifizierten Aktionen).
        assert_eq!(
            crate::security::MsgClass::of(crate::protocol::c2s::REVIVE),
            crate::security::MsgClass::Rare
        );
        assert!(crate::security::is_known_c2s(crate::protocol::c2s::REVIVE));
    }

    // ── A1 geführte Last (docs/Ausruestungsfuehrung.md §10.3) ──────────────

    /// Rüstungs- und lastfähiger Testcharakter: lebend, an conn 7, mit
    /// wählbaren Waffen-Definitionen im World-Lookup.
    async fn load_world_with_bow() -> (
        crate::world::Shared,
        mpsc::UnboundedReceiver<String>,
    ) {
        let shared = crate::world::new_shared();
        let mut bow = crate::item::ItemDefinition::new(
            "bogen",
            "Bogen",
            crate::item::ItemCategory::Weapon,
        );
        bow.base_damage = Some(20.0);
        let rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 100, 0.0, 0.0);
            w.item_definitions.insert("bogen".into(), bow);
            w.players
                .get_mut("a")
                .unwrap()
                .inventory
                .equipped
                .insert(
                    crate::inventory::EquipSlot::RangedWeapon,
                    crate::item::ItemInstance::new(
                        "ub",
                        "bogen",
                        crate::item::ItemModifiers::default(),
                    ),
                );
            w.by_conn.insert(7, "a".into());
            rx
        };
        (shared, rx)
    }

    fn load_results(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<(i64, serde_json::Value)> {
        frames_of(rx, crate::protocol::s2c::LOAD_RESULT)
    }

    #[tokio::test]
    async fn load_switch_accepts_only_canonical_values() {
        // Nur "main"|"ranged"|"empty" (exakt kleingeschrieben) sind Absichten.
        let (shared, _rx) = load_world_with_bow().await;
        let (ctx_tx, mut ctx_rx) = mpsc::unbounded_channel();
        for bad in ["MAIN", "Ranged", "two_handed", "", "offhand"] {
            handle_load(
                &shared,
                &ctx_tx,
                7,
                1,
                &serde_json::json!({"load": bad}),
            )
            .await;
        }
        let results = load_results(&mut ctx_rx);
        assert_eq!(results.len(), 5, "je Absicht eine Antwort");
        for (_, v) in &results {
            assert_eq!(v["ok"], false);
            assert_eq!(v["reason"], "invalid_load", " Payload: {v}");
        }
        // nichts verändert
        let w = shared.lock().await;
        assert_eq!(w.players["a"].inventory.handled_load, None);
        assert!(w.players["a"].inventory.handled_ready_at.is_none());
    }

    #[tokio::test]
    async fn load_switch_to_unusable_target_is_rejected() {
        // Ziel führt keine nutzbare Waffe ⇒ load_unavailable, Referenz bleibt.
        let (shared, _rx) = load_world_with_bow().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_load(&shared, &tx, 7, 3, &serde_json::json!({"load": "main"})).await;
        let results = load_results(&mut rx);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].1["ok"], false);
        assert_eq!(results[0].1["reason"], "load_unavailable");
        let w = shared.lock().await;
        assert_eq!(w.players["a"].inventory.handled_load, None);
        assert!(
            !w.players["a"].dirty.is_dirty(crate::persist::PersistComponent::Inventory),
            "abgelehnter Wechsel markiert nichts dirty"
        );
    }

    #[tokio::test]
    async fn load_switch_starts_cooldown_and_marks_inventory_dirty() {
        // Erfolg: Referenz gesetzt, Wechselzeit flüchtig +2 s, dirty=Inventory,
        // Antwort mit seq-Korrelation und ready_in_ms.
        let (shared, _rx) = load_world_with_bow().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_load(&shared, &tx, 7, 9, &serde_json::json!({"load": "ranged"})).await;
        let results = load_results(&mut rx);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, 9, "seq ist Korrelation");
        assert_eq!(results[0].1["ok"], true);
        assert_eq!(results[0].1["load"], "ranged");
        assert_eq!(results[0].1["ready_in_ms"], 2000);
        let w = shared.lock().await;
        let p = &w.players["a"];
        assert_eq!(p.inventory.handled_load, Some(crate::inventory::HandledLoad::Ranged));
        assert!(
            p.inventory
                .handled_ready_at
                .is_some_and(|t| t > std::time::SystemTime::now()),
            "Wechselzeit liegt in der Zukunft"
        );
        assert!(p
            .dirty
            .is_dirty(crate::persist::PersistComponent::Inventory));
    }

    #[tokio::test]
    async fn load_switch_to_empty_is_always_selectable() {
        // §2: Ablegen ohne neue Last ist immer möglich — auch ohne jegliche
        // ausgerüstete Waffe.
        let shared = crate::world::new_shared();
        let _rx = {
            let mut w = shared.lock().await;
            let rx = death_player(&mut w, "a", 100, 0.0, 0.0);
            w.by_conn.insert(7, "a".into());
            rx
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_load(&shared, &tx, 7, 2, &serde_json::json!({"load": "empty"})).await;
        let results = load_results(&mut rx);
        assert_eq!(results[0].1["ok"], true);
        assert_eq!(results[0].1["load"], "empty");
        let w = shared.lock().await;
        assert_eq!(w.players["a"].inventory.handled_load, Some(crate::inventory::HandledLoad::Empty));
    }

    #[tokio::test]
    async fn load_switch_to_same_reference_is_already_handled() {
        // Ziel == gespeicherte Referenz ⇒ kein Wechsel, kein Cooldown-Neustart.
        let (shared, _rx) = load_world_with_bow().await;
        {
            let mut w = shared.lock().await;
            w.players
                .get_mut("a")
                .unwrap()
                .inventory
                .handled_load = Some(crate::inventory::HandledLoad::Ranged);
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_load(&shared, &tx, 7, 4, &serde_json::json!({"load": "ranged"})).await;
        let results = load_results(&mut rx);
        assert_eq!(results[0].1["ok"], false);
        assert_eq!(results[0].1["reason"], "already_handled");
        let w = shared.lock().await;
        assert!(
            w.players["a"].inventory.handled_ready_at.is_none(),
            "kein Wechsel ⇒ kein Cooldown"
        );
    }

    #[tokio::test]
    async fn re_switch_during_cooldown_restarts_the_two_seconds() {
        // §2: Wechsel während des Cooldowns ist erlaubt und startet die
        // 2 Sekunden neu (zeitverzögert statt blockiert).
        let (shared, _rx) = load_world_with_bow().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_load(&shared, &tx, 7, 1, &serde_json::json!({"load": "ranged"})).await;
        let first = {
            let w = shared.lock().await;
            w.players["a"].inventory.handled_ready_at.unwrap()
        };
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        // zurück auf main ist hier unzulässig (keine Hauptwaffe) — deshalb
        // zweiter Wechsel auf empty, der immer wählbar ist.
        handle_load(&shared, &tx, 7, 2, &serde_json::json!({"load": "empty"})).await;
        let second = {
            let w = shared.lock().await;
            w.players["a"].inventory.handled_ready_at.unwrap()
        };
        assert!(second > first, "Stichtag wird neu gestartet");
        let results = load_results(&mut rx);
        assert_eq!(results.len(), 2);
        assert_eq!(results[1].1["ok"], true);
    }

    #[tokio::test]
    async fn load_switch_for_unknown_connection_is_silent() {
        // Keine Sitzung ⇒ keine Antwort, kein/world-Zugriff (Muster wie REVIVE).
        let (shared, _rx) = load_world_with_bow().await;
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle_load(&shared, &tx, 999, 1, &serde_json::json!({"load": "ranged"})).await;
        assert!(load_results(&mut rx).is_empty());
    }

    #[test]
    fn load_rate_limit_is_the_strict_rare_class() {
        // Führungswechsel fällt in die strengste Klasse (fail-closed wie
        // Wiederbelebung und Inventaraktionen).
        assert_eq!(
            crate::security::MsgClass::of(crate::protocol::c2s::LOAD),
            crate::security::MsgClass::Rare
        );
        assert!(crate::security::is_known_c2s(crate::protocol::c2s::LOAD));
    }
}
