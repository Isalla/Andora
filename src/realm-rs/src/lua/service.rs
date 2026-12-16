// service — Realm-Anbindung V1 der Lua-Kaskade
// (docs/Lua-Scripting-System.md §24; Kaskade §8, QoS §12, Pool §9).
//
// Fluss (alles nicht-blockierend; der Realm wartet NIE auf Lua):
//   Realm -> ScriptHandle::notify (bounded mpsc, try_send)
//         -> Service-Thread "andora-lua"
//            -> EventQueue (bounded, Klassen gemäß §12)
//            -> LuaDispatcher (Pool §9) -> LuaWorker/ScriptManager
//         -> Request-Kanal zurück -> Welt-Tick (execute_delivered, autorativ)
//
// V1-Grenzen (§24): nur Quest-Domäne angebunden; beide Events `Droppable`
// (der authoriative Status ist vor der Meldung bereits entschieden); Requests
// führt der Realm ausschließlich gegen eine Freigabeliste aus — unbekannte
// Aktionen werden abgelehnt und protokolliert. Keine Protokolländerung: die
// einzige ausgeführte Aktion `notice` nutzt den bestehenden S2C-CHAT-Frame.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value as Json};

use super::context::ScriptContext;
use super::dispatcher::{DispatchOutcome, LuaDispatcher};
use super::domain::ScriptDomain;
use super::error::LuaError;
use super::event::ScriptEvent;
use super::host::RealmRequest;
use super::lifecycle::PoolConfig;
use super::queue::{EnqueueOutcome, EventQueue, LuaWork, QueueClass};
use super::script::ScriptSource;
use super::worker::{LuaWorker, WorkerId};
use crate::protocol::{s2c, Frame};
use crate::world::World;

/// V1-Event: Questannahme ist dauerhaft bestätigt (§24.2).
pub const EVENT_QUEST_ACCEPTED: &str = "quest_accepted";
/// V1-Event: Questabschluss ist dauerhaft angewendet (§24.2).
pub const EVENT_QUEST_COMPLETED: &str = "quest_completed";

/// Die angebundenen V1-Events der Quest-Domäne.
pub const QUEST_EVENTS: [&str; 2] = [EVENT_QUEST_ACCEPTED, EVENT_QUEST_COMPLETED];

/// Startwerte der begrenzten Kanäle (§24.1; konfigurierbare Arbeitsgrenzen,
/// keine Architekturlimits).
pub const DEFAULT_CHANNEL_CAPACITY: usize = 4096;
pub const DEFAULT_EVENT_QUEUE_CAPACITY: usize = 4096;
pub const DEFAULT_REQUEST_QUEUE_CAPACITY: usize = 4096;

/// Freigegebene V1-Request-Aktion (§24.4): Systemzeile an den Kontextspieler.
pub const ACTION_NOTICE: &str = "notice";
/// Obergrenze des Rohtextes vor der Chat-Truncation (§24.4).
pub const NOTICE_MAX_BYTES: usize = 512;

/// Domäne eines angebundenen Events; `None` = Event nicht im V1-Katalog.
pub fn event_domain(name: &str) -> Option<ScriptDomain> {
    match name {
        EVENT_QUEST_ACCEPTED | EVENT_QUEST_COMPLETED => Some(ScriptDomain::Quest),
        _ => None,
    }
}

/// Ein ausgeführter Script-Aufruf liefert seine Requests mit dem Kontext des
/// auslösenden Events zurück — der Empfänger von Aktionen kommt AUSSCHLIESSLICH
/// aus diesem Kontext, nie aus dem Lua-Payload (§24.4).
#[derive(Debug, Clone)]
pub struct DeliveredRequest {
    pub context: ScriptContext,
    pub request: RealmRequest,
}

/// Betreiberzähler der Kaskade (§24.3; Rust-seitig ablesbar, Telemetrie = Stufe 5).
#[derive(Debug, Default)]
pub struct ScriptCounters {
    pub dropped_events: AtomicU64,
    pub dropped_requests: AtomicU64,
    pub notices_sent: AtomicU64,
    pub notices_rejected: AtomicU64,
    pub notices_offline: AtomicU64,
}

impl ScriptCounters {
    fn count_dropped_event(&self) -> u64 {
        let n = self.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
        // Log-Rauschen begrenzen: der erste und danach jeder 1000. Verwurf.
        if n == 1 || n.is_multiple_of(1000) {
            log::warn!("lua-kaskade: {n} Events verworfen (Kanäle begrenzt, §24.3)");
        }
        n
    }
}

/// Realm-seitiger Zugang zur Lua-Kaskade. Klonfrei, `Send + Sync`; der Realm
/// hält ihn und gibt Events ab, ohne jemals auf Lua zu warten (§8, §24.1).
pub struct ScriptHandle {
    events: SyncSender<LuaWork>,
    requests: Arc<Mutex<Receiver<DeliveredRequest>>>,
    counters: Arc<ScriptCounters>,
    stop: Arc<AtomicBool>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    realm_id: u32,
}

/// Startparameter der Kaskade.
pub struct ServiceOptions {
    pub content_root: PathBuf,
    pub realm_id: u32,
    pub pool: PoolConfig,
    pub channel_capacity: usize,
    pub event_queue_capacity: usize,
    pub request_queue_capacity: usize,
}

impl ServiceOptions {
    /// Defaults aus der Doku (§9, §24.1).
    pub fn new(content_root: PathBuf, realm_id: u32) -> Self {
        Self {
            content_root,
            realm_id,
            pool: PoolConfig::default_config(),
            channel_capacity: DEFAULT_CHANNEL_CAPACITY,
            event_queue_capacity: DEFAULT_EVENT_QUEUE_CAPACITY,
            request_queue_capacity: DEFAULT_REQUEST_QUEUE_CAPACITY,
        }
    }
}

/// Startet die Kaskade: Der Service-Thread baut Worker-Pool und VMs **selbst**
/// auf (mlua-Lua ist bewusst NICHT `Send` — kein `send`-Feature, Nr. 16; die
/// VMs verlassen den Thread nie) und meldet das Ergebnis über einen
/// Start-Handshake. Lade- und Ausführungsfehler einzelner Skripte isolieren
/// (§7/§24.2) — nur ein nicht baubarer Pool ist ein Startfehler des Dienstes.
pub fn start(opts: ServiceOptions) -> Result<ScriptHandle, String> {
    let ServiceOptions {
        content_root,
        realm_id,
        pool,
        channel_capacity,
        event_queue_capacity,
        request_queue_capacity,
    } = opts;
    pool.validate().map_err(|e| e.to_string())?;

    let (etx, erx) = mpsc::sync_channel::<LuaWork>(channel_capacity);
    let (rtx, rrx) = mpsc::sync_channel::<DeliveredRequest>(request_queue_capacity);
    let counters = Arc::new(ScriptCounters::default());
    let stop = Arc::new(AtomicBool::new(false));
    let (init_tx, init_rx) = mpsc::sync_channel::<Result<usize, String>>(1);

    let spec = SpawnSpec {
        content_root,
        pool,
        event_queue_capacity,
    };
    let stop_t = stop.clone();
    let counters_t = counters.clone();
    let worker_thread = std::thread::Builder::new()
        .name("andora-lua".into())
        .spawn(move || {
            service_main(erx, rtx, spec, init_tx, counters_t, stop_t);
        })
        .map_err(|e| format!("lua-service: Threadstart fehlgeschlagen: {e}"))?;

    // Handshake: Pool-Aufbau und Skript-Ladung abwarten (begrenzte Arbeit,
    // keine DB-/Netz-I/O). Ein Baufehler beendet den Thread sofort.
    let loaded = init_rx
        .recv()
        .map_err(|_| "lua-service: Service-Thread ohne Bericht beendet".to_string())??;
    log::info!("lua-service: Kaskade gestartet ({loaded} Quest-Skripte je Worker)");

    Ok(ScriptHandle {
        events: etx,
        requests: Arc::new(Mutex::new(rrx)),
        counters,
        stop,
        worker: Mutex::new(Some(worker_thread)),
        realm_id,
    })
}

/// Lädt und registriert alle Quest-Skripte eines Workers; ein fehlerhaftes
/// Skript überspringt NUR sich selbst (§24.2 Fehlerisolation). Rückgabe:
/// Anzahl erfolgreich registrierter Skripte.
fn load_scripts_into(
    dispatcher: &mut LuaDispatcher,
    id: WorkerId,
    files: &[super::script::ScriptFile],
) -> usize {
    let mut loaded = 0usize;
    for file in files {
        let source = ScriptSource::File {
            name: file.name.clone(),
            path: file.path.clone(),
        };
        let worker = match dispatcher.worker_mut(id) {
            Some(w) => w,
            None => return loaded,
        };
        let sid = match worker.load_script(ScriptDomain::Quest, source) {
            Ok(sid) => sid,
            Err(e) => {
                log::warn!("lua-service: Skript {} laden: {e} (übersprungen)", file.name);
                continue;
            }
        };
        // Top-Level ausführen (Register-/Definitionseffekte); Requests daraus
        // haben keinen Eventkontext und werden bewusst verworfen.
        if let Err(e) = worker.run(&sid, &ScriptContext::new()) {
            log::warn!("lua-service: Skript {} Top-Level: {e} (übersprungen)", file.name);
            continue;
        }
        for ev in QUEST_EVENTS {
            worker.register_event_handler(ScriptDomain::Quest, ev, sid.clone());
        }
        loaded += 1;
    }
    loaded
}

/// Sendbare Aufbau-Parameter für den Service-Thread (nur Daten, keine VMs).
struct SpawnSpec {
    content_root: PathBuf,
    pool: PoolConfig,
    event_queue_capacity: usize,
}

/// Baut Pool + Skripte im Service-Thread; liefert Dispatcher, Worker-IDs und
/// die maximale Anzahl geladener Skripte je Worker.
fn build_pool(spec: &SpawnSpec) -> Result<(LuaDispatcher, Vec<WorkerId>, usize), String> {
    if spec.pool.base_count == 0 || spec.pool.inbox_capacity == 0 {
        return Err("lua-service: leerer Worker-Pool konfiguriert".to_string());
    }
    // Pool von Hand aufbauen (§9-Reservierung), damit die Worker-IDs für
    // Laden und Abarbeiten bekannt sind.
    let mut dispatcher = LuaDispatcher::new();
    let mut ids: Vec<WorkerId> = Vec::with_capacity(spec.pool.base_count);
    for i in 0..spec.pool.base_count {
        let id = if i < spec.pool.normal_reserved {
            let w = LuaWorker::new_reserved().map_err(|e| e.to_string())?;
            dispatcher.add_reserved_normal_worker(w, spec.pool.inbox_capacity)
        } else {
            let w = LuaWorker::new().map_err(|e| e.to_string())?;
            dispatcher.add_normal_worker(w, spec.pool.inbox_capacity)
        };
        ids.push(id);
    }

    // Quest-Verhaltensskripte in JEDEN Pool-Slot laden (jede VM isoliert).
    let files = super::script::scan_script_files(&spec.content_root, ScriptDomain::Quest)
        .unwrap_or_else(|e| {
            log::warn!("lua-service: Quest-Scan fehlgeschlagen: {e}");
            Vec::new()
        });
    let mut loaded = 0usize;
    for id in &ids {
        let n = load_scripts_into(&mut dispatcher, *id, &files);
        loaded = loaded.max(n);
        if !files.is_empty() {
            log::info!(
                "lua-service: {}/{} Quest-Skripte in Worker {} geladen",
                n,
                files.len(),
                id.as_u64()
            );
        }
    }
    Ok((dispatcher, ids, loaded))
}

/// Kernschleife des Service-Threads: Aufbau (VMs bleiben hier) → Einspeisen →
/// QoS-Queue → Dispatcher → Inbox-Abarbeitung → Requests zurück in den Realm.
fn service_main(
    rx: mpsc::Receiver<LuaWork>,
    reqtx: SyncSender<DeliveredRequest>,
    spec: SpawnSpec,
    init_tx: SyncSender<Result<usize, String>>,
    counters: Arc<ScriptCounters>,
    stop: Arc<AtomicBool>,
) {
    let (mut dispatcher, ids, loaded) = match build_pool(&spec) {
        Ok(v) => v,
        Err(e) => {
            log::error!("lua-service: Aufbau fehlgeschlagen: {e}");
            let _ = init_tx.send(Err(e));
            return;
        }
    };
    let _ = init_tx.send(Ok(loaded));
    let mut evq = EventQueue::with_capacity(spec.event_queue_capacity);
    loop {
        let mut busy = false;

        // A) Realm-Kanal in die QoS-EventQueue übernehmen (begrenzt).
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(work) => {
                enqueue(&mut evq, &counters, work);
                busy = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
        while let Ok(work) = rx.try_recv() {
            enqueue(&mut evq, &counters, work);
            busy = true;
        }

        // B) Events auf normale Worker verteilen (§12-Überlauf: anderer Worker).
        while let Some(work) = evq.pop() {
            match dispatcher.dispatch(work) {
                DispatchOutcome::Accepted { .. } => busy = true,
                DispatchOutcome::Dropped => {
                    counters.count_dropped_event();
                }
                DispatchOutcome::NoWorkerAvailable { work } => {
                    // V1 liefert ausschließlich Droppable aus; erreicht uns der
                    // Rückgabefall trotzdem: Zahl + Log, Realm wartet nie.
                    counters.count_dropped_event();
                    log::warn!("lua-kaskade: kein Worker für Event {}", work.event.name);
                }
            }
        }

        // C) Inbox-Arbeit ausführen; Requests mit EVENT-Kontext zurückgeben.
        for id in &ids {
            while let Some(work) = dispatcher.inbox_pop(*id) {
                busy = true;
                let domain = match event_domain(&work.event.name) {
                    Some(d) => d,
                    None => {
                        log::warn!(
                            "lua-kaskade: Event {} nicht im V1-Katalog (verworfen)",
                            work.event.name
                        );
                        continue;
                    }
                };
                let results = match dispatcher.worker_mut(*id) {
                    Some(worker) => worker.dispatch_event(domain, &work.event),
                    None => continue,
                };
                for result in results {
                    match result {
                        Ok(dispatched) => {
                            for request in dispatched.requests {
                                if let Err(mpsc::TrySendError::Full(_))
                                | Err(mpsc::TrySendError::Disconnected(_)) =
                                    reqtx.try_send(DeliveredRequest {
                                        context: work.event.context.clone(),
                                        request,
                                    })
                                {
                                    let n =
                                        counters.dropped_requests.fetch_add(1, Ordering::Relaxed)
                                            + 1;
                                    if n == 1 || n.is_multiple_of(1000) {
                                        log::warn!(
                                            "lua-kaskade: {n} Requests verworfen (Kanalgrenze §24.3)"
                                        );
                                    }
                                }
                            }
                        }
                        // Fehlerisolation §7/§17: ein Handler-Fehler beeinträchtigt
                        // die übrigen Handler desselben Events nicht.
                        Err(LuaError::UnknownCallback { .. }) => {
                            log::debug!(
                                "lua-skript: Worker {} ohne Handler für {}",
                                id.as_u64(),
                                work.event.name
                            );
                        }
                        Err(e) => {
                            log::warn!(
                                "lua-skript: Worker {} Event {}: {e}",
                                id.as_u64(),
                                work.event.name
                            );
                        }
                    }
                }
            }
        }

        // D) Shutdown: Stop gesetzt und nichts mehr zu tun -> sauber beenden.
        if stop.load(Ordering::Relaxed)
            && !busy
            && evq.is_empty()
            && rx.try_recv().is_err()
            && ids.iter().all(|id| {
                dispatcher.inbox_is_empty(*id).unwrap_or(true)
            })
        {
            break;
        }
    }
}

fn enqueue(evq: &mut EventQueue, counters: &ScriptCounters, work: LuaWork) {
    match evq.enqueue(work) {
        EnqueueOutcome::Accepted => {}
        EnqueueOutcome::Dropped => {
            counters.count_dropped_event();
        }
        EnqueueOutcome::Rejected(_) => {
            counters.count_dropped_event();
        }
    }
}

impl ScriptHandle {
    /// Event an die Kaskade übergeben. NICHT-BLOCKIEREND (try_send): ist der
    /// Kanal voll, wird verworfen und gezählt — der Spielbetrieb läuft weiter
    /// (§24.1/§24.3, V1-Events sind `Droppable`).
    pub fn notify(&self, work: LuaWork) -> bool {
        match self.events.try_send(work) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(_)) | Err(mpsc::TrySendError::Disconnected(_)) => {
                self.counters.count_dropped_event();
                false
            }
        }
    }

    /// Aufgenommene Requests des Service-Threads abholen (Welt-Tick ruft
    /// `consume_and_execute`; getrennt sichtbar für Nachweise).
    pub fn take_requests(&self) -> Vec<DeliveredRequest> {
        let Ok(rx) = self.requests.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        while let Ok(req) = rx.try_recv() {
            out.push(req);
            if out.len() >= 256 {
                break;
            }
        }
        out
    }

    pub fn counters(&self) -> &Arc<ScriptCounters> {
        &self.counters
    }

    pub fn realm_id(&self) -> u32 {
        self.realm_id
    }

    /// Stop mit begrenztem Drain-Budget (§24.1). Der Watchdog für blockierte
    /// Skript-Schleifen ist Stufe 4; bis dahin wird das Join-Budget begrenzt
    /// und ein nicht beendbarer Thread NUR protokolliert (der Prozess beendet
    /// sich ohnehin, Lua hält keinen autorialen Zustand).
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let deadline = std::time::Instant::now() + Duration::from_millis(2000);
        let joiner = self.worker.lock().ok().and_then(|mut g| g.take());
        let Some(joiner) = joiner else { return };
        while std::time::Instant::now() < deadline {
            if joiner.is_finished() {
                let _ = joiner.join();
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        log::error!("lua-kaskade: Service-Thread beendet nicht innerhalb des Drain-Budgets (Stufe 4)");
    }
}

/// Prozessweiter Kaskadenzugang (Produktionsversand). Vor `start`/ohne
/// Dienst sind alle Hilfen No-Ops — Handler- und Offline-Nachweise bleiben
/// unverändert ausführbar, der Realm läuft ohne Content-Ebene weiter.
static GLOBAL: OnceLock<ScriptHandle> = OnceLock::new();

/// Handle registrieren (einmalig; weitere Aufrufe ignorieren still).
pub fn set_global(handle: ScriptHandle) {
    if GLOBAL.set(handle).is_err() {
        log::warn!("lua-service: Kaskade bereits registriert — zweiter Handle verworfen");
    }
}

pub fn global() -> Option<&'static ScriptHandle> {
    GLOBAL.get()
}

/// Prozessweiter Shutdown der Kaskade (Realm-Ende). Ohne gestarteten Dienst ein
/// No-Op.
pub fn shutdown_global() {
    if let Some(handle) = GLOBAL.get() {
        handle.shutdown();
    }
}

/// Welt-Tick-Hilfe: holt Requests ab und führt sie aus, wenn eine Kaskade
/// läuft; sonst No-Op (der Realm funktioniert ohne Content-Ebene unverändert).
pub fn tick_global(world: &mut World) -> Option<Executed> {
    let handle = GLOBAL.get()?;
    Some(consume_and_execute(handle, world))
}

/// Produzent-Hilfe für Quest-Events (durable Erfolgsstellen rufen genau das;
/// ohne gestartete Kaskade No-Op).
pub fn notify_quest_event(event: &str, player_id: &str, quest_id: &str) {
    let Some(handle) = global() else { return };
    if event_domain(event).is_none() {
        return;
    }
    let mut context = ScriptContext::new();
    context.player_id = Some(player_id.to_string());
    context.quest_id = Some(quest_id.to_string());
    handle.notify(LuaWork::new(
        QueueClass::Droppable,
        ScriptEvent::new(event, context),
    ));
}

/// Welt-Tick-Aufnahme: Requests abholen und autorial ausführen.
/// Liefert die Ausführungsstatistik für Log/Diagnose.
pub fn consume_and_execute(handle: &ScriptHandle, world: &mut World) -> Executed {
    let requests = handle.take_requests();
    let stats = execute_delivered(world, &requests, handle.realm_id(), &handle.counters);
    if stats.total() > 0 {
        log::debug!(
            "lua-ausführung: {} notice gesendet ({} lokalisiert), {} abgelehnt, {} offline, {} emit",
            stats.notices,
            stats.notices_localized,
            stats.rejected,
            stats.offline,
            stats.emits
        );
    }
    stats
}

/// Statistik einer Ausführungs-Runde.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Executed {
    pub notices: usize,
    pub rejected: usize,
    pub offline: usize,
    pub emits: usize,
    /// Davon: Meldungen als i18n-Key (Nr. 37 / `i18n/README.md`).
    pub notices_localized: usize,
}

impl Executed {
    pub fn total(&self) -> usize {
        self.notices + self.rejected + self.offline + self.emits
    }
}

/// Eine geprüfte `notice`-Meldung (§24.4): bewörtlich oder als i18n-Key mit
/// Argumenten. Der Key-Zweig enthält bewusst **keinen** übersetzten Text — der
/// Realm löst nicht auf, der Client tut es.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Text(String),
    Key {
        key: String,
        args: Option<serde_json::Map<String, Json>>,
    },
}

/// Führt eingehende Requests gegen die Freigabeliste aus (§24.4). Unbekanntes
/// und Formfehler lehnen ab und protokollieren; es verlässt NIE ungeprüfter
/// Skript-Inhalt einen Serverkanal. Der Key-Zweig prüft gegen den
/// Prozesskatalog (`crate::i18n::global()`), falls keiner geladen ist, wird
/// jede Key-Meldung abgelehnt.
pub fn execute_delivered(
    world: &mut World,
    requests: &[DeliveredRequest],
    realm_id: u32,
    counters: &ScriptCounters,
) -> Executed {
    let catalog = crate::i18n::global();
    execute_delivered_with(world, requests, realm_id, counters, catalog)
}

/// Ausführung mit ausdrücklich übergebenem Katalog (Produktionsweg über
/// `execute_delivered`; Tests nutzen die Form, um einen Katalog ohne
/// Prozess-globalen Zustand zu prüfen).
pub fn execute_delivered_with(
    world: &mut World,
    requests: &[DeliveredRequest],
    realm_id: u32,
    counters: &ScriptCounters,
    catalog: Option<&crate::i18n::Catalog>,
) -> Executed {
    let mut stats = Executed::default();
    for delivered in requests {
        match &delivered.request {
            // Emit ist V1-Ausführung nur als Betreiber-Log (kein erfundener
            // Ausführer); der Payload bleibt gekürzt und einzeilig.
            RealmRequest::Emit { name, payload } => {
                log::info!(
                    "lua-emit[r{realm_id}] {}: {}",
                    name,
                    compact_payload(payload)
                );
                stats.emits += 1;
            }
            RealmRequest::Request { action, params } => {
                if action != ACTION_NOTICE {
                    log::warn!(
                        "lua-request[r{realm_id}]: unbekannte Aktion '{action}' abgelehnt"
                    );
                    stats.rejected += 1;
                    counters.notices_rejected.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let Some(player_id) = delivered
                    .context
                    .player_id
                    .as_deref()
                    .filter(|p| !p.is_empty())
                else {
                    // Empfänger ist ausschließlich der Event-Kontext; ein pid im
                    // Payload ändert daran nichts (und die Formprüfung lehnt
                    // zusätzliche Schlüssel ohnehin ab).
                    log::warn!("lua-request[r{realm_id}]: notice ohne Spielerkontext abgelehnt");
                    stats.rejected += 1;
                    counters.notices_rejected.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                let notice = match validate_notice(params, catalog) {
                    Ok(notice) => notice,
                    Err(reason) => {
                        // Nur der Prüfgrund steht im Log, nie der Payload selbst.
                        log::warn!(
                            "lua-request[r{realm_id}]: notice-Formverstoß (player {player_id}): {reason}"
                        );
                        stats.rejected += 1;
                        counters.notices_rejected.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                };
                let localized = matches!(notice, Notice::Key { .. });
                let payload = match &notice {
                    Notice::Text(text) => {
                        json!({"from": "system", "channel": "system", "text": text})
                    }
                    Notice::Key { key, args } => match args {
                        Some(args) => json!({
                            "from": "system", "channel": "system",
                            "key": key, "args": args
                        }),
                        None => json!({"from": "system", "channel": "system", "key": key}),
                    },
                };
                match world.players.get(player_id) {
                    Some(player) => {
                        player.send(&Frame::new(0, s2c::CHAT, payload));
                        stats.notices += 1;
                        if localized {
                            stats.notices_localized += 1;
                        }
                        counters.notices_sent.fetch_add(1, Ordering::Relaxed);
                    }
                    None => {
                        // Offline: verworfen (Zähler); kein Nachtrag, keine Queue.
                        stats.offline += 1;
                        counters.notices_offline.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    }
    stats
}

/// `notice`-Parameterprüfung (§24.4): genau **eine** der beiden Formen.
///
/// * `{text}` → Rohtext: ≤ 512 Bytes, Steuerzeichen entfernt, danach dieselbe
///   Chat-Kürzung wie Spielertext.
/// * `{key, args?}` → lokalisierbare Zeile: Key gegen den i18n-Master geprüft,
///   `args` genau die Platzhalter des Mastertextes (`i18n/README.md`). Ohne
///   geladenen Katalog wird abgelehnt — ein Key wird nie ungeprüft gesendet.
///
/// Jede andere Kombination (beides, keines, zusätzliche Schlüssel) ist ein
/// Formverstoß; ein Spielerkennung aus Lua ist damit ausgeschlossen.
fn validate_notice(
    params: &Json,
    catalog: Option<&crate::i18n::Catalog>,
) -> Result<Notice, String> {
    let obj = params
        .as_object()
        .ok_or_else(|| "params ist kein Objekt".to_string())?;
    let has_key = obj.contains_key("key");
    let has_text = obj.contains_key("text");
    if has_key == has_text {
        return Err(if has_key {
            "params enthält text und key (nur eine Form erlaubt)".to_string()
        } else {
            "params enthält weder text noch key".to_string()
        });
    }
    if has_text {
        if obj.len() != 1 {
            return Err("text-Form hat zusätzliche Schlüssel".to_string());
        }
        let raw = obj
            .get("text")
            .and_then(Json::as_str)
            .ok_or_else(|| "text ist keine Zeichenkette".to_string())?;
        return Ok(Notice::Text(validated_notice_text(raw)?));
    }
    // Key-Form: nur `key` und optional `args`.
    for name in obj.keys() {
        if name != "key" && name != "args" {
            return Err(format!("key-Form hat zusätzlichen Schlüssel '{name}'"));
        }
    }
    let key = obj
        .get("key")
        .and_then(Json::as_str)
        .ok_or_else(|| "key ist keine Zeichenkette".to_string())?;
    // Formprüfung zuerst: damit kann ein Key nie Log-Injection tragen.
    crate::i18n::check_key_name(key).map_err(|e| e.to_string())?;
    let catalog = catalog.ok_or_else(|| {
        "i18n-Key-Resolver inaktiv (I18N_ROOT leer) — key-Form nicht nutzbar".to_string()
    })?;
    if !catalog.has(key) {
        return Err(format!("unbekannter i18n-Key '{key}'"));
    }
    let args = catalog
        .normalize_args(key, obj.get("args"))
        .map_err(|e| e.to_string())?;
    Ok(Notice::Key {
        key: key.to_string(),
        args,
    })
}

/// Rohtext-Bereinigung (§24.4): Längengrenze vor der Kürzung, Zeilenumbrüche
/// und Tab → Leerzeichen (Chat ist einzeilig), übrige Steuerzeichen entfallen;
/// danach dieselbe Chat-Truncation wie Spielertext.
fn validated_notice_text(raw: &str) -> Result<String, String> {
    if raw.len() > NOTICE_MAX_BYTES {
        return Err(format!(
            "text ist {} Bytes (max. {NOTICE_MAX_BYTES})",
            raw.len()
        ));
    }
    let cleaned: String = raw
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        return Err("text ist leer".to_string());
    }
    let limited = crate::world::truncate_chat(&cleaned);
    if limited.is_empty() {
        return Err("text bleibt nach Kürzung leer".to_string());
    }
    Ok(limited)
}

/// Kompakte, einzeilige Payload-Darstellung für Logs (gekürzt, keine
/// Steuerzeichen — Log-Injection verhindern).
fn compact_payload(payload: &Json) -> String {
    let raw = payload.to_string();
    let one_line: String = raw.chars().filter(|c| !c.is_control()).take(200).collect();
    one_line
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    /// Kleiner Quest-Skript-Text: Definition (Datenlader-kompatibel) UND
    /// Verhaltens-Handler als Environment-Funktion (§24.2, eine Datei).
    fn quest_script(quest_id: &str) -> String {
        format!(
            r#"quest = {{ id = "{q}", title_key = "quest.{q}.title",
    description_key = "quest.{q}.description", giver = "npc_a",
    objectives = {{ {{ id = "o1", type = "kill", target = "wolf", required = 2 }} }},
}}
function quest_completed(ctx)
    if ctx.quest_id ~= "{q}" then return end
    andora.request("notice", {{ text = "Geschafft: {q}." }})
end
function quest_accepted(ctx)
    if ctx.quest_id ~= "{q}" then return end
    andora.emit("accepted_seen", {{ quest = ctx.quest_id }})
end
return quest
"#,
            q = quest_id
        )
    }

    fn content_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "andora-lua-service-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("quests")).unwrap();
        dir
    }

    fn pool_of(base: usize) -> PoolConfig {
        PoolConfig {
            base_count: base,
            normal_reserved: 1.min(base),
            max_count: base,
            inbox_capacity: 8,
        }
    }

    /// Wartet (begrenzt) darauf, dass mindestens `want` ausführbare Requests
    /// eingetroffen sind; gibt alles bis zum Budget Gefundene zurück.
    fn await_requests(handle: &ScriptHandle, want: usize) -> Vec<DeliveredRequest> {
        await_requests_where(handle, want, |d| matches!(d.request, RealmRequest::Request { .. }))
    }

    /// Wie `await_requests`, zählt aber Meldungen jeden Typs (auch `emit`).
    fn await_requests_len(handle: &ScriptHandle, want: usize) -> Vec<DeliveredRequest> {
        await_requests_where(handle, want, |_| true)
    }

    fn await_requests_where(
        handle: &ScriptHandle,
        want: usize,
        counts: impl Fn(&DeliveredRequest) -> bool,
    ) -> Vec<DeliveredRequest> {
        let deadline = std::time::Instant::now() + Duration::from_millis(3000);
        let mut got = Vec::new();
        while std::time::Instant::now() < deadline {
            got.extend(handle.take_requests());
            if got.iter().filter(|d| counts(d)).count() >= want {
                return got;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        got
    }

    fn player_with_sink(
        world: &mut World,
        pid: &str,
    ) -> tokio::sync::mpsc::UnboundedReceiver<String> {
        let (ptx, prx) = unbounded_channel();
        world.players.insert(
            pid.into(),
            crate::world::Player {
                id: pid.into(),
                name: pid.into(),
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
        prx
    }

    fn notice(text: &str, player: Option<&str>) -> DeliveredRequest {
        let mut context = ScriptContext::new();
        context.player_id = player.map(str::to_string);
        DeliveredRequest {
            context,
            request: RealmRequest::Request {
                action: ACTION_NOTICE.into(),
                params: json!({"text": text}),
            },
        }
    }

    /// §24 Kaskade end-to-end (ohne DB): Event → Service-Thread → Handler →
    /// `notice`-Request → Realm-Ausführung → CHAT-Frame beim Kontextspieler.
    #[test]
    fn cascade_quest_event_delivers_notice_to_context_player() {
        let root = content_dir("e2e");
        std::fs::write(root.join("quests/tc_q_wolves.lua"), quest_script("tc_q_wolves"))
            .unwrap();
        let handle = start(ServiceOptions {
            content_root: root.clone(),
            realm_id: 7,
            pool: pool_of(1),
            channel_capacity: 16,
            event_queue_capacity: 16,
            request_queue_capacity: 16,
        })
        .unwrap();

        // Nicht-passendes Quest-Event: Handler filtert per ctx -> keine Request.
        let other = ScriptContext {
            player_id: Some("7".into()),
            quest_id: Some("andere_quest".into()),
            ..Default::default()
        };
        handle.notify(LuaWork::new(
            QueueClass::Droppable,
            ScriptEvent::new(EVENT_QUEST_COMPLETED, other),
        ));
        std::thread::sleep(Duration::from_millis(120));
        assert!(handle
            .take_requests()
            .iter()
            .all(|d| matches!(d.request, RealmRequest::Emit { .. })),
            "fremde Quest darf keinen Request auslösen");

        // Passendes Event: notice mit dem EVENT-Kontext als Empfänger.
        let ctx = ScriptContext {
            player_id: Some("7".into()),
            quest_id: Some("tc_q_wolves".into()),
            ..Default::default()
        };
        assert!(handle.notify(LuaWork::new(
            QueueClass::Droppable,
            ScriptEvent::new(EVENT_QUEST_COMPLETED, ctx),
        )));
        let got = await_requests(&handle, 1);
        let req = got
            .iter()
            .find(|d| matches!(d.request, RealmRequest::Request { .. }))
            .expect("notice-Request kommt aus der Kaskade zurück");
        assert_eq!(req.context.player_id.as_deref(), Some("7"));

        let mut world = World::new();
        let mut prx = player_with_sink(&mut world, "7");
        let stats = execute_delivered(&mut world, std::slice::from_ref(req), 7, &handle.counters);
        assert_eq!(stats.notices, 1);
        let frame = prx.try_recv().expect("CHAT-Frame beim Spieler");
        let f: serde_json::Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(f["type"].as_i64(), Some(s2c::CHAT));
        assert_eq!(f["data"]["from"].as_str(), Some("system"));
        assert_eq!(f["data"]["channel"].as_str(), Some("system"));
        assert_eq!(f["data"]["text"].as_str(), Some("Geschafft: tc_q_wolves."));

        // Emit (quest_accepted) führt NUR zu Log, nie zu Frame/Aktion.
        handle.notify(LuaWork::new(
            QueueClass::Droppable,
            ScriptEvent::new(
                EVENT_QUEST_ACCEPTED,
                ScriptContext {
                    player_id: Some("7".into()),
                    quest_id: Some("tc_q_wolves".into()),
                    ..Default::default()
                },
            ),
        ));
        let accepted = await_requests_len(&handle, 1);
        assert!(accepted.iter().all(|d| matches!(d.request, RealmRequest::Emit { .. })));
        let mut world2 = World::new();
        let mut prx2 = player_with_sink(&mut world2, "7");
        let stats = execute_delivered(&mut world2, &accepted, 7, &handle.counters);
        assert_eq!(stats.notices, 0);
        assert!(prx2.try_recv().is_err());

        handle.shutdown();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// §24.4: Empfänger ist ausschließlich der Event-Kontext. Ein Pid-Feld im
    /// Payload ist ein Formverstoß (Params exakt `{text}`) — Ablehnung, kein
    /// Frame beim falschen Spieler.
    #[test]
    fn notice_recipient_never_comes_from_payload() {
        let counters = ScriptCounters::default();
        let mut world = World::new();
        let mut victim = player_with_sink(&mut world, "9");
        let mut context = ScriptContext::new();
        context.player_id = Some("7".into()); // 7 ist NICHT online
        let forged = DeliveredRequest {
            context,
            request: RealmRequest::Request {
                action: ACTION_NOTICE.into(),
                params: json!({"text": "hallo", "player_id": "9"}),
            },
        };
        let stats = execute_delivered(&mut world, &[forged], 1, &counters);
        assert_eq!(stats.rejected, 1);
        assert_eq!(stats.notices, 0);
        assert!(victim.try_recv().is_err(), "fremder Spieler erhält nie eine notice");
    }

    /// §24.4: Kontext ohne Spieler lehnt ab; unbekanntes Emit bleibt Log,
    /// unbekannte Request-Aktion wird abgelehnt.
    #[test]
    fn notice_requires_context_and_action_allowlist_is_closed() {
        let counters = ScriptCounters::default();
        let mut world = World::new();
        let mut rx = player_with_sink(&mut world, "7");
        let stats = execute_delivered(
            &mut world,
            &[
                notice("ohne kontext", None),
                DeliveredRequest {
                    context: ScriptContext {
                        player_id: Some("7".into()),
                        ..Default::default()
                    },
                    request: RealmRequest::Request {
                        action: "grant_exp".into(),
                        params: json!({"amount": 9999}),
                    },
                },
                DeliveredRequest {
                    context: ScriptContext::new(),
                    request: RealmRequest::Emit {
                        name: "quest_progress".into(),
                        payload: json!({"q": 1}),
                    },
                },
            ],
            1,
            &counters,
        );
        assert_eq!(stats.rejected, 2, "nur notice ist freigegeben");
        assert_eq!(stats.emits, 1, "emit = Log ohne Ausführung");
        assert_eq!(stats.notices, 0);
        assert!(rx.try_recv().is_err());
    }

    /// §24.4: Steuerzeichen werden entfernt, Leertext lehnt ab, Rohtext über
    /// 512 Bytes lehnt ab; online/offline unterscheiden sauber.
    #[test]
    fn notice_text_is_sanitized_and_offline_dropped() {
        let counters = ScriptCounters::default();
        let mut world = World::new();
        let mut rx = player_with_sink(&mut world, "7");

        let stats = execute_delivered(
            &mut world,
            &[
                // Zeilenumbrüche/Tab werden zu Leerzeichen, Ränder trimmed.
                notice("  zeile\nmit\nbrüchen  ", Some("7")),
                // Eingebettete Steuerzeichen entfallen; der Text bleibt gültig.
                notice("sauber\u{0}bleibt", Some("7")),
                // Nur Steuerzeichen = Leertext -> Formverstoß.
                notice("\u{0}\u{1}\u{7}", Some("7")),
                notice(&"x".repeat(NOTICE_MAX_BYTES + 1), Some("7")),
                notice("offline-ziel", Some("404")),
            ],
            1,
            &counters,
        );
        assert_eq!(stats.notices, 2, "bereinigte Texte werden gesendet");
        assert_eq!(stats.offline, 1, "offline verworfen, Zähler");
        assert_eq!(stats.rejected, 2);
        assert_eq!(counters.notices_offline.load(Ordering::Relaxed), 1);
        let frame = prx_frame(&mut rx);
        // Der gesendete Text enthält keine Steuerzeichen mehr (Zeilenumbrüche
        // werden zu Leerzeichen, nie zu Frame-Inhalten mit \n).
        let text = frame["data"]["text"].as_str().unwrap();
        assert!(text.chars().all(|c| !c.is_control()));
        assert!(text.contains("zeile") && text.contains("brüchen"));
        assert_eq!(prx_frame(&mut rx)["data"]["text"].as_str(), Some("sauberbleibt"));
    }

    fn prx_frame(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
    ) -> serde_json::Value {
        serde_json::from_str(&rx.try_recv().expect("Frame")).unwrap()
    }

    /// §24.1/§24.3: voller Einspeisekanal verwirft (Droppable), Zähler steigt,
    /// der Aufrufer blockiert NICHT und das notify liefert `false`.
    #[test]
    fn overflow_drops_without_blocking_and_counts() {
        let root = content_dir("overflow");
        let handle = start(ServiceOptions {
            content_root: root.clone(),
            realm_id: 1,
            pool: pool_of(1),
            channel_capacity: 1,
            event_queue_capacity: 1,
            request_queue_capacity: 4,
        })
        .unwrap();
        // Ein Event besetzt den Kanal (Service-Thread schläft max. 20 ms-Ticks);
        // weitere notify Aufrufe müssen sofort mit false zurückkehren.
        let ctx = ScriptContext {
            player_id: Some("7".into()),
            quest_id: Some("x".into()),
            ..Default::default()
        };
        let mut dropped = 0usize;
        for _ in 0..8 {
            if !handle.notify(LuaWork::new(
                QueueClass::Droppable,
                ScriptEvent::new(EVENT_QUEST_COMPLETED, ctx.clone()),
            )) {
                dropped += 1;
            }
        }
        assert!(dropped > 0, "Kanalgröße 1 muss Verwürfe erzeugen");
        assert!(handle.counters.dropped_events.load(Ordering::Relaxed) > 0);
        handle.shutdown();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// §24.2 Fehlerisolation: ein fehlerhaftes Skript überspringt nur sich
    /// selbst (Syntaxfehler beim Pool-Aufbau), die übrigen laufen.
    #[test]
    fn broken_script_isolated_others_still_run() {
        let root = content_dir("isolation");
        std::fs::write(
            root.join("quests/broken.lua"),
            "quest = { id = 'x', THIS IS NOT LUA",
        )
        .unwrap();
        std::fs::write(root.join("quests/good.lua"), quest_script("tc_q_ore")).unwrap();
        let handle = start(ServiceOptions {
            content_root: root.clone(),
            realm_id: 1,
            pool: pool_of(1),
            channel_capacity: 8,
            event_queue_capacity: 8,
            request_queue_capacity: 8,
        })
        .unwrap();
        handle.notify(LuaWork::new(
            QueueClass::Droppable,
            ScriptEvent::new(
                EVENT_QUEST_COMPLETED,
                ScriptContext {
                    player_id: Some("7".into()),
                    quest_id: Some("tc_q_ore".into()),
                    ..Default::default()
                },
            ),
        ));
        let got = await_requests(&handle, 1);
        assert!(got
            .iter()
            .any(|d| matches!(&d.request, RealmRequest::Request { action, .. }
                if action == ACTION_NOTICE)));
        handle.shutdown();
        std::fs::remove_dir_all(root).unwrap();
    }

    /// §24.2: eine Datei ist Definition UND Verhalten — der Datenlader muss
    /// die `quest`-Tabelle weiterhin sauber konvertieren (Funktionen stehen im
    /// Environment, nicht in der Tabelle).
    #[test]
    fn definition_and_behavior_share_one_file_for_loader() {
        let root = content_dir("dual");
        std::fs::write(root.join("quests/tc_q_ore.lua"), quest_script("tc_q_ore")).unwrap();
        let files =
            super::super::script::scan_script_files(&root, ScriptDomain::Quest).unwrap();
        let mut manager = super::super::runtime::ScriptManager::new().unwrap();
        let (_, json) = manager
            .eval_data(
                ScriptDomain::Quest,
                ScriptSource::File {
                    name: files[0].name.clone(),
                    path: files[0].path.clone(),
                },
            )
            .expect("Definitions-Lader akzeptiert Verhaltensteil");
        assert_eq!(json["id"].as_str(), Some("tc_q_ore"));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// §24.1: Shutdown beendet den Service-Thread innerhalb des Budgets.
    #[test]
    fn shutdown_joins_thread() {
        let root = content_dir("shutdown");
        let handle = start(ServiceOptions {
            content_root: root.clone(),
            realm_id: 1,
            pool: pool_of(1),
            channel_capacity: 4,
            event_queue_capacity: 4,
            request_queue_capacity: 4,
        })
        .unwrap();
        handle.shutdown();
        let t = handle.worker.lock().unwrap();
        assert!(t.is_none(), "Thread-Handle nach shutdown genommen (beendet)");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// §24.4: Leertext/Typ-Fehler der Params lehnen ab, ohne den Tick zu stören.
    #[test]
    fn notice_param_shapes_rejected() {
        let counters = ScriptCounters::default();
        let mut world = World::new();
        let _rx = player_with_sink(&mut world, "7");
        let mut ctx = ScriptContext::new();
        ctx.player_id = Some("7".into());
        for bad in [
            json!({}),
            json!({"text": 42}),
            json!({"text": "ok", "extra": true}),
            json!("nur string"),
        ] {
            let req = DeliveredRequest {
                context: ctx.clone(),
                request: RealmRequest::Request {
                    action: ACTION_NOTICE.into(),
                    params: bad.clone(),
                },
            };
            let stats = execute_delivered(&mut world, std::slice::from_ref(&req), 1, &counters);
            assert_eq!(stats.rejected, 1, "Formverstoß: {bad}");
        }
    }

    /// §24.2/§24.4 an den **echten** versionierten Content-Skripten des Repos:
    /// `content/quests/*.lua` laden in der Kaskade, ihre Handler filtern nach
    /// `ctx.quest_id` und liefern genau eine `notice` je passendem Event — und
    /// dieselbe Datei bleibt für den Quest-Datenlader gültig.
    #[test]
    fn shipped_content_scripts_drive_the_cascade() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../content");
        let files = super::super::script::scan_script_files(&root, ScriptDomain::Quest)
            .expect("Content-Ordner lesbar");
        assert_eq!(
            files.len(),
            3,
            "erwartet die drei versionierten Testquests, fand: {:?}",
            files.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        let handle = start(ServiceOptions {
            content_root: root.clone(),
            realm_id: 1,
            pool: pool_of(1),
            channel_capacity: 16,
            event_queue_capacity: 16,
            request_queue_capacity: 16,
        })
        .expect("Kaskade mit echtem Content startbar");

        let mut world = World::new();
        let mut rx = player_with_sink(&mut world, "7");
        // Jedes Event genau einmal, mit dem Quest-Bezug der Datei.
        for name in ["tc_q_wolves", "tc_q_hides", "tc_q_ore"] {
            for event in QUEST_EVENTS {
                let _ = handle.take_requests(); // sauberer Ausgang pro Fall
                handle.notify(LuaWork::new(
                    QueueClass::Droppable,
                    ScriptEvent::new(
                        event,
                        ScriptContext {
                            player_id: Some("7".into()),
                            quest_id: Some(name.into()),
                            ..Default::default()
                        },
                    ),
                ));
                let got = await_requests(&handle, 1);
                let requests: Vec<&DeliveredRequest> = got
                    .iter()
                    .filter(|d| matches!(d.request, RealmRequest::Request { .. }))
                    .collect();
                assert_eq!(
                    requests.len(),
                    1,
                    "{name}/{event}: genau eine notice (nicht {requests:?})"
                );
                let stats = consume_all(&handle, &mut world, &requests);
                assert_eq!(stats.notices, 1, "{name}/{event}: notice ausführbar");
                let text = prx_frame(&mut rx)["data"]["text"].as_str().unwrap().to_string();
                assert!(!text.is_empty() && text.chars().all(|c| !c.is_control()));
            }
        }
        // Ein Event ohne Quest-Bezug (fremde Quest) erzeugt keinen Request.
        handle.notify(LuaWork::new(
            QueueClass::Droppable,
            ScriptEvent::new(
                EVENT_QUEST_COMPLETED,
                ScriptContext {
                    player_id: Some("7".into()),
                    quest_id: Some("fremde_quest".into()),
                    ..Default::default()
                },
            ),
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert!(handle
            .take_requests()
            .iter()
            .all(|d| matches!(d.request, RealmRequest::Emit { .. })));
        assert!(rx.try_recv().is_err(), "fremde Quest sendet nichts");

        handle.shutdown();
    }

    /// Führt abgeholte Requests aus (Realm-id 1, Zähler des Handles).
    fn consume_all(handle: &ScriptHandle, world: &mut World, requests: &[&DeliveredRequest]) -> Executed {
        let owned: Vec<DeliveredRequest> = requests.iter().map(|d| (**d).clone()).collect();
        execute_delivered(world, &owned, 1, &handle.counters)
    }

    // --- i18n-Key-Zweig der `notice`-Aktion (Nr. 37, i18n/README.md) ---

    /// Katalog aus einer Mustermaster (nur `en.json` ist maßgeblich).
    fn catalog_from(master: &str) -> crate::i18n::Catalog {
        let dir = std::env::temp_dir().join(format!(
            "pimmo-i18n-service-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("en.json"), master).unwrap();
        let catalog = crate::i18n::Catalog::load(&dir).expect("Mustermaster lädt");
        std::fs::remove_dir_all(dir).unwrap();
        catalog
    }

    fn request_with(params: Json, player: Option<&str>) -> DeliveredRequest {
        let mut context = ScriptContext::new();
        context.player_id = player.map(str::to_string);
        DeliveredRequest {
            context,
            request: RealmRequest::Request {
                action: ACTION_NOTICE.into(),
                params,
            },
        }
    }

    fn run(params: Json, catalog: Option<&crate::i18n::Catalog>) -> (Executed, Option<Json>) {
        let mut world = World::new();
        let mut prx = player_with_sink(&mut world, "7");
        let counters = ScriptCounters::default();
        let stats = execute_delivered_with(
            &mut world,
            &[request_with(params, Some("7"))],
            1,
            &counters,
            catalog,
        );
        (
            stats,
            prx.try_recv()
                .ok()
                .and_then(|f| serde_json::from_str(&f).ok()),
        )
    }

    /// Nr. 37: Der Key-Zweig sendet **Key und Argumente**, nie einen Text — die
    /// Übersetzung ist Sache des Clients (`i18n/README.md`).
    #[test]
    fn localized_notice_sends_key_and_args_never_text() {
        let catalog = catalog_with_placeholders();
        let (stats, frame) = run(
            json!({"key": "quest.accepted", "args": {"name": "Wölfe"}}),
            Some(&catalog),
        );
        assert_eq!(stats.notices, 1);
        assert_eq!(stats.notices_localized, 1);
        assert_eq!(stats.rejected, 0);
        let data = frame.expect("Frame gesendet")["data"].clone();
        assert_eq!(data["from"].as_str(), Some("system"));
        assert_eq!(data["channel"].as_str(), Some("system"));
        assert_eq!(data["key"].as_str(), Some("quest.accepted"));
        assert_eq!(data["args"]["name"].as_str(), Some("Wölfe"));
        assert!(data.get("text").is_none(), "Key-Zweig trägt nie Rohtext");
    }

    /// Ein Platzhalter-Text ohne args und ein Text mit args unterscheiden sich;
    /// args werden zu Strings normalisiert (Zahlen inklusive), damit der Client
    /// nicht den JSON-Typ raten muss.
    #[test]
    fn localized_notice_normalizes_args_to_strings() {
        let catalog = catalog_with_placeholders();
        let (_, frame) = run(
            json!({"key": "quest.reward", "args": {"idia": 25, "exp": 10}}),
            Some(&catalog),
        );
        let data = frame.expect("Frame gesendet")["data"].clone();
        assert_eq!(data["args"]["idia"], json!("25"));
        assert_eq!(data["args"]["exp"], json!("10"));
        // Key ohne Platzhalter: kein args-Feld im Frame.
        let (_, frame) = run(json!({"key": "quest.plain"}), Some(&catalog));
        let data = frame.expect("Frame gesendet")["data"].clone();
        assert!(data.get("args").is_none(), "leere args werden weggelassen");
    }

    /// Ohne geladenen Katalog ist der Key-Weg nicht benutzbar (Ablehnung statt
    /// Raten); ein fremder Key sowieso.
    #[test]
    fn localized_notice_needs_catalog_and_known_key() {
        let catalog = catalog_with_placeholders();
        let (stats, frame) = run(json!({"key": "quest.plain"}), None);
        assert_eq!(stats.rejected, 1, "Resolver inaktiv -> Ablehnung");
        assert_eq!(stats.notices, 0);
        assert!(frame.is_none());
        for key in ["quest.fremd", "de", ""] {
            let (stats, frame) = run(json!({"key": key}), Some(&catalog));
            assert_eq!(stats.rejected, 1, "unbekannter/leerer Key: {key}");
            assert!(frame.is_none());
        }
    }

    /// Args müssen genau die Platzhalter des Mastertextes abdecken; Werte mit
    /// Steuerzeichen, Klammern oder Überlänge lehnen ab (kein halb aufgelöster
    /// Text beim Spieler, keine Frame-Injection).
    #[test]
    fn localized_notice_args_must_match_master_placeholders() {
        let catalog = catalog_with_placeholders();
        for bad in [
            json!({"key": "quest.accepted"}),
            json!({"key": "quest.accepted", "args": {}}),
            json!({"key": "quest.accepted", "args": {"name": "x", "extra": "y"}}),
            json!({"key": "quest.accepted", "args": {"name": "a\nb"}}),
            json!({"key": "quest.accepted", "args": {"name": "{name}"}}),
            json!({"key": "quest.accepted", "args": {"name": "x".repeat(65)}}),
            json!({"key": "quest.accepted", "args": "Wölfe"}),
            json!({"key": "quest.accepted", "args": {"name": ["a"]}}),
            json!({"key": "quest.plain", "args": {"name": "x"}}),
        ] {
            let (stats, frame) = run(bad.clone(), Some(&catalog));
            assert_eq!(stats.rejected, 1, "Formverstoß erwartet: {bad}");
            assert!(frame.is_none(), "verwerflicher Key darf keinen Frame haben");
        }
    }

    /// Die beiden Formen schließen sich aus: `text` und `key` zusammen, oder
    /// keine von beiden, ist ein Formverstoß. Ein Spielerkennung im Payload
    /// ebenfalls (der Empfänger kommt nur aus dem Event-Kontext).
    #[test]
    fn notice_forms_are_exclusive() {
        let catalog = catalog_with_placeholders();
        for bad in [
            json!({"text": "hallo", "key": "quest.plain"}),
            json!({}),
            json!({"pid": "9", "key": "quest.plain"}),
            json!({"text": "hallo", "pid": "9"}),
            json!("text statt objekt"),
        ] {
            let (stats, frame) = run(bad.clone(), Some(&catalog));
            assert_eq!(stats.rejected, 1, "erwartet abgelehnt: {bad}");
            assert!(frame.is_none());
        }
    }

    /// Offline-Spieler: verworfen mit Zähler, auch beim Key-Zweig (kein
    /// Nachtrag, keine Queue).
    #[test]
    fn localized_notice_to_offline_player_is_dropped() {
        let catalog = catalog_with_placeholders();
        let mut world = World::new();
        let counters = ScriptCounters::default();
        let stats = execute_delivered_with(
            &mut world,
            &[request_with(
                json!({"key": "quest.plain"}),
                Some("unbekannter-spieler"),
            )],
            1,
            &counters,
            Some(&catalog),
        );
        assert_eq!(stats.offline, 1);
        assert_eq!(stats.notices, 0);
        assert_eq!(counters.notices_offline.load(Ordering::Relaxed), 1);
    }

    /// Der echte Repo-Master funktioniert mit dem echten Bestand (kein
    /// Musterkatalog-Beweis): ein vorhandener Key mit Platzhalter geht, ein
    /// erfundener nicht.
    #[test]
    fn localized_notice_works_with_repository_master() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../i18n");
        let catalog = crate::i18n::Catalog::load(&root).expect("Repo-Master lädt");
        let (stats, frame) = run(
            json!({"key": "raid_started", "args": {"name": "Frostzahn"}}),
            Some(&catalog),
        );
        assert_eq!(stats.notices, 1);
        assert_eq!(
            frame.expect("Frame gesendet")["data"]["args"]["name"].as_str(),
            Some("Frostzahn")
        );
        let (stats, _) = run(json!({"key": "raid_started"}), Some(&catalog));
        assert_eq!(stats.rejected, 1, "fehlendes {{name}} lehnt ab");
    }

    /// Mustermaster für die Key-Prüfungen (Platzhalter, reiner Text, Zahl-Args).
    fn catalog_with_placeholders() -> crate::i18n::Catalog {
        catalog_from(
            r#"{"quest.accepted":"Quest {name} accepted","quest.plain":"Plain line","quest.reward":"{exp} EXP, {idia} Idia"}"#,
        )
    }
}
