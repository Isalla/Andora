// net — WebSocket-Server + Message-Dispatcher (Port von src/realm net.ts).
// Drahtformat {seq, type, data} als JSON. Ungültiges JSON wird ignoriert
// (kein Crash). Unbekannte Typen werden geloggt. Disconnect: Parental-
// State abräumen, Position speichern, DESPAWN-Broadcast, Registry putzen.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use futures_util::{SinkExt, Stream, StreamExt};
use sqlx::{MySql, Pool};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{self, Message};

use crate::auth_api::AuthApi;
use crate::config::Config;
use crate::db;
use crate::group::SharedGroups;
use crate::handlers::{self, Ctx};
use crate::parental::{self, SharedParental};

// ---- Begrenzter Retry für den direkten `logout_at`-Write ----
// Norm: docs/Player_Persistenz.md §11 (Disconnect) und §30 (Shutdown),
// docs/Security.md `P-27`. Der Write ist der EINZIGE Ort, an dem ein
// Logout-Zeitpunkt entsteht (Spool/Recovery schreiben ihn nicht, und
// `mark_dirty` ist ausdrücklich kein Retry dafür). Alle Werte sind im
// Dokument festgelegt; sie werden hier nicht nachjustiert.

/// Zahl der Gesamtversuche einschließlich des Erstversuchs.
pub(crate) const LOGOUT_MAX_ATTEMPTS: u32 = 3;
/// Obergrenze für **einen** DB-Schreibvorgang. Der Produktionspool setzt
/// keinen eigenen `acquire_timeout`, es gilt der sqlx-Default von 30 s
/// (`db.rs:78`); ohne diese Grenze würde ein Versuch den Login am
/// per-player-Gate unerträglich lange blockieren.
pub(crate) const LOGOUT_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Gesamtbudget des Disconnect-Retryblocks. Begrenzt die **vollständige**
/// Operation (alle Wartezeiten plus alle Schreibversuche), nicht nur einzelne
/// Aufrufe.
pub(crate) const LOGOUT_RETRY_BUDGET: Duration = Duration::from_secs(5);
/// Wartezeiten zwischen den Versuchen (Index = Versuchsnummern minus 1).
pub(crate) const LOGOUT_RETRY_WAITS: [Duration; 2] =
    [Duration::from_millis(200), Duration::from_millis(400)];
/// Globales Budget der direkten `logout_at`-Phase beim Graceful Shutdown
/// (docs/Player_Persistenz.md §30). Gilt für **alle** Charaktere zusammen.
pub(crate) const SHUTDOWN_LOGOUT_BUDGET: Duration = Duration::from_secs(30);

/// Plan eines begrenzten Retry-Blocks. Als eigener Typ, damit die
/// Festlegungen an einer Stelle stehen und Tests mit eigenen Werten laufen
/// können, ohne die Produktionswerte zu verändern.
#[derive(Clone, Copy)]
pub(crate) struct LogoutRetryPlan {
    pub max_attempts: u32,
    pub write_timeout: Duration,
    pub waits: &'static [Duration],
    pub budget: Duration,
}

/// Kürzt einen Retry-Plan auf das **verbleibende** globale Budget.
///
/// `None` bedeutet: die Deadline ist abgelaufen, es darf kein weiterer
/// `logout_at`-Write gestartet werden. Sonst werden Gesamtbudget und
/// Einzel-Timeout auf das Restbudget gekürzt, damit ein bereits gestarteter
/// Write **niemals** über die harte Shutdown-Deadline hinausläuft.
/// Reine Funktion, damit die Kürzung ohne echte Wartezeit prüfbar ist.
pub(crate) fn plan_within_budget(
    plan: LogoutRetryPlan,
    remaining: Duration,
) -> Option<LogoutRetryPlan> {
    if remaining.is_zero() {
        return None;
    }
    Some(LogoutRetryPlan {
        max_attempts: plan.max_attempts,
        write_timeout: plan.write_timeout.min(remaining),
        waits: plan.waits,
        budget: plan.budget.min(remaining),
    })
}

/// Produktionsplan: drei Versuche, 2 s je Write, 200/400 ms Wartezeit,
/// 5 s Gesamtbudget (Disconnect).
pub(crate) const LOGOUT_RETRY_PLAN: LogoutRetryPlan = LogoutRetryPlan {
    max_attempts: LOGOUT_MAX_ATTEMPTS,
    write_timeout: LOGOUT_WRITE_TIMEOUT,
    waits: &LOGOUT_RETRY_WAITS,
    budget: LOGOUT_RETRY_BUDGET,
};

/// Fehlerklasse des direkten `logout_at`-Writes. Es werden ausschließlich
/// diese beiden Klassen unterschieden und **niemals** die rohe DB-Meldung
/// geloggt: sie kann Verbindungs- oder Zugangsdaten enthalten.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LogoutErrorClass {
    /// Der Schreibvorgang hat das Zeitlimit überschritten.
    Timeout,
    /// Der Schreibvorgang wurde mit einem Fehler abgeschlossen.
    WriteError,
}

impl LogoutErrorClass {
    fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::WriteError => "write_error",
        }
    }
}

/// Auslöser des Retry-Blocks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LogoutContext {
    Disconnect,
    Shutdown,
}

impl LogoutContext {
    fn as_str(self) -> &'static str {
        match self {
            Self::Disconnect => "disconnect",
            Self::Shutdown => "shutdown",
        }
    }
}

/// Sanitisiertes, strukturiertes Logformat für den `logout_at`-Write.
///
/// Erlaubt sind ausschließlich `event`, `char_id`, `attempt`, `max_attempts`,
/// `context` und `error_class`. Bewusst **nicht** enthalten: Session-ID,
/// Handoff- oder andere Tokens, Passwort, Roh-IP, `conn_id`, Datenbank-URL und
/// die rohe DB-Fehlermeldung.
pub(crate) fn logout_log_line(
    event: &str,
    char_id: &str,
    attempt: u32,
    context: LogoutContext,
    class: LogoutErrorClass,
) -> String {
    format!(
        "{event} char_id={char_id} attempt={attempt} max_attempts={} context={} error_class={}",
        LOGOUT_MAX_ATTEMPTS,
        context.as_str(),
        class.as_str()
    )
}

/// Ergebnis eines begrenzten `logout_at`-Retry-Blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LogoutRetry {
    /// Der Write ist erfolgreich geschrieben.
    pub ok: bool,
    /// Ausgeführte Versuche (Erstversuch = 1).
    pub attempts: u32,
    /// Mindestens ein Wiederholungsversuch war nötig.
    pub retried: bool,
    /// Fehlerklasse des letzten Fehlversuchs; `None` bei Erfolg.
    pub class: Option<LogoutErrorClass>,
    /// Das Gesamtbudget wurde erschöpft, bevor alle Versuche liefen.
    pub budget_exhausted: bool,
}

/// Wartefunktion zwischen zwei Versuchen. Produktion: `tokio::time::sleep`.
/// Tests: sofortiges Zurückkehren (es gibt keine pausierte Tokio-Zeit im
/// Projekt, siehe Testmodul).
type LogoutWait<'a> = &'a (dyn Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync);

/// Führt den direkten `logout_at`-Write mit begrenztem Retry aus.
///
/// Invarianten:
/// * `logout_at` wird **nicht** neu bestimmt; jeder Versuch verwendet exakt
///   denselben Wert.
/// * Das Gesamtbudget begrenzt die vollständige Operation: ein neuer Versuch
///   startet nur, wenn die bereits verstrichene Zeit zuzüglich des
///   Write-Zeitlimits noch in das Budget passt. Da jeder Versuch zusätzlich
///   auf `write_timeout` begrenzt ist, kann die Operation das Budget nicht
///   überschreiten.
/// * Die rohe Fehlermeldung des Writes wird **nicht** in das strukturierte Log
///   übernommen; sie verlässt den Block nicht.
pub(crate) async fn write_logout_with_retry(
    char_id: &str,
    write: &(dyn Fn(i64) -> BoxFuture<'static, Result<(), String>> + Send + Sync),
    logout_at: i64,
    context: LogoutContext,
    plan: LogoutRetryPlan,
    wait: LogoutWait<'_>,
) -> LogoutRetry {
    let started = Instant::now();
    let mut attempts: u32 = 0;
    loop {
        attempts += 1;
        let class = match tokio::time::timeout(plan.write_timeout, write(logout_at)).await {
            Ok(Ok(())) => {
                return LogoutRetry {
                    ok: true,
                    attempts,
                    retried: attempts > 1,
                    class: None,
                    budget_exhausted: false,
                }
            }
            // Die rohe Meldung wird bewusst verworfen und nur klassifiziert.
            Ok(Err(_)) => LogoutErrorClass::WriteError,
            Err(_elapsed) => LogoutErrorClass::Timeout,
        };
        // Ein weiterer Versuch startet nur, wenn er noch vollständig in das
        // Gesamtbudget passt.
        let max_reached = attempts >= plan.max_attempts;
        let wait_available = plan.waits.get((attempts - 1) as usize).is_some();
        let budget_left = started.elapsed() + plan.write_timeout <= plan.budget;
        if max_reached || !wait_available || !budget_left {
            return LogoutRetry {
                ok: false,
                attempts,
                retried: attempts > 1,
                class: Some(class),
                // `budget_exhausted` benennt **nur** das Budget als Auslöser,
                // nicht die maximale Versuchszahl.
                budget_exhausted: !budget_left,
            };
        }
        log::warn!(
            "{}",
            logout_log_line("logout_at_retry", char_id, attempts, context, class)
        );
        wait(plan.waits[(attempts - 1) as usize]).await;
    }
}

use crate::protocol::{c2s, Frame};
use crate::world::{close_conn, Shared};

/// Ergebnis der direkten Logoutphase beim Graceful Shutdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShutdownLogoutReport {
    /// Charaktere, für die mindestens ein Wiederholungsversuch nötig war.
    pub retried: u32,
    /// Charaktere, deren `logout_at` nach Versuchen und Budget **nicht**
    /// geschrieben werden konnte.
    pub failed: u32,
    /// Charaktere, für die wegen erschöpftem Budget **kein** DB-Versuch
    /// gestartet wurde.
    pub skipped: u32,
    /// Das globale Budget wurde erschöpft.
    pub budget_exhausted: bool,
    /// `P-26`: Charaktere, deren **aktueller** Zustand beim Shutdown nicht
    /// dauerhaft bestätigt gesichert wurde — der forcierte Spool-Save
    /// (`force = true`) ist fehlgeschlagen, es existiert daher weder ein
    /// bestätigter Spool-Batch **noch** ein anwendbarer DB-Transfer für
    /// diesen Zustand.
    ///
    /// Bewusst **getrennt** von `failed`/`skipped`: dort geht es um den
    /// direkten `logout_at`-Write, der nach `docs/Player_Persistenz.md` §23
    /// **nicht** Teil des Snapshots ist. Ein `logout_at`-Fehler bei
    /// erfolgreich gesichertem Snapshot ist deshalb **kein** ungesicherter
    /// Spielerzustand und wird hier nicht gezählt (kein Doppelzählen, keine
    /// Pauschalbehauptung).
    pub spool_failed: u32,
}

impl ShutdownLogoutReport {
    /// `P-26`: Wurde der aktuelle Zustand **mindestens eines** Charakters
    /// beim Shutdown nicht dauerhaft bestätigt gesichert?
    ///
    /// Maßgeblich ist ausschließlich `spool_failed`. Ein gescheiterter
    /// `logout_at`-Write (`failed`/`skipped`) ebenso wie ein gescheiterter
    /// finaler DB-Drain ändern diese Aussage **nicht**: der Snapshot liegt in
    /// diesen Fällen dauerhaft im Spool und wird bei der nächsten
    /// Start-Recovery angewendet (`docs/Player_Persistenz.md` §30/§41).
    pub(crate) fn snapshot_security_failed(&self) -> bool {
        self.spool_failed > 0
    }

    /// `P-26`: Abschlussentscheidung **nach** dem vollständigen Shutdown-
    /// Cleanup (finaler Drain, `pool.close()`).
    ///
    /// `None` = der aktuelle Zustand aller Charaktere ist dauerhaft bestätigt
    /// gesichert. `Some(_)` = mindestens ein aktueller Spielerzustand ist
    /// nicht bestätigt gesichert; der Text nennt ausschließlich die **Anzahl**
    /// und eine neutrale, stabile Fehlerklasse — **keine** Spielernamen und
    /// **keine** unbelegte Aussage darüber, woher ein älterer dauerhafter
    /// Stand stammt.
    pub(crate) fn snapshot_security_error(&self) -> Option<String> {
        if !self.snapshot_security_failed() {
            return None;
        }
        Some(format!(
            "graceful shutdown: {} Spielerzustände nicht dauerhaft gesichert (Fehlerklasse: durable_snapshot_unconfirmed)",
            self.spool_failed
        ))
    }
}

/// Direkte `logout_at`-Phase des Graceful Shutdowns
/// (docs/Player_Persistenz.md §30; docs/Security.md `P-27`).
///
/// Das Budget gilt **global für alle Charaktere**. Ist es erschöpft, startet für
/// die verbleibenden Charaktere kein weiterer DB-Aufruf; sie zählen als
/// `skipped`. Pro Charakter wird der Logout-Zeitpunkt einmal bestimmt und über
/// alle Versuche beibehalten.
///
/// Die Zähler des Abschlussberichts sind der maßgebliche Nachweis; rohe
/// DB-Fehlermeldungen gelangen nicht in die Ausgabe.
///
/// `P-26`: Zusätzlich wird je Charakter der forcierte Spool-Save gezählt
/// (`spool_failed`). Dieser Schritt läuft **vor** der Budget-/Skip-
/// Entscheidung und daher für **alle** gelisteten Charaktere; Budgetablauf,
/// `skipped` oder ein Timeout des Logout-Writes verhindern ihn nicht.
pub(crate) async fn shutdown_logout_phase(
    persist: &crate::spool::PersistRuntime,
    shared: &crate::world::Shared,
    online: &[String],
    plan: LogoutRetryPlan,
    budget: Duration,
    wait: LogoutWait<'_>,
    make_write: &dyn Fn(&str) -> DisconnectLogout,
) -> ShutdownLogoutReport {
    let deadline = Instant::now() + budget;
    let mut report = ShutdownLogoutReport {
        retried: 0,
        failed: 0,
        skipped: 0,
        budget_exhausted: false,
        spool_failed: 0,
    };
    for id in online {
        // (1) Deadline-Prüfung **zuerst**, noch vor jedem anderen Schritt: ist
        // die harte Deadline abgelaufen, startet für diesen Charakter **kein**
        // weiterer direkter `logout_at`-Write.
        let expired = deadline.saturating_duration_since(Instant::now()).is_zero();
        // (2) Der bestehende finale Spool-Save läuft unverändert für **alle**
        // Spieler weiter; seine Semantik wird nicht verändert — auch nicht für
        // Charaktere, deren direkter Logout-Write ausfällt. Er ist ein lokaler
        // Dateischreibvorgang **ohne DB-Zugriff**, steht aber außerhalb des
        // 30-S-Budgets und kann es daher rechnerisch überschreiten.
        //
        // `P-26`: Dieser Schritt liegt bewusst **vor** der Budget-/Skip-
        // Entscheidung weiter unten. Budgetablauf, `skipped` und ein Timeout
        // des Logout-Writes können deshalb den forcierten Save **nicht**
        // verhindern; jeder gelistete Charakter durchläuft ihn. Ein Fehler
        // bedeutet: der aktuelle Zustand dieses Charakters ist nicht dauerhaft
        // bestätigt gesichert (§41) und wird deshalb gezählt. Der bestehende
        // Fehlerlog je Charakter bleibt unverändert.
        if let Err(e) = persist.persist_player(shared, id, true).await {
            report.spool_failed += 1;
            log::error!("shutdown persist {id}: {e}");
        }
        // (3)+(4) Der Logout-Zeitpunkt wird **einmal** bestimmt und über alle
        // Versuche dieses Charakters beibehalten. Maßgeblich ist das **frisch**
        // gemessene Restbudget, weil `persist_player` Zeit benötigt; der Write
        // erhält es statt seines vollen Disconnect-Budgets. Damit kann ein
        // bereits gestarteter Write die harte Deadline nicht überschreiten.
        let remaining = deadline.saturating_duration_since(Instant::now());
        let capped = plan_within_budget(plan, remaining);
        let capped = match capped {
            Some(c) if !expired => c,
            _ => {
                report.skipped += 1;
                report.budget_exhausted = true;
                continue;
            }
        };
        let logout_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let write = make_write(id);
        let retry =
            write_logout_with_retry(id, &write, logout_at, LogoutContext::Shutdown, capped, wait)
                .await;
        if retry.retried {
            report.retried += 1;
        }
        if !retry.ok {
            report.failed += 1;
            log::error!(
                "{}",
                logout_log_line(
                    "logout_at_failed",
                    id,
                    retry.attempts,
                    LogoutContext::Shutdown,
                    retry.class.unwrap_or(LogoutErrorClass::WriteError),
                )
            );
        } else if retry.retried {
            log::info!(
                "{}",
                logout_log_line(
                    "logout_at_recovered",
                    id,
                    retry.attempts,
                    LogoutContext::Shutdown,
                    retry.class.unwrap_or(LogoutErrorClass::WriteError),
                )
            );
        }
    }
    report
}

/// Finaler Disconnect-Save (Stufe B, `force`) als Effekt. `Err` bedeutet:
/// Snapshot nicht durable geschrieben — der Player bleibt dann im RAM (§16).
type DisconnectFlush = Box<dyn FnOnce() -> BoxFuture<'static, Result<(), String>> + Send>;
/// `logout_at`-Write (docs/Player_Persistenz.md §11/§23) als Effekt.
/// Liefert das Ergebnis **durch**: der begrenzte Retry-Block in
/// `finish_owner` wertet es aus, die Closure selbst loggt nichts.
pub(crate) type DisconnectLogout =
    Box<dyn Fn(i64) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

static NEXT_CONN: AtomicU64 = AtomicU64::new(1);

#[allow(clippy::too_many_arguments)]
pub async fn serve(
    cfg: Arc<Config>,
    db: Pool<MySql>,
    auth: AuthApi,
    shared: Shared,
    parental: SharedParental,
    groups: SharedGroups,
    persist: Arc<crate::spool::PersistRuntime>,
    quest: Arc<crate::quest::QuestService>,
) -> Result<(), String> {
    let addrs = crate::config::bind_addrs(&cfg.ws_bind_host, cfg.ws_port)?;
    // Ability-Registry aus Content-Schicht laden (Migration 010).
    // Ein Ladefehler bricht den Start ab (kein halber Realm).
    let mut registry = crate::combat::ability::AbilityRegistry::new();
    let defs = db::load_ability_definitions(&db).await?;
    for row in defs {
        registry.register(crate::combat::ability::build_ability_def(&row));
    }
    log::info!("{} Ability-Definitionen geladen", registry.defs.len());
    // `P-18`: Das persistente Cooldown-Set aus der **tatsächlich** geladenen
    // Registry in den World übernehmen. Bewusst VOR dem Binden der Listener
    // (`bind_addrs`/`TcpListener::bind` weiter unten): damit kann noch kein
    // Kampf stattgefunden haben, für den das Set noch fehlen würde.
    {
        let mut world = shared.lock().await;
        world.persistent_cooldown_ids = registry.persistent_cooldown_ids();
    }
    let coordinator = Arc::new(crate::conversation::CoordinatorClient::live(&cfg.coordinator));
    let ctx = Arc::new(Ctx {
        cfg,
        db,
        auth,
        shared,
        parental,
        registry,
        groups,
        quest,
        coordinator,
        #[cfg(test)]
        quest_accept_store: None,
        quest_io_timeout: crate::npc_quest::QUEST_ACCEPT_IO_TIMEOUT,
        persist,
    });
    let mut listeners = Vec::with_capacity(addrs.len());
    for addr in &addrs {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| format!("websocket listen {addr}: {e}"))?;
        log::info!("websocket on {addr}");
        listeners.push(listener);
    }
    let mut tasks: Vec<tokio::task::JoinHandle<Result<(), String>>> =
        Vec::with_capacity(listeners.len());
    for listener in listeners {
        let ctx = ctx.clone();
        tasks.push(tokio::spawn(
            async move { accept_loop(listener, ctx).await },
        ));
    }
    // Erster Fehler beendet den Server; alle Listener-Tasks werden gestoppt.
    let (res, _, rest) = futures_util::future::select_all(tasks).await;
    for t in rest {
        t.abort();
    }
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(e) => Err(format!("websocket task: {e}")),
    }
}

async fn accept_loop(listener: tokio::net::TcpListener, ctx: Arc<Ctx>) -> Result<(), String> {
    loop {
        // Die direkte TCP-Peer-Adresse wird NICHT mehr verworfen: sie wird als
        // RAM-Angabe an der Connection geführt (`World.peer_addrs`,
        // docs/netzwerk_ip_schutz.md). Bewusst ohne Protokollierung — die
        // dauerhafte Takeover-IP-Protokollierung mit Löschfrist ist ein
        // eigener Auftrag (AUTH-03B). Es wird KEIN Reverse-Proxy-/
        // X-Forwarded-For-Vertrauen angenommen: es zählt der TCP-Peer.
        let (sock, peer) = listener
            .accept()
            .await
            .map_err(|e| format!("websocket accept: {e}"))?;
        let peer_addr = peer.ip().to_string();
        let ctx = ctx.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_conn(ctx, sock, peer_addr).await {
                log::error!("connection: {e}");
            }
        });
    }
}

async fn handle_conn(
    ctx: Arc<Ctx>,
    sock: tokio::net::TcpStream,
    peer_addr: String,
) -> Result<(), String> {
    let ws = tokio_tungstenite::accept_async(sock)
        .await
        .map_err(|e| format!("ws handshake: {e}"))?;
    log::info!("client connected");
    let conn_id = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    // V1-Schutzschicht je Verbindung (Rate-Fenster, Auffälligkeiten, Seq).
    let mut guard = crate::security::ConnGuard::default();
    let (mut sink, stream) = ws.split();
    // Spielzustand -> Socket läuft über einen Kanal (siehe world.rs);
    // gezieltes Schließen (HELLO-Ablehnung, Force-Logout) über closer.
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let (close_tx, close_rx) = tokio::sync::oneshot::channel::<()>();
    {
        let mut world = ctx.shared.lock().await;
        world.closers.insert(conn_id, close_tx);
        // Peer-Adresse nur im RAM (siehe accept_loop).
        world.peer_addrs.insert(conn_id, peer_addr);
    }
    let forward = tokio::spawn(async move {
        let mut close_rx = close_rx;
        loop {
            tokio::select! {
                text = rx.recv() => {
                    match text {
                        Some(text) => {
                            if sink.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                _ = &mut close_rx => break,
            }
        }
        let _ = sink.close().await;
    });

    let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
    read_loop(&ctx, &tx, conn_id, &mut guard, &sec_cfg, stream).await;

    // Zentraler Endpfad: JEDES Verbindungsende (Close-Frame, Lesefehler,
    // Rate-Trennung) läuft hier durch — kein Pfad überspringt das Cleanup.
    finish_conn(&ctx, conn_id).await;
    forward.abort();
    Ok(())
}

/// Lese-/Dispatch-Schleife einer Verbindung.
///
/// Ein Lesefehler beendet die Schleife kontrolliert (KEIN vorzeitiges `?`),
/// damit der aufrufende Pfad anschließend garantiert das zentrale,
/// verbindungsspezifische Cleanup ausführt (docs/Security.md AUTH-03).
async fn read_loop<S>(
    ctx: &Arc<Ctx>,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    guard: &mut crate::security::ConnGuard,
    sec_cfg: &crate::security::SecurityCfg,
    stream: S,
) where
    S: Stream<Item = Result<Message, tungstenite::Error>> + Unpin,
{
    // Produktion liest die Uhr unverändert aus `Instant::now()`; die Uhr wird
    // nur als **Funktion** durchgereicht, damit die Rate-Stufe **am echten
    // `read_loop`** deterministisch prüfbar ist (Audit 4.4, L-1). Ohne diese
    // Seam müsste ein Test annehmen, dass sein Lauf sicher unter 1000 ms
    // bleibt — das wäre eine Annahme, kein Nachweis. Es gibt **keine**
    // verhaltensändernde Konfigurationsmöglichkeit: die Uhr ist kein
    // WebSocket-Eingang und nicht von außen steuerbar.
    //
    // Die Uhr wird bewusst **nicht** hier abgefragt: `dispatch` fragt sie erst
    // nach der World-Sperre ab, damit die Abfragezeit wie in der Basis
    // unmittelbar vor dem Gate liegt (siehe Kommentar dort).
    read_loop_with_clock(ctx, tx, conn_id, guard, sec_cfg, stream, Instant::now).await
}

/// Wie [`read_loop`], aber mit injizierbarer Uhrquelle.
///
/// Verhaltensneutral gegenüber `read_loop`: im Betrieb wird ausschließlich
/// `read_loop` aufgerufen, das `Instant::now` setzt. Die Parameterübergabe
/// dient allein der Testbarkeit der Rate-Stufe; der **Abfragezeitpunkt** der
/// Uhr bleibt der der Basis (in `dispatch`, nach der World-Sperre).
///
/// Nachweis des Abfragezeitpunkts:
/// `clock_is_queried_only_after_the_world_lock_is_released`.
async fn read_loop_with_clock<S, F>(
    ctx: &Arc<Ctx>,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    guard: &mut crate::security::ConnGuard,
    sec_cfg: &crate::security::SecurityCfg,
    mut stream: S,
    now: F,
) where
    S: Stream<Item = Result<Message, tungstenite::Error>> + Unpin,
    F: Fn() -> Instant + Sync,
{
    while let Some(msg) = stream.next().await {
        let msg = match msg {
            Ok(m) => m,
            Err(e) => {
                log::warn!("ws read: {e}");
                break;
            }
        };
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        // Serverautorität V1 — frühe, billige Prüfung (Reihenfolge):
        // Größe → Format → Session → Sequenz → Rate Limit → Game Logic.
        // Offensichtlich Ungültiges erreicht nie DB/Kampf/Inventar/Welt/KI.
        if crate::security::frame_too_large(sec_cfg, text.len()) {
            log::warn!(
                "sec-reject conn={conn_id} reason=frame_too_large bytes={}",
                text.len()
            );
            if guard.add_violation(sec_cfg) {
                break;
            }
            continue;
        }
        let frame: Frame = match serde_json::from_str(&text) {
            Ok(f) => f,
            Err(_) => {
                log::warn!("sec-reject conn={conn_id} reason=bad_frame");
                if guard.add_violation(sec_cfg) {
                    break;
                }
                continue; // ungültiges JSON ignorieren, kein Crash
            }
        };
        if !crate::security::is_known_c2s(frame.msg_type) {
            log::warn!(
                "sec-reject conn={conn_id} reason=unknown_type type={}",
                frame.msg_type
            );
            if guard.add_violation(sec_cfg) {
                break;
            }
            continue;
        }
        if dispatch(ctx, tx, conn_id, guard, sec_cfg, frame, &now).await {
            break; // massive/wiederholte Überschreitung → Disconnect, kein Bann
        }
    }
}

/// Zentraler, verbindungsspezifischer Endpfad einer Verbindung
/// (docs/Login_Realm_Architektur.md „Verbindungs-Einzigkeit und Takeover“).
///
/// Nimmt IMMER die konkrete `conn_id` entgegen und führt den eigentlichen,
/// dreifach abgesicherten Cleanup in `finish_owner` aus.
async fn finish_conn(ctx: &Arc<Ctx>, conn_id: u64) {
    let owner: Option<String> = {
        let mut world = ctx.shared.lock().await;
        world.closers.remove(&conn_id);
        // Peer-Adresse verlässt mit der Verbindung den RAM (nie protokolliert).
        world.peer_addrs.remove(&conn_id);
        world.by_conn.get(&conn_id).cloned()
    };
    // Kein HELLO erfolgt (nie eingeloggt) oder die Verbindung wurde verdrängt:
    // kein Player-, Persistenz- oder Gruppen-Cleanup.
    let Some(player_id) = owner else {
        return;
    };
    log::info!("ws-disconnect conn={conn_id} char={player_id}");
    // Produktionsverdrahtung der beiden Effekte: exakt die bestehenden
    // Pfadfunktionen (Stufe-B-Spool-Batch mit force, direkter `logout_at`-
    // Write). Sie werden als Parameter gereicht, damit der Interleaving-Fall
    // (Takeover während des asynchronen Schreibens) im Test kontrollierbar
    // nachstellbar ist — im Betrieb ändert sich nichts.
    let persist = ctx.persist.clone();
    let shared = ctx.shared.clone();
    let pool = ctx.db.clone();
    let pid_flush = player_id.clone();
    let pid_logout = player_id.clone();
    finish_owner(
        ctx,
        conn_id,
        &player_id,
        Box::new(move || {
            let persist = persist.clone();
            let shared = shared.clone();
            let pid = pid_flush.clone();
            Box::pin(async move {
                // Gate ist bereits gehalten → gate-freier Eintrag, sonst
                // Selbstverriegelung (tokio::Mutex ist nicht reentrant).
                // Das Fehler-Logging übernimmt `finish_owner` (§16-Fallback).
                persist.persist_player_gate_held(&shared, &pid, true).await
            })
        }),
        Box::new(move |logout_at| {
            let pool = pool.clone();
            let pid = pid_logout.clone();
            Box::pin(async move {
                // logout_at wird NICHT über den Drain geschrieben (gehört zum
                // finalen Disconnect-Save, docs §23), sondern direkt. Der
                // Fehler wird **durchgereicht**; Logging und Retry
                // übernimmt der zentrale Block in `finish_owner`.
                db::write_logout_at(&pool, &pid, logout_at).await
            })
        }),
    )
    .await;
}

/// Finaler Persistenz- und Player-Cleanup einer Eigentümer-Verbindung.
///
/// **Serialisierungsgrenze:** Der Aufrufer hält das bestehende per-player-Gate
/// (`Spool::player_gate`) über den gesamten Logout-Commit. Ein
/// `commit_login`/`handle_hello` für dieselbe `player_id` (netz.rs-Loginpfad:
/// `handlers::handle_hello`) wartet damit, bis der alte `logout_at`-Write
/// beendet ist, und kann danach nicht mehr von ihm markiert werden. Das Gate
/// wird hier bewusst VOR der ersten World-Sperre geholt (Reihenfolge
/// Gate → World → Elternkontrolle/Gruppen).
///
/// Drei Eigentümerprüfungen, jeweils unter der World-Sperre:
///
/// 1. vor dem Flush: eine verdrängte Verbindung persistiert nicht,
/// 2. unmittelbar vor `logout_at`: schneller Vorab-Check (der eigentliche
///    Schutz gegen das Restfenster ist das Gate, nicht diese Prüfung),
/// 3. unter derselben Sperre, in der entfernt wird.
///
/// Gibt true zurück, wenn der Player samt DESPAWN entfernt wurde.
async fn finish_owner(
    ctx: &Arc<Ctx>,
    conn_id: u64,
    player_id: &str,
    flush: DisconnectFlush,
    write_logout: DisconnectLogout,
) -> bool {
    // Confirmation retries acquire a PAIR of gates. Run them before the
    // single-character logout gate, never while holding a gate needed by drain.
    if let Err(e) = ctx.persist.retry_trade_publications(&ctx.shared).await {
        log::error!("disconnect trade publication deferred: {e}");
    }
    if let Err(e) = ctx
        .persist
        .retry_normal_publications(&ctx.shared, Some(&[player_id.to_string()]))
        .await
    {
        log::error!("disconnect normal publication deferred: {e}");
    }
    // FIX: an outstanding quest acceptance for this character is resolved over
    // the SAME idempotent persist-path BEFORE the logout gate, so Logout never
    // races a possibly-committed ACTIVE and never releases the Gate unsafely.
    // Under permanent DB failure it stays pending (registry) and Logout still
    // proceeds: the `quests`-Table remains the authority on the next Login.
    if let Err(e) = crate::npc_quest::retry_quest_acceptances(
        crate::npc_quest::build_accept_store(ctx),
        &ctx.persist,
        ctx.shared.clone(),
        Some(&[player_id.to_string()]),
        ctx.quest_io_timeout,
    )
    .await {
        log::error!("disconnect quest acceptance deferred: {e}");
    }
    // An open quest-completion order for this character is resolved over the
    // SAME idempotent spool/drain path BEFORE the logout gate, so Logout never
    // races a possibly-committed COMPLETED and never releases the Gate unsafely.
    if let Err(e) = crate::npc_quest::retry_quest_completions_for(
        ctx,
        Some(&[player_id.to_string()]),
    )
    .await {
        log::error!("disconnect quest completion deferred: {e}");
    }
    // An open mail-claim order for this character is resolved over the SAME
    // idempotent spool/drain path BEFORE the logout gate, so Logout never races
    // a possibly-delivered inventory and never releases the Gate unsafely.
    if let Err(e) = crate::mail::retry_mail_claims(
        ctx.persist.spool(),
        &ctx.shared,
        &ctx.db,
        Some(&[player_id.to_string()]),
    )
    .await {
        log::error!("disconnect mail-claim deferred: {e}");
    }
    // Gate zuerst: verhindert, dass ein Login-/Takeover für dieselbe player_id
    // zwischen Eigentümerprüfung und `logout_at`-Write abschließt.
    let _logout_gate = ctx.persist.player_gate(player_id).await.lock_owned().await;
    // (1) vor dem Flush — finaler Disconnect-Save nur als Eigentümer
    // (vollständiger Durable-Spool-Batch via zentralem Pfad; der
    // Inventar-Sicherheits-Puffer ist temporär und wird nie persistiert).
    {
        let world = ctx.shared.lock().await;
        if !crate::world::is_owner(&world, conn_id, player_id) {
            log::info!("connection {conn_id} superseded — kein Persistenz-/logout_at-Cleanup");
            return false;
        }
    }
    // Logout-Zeitpunkt (Epoch-Sekunden) für die einmalige Rested-Berechnung
    // beim nächsten Login festhalten (§12).
    let logout_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // docs/Player_Persistenz.md §16: Bei Fehler bleibt der Spieler im
    // autoritativen RAM (Dirty-State/Revision unverändert), ein späterer Flush
    // versucht erneut. Wäre er entfernt, ginge der letzte autoritative Zustand
    // verloren und der nächste Login baute aus einer älteren DB-Zeile.
    let flushed = match flush().await {
        Ok(()) => true,
        Err(e) => {
            log::error!(
                "disconnect persist {player_id} fehlgeschlagen: {e} — Player bleibt im RAM (§16)"
            );
            false
        }
    };
    // (2) unmittelbar vor `logout_at`: Vorab-Check, damit ein bereits
    // verdrängter Owner keinen unnötigen DB-Roundtrip erzeugt. Die Garantie
    // gegen das Markieren der neuen Sitzung liefert das Gate oben, nicht
    // diese Prüfung (siehe Modulkommentar).
    {
        let world = ctx.shared.lock().await;
        if !crate::world::is_owner(&world, conn_id, player_id) {
            log::info!("connection {conn_id} superseded during persist — kein logout_at");
            return false;
        }
    }
    // (2b) Begrenzter Retry des direkten `logout_at`-Writes
    // (docs/Player_Persistenz.md §11; docs/Security.md P-27). Der bereits
    // ermittelte Zeitstempel wird unverändert an **alle** Versuche gereicht;
    // während des Blocks entsteht kein neuerer. Das per-player-Gate ist über
    // alle Versuche gehalten, und der Owner-Check oben unmittelbar vor diesem
    // Block gilt für die gesamte Operation: ein Takeover während der Retries
    // wartet am selben Gate und kann erst nach dem Cleanup committen. Der
    // Retry ist damit **kein** Wiederholen des Logout-Ablaufs und erzeugt
    // keine zweite Eigentümer-Zuordnung.
    let retry = write_logout_with_retry(
        player_id,
        &write_logout,
        logout_at,
        LogoutContext::Disconnect,
        LOGOUT_RETRY_PLAN,
        &(|d: Duration| Box::pin(tokio::time::sleep(d)) as BoxFuture<'static, ()>),
    )
    .await;
    if !retry.ok {
        // Endgültig erfolglos (Versuche oder Budget erschöpft): globaler
        // Persistenzstatus auf DEGRADED. Das ist ein **Betriebsindikator**, kein
        // Reparaturversuch: weder Spool noch `mark_dirty` schreiben
        // `logout_at`. Der Cleanup läuft kontrolliert weiter, es erfolgt kein
        // Bann und keine Sanktion.
        ctx.persist
            .set_status(crate::spool::PersistStatus::Degraded);
        log::error!(
            "{}",
            logout_log_line(
                "logout_at_failed",
                player_id,
                retry.attempts,
                LogoutContext::Disconnect,
                retry.class.unwrap_or(LogoutErrorClass::WriteError),
            )
        );
    } else if retry.retried {
        log::info!(
            "{}",
            logout_log_line(
                "logout_at_recovered",
                player_id,
                retry.attempts,
                LogoutContext::Disconnect,
                retry.class.unwrap_or(LogoutErrorClass::WriteError),
            )
        );
    }
    // (3) Eigentümerprüfung UNTER der Sperre, in der entfernt wird: ein
    // Takeover während des Flushes darf nicht zurückgerollt werden.
    let released = {
        let mut world = ctx.shared.lock().await;
        if !crate::world::is_owner(&world, conn_id, player_id) {
            false
        } else if flushed {
            crate::world::disconnect_conn(&mut world, conn_id).is_some()
        } else {
            // Flush fehlgeschlagen: nur die Eigentümerschaft freigeben, der
            // Player bleibt maßgeblich im RAM (§16).
            crate::world::release_conn(&mut world, conn_id).is_some()
        }
    };
    if released {
        parental::detach(&ctx.parental, player_id).await;
        let mut groups = ctx.groups.lock().await;
        groups.on_disconnect(player_id, std::time::Instant::now());
        log::info!("client disconnected: {player_id}");
    } else {
        log::info!("connection {conn_id} superseded — kein Player-Cleanup");
    }
    released
}

/// Dispatcher mit V1-Gate: Session-, Sequenz- und Rate-Prüfung laufen VOR
/// der Spiellogik. Gibt true zurück, wenn die Verbindung wegen massiver/
/// wiederholter Überschreitung getrennt werden soll (kein permanenter Bann).
async fn dispatch(
    ctx: &Arc<Ctx>,
    tx: &mpsc::UnboundedSender<String>,
    conn_id: u64,
    guard: &mut crate::security::ConnGuard,
    sec_cfg: &crate::security::SecurityCfg,
    frame: Frame,
    now: &(dyn Fn() -> Instant + Sync),
) -> bool {
    // Sequenz vermerken (Lag-tolerant: Duplikat/Out-of-Order ist kein Cheat,
    // wird nur vermerkt — keine Ablehnung, keine Verurteilung).
    guard.note_seq(frame.seq);
    let authenticated = {
        let world = ctx.shared.lock().await;
        world.by_conn.contains_key(&conn_id)
    };
    // Die Uhr wird **hier** abgefragt — also nach dem Ermitteln von
    // `authenticated` und nach dem Freigeben der World-Sperre, unmittelbar vor
    // dem Gate. Das ist exakt die Position, an der die Uhr vor der
    // Testbarkeit-Seam direkt beim `gate_frame`-Aufruf gelesen wurde (Basis
    // `9d590502`). Zwischen dieser Abfrage und `gate_frame` liegt bewusst
    // **kein** weiteres `await`: würde die Uhr früher abgefragt, wäre der
    // Zeitstempel unter Sperrkontention um die Wartezeit veraltet.
    match crate::security::gate_frame(sec_cfg, guard, frame.msg_type, authenticated, now()) {
        crate::security::GateDecision::Allow => {}
        crate::security::GateDecision::Drop => {
            let world = ctx.shared.lock().await;
            crate::security::log_reject(
                world
                    .by_conn
                    .get(&conn_id)
                    .and_then(|pid| world.players.get(pid)),
                conn_id,
                &crate::security::RejectInfo {
                    reason: if authenticated {
                        "rate_limited".into()
                    } else {
                        "no_session".into()
                    },
                    msg_type: frame.msg_type,
                    detail: String::new(),
                },
                guard.violations,
            );
            return false;
        }
        crate::security::GateDecision::Disconnect => {
            log::warn!(
                "sec-disconnect conn={conn_id} type={} violations={}",
                frame.msg_type,
                guard.violations
            );
            return true;
        }
    }
    let data = frame.data.clone();
    match frame.msg_type {
        c2s::HELLO => {
            if let Err(reason) = handlers::handle_hello(ctx, tx, conn_id, frame.seq, &data).await {
                log::info!("HELLO rejected ({reason})");
                // Einstieg verweigert: Socket gezielt schließen; den Rest
                // (Registry, Parental, Position) erledigt der Disconnect-Pfad.
                let mut world = ctx.shared.lock().await;
                close_conn(&mut world, conn_id);
            }
        }
        c2s::HEARTBEAT => {
            handlers::handle_heartbeat(&ctx.shared, tx, conn_id, frame.seq, &data).await
        }
        c2s::MOVE => {
            handlers::handle_move(
                &ctx.shared,
                conn_id,
                &data,
                ctx.cfg.tick_ms,
                ctx.cfg.loot.pickup_radius,
            )
            .await
        }
        c2s::ATTACK => {
            handlers::handle_attack(&ctx.shared, conn_id, &data, &ctx.cfg.combat, &ctx.cfg.npc)
                .await
        }
        c2s::ABILITY => handlers::handle_ability(ctx, conn_id, &data).await,
        c2s::CHAT => {
            handlers::handle_chat(
                &ctx.parental,
                &ctx.shared,
                ctx.groups.clone(),
                tx,
                conn_id,
                frame.seq,
                &data,
                ctx.cfg.aofb_radius,
            )
            .await
        }
        c2s::GROUP_INVITE => handlers::handle_group_invite(ctx, conn_id, &data).await,
        c2s::GROUP_INVITE_REACT => handlers::handle_group_invite_react(ctx, conn_id, &data).await,
        c2s::GROUP_SUGGEST => handlers::handle_group_suggest(ctx, conn_id, &data).await,
        c2s::GROUP_SUGGEST_DECIDE => {
            handlers::handle_group_suggest_decide(ctx, conn_id, &data).await
        }
        c2s::GROUP_LEAVE => handlers::handle_group_leave(ctx, conn_id, &data).await,
        c2s::GROUP_KICK => handlers::handle_group_kick(ctx, conn_id, &data).await,
        c2s::GROUP_TRANSFER => handlers::handle_group_transfer(ctx, conn_id, &data).await,
        c2s::PICKUP => handlers::handle_pickup(ctx, tx, conn_id, frame.seq, &data).await,
        c2s::SPEND_ATTRIBUTE => {
            handlers::handle_spend_attribute(ctx, tx, conn_id, frame.seq, &data).await
        }
        c2s::AUCTION_BUY => handlers::handle_auction_buy(ctx, tx, conn_id, frame.seq, &data).await,
        c2s::PARENTAL => {
            let pid: Option<String> = {
                let world = ctx.shared.lock().await;
                world.by_conn.get(&conn_id).cloned()
            };
            if let Some(pid) = pid {
                let action = data.get("action").and_then(|v| v.as_str()).unwrap_or("");
                let pin = data.get("pin").and_then(|v| v.as_str()).unwrap_or("");
                parental::handle_message(&ctx.parental, tx, &pid, frame.seq, action, pin).await;
            }
        }
        c2s::NPC_TALK => handlers::handle_npc_talk(ctx, tx, conn_id, frame.seq, &data).await,
        c2s::PLAYER_TRADE => {
            handlers::handle_player_trade(ctx, tx, conn_id, frame.seq, &data).await
        }
        c2s::INVENTORY => handlers::handle_inventory(ctx, tx, conn_id, frame.seq, &data).await,
        c2s::REVIVE => {
            handlers::handle_revive(&ctx.shared, tx, conn_id, frame.seq, &ctx.cfg.death).await
        }
        c2s::LOAD => handlers::handle_load(&ctx.shared, tx, conn_id, frame.seq, &data).await,
        // AUCTION_LIST / AUCTION_BID: künftig (wie Übergangsstand).
        // Unbekannte Typen werden bereits vor dem Gate verworfen.
        other => log::info!("unknown type {other}"),
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// Laufzähler für die temporäre Basis eines Testkontexts.
    ///
    /// `SystemTime::now()` allein garantiert keine Eindeutigkeit: die Uhr hat
    /// hier nur grobe Auflösung (gemessen 18 ns), sodass bei parallel
    /// laufenden Threads identische Nanosekunden entstehen können. Zwei
    /// `test_ctx()`-Aufrufe mit gleichem Namen teilen dann ein
    /// Basisverzeichnis, und `failed_disconnect_flush_retains_ram_player_and_
    /// login_adopts_it` ersetzt darin `spool` durch eine Datei — was
    /// `login_is_fail_closed_while_newer_snapshot_is_pending_in_spool` mit
    /// `Not a directory (os error 20)` scheitern lässt. Der Zähler erzwingt
    /// Eindeutigkeit prozessweit, unabhängig von der Uhrenauflösung.
    static NEXT_TEST_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// Namenspraefix jedes temporaeren Teststamms. Der Guard entfernt
    /// ausschliesslich Pfade, deren letzter Bestandteil damit beginnt.
    const TEST_DIR_PREFIX: &str = "andora-realm-net-test-";

    /// Allokiert einen neuen temporaeren Teststamm. Eindeutigkeit entsteht
    /// prozessweit aus dem atomaren `NEXT_TEST_DIR`, unabhaengig von der
    /// Uhrenauflösung; Prozess-ID und Zeitwert trennen Prozesse voneinander.
    fn alloc_test_dir_at(stamp: u128) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{}{}-{}-{}",
            TEST_DIR_PREFIX,
            std::process::id(),
            stamp,
            NEXT_TEST_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }

    fn alloc_test_dir() -> PathBuf {
        alloc_test_dir_at(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
    }

    /// Prueft, ob `path` genau ein eigener temporaerer Teststamm ist.
    ///
    /// Bewusst streng: es wird nichts entfernt, wenn der Pfad nicht unterhalb
    /// von `std::env::temp_dir()` liegt, nicht mit `TEST_DIR_PREFIX` beginnt,
    /// dem Tempverzeichnis selbst entspricht, leer ist oder keinen konkreten
    /// letzten Bestandteil besitzt.
    fn is_removable_test_dir(path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if !name.starts_with(TEST_DIR_PREFIX) {
            return false;
        }
        let tmp = std::env::temp_dir();
        if path == tmp || !path.starts_with(&tmp) {
            return false;
        }
        path.parent().is_some()
    }

    /// Entfernt genau den uebergebenen Teststamm. Fehlende Pfade gelten als
    /// bereits bereinigt. Ist der Stamm selbst eine Datei, wird nur diese
    /// validierte Datei entfernt. Symlinks werden nicht verfolgt.
    fn cleanup_test_dir(path: &Path) {
        if !is_removable_test_dir(path) {
            return;
        }
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {}
            // `symlink_metadata` meldet einen Symlink auf ein Verzeichnis als
            // kein Verzeichnis; er landet damit in `remove_file` und wird
            // nicht traversiert.
            Ok(m) if m.is_dir() => {
                let _ = std::fs::remove_dir_all(path);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Privater RAII-Guard: entfernt beim Drop genau seinen eigenen Stamm.
    /// `Drop` löst nie einen Panic aus und verdeckt keinen Testfehler.
    struct TestDirGuard {
        path: PathBuf,
    }

    impl Drop for TestDirGuard {
        fn drop(&mut self) {
            cleanup_test_dir(&self.path);
        }
    }

    /// Testkontext mit gemeinsamem Stammpfad-Cleanup. Alle Klone teilen denselben
    /// Guard, der Pfad besteht damit, solange mindestens ein Besitzer lebt.
    ///
    /// `Deref` haelt die bestehende Feld- und Argumentverwendung unveraendert;
    /// `Ctx` selbst bleibt unberuehrt (Produktionscode in `handlers.rs`).
    #[derive(Clone)]
    struct TestCtx {
        ctx: Arc<Ctx>,
        _dir: Arc<TestDirGuard>,
    }

    impl std::ops::Deref for TestCtx {
        /// Ziel ist bewusst der `Arc`, nicht der `Ctx`: dadurch bleiben sowohl
        /// der Feldzugriff (`ctx.persist`) als auch Aufrufe, die `&Arc<Ctx>`
        /// erwarten, unverändert auflösbar.
        type Target = Arc<Ctx>;
        fn deref(&self) -> &Arc<Ctx> {
            &self.ctx
        }
    }

    // ---- Cleanup des temporären Teststamms (RAII-Guard) ----

    /// Legt Stamm + Guard an und liefert beides zurück.
    fn guarded_dir() -> (PathBuf, Arc<TestDirGuard>) {
        let dir = alloc_test_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let guard = Arc::new(TestDirGuard { path: dir.clone() });
        (dir, guard)
    }

    /// A. Eindeutigkeit: zwei Allokationen unterscheiden sich — auch bei
    /// identischem simuliertem Zeitwert, weil der Zähler entscheidet.
    #[test]
    fn test_dir_allocation_is_unique_even_with_identical_timestamp() {
        let a = alloc_test_dir_at(42);
        let b = alloc_test_dir_at(42);
        assert_ne!(a, b, "Zähler muss Eindeutigkeit erzwingen");
        let c = alloc_test_dir();
        let d = alloc_test_dir();
        assert_ne!(
            c, d,
            "zwei aufeinanderfolgende Allokationen kollidieren nicht"
        );
        for p in [&a, &b, &c, &d] {
            assert!(is_removable_test_dir(p), "{p:?} muss validierbar sein");
        }
    }

    /// B. Lebensdauer: nach Drop eines von zwei Besitzern besteht der Pfad
    /// weiter, nach Drop des letzten ist er entfernt.
    #[test]
    fn test_dir_survives_until_last_owner_is_dropped() {
        let (dir, guard) = guarded_dir();
        let second = guard.clone();
        assert!(dir.is_dir());
        drop(guard);
        assert!(dir.is_dir(), "Pfad muss nach Drop eines Besitzers bestehen");
        drop(second);
        assert!(
            !dir.exists(),
            "Pfad muss nach Drop des letzten Besitzers weg sein"
        );
    }

    /// C. Panic-Unwinding: ein Panic im Scope entfernt den Stamm trotzdem.
    #[test]
    fn test_dir_is_cleaned_up_on_panic_unwind() {
        let mut observed = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (dir, _guard) = guarded_dir();
            observed = Some(dir.clone());
            assert!(dir.is_dir());
            panic!("absichtliches Panic im Test-Scope");
        }));
        assert!(result.is_err(), "Panic muss ausgeloest worden sein");
        let dir = observed.expect("Pfad muss innerhalb des Scopes bekannt sein");
        assert!(!dir.exists(), "Stamm muss auch nach Unwind entfernt sein");
    }

    /// D. Fremdschutz: ein zweiter Stamm, `TMPDIR` und das gemeinsame
    /// Elternverzeichnis bleiben beim Drop des ersten Guard bestehen.
    #[test]
    fn test_dir_cleanup_leaves_foreign_paths_untouched() {
        let (mine, guard) = guarded_dir();
        let other = alloc_test_dir();
        std::fs::create_dir_all(&other).unwrap();
        let tmp = std::env::temp_dir();
        drop(guard);
        assert!(!mine.exists(), "eigener Stamm muss entfernt sein");
        assert!(other.is_dir(), "fremder Stamm muss bestehen bleiben");
        assert!(tmp.is_dir(), "TMPDIR muss bestehen bleiben");
        std::fs::remove_dir_all(&other).unwrap();
    }

    /// E. Bereits entfernt: ein vorzeitig manuell entfernter Stamm macht den
    /// Drop panicfrei.
    #[test]
    fn test_dir_drop_is_panic_free_when_already_removed() {
        let (dir, guard) = guarded_dir();
        std::fs::remove_dir_all(&dir).unwrap();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            drop(guard);
        }));
        assert!(res.is_ok(), "Drop darf bei fehlendem Pfad nicht paniken");
    }

    /// Ergänzend: `cleanup_test_dir` lehnt fremde Ziele strikt ab, statt
    /// irgendeine Ersatzbereinigung auszuführen.
    #[test]
    fn cleanup_rejects_paths_outside_its_own_test_dir() {
        let tmp = std::env::temp_dir();
        assert!(!is_removable_test_dir(Path::new("")));
        assert!(
            !is_removable_test_dir(&tmp),
            "TMPDIR selbst ist kein Teststamm"
        );
        assert!(!is_removable_test_dir(&tmp.join("fremdes-verzeichnis")));
        assert!(!is_removable_test_dir(Path::new("/")));
        assert!(!is_removable_test_dir(Path::new("/tmp")));
        // Ein Stamm, der als Datei angelegt wurde, wird exakt entfernt.
        let dir = alloc_test_dir();
        std::fs::write(&dir, b"kein verzeichnis").unwrap();
        cleanup_test_dir(&dir);
        assert!(!dir.exists(), "validierte Datei muss entfernt sein");
    }

    /// Testkontext ohne DB-Verbindung: der Pool wird lazy geöffnet und in
    /// diesen Tests nicht benutzt (getestet werden Lesepfad und Cleanup).
    /// Die Konfiguration wird im Speicher gebaut (kein Datei-I/O, damit der
    /// Test nicht von Mount-/Cache-Sichtbarkeit abhängt).
    async fn test_ctx() -> TestCtx {
        use std::collections::HashMap;
        let dir = alloc_test_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let dir_guard = Arc::new(TestDirGuard { path: dir.clone() });
        let env = HashMap::<String, String>::new();
        let cfg = Arc::new(crate::config::Config {
            realm_id: 1,
            ws_port: 3001,
            health_port: 3002,
            ws_bind_host: String::new(),
            health_bind_host: String::new(),
            tick_ms: 100,
            aofb_radius: 20.0,
            render_cap: 64,
            ollama_url: String::new(),
            // Auth-API bewusst deaktiviert (kein Login im Test).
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
            .connect_lazy("mysql://u:p@127.0.0.1:3306/realm_state_test")
            .unwrap();
        let auth = AuthApi::new(&cfg.auth_api).unwrap();
        let shared = crate::world::new_shared();
        let parental = crate::parental::new_shared(auth.clone());
        let groups = crate::group::new_shared_groups(cfg.group.clone());
        let persist = std::sync::Arc::new(
            crate::spool::PersistRuntime::new(&dir, &cfg.combat.weapon_skill_id).unwrap(),
        );
        let ctx = Arc::new(Ctx {
            cfg,
            db,
            auth,
            shared,
            parental,
            registry: crate::combat::ability::AbilityRegistry::new(),
            groups,
            quest: Arc::new(crate::quest::QuestService::new()),
            coordinator: Arc::new(crate::conversation::CoordinatorClient::modelled()),
            quest_accept_store: None,
            quest_io_timeout: std::time::Duration::from_millis(20),
            persist,
        });
        TestCtx {
            ctx,
            _dir: dir_guard,
        }
    }

    #[tokio::test]
    async fn trade_commit_pending_disconnect_keeps_ram_and_shutdown_reports_unsaved() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        insert_cadence_players(&ctx, &[("1", 0.0, 0.0, 100), ("2", 1.0, 0.0, 100)]).await;
        ctx.shared.lock().await.by_conn.insert(7, "1".into());
        ctx.persist
            .commit_trade(
                &ctx.shared,
                crate::persist::TradeCommitRequest {
                    commit_id: "disconnect_test".into(),
                    characters: ["1".into(), "2".into()],
                    idia: [0, 0],
                    transfers: Vec::new(),
                },
            )
            .await
            .unwrap();
        // Newer resources cannot be represented by a deferred force-save.
        {
            let mut world = ctx.shared.lock().await;
            world
                .players
                .get_mut("1")
                .unwrap()
                .mark_dirty(crate::persist::PersistComponent::Resources);
        }
        let persist = ctx.persist.clone();
        let shared = ctx.shared.clone();
        let flush: DisconnectFlush = Box::new(move || {
            let persist = persist.clone();
            let shared = shared.clone();
            Box::pin(async move { persist.persist_player_gate_held(&shared, "1", true).await })
        });
        let logout: DisconnectLogout = Box::new(|_| Box::pin(async { Ok(()) }));
        assert!(finish_owner(&ctx, 7, "1", flush, logout).await);
        assert!(ctx.shared.lock().await.players.contains_key("1"));
        assert!(!ctx.shared.lock().await.by_conn.contains_key(&7));
        let make_write = |_: &str| -> DisconnectLogout { Box::new(|_| Box::pin(async { Ok(()) })) };
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &["1".into(), "2".into()],
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(report.spool_failed, 2);
        assert_eq!(ctx.persist.spool().count_batches().unwrap(), 1);
        for id in ["1", "2"] {
            assert_eq!(
                ctx.persist.evaluate_character_availability(id, 0),
                crate::spool::CharacterAvailability::SaveRecoveryPending
            );
        }
    }

    // ---- P-27: begrenzter Retry des direkten `logout_at`-Writes ----

    /// Testplan: gleiche Struktur wie `LOGOUT_RETRY_PLAN`, aber mit winzigen
    /// Wartezeiten und einem Timeout, der im Test deterministisch greift. Die
    /// **reale** Dauer der Produktionswerte (2 s je Write, 5 s Disconnect-
    /// Budget, 30 s Shutdown-Budget) ist damit ausdrücklich **nicht** bewiesen
    /// — das ist eine Timer-Integrationsgrenze (kein `test-util`-Feature im
    /// Projekt, also keine pausierte Tokio-Zeit).
    const TEST_WAITS: [Duration; 2] = [Duration::from_millis(1), Duration::from_millis(2)];
    const TEST_PLAN: LogoutRetryPlan = LogoutRetryPlan {
        max_attempts: 3,
        write_timeout: Duration::from_millis(40),
        waits: &TEST_WAITS,
        budget: Duration::from_millis(500),
    };
    /// Sofortige Wartefunktion: im Projekt existiert keine pausierte Tokio-Zeit,
    /// deshalb wird hier nicht gewartet.
    fn no_wait() -> impl Fn(Duration) -> BoxFuture<'static, ()> + Send + Sync {
        |_d: Duration| Box::pin(async {})
    }

    /// Zähler, die alle Aufrufe und alle gesehenen Zeitstempel aufzeichnen.
    #[derive(Default, Clone)]
    struct WriteSpy {
        calls: std::sync::Arc<std::sync::Mutex<Vec<i64>>>,
    }

    impl WriteSpy {
        fn calls(&self) -> Vec<i64> {
            self.calls.lock().unwrap().clone()
        }
    }

    /// 1. Erfolg beim ersten Versuch: genau ein Aufruf, keine Wiederholung.
    #[tokio::test]
    async fn logout_retry_succeeds_on_first_attempt() {
        let spy = WriteSpy::default();
        let write = |ts: i64| {
            let calls = spy.calls.clone();
            Box::pin(async move {
                calls.lock().unwrap().push(ts);
                Ok(())
            }) as BoxFuture<'static, Result<(), String>>
        };
        let r = write_logout_with_retry(
            "1",
            &write,
            1_700_000_000,
            LogoutContext::Disconnect,
            TEST_PLAN,
            &no_wait(),
        )
        .await;
        assert_eq!(spy.calls(), vec![1_700_000_000]);
        assert!(r.ok, "erster Versuch muss genügen");
        assert_eq!(r.attempts, 1);
        assert!(!r.retried, "kein Wiederholungsversuch");
        assert!(!r.budget_exhausted);
        assert_eq!(r.class, None, "bei Erfolg gibt es keine Fehlerklasse");
    }

    /// 2. + 5. Erster Versuch schlägt fehl, zweiter gelingt: genau zwei Aufrufe,
    /// danach **kein** weiterer Versuch.
    #[tokio::test]
    async fn logout_retry_recovers_on_second_attempt() {
        let spy = WriteSpy::default();
        let write = |ts: i64| {
            let calls = spy.calls.clone();
            Box::pin(async move {
                let mut seen = calls.lock().unwrap();
                seen.push(ts);
                let n = seen.len();
                drop(seen);
                if n == 1 {
                    Err("erster Fehler".into())
                } else {
                    Ok(())
                }
            }) as BoxFuture<'static, Result<(), String>>
        };
        let r = write_logout_with_retry(
            "7",
            &write,
            42,
            LogoutContext::Disconnect,
            TEST_PLAN,
            &no_wait(),
        )
        .await;
        assert_eq!(spy.calls(), vec![42, 42]);
        assert!(r.ok);
        assert_eq!(r.attempts, 2);
        assert!(r.retried, "ein Wiederholungsversuch war nötig");
    }

    /// 3. Alle Versuche schlagen fehl: begrenzte Versuchszahl, WriteError.
    #[tokio::test]
    async fn logout_retry_gives_up_after_all_attempts() {
        let spy = WriteSpy::default();
        let write = |ts: i64| {
            let calls = spy.calls.clone();
            Box::pin(async move {
                calls.lock().unwrap().push(ts);
                Err("dauerhaft".into())
            }) as BoxFuture<'static, Result<(), String>>
        };
        let r = write_logout_with_retry(
            "7",
            &write,
            42,
            LogoutContext::Disconnect,
            TEST_PLAN,
            &no_wait(),
        )
        .await;
        assert_eq!(spy.calls().len(), 3, "max_attempts = 3");
        assert!(!r.ok);
        assert_eq!(r.attempts, 3);
        assert_eq!(r.class, Some(LogoutErrorClass::WriteError));
        assert!(!r.budget_exhausted, "Budget war nicht der Auslöser");
    }

    /// 4. Bei **allen** Versuchen wird exakt derselbe Zeitstempel verwendet.
    #[tokio::test]
    async fn logout_retry_uses_the_same_timestamp_on_every_attempt() {
        for context in [LogoutContext::Disconnect, LogoutContext::Shutdown] {
            let spy = WriteSpy::default();
            let write = |ts: i64| {
                let calls = spy.calls.clone();
                Box::pin(async move {
                    calls.lock().unwrap().push(ts);
                    Err("immer Fehler".into())
                }) as BoxFuture<'static, Result<(), String>>
            };
            let r = write_logout_with_retry("9", &write, 1_234_567, context, TEST_PLAN, &no_wait())
                .await;
            let seen = spy.calls();
            assert_eq!(seen.len(), 3, "drei Versuche");
            assert!(
                seen.iter().all(|ts| *ts == 1_234_567),
                "der Logout-Zeitpunkt darf zwischen den Versuchen nicht wechseln: {seen:?}"
            );
            assert!(!r.ok);
        }
    }

    /// 8. Timeout wird als `timeout`, ein normaler Fehler als `write_error`
    /// klassifiziert. Der Timeout wird deterministisch über den (winzigen)
    /// Test-Plan ausgelöst: der Write hängt, das Write-Timeout greift.
    #[tokio::test]
    async fn logout_retry_classifies_timeout_and_write_error() {
        let hang = |_ts: i64| {
            Box::pin(async {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(())
            }) as BoxFuture<'static, Result<(), String>>
        };
        let r = write_logout_with_retry(
            "1",
            &hang,
            1,
            LogoutContext::Disconnect,
            TEST_PLAN,
            &no_wait(),
        )
        .await;
        assert!(!r.ok);
        assert_eq!(
            r.class,
            Some(LogoutErrorClass::Timeout),
            "ein hängender Write muss als timeout klassifiziert werden"
        );

        let fail = |_ts: i64| {
            Box::pin(async { Err("Verbindung abgelehnt".into()) })
                as BoxFuture<'static, Result<(), String>>
        };
        let r = write_logout_with_retry(
            "1",
            &fail,
            1,
            LogoutContext::Disconnect,
            TEST_PLAN,
            &no_wait(),
        )
        .await;
        assert_eq!(r.class, Some(LogoutErrorClass::WriteError));
    }

    /// Das Gesamtbudget begrenzt die **vollständige** Operation: mit einem
    /// erschöpften Budget wird kein weiterer Versuch gestartet. Geprüft wird die
    /// Budgetentscheidung und der Abbruchpfad, **nicht** die reale Dauer.
    #[tokio::test]
    async fn logout_retry_aborts_when_budget_is_exhausted() {
        const NO_BUDGET: LogoutRetryPlan = LogoutRetryPlan {
            max_attempts: 3,
            write_timeout: Duration::from_millis(40),
            waits: &TEST_WAITS,
            budget: Duration::from_millis(0),
        };
        let spy = WriteSpy::default();
        let write = |ts: i64| {
            let calls = spy.calls.clone();
            Box::pin(async move {
                calls.lock().unwrap().push(ts);
                Err("Fehler".into())
            }) as BoxFuture<'static, Result<(), String>>
        };
        let r = write_logout_with_retry(
            "1",
            &write,
            5,
            LogoutContext::Disconnect,
            NO_BUDGET,
            &no_wait(),
        )
        .await;
        assert_eq!(
            spy.calls().len(),
            1,
            "kein zweiter Versuch nach Budgetablauf"
        );
        assert!(!r.ok);
        assert!(r.budget_exhausted, "Budget muss als Auslöser markiert sein");
    }

    /// 9. Das erzeugte Logformat enthält ausschließlich die erlaubten Felder.
    #[test]
    fn logout_log_line_has_no_sensitive_fields() {
        let line = logout_log_line(
            "logout_at_failed",
            "char-42",
            3,
            LogoutContext::Disconnect,
            LogoutErrorClass::Timeout,
        );
        for f in [
            "logout_at_failed",
            "char_id=char-42",
            "attempt=3",
            "max_attempts=3",
            "context=disconnect",
            "error_class=timeout",
        ] {
            assert!(line.contains(f), "Pflichtfeld fehlt: {f} in {line}");
        }
        for verboten in [
            "session",
            "token",
            "password",
            "ip=",
            "127.0.0.1",
            "conn_id",
            "mysql://",
            "err=",
            "dauerhaft",
            "Verbindung abgelehnt",
        ] {
            assert!(
                !line.to_lowercase().contains(&verboten.to_lowercase()[..]),
                "verbotenes Feld im Logformat: {verboten} in {line}"
            );
        }
        // Kontext- und Klassenvarianten.
        assert!(logout_log_line(
            "logout_at_retry",
            "c",
            1,
            LogoutContext::Shutdown,
            LogoutErrorClass::WriteError
        )
        .contains("context=shutdown error_class=write_error"));
    }

    /// 10. Der Shutdown zählt `retried`, `failed` und `skipped` korrekt.
    #[tokio::test]
    async fn shutdown_logout_phase_counts_retried_failed_and_skipped() {
        let ctx = test_ctx().await;
        let online = vec![
            "ok".to_string(),
            "recovered".to_string(),
            "dead".to_string(),
        ];
        let recovered = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let rec2 = recovered.clone();
        let make_write = move |id: &str| -> DisconnectLogout {
            let id = id.to_string();
            let rec = rec2.clone();
            Box::new(move |_ts: i64| {
                let id = id.clone();
                let rec = rec.clone();
                Box::pin(async move {
                    match id.as_str() {
                        // immer erfolgreich -> kein Retry
                        "ok" => Ok(()),
                        // erster Versuch Fehler, zweiter erfolgreich
                        "recovered" => {
                            if rec.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                                Err("einmalig".into())
                            } else {
                                Ok(())
                            }
                        }
                        // dauerhaft fehlschlagend
                        _ => Err("dauerhaft".into()),
                    }
                }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        // `retried` zählt Zeichen mit **mindestens** einem Retry: 'recovered'
        // (1 Retry) und 'dead' (2 Retries). 'ok' braucht keinen.
        assert_eq!(
            report.retried, 2,
            "'recovered' und 'dead' brauchten Retries"
        );
        assert_eq!(report.failed, 1, "nur 'dead' bleibt fehlgeschlagen");
        assert_eq!(report.skipped, 0, "Budget war nicht erschöpft");
        assert!(!report.budget_exhausted);
    }

    /// 11. Nach Ablauf des globalen Shutdown-Budgets wird **kein** weiterer
    /// DB-Aufruf gestartet; die verbleibenden Charaktere zählen als `skipped`.
    #[tokio::test]
    async fn shutdown_logout_phase_makes_no_db_call_after_budget() {
        let ctx = test_ctx().await;
        let online = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = calls.clone();
        let make_write = move |_id: &str| -> DisconnectLogout {
            let c = c2.clone();
            Box::new(move |_ts: i64| {
                let c = c.clone();
                Box::pin(async move {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                }) as BoxFuture<'static, Result<(), String>>
            })
        };
        // Budget 0 -> der erste Charakter wird bereits übersprungen.
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_millis(0),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "nach Budgetablauf darf kein einziger DB-Aufruf starten"
        );
        assert_eq!(report.skipped, 3, "alle drei Charaktere zählen als skipped");
        assert_eq!(report.failed, 0);
        assert!(report.budget_exhausted);
    }

    /// Beweis A (reine Funktion, keine Wartezeit): das verbleibende globale
    /// Budget wird an den letzten zulässigen Write weitergegeben und kürzt
    /// sowohl das Gesamtbudget als auch den Einzel-Timeout.
    #[test]
    fn plan_within_budget_caps_budget_and_write_timeout() {
        let plan = LogoutRetryPlan {
            max_attempts: 3,
            write_timeout: Duration::from_secs(2),
            waits: &TEST_WAITS,
            budget: Duration::from_secs(5),
        };
        // (a) Restbudget kleiner als der Einzel-Timeout -> beides wird gekürzt.
        let rest = Duration::from_millis(250);
        let capped = plan_within_budget(plan, rest).expect("Restbudget > 0");
        assert_eq!(capped.budget, rest, "Gesamtbudget = verbleibendes Budget");
        assert_eq!(capped.write_timeout, rest, "Timeout auf Restbudget gekürzt");
        // Versuche und Wartezeiten bleiben unangetastet: nur die *Dauer* wird
        // gekürzt, das Retry-Verhalten nicht.
        assert_eq!(capped.max_attempts, 3);
        assert_eq!(capped.waits, &TEST_WAITS);
        // (b) Restbudget größer als der Einzel-Timeout -> Plan bleibt ungekürzt.
        let roomy = plan_within_budget(plan, Duration::from_secs(30)).expect("Restbudget > 0");
        assert_eq!(roomy.budget, Duration::from_secs(5));
        assert_eq!(roomy.write_timeout, Duration::from_secs(2));
        // (c) Deadline abgelaufen -> kein Write darf starten.
        assert!(plan_within_budget(plan, Duration::ZERO).is_none());
    }

    /// Beweis B (deterministisch, ohne echte 30-S-Wartezeit): ein global sehr
    /// kleines Budget bei einem **riesigen** Write-Timeout. Der einzige Write,
    /// der startet, hängt; er kann nur durch den **gekürzten** Timeout enden,
    /// denn ungekürzt liefe er 30 s.
    ///
    /// Der Test behauptet **keine** Wandzeit, sondern zählt Aufrufe: genau ein
    /// Write, danach `skipped` für alle verbleibenden Charaktere. Die Kürzung
    /// selbst wird zusätzlich von `plan_within_budget_caps_budget_and_write_timeout`
    /// per Assertion bewiesen; eine entfernte Kürzung lässt **diesen** Test von
    /// ~0,6 s auf 30 s laufen (verifiziert per Mutationsprobe), nicht scheitern.
    #[tokio::test]
    async fn shutdown_logout_phase_shortens_last_write_to_remaining_budget() {
        let ctx = test_ctx().await;
        let online: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = calls.clone();
        let make_write = move |_id: &str| -> DisconnectLogout {
            let c = c2.clone();
            Box::new(move |_ts: i64| {
                let c = c.clone();
                Box::pin(async move {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    // Hängt: nur der gekürzte Timeout kann diesen Write beenden.
                    std::future::pending::<()>().await;
                    Ok(())
                }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let huge = LogoutRetryPlan {
            max_attempts: 3,
            write_timeout: Duration::from_secs(30),
            waits: &TEST_WAITS,
            budget: Duration::from_secs(30),
        };
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &online,
            huge,
            Duration::from_millis(40),
            &no_wait(),
            &make_write,
        )
        .await;
        // Genau ein Write kam zustande — der letzte zulässige. Er wurde auf das
        // Restbudget gekürzt, sonst hätte der hängende Write nicht beendet.
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "nur der erste Charakter erreicht die Deadline, alle anderen werden skipped"
        );
        assert_eq!(report.failed, 1, "der gekürzte Write endet per Timeout");
        assert_eq!(
            report.skipped, 3,
            "alle verbleibenden Charaktere zählen als skipped"
        );
        assert!(report.budget_exhausted);
        assert_eq!(
            report.retried, 0,
            "kein zweiter Versuch: Budget war aufgebraucht"
        );
    }

    /// `P-26`: `PersistRuntime` über einem echten Spool-Stamm, dessen
    /// `spool/`-Unterverzeichnis bewusst **fehlt**. Der Durable-Write
    /// (`publish_new_file` → `File::create`) schlägt dadurch deterministisch
    /// fehl — dasselbe Muster wie der bestehende Nachweis
    /// `spool::tests::failed_spool_write_sets_degraded_and_keeps_dirty_and_revision`.
    ///
    /// Keine echte Datenbank, keine Betriebssystemstörung, keine
    /// Rechteveränderung: es fehlt lediglich ein Verzeichnis.
    fn p26_runtime_without_spool_dir() -> (crate::spool::PersistRuntime, PathBuf, Arc<TestDirGuard>)
    {
        let dir = alloc_test_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let guard = Arc::new(TestDirGuard { path: dir.clone() });
        let rt = crate::spool::PersistRuntime::new(&dir, "ws").unwrap();
        std::fs::remove_dir_all(dir.join("spool")).unwrap();
        (rt, dir, guard)
    }

    /// Registriert `ids` als RAM-Spieler. Der Shutdown-Flush braucht keine
    /// Owner-Zuordnung; entscheidend ist nur die Anwesenheit in
    /// `world.players`, weil `persist_dirty_into` ausschließlich dort den
    /// Snapshot erfasst.
    async fn insert_players(shared: &crate::world::Shared, ids: &[&str]) {
        let mut world = shared.lock().await;
        for id in ids {
            let (ptx, _prx) = mpsc::unbounded_channel();
            world.players.insert(
                (*id).to_string(),
                crate::world::Player {
                    id: (*id).to_string(),
                    name: (*id).to_string(),
                    x: 0.0,
                    y: 0.0,
                    face: 0.0,
                    ping_ms: 0,
                    zone_id: 0,
                    hp: 100,
                    max_hp: 100,
                    lang: "de".into(),
                    account_id: 1,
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
                    effects: Default::default(),
                    cooldowns: Default::default(),
                    active_cast: None,
                    learned_abilities: Default::default(),
                    attributes: Default::default(),
                    max_hp_base: 100,
                    max_mana_base: 100,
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
    }

    /// `P-26` 1. Vollständig erfolgreiche Sicherung: Jeder gelistete Spieler
    /// erhält einen **dauerhaft veröffentlichten** Spool-Batch, es entsteht
    /// **kein** Fehlerergebnis, und der Shutdown darf als erfolgreich
    /// gemeldet werden.
    #[tokio::test]
    async fn p26_successful_forced_save_produces_no_persistence_error() {
        let ctx = test_ctx().await;
        insert_players(&ctx.shared, &["a", "b", "c"]).await;
        let online = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let make_write = |_id: &str| -> DisconnectLogout {
            Box::new(|_ts: i64| {
                Box::pin(async { Ok(()) }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(report.spool_failed, 0, "kein Save darf fehlschlagen");
        assert!(!report.snapshot_security_failed());
        assert_eq!(report.snapshot_security_error(), None);
        // Der Zustand ist nicht nur "gemeldet erfolgreich", sondern tatsächlich
        // dauerhaft im Spool: für jeden Spieler liegt eine offene Batch-Datei
        // mit der gesicherten Revision.
        for id in ["a", "b", "c"] {
            assert!(
                matches!(ctx.persist.pending_revision(id), Ok(Some(1))),
                "Spieler {id} hat keinen dauerhaften Spool-Batch"
            );
        }
    }

    /// `P-26` 2. Der forcierte Spool-Save schlägt fehl: Der Fehler wird je
    /// Spieler gezählt, die **übrigen** Spieler werden weiterverarbeitet, die
    /// Dirty-Bits bleiben erhalten (kein vorgetäuschter Erfolg), der Status ist
    /// `DEGRADED` und die Abschlussentscheidung meldet den Fehler.
    ///
    /// Zusätzlich fehlt für einen Spieler der direkte `logout_at`-Write
    /// (permanent): beide Fehlerklassen werden **getrennt** gezählt, derselbe
    /// Spieler wird **nicht doppelt** in die Sicherheitsentscheidung gezählt.
    #[tokio::test]
    async fn p26_failed_forced_save_is_counted_and_reaches_the_exit_decision() {
        let ctx = test_ctx().await;
        insert_players(&ctx.shared, &["1001", "1002", "1003"]).await;
        let (persist, _dir, _guard) = p26_runtime_without_spool_dir();
        let online = vec!["1001".to_string(), "1002".to_string(), "1003".to_string()];
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = calls.clone();
        let make_write = move |id: &str| -> DisconnectLogout {
            let id = id.to_string();
            let c = c2.clone();
            Box::new(move |_ts: i64| {
                let c = c.clone();
                let id = id.clone();
                Box::pin(async move {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if id == "1001" {
                        Err("db down".into())
                    } else {
                        Ok(())
                    }
                }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let report = shutdown_logout_phase(
            &persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            5,
            "ein einzelner Fehler darf die übrigen Spieler nicht überspringen: \
             3 Versuche für '1001' (begrenzter Retry) + je 1 für '1002'/'1003'"
        );
        assert_eq!(
            report.spool_failed, 3,
            "alle drei Saves sind nicht bestätigt gesichert"
        );
        assert_eq!(report.failed, 1, "nur '1001' scheitert am logout_at-Write");
        assert!(report.snapshot_security_failed());
        let err = report
            .snapshot_security_error()
            .expect("nicht bestätigte Sicherung muss ein Fehlerergebnis liefern");
        assert!(err.contains('3'), "Fehlermeldung nennt die Anzahl: {err}");
        assert!(
            err.contains("durable_snapshot_unconfirmed"),
            "neutrale Fehlerklasse fehlt: {err}"
        );
        for id in ["1001", "1002", "1003"] {
            assert!(
                !err.contains(id),
                "Fehlermeldung darf keinen Spielernamen nennen: {err}"
            );
        }
        assert_eq!(
            persist.status(),
            crate::spool::PersistStatus::Degraded,
            "der Betriebsstatus bleibt DEGRADED"
        );
        // Kein vorgetäuschter Erfolg: Dirty-Bits bleiben gesetzt, es existiert
        // keine offene Batch-Datei für diese Spieler.
        {
            let world = ctx.shared.lock().await;
            for id in ["1001", "1002", "1003"] {
                assert!(
                    !world.players[id].dirty.any(),
                    "unbestätigter Save darf Dirty nicht bereinigen ({id})"
                );
            }
        }
        for id in ["1001", "1002", "1003"] {
            // `Ok(Some(_))` würde einen bestätigten Batch behaupten. Bei
            // fehlendem Spool-Verzeichnis liefert die Spool-Lesung stattdessen
            // `Err` — beides belegt: **kein** bestätigter Batch vorhanden.
            assert!(
                !matches!(persist.pending_revision(id), Ok(Some(_))),
                "es darf kein scheinbar gesicherter Batch existieren ({id})"
            );
        }
    }

    /// `P-26` 3. Budgetablauf, `skipped` und ein Timeout des Logout-Writes
    /// können den forcierten Save **nicht** verhindern: Der Save liegt in der
    /// Schleife bewusst **vor** der Skip-Entscheidung. Mit Budget 0 wird kein
    /// einziger DB-Write gestartet (`skipped == online.len()`), der
    /// Sicherungszähler erfasst aber trotzdem **alle** Spieler.
    #[tokio::test]
    async fn p26_budget_exhaustion_does_not_prevent_the_forced_save() {
        let ctx = test_ctx().await;
        insert_players(&ctx.shared, &["a", "b", "c"]).await;
        let (persist, _dir, _guard) = p26_runtime_without_spool_dir();
        let online = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = calls.clone();
        let make_write = move |_id: &str| -> DisconnectLogout {
            let c = c2.clone();
            Box::new(move |_ts: i64| {
                let c = c.clone();
                Box::pin(async move {
                    c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let report = shutdown_logout_phase(
            &persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::ZERO,
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "nach Budgetablauf darf kein DB-Write starten"
        );
        assert_eq!(report.skipped, 3, "alle drei zählen als skipped");
        assert!(report.budget_exhausted);
        assert_eq!(
            report.spool_failed, 3,
            "der forcierte Save läuft unabhängig vom Budget für alle Spieler"
        );
        assert!(report.snapshot_security_failed());
    }

    /// `P-26` 4. Gescheiterter `logout_at`-Write bei **erfolgreicher**
    /// Snapshot-Sicherung ist **kein** ungesicherter Spielerzustand:
    /// `logout_at` gehört nicht zum Snapshot (§23), der Snapshot liegt
    /// dauerhaft im Spool und wird bei der Start-Recovery angewendet (§30).
    /// Der Shutdown darf hier als erfolgreich gemeldet werden.
    #[tokio::test]
    async fn p26_logout_failure_alone_is_no_unsecured_player_state() {
        let ctx = test_ctx().await;
        insert_players(&ctx.shared, &["dead", "recovered", "ok"]).await;
        let online = vec![
            "dead".to_string(),
            "recovered".to_string(),
            "ok".to_string(),
        ];
        let recovered_once = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let r2 = recovered_once.clone();
        let make_write = move |id: &str| -> DisconnectLogout {
            let id = id.to_string();
            let r = r2.clone();
            Box::new(move |_ts: i64| {
                let r = r.clone();
                let id = id.clone();
                Box::pin(async move {
                    match id.as_str() {
                        "dead" => Err("db down".into()),
                        "recovered" => {
                            if r.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                                Err("einmalig".into())
                            } else {
                                Ok(())
                            }
                        }
                        _ => Ok(()),
                    }
                }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(report.failed, 1, "nur 'dead' bleibt fehlgeschlagen");
        assert_eq!(
            report.retried, 2,
            "'dead' und 'recovered' brauchten jeweils mindestens einen Retry"
        );
        assert_eq!(
            report.spool_failed, 0,
            "der Snapshot wurde für alle drei Spieler gesichert"
        );
        assert!(
            !report.snapshot_security_failed(),
            "logout_at-Fehler ist kein ungesicherter Snapshot"
        );
        assert_eq!(report.snapshot_security_error(), None);
        // §41 Fall 2: Die Zustände bleiben lokal für die spätere Recovery
        // erhalten — jeder Spieler hat einen offenen Batch.
        for id in ["dead", "recovered", "ok"] {
            assert!(
                matches!(ctx.persist.pending_revision(id), Ok(Some(1))),
                "Batch von {id} bleibt für die Recovery erhalten"
            );
        }
    }

    /// `P-26` 5. Kein Fehlalarm: Ein Charakter, der zum Zeitpunkt des Flush
    /// nicht mehr in `world.players` steht, wurde zuvor bereits durch seinen
    /// Disconnect-Save dauerhaft gesichert (der Disconnect entfernt einen
    /// Player nur nach erfolgreichem Flush). `persist_dirty_into` liefert für
    /// ihn `Ok(())`; daraus darf **kein** Fehlerergebnis entstehen.
    #[tokio::test]
    async fn p26_player_removed_after_disconnect_is_not_an_unsecured_state() {
        let ctx = test_ctx().await;
        insert_players(&ctx.shared, &["live"]).await;
        // "gone" ist bewusst **nicht** in der World.
        let online = vec!["gone".to_string(), "live".to_string()];
        let make_write = |_id: &str| -> DisconnectLogout {
            Box::new(|_ts: i64| {
                Box::pin(async { Ok(()) }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let report = shutdown_logout_phase(
            &ctx.persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(
            report.spool_failed, 0,
            "ein bereits gesicherter, abwesender Charakter ist kein Fehlerfall"
        );
        assert_eq!(report.snapshot_security_error(), None);
        assert!(matches!(ctx.persist.pending_revision("live"), Ok(Some(1))));
    }

    /// `P-26` 6. Die Abschlussentscheidung selbst: Nur `spool_failed` erzeugt
    /// ein Fehlerergebnis. Reine Zählerentscheidung ohne DB und ohne Spool —
    /// sie ist die Produktionsfunktion, die `main.rs` nach dem Cleanup auswertet.
    #[test]
    fn p26_snapshot_security_decision_uses_only_the_forced_save_counter() {
        let base = ShutdownLogoutReport {
            retried: 0,
            failed: 0,
            skipped: 0,
            budget_exhausted: false,
            spool_failed: 0,
        };
        assert!(!base.snapshot_security_failed());
        assert_eq!(base.snapshot_security_error(), None);
        // Reiner `logout_at`-Fehler und reines Budgetüberschreiten ändern die
        // Sicherungsaussage nicht.
        let logout_only = ShutdownLogoutReport {
            retried: 4,
            failed: 3,
            skipped: 2,
            budget_exhausted: true,
            spool_failed: 0,
        };
        assert!(!logout_only.snapshot_security_failed());
        assert_eq!(logout_only.snapshot_security_error(), None);
        // Ein einziger nicht bestätigter Save genügt.
        let unconfirmed = ShutdownLogoutReport {
            spool_failed: 1,
            ..base
        };
        assert!(unconfirmed.snapshot_security_failed());
        let err = unconfirmed
            .snapshot_security_error()
            .expect("ein nicht bestätigter Save muss ein Fehlerergebnis liefern");
        assert!(err.contains('1'), "Anzahl fehlt: {err}");
        assert!(err.contains("durable_snapshot_unconfirmed"), "{err}");
    }

    /// `P-26` 7. Der Zähler ist **nicht** klebrig: Nach repariertem Spool
    /// sinkt er wieder auf 0, und derselbe Produktionspfad liefert kein
    /// Fehlerergebnis mehr. Damit ist belegt, dass die Entscheidung den
    /// tatsächlichen Sicherungsstand des jeweiligen Laufs beschreibt.
    #[tokio::test]
    async fn p26_counting_reflects_the_actual_save_result() {
        let ctx = test_ctx().await;
        insert_players(&ctx.shared, &["a"]).await;
        let online = vec!["a".to_string()];
        let make_write = |_id: &str| -> DisconnectLogout {
            Box::new(|_ts: i64| {
                Box::pin(async { Ok(()) }) as BoxFuture<'static, Result<(), String>>
            })
        };
        let (persist, dir, _guard) = p26_runtime_without_spool_dir();
        let failed = shutdown_logout_phase(
            &persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(failed.spool_failed, 1);
        assert!(failed.snapshot_security_failed());
        // Spool-Verzeichnis wiederherstellen: derselbe Produktionspfad meldet
        // jetzt eine bestätigte Sicherung.
        std::fs::create_dir_all(dir.join("spool")).unwrap();
        let ok = shutdown_logout_phase(
            &persist,
            &ctx.shared,
            &online,
            TEST_PLAN,
            Duration::from_secs(5),
            &no_wait(),
            &make_write,
        )
        .await;
        assert_eq!(ok.spool_failed, 0, "nach repariertem Spool kein Fehler");
        assert!(!ok.snapshot_security_failed());
        assert_eq!(ok.snapshot_security_error(), None);
    }

    /// Registriert einen RAM-Player **mit** Owner-Zuordnung (Voraussetzung für
    /// `finish_owner`: die Eigentümerprüfung läuft vor allem Weiteren).
    async fn insert_owned_hero(ctx: &Ctx) {
        let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
        let (ptx, _prx) = mpsc::unbounded_channel();
        let mut world = ctx.shared.lock().await;
        world.players.insert(
            "hero".into(),
            crate::world::Player {
                id: "hero".into(),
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
        world.by_conn.insert(7, "hero".into());
        world.closers.insert(7, close_tx);
    }

    /// 6. + 7. + 12. Nach endgültigem Fehlschlag läuft der Cleanup weiter, der
    /// globale Persistenzstatus wird auf `Degraded` gesetzt, und **kein**
    /// Spool-/Dirty-Reparaturpfad für `logout_at` wird ausgelöst: Der
    /// RAM-Zustand des Players bleibt in Dirty-Flags und Revision unverändert.
    #[tokio::test]
    async fn logout_write_failure_continues_cleanup_and_sets_degraded() {
        let ctx = test_ctx().await;
        insert_owned_hero(&ctx).await;
        assert_ne!(
            ctx.persist.status(),
            crate::spool::PersistStatus::Degraded,
            "Ausgangslage: nicht degradiert"
        );
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = calls.clone();
        let logout: DisconnectLogout = Box::new(move |_ts: i64| {
            let c = c2.clone();
            Box::pin(async move {
                c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err("Verbindung nicht erreichbar".into())
            }) as BoxFuture<'static, Result<(), String>>
        });
        // Flush erfolgreich (Snapshot ok), damit der Spool-Cleanup-Zweig
        // (`disconnect_conn`) betroffen ist.
        let flush: DisconnectFlush = Box::new(|| Box::pin(async { Ok(()) }));
        let released = finish_owner(&ctx, 7, "hero", flush, logout).await;
        assert!(
            released,
            "Cleanup muss nach endgültigem Fehler weiterlaufen"
        );
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            3,
            "begrenzte Versuche müssen alle stattgefunden haben"
        );
        // 7) Degraded erst nach der Erschöpfung.
        assert_eq!(
            ctx.persist.status(),
            crate::spool::PersistStatus::Degraded,
            "globaler Persistenzstatus muss nach endgültigem Fehler gesetzt sein"
        );
        {
            let world = ctx.shared.lock().await;
            assert!(!world.by_conn.contains_key(&7), "Owner-Zuordnung entfernt");
            assert!(!world.players.contains_key("hero"), "Player-Cleanup lief");
        }
        // 12) Kein Spool-/Dirty-Reparaturpfad: Revision und Dirty-Flags des
        // Players wurden vom fehlgeschlagenen Logout-Write nicht verändert.
        assert!(
            matches!(ctx.persist.pending_revision("hero"), Ok(None)),
            "der Logout-Retry darf keinen Spool-Batch erzeugen"
        );
    }

    /// 13. Der Retry verändert die Takeover-/Owner-Invarianten nicht: Er läuft
    /// vollständig **innerhalb** des gehaltenen per-player-Gates, und ein
    /// verdrängter Owner schreibt **kein** `logout_at`.
    #[tokio::test]
    async fn logout_retry_preserves_owner_and_takeover_invariants() {
        let ctx = test_ctx().await;
        insert_owned_hero(&ctx).await;
        // Ein neuer Login übernimmt während des Disconnect-Flushes (Takeover).
        let entered_tx = std::sync::Arc::new(std::sync::Mutex::new(Some({
            let (tx, _rx) = tokio::sync::oneshot::channel::<()>();
            tx
        })));
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let entered = entered_tx.clone();
        let logout_called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = logout_called.clone();
        let logout: DisconnectLogout = Box::new(move |_ts: i64| {
            let seen = seen.clone();
            Box::pin(async move {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }) as BoxFuture<'static, Result<(), String>>
        });
        let flush: DisconnectFlush = Box::new({
            let entered = entered.clone();
            let release = release.clone();
            move || {
                let entered = entered.clone();
                let release = release.clone();
                Box::pin(async move {
                    // Warten, bis der Takeover den neuen Owner gesetzt hat.
                    if let Some(tx) = entered.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    release.notified().await;
                    Ok(())
                }) as BoxFuture<'static, Result<(), String>>
            }
        });
        let task = {
            let ctx = ctx.clone();
            tokio::spawn(async move { finish_owner(&ctx, 7, "hero", flush, logout).await })
        };
        // Takeover: eine neue Verbindung übernimmt den RAM-Player. Der
        // Player ist nicht `Clone`, deshalb wird er für den Commit entfernt und
        // unmittelbar wieder eingesetzt (entspricht dem AUTH-03A-Muster der
        // Bestandstests).
        {
            let (new_tx, _new_rx) = mpsc::unbounded_channel();
            let mut world = ctx.shared.lock().await;
            // Der RAM-Player bleibt unangetastet; der Commit übernimmt ihn und
            // aktualisiert nur die verbindungsbezogenen Felder.
            let candidate = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 0.0,
                y: 0.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 1,
                max_hp: 100,
                lang: "de".into(),
                account_id: 7,
                session_id: "sess-2".into(),
                entities: Default::default(),
                last_activity: std::time::Instant::now(),
                tx: new_tx.clone(),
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
            };
            let outcome = crate::world::commit_login(
                &mut world,
                8,
                candidate,
                crate::world::ConnectionFields {
                    tx: new_tx,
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
        release.notify_one();
        let cleaned = task.await.unwrap();
        assert!(
            !logout_called.load(std::sync::atomic::Ordering::SeqCst),
            "ein verdrängter Owner darf kein logout_at schreiben"
        );
        assert!(!cleaned, "verdrängte Verbindung meldet kein Player-Cleanup");
        {
            let world = ctx.shared.lock().await;
            assert!(
                crate::world::is_owner(&world, 8, "hero"),
                "neuer Owner aktiv"
            );
            assert!(!world.by_conn.contains_key(&7), "alte conn_id entfernt");
            assert_eq!(world.by_conn.len(), 1, "genau ein Owner");
            assert!(world.players.contains_key("hero"), "Player erhalten");
            assert_eq!(world.players["hero"].session_id, "sess-2");
        }
    }

    /// AUTH-03: Ein WebSocket-Lesefehler beendet die Schleife kontrolliert
    /// AUTH-03: Ein WebSocket-Lesefehler beendet die Schleife kontrolliert
    /// (kein vorzeitiges `?`) — der zentrale Cleanup-Pfad läuft danach immer.
    /// Geprüft wird die Sequenz read_loop -> finish_conn: der Lesefehler
    /// überspringt das Cleanup nicht, und das Cleanup arbeitet
    /// verbindungsspezifisch.
    #[tokio::test]
    async fn read_error_runs_through_central_cleanup() {
        let ctx = test_ctx().await;
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut guard = crate::security::ConnGuard::default();
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let read_error = futures_util::stream::iter(vec![Err::<Message, tungstenite::Error>(
            tungstenite::Error::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "read error",
            )),
        )]);
        // Schleife kehrt kontrolliert zurück (kein Err, kein Abbruch per `?`).
        read_loop(&ctx, &tx, 4242, &mut guard, &sec_cfg, read_error).await;
        // Der Endpfad läuft danach für dieselbe conn_id …
        finish_conn(&ctx, 4242).await;
        {
            let world = ctx.shared.lock().await;
            // … und entfernt für eine nie eingeloggte Verbindung nichts.
            assert!(world.players.is_empty());
            assert!(world.by_conn.is_empty());
            assert!(!world.closers.contains_key(&4242));
            assert!(!world.peer_addrs.contains_key(&4242));
        }
        // Gleicher Pfad für eine Eigentümer-Verbindung: Spieler-Cleanup läuft.
        {
            let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
            let mut world = ctx.shared.lock().await;
            world.closers.insert(77, close_tx);
            world.peer_addrs.insert(77, "203.0.113.7".to_string());
            let (ptx, _prx) = mpsc::unbounded_channel();
            let p = crate::world::Player {
                id: "hero".into(),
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
            };
            world.players.insert("hero".into(), p);
            world.by_conn.insert(77, "hero".into());
        }
        finish_conn(&ctx, 77).await;
        let world = ctx.shared.lock().await;
        assert!(
            !world.players.contains_key("hero"),
            "Player nicht bereinigt"
        );
        assert!(!world.by_conn.contains_key(&77));
        assert!(!world.closers.contains_key(&77));
        // Peer-Adresse nur im RAM, verlässt sie beim Verbindungsende.
        assert!(!world.peer_addrs.contains_key(&77));
    }

    /// AUTH-03 (Interleaving): Takeover WÄHREND eines laufenden
    /// Disconnect-Flushs der alten Verbindung.
    ///
    /// Reihenfolge: alter Owner beginnt den Disconnect → der echte
    /// Persistenzpfad wird zwischen Snapshot-Erfassung und Write angehalten →
    /// neuer Owner übernimmt und mutiert den Player → der alte Persistenzvorgang
    /// läuft weiter.
    ///
    /// Erwartung: kein `logout_at` für die weiterhin aktive Sitzung, neuer
    /// Owner und Player bleiben bestehen, und Dirty-State/Revision des neuen
    /// Owners bleiben korrekt (§15/§39: der ältere Snapshot darf die
    /// Revision nicht zurücksetzen und den Dirty-Status nicht löschen).
    #[tokio::test]
    async fn takeover_during_persist_flush_skips_logout_and_keeps_new_owner() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let ctx = test_ctx().await;
        {
            let mut world = ctx.shared.lock().await;
            let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: "hero".into(),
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
                persist_revision: 7,
            };
            p.last_activity = std::time::Instant::now();
            world.players.insert("hero".into(), p);
            world.by_conn.insert(7, "hero".into());
            world.closers.insert(7, close_tx);
            world.peer_addrs.insert(7, "203.0.113.7".to_string());
        }
        // Gruppe: `on_disconnect` darf für die verdrängte Sitzung nicht laufen.
        let gid = {
            let mut groups = ctx.groups.lock().await;
            groups
                .create_group("hero", std::time::Instant::now())
                .unwrap()
        };
        // Laufzeitänderung der ALTEN Sitzung -> Position dirty, Generation 1.
        crate::handlers::handle_move(
            &ctx.shared,
            7,
            &serde_json::json!({"dir": [1.0, 0.0]}),
            1000,
            5.0,
        )
        .await;
        let (x_before, gen_before) = {
            let world = ctx.shared.lock().await;
            let p = &world.players["hero"];
            (p.x, p.persist_generation)
        };
        assert!(gen_before >= 1, "Ausgangslage ohne dirty Player");

        // Flush-Effekt: echter zentraler Persistenzpfad, aber die Phase-2
        // (durable Write) wird angehalten, während Phase 1 den Snapshot bereits
        // unter der World-Sperre erfasst hat.
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let release_flush = release.clone();
        let shared = ctx.shared.clone();
        let spool = ctx.persist.spool().clone();
        let flush: DisconnectFlush = Box::new(move || {
            let shared = shared.clone();
            let spool = spool.clone();
            let release = release_flush.clone();
            Box::pin(async move {
                let res = crate::persist::persist_dirty_into(
                    &shared,
                    "hero",
                    true,
                    |snapshot| async move {
                        // Snapshot liegt vor, der Schreibvorgang wartet.
                        let _ = entered_tx.send(());
                        release.notified().await;
                        spool.write_batch(&snapshot)
                    },
                )
                .await;
                res
            })
        });
        let logout_called = std::sync::Arc::new(AtomicBool::new(false));
        let seen = logout_called.clone();
        let logout: DisconnectLogout = Box::new(move |_logout_at| {
            let seen = seen.clone();
            Box::pin(async move {
                seen.store(true, Ordering::SeqCst);
                Ok(())
            })
        });

        // Alter Owner beginnt den Disconnect (läuft in den Flush hinein).
        let task = {
            let ctx = ctx.clone();
            tokio::spawn(async move { finish_owner(&ctx, 7, "hero", flush, logout).await })
        };
        entered_rx
            .await
            .expect("Flush nicht erreicht — Disconnect übersprungen");

        // Neuer Owner übernimmt, während der alte Schreibvorgang wartet …
        {
            let mut world = ctx.shared.lock().await;
            let (new_tx, _new_rx) = mpsc::unbounded_channel();
            let mut candidate = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 999.0,
                y: 999.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 1,
                max_hp: 100,
                lang: "de".into(),
                account_id: 7,
                session_id: "sess-2".into(),
                entities: Default::default(),
                last_activity: std::time::Instant::now(),
                tx: new_tx.clone(),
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
            };
            candidate.last_activity = std::time::Instant::now();
            let outcome = crate::world::commit_login(
                &mut world,
                8,
                candidate,
                crate::world::ConnectionFields {
                    tx: new_tx,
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
        // … und mutiert den Player (eigene Sitzung, höhere Generation).
        crate::handlers::handle_move(
            &ctx.shared,
            8,
            &serde_json::json!({"dir": [0.0, 1.0]}),
            1000,
            5.0,
        )
        .await;
        // Erwartungswerte des neuen Owners festhalten (unveränderter RAM-Stand).
        let expected = {
            let world = ctx.shared.lock().await;
            let p = &world.players["hero"];
            (p.x, p.y, p.hp, p.persist_generation)
        };

        // Alter Persistenzvorgang wird fortgesetzt.
        release.notify_one();
        let cleaned = task.await.unwrap();

        // Kein `logout_at` für die weiterhin aktive Sitzung.
        assert!(
            !logout_called.load(Ordering::SeqCst),
            "logout_at wurde für die aktive Sitzung des neuen Owners geschrieben"
        );
        assert!(
            !cleaned,
            "verdrängte Verbindung darf kein Player-Cleanup melden"
        );

        let world = ctx.shared.lock().await;
        // Neuer Owner und Player bleiben bestehen.
        assert!(world.players.contains_key("hero"), "Player entfernt");
        assert!(crate::world::is_owner(&world, 8, "hero"));
        assert!(!world.by_conn.contains_key(&7));
        assert_eq!(world.by_conn.len(), 1);
        // RAM-Zustand des neuen Owners unangetastet vom alten Snapshot.
        let p = &world.players["hero"];
        assert_eq!(
            (p.x, p.y),
            (expected.0, expected.1),
            "Position überschrieben"
        );
        assert_eq!(p.x, x_before, "x-Position des neuen Owners verändert");
        assert!(p.y > 0.0, "Bewegung des neuen Owners fehlt");
        assert_eq!(p.hp, 100, "HP des neuen Owners überschrieben");
        assert_eq!(p.session_id, "sess-2");
        // §39: Revision folgt dem durable Stand (hier: RAM 7 -> Snapshot 8)
        // und wird NICHT auf den alten Stand zurückgesetzt.
        assert_eq!(p.persist_revision, 8, "Persistenzrevision regressiert");
        // §15: der ältere Snapshot (Generation 1) darf den Dirty-Status des
        // neuen Owners (Generation 2) NICHT löschen — der neuere RAM-Zustand
        // geht damit nicht verloren.
        assert_eq!(p.persist_generation, 2, "Generation unerwartet verändert");
        assert!(
            p.dirty.is_dirty(crate::persist::PersistComponent::Position),
            "Dirty-Status des neuen Owners wurde vom alten Flush gelöscht"
        );
        drop(world);

        // Gruppenstatus unangetastet (on_disconnect lief nicht).
        let groups = ctx.groups.lock().await;
        assert!(
            groups.get_group(gid).unwrap().members["hero"].online,
            "Gruppenstatus des neuen Owners auf offline gesetzt"
        );
    }

    /// AUTH-03 (Restfenster `logout_at`): Der `logout_at`-Write wird VOR
    /// seinem Abschluss blockiert; währenddessen startet ein neuer Login, der
    /// über dasselbe per-player-Gate den Commit ausführen will.
    ///
    /// Deterministisch (nur Gates/Kanäle, kein Sleep):
    /// 1. Eigentümerprüfung unmittelbar vor `logout_at` läuft durch,
    /// 2. der DB-Write blockiert,
    /// 3. der neue Login wartet am Gate und schließt den Commit NICHT ab,
    /// 4. nach Freigabe: Logout-Write → DB-Reset des Logins → Commit,
    /// 5. Endzustand: neuer Owner aktiv und `logout_at = NULL` (der
    ///    Disconnect-Commit schließt vorher vollständig ab, der Login
    ///    registriert danach neu).
    #[tokio::test]
    async fn login_waits_for_logout_write_and_leaves_no_active_logout() {
        let ctx = test_ctx().await;
        {
            let mut world = ctx.shared.lock().await;
            let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: "hero".into(),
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
                persist_revision: 7,
            };
            p.last_activity = std::time::Instant::now();
            world.players.insert("hero".into(), p);
            world.by_conn.insert(7, "hero".into());
            world.closers.insert(7, close_tx);
        }

        // Fake-DB-Spalte `logout_at` + Reihenfolge-Protokoll.
        let column = std::sync::Arc::new(std::sync::Mutex::new(None::<i64>));
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::<&'static str>::new()));
        let shared = ctx.shared.clone();
        let spool = ctx.persist.spool().clone();
        let order_flush = order.clone();
        // Alter Owner: Disconnect-Commit mit echtem Persistenzpfad …
        let flush: DisconnectFlush = Box::new(move || {
            let shared = shared.clone();
            let spool = spool.clone();
            let order = order_flush.clone();
            Box::pin(async move {
                let res = crate::persist::persist_dirty_into(
                    &shared,
                    "hero",
                    true,
                    |snapshot| async move { spool.write_batch(&snapshot) },
                )
                .await;
                order.lock().unwrap().push("flush_done");
                res
            })
        });
        // … und blockierendem `logout_at`-Write.
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let release = std::sync::Arc::new(tokio::sync::Notify::new());
        let release_write = release.clone();
        let column_logout = column.clone();
        let order_logout = order.clone();
        // Der Write-Typ ist `Fn` (mehrere Versuche möglich), deshalb wird der
        // einmalige Signal-Sender pro Aufruf entnommen statt bewegt.
        let entered = std::sync::Arc::new(std::sync::Mutex::new(Some(entered_tx)));
        let logout: DisconnectLogout = Box::new(move |logout_at| {
            let column = column_logout.clone();
            let order = order_logout.clone();
            let release = release_write.clone();
            let entered = entered.clone();
            Box::pin(async move {
                // Eigentümerprüfung (2) ist passiert, der Write startet …
                order.lock().unwrap().push("logout_write_start");
                if let Some(tx) = entered.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                release.notified().await;
                // … und landet erst hier vollständig in der DB.
                order.lock().unwrap().push("logout_write_done");
                *column.lock().unwrap() = Some(logout_at);
                Ok(())
            })
        });
        let disconnect = {
            let ctx = ctx.clone();
            tokio::spawn(async move { finish_owner(&ctx, 7, "hero", flush, logout).await })
        };

        // Der Write blockiert: die Prüfung davor ist durchgelaufen.
        entered_rx.await.expect("Logout-Write nicht erreicht");
        assert_eq!(
            *order.lock().unwrap(),
            vec!["flush_done", "logout_write_start"]
        );

        // Neuer Login startet und nimmt dasselbe per-player-Gate (wie
        // `handle_hello`). Der Marker VOR dem Gate-Lock zeigt, dass er läuft.
        let login = {
            let ctx = ctx.clone();
            let order = order.clone();
            let column = column.clone();
            tokio::spawn(async move {
                order.lock().unwrap().push("login_started");
                let gate = ctx.persist.player_gate("hero").await;
                let _g = gate.lock_owned().await;
                // Simulierter DB-Reset des Logins (db::save_progression(..., None)).
                let _ = column.lock().unwrap().take();
                order.lock().unwrap().push("login_db_reset");
                let (new_tx, _new_rx) = mpsc::unbounded_channel();
                let mut world = ctx.shared.lock().await;
                let mut candidate = crate::world::Player {
                    id: "hero".into(),
                    name: "hero".into(),
                    x: 999.0,
                    y: 999.0,
                    face: 0.0,
                    ping_ms: 0,
                    zone_id: 0,
                    hp: 1,
                    max_hp: 100,
                    lang: "de".into(),
                    account_id: 7,
                    session_id: "sess-2".into(),
                    entities: Default::default(),
                    last_activity: std::time::Instant::now(),
                    tx: new_tx.clone(),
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
                };
                candidate.last_activity = std::time::Instant::now();
                let outcome = crate::world::commit_login(
                    &mut world,
                    8,
                    candidate,
                    crate::world::ConnectionFields {
                        tx: new_tx,
                        session_id: "sess-2".into(),
                        lang: "de".into(),
                    },
                );
                order.lock().unwrap().push("commit");
                outcome
            })
        };

        // Warten, bis der Login läuft — und belegen, dass er am Gate steht.
        loop {
            if order.lock().unwrap().contains(&"login_started") {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            *order.lock().unwrap(),
            vec!["flush_done", "logout_write_start", "login_started"],
            "Login passierte das Gate, obwohl der Logout-Write lief"
        );

        // Interleaving kontrolliert freigeben. Der Disconnect-Commit läuft
        // vollständig durch (er war beim Start des Logins noch Eigentümer),
        // erst danach kommt der Login am Gate vorbei.
        release.notify_one();
        assert!(
            disconnect.await.unwrap(),
            "Eigentümer-Disconnect muss seinen Commit vollständig abschließen"
        );
        assert_eq!(
            login.await.unwrap().unwrap(),
            crate::world::CommitOutcome::Registered,
            "Login muss nach dem Disconnect-Commit neu registrieren"
        );

        // Reihenfolge garantiert: Logout-Write VOR dem DB-Reset des Logins.
        assert_eq!(
            *order.lock().unwrap(),
            vec![
                "flush_done",
                "logout_write_start",
                "login_started",
                "logout_write_done",
                "login_db_reset",
                "commit"
            ]
        );
        // Endzustand: neuer Owner aktiv, kein wirksames logout_at.
        let world = ctx.shared.lock().await;
        assert!(crate::world::is_owner(&world, 8, "hero"));
        assert!(!world.by_conn.contains_key(&7));
        assert_eq!(world.by_conn.len(), 1);
        assert!(world.players.contains_key("hero"));
        assert_eq!(world.players["hero"].session_id, "sess-2");
        drop(world);
        assert_eq!(
            *column.lock().unwrap(),
            None,
            "logout_at markiert die aktive Sitzung des neuen Owners"
        );
    }

    /// `P-18`: Der **erfolgreiche** Disconnect-Save erfasst die laufenden
    /// Cooldowns, bevor der Player entfernt wird. Geprüft wird die tatsächlich
    /// geschriebene Spool-Datei (Drahtformat), nicht ein Mock.
    ///
    /// Der Spool-Drain nach MariaDB ist hier **nicht** Teil der Prüfung; es wird
    /// ausdrücklich keine echte SQL-Ausführung behauptet.
    #[tokio::test]
    async fn p18_successful_disconnect_save_captures_cooldowns_before_player_removal() {
        let ctx = test_ctx().await;
        let ready_at =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_123);
        {
            let mut world = ctx.shared.lock().await;
            let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 11.0,
                y: 22.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 77,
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
                exp: 900,
                free_attr_points: 0,
                rested_pool: 0,
                idia: 555,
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
                persist_revision: 12,
            };
            p.cooldowns.insert("fire_bolt".into(), ready_at);
            p.last_activity = std::time::Instant::now();
            world.players.insert("hero".into(), p);
            world.by_conn.insert(7, "hero".into());
            world.closers.insert(7, close_tx);
        }
        let flush_persist = ctx.persist.clone();
        let flush_shared = ctx.shared.clone();
        let flush: DisconnectFlush = Box::new(move || {
            let persist = flush_persist.clone();
            let shared = flush_shared.clone();
            Box::pin(async move {
                persist
                    .persist_player_gate_held(&shared, "hero", true)
                    .await
            })
        });
        let logout: DisconnectLogout = Box::new(move |_ts| Box::pin(async move { Ok(()) }));

        assert!(
            finish_owner(&ctx, 7, "hero", flush, logout).await,
            "Eigentümer-Disconnect muss den Commit abschließen"
        );

        // Player ist nach erfolgreichem Save entfernt (unverändert).
        {
            let world = ctx.shared.lock().await;
            assert!(
                !world.players.contains_key("hero"),
                "Nach erfolgreichem Flush wird der Player entfernt"
            );
        }

        // Die geschriebene Spool-Datei enthält den Ablaufzeitpunkt.
        let spool_dir = ctx.persist.spool().base_dir.join("spool");
        let files: Vec<_> = std::fs::read_dir(&spool_dir)
            .expect("Spool-Verzeichnis lesbar")
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        assert_eq!(files.len(), 1, "genau eine Batch-Datei erwartet");
        let raw = std::fs::read_to_string(&files[0]).expect("Batch-Datei lesbar");
        let value: serde_json::Value = serde_json::from_str(&raw).expect("Batch ist valides JSON");
        let cooldowns = &value["entries"][0]["cooldowns"];
        assert_eq!(cooldowns["fire_bolt"], 1_700_000_000_123i64);
        assert_eq!(
            cooldowns.as_object().unwrap().len(),
            1,
            "nur der laufende Cooldown wird gespeichert"
        );
    }

    /// `P-18`: Nach **fehlgeschlagenem** Disconnect-Save bleibt der Player im
    /// autoritativen RAM (§16) und die **Cooldowns bleiben erhalten**. Der
    /// nachfolgende Login adoptiert diesen Player — ein aus einer DB-Zeile
    /// gebauter Kandidat (leere Cooldown-Map) darf ihn nicht ersetzen.
    ///
    /// **Grenze der Aussage:** Geprüft wird der RAM-Übernahmepfad
    /// (`commit_login` → `Adopted`) nach einem **fehlgeschlagenen** Save. Das ist
    /// **kein** DB-/Login-Roundtrip: die Cooldowns werden hier bewusst **nicht**
    /// über die Datenbank geladen. Der Roundtrip über `character_cooldowns`
    /// (Snapshot → Drain → `load_character_cooldowns` → Kandidat) ist damit
    /// **nicht** abgedeckt und bleibt von der echten MariaDB-Integration abhängig.
    #[tokio::test]
    async fn p18_failed_disconnect_save_keeps_cooldowns_and_ram_adoption_keeps_them() {
        let ctx = test_ctx().await;
        let ready_at =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_500);
        {
            let mut world = ctx.shared.lock().await;
            let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 11.0,
                y: 22.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 77,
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
                exp: 900,
                free_attr_points: 0,
                rested_pool: 0,
                idia: 555,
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
                persist_revision: 12,
            };
            p.cooldowns.insert("fire_bolt".into(), ready_at);
            p.mark_dirty(crate::persist::PersistComponent::Progression);
            world.players.insert("hero".into(), p);
            world.by_conn.insert(7, "hero".into());
            world.closers.insert(7, close_tx);
        }
        // Spool-Verzeichnis unbenutzbar machen: der Save schlägt fehl.
        let spool_dir = ctx.persist.spool().base_dir.join("spool");
        let _ = std::fs::remove_dir_all(&spool_dir);
        let _ = std::fs::write(&spool_dir, "kein verzeichnis");
        let flush_persist = ctx.persist.clone();
        let flush_shared = ctx.shared.clone();
        let flush: DisconnectFlush = Box::new(move || {
            let persist = flush_persist.clone();
            let shared = flush_shared.clone();
            Box::pin(async move {
                persist
                    .persist_player_gate_held(&shared, "hero", true)
                    .await
            })
        });
        let logout: DisconnectLogout = Box::new(move |_ts| Box::pin(async move { Ok(()) }));
        assert!(finish_owner(&ctx, 7, "hero", flush, logout).await);

        // §16: Player bleibt im RAM — **mit** seinen Cooldowns.
        {
            let world = ctx.shared.lock().await;
            let p = world.players.get("hero").expect("Player bleibt im RAM");
            assert_eq!(
                p.cooldowns.get("fire_bolt").copied(),
                Some(ready_at),
                "Cooldown bleibt im autoritativen RAM erhalten"
            );
        }

        // Der Login übernimmt denselben RAM-Player (`Adopted`).
        let gate = ctx.persist.player_gate("hero").await;
        let _g = gate.lock_owned().await;
        let (new_tx, _new_rx) = mpsc::unbounded_channel();
        let candidate = crate::world::Player {
            id: "hero".into(),
            name: "hero".into(),
            x: 0.0,
            y: 0.0,
            face: 0.0,
            ping_ms: 0,
            zone_id: 0,
            hp: 1,
            max_hp: 1,
            lang: "de".into(),
            account_id: 7,
            session_id: "sess-2".into(),
            entities: Default::default(),
            last_activity: std::time::Instant::now(),
            tx: new_tx.clone(),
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
            mana: 1,
            max_mana: 1,
            effects: Vec::new(),
            // Der Kandidat aus der DB-Zeile hätte **keine** Cooldowns.
            cooldowns: Default::default(),
            active_cast: None,
            learned_abilities: Default::default(),
            attributes: Default::default(),
            max_hp_base: 1,
            max_mana_base: 1,
            sitting: false,
            hp_regen_bonus: 0.0,
            mana_regen_bonus: 0.0,
            hp_regen_carry: 0.0,
            mana_regen_carry: 0.0,
            inventory: Default::default(),
            quests: Default::default(),
            dirty: Default::default(),
            persist_generation: 0,
            persist_revision: 99,
        };
        {
            let mut world = ctx.shared.lock().await;
            let outcome = crate::world::commit_login(
                &mut world,
                8,
                candidate,
                crate::world::ConnectionFields {
                    tx: new_tx,
                    session_id: "sess-2".into(),
                    lang: "de".into(),
                },
            )
            .expect("RAM-Player wird übernommen");
            assert_eq!(outcome, crate::world::CommitOutcome::Adopted);
            let p = &world.players["hero"];
            assert_eq!(
                p.cooldowns.get("fire_bolt").copied(),
                Some(ready_at),
                "Adoption darf die Cooldowns nicht leeren"
            );
            assert_eq!(p.persist_revision, 12, "RAM-Revision bleibt maßgeblich");
        }
    }

    /// AUTH-03 (Login nach fehlgeschlagenem Disconnect-Flush, Teil 1): Der
    /// Disconnect-Save scheitert. Der Player muss im autoritativen RAM
    /// BLEIBEN (docs/Player_Persistenz.md §16) und der am Gate wartende Login
    /// muss ihn übernehmen — darf aber keinen aus einer älteren DB-Zeile
    /// gebauten Player als aktive Instanz registrieren.
    #[tokio::test]
    async fn failed_disconnect_flush_retains_ram_player_and_login_adopts_it() {
        let ctx = test_ctx().await;
        {
            let mut world = ctx.shared.lock().await;
            let (close_tx, _close_rx) = tokio::sync::oneshot::channel::<()>();
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 11.0,
                y: 22.0,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: 77,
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
                exp: 900,
                free_attr_points: 0,
                rested_pool: 0,
                idia: 555,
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
                persist_revision: 12,
            };
            p.last_activity = std::time::Instant::now();
            p.mark_dirty(crate::persist::PersistComponent::Position);
            p.mark_dirty(crate::persist::PersistComponent::Idia);
            world.players.insert("hero".into(), p);
            world.by_conn.insert(7, "hero".into());
            world.closers.insert(7, close_tx);
        }
        // Spool-Verzeichnis unbenutzbar machen: der Snapshot kann nicht
        // geschrieben werden (`write_batch` schlägt fehl).
        let spool_dir = ctx.persist.spool().base_dir.join("spool");
        let _ = std::fs::remove_dir_all(&spool_dir);
        let _ = std::fs::write(&spool_dir, "kein verzeichnis");
        let flush_persist = ctx.persist.clone();
        let flush_shared = ctx.shared.clone();
        let flush: DisconnectFlush = Box::new(move || {
            let persist = flush_persist.clone();
            let shared = flush_shared.clone();
            Box::pin(async move {
                persist
                    .persist_player_gate_held(&shared, "hero", true)
                    .await
            })
        });
        let logout: DisconnectLogout = Box::new(move |_ts| Box::pin(async move { Ok(()) }));
        // Der Disconnect-Commit läuft komplett (er war Eigentümer).
        assert!(
            finish_owner(&ctx, 7, "hero", flush, logout).await,
            "Eigentümer-Disconnect muss den Commit abschließen"
        );
        {
            // §16: Player bleibt im RAM, Dirty-State/Revision unverändert,
            // nur die Eigentümerschaft ist freigegeben.
            let world = ctx.shared.lock().await;
            let p = world
                .players
                .get("hero")
                .expect("Player muss im RAM bleiben");
            assert_eq!((p.x, p.y, p.hp, p.idia), (11.0, 22.0, 77, 555));
            assert_eq!(p.persist_revision, 12);
            assert_eq!(p.persist_generation, 2);
            assert!(p.dirty.is_dirty(crate::persist::PersistComponent::Position));
            assert!(p.dirty.is_dirty(crate::persist::PersistComponent::Idia));
            assert!(world.by_conn.is_empty(), "Eigentümerschaft muss frei sein");
        }
        // Der Login (am selben Gate, wie handle_hello) übernimmt den RAM-Player.
        let gate = ctx.persist.player_gate("hero").await;
        let _g = gate.lock_owned().await;
        let (new_tx, _new_rx) = mpsc::unbounded_channel();
        let mut candidate = crate::world::Player {
            id: "hero".into(),
            name: "hero".into(),
            x: 0.0,
            y: 0.0,
            face: 0.0,
            ping_ms: 0,
            zone_id: 0,
            hp: 1,
            max_hp: 1,
            lang: "de".into(),
            account_id: 7,
            session_id: "sess-2".into(),
            entities: Default::default(),
            last_activity: std::time::Instant::now(),
            tx: new_tx.clone(),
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
            mana: 1,
            max_mana: 1,
            effects: Vec::new(),
            cooldowns: Default::default(),
            active_cast: None,
            learned_abilities: Default::default(),
            attributes: Default::default(),
            max_hp_base: 1,
            max_mana_base: 1,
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
        candidate.last_activity = std::time::Instant::now();
        let outcome = {
            let mut world = ctx.shared.lock().await;
            crate::world::commit_login(
                &mut world,
                8,
                candidate,
                crate::world::ConnectionFields {
                    tx: new_tx,
                    session_id: "sess-2".into(),
                    lang: "de".into(),
                },
            )
            .unwrap()
        };
        assert_eq!(outcome, crate::world::CommitOutcome::Adopted);
        let world = ctx.shared.lock().await;
        // Der DB-Kandidat (hp 1, idia 0, level 1) wurde NICHT aktiv.
        let p = &world.players["hero"];
        assert_eq!((p.x, p.y, p.hp, p.idia, p.level), (11.0, 22.0, 77, 555, 4));
        assert_eq!(p.session_id, "sess-2");
        assert!(p.dirty.is_dirty(crate::persist::PersistComponent::Idia));
        assert!(crate::world::is_owner(&world, 8, "hero"));
        assert_eq!(world.by_conn.len(), 1);
    }

    /// AUTH-03 (Teil 2): Liegt ein NEUERER Snapshot im Spool als die DB-Zeile,
    /// ist der Login fail-closed. Geprüft werden der echte Spool-Zugriff und
    /// die Entscheidungsfunktion, die `handle_hello` auswertet.
    #[tokio::test]
    async fn login_is_fail_closed_while_newer_snapshot_is_pending_in_spool() {
        let ctx = test_ctx().await;
        let shared = ctx.shared.clone();
        {
            let mut world = ctx.shared.lock().await;
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: "hero".into(),
                name: "hero".into(),
                x: 3.0,
                y: 4.0,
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
                persist_revision: 7,
            };
            p.last_activity = std::time::Instant::now();
            p.mark_dirty(crate::persist::PersistComponent::Position);
            world.players.insert("hero".into(), p);
        }
        // Finaler Save: Snapshot mit Revision 8 liegt danach im Spool.
        ctx.persist
            .persist_player_gate_held(&shared, "hero", true)
            .await
            .expect("Spool-Write muss gelingen");
        // Ein zweiter Spieler: dessen Login ist NICHT betroffen.
        assert_eq!(ctx.persist.pending_revision("hero"), Ok(Some(8)));
        assert_eq!(ctx.persist.pending_revision("other"), Ok(None));
        // DB-Zeile steht noch auf Revision 7 → Login wird abgewiesen.
        assert!(crate::world::db_row_is_stale(
            7,
            ctx.persist.pending_revision("hero")
        ));
        // Nach dem Drain (Datei weg) ist die DB-Zeile wieder aktuell.
        let removed = ctx
            .persist
            .spool()
            .base_dir
            .join("spool")
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("json"));
        std::fs::remove_file(removed.expect("Batch-Datei")).unwrap();
        assert_eq!(ctx.persist.pending_revision("hero"), Ok(None));
        assert!(!crate::world::db_row_is_stale(
            7,
            ctx.persist.pending_revision("hero")
        ));
    }

    // ── 4.7-Teilbefund: serverseitiger Angriffstakt ───────────────────────
    //
    // Der Client übermittelt Absichten (ATTACK). Zulässigkeit, Zeitpunkt und
    // Wirkung bestimmt der Server. `seq` ist dabei nur Korrelation
    // (`ConnGuard::note_seq`, Rückgabe verworfen) und darf niemals einen
    // zusätzlichen Schlag freischalten.
    //
    // Die folgenden Tests fahren den echten Produktionsweg: `dispatch`
    // (Frame → Whitelist/Gate → `handlers::handle_attack`) und danach
    // `combat::combat_tick` als Produktions-Schlagentscheidung. Der
    // Taktnachweis erfolgt über die vom Tick selbst geschriebenen Werte
    // (`CombatState.last_attack`) und über die Schadensanwendung am Ziel —
    // ohne Sleep und ohne Nachbildung der Taktformel im Test.

    /// Fester RNG-Wert: 0.9 ⇒ unter den Projektdefaults ein `Normal`-Treffer
    /// (miss<100, dodge<200, parry<250, block<350; Kritik ab 0.1 also nicht).
    /// Damit ist jeder ausgeführte Schlag exakt `weapon_damage` Schaden.
    struct FixedRoll(f64);

    impl crate::combat::CombatRng for FixedRoll {
        fn next(&mut self) -> f64 {
            self.0
        }
    }

    /// Legt Spieler an Positionen an und verbindet `conn_id` mit `a`.
    /// `ids` = (ID, x, y, hp).
    async fn insert_cadence_players(ctx: &Arc<Ctx>, ids: &[(&str, f64, f64, i32)]) {
        let mut w = ctx.shared.lock().await;
        for (id, x, y, hp) in ids {
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
                id: (*id).to_string(),
                name: (*id).to_string(),
                x: *x,
                y: *y,
                face: 0.0,
                ping_ms: 0,
                zone_id: 0,
                hp: *hp,
                max_hp: *hp,
                lang: "de".into(),
                account_id: 1,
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
                effects: Default::default(),
                cooldowns: Default::default(),
                active_cast: None,
                learned_abilities: Default::default(),
                attributes: Default::default(),
                max_hp_base: *hp,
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
            p.last_activity = std::time::Instant::now();
            w.players.insert((*id).to_string(), p);
        }
        w.by_conn.insert(7, "a".to_string());
    }

    /// Ein ATTACK-Frame über den echten Dispatcher (identische Absicht,
    /// wählbare `seq`).
    async fn attack_frame(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        tx: &mpsc::UnboundedSender<String>,
        seq: i64,
        data: serde_json::Value,
    ) {
        let frame = crate::protocol::Frame::new(seq, crate::protocol::c2s::ATTACK, data);
        assert!(
            !dispatch(ctx, tx, 7, guard, sec_cfg, frame, &Instant::now).await,
            "ATTACK-Frame darf hier keine Verbindung trennen"
        );
    }

    /// Eine Combat-Tick-Entscheidung mit übergebenem Zeitpunkt.
    async fn strike_tick(ctx: &Arc<Ctx>, now: std::time::Instant) {
        let groups = ctx.groups.lock().await;
        let mut w = ctx.shared.lock().await;
        crate::combat::combat_tick(
            &mut w,
            &ctx.cfg.combat,
            &ctx.cfg.loot,
            &ctx.cfg.progression,
            &groups,
            &ctx.quest,
            &mut FixedRoll(0.9),
            now,
            std::time::SystemTime::UNIX_EPOCH,
            ctx.cfg.aofb_radius,
        );
    }

    /// `P-4.7` Angriffstakt: erstmaliger Start schlägt sofort zu; wiederholte
    /// Absicht — mit **gleicher** und mit **neuer** `seq` — erzeugt innerhalb
    /// der Waffendauer keinen weiteren Schlag; nach Ablauf der Dauer ist der
    /// nächste Schlag wieder zulässig.
    #[tokio::test]
    async fn attack_intent_repeats_never_accelerate_the_server_side_cadence() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100), ("b", 1.0, 0.0, 1000)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let duration = ctx.cfg.combat.weapon_duration_ms;
        let dmg = ctx.cfg.combat.weapon_damage;

        // 1) Erstmaliger zulässiger Start → Sofortschlag im ersten Tick.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            100,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["a"].combat.as_ref().map(|c| c.target_id.clone()),
                Some("b".to_string()),
                "gültige Absicht muss bewaffnen"
            );
        }
        strike_tick(&ctx, std::time::Instant::now()).await;
        let hp_after_first = {
            let w = ctx.shared.lock().await;
            w.players["b"].hp
        };
        assert_eq!(
            hp_after_first,
            1000 - dmg,
            "erstmaliger Start muss dokumentiert sofort schlagen"
        );

        // Takt-Referenz ist der vom Tick selbst geschriebene Zeitpunkt des
        // ausgeführten Schlags — kein Wert aus dem Test nachgebildet.
        let last_strike = {
            let w = ctx.shared.lock().await;
            w.players["a"]
                .combat
                .as_ref()
                .expect("Angriff bleibt aktiv")
                .last_attack
        };
        let just_before = last_strike + Duration::from_millis(duration - 1);
        let at_duration = last_strike + Duration::from_millis(duration);

        // 2) Identische Absicht mit GLEICHER seq → kein zusätzlicher Schlag.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            100,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        strike_tick(&ctx, just_before).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            hp_after_first,
            "wiederholtes ATTACK (gleiche seq) darf den Takt nicht zurücksetzen"
        );

        // 3) Gleiche Absicht mit NEUER seq → ebenfalls kein zusätzlicher Schlag.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            101,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        strike_tick(&ctx, just_before).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            hp_after_first,
            "neue seq darf den Takt nicht beschleunigen"
        );

        // 4) Nach Ablauf der Waffendauer ist der nächste Schlag zulässig.
        strike_tick(&ctx, at_duration).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            hp_after_first - dmg,
            "nach Duration-Ablauf muss der nächste Schlag erfolgen"
        );
    }

    /// `P-4.7` Zielwechsel, Beenden/Neubeginn und Zieltod dürfen eine
    /// **laufende** serverseitige Wartezeit nicht umgehen. Alle drei Wege sind
    /// im Produktionscode erreichbar: `target_id`-Wechsel, `{"stop": true}`
    /// und der Tick-Entwaffnung bei totem Ziel.
    #[tokio::test]
    async fn attack_target_switch_stop_and_target_death_do_not_bypass_the_wait() {
        let ctx = test_ctx().await;
        insert_cadence_players(
            &ctx,
            &[
                ("a", 0.0, 0.0, 100),
                ("b", 1.0, 0.0, 1000),
                ("d", 0.0, 1.5, 1000),
                ("c", 1.5, 1.0, 10),
            ],
        )
        .await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let duration = ctx.cfg.combat.weapon_duration_ms;
        let dmg = ctx.cfg.combat.weapon_damage;

        // Start + erster Sofortschlag gegen "b".
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            10,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        strike_tick(&ctx, std::time::Instant::now()).await;
        let hp_b = {
            let w = ctx.shared.lock().await;
            assert_eq!(w.players["b"].hp, 1000 - dmg, "Sofortschlag erwartet");
            w.players["a"]
                .combat
                .as_ref()
                .expect("bewaffnet")
                .last_attack
        };
        let just_before = hp_b + Duration::from_millis(duration - 1);

        // Zielwechsel auf ein anderes gültiges Ziel umgeht die Wartezeit nicht.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            11,
            serde_json::json!({"target_id": "d"}),
        )
        .await;
        strike_tick(&ctx, just_before).await;
        {
            let w = ctx.shared.lock().await;
            assert_eq!(w.players["b"].hp, 1000 - dmg, "kein Schlag auf b");
            assert_eq!(w.players["d"].hp, 1000, "kein Schlag auf d");
            assert_eq!(
                w.players["a"].combat.as_ref().map(|c| c.target_id.clone()),
                Some("d".to_string()),
                "Zielwechsel wird übernommen"
            );
        }

        // Beenden und unmittelbar neu beginnen umgeht sie ebenfalls nicht.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            12,
            serde_json::json!({"stop": true}),
        )
        .await;
        assert!(
            ctx.shared.lock().await.players["a"].combat.is_none(),
            "Stop entwaffnet"
        );
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            13,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        strike_tick(&ctx, just_before).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            1000 - dmg,
            "Neubeginn darf keinen Sofortschlag auslösen"
        );

        // Nach Ablauf der Wartezeit ist der Schlag wieder zulässig.
        let after_wait = hp_b + Duration::from_millis(duration);
        strike_tick(&ctx, after_wait).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            1000 - 2 * dmg,
            "nach Ablauf muss der Schlag erfolgen"
        );

        // Zieltod: der Tick entwaffnet den Angreifer. Der unmittelbar
        // folgende Angriff auf ein anderes Ziel darf die Wartezeit nicht
        // umgehen.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            14,
            serde_json::json!({"target_id": "c"}),
        )
        .await;
        let death_tick = after_wait + Duration::from_millis(duration);
        strike_tick(&ctx, death_tick).await;
        {
            let w = ctx.shared.lock().await;
            assert_eq!(w.players["c"].hp, 0, "Ziel c stirbt am Schlag");
            assert!(
                w.players["a"].combat.is_none(),
                "Zieltod entwaffnet den Angreifer"
            );
        }
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            15,
            serde_json::json!({"target_id": "d"}),
        )
        .await;
        strike_tick(&ctx, death_tick + Duration::from_millis(duration - 1)).await;
        assert_eq!(
            ctx.shared.lock().await.players["d"].hp,
            1000,
            "Angriff nach Zieltod darf keinen Sofortschlag auslösen"
        );
    }

    // ── Quest V1 Kill-Credit am echten Produktionspfad ─────────────────────
    //
    // End-to-end: C2S ATTACK-Frame → `dispatch` (Whitelist/Gate → `handlers::
    // handle_attack`) → `combat_tick` (serverbestätigte Monster-Tod) →
    // `QuestService.add_progress`. The Client only arms an Absicht; the Tick
    // decides the Schlag and the Tod. This PRODUCTION-path Nachweis is to be
    // distinguished from the direct Service-Tests (quest.rs) and the Tick-
    // Tests (combat.rs). Quest-Definition via FIXTURE (the Content-Loader
    // stays open, §27.9/§27.15 — no hartcodierte Testquest in Realm-Start).
    #[tokio::test]
    async fn dispatch_attack_monster_death_credits_active_kill_quest() {
        let mut ctx = test_ctx().await;
        // Fixture-Definition registered into the Arc-shared QuestService
        // (Testkontext only).
        let svc = {
            let mut s = crate::quest::QuestService::new();
            s.register(crate::quest::QuestDefinition {
                id: "q_wolfcull".into(),
                giver: None,
                turn_in: None,
                rewards: crate::quest::RewardBundle { exp: 0, idia: 0, items: Vec::new() },
                title_key: "quest.wolfcull.title".into(),
                description_key: "quest.wolfcull.description".into(),
                objectives: vec![crate::quest::QuestObjective {
                    id: "o_wolves".into(),
                    kind: crate::quest::ObjectiveType::Kill,
                    target: "wolf".into(),
                    required: 5,
                }],
                min_level: 1,
                requires: vec![],
                weather: Vec::new(),
                repeatable: false,
            })
                .unwrap();
            s
        };
        Arc::get_mut(&mut ctx.ctx).expect("eindeutiger Testkontext").quest = Arc::new(svc);
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        {
            let mut w = ctx.shared.lock().await;
            w.players.get_mut("a").unwrap().quests.insert(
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
            // Monster: Content-ID "wolf" is the match key — the Zufälligen
            // Spawn-Key ("npc_9") and the Anzeigename ("Wolfe") are not.
            w.npcs.insert(
                "npc_9".into(),
                crate::npc::Npc {
                    id: "npc_9".into(),
                    spawn_id: 9,
                    content_id: "wolf".into(),
                    name: "Wolfe".into(),
                    kind: "normal".into(),
                    attackable: true,
                    aggressive: false,
                    aggro_range: 8.0,
                    attack_range: 1.5,
                    attack_duration_ms: 1500,
                    weapon_damage: 5,
                    weapon_skill: 1,
                    armor: 0,
                    max_hp: 10,
                    move_speed: 4.0,
                    respawn_ms: 300_000,
                    faction: None,
                    exp_reward: 0,
                    level: 1,
                    loot_table_id: None,
                    pack_id: None,
                    home_x: 1.0,
                    home_y: 0.0,
                    home_radius: 5.0,
                    leash_radius: 15.0,
                    status: crate::npc::NpcStatus::Alive,
                    hp: 10,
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
                    cooldowns: std::collections::BTreeMap::new(),
                    active_cast: None,
                    face: 0.0,
                    behavior: Default::default(),
                },
            );
        }
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            100,
            serde_json::json!({"target_id": "npc_9"}),
        )
            .await;
        strike_tick(&ctx, std::time::Instant::now()).await;
        let (hp, status, progress) = {
            let w = ctx.shared.lock().await;
            (
                w.npcs["npc_9"].hp,
                w.npcs["npc_9"].status,
                w.players["a"].quests.get("q_wolfcull").unwrap().progress[0].current,
            )
        };
        assert_eq!(hp, 0, "serverbestätigte Tod (HP clamped, never < 0)");
        assert_eq!(status, crate::npc::NpcStatus::Dead, "Einmaligkeits-Tod-Übergang");
        assert_eq!(progress, 1, "Realm-bestätigter Kill → +1 via add_progress (§27.8)");
    }

    /// `P-4.7` Ungültige Absichten verändern den maßgeblichen Takt nicht: sie
    /// bewaffnen nicht, sie verwerfen keine laufende Wartezeit und sie
    /// verbrauchen den Sofortschlag der erstmaligen Aktivierung nicht.
    #[tokio::test]
    async fn invalid_attack_intent_neither_arms_nor_consumes_the_cadence() {
        let ctx = test_ctx().await;
        insert_cadence_players(
            &ctx,
            &[
                ("a", 0.0, 0.0, 100),
                ("b", 1.0, 0.0, 1000),
                ("far", 50.0, 0.0, 1000),
            ],
        )
        .await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let duration = ctx.cfg.combat.weapon_duration_ms;
        let dmg = ctx.cfg.combat.weapon_damage;

        // Ungültige Absichten: unbekanntes Ziel, eigenes Ziel, leere Ziel-ID,
        // Ziel außerhalb der Waffenreichweite.
        for (seq, data) in [
            (20, serde_json::json!({"target_id": "ghost"})),
            (21, serde_json::json!({"target_id": "a"})),
            (22, serde_json::json!({"target_id": ""})),
            (23, serde_json::json!({"target_id": "far"})),
        ] {
            attack_frame(&ctx, &mut guard, &sec_cfg, &tx, seq, data).await;
            assert!(
                ctx.shared.lock().await.players["a"].combat.is_none(),
                "ungültige Absicht darf nicht bewaffnen (seq {seq})"
            );
        }

        // Der dokumentierte Sofortschlag der erstmaligen Aktivierung besteht.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            24,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        strike_tick(&ctx, std::time::Instant::now()).await;
        let hp_b = {
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["b"].hp,
                1000 - dmg,
                "erstmalige Aktivierung schlägt sofort zu"
            );
            w.players["a"]
                .combat
                .as_ref()
                .expect("bewaffnet")
                .last_attack
        };

        // Eine ungültige Absicht während der Wartezeit verwirft den Angriff
        // nicht und beschleunigt den nächsten Schlag nicht.
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            25,
            serde_json::json!({"target_id": "far"}),
        )
        .await;
        assert_eq!(
            ctx.shared.lock().await.players["a"]
                .combat
                .as_ref()
                .map(|c| c.target_id.clone()),
            Some("b".to_string()),
            "ungültige Absicht darf einen laufenden Angriff nicht entwaffnen"
        );
        strike_tick(&ctx, hp_b + Duration::from_millis(duration - 1)).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            1000 - dmg,
            "ungültige Absicht darf den Takt nicht verändern"
        );

        // Ein toter Angreifer erzeugt keinen Schlag (unveränderte V1-Regel).
        ctx.shared.lock().await.players.get_mut("a").unwrap().hp = 0;
        attack_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            26,
            serde_json::json!({"target_id": "b"}),
        )
        .await;
        strike_tick(&ctx, hp_b + Duration::from_millis(duration)).await;
        assert_eq!(
            ctx.shared.lock().await.players["b"].hp,
            1000 - dmg,
            "toter Angreifer schlägt nicht zu"
        );
    }

    // ── Audit 4.7: Nachweise der Dispatch-Pfade zustandsändernder Ops ────────
    //
    // Diese Tests fahren den **echten** `net::dispatch` mit dem **echten**
    // Nachrichtentyp (`c2s::PICKUP`, `c2s::SPEND_ATTRIBUTE`, `c2s::ABILITY`,
    // `c2s::AUCTION_BUY`) und damit die echten Produktionshandler. Es wird
    // **keine** zweite Dispatch-Pipeline nachgebaut und **keine** Handler-
    // funktion direkt aufgerufen — anders als die Modelltests in `security.rs`
    // (`spend_attribute_point`, `validate_auction_buy`) und in `loot.rs`
    // (`attempt_pickup`), die dieselbe Produktionsfunktion ohne Empfangs-
    // pfad fahren. Kein Test wartet (`sleep`); der Pool ist `connect_lazy`,
    // es wird **keine** Datenbank gebraucht.
    //
    // **Was daraus nicht folgt:** kein allgemeiner Anti-Duping-, Bewegungs-
    // oder Timing-Nachweis. Geprüft werden ausschließlich die hier genannten,
    // konkret benannten Fälle am Empfangspfad.

    /// Ein C2S-Frame eines beliebigen Typs über den echten `dispatch`.
    async fn c2s_frame(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        tx: &mpsc::UnboundedSender<String>,
        seq: i64,
        msg_type: i64,
        data: serde_json::Value,
    ) {
        let frame = crate::protocol::Frame::new(seq, msg_type, data);
        assert!(
            !dispatch(ctx, tx, 7, guard, sec_cfg, frame, &Instant::now).await,
            "Frame {msg_type} darf in diesem Nachweis keine Verbindung trennen"
        );
    }

    /// Testfähigkeit: Sofortfähigkeit, feindlich, Einzelziel. Das Ziel ist
    /// bewusst ein **Spieler**, damit der Nachweis ohne NPC-Fixture auskommt
    /// (`validate_single_hostile` prüft Spielerziele zuerst). Der Schaden ist
    /// deterministisch, weil der Intelligenzmultiplikator bei 0 genau 1.0
    /// ergibt (`attributes::magic_damage_multiplier`).
    fn dispatch_ability_def() -> crate::combat::ability::AbilityDef {
        crate::combat::ability::AbilityDef {
            id: "fire_bolt".into(),
            name: "Feuerblitz".into(),
            exec_type: "instant".into(),
            semantic_category: "single_target_damage".into(),
            mana_cost: 8,
            cooldown_ms: 2_000,
            cooldown_persistent: false,
            cast_time_ms: 0,
            range: 12.0,
            aoe_type: "single".into(),
            aoe_radius: 0.0,
            host_effect: true,
            effect_kind: "damage".into(),
            effect_value: 35.0,
            duration_ms: 0,
            tick_ms: 0,
            effect_group: None,
            damage_element: String::new(),
        }
    }

    /// Registriert eine Fähigkeit im **echten** `Ctx` der Testumgebung.
    /// `test_ctx()` liefert eine leere Registry; `Arc::get_mut` ist möglich,
    /// weil die Fixture den einzigen Verweis hält.
    fn register_ability(tctx: &mut TestCtx, def: crate::combat::ability::AbilityDef) {
        let c = Arc::get_mut(&mut tctx.ctx).expect("TestCtx hält den alleinigen Arc");
        c.registry.register(def);
    }

    /// Legt einen serverseitig erzeugten Drop an und gibt seine ID zurück.
    async fn spawn_test_drop(
        ctx: &Arc<Ctx>,
        kind: crate::loot::LootKind,
        item_id: Option<&str>,
        count: i64,
        x: f64,
        y: f64,
        claimed_by: &str,
    ) -> String {
        let mut w = ctx.shared.lock().await;
        crate::loot::spawn_drop(
            &mut w,
            kind,
            x,
            y,
            item_id.map(|s| s.to_string()),
            count,
            Vec::new(),
            Some(claimed_by.to_string()),
            &ctx.cfg.loot,
            Instant::now(),
        )
    }

    /// 1a) PICKUP außerhalb der Reichweite: **keine** Gutschrift und **keine**
    /// Entfernung des Drops — für Gold und für ein Item.
    #[tokio::test]
    async fn pickup_out_of_radius_neither_credits_nor_removes_the_drop() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        {
            let mut w = ctx.shared.lock().await;
            let mut def = crate::item::ItemDefinition::new(
                "wolf_hide",
                "Wolfsfell",
                crate::item::ItemCategory::RawMaterial,
            );
            def.max_stack = 100;
            w.item_definitions.insert(def.item_id.clone(), def);
            w.players.get_mut("a").unwrap().inventory = crate::inventory::InventoryState::new(8);
        }
        // Weit außerhalb der konfigurierten Reichweite (Default 5.0).
        let gold = spawn_test_drop(
            &ctx,
            crate::loot::LootKind::Gold,
            None,
            50,
            100.0,
            100.0,
            "a",
        )
        .await;
        let item = spawn_test_drop(
            &ctx,
            crate::loot::LootKind::Item,
            Some("wolf_hide"),
            3,
            100.0,
            100.0,
            "a",
        )
        .await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();

        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            40,
            crate::protocol::c2s::PICKUP,
            serde_json::json!({"loot_id": gold}),
        )
        .await;
        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            41,
            crate::protocol::c2s::PICKUP,
            serde_json::json!({"loot_id": item}),
        )
        .await;

        let w = ctx.shared.lock().await;
        assert_eq!(
            w.players["a"].idia, 0,
            "außerhalb der Reichweite darf kein Gold gutsgeschrieben werden"
        );
        assert_eq!(
            w.players["a"].inventory.count_of("wolf_hide"),
            0,
            "außerhalb der Reichweite darf kein Item gutsgeschrieben werden"
        );
        assert!(
            w.loot_drops.contains_key(&gold),
            "der Gold-Drop darf außerhalb der Reichweite nicht entfernt werden"
        );
        assert!(
            w.loot_drops.contains_key(&item),
            "der Item-Drop darf außerhalb der Reichweite nicht entfernt werden"
        );
        assert_eq!(w.loot_drops[&item].count, 3, "die Menge bleibt unverändert");
    }

    /// INVENTORY-Antwort auf PICKUP: Erfolg trägt loot_id, neues Idia und
    /// den Eigentümer-Stand — der Client braucht keine lokale Vorwegnahme.
    #[tokio::test]
    async fn dispatch_pickup_answers_inventory_ok_with_state() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let gold =
            spawn_test_drop(&ctx, crate::loot::LootKind::Gold, None, 50, 1.0, 1.0, "a").await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            41,
            crate::protocol::c2s::PICKUP,
            serde_json::json!({"loot_id": gold.clone()}),
        )
        .await;
        let answers = inventory_frames(&mut rx);
        assert_eq!(answers.len(), 1, "genau eine Pickup-Antwort");
        assert_eq!(answers[0].seq, 41, "seq wird zurückgespiegelt");
        assert_eq!(answers[0].data["ok"], true);
        assert_eq!(answers[0].data["loot_id"], serde_json::Value::String(gold));
        assert_eq!(answers[0].data["idia"], 50);
    }

    /// Unbekannter Loot wird stabil abgelehnt (ok:false + Grund), ebenfalls
    /// per INVENTORY mit seq-Echo — keine stille Aufnahme.
    #[tokio::test]
    async fn dispatch_pickup_unknown_loot_rejects_with_reason() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            42,
            crate::protocol::c2s::PICKUP,
            serde_json::json!({"loot_id": "loot_999"}),
        )
        .await;
        let answers = inventory_frames(&mut rx);
        assert_eq!(answers.len(), 1, "genau eine Pickup-Antwort");
        assert_eq!(answers[0].seq, 42);
        assert_eq!(answers[0].data["ok"], false);
        assert_eq!(answers[0].data["reason"], "unknown_loot");
        assert_eq!(answers[0].data["idia"], 0, "keine Gutschrift");
    }

    /// Außerhalb der Pickup-Reichweite: stabile Ablehnung, Drop bleibt liegen.
    #[tokio::test]
    async fn dispatch_pickup_out_of_range_rejects_with_reason() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let gold =
            spawn_test_drop(&ctx, crate::loot::LootKind::Gold, None, 50, 50.0, 50.0, "a").await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            43,
            crate::protocol::c2s::PICKUP,
            serde_json::json!({"loot_id": gold.clone()}),
        )
        .await;
        let answers = inventory_frames(&mut rx);
        assert_eq!(answers.len(), 1, "genau eine Pickup-Antwort");
        assert_eq!(answers[0].data["ok"], false);
        assert_eq!(answers[0].data["reason"], "out_of_range");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].idia, 0, "keine Gutschrift");
        assert!(w.loot_drops.contains_key(&gold), "der Drop bleibt liegen");
    }

    /// Inventar-Fixture für C2S-22-Nachweise (docs/inventory_system.md §19):
    /// Spieler "a" (Conn 7) mit bekanntem Bestand (UUID-genau wählbar) plus
    /// Definitionen. Kein Händler, kein Loot, keine Datenbank.
    async fn insert_inventory_dispatch_world(ctx: &Arc<Ctx>) {
        {
            let mut w = ctx.shared.lock().await;
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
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
                account_id: 1,
                session_id: String::new(),
                entities: Default::default(),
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
                idia: 0,
                armor: 0,
                weapon_skill: 1,
                combat: None,
                last_strike: None,
                mana: 50,
                max_mana: 50,
                effects: Default::default(),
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
                inventory: crate::inventory::InventoryState::new(4),
                quests: Default::default(),
                dirty: Default::default(),
                persist_generation: 0,
                persist_revision: 0,
            };
            let mut potion = crate::item::ItemDefinition::new(
                "hp_potion",
                "Heiltrank",
                crate::item::ItemCategory::Potion,
            );
            potion.max_stack = 20;
            let mut sword = crate::item::ItemDefinition::new(
                "eisenschwert",
                "Eisenschwert",
                crate::item::ItemCategory::Weapon,
            );
            // Ausrüstungs-Achsen (Migration 029): ausrüstbare Kategorien
            // sind achsenpflichtig (Validierung in item.rs).
            sword.equip_subtype = Some("sword".into());
            sword.handling = Some("one_handed".into());
            w.item_definitions.insert("hp_potion".into(), potion);
            w.item_definitions.insert("eisenschwert".into(), sword);
            let mut pot = crate::item::ItemInstance::new(
                "u-pot",
                "hp_potion",
                crate::item::ItemModifiers::default(),
            );
            pot.count = 10;
            p.inventory.base_slots[0] = Some(pot);
            p.inventory.base_slots[1] = Some(crate::item::ItemInstance::new(
                "u-sw",
                "eisenschwert",
                crate::item::ItemModifiers::default(),
            ));
            w.players.insert("a".into(), p);
            w.by_conn.insert(7, "a".into());
        }
    }

    /// Ein C2S-22-Frame über den echten `dispatch` (identische Absicht,
    /// wählbare `seq`).
    async fn inventory_frame(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        tx: &mpsc::UnboundedSender<String>,
        seq: i64,
        data: serde_json::Value,
    ) {
        c2s_frame(
            ctx,
            guard,
            sec_cfg,
            tx,
            seq,
            crate::protocol::c2s::INVENTORY,
            data,
        )
        .await;
    }

    /// Alle Frames aus einem Kanal abholen (ein Durchlauf: jeder Filter
    /// danach arbeitet auf derselben Abholung, sonst würde der erste Filter
    /// die Frames des zweiten verwerfen).
    fn drain_frames(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<crate::protocol::Frame> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            out.push(serde_json::from_str(&m).expect("Frame lesbar"));
        }
        out
    }

    fn result_frames(frames: &[crate::protocol::Frame]) -> Vec<&crate::protocol::Frame> {
        frames
            .iter()
            .filter(|f| f.msg_type == crate::protocol::s2c::INVENTORY_RESULT)
            .collect()
    }

    fn state_pushes(frames: &[crate::protocol::Frame]) -> Vec<&crate::protocol::Frame> {
        frames
            .iter()
            .filter(|f| f.msg_type == crate::protocol::s2c::INVENTORY)
            .collect()
    }

    /// C2S 22 `move` über den Empfangspfad: RESULT mit seq-Echo plus
    /// INVENTORY-Push (seq 0) mit dem bestätigten Folgestand.
    #[tokio::test]
    async fn dispatch_inventory_move_answers_result_and_pushes_state() {
        let ctx = test_ctx().await;
        insert_inventory_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        inventory_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            51,
            serde_json::json!({
                "action": "move", "item_uuid": "u-pot",
                "target_area": "base", "target_slot": 2,
            }),
        )
        .await;
        let frames = drain_frames(&mut rx);
        let answers = result_frames(&frames);
        assert_eq!(answers.len(), 1, "genau eine RESULT-Antwort");
        assert_eq!(answers[0].seq, 51, "seq wird zurückgespiegelt");
        assert_eq!(answers[0].data["ok"], true);
        assert_eq!(answers[0].data["action"], "move");
        let pushes = state_pushes(&frames);
        assert_eq!(pushes.len(), 1, "genau ein INVENTORY-Push nach Erfolg");
        assert_eq!(pushes[0].seq, 0, "Push ohne seq-Echo");
        let slots = pushes[0].data["slots"].as_array().expect("slots ist Liste");
        let moved = slots
            .iter()
            .find(|s| s["slot"] == 2)
            .expect("Zielslot belegt");
        assert_eq!(moved["item"]["item_uuid"], "u-pot");
        assert_eq!(moved["item"]["count"], 10);
        let w = ctx.shared.lock().await;
        assert!(w.players["a"].inventory.base_slots[0].is_none());
        assert!(
            w.players["a"]
                .dirty
                .is_dirty(crate::persist::PersistComponent::Inventory),
            "Erfolg markiert Inventory dirty"
        );
    }

    /// C2S 22 `equip`/`unequip` über den Empfangspfad nach vorhandenen
    /// Regeln: Equipment erscheint im Push, Ablegen räumt es wieder.
    #[tokio::test]
    async fn dispatch_inventory_equip_unequip_roundtrip() {
        let ctx = test_ctx().await;
        insert_inventory_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        inventory_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            52,
            serde_json::json!({"action": "equip", "item_uuid": "u-sw", "slot": "main_hand"}),
        )
        .await;
        let frames = drain_frames(&mut rx);
        let answers = result_frames(&frames);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].seq, 52);
        assert_eq!(answers[0].data["ok"], true);
        assert_eq!(answers[0].data["slot"], "main_hand");
        let pushes = state_pushes(&frames);
        assert_eq!(pushes.len(), 1);
        assert_eq!(
            pushes[0].data["equipment"]["main_hand"]["item_uuid"],
            "u-sw"
        );
        inventory_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            53,
            serde_json::json!({"action": "unequip", "slot": "main_hand"}),
        )
        .await;
        let frames = drain_frames(&mut rx);
        let answers = result_frames(&frames);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].seq, 53);
        assert_eq!(answers[0].data["ok"], true);
        let pushes = state_pushes(&frames);
        assert_eq!(pushes.len(), 1);
        assert!(
            pushes[0].data["equipment"]
                .as_object()
                .expect("equipment ist Objekt")
                .is_empty(),
            "Equipment wieder leer"
        );
    }

    /// Belegtes/ungültiges Ziel, fremde UUID und `use` werden stabil
    /// abgelehnt (ok:false + Grund, seq-Echo) — ohne INVENTORY-Push und ohne
    /// Mutation des bestätigten Stands.
    #[tokio::test]
    async fn dispatch_inventory_rejects_without_push_or_mutation() {
        let ctx = test_ctx().await;
        insert_inventory_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let cases = [
            (
                61,
                serde_json::json!({
                    "action": "move", "item_uuid": "u-pot",
                    "target_area": "base", "target_slot": 1,
                }),
                "slot_occupied",
            ),
            (
                62,
                serde_json::json!({
                    "action": "move", "item_uuid": "u-pot",
                    "target_area": "base", "target_slot": 9,
                }),
                "invalid_target",
            ),
            (
                63,
                serde_json::json!({
                    "action": "move", "item_uuid": "u-fremd",
                    "target_area": "base", "target_slot": 2,
                }),
                "not_in_inventory",
            ),
            (
                64,
                serde_json::json!({"action": "use", "item_uuid": "u-pot"}),
                "not_consumable",
            ),
            (
                65,
                serde_json::json!({"action": "tanzen"}),
                "unknown_action",
            ),
        ];
        for (seq, payload, reason) in cases {
            inventory_frame(&ctx, &mut guard, &sec_cfg, &tx, seq, payload).await;
            let frames = drain_frames(&mut rx);
            let answers = result_frames(&frames);
            assert_eq!(answers.len(), 1, "genau eine RESULT-Antwort für seq {seq}");
            assert_eq!(answers[0].seq, seq, "seq-Echo für {reason}");
            assert_eq!(answers[0].data["ok"], false);
            assert_eq!(answers[0].data["reason"], reason);
            assert!(
                state_pushes(&frames).is_empty(),
                "kein INVENTORY-Push bei Ablehnung ({reason})"
            );
        }
        let w = ctx.shared.lock().await;
        let inv = &w.players["a"].inventory;
        assert_eq!(inv.base_slots[0].as_ref().unwrap().item_uuid, "u-pot");
        assert_eq!(inv.base_slots[0].as_ref().unwrap().count, 10);
        assert_eq!(inv.base_slots[1].as_ref().unwrap().item_uuid, "u-sw");
        assert_eq!(w.players["a"].hp, 100, "kein Verbrauchseffekt");
        assert_eq!(w.players["a"].mana, 50, "kein Verbrauchseffekt");
        assert!(
            !w.players["a"]
                .dirty
                .is_dirty(crate::persist::PersistComponent::Inventory),
            "Ablehnungen markieren kein Dirty"
        );
    }

    /// Echte Dispatch-Pfad: eine **successful** Heil-/Manatrank use. The
    /// potion is made an explicitly defined consumable and the character
    /// injured. The Client learns the result ONLY from server frames:
    /// S2C 25 (ok:true), S2C 23 INVENTORY (rest stack), S2C 4 STATE (own HP)
    /// and S2C 24 VITALS (own Mana). No local prediction.
    #[tokio::test]
    async fn dispatch_inventory_use_success_pushes_state_vitals_inventory() {
        let ctx = test_ctx().await;
        insert_inventory_dispatch_world(&ctx).await;
        {
            let mut w = ctx.shared.lock().await;
            let mut d =
                crate::item::ItemDefinition::new(
                    "hp_potion",
                    "Heiltrank",
                    crate::item::ItemCategory::Potion,
                );
            d.max_stack = 20;
            d.heal_amount = Some(30);
            w.item_definitions.insert("hp_potion".into(), d);
            w.players.get_mut("a").unwrap().hp = 50;
        }
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        inventory_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            71,
            serde_json::json!({"action": "use", "item_uuid": "u-pot"}),
        )
        .await;
        let frames = drain_frames(&mut rx);
        let answers = result_frames(&frames);
        assert_eq!(answers.len(), 1, "genau eine RESULT-Antwort");
        assert_eq!(answers[0].seq, 71, "seq-Echo");
        assert_eq!(answers[0].data["ok"], true);
        assert_eq!(answers[0].data["action"], "use");
        assert_eq!(answers[0].data["count"], 1, "genau eine Einheit verbrauch");
        // Own HP from a STATE frame (server-confirmed, not local).
        let own_state = frames
            .iter()
            .find(|f| f.msg_type == crate::protocol::s2c::STATE
                && f.data.get("id").map(|v| v.as_str() == Some("a")).unwrap_or(false));
        assert_eq!(own_state.as_ref().unwrap().data["hp"], 80, "50 + 30 healed via STATE");
        // Own Mana via VITALS.
        let vitals: Vec<&crate::protocol::Frame> =
            frames.iter().filter(|f| f.msg_type == crate::protocol::s2c::VITALS).collect();
        assert_eq!(vitals.len(), 1, "genau ein VITALS-Push");
        assert_eq!(vitals[0].data["mana"], 50);
        // Rest stack via INVENTORY push.
        let pushes = state_pushes(&frames);
        assert_eq!(pushes.len(), 1, "genau ein INVENTORY-Push");
        let slots = pushes[0].data["slots"].as_array().expect("slots");
        let pot = slots.iter().find(|s| s["slot"] == 0).expect("slot 0");
        assert_eq!(pot["item"]["item_uuid"], "u-pot");
        assert_eq!(pot["item"]["count"], 9, "10 - 1 rest stack keeps UUID");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].hp, 80);
        assert!(
            w.players["a"].cooldowns.contains_key("consumable"),
            "shared cooldown started (persisted via P-18)"
        );
        assert!(
            w.players["a"].dirty.is_dirty(crate::persist::PersistComponent::Inventory),
            "Inventory dirty"
        );
    }
    /// **identische** Frame (gleiche `seq`) und derselbe Inhalt mit **neuer**
    /// `seq` gutschreiben nicht erneut — `seq` ist Korrelation.
    #[tokio::test]
    async fn repeated_pickup_credits_gold_exactly_once_whatever_the_seq() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let gold =
            spawn_test_drop(&ctx, crate::loot::LootKind::Gold, None, 50, 1.0, 1.0, "a").await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let frame = serde_json::json!({"loot_id": gold});

        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            41,
            crate::protocol::c2s::PICKUP,
            frame.clone(),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["a"].idia, 50,
                "die gültige Aufnahme muss genau den Dropbetrag gutschreiben"
            );
            assert!(
                !w.loot_drops.contains_key(&gold),
                "ein vollständig aufgenommener Gold-Drop wird entfernt"
            );
        }

        // Identisches Frame erneut (gleiche `seq`).
        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            41,
            crate::protocol::c2s::PICKUP,
            frame.clone(),
        )
        .await;
        assert_eq!(
            ctx.shared.lock().await.players["a"].idia,
            50,
            "das identische Frame darf keine zweite Gutschrift erzeugen"
        );

        // Gleicher Inhalt mit neuer `seq`.
        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            99,
            crate::protocol::c2s::PICKUP,
            frame.clone(),
        )
        .await;
        assert_eq!(
            ctx.shared.lock().await.players["a"].idia,
            50,
            "eine neue `seq` ist keine Berechtigung für eine zweite Gutschrift"
        );
        assert!(
            ctx.shared.lock().await.loot_drops.is_empty(),
            "der entfernte Drop darf nicht wieder auftauchen"
        );
    }

    /// 1c) PICKUP von Items mit begrenzter Kapazität: der Rest bleibt als
    /// Drop liegen und wird auch durch Wiederholung **nicht** erneut gutgeschrieben.
    #[tokio::test]
    async fn repeated_pickup_credits_items_once_and_keeps_the_remainder() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        {
            let mut w = ctx.shared.lock().await;
            let mut def = crate::item::ItemDefinition::new(
                "wolf_hide",
                "Wolfsfell",
                crate::item::ItemCategory::RawMaterial,
            );
            // kleiner als die Menge ⇒ Restmenge muss liegen bleiben
            def.max_stack = 2;
            w.item_definitions.insert(def.item_id.clone(), def);
            // Genau **ein** Basis-Slot: `try_add` legt einen neuen Stack mit
            // höchstens `max_stack` an und kann danach keinen weiteren Slot
            // belegen ⇒ von 5 Stück passen 2 ins Inventar, 3 bleiben liegen.
            w.players.get_mut("a").unwrap().inventory = crate::inventory::InventoryState::new(1);
        }
        let item = spawn_test_drop(
            &ctx,
            crate::loot::LootKind::Item,
            Some("wolf_hide"),
            5,
            1.0,
            1.0,
            "a",
        )
        .await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        let frame = serde_json::json!({"loot_id": item});

        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            42,
            crate::protocol::c2s::PICKUP,
            frame.clone(),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["a"].inventory.count_of("wolf_hide"),
                2,
                "die aufnehmbare Menge muss gutgeschrieben werden"
            );
            assert!(
                w.loot_drops.contains_key(&item),
                "die Restmenge bleibt als Drop liegen"
            );
            assert_eq!(
                w.loot_drops[&item].count, 3,
                "der Drop muss auf die Restmenge zurückgesetzt werden"
            );
        }

        for seq in [42, 100] {
            c2s_frame(
                &ctx,
                &mut guard,
                &sec_cfg,
                &tx,
                seq,
                crate::protocol::c2s::PICKUP,
                frame.clone(),
            )
            .await;
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["a"].inventory.count_of("wolf_hide"),
                2,
                "Wiederholung (seq {seq}) darf keine zweite Gutschrift erzeugen"
            );
            assert_eq!(
                w.loot_drops[&item].count, 3,
                "die Restmenge darf durch Wiederholung nicht schrumpfen"
            );
        }
    }

    /// 2) SPEND_ATTRIBUTE: clientgelieferte Endwerte werden ignoriert; ein
    /// freier Punkt erlaubt genau +1; eine erneute Absicht ohne verbleibenden
    /// Punkt verändert den Zustand nicht.
    #[tokio::test]
    async fn spend_attribute_ignores_client_values_and_spends_exactly_one_point() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        ctx.shared
            .lock()
            .await
            .players
            .get_mut("a")
            .unwrap()
            .free_attr_points = 1;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();

        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            50,
            crate::protocol::c2s::SPEND_ATTRIBUTE,
            serde_json::json!({
                "attribute": "strength",
                // manipulierte Endwerte: dürfen keine Bedeutung haben
                "strength": 999,
                "value": 5000,
                "delta": 250,
                "free_attr_points": 99,
                "level": 99,
                "exp": 1_000_000,
                "idia": 1_000_000
            }),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            let p = &w.players["a"];
            assert_eq!(
                p.attributes.strength, 1,
                "der Server erhöht um genau +1, nicht um einen gelieferten Wert"
            );
            assert_eq!(
                p.free_attr_points, 0,
                "genau ein freier Punkt wird verbraucht"
            );
            assert_eq!(p.level, 1, "Level bleibt serverseitig bestimmt");
            assert_eq!(p.exp, 0, "EXP bleibt serverseitig bestimmt");
            assert_eq!(p.idia, 0, "Gold bleibt serverseitig bestimmt");
        }

        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            51,
            crate::protocol::c2s::SPEND_ATTRIBUTE,
            serde_json::json!({"attribute": "strength", "strength": 999}),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            let p = &w.players["a"];
            assert_eq!(
                p.attributes.strength, 1,
                "ohne freien Punkt darf keine weitere Erhöhung erfolgen"
            );
            assert_eq!(
                p.free_attr_points, 0,
                "der Punktezähler darf nicht negativ oder verfälscht werden"
            );
        }
    }

    /// 3a) ABILITY: die gültige Absicht verbraucht serverseitig Mana und setzt
    /// den vorgesehenen Cooldown; eine Wiederholung innerhalb des Cooldowns
    /// erzeugt keinen zweiten Verbrauch und keinen zweiten Effekt.
    #[tokio::test]
    async fn ability_costs_mana_once_and_its_cooldown_blocks_the_repeat() {
        let mut tctx = test_ctx().await;
        register_ability(&mut tctx, dispatch_ability_def());
        let ctx = &tctx;
        insert_cadence_players(ctx, &[("a", 0.0, 0.0, 100), ("b", 1.0, 0.0, 1000)]).await;
        ctx.shared
            .lock()
            .await
            .players
            .get_mut("a")
            .unwrap()
            .learned_abilities
            .insert("fire_bolt".into());
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();

        c2s_frame(
            ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            60,
            crate::protocol::c2s::ABILITY,
            serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            let p = &w.players["a"];
            assert_eq!(p.mana, 50 - 8, "Mana wird serverseitig abgezogen");
            assert_eq!(
                w.players["b"].hp,
                1000 - 35,
                "der Schaden wird serverseitig bestimmt und angewendet"
            );
            assert!(
                p.cooldowns.contains_key("fire_bolt"),
                "der vorgesehene Cooldown wird gesetzt"
            );
        }

        for seq in [60, 61] {
            c2s_frame(
                ctx,
                &mut guard,
                &sec_cfg,
                &tx,
                seq,
                crate::protocol::c2s::ABILITY,
                serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
            )
            .await;
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["a"].mana,
                50 - 8,
                "im Cooldown darf kein zweites Mana verbraucht werden (seq {seq})"
            );
            assert_eq!(
                w.players["b"].hp,
                1000 - 35,
                "im Cooldown darf kein zweiter Effekt entstehen (seq {seq})"
            );
        }
    }

    /// Legt dieselben Cadence-Spieler an wie `insert_cadence_players`,
    /// behält aber die Empfänger (für VITALS-Nachweise): a@(0,0) mit
    /// conn 7, b@(1,0). Gibt (rx_a, rx_b) zurück.
    async fn insert_vitals_players(
        ctx: &Arc<Ctx>,
    ) -> (
        mpsc::UnboundedReceiver<String>,
        mpsc::UnboundedReceiver<String>,
    ) {
        let (ptx_a, rx_a) = mpsc::unbounded_channel();
        let (ptx_b, rx_b) = mpsc::unbounded_channel();
        {
            let mut w = ctx.shared.lock().await;
            for (id, x, y, ptx) in [("a", 0.0, 0.0, ptx_a), ("b", 1.0, 0.0, ptx_b)] {
                let mut p = crate::world::Player {
                    id: id.to_string(),
                    name: id.to_string(),
                    x,
                    y,
                    face: 0.0,
                    ping_ms: 0,
                    zone_id: 0,
                    hp: 100,
                    max_hp: 100,
                    lang: "de".into(),
                    account_id: 1,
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
                    effects: Default::default(),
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
                p.last_activity = std::time::Instant::now();
                w.players.insert(id.to_string(), p);
            }
            w.by_conn.insert(7, "a".to_string());
        }
        (rx_a, rx_b)
    }

    fn vitals_frames(
        rx: &mut mpsc::UnboundedReceiver<String>,
    ) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        while let Ok(s) = rx.try_recv() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                if v.get("type") == Some(&serde_json::json!(crate::protocol::s2c::VITALS)) {
                    out.push(v);
                }
            }
        }
        out
    }

    /// 3a2) ABILITY: der Mana-Verbrauch pusht VITALS genau einmal an den
    /// Caster (Eigentümer, RAM-Stand); Ziel/Fremde erhalten keine VITALS.
    /// Wiederholung im Cooldown: kein Verbrauch, kein weiteres VITALS.
    /// Abgelehnte Absicht: kein VITALS.
    #[tokio::test]
    async fn ability_consume_pushes_vitals_once_to_caster_only() {
        let mut tctx = test_ctx().await;
        register_ability(&mut tctx, dispatch_ability_def());
        let ctx = &tctx;
        let (mut rx_a, mut rx_b) = insert_vitals_players(ctx).await;
        ctx.shared
            .lock()
            .await
            .players
            .get_mut("a")
            .unwrap()
            .learned_abilities
            .insert("fire_bolt".into());
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        c2s_frame(
            ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            60,
            crate::protocol::c2s::ABILITY,
            serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
        )
        .await;
        let va = vitals_frames(&mut rx_a);
        assert_eq!(va.len(), 1, "genau ein VITALS an den Caster");
        assert_eq!(va[0]["data"]["mana"], 50 - 8, "verbrauchtes Mana");
        assert_eq!(va[0]["data"]["max_mana"], 50);
        assert_eq!(va[0]["data"]["level"], 1);
        assert!(
            vitals_frames(&mut rx_b).is_empty(),
            "keine Fremdwerte am Ziel"
        );
        // Cooldown-Wiederholung: kein Verbrauch, kein VITALS.
        c2s_frame(
            ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            61,
            crate::protocol::c2s::ABILITY,
            serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
        )
        .await;
        assert!(
            vitals_frames(&mut rx_a).is_empty(),
            "ohne Verbrauch kein VITALS"
        );
    }

    /// 3a3) ABILITY: fachlich abgelehnt (Reichweite) → kein Verbrauch,
    /// kein VITALS an niemanden.
    #[tokio::test]
    async fn rejected_ability_pushes_no_vitals() {
        let mut tctx = test_ctx().await;
        register_ability(&mut tctx, dispatch_ability_def());
        let ctx = &tctx;
        let (mut rx_a, mut rx_b) = insert_vitals_players(ctx).await;
        // Ziel aus der Reichweite schieben (fire_bolt: 12 m).
        ctx.shared.lock().await.players.get_mut("b").unwrap().x = 50.0;
        ctx.shared.lock().await.players.get_mut("b").unwrap().y = 50.0;
        ctx.shared
            .lock()
            .await
            .players
            .get_mut("a")
            .unwrap()
            .learned_abilities
            .insert("fire_bolt".into());
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();
        c2s_frame(
            ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            60,
            crate::protocol::c2s::ABILITY,
            serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
        )
        .await;
        assert_eq!(
            ctx.shared.lock().await.players["a"].mana,
            50,
            "kein Verbrauch bei Ablehnung"
        );
        assert!(vitals_frames(&mut rx_a).is_empty());
        assert!(vitals_frames(&mut rx_b).is_empty());
    }

    /// 3b) ABILITY: eine fachlich abgelehnte Absicht (Ziel außerhalb der
    /// Reichweite) verändert **keinen** Zustand — kein Mana, kein Cooldown,
    /// kein Schaden.
    #[tokio::test]
    async fn rejected_ability_leaves_mana_cooldown_and_target_untouched() {
        let mut tctx = test_ctx().await;
        register_ability(&mut tctx, dispatch_ability_def());
        let ctx = &tctx;
        insert_cadence_players(ctx, &[("a", 0.0, 0.0, 100), ("b", 50.0, 50.0, 1000)]).await;
        ctx.shared
            .lock()
            .await
            .players
            .get_mut("a")
            .unwrap()
            .learned_abilities
            .insert("fire_bolt".into());
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, _rx) = mpsc::unbounded_channel();

        // Reichweite der Testfähigkeit ist 12.0; das Ziel liegt weiter weg.
        c2s_frame(
            ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            62,
            crate::protocol::c2s::ABILITY,
            serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
        )
        .await;
        // Zusätzlich ein eigenes Ziel bei erlerntem Fähigkeit
        // (`validate_single_hostile` → `cannot_target_self`).
        c2s_frame(
            ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            63,
            crate::protocol::c2s::ABILITY,
            serde_json::json!({"ability_id": "fire_bolt", "target_id": "a"}),
        )
        .await;
        let w = ctx.shared.lock().await;
        let p = &w.players["a"];
        assert_eq!(p.mana, 50, "eine abgelehnte Absicht verbraucht kein Mana");
        assert_eq!(
            w.players["b"].hp, 1000,
            "eine abgelehnte Absicht verursacht keinen Schaden"
        );
        assert!(
            !p.cooldowns.contains_key("fire_bolt"),
            "eine abgelehnte Absicht setzt keinen Cooldown"
        );
    }

    /// 4) AUCTION_BUY: der fail-closed-Stub bleibt auch bei manipulierten
    /// Clientwerten ohne Gold- und ohne Eigentumsmutation und antwortet dem
    /// Client mit einer Ablehnung.
    #[tokio::test]
    async fn auction_buy_stub_never_moves_gold_even_with_manipulated_values() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        ctx.shared.lock().await.players.get_mut("a").unwrap().idia = 243;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();

        c2s_frame(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            70,
            crate::protocol::c2s::AUCTION_BUY,
            serde_json::json!({
                "auction_id": 1,
                // manipulierte Serverfelder: dürfen keine Bedeutung haben
                "price": 1,
                "gold": 999_999,
                "seller_id": "other",
                "seller": "other",
                "active": true
            }),
        )
        .await;
        {
            let w = ctx.shared.lock().await;
            assert_eq!(
                w.players["a"].idia, 243,
                "der Stub darf keinen Goldwert verändern"
            );
            assert_eq!(
                w.players["a"].inventory.count_of("wolf_hide"),
                0,
                "der Stub darf kein Eigentum übertragen"
            );
        }
        assert!(
            rx.try_recv().is_ok(),
            "der Stub muss dem Client eine Ablehnung antworten"
        );
    }

    /// B-1 (Audit 4.7): Der Eigentümerwechsel darf nicht zwischen der
    /// Auflösung der Verbindung und der Fähigkeitsausführung liegen.
    ///
    /// **Ereignisfolge am echten Dispatch-Pfad, ohne Sleep, ohne Timing und
    /// ohne Test-Seam im Produktionscode:** Der Test hält die World-Sperre,
    /// bis der `authenticated`-Lookup des Dispatchs **und** ein Halter-Task
    /// nacheinander darauf warten. Nach dem Freigeben löst der Handler die
    /// Eigentümer-ID **noch vor** dem Wechsel auf, der echte Wechsel
    /// (`commit_login` → `Takeover { old_conn_id: 7 }`) läuft in der Lücke
    /// zwischen Auflösung und Ausführung, und erst danach wird die Absicht
    /// ausgeführt. Maßgeblich ist der unter **derselben** Sperre beim Wechsel
    /// beobachtete Zustand: Danach darf die alte Verbindung weder Mana
    /// verbrauchen noch Cooldown setzen noch Effekte auslösen. Die
    /// abschließende Nicht-Leer-Prüfung belegt, dass die Absicht selbst
    /// gültig ausgeführt wurde.
    #[tokio::test]
    async fn takeover_between_owner_lookup_and_execution_has_no_effect() {
        let mut tctx = test_ctx().await;
        register_ability(&mut tctx, dispatch_ability_def());
        let ctx = &tctx;
        insert_cadence_players(ctx, &[("a", 0.0, 0.0, 100), ("b", 1.0, 0.0, 1000)]).await;
        ctx.shared
            .lock()
            .await
            .players
            .get_mut("a")
            .unwrap()
            .learned_abilities
            .insert("fire_bolt".into());

        // X: die World-Sperre halten, damit die Warteschlange der folgenden
        // Tasks in bekannter Reihenfolge entsteht (Fairness des Mutex).
        let xguard = ctx.shared.lock().await;

        // H: echter Dispatch-Pfad für conn 7 — zum Zeitpunkt der Auflösung
        // noch Eigentümer von "a".
        let h_ctx = Arc::clone(ctx);
        let h = tokio::spawn(async move {
            let sec_cfg = crate::security::SecurityCfg::from(&h_ctx.cfg.security);
            let mut guard = crate::security::ConnGuard::default();
            let (tx, _rx) = mpsc::unbounded_channel();
            c2s_frame(
                &h_ctx,
                &mut guard,
                &sec_cfg,
                &tx,
                80,
                crate::protocol::c2s::ABILITY,
                serde_json::json!({"ability_id": "fire_bolt", "target_id": "b"}),
            )
            .await;
        });
        tokio::task::yield_now().await;

        // Y: hält die Sperre zwischen dem `authenticated`-Lookup des
        // Dispatchs und der Eigentümer-Auflösung des Handlers.
        let y_ctx = Arc::clone(ctx);
        let (held_tx, held_rx) = tokio::sync::oneshot::channel::<()>();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
        let y = tokio::spawn(async move {
            let world = y_ctx.shared.lock().await;
            let _ = held_tx.send(());
            let _ = go_rx.await;
            drop(world);
        });
        tokio::task::yield_now().await;

        drop(xguard);
        held_rx.await.expect("Halter hält die World-Sperre");

        // T: echter Eigentümerwechsel in der Lücke zwischen Auflösung und
        // Ausführung; der Zustand wird unter derselben Sperre beobachtet.
        let t_ctx = Arc::clone(ctx);
        let t = tokio::spawn(async move {
            let mut world = t_ctx.shared.lock().await;
            let outcome = crate::world::commit_login(
                &mut world,
                8,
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
                    account_id: 1,
                    session_id: String::new(),
                    entities: Default::default(),
                    last_activity: std::time::Instant::now(),
                    tx: mpsc::unbounded_channel().0,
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
                    effects: Default::default(),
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
                crate::world::ConnectionFields {
                    tx: mpsc::unbounded_channel().0,
                    session_id: "sess-2".into(),
                    lang: "de".into(),
                },
            )
            .expect("zweite Verbindung desselben Accounts darf übernehmen");
            assert_eq!(
                outcome,
                crate::world::CommitOutcome::Takeover { old_conn_id: 7 },
                "conn 7 wird entmachtet, conn 8 übernimmt"
            );
            let observed = (
                world.players["a"].mana,
                world.players["a"].cooldowns.contains_key("fire_bolt"),
                world.players["b"].hp,
            );
            drop(world);
            observed
        });
        tokio::task::yield_now().await;
        let _ = go_tx.send(());

        let (h_done, observed, y_done) = tokio::join!(h, t, y);
        h_done.expect("Dispatch-Task endet ohne Panik");
        y_done.expect("Halter-Task endet ohne Panik");
        let observed = observed.expect("Takeover-Task endet ohne Panik");

        let w = ctx.shared.lock().await;
        let after = (
            w.players["a"].mana,
            w.players["a"].cooldowns.contains_key("fire_bolt"),
            w.players["b"].hp,
        );
        assert_eq!(
            observed, after,
            "nach dem Eigentümerwechsel darf die alte Verbindung weder Mana \
             verbrauchen noch Cooldown setzen noch Effekte auslösen \
             (beobachtet beim Wechsel {observed:?}, am Ende {after:?})"
        );
        assert_eq!(
            w.players["a"].mana, 42,
            "Nicht-Leer-Prüfung: die Absicht wurde gültig ausgeführt"
        );
        assert!(
            crate::world::is_owner(&w, 8, "a"),
            "die neue Verbindung ist Eigentümer"
        );
        assert!(
            !w.by_conn.contains_key(&7),
            "die alte Verbindung ist entmachtet"
        );
    }

    // ── Audit 4.3 / T-1: Nachweis der Gate-Kette am echten `read_loop` ────
    //
    // Alle Tests in diesem Abschnitt rufen die **Produktionsfunktion**
    // `read_loop` mit echten `Message::Text`-Frames auf. Es wird bewusst
    // **keine** zweite Gate-Pipeline nachgebaut — anders als die test-eigene
    // `pipeline()` in `security.rs` (`security.rs:916`), die den echten
    // Empfangspfad nicht abbildet.
    //
    // **Reihenfolge-Beleg:** Die Aussage „vor dem Parse" wird **nicht** aus
    // fehlender Handler-Wirkung abgeleitet, sondern strukturell am
    // Produktionscode belegt: der Größen-Gate steht in `read_loop` bei
    // `net.rs:582` und endet mit `continue` (`:590`); der JSON-Parse
    // (`net.rs:592`) ist für einen übergroßen Frame dadurch unerreichbar.
    // Es folgen Typ-Whitelist (`:602`) und `dispatch` (`:612`); erst dort
    // liegen Sequenzbeobachtung (`net.rs:831`), Session-/Rate-Gate
    // (`security.rs:242`) und der Handler.
    //
    // **Zuordnung der Gate-Stufe:** Jede Stufe zählt über den vorhandenen
    // Diagnosewert `ConnGuard::violations` genau eine Auffälligkeit
    // (`net.rs:587`, `:596`, `:607`; Session-Zählung in `gate_frame`:
    // `security.rs:265`). Dieser Zähler
    // ordnet die Ablehnung eindeutig zu: ein unbekannter Typ, der die
    // Whitelist passieren würde, liefe im `other`-Zweig von `dispatch`
    // (`net.rs:929`) **ohne** Zählung; ein zu großer Frame, der die
    // Größenstufe passieren würde, würde geparst, gewhitelistet und
    // verlagert den Spieler.

    /// Baut einen echten C2S-Frame über den Produktions-Encoder.
    fn c2s_text(msg_type: i64, data: serde_json::Value) -> String {
        crate::protocol::Frame::new(1, msg_type, data).encode()
    }

    /// Füttert den echten `read_loop` mit echten Anwendungsframes.
    /// Verbindungs-ID 7 entspricht `insert_cadence_players`.
    async fn drive_read_loop(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        frames: Vec<String>,
    ) {
        let (tx, _rx) = mpsc::unbounded_channel();
        // Bewusst per Schleife statt per `map`: `tungstenite::Error` ist ein
        // großer `Err`-Typ, den ein `map`-Closure als Rückgabetyp aufspannt
        // (Clippy `result_large_err`) — die Basis hatte diese Warnung nicht.
        let mut items: Vec<Result<Message, tungstenite::Error>> = Vec::with_capacity(frames.len());
        for t in frames {
            items.push(Ok(Message::Text(t.into())));
        }
        let stream = futures_util::stream::iter(items);
        read_loop(ctx, &tx, 7, guard, sec_cfg, stream).await;
    }

    /// Füttert den echten `read_loop` mit **eingefrorener Uhr**.
    ///
    /// Audit 4.4 (L-1): Alle Frames liegen dadurch im selben 1000-ms-Fenster
    /// der Rate-Stufe. Das ist deterministisch und braucht **keine** Annahme
    /// darüber, dass der Testlauf sicher unter einer Sekunde bleibt, und
    /// keinen `sleep`. Die Uhrquelle selbst ist der einzige Testeingriff;
    /// der geprüfte Pfad (`read_loop` → `dispatch` → `gate_frame` →
    /// Handler) ist unverändert der Produktionspfad.
    async fn drive_read_loop_frozen(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        frames: Vec<String>,
    ) {
        let (tx, _rx) = mpsc::unbounded_channel();
        let mut items: Vec<Result<Message, tungstenite::Error>> = Vec::with_capacity(frames.len());
        for t in frames {
            items.push(Ok(Message::Text(t.into())));
        }
        let base = Instant::now();
        let stream = futures_util::stream::iter(items);
        read_loop_with_clock(ctx, &tx, 7, guard, sec_cfg, stream, || base).await;
    }

    /// F-1-Regression (Audit 4.4): Die Uhr darf **erst nach** der
    /// World-Sperre für `authenticated` abgefragt werden — also unmittelbar vor
    /// dem Gate, wie in der Basis `9d590502`. Wird sie früher abgefragt, ist
    /// der Zeitstempel unter Sperrkontention um die Wartezeit veraltet.
    ///
    /// **Ereignisgesteuert, ohne `sleep` und ohne Annahme über das
    /// Task-Scheduling:** Der Test hält die World-Sperre selbst fest. Ein
    /// `inspect`-Hook am Stream signalisiert, sobald der Frame *ausgeliefert*
    /// wurde — das passiert im selben Poll, in dem `dispatch` betreten wird,
    /// danach parkt der Read-Loop an der gesperrten World-Sperre. Erst wenn
    /// die Sperre freigegeben ist, darf die Uhr laufen.
    ///
    /// Vor der Korrektur (Uhrabfrage als Aufrufargument von `dispatch`) wäre
    /// `calls == 1`, **bevor** die Sperre freigegeben wird — der Test schlägt
    /// dann genau an dieser Zeile fehl.
    #[tokio::test]
    async fn clock_is_queried_only_after_the_world_lock_is_released() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);

        // Die World-Sperre selbst festhalten: `authenticated` kann erst ermittelt
        // werden, wenn der Test sie wieder freigibt. Der Guard bleibt hier im
        // Test-Scope, damit er gezielt freigegeben werden kann.
        let guard_world = ctx.shared.lock().await;
        let clock_calls = Arc::new(AtomicUsize::new(0));
        let clock_saw_free_lock = Arc::new(AtomicUsize::new(0));
        let base = Instant::now();
        let shared = ctx.shared.clone();

        let clock = {
            let calls = clock_calls.clone();
            let saw_free = clock_saw_free_lock.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                // War die World-Sperre zum Abfragezeitpunkt wieder frei?
                if shared.try_lock().is_ok() {
                    saw_free.store(1, Ordering::SeqCst);
                }
                base
            }
        };

        let (tx, _rx) = mpsc::unbounded_channel();
        let frame_yielded = Arc::new(tokio::sync::Notify::new());
        let stream =
            futures_util::stream::iter(vec![Ok::<Message, tungstenite::Error>(Message::Text(
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                )
                .into(),
            ))])
            .inspect({
                let yielded = frame_yielded.clone();
                move |_| {
                    yielded.notify_one();
                }
            });

        let mut rate_guard = crate::security::ConnGuard::default();
        let clock2 = clock.clone();
        let ctx_arc: Arc<Ctx> = ctx.ctx.clone();
        let reader = tokio::spawn(async move {
            read_loop_with_clock(&ctx_arc, &tx, 7, &mut rate_guard, &sec_cfg, stream, clock2).await;
        });

        // Ereignis: der Frame wurde ausgeliefert. Ab hier ist der Read-Loop
        // entweder an der World-Sperre geparkt (korrekt) oder hat die Uhr
        // bereits abgefragt (Fehlerfall).
        frame_yielded.notified().await;
        assert_eq!(
            clock_calls.load(Ordering::SeqCst),
            0,
            "die Uhr wurde abgefragt, bevor die World-Sperre freigegeben wurde"
        );

        // Sperre freigeben, dann den Read-Loop zu Ende laufen lassen.
        drop(guard_world);
        reader.await.expect("Read-Loop-Task");

        assert_eq!(
            clock_calls.load(Ordering::SeqCst),
            1,
            "die Uhr muss genau einmal abgefragt werden"
        );
        assert_eq!(
            clock_saw_free_lock.load(Ordering::SeqCst),
            1,
            "zum Abfragezeitpunkt muss die World-Sperre frei sein"
        );
    }

    /// L-1: Die Rate-Stufe wirkt **am echten `read_loop`**. Kleines
    /// Klassenbudget (`movement_per_sec = 2`), Uhr eingefroren:
    ///
    /// 1. die ersten zwei MOVEs passieren das Gate und **bewegen** den Spieler,
    /// 2. die folgenden zwei MOVEs derselben Klasse werden am Rate-Gate
    ///    verworfen — sichtbar an unveränderter Position und am
    ///    Verletzungszähler,
    /// 3. eine Nachricht **anderer** Klasse (ATTACK) wirkt trotzdem,
    /// 4. die Verbindung liest unterhalb der Verletzungsschwelle weiter.
    #[tokio::test]
    async fn read_loop_rate_gate_drops_excess_frames_and_keeps_other_classes() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100), ("b", 1.0, 0.0, 1000)]).await;
        let mut sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        sec_cfg.movement_per_sec = 2;
        let mut guard = crate::security::ConnGuard::default();

        let move_text = || {
            crate::protocol::Frame::new(
                1,
                crate::protocol::c2s::MOVE,
                serde_json::json!({"dir": [1, 0]}),
            )
            .encode()
        };
        drive_read_loop_frozen(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![
                move_text(),
                move_text(),
                move_text(),
                move_text(),
                c2s_text(
                    crate::protocol::c2s::ATTACK,
                    serde_json::json!({"target_id": "b"}),
                ),
            ],
        )
        .await;

        let world = ctx.shared.lock().await;
        // `dir:[1,0]` ist ein **1-Einheiten-Schritt**: `apply_move`
        // normalisiert die Richtung und begrenzt die Schrittlänge
        // (`min(|d|, 21 m)` bei tick_ms = 100). Genau zwei MOVEs dürfen
        // durch, also x = 2.0; die beiden weiteren verändern nichts.
        assert_eq!(
            world.players["a"].x, 2.0,
            "genau die zwei erlaubten MOVEs dürfen wirken"
        );
        assert_eq!(guard.violations, 2, "jeder Rate-Verstoß zählt genau einmal");
        // Wirkungsnachweis der anderen Klasse: `combat` wird **bewaffnet**
        // (Zustandswechsel), nicht die Schlagfolge — der Taktfix darf die
        // Beobachtung nicht verdecken.
        let armed = world.players["a"]
            .combat
            .as_ref()
            .map(|c| c.target_id.clone());
        assert_eq!(
            armed.as_deref(),
            Some("b"),
            "ATTACK (andere Klasse) muss trotz erschöpftem MOVE-Budget wirken"
        );
    }

    /// L-1: Ein Rate-Verstoß **an der Verletzungsschwelle** beendet die
    /// Verarbeitung kontrolliert. `disconnect_after_violations = 2`:
    /// erster Verstoß ⇒ `Drop` (Verbindung liest weiter), zweiter ⇒
    /// `Disconnect`. Die danach folgenden Frames werden nicht mehr verarbeitet —
    /// belegt an der **ausbleibenden** Bewaffnung des Angriffs, nicht an einem
    /// unveränderten Combat-Takt.
    #[tokio::test]
    async fn read_loop_rate_violation_at_threshold_ends_processing() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100), ("b", 1.0, 0.0, 1000)]).await;
        let mut sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        sec_cfg.movement_per_sec = 1;
        sec_cfg.disconnect_after_violations = 2;
        let mut guard = crate::security::ConnGuard::default();

        let move_text = || {
            crate::protocol::Frame::new(
                1,
                crate::protocol::c2s::MOVE,
                serde_json::json!({"dir": [1, 0]}),
            )
            .encode()
        };
        drive_read_loop_frozen(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![
                move_text(),
                move_text(),
                move_text(),
                c2s_text(
                    crate::protocol::c2s::ATTACK,
                    serde_json::json!({"target_id": "b"}),
                ),
            ],
        )
        .await;

        let world = ctx.shared.lock().await;
        assert_eq!(world.players["a"].x, 1.0, "nur das erste MOVE darf wirken");
        assert_eq!(guard.violations, 2, "Pfad endet genau am Schwellwert");
        assert!(
            world.players["a"].combat.is_none(),
            "nach der Schwelle darf kein weiterer Frame verarbeitet werden"
        );
    }

    /// **VORZUSTAND (überholt, nicht mehr geltend):** Nicht angemeldete,
    /// bekannte Spielnachrichten erhöhten den Verletzungszähler, verbrauchten
    /// **kein** Klassenbudget und lösten im Session-Zweig **auch beim
    /// Erreichen der Schwelle keinen Disconnect** aus;
    /// `read_loop_session_violations_count_but_never_disconnect` hielt am
    /// echten `read_loop` fest, dass mit `disconnect_after_violations = 1` alle
    /// drei Frames weiterverarbeitet werden. Das war eine Beschreibung eines
    /// **offenen** Schutzes (Audit 4.4, R-5), keine Empfehlung und keine
    /// Freigabe.
    ///
    /// **HEUTE (R-5, entschieden):** Bekannte Spielnachrichten ohne gültige
    /// Verbindungszuordnung zählen zur bestehenden Schwelle und trennen bei
    /// Erreichen kontrolliert. Der Test weist das am **echten `read_loop`** nach:
    /// mit Schwelle 1 endet die Verarbeitung nach dem ersten Frame, der
    /// Folgeframe wird **nicht** verarbeitet.
    #[tokio::test]
    async fn read_loop_session_violation_at_threshold_ends_processing() {
        let ctx = test_ctx().await;
        // Player vorhanden, aber bewusst KEINE by_conn-Zuordnung.
        insert_players(&ctx.shared, &["a"]).await;
        let mut sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        sec_cfg.disconnect_after_violations = 1;
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop_frozen(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                );
                3
            ],
        )
        .await;

        assert_eq!(
            guard.violations, 1,
            "die Schwelle ist am ersten Verstoß erreicht; die Verarbeitung endet dort"
        );
        let world = ctx.shared.lock().await;
        assert_eq!(
            (world.players["a"].x, world.players["a"].y),
            (0.0, 0.0),
            "ohne Session darf keine Spielabsicht wirken"
        );
    }

    /// **HEUTE (R-5):** Unter der Schwelle wird weiterhin **verworfen und
    /// gezählt**; erst am Erreichen der Schwelle endet die Verarbeitung. Der
    /// Folgeframe wird nicht verarbeitet — am Zähler ablesbar, weil er sonst
    /// vier beträge.
    #[tokio::test]
    async fn read_loop_session_violations_below_threshold_are_dropped() {
        let ctx = test_ctx().await;
        // Bewusst nur `insert_players`: **ohne** `by_conn`-Zuordnung, damit die
        // Frames den Session-Zweig nehmen. `insert_cadence_players` würde
        // `by_conn` setzen und die Verbindung damit anmelden.
        insert_players(&ctx.shared, &["a"]).await;
        let mut sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        sec_cfg.disconnect_after_violations = 3;
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop_frozen(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![
                // Drei Session-Verstöße: die ersten zwei liegen unter der
                // Schwelle ⇒ Drop und Zählung, der dritte erreicht sie.
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                ),
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                ),
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                ),
                // Folgeframe: darf **nicht** mehr verarbeitet werden.
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                ),
            ],
        )
        .await;

        assert_eq!(
            guard.violations, 3,
            "zwei Verstöße unter der Schwelle, der dritte erreicht sie und beendet die Schleife"
        );
        let world = ctx.shared.lock().await;
        assert_eq!(
            (world.players["a"].x, world.players["a"].y),
            (0.0, 0.0),
            "ohne Session darf keine Spielabsicht wirken"
        );
    }

    /// **HEUTE (R-5, unveränderte Nebeneigenschaft):** Session-Verstöße
    /// verbrauchen weiterhin **kein** Klassenbudget. Am echten `read_loop`
    /// bleibt das Budget der betroffenen Klasse danach vollständig verfügbar,
    /// nachgemessen über `gate_frame` mit angemeldeter Verbindung.
    #[tokio::test]
    async fn read_loop_session_violation_does_not_consume_class_budget() {
        let ctx = test_ctx().await;
        // Player vorhanden, aber KEINE by_conn-Zuordnung ⇒ Session-Verstöße.
        insert_players(&ctx.shared, &["a"]).await;
        let mut sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        sec_cfg.disconnect_after_violations = 100;
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop_frozen(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![c2s_text(crate::protocol::c2s::ATTACK, serde_json::json!({})); 3],
        )
        .await;

        assert_eq!(
            guard.violations, 3,
            "alle drei Frames wurden gezählt (kein break)"
        );

        // Ohne Session-Zuordnung misst `check_rate` die reine
        // Budgetverfügbarkeit der Combat-Klasse. Wären die Verstöße ins
        // Budget eingeflossen, wäre die Queue bereits erschöpft und es
        // gäbe keinen einzigen `Allow`.
        let now = std::time::Instant::now();
        let mut allowed = 0;
        for _ in 0..1000 {
            if crate::security::gate_frame(
                &sec_cfg,
                &mut guard,
                crate::protocol::c2s::ATTACK,
                true,
                now,
            ) == crate::security::GateDecision::Allow
            {
                allowed += 1;
            }
        }
        assert_eq!(
            allowed, sec_cfg.combat_per_sec as usize,
            "Session-Verstöße dürfen kein Klassenbudget verbrauchen"
        );
    }

    // Die folgenden Tests liegen bewusst hier (am Ende des Moduls) und nicht
    // neben `read_error_runs_through_central_cleanup`, weil sie dieselben
    // Helfer (`test_ctx`, `insert_cadence_players`, `insert_players`,
    // `SecurityCfg`) nutzen und die gemeinsame Lesereihenfolge
    // (`read_loop` → `dispatch` → Handler) an einem Ort dokumentieren.

    /// Übergroßer Text-Frame wird vor jeder Handler-Wirkung verworfen.
    /// Der Frame ist bewusst **gültiges JSON**, **gültiger Typ** und trägt
    /// eine wirksame `dir`-Angabe: fiele der Größen-Gate aus, bewegte sich
    /// der Spieler. Damit belegt der Test die Wirkung des Gates und nicht
    /// bloß das Fehlen einer Wirkung.
    #[tokio::test]
    async fn read_loop_drops_oversize_text_before_handler_effect() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();

        let oversize = c2s_text(
            crate::protocol::c2s::MOVE,
            serde_json::json!({"dir": [1, 0], "pad": "x".repeat(sec_cfg.max_frame_bytes)}),
        );
        assert!(
            oversize.len() > sec_cfg.max_frame_bytes,
            "Testframe muss die Grenze wirklich überschreiten"
        );
        drive_read_loop(&ctx, &mut guard, &sec_cfg, vec![oversize]).await;

        let world = ctx.shared.lock().await;
        let p = &world.players["a"];
        assert_eq!(
            (p.x, p.y),
            (0.0, 0.0),
            "übergroßer Frame darf keine Bewegung auslösen"
        );
        assert_eq!(
            guard.violations, 1,
            "Größen-Gate zählt genau eine Auffälligkeit"
        );
    }

    /// Ungültiges JSON wird verworfen (kein Crash, keine Wirkung).
    #[tokio::test]
    async fn read_loop_drops_invalid_json_text() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop(&ctx, &mut guard, &sec_cfg, vec!["{kein json".to_string()]).await;

        let world = ctx.shared.lock().await;
        let p = &world.players["a"];
        assert_eq!((p.x, p.y), (0.0, 0.0));
        assert_eq!(
            guard.violations, 1,
            "Parse-Gate zählt genau eine Auffälligkeit"
        );
    }

    /// Unbekannter Nachrichtentyp wird an der Whitelist verworfen. Ohne die
    /// Whitelist liefe der Frame im `other`-Zweig (`net.rs:929`) und **ohne**
    /// Verletzungszählung; `violations == 1` ordnet ihn daher eindeutig der
    /// Whitelist zu.
    #[tokio::test]
    async fn read_loop_drops_unknown_message_type() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![c2s_text(4242, serde_json::json!({}))],
        )
        .await;

        let world = ctx.shared.lock().await;
        let p = &world.players["a"];
        assert_eq!((p.x, p.y), (0.0, 0.0));
        assert_eq!(
            guard.violations, 1,
            "Whitelist zählt genau eine Auffälligkeit"
        );
    }

    /// Gültige, bekannte Nachricht einer **nicht eingeloggten** Verbindung
    /// wird am Session-Gate verworfen. Der Player existiert dabei
    /// ausdrücklich, ist aber über `by_conn` nicht verbunden — sonst ließe
    /// sich die Gate-Wirkung nicht von der Wirkungslosigkeit des Handlers
    /// unterscheiden (`handle_move` prüft selbst `by_conn`).
    #[tokio::test]
    async fn read_loop_drops_valid_known_message_without_session() {
        let ctx = test_ctx().await;
        // Spieler anlegen, aber bewusst KEINE by_conn-Zuordnung.
        insert_players(&ctx.shared, &["a"]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![c2s_text(
                crate::protocol::c2s::MOVE,
                serde_json::json!({"dir": [1, 0]}),
            )],
        )
        .await;

        let world = ctx.shared.lock().await;
        let p = &world.players["a"];
        assert_eq!(
            (p.x, p.y),
            (0.0, 0.0),
            "Session-Gate muss greifen, obwohl der Handler bereit wäre"
        );
        assert_eq!(
            guard.violations, 1,
            "Session-Gate zählt genau eine Auffälligkeit"
        );
    }

    /// Kontrollnachweis: dieselbe Testumgebung erreicht über `read_loop`
    /// tatsächlich den Wirkungspfad. Ohne diesen Test wäre „keine Wirkung"
    /// in den Fällen oben nicht aussagekräftig.
    #[tokio::test]
    async fn read_loop_delivers_valid_known_message_to_handler() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![c2s_text(
                crate::protocol::c2s::MOVE,
                serde_json::json!({"dir": [1, 0]}),
            )],
        )
        .await;

        let world = ctx.shared.lock().await;
        let x = world.players["a"].x;
        assert!(
            x > 0.0,
            "gültige Nachricht muss den Handler erreichen (x={x})"
        );
        assert_eq!(
            guard.violations, 0,
            "gültige Nachricht ist kein Gate-Verstoß"
        );
    }

    /// Nach einzelnen verworfenen Frames wird weitergelesen, solange die
    /// vorhandene Verletzungsschwelle nicht erreicht ist: alle drei
    /// Ablehnungsarten nacheinander, danach wirkt die gültige Nachricht.
    #[tokio::test]
    async fn read_loop_keeps_reading_after_single_rejected_frames() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        assert!(
            sec_cfg.disconnect_after_violations > 3,
            "Test setzt drei Ablehnungen unter die Schwelle"
        );
        let oversize = c2s_text(
            crate::protocol::c2s::MOVE,
            serde_json::json!({"dir": [1, 0], "pad": "x".repeat(sec_cfg.max_frame_bytes)}),
        );

        drive_read_loop(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![
                "{kein json".to_string(),
                oversize,
                c2s_text(4242, serde_json::json!({})),
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                ),
            ],
        )
        .await;

        let world = ctx.shared.lock().await;
        assert!(
            world.players["a"].x > 0.0,
            "nach drei Ablehnungen wird weiter gelesen und verarbeitet"
        );
        assert_eq!(guard.violations, 3, "jede Ablehnung zählt genau einmal");
    }

    /// Beim vorhandenen Disconnect-Schwellwert endet der Pfad kontrolliert:
    /// bis zur Schwelle wird gezählt, der Folgeframe wird **nicht mehr**
    /// verarbeitet. `read_loop` kehrt dabei normal zurück (kein Panic).
    #[tokio::test]
    async fn read_loop_stops_at_existing_disconnect_threshold() {
        let ctx = test_ctx().await;
        insert_cadence_players(&ctx, &[("a", 0.0, 0.0, 100)]).await;
        let mut sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        sec_cfg.disconnect_after_violations = 3;
        let mut guard = crate::security::ConnGuard::default();

        drive_read_loop(
            &ctx,
            &mut guard,
            &sec_cfg,
            vec![
                "{kein json".to_string(),
                "{auch kein json".to_string(),
                c2s_text(4242, serde_json::json!({})),
                c2s_text(
                    crate::protocol::c2s::MOVE,
                    serde_json::json!({"dir": [1, 0]}),
                ),
            ],
        )
        .await;

        let world = ctx.shared.lock().await;
        let p = &world.players["a"];
        assert_eq!(
            (p.x, p.y),
            (0.0, 0.0),
            "Frame nach erreichter Schwelle darf nicht mehr wirken"
        );
        assert_eq!(guard.violations, 3, "Pfad endet genau am Schwellwert");
    }

    // ── Audit 4.3: Zahlen- und Arraygrenzen des MOVE-Pfads ───────────────
    //
    // Die Aussage „JSON erlaubt kein NaN, daher kein Rechenüberlauf" wird
    // hier **nicht** übernommen: JSON schließt NaN und ±∞ als Literale aus,
    // aber ein endlicher f64-Eingabewert garantiert **keine** endlichen
    // Zwischenergebnisse. Geprüft wird der tatsächliche Parse- und
    // Handlerpfad (Text-Frame → Parse → Whitelist → Session-Gate →
    // `handle_move` → `apply_move`).
    //
    // Hintergrund zum Nicht-Ändern: `apply_move` wäre für `dx = ±∞`
    // tatsächlich nicht endlich (`∞/∞ = NaN`, siehe `world.rs:679`). Diese
    // Eigenschaft ist über den Empfangspfad **nicht erreichbar**, weil der
    // Parser eine außerhalb des f64-Bereichs liegende Zahl ablehnt (siehe
    // `move_frame_numbers_outside_f64_range_never_reach_the_handler`). Der
    // Sicherheitsnachweis ist damit die **Parser-Grenze**, nicht die
    // Robustheit von `apply_move`. `apply_move` wird deshalb bewusst nicht
    // geändert.

    /// Fährt **einen** MOVE-Text-Frame über den echten `read_loop` und
    /// liefert die resultierende Position samt Verletzungszähler.
    async fn move_position_after(
        ctx: &Arc<Ctx>,
        sec_cfg: &crate::security::SecurityCfg,
        text: &str,
    ) -> (f64, f64, u32) {
        // Frischer Ausgangszustand je Fall.
        {
            let mut world = ctx.shared.lock().await;
            world.players.clear();
            world.by_conn.clear();
        }
        insert_cadence_players(ctx, &[("a", 0.0, 0.0, 100)]).await;
        let mut guard = crate::security::ConnGuard::default();
        drive_read_loop(ctx, &mut guard, sec_cfg, vec![text.to_string()]).await;
        let world = ctx.shared.lock().await;
        let p = &world.players["a"];
        (p.x, p.y, guard.violations)
    }

    /// Sehr große, aber endlich darstellbare Werte: `dir:[1e308, 0]`.
    /// Ergebnis muss eine **begrenzte, endliche** Bewegung sein. Der
    /// erwartete Weg ist die Normalisierung (`dx/len`) und der Cap
    /// (210 m/s × 100 ms Tick = 21 m), nicht das Versagen der Rechnung.
    #[tokio::test]
    async fn move_frame_with_finite_but_extreme_values_is_capped_not_overflowed() {
        let ctx = test_ctx().await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let (x, y, violations) = move_position_after(
            &ctx,
            &sec_cfg,
            r#"{"seq":1,"type":2,"data":{"dir":[1e308,0]}}"#,
        )
        .await;
        assert_eq!(violations, 0, "gültiger Frame ist kein Gate-Verstoß");
        assert!(
            x.is_finite() && y.is_finite(),
            "Position muss endlich sein ({x},{y})"
        );
        assert_eq!(
            (x, y),
            (21.0, 0.0),
            "Richtungsnormierung und Speed-Cap müssen greifen"
        );
    }

    /// Zahlen, die der Parser nicht als f64 darstellen kann (`1e400`):
    /// `serde_json` weist sie ab („number out of range"), der Frame scheitert
    /// damit schon an der `Frame`-Deserialisierung und wird am Parse-Gate
    /// (`net.rs:592`) verworfen — **vor** Whitelist, Session-Gate und Handler.
    /// Damit ist `±∞` (und damit die NaN-Eigenschaft von `apply_move`) über
    /// den Empfangspfad nicht erreichbar.
    #[tokio::test]
    async fn move_frame_numbers_outside_f64_range_never_reach_the_handler() {
        let ctx = test_ctx().await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let text = r#"{"seq":1,"type":2,"data":{"dir":[1e400,0]}}"#;
        // Parser-Befund unabhängig vom Realm festhalten.
        assert!(
            serde_json::from_str::<crate::protocol::Frame>(text).is_err(),
            "out-of-range Zahl muss den Parser scheitern lassen"
        );
        let (x, y, violations) = move_position_after(&ctx, &sec_cfg, text).await;
        assert_eq!(violations, 1, "Parse-Gate zählt genau eine Auffälligkeit");
        assert_eq!(
            (x, y),
            (0.0, 0.0),
            "keine Bewegung und keine nicht endliche Position"
        );
    }

    /// Endliche Einzelwerte, deren **Betragsquadratsumme** überläuft
    /// (`hypot(1.7e308, 1.7e308) = ∞`): die Normalisierung teilt dann durch
    /// `∞` und ergibt 0. Das Ergebnis ist kontrolliert (keine Bewegung) und
    /// bleibt endlich — ein stilles No-op, kein Rechenüberlauf.
    #[tokio::test]
    async fn move_frame_with_overflowing_magnitude_stays_finite() {
        let ctx = test_ctx().await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let (x, y, violations) = move_position_after(
            &ctx,
            &sec_cfg,
            r#"{"seq":1,"type":2,"data":{"dir":[1.7e308,1.7e308]}}"#,
        )
        .await;
        assert_eq!(violations, 0, "Frame ist syntaktisch und typseitig gültig");
        assert!(
            x.is_finite() && y.is_finite(),
            "Position muss endlich sein ({x},{y})"
        );
        assert_eq!((x, y), (0.0, 0.0), "Überlauf führt zu kontrolliertem No-op");
    }

    /// Entartete und falsch typisierte `dir`-Formen: leeres Array, Array mit
    /// einem Element, falsche Elementtypen. Alle sind gültiges JSON und
    /// gültiger Typ, werden also **nicht** am Gate verworfen (keine
    /// Verletzungszählung), sondern vom Handler selbst folgenlos behandelt.
    #[tokio::test]
    async fn move_frame_with_degenerate_or_mistyped_dir_makes_no_movement() {
        let ctx = test_ctx().await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        for text in [
            r#"{"seq":1,"type":2,"data":{"dir":[]}}"#,
            r#"{"seq":1,"type":2,"data":{"dir":[1]}}"#,
            r#"{"seq":1,"type":2,"data":{"dir":["a",null]}}"#,
            r#"{"seq":1,"type":2,"data":{"dir":null}}"#,
            r#"{"seq":1,"type":2,"data":{}}"#,
        ] {
            let (x, y, violations) = move_position_after(&ctx, &sec_cfg, text).await;
            assert_eq!(
                (x, y),
                (0.0, 0.0),
                "entartetes dir darf keine Bewegung auslösen: {text}"
            );
            assert!(
                x.is_finite() && y.is_finite(),
                "Position muss endlich bleiben: {text}"
            );
            assert_eq!(
                violations, 0,
                "diese Formen sind kein Gate-Verstoß, sondern Handler-Entscheidung: {text}"
            );
        }
    }

    // ---- NPC-Handel: Dispatch-Tests (echter Dispatcher) ----
    //
    // Diese Tests rufen den echten `dispatch` auf (Routing Typ 6 → Handler
    // inklusive Gate) und prüfen Zustand plus Antwort. Die Fachlogik ist in
    // trade.rs direkt getestet, die Antwortformen am Handler; hier geht es
    // ausschließlich um den Produktions-Dispatchpfad. Wenige Frames je Test
    // (Rate-Budget der Selten-Klasse, keine Sleeps).

    /// Händlerwelt für Dispatch: Spieler "a" (0,0, 500 Idia, 5 Tränke),
    /// Händler npc_5 (1,0), Eigentümer-Verbindung 7.
    async fn insert_trade_dispatch_world(ctx: &Arc<Ctx>) {
        {
            let mut w = ctx.shared.lock().await;
            let (ptx, _prx) = mpsc::unbounded_channel();
            let mut p = crate::world::Player {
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
                account_id: 1,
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
                idia: 500,
                armor: 0,
                weapon_skill: 1,
                combat: None,
                last_strike: None,
                mana: 50,
                max_mana: 50,
                effects: Default::default(),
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
                inventory: crate::inventory::InventoryState::new(8),
                quests: Default::default(),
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
            assert_eq!(p.inventory.try_add(&def, 5).remainder, 0);
            w.players.insert("a".into(), p);
            w.by_conn.insert(7, "a".into());
            w.npcs.insert(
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
                    effects: Default::default(),
                    cooldowns: Default::default(),
                    active_cast: None,
                    face: 0.0,
                    behavior: Default::default(),
                },
            );
            w.item_definitions.insert("hp_potion".into(), def);
            let mut catalog = crate::trade::MerchantCatalog::default();
            catalog.merchants.insert(5);
            catalog.offers.insert(
                (5, "hp_potion".into()),
                crate::trade::MerchantOffer {
                    buy_price: Some(10),
                    sell_price: Some(4),
                },
            );
            w.merchant_catalog = catalog;
        }
    }

    /// Ein NPC_TALK-Frame durch den echten Dispatcher (kein Verbindungsabbruch).
    async fn dispatch_npc_talk(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        tx: &mpsc::UnboundedSender<String>,
        seq: i64,
        data: serde_json::Value,
    ) {
        let frame = crate::protocol::Frame::new(seq, crate::protocol::c2s::NPC_TALK, data);
        assert!(
            !dispatch(ctx, tx, 7, guard, sec_cfg, frame, &Instant::now).await,
            "NPC-Handel trennt die Verbindung nicht"
        );
    }

    fn npc_text_answers(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            let f: crate::protocol::Frame = serde_json::from_str(&m).expect("Frame lesbar");
            if f.msg_type == crate::protocol::s2c::NPC_TEXT {
                out.push(f.data);
            }
        }
        out
    }

    /// INVENTORY-Frames (S2C 23, Eigentümer-Sicht) aus einem Kanal filtern;
    /// andere Typen (z. B. verflochtene PLAYER_TRADE-Pushes) werden ignoriert.
    fn inventory_frames(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<crate::protocol::Frame> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            let f: crate::protocol::Frame = serde_json::from_str(&m).expect("Frame lesbar");
            if f.msg_type == crate::protocol::s2c::INVENTORY {
                out.push(f);
            }
        }
        out
    }

    #[tokio::test]
    async fn dispatch_npc_talk_routes_buy_to_handler() {
        let ctx = test_ctx().await;
        insert_trade_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        dispatch_npc_talk(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            11,
            serde_json::json!({
                "npc_id": "npc_5", "action": "buy", "item_id": "hp_potion", "count": 2
            }),
        )
        .await;
        let answers = npc_text_answers(&mut rx);
        assert_eq!(answers.len(), 1, "genau eine Händlerantwort");
        assert_eq!(answers[0]["ok"], true);
        assert_eq!(answers[0]["total_price"], 20);
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].idia, 480);
        assert_eq!(w.players["a"].inventory.count_of("hp_potion"), 7);
    }

    /// NPC-Kauf pusht nach NPC_TEXT den neuen Eigentümer-Stand (INVENTORY):
    /// Idia 480, hp_potion-Stack mit UUID/Name/Menge — UUID-genau wählbar.
    #[tokio::test]
    async fn dispatch_npc_buy_pushes_inventory_state() {
        let ctx = test_ctx().await;
        insert_trade_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        dispatch_npc_talk(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            11,
            serde_json::json!({
                "npc_id": "npc_5", "action": "buy", "item_id": "hp_potion", "count": 2
            }),
        )
        .await;
        let pushes = inventory_frames(&mut rx);
        assert_eq!(pushes.len(), 1, "genau ein INVENTORY-Push nach Kauf");
        assert_eq!(pushes[0].seq, 0, "Push ohne seq-Echo");
        let d = &pushes[0].data;
        assert_eq!(d["ok"], true);
        assert_eq!(d["idia"], 480);
        assert_eq!(d["base_slots"], 8);
        let slots = d["slots"].as_array().expect("slots ist Liste");
        let stack = slots
            .iter()
            .find(|s| s["item"]["item_id"] == "hp_potion")
            .expect("gekaufter Stack im Stand");
        assert_eq!(stack["item"]["count"], 7);
        assert!(
            !stack["item"]["item_uuid"].as_str().unwrap_or("").is_empty(),
            "UUID für UUID-genaue Auswahl"
        );
        assert_eq!(stack["item"]["name"], "Heiltrank");
        assert!(d.get("bags").is_some(), "Rucksackbereich vorhanden");
        assert!(d.get("equipment").is_some(), "Equipmentbereich vorhanden");
    }

    #[tokio::test]
    async fn dispatch_repeated_same_seq_buys_twice() {
        // Wiederholte gültige Absicht (gleiche seq!) = weitere Operation;
        // seq bleibt Korrelation und wird nur zurückgespiegelt.
        let ctx = test_ctx().await;
        insert_trade_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        for _ in 0..2 {
            dispatch_npc_talk(
                &ctx,
                &mut guard,
                &sec_cfg,
                &tx,
                5,
                serde_json::json!({
                    "npc_id": "npc_5",
                    "action": "buy",
                    "item_id": "hp_potion",
                    "count": 1
                }),
            )
            .await;
        }
        let answers = npc_text_answers(&mut rx);
        assert_eq!(answers.len(), 2);
        assert!(answers.iter().all(|v| v["ok"] == true));
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].idia, 480, "zweimal abgebucht");
        assert_eq!(w.players["a"].inventory.count_of("hp_potion"), 7);
    }

    #[tokio::test]
    async fn dispatch_sell_then_buyback_roundtrip() {
        let ctx = test_ctx().await;
        insert_trade_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let uuid = ctx.shared.lock().await.players["a"].inventory.base_slots[0]
            .as_ref()
            .unwrap()
            .item_uuid
            .clone();
        dispatch_npc_talk(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            1,
            serde_json::json!({"npc_id": "npc_5", "action": "sell", "item_uuid": uuid, "count": 5}),
        )
        .await;
        // Verkaufte UUID aus der History lesen (Buyback-Kennung).
        let hid = ctx.shared.lock().await.sell_history["a"]
            .iter()
            .next()
            .unwrap()
            .item_uuid()
            .to_string();
        dispatch_npc_talk(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            2,
            serde_json::json!({"npc_id": "npc_5", "action": "buyback", "history_id": hid}),
        )
        .await;
        let answers = npc_text_answers(&mut rx);
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[1]["ok"], true);
        assert_eq!(answers[1]["item_uuid"], hid);
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].inventory.count_of("hp_potion"), 5);
        assert_eq!(w.players["a"].idia, 500, "20 erhalten, 20 zurück");
        assert!(w.sell_history["a"].is_empty());
    }

    #[tokio::test]
    async fn dispatch_unknown_merchant_leaves_state() {
        let ctx = test_ctx().await;
        insert_trade_dispatch_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        dispatch_npc_talk(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            1,
            serde_json::json!({"npc_id": "npc_99", "action": "open"}),
        )
        .await;
        let answers = npc_text_answers(&mut rx);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["ok"], false);
        assert_eq!(answers[0]["reason"], "unknown_npc");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].idia, 500);
        assert!(!w.players["a"].dirty.any());
    }

    #[tokio::test]
    async fn dispatch_npc_quest_offer_accept_and_rejection_keep_seq() {
        let (ctx, store) = crate::npc_quest::tests::fixture(0, false).await;
        let sec = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        for (seq, action, npc, quest) in [(501, "quest_offers", "npc_5", ""),
            (502, "quest_accept", "npc_5", "missing"), (503, "quest_accept", "npc_5", "q")]
        {
            assert!(!dispatch(&ctx, &tx, 7, &mut guard, &sec,
                Frame::new(seq, c2s::NPC_TALK, serde_json::json!({"action": action,
                    "npc_id": npc, "quest_id": quest, "account_id": 999})), &Instant::now).await);
        }
        let mut answers = Vec::new();
        while let Ok(raw) = rx.try_recv() { answers.push(serde_json::from_str::<Frame>(&raw).unwrap()); }
        assert_eq!(answers.iter().map(|f| f.seq).collect::<Vec<_>>(), vec![501, 502, 503]);
        assert!(answers.iter().all(|f| f.msg_type == crate::protocol::s2c::NPC_TEXT));
        assert_eq!(answers[0].data["quests"][0]["quest_id"], "q");
        assert_eq!(answers[1].data["reason"], "unknown_quest");
        assert_eq!(answers[2].data["state"], "ACTIVE");
        assert_eq!(store.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn dispatch_quest_turn_in_preview_and_durable_completion() {
        let (ctx, store) = crate::npc_quest::tests::turn_in_fixture(true).await;
        let sec = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        for (seq, action) in [(601, "quest_turn_ins"), (602, "quest_turn_in")] {
            assert!(!dispatch(&ctx, &tx, 7, &mut guard, &sec,
                Frame::new(seq, c2s::NPC_TALK, serde_json::json!({
                    "action": action, "npc_id": "npc_5", "quest_id": "q",
                    "account_id": 999, "state": "COMPLETED", "reward_idia": i64::MAX
                })), &Instant::now).await);
        }
        let preview: Frame = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        let result: Frame = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(preview.seq, 601);
        assert_eq!(preview.data["quests"][0]["rewards"]["idia"], 7);
        assert_eq!(preview.data["quests"][0]["can_turn_in"], true);
        assert_eq!(result.seq, 602);
        assert_eq!(result.data["state"], "COMPLETED");
        assert_eq!(ctx.shared.lock().await.players["7"].quests["q"].state, crate::quest::QuestState::Completed);
        // The completion used the spool/drain path (real file), not the accept store.
        assert_eq!(ctx.persist.spool().count_batches().unwrap(), 1);
        assert_eq!(store.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn npc_quest_logout_waits_for_confirmed_acceptance_handoff() {
        let (ctx, store) = crate::npc_quest::tests::fixture(0, true).await;
        let c = ctx.clone();
        let acceptance = tokio::spawn(async move {
            let (tx, _rx) = mpsc::unbounded_channel();
            handlers::handle_npc_talk(&c, &tx, 7, 1, &serde_json::json!({
                "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        });
        store.entered.notified().await;
        let c = ctx.clone();
        let shared = c.shared.clone();
        let logout = tokio::spawn(async move {
            let flush: DisconnectFlush = Box::new(move || {
                let shared = shared.clone();
                Box::pin(async move {
                    assert_eq!(shared.lock().await.players["held"].quests["q"].state, crate::quest::QuestState::Active);
                    Ok(())
                })
            });
            finish_owner(&c, 7, "held", flush, Box::new(|_| Box::pin(async { Ok(()) }))).await
        });
        assert!(ctx.persist.player_gate("held").await.try_lock_owned().await.is_none());
        store.release.add_permits(1);
        acceptance.await.unwrap();
        assert!(logout.await.unwrap());
        assert!(!ctx.shared.lock().await.players.contains_key("held"));
        assert_eq!(store.rows.lock().unwrap()["held"].state, crate::quest::QuestState::Active);
    }

    #[tokio::test]
    async fn npc_quest_real_takeover_adopts_confirmed_ram_not_stale_candidate() {
        let (ctx, store) = crate::npc_quest::tests::fixture(0, true).await;
        let (candidate_ctx, _) = crate::npc_quest::tests::fixture(0, false).await;
        let candidate = candidate_ctx.shared.lock().await.players.remove("held").unwrap();
        let c = ctx.clone();
        let acceptance = tokio::spawn(async move {
            let (tx, _rx) = mpsc::unbounded_channel();
            handlers::handle_npc_talk(&c, &tx, 7, 1, &serde_json::json!({
                "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        });
        store.entered.notified().await;
        let c = ctx.clone();
        let takeover = tokio::spawn(async move {
            let _gate = c.persist.player_gate("held").await.lock_owned().await;
            let (tx, _rx) = mpsc::unbounded_channel();
            let mut world = c.shared.lock().await;
            let outcome = crate::world::commit_login(&mut world, 8, candidate,
                crate::world::ConnectionFields { tx, session_id: "new".into(), lang: "de".into() }).unwrap();
            assert_eq!(outcome, crate::world::CommitOutcome::Takeover { old_conn_id: 7 });
        });
        store.release.add_permits(1);
        acceptance.await.unwrap();
        takeover.await.unwrap();
        let w = ctx.shared.lock().await;
        assert!(!w.by_conn.contains_key(&7));
        assert_eq!(w.by_conn[&8], "held");
        assert_eq!(w.players["held"].quests["q"].state, crate::quest::QuestState::Active);
    }

    /// Logout of a character whose acceptance is still OUTSTANDING (modelled
    /// Uncertain COMMIT, then permanent DB failure): the retry pass keeps it
    /// pending, Logout still completes, and NO false ACTIVE is ever asserted.
    #[tokio::test]
    async fn npc_quest_logout_of_pending_char_never_falsely_active_stays_pending() {
        let (ctx, store) = crate::npc_quest::tests::fixture(3, false).await;
        let (tx, _rx) = mpsc::unbounded_channel();
        handlers::handle_npc_talk(&ctx, &tx, 7, 1, &serde_json::json!({
            "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        // modelled COMMIT landed in the row, but RAM has NO false ACTIVE.
        assert_eq!(store.rows.lock().unwrap().len(), 1);
        assert!(ctx.shared.lock().await.players["held"].quests.get("q").is_none());
        let shared = ctx.shared.clone();
        let flush: DisconnectFlush = Box::new(move || {
            let shared = shared.clone();
            Box::pin(async move {
                // at Logout the acceptance is still not ACTIVE in RAM.
                assert!(shared.lock().await.players["held"].quests.get("q").is_none());
                Ok(())
            })
        });
        let write_logout: DisconnectLogout = Box::new(|_| Box::pin(async { Ok(()) }));
        let removed = finish_owner(&ctx, 7, "held", flush, write_logout).await;
        assert!(removed);
        // the open acceptance stays nachvollbar erfasst (not forgotten/active).
        assert!(ctx.shared.lock().await.pending_quest_acceptances
            .get("held").iter().flat_map(|v| v.iter()).any(|p| p.quest_id == "q"));
        // the modelled DB row remains the authority for the next Login.
        assert_eq!(store.rows.lock().unwrap().len(), 1);
    }

    /// Takeover of a character whose acceptance is still OUTSTANDING: the new
    /// connection adopts the current RAM (no false ACTIVE); the pending entry
    /// is neither clobbered nor falsely resolved (no unsafe Gate release).
    #[tokio::test]
    async fn npc_quest_takeover_of_pending_char_adopts_authoritative_not_false_active() {
        let (ctx, store) = crate::npc_quest::tests::fixture(3, false).await;
        let (candidate_ctx, _) = crate::npc_quest::tests::fixture(0, false).await;
        let candidate = candidate_ctx.shared.lock().await.players.remove("held").unwrap();
        let (tx, _rx) = mpsc::unbounded_channel();
        handlers::handle_npc_talk(&ctx, &tx, 7, 1, &serde_json::json!({
            "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        assert_eq!(store.rows.lock().unwrap().len(), 1);
        assert!(ctx.shared.lock().await.players["held"].quests.get("q").is_none());
        let c = ctx.clone();
        let takeover = tokio::spawn(async move {
            let _gate = c.persist.player_gate("held").await.lock_owned().await;
            let (tx, _rx) = mpsc::unbounded_channel();
            let mut world = c.shared.lock().await;
            let outcome = crate::world::commit_login(&mut world, 8, candidate,
                crate::world::ConnectionFields { tx, session_id: "new".into(), lang: "de".into() }).unwrap();
            assert_eq!(outcome, crate::world::CommitOutcome::Takeover { old_conn_id: 7 });
        });
        takeover.await.unwrap();
        let w = ctx.shared.lock().await;
        assert!(!w.by_conn.contains_key(&7));
        assert_eq!(w.by_conn[&8], "held");
        // no false ACTIVE adopted; the pending entry survives the takeover.
        assert!(w.players["held"].quests.get("q").is_none());
        assert!(w.pending_quest_acceptances
            .get("held").iter().flat_map(|v| v.iter()).any(|p| p.quest_id == "q"));
    }

    /// The open acceptance holds NO gate forever: the affected character's own
    /// Gate is free (its persist/logout can proceed) and an unrelated
    /// character's Gate is independently acquirable, so other characters remain
    /// securable while one acceptance is outstanding.
    #[tokio::test]
    async fn npc_quest_pending_on_one_char_leaves_other_gates_free() {
        let (ctx, store) = crate::npc_quest::tests::fixture(3, false).await;
        let (tx, _rx) = mpsc::unbounded_channel();
        handlers::handle_npc_talk(&ctx, &tx, 7, 1, &serde_json::json!({
            "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        assert!(ctx.persist.player_gate("held").await.try_lock_owned().await.is_some());
        assert!(ctx.persist.player_gate("other").await.try_lock_owned().await.is_some());
        let resolved = crate::npc_quest::retry_quest_acceptances(
            crate::npc_quest::build_accept_store(&ctx),
            &ctx.persist,
            ctx.shared.clone(),
            None,
            crate::npc_quest::QUEST_ACCEPT_IO_TIMEOUT,
        ).await.unwrap();
        assert_eq!(resolved, 0);
        assert_eq!(store.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    /// Shutdown's WHOLE retry pass is capped by a real Deadline: even a hanging
    /// attempt (Acquire+SQL+COMMIT never returns) and a blocked per-character
    /// Gate stay within the budget. Entries remain pending (registered before
    /// any attempt); no false ACTIVE. The Deadline (not the per-attempt bound)
    /// is what bounds the pass here.
    #[tokio::test]
    async fn npc_quest_shutdown_deadline_bounds_hang_and_blocked_gate() {
        let (ctx, store) = crate::npc_quest::tests::fixture(4, false).await;
        let (tx, _rx) = mpsc::unbounded_channel();
        handlers::handle_npc_talk(&ctx, &tx, 7, 1, &serde_json::json!({
            "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        let within = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            crate::npc_quest::retry_quest_acceptances(
                crate::npc_quest::build_accept_store(&ctx),
                &ctx.persist,
                ctx.shared.clone(),
                None,
                crate::npc_quest::QUEST_ACCEPT_IO_TIMEOUT,
            ),
        ).await;
        // Deadline elapsed (per-attempt bound 2s > 50ms deadline) -> bounded.
        assert!(within.is_err());
        // Gate released when the Deadline cancels the retry future.
        assert!(ctx.persist.player_gate("held").await.try_lock_owned().await.is_some());
        // entry stays pending, no false ACTIVE.
        assert!(ctx.shared.lock().await.pending_quest_acceptances
            .get("held").iter().flat_map(|v| v.iter()).any(|p| p.quest_id == "q"));
        assert!(ctx.shared.lock().await.players["held"].quests.get("q").is_none());
    }

    /// Shutdown's bounded resolution pass (the SAME call `async_main` makes):
    /// under permanent failure it TERMINATES (no hang, no endless task) and
    /// leaves a nachvollbar open state that yields a defined error count.
    #[tokio::test]
    async fn npc_quest_shutdown_open_acceptance_reaches_defined_state_within_budget() {
        let (ctx, store) = crate::npc_quest::tests::fixture(3, false).await;
        let (tx, _rx) = mpsc::unbounded_channel();
        handlers::handle_npc_talk(&ctx, &tx, 7, 1, &serde_json::json!({
            "action": "quest_accept", "npc_id": "npc_5", "quest_id": "q"})).await;
        let resolved = crate::npc_quest::retry_quest_acceptances(
            crate::npc_quest::build_accept_store(&ctx),
            &ctx.persist,
            ctx.shared.clone(),
            None,
            crate::npc_quest::QUEST_ACCEPT_IO_TIMEOUT,
        ).await.unwrap();
        assert_eq!(resolved, 0);
        let open: usize = ctx.shared.lock().await.pending_quest_acceptances
            .values().map(|v| v.len()).sum();
        assert_eq!(open, 1);
        assert!(ctx.shared.lock().await.players["held"].quests.get("q").is_none());
        assert_eq!(store.rows.lock().unwrap().len(), 1);
    }

    /// Crash-before-RAM-handoff model: a retained, immutable completion order
    /// (prepared entry + durable spool file) is resolved over the SAME idempotent
    /// path BEFORE the logout gate. Logout converges RAM to COMPLETED and never
    /// asserts a false COMPLETED while the order is still open.
    #[tokio::test]
    async fn npc_quest_logout_resolves_open_completion_before_gate() {
        let (ctx, _store) = crate::npc_quest::tests::turn_in_fixture(true).await;
        let req = crate::persist::QuestCompletionRequest {
            commit_id: crate::persist::quest_commit_id("7", "q", 0),
            character_id: "7".into(),
            quest_id: "q".into(),
            rewards: ctx.quest.find_definition("q").unwrap().rewards.clone(),
        };
        {
            let mut w = ctx.shared.lock().await;
            let prepared = crate::persist::prepare_quest_completion(
                &w, &req, &ctx.cfg.progression, &ctx.quest,
            ).unwrap();
            w.prepared_quest_completions.insert(req.commit_id, prepared.clone());
        }
        crate::npc_quest::retry_quest_completions_for(&ctx, Some(&["7".to_string()])).await.unwrap();
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["7"].quests["q"].state, crate::quest::QuestState::Completed);
        assert!(w.prepared_quest_completions.is_empty());
        assert_eq!(w.players["7"].persist_revision, 1);
    }

    #[tokio::test]
    async fn dispatch_rejects_sale_with_unresolvable_quest() {
        // Echter Dispatcher: ACTIVE Quest ohne Definition → kontrollierte
        // Ablehnung ohne Mutation (kein fail-open im Produktionspfad).
        let ctx = test_ctx().await;
        insert_trade_dispatch_world(&ctx).await;
        {
            let mut w = ctx.shared.lock().await;
            w.players.get_mut("a").unwrap().quests.insert(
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
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let uuid = ctx.shared.lock().await.players["a"].inventory.base_slots[0]
            .as_ref()
            .unwrap()
            .item_uuid
            .clone();
        dispatch_npc_talk(
            &ctx,
            &mut guard,
            &sec_cfg,
            &tx,
            1,
            serde_json::json!({
                "npc_id": "npc_5", "action": "sell", "item_uuid": uuid, "count": 1
            }),
        )
        .await;
        let answers = npc_text_answers(&mut rx);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["ok"], false);
        assert_eq!(answers[0]["reason"], "quest_data_unavailable");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["a"].inventory.count_of("hp_potion"), 5);
        assert_eq!(w.players["a"].idia, 500);
        assert!(!w.players["a"].dirty.any());
    }

    /// Ein PLAYER_TRADE-Frame durch den echten Dispatcher (kein Abbruch).
    async fn dispatch_player_trade(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        tx: &mpsc::UnboundedSender<String>,
        conn: u64,
        seq: i64,
        data: serde_json::Value,
    ) {
        let frame = crate::protocol::Frame::new(seq, crate::protocol::c2s::PLAYER_TRADE, data);
        assert!(
            !dispatch(ctx, tx, conn, guard, sec_cfg, frame, &Instant::now).await,
            "Spielerhandel trennt die Verbindung nicht"
        );
    }

    fn player_trade_frames(
        rx: &mut mpsc::UnboundedReceiver<String>,
    ) -> Vec<crate::protocol::Frame> {
        let mut out = Vec::new();
        while let Ok(m) = rx.try_recv() {
            let f: crate::protocol::Frame = serde_json::from_str(&m).expect("Frame lesbar");
            // Nur PLAYER_TRADE herausfiltern: INVENTORY-Pushes (S2C 23)
            // teilen sich die Kanäle und werden separat geprüft.
            if f.msg_type == crate::protocol::s2c::PLAYER_TRADE {
                out.push(f);
            }
        }
        out
    }

    fn pt_player(
        id: &str,
        x: f64,
        idia: i64,
        tx: mpsc::UnboundedSender<String>,
    ) -> crate::world::Player {
        crate::world::Player {
            id: id.into(),
            name: id.into(),
            x,
            y: 0.0,
            face: 0.0,
            ping_ms: 0,
            zone_id: 0,
            hp: 100,
            max_hp: 100,
            lang: "de".into(),
            account_id: 1,
            session_id: String::new(),
            entities: Default::default(),
            last_activity: std::time::Instant::now(),
            tx,
            char_class: "Adventurer".into(),
            appearance: Default::default(),
            class: crate::class::ClassStatus::Adventurer,
            faction_transition: false,
            level: 1,
            exp: 0,
            free_attr_points: 0,
            rested_pool: 0,
            idia,
            armor: 0,
            weapon_skill: 1,
            combat: None,
            last_strike: None,
            mana: 50,
            max_mana: 50,
            effects: Default::default(),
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
            inventory: crate::inventory::InventoryState::new(8),
            quests: Default::default(),
            dirty: Default::default(),
            persist_generation: 0,
            persist_revision: 0,
        }
    }

    /// Zwei Nachbarn mit beobachtbaren Partnerkanälen für Spielerhandel-
    /// Dispatch-Tests (kanonische IDs, Abstand 2 m, Trank gegen Schwert).
    async fn insert_player_trade_world(
        ctx: &Arc<Ctx>,
    ) -> (
        mpsc::UnboundedReceiver<String>,
        mpsc::UnboundedReceiver<String>,
    ) {
        let (tx1, rx1) = mpsc::unbounded_channel();
        let (tx2, rx2) = mpsc::unbounded_channel();
        {
            let mut w = ctx.shared.lock().await;
            let mut p1 = pt_player("1", 0.0, 100, tx1);
            let mut p2 = pt_player("2", 2.0, 50, tx2);
            let mut def = crate::item::ItemDefinition::new(
                "hp_potion",
                "Heiltrank",
                crate::item::ItemCategory::Potion,
            );
            def.max_stack = 20;
            let mut pot = crate::item::ItemInstance::new(
                "pot-1",
                "hp_potion",
                crate::item::ItemModifiers::default(),
            );
            pot.count = 10;
            p1.inventory.base_slots[0] = Some(pot);
            let mut sword = crate::item::ItemDefinition::new(
                "eisenschwert",
                "Eisenschwert",
                crate::item::ItemCategory::Weapon,
            );
            // Ausrüstungs-Achsen (Migration 029): achsenpflichtige Kategorie.
            sword.equip_subtype = Some("sword".into());
            sword.handling = Some("one_handed".into());
            let mut sw = crate::item::ItemInstance::new(
                "sword-2",
                "eisenschwert",
                crate::item::ItemModifiers::default(),
            );
            sw.count = 1;
            p2.inventory.base_slots[0] = Some(sw);
            w.item_definitions.insert("hp_potion".into(), def);
            w.item_definitions.insert("eisenschwert".into(), sword);
            w.players.insert("1".into(), p1);
            w.players.insert("2".into(), p2);
            w.by_conn.insert(7, "1".into());
            w.by_conn.insert(8, "2".into());
        }
        (rx1, rx2)
    }

    /// Spielerhandel Ende-zu-Ende: Einladung, Angebote und beidseitige
    /// Bestätigung über den echten Dispatch- und bestehenden Commit-Pfad;
    /// `seq` wird zurückgespiegelt, der Partner sieht die gemeinsame
    /// Angebotssicht, Erfolg erst nach Dauerhaftigkeitsgrenze. Wiederholte
    /// Bestätigung (gleiche `seq`) erzeugt keinen Zweiteffekt.
    #[tokio::test]
    async fn dispatch_player_trade_full_swap_with_seq_correlation() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let (mut rx1, mut rx2) = insert_player_trade_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let mut g2 = crate::security::ConnGuard::default();
        let (tx7, mut rx7) = mpsc::unbounded_channel();
        let (tx8, mut rx8) = mpsc::unbounded_channel();
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            41,
            serde_json::json!({"action": "request", "target_id": "2"}),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        assert_eq!(rep.len(), 1);
        assert_eq!(rep[0].seq, 41);
        assert_eq!(rep[0].data["ok"], true);
        let dialog_id = rep[0].data["dialog_id"].as_str().unwrap().to_string();
        let push = player_trade_frames(&mut rx2);
        assert_eq!(push.len(), 1);
        assert_eq!(push[0].seq, 0);
        assert_eq!(push[0].data["event"], "invited");
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            7,
            serde_json::json!({"action": "accept", "dialog_id": dialog_id}),
        )
        .await;
        let rep = player_trade_frames(&mut rx8);
        assert_eq!(rep.len(), 1);
        assert_eq!(rep[0].seq, 7);
        assert_eq!(rep[0].data["dialog"]["state"], "open");
        assert_eq!(player_trade_frames(&mut rx1).len(), 1);
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            13,
            serde_json::json!({
                "action": "offer", "dialog_id": dialog_id,
                "items": [{"item_uuid": "pot-1", "count": 3}], "idia": 10,
            }),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        assert_eq!(rep[0].seq, 13);
        assert_eq!(rep[0].data["dialog"]["version"], 1);
        assert_eq!(player_trade_frames(&mut rx2).len(), 1);
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            14,
            serde_json::json!({
                "action": "offer", "dialog_id": dialog_id,
                "items": [{"item_uuid": "sword-2", "count": 1}], "idia": 0,
            }),
        )
        .await;
        let rep = player_trade_frames(&mut rx8);
        assert_eq!(rep[0].seq, 14);
        assert_eq!(rep[0].data["dialog"]["version"], 2);
        let push = player_trade_frames(&mut rx1);
        assert_eq!(push[0].data["event"], "updated");
        // Beide Seiten sehen dieselbe gemeinsame Angebotssicht, ohne fremde
        // Inventar- oder Kontodaten (nur angebotene Instanzen + Idia).
        assert_eq!(push[0].data["dialog"]["offers"][0]["idia"], 10);
        assert_eq!(
            push[0].data["dialog"]["offers"][1]["items"][0]["item_uuid"],
            "sword-2"
        );
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            15,
            serde_json::json!({"action": "confirm", "dialog_id": dialog_id, "version": 2}),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        assert_eq!(rep[0].seq, 15);
        assert_eq!(
            rep[0].data["dialog"]["confirmed"],
            serde_json::json!([true, false])
        );
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            16,
            serde_json::json!({"action": "confirm", "dialog_id": dialog_id, "version": 2}),
        )
        .await;
        // Commit-Folgemeldungen laufen über die jeweils aktuelle
        // Spieler-Verbindung (produktionell identisch zum Conn-Kanal;
        // Takeover-sicher): Der Auslöser erhält sie auf seinem
        // Spielerkanal mit seq-Echo, die verdrängte Conn bleibt stumm.
        assert!(player_trade_frames(&mut rx8).is_empty());
        let rep = player_trade_frames(&mut rx2);
        // Spielerkanal 2 trägt die Vorgeschichte (confirmed); der letzte
        // Frame ist das Commit-Ergebnis mit seq-Echo.
        assert_eq!(rep.len(), 2);
        assert_eq!(rep[0].data["event"], "confirmed");
        let last = rep.last().unwrap();
        assert_eq!(last.seq, 16);
        assert_eq!(last.data["event"], "committed");
        assert_eq!(last.data["idia"], 60);
        let push = player_trade_frames(&mut rx1);
        assert_eq!(push.len(), 1);
        assert_eq!(push[0].seq, 0);
        assert_eq!(push[0].data["event"], "committed");
        assert_eq!(push[0].data["idia"], 90);
        {
            let w = ctx.shared.lock().await;
            assert_eq!(w.players["1"].inventory.count_of("eisenschwert"), 1);
            assert_eq!(w.players["1"].inventory.count_of("hp_potion"), 7);
            assert_eq!(w.players["2"].inventory.count_of("hp_potion"), 3);
            assert_eq!(w.players["1"].persist_revision, 1);
            assert_eq!(w.players["2"].persist_revision, 1);
        }
        // Wiederholte Bestätigung mit gleicher seq: stabil abgelehnt, kein
        // Zweiteffekt (kein zweiter Commit, keine weitere Mutation).
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            16,
            serde_json::json!({"action": "confirm", "dialog_id": dialog_id, "version": 2}),
        )
        .await;
        let rep = player_trade_frames(&mut rx8);
        assert_eq!(rep.len(), 1);
        assert_eq!(rep[0].seq, 16);
        assert_eq!(rep[0].data["ok"], false);
        assert_eq!(rep[0].data["reason"], "no_dialog");
        let w = ctx.shared.lock().await;
        assert_eq!(w.players["1"].persist_revision, 1);
        assert_eq!(w.players["1"].inventory.count_of("hp_potion"), 7);
    }

    /// Spielerhandel-Commit pusht je Partei den neuen Eigentümer-Stand
    /// (INVENTORY, seq 0): eigene Idia/Slots nach Tausch, keine fremden Daten.
    /// Pending löst keinen Push aus (Pending ist kein Erfolg) — hier wird der
    /// klare Commit-Fall über den echten Commit-Pfad belegt.
    #[tokio::test]
    async fn dispatch_player_trade_commit_pushes_inventory_to_both_parties() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let (mut rx1, mut rx2) = insert_player_trade_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let mut g2 = crate::security::ConnGuard::default();
        let (tx7, mut rx7) = mpsc::unbounded_channel();
        let (tx8, mut rx8) = mpsc::unbounded_channel();
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            41,
            serde_json::json!({"action": "request", "target_id": "2"}),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        let dialog_id = rep[0].data["dialog_id"].as_str().unwrap().to_string();
        let _ = player_trade_frames(&mut rx2);
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            7,
            serde_json::json!({"action": "accept", "dialog_id": dialog_id}),
        )
        .await;
        let _ = player_trade_frames(&mut rx8);
        let _ = player_trade_frames(&mut rx1);
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            13,
            serde_json::json!({
                "action": "offer", "dialog_id": dialog_id,
                "items": [{"item_uuid": "pot-1", "count": 3}], "idia": 10,
            }),
        )
        .await;
        let _ = player_trade_frames(&mut rx7);
        let _ = player_trade_frames(&mut rx2);
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            14,
            serde_json::json!({
                "action": "offer", "dialog_id": dialog_id,
                "items": [{"item_uuid": "sword-2", "count": 1}], "idia": 0,
            }),
        )
        .await;
        let _ = player_trade_frames(&mut rx8);
        let _ = player_trade_frames(&mut rx1);
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            15,
            serde_json::json!({"action": "confirm", "dialog_id": dialog_id, "version": 2}),
        )
        .await;
        let _ = player_trade_frames(&mut rx7);
        dispatch_player_trade(
            &ctx,
            &mut g2,
            &sec_cfg,
            &tx8,
            8,
            16,
            serde_json::json!({"action": "confirm", "dialog_id": dialog_id, "version": 2}),
        )
        .await;
        // Commit-Folgestände laufen über die Spielerkanäle (Takeover-sicher):
        // je genau ein INVENTORY-Push mit eigenem Stand, seq 0.
        let inv1 = inventory_frames(&mut rx1);
        assert_eq!(inv1.len(), 1, "Partei 1 erhält genau einen Stand-Push");
        assert_eq!(inv1[0].seq, 0);
        assert_eq!(inv1[0].data["ok"], true);
        assert_eq!(inv1[0].data["idia"], 90);
        let slots1 = inv1[0].data["slots"].as_array().expect("slots ist Liste");
        assert!(
            slots1
                .iter()
                .any(|s| s["item"]["item_id"] == "eisenschwert" && s["item"]["count"] == 1),
            "Partei 1 hält das getauschte Schwert"
        );
        let inv2 = inventory_frames(&mut rx2);
        assert_eq!(inv2.len(), 1, "Partei 2 erhält genau einen Stand-Push");
        assert_eq!(inv2[0].seq, 0);
        assert_eq!(inv2[0].data["ok"], true);
        assert_eq!(inv2[0].data["idia"], 60);
        let slots2 = inv2[0].data["slots"].as_array().expect("slots ist Liste");
        assert!(
            slots2
                .iter()
                .any(|s| s["item"]["item_id"] == "hp_potion" && s["item"]["count"] == 3),
            "Partei 2 hält die getauschten Tränke"
        );
    }

    /// Stabile Ablehnungen am Dispatch: unbekannte Aktion, Eigenhandel,
    /// veraltete Version und belegter Partner — je mit `seq`-Echo.
    #[tokio::test]
    async fn dispatch_player_trade_stable_rejects() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let (_rx1, _rx2) = insert_player_trade_world(&ctx).await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let (tx7, mut rx7) = mpsc::unbounded_channel();
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            51,
            serde_json::json!({"action": "feilschen"}),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        assert_eq!(rep[0].seq, 51);
        assert_eq!(rep[0].data["reason"], "unknown_action");
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            52,
            serde_json::json!({"action": "request", "target_id": "1"}),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        assert_eq!(rep[0].seq, 52);
        assert_eq!(rep[0].data["reason"], "self_trade");
        dispatch_player_trade(
            &ctx,
            &mut g1,
            &sec_cfg,
            &tx7,
            7,
            53,
            serde_json::json!({"action": "confirm", "dialog_id": "ptd999", "version": 0}),
        )
        .await;
        let rep = player_trade_frames(&mut rx7);
        assert_eq!(rep[0].seq, 53);
        assert_eq!(rep[0].data["reason"], "no_dialog");
    }

    /// Takeover während des Commit-Awaits: Das Ergebnis erreicht die aktuell
    /// zuständige Verbindung (hier Conn 9) mit dem `seq`-Echo der
    /// ursprünglichen Anfrage; die verdrängte Verbindung erhält nichts, und
    /// es entsteht kein zweiter Commit. Deterministisch ohne Sleep: Das
    /// Charakter-Gate wird gehalten, bis der Takeover vollzogen ist.
    #[tokio::test]
    async fn dispatch_player_trade_takeover_during_commit_reaches_current_conn() {
        use crate::player_trade::{
            accept_dialog, confirm_dialog, request_dialog, set_offer, DialogOffer, OfferedItem,
        };
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let (mut rx1, mut rx2) = insert_player_trade_world(&ctx).await;
        let now = std::time::Instant::now();
        let radius = ctx.cfg.loot.pickup_radius;
        let dialog_id = {
            let mut world = ctx.shared.lock().await;
            let out = request_dialog(&mut world, now, radius, "1", "2").expect("request gelingt");
            let id = out.actor_msg.unwrap()["dialog_id"]
                .as_str()
                .unwrap()
                .to_string();
            accept_dialog(&mut world, now, radius, "2", &id).expect("accept gelingt");
            let offer_a = DialogOffer {
                items: vec![OfferedItem {
                    item_uuid: "pot-1".into(),
                    count: 3,
                }],
                idia: 10,
            };
            let offer_b = DialogOffer {
                items: vec![OfferedItem {
                    item_uuid: "sword-2".into(),
                    count: 1,
                }],
                idia: 0,
            };
            set_offer(&mut world, &ctx.quest, now, radius, "1", &id, &offer_a).expect("angebot 1");
            set_offer(&mut world, &ctx.quest, now, radius, "2", &id, &offer_b).expect("angebot 2");
            confirm_dialog(&mut world, &ctx.quest, now, radius, "1", &id, 2).expect("confirm 1");
            id
        };
        // Commit blockieren: Charakter-Gate halten, finale Bestätigung über
        // den echten Dispatch absetzen (läuft bis zur Gate-Warte).
        let _gate = ctx.persist.player_gate("1").await.lock_owned().await;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let (tx8, mut rx8) = mpsc::unbounded_channel();
        let ctx_task = ctx.clone();
        let dialog_task = dialog_id.clone();
        let join = tokio::spawn(async move {
            let mut guard = crate::security::ConnGuard::default();
            dispatch_player_trade(
                &ctx_task,
                &mut guard,
                &sec_cfg,
                &tx8,
                8,
                16,
                serde_json::json!({"action": "confirm", "dialog_id": dialog_task, "version": 2}),
            )
            .await;
        });
        // Warten, bis die Bestätigung den Dialog auf Committing gesetzt hat
        // (kein Sleep: Fortschritt ist garantiert, Abbruch bei Ausbleiben).
        let mut spins = 0;
        loop {
            {
                let world = ctx.shared.lock().await;
                if world
                    .player_trade_dialogs
                    .get(&dialog_id)
                    .is_some_and(|d| d.state == crate::player_trade::DialogState::Committing)
                {
                    break;
                }
            }
            spins += 1;
            assert!(spins < 100_000, "Confirm erreicht Committing nicht");
            tokio::task::yield_now().await;
        }
        // Takeover von "2" auf Conn 9 während des blockierten Commits.
        // Der beobachtete Kanal gehört in ConnectionFields: `commit_login`
        // übernimmt ihn als Spielerkanal (apply_connection_fields).
        let (ntx9, mut rx9) = mpsc::unbounded_channel();
        {
            let mut world = ctx.shared.lock().await;
            let candidate = pt_player("2", 2.0, 50, mpsc::unbounded_channel().0);
            let outcome = crate::world::commit_login(
                &mut world,
                9,
                candidate,
                crate::world::ConnectionFields {
                    tx: ntx9,
                    session_id: "sess-9".into(),
                    lang: "de".into(),
                },
            )
            .expect("takeover gelingt");
            assert!(matches!(
                outcome,
                crate::world::CommitOutcome::Takeover { old_conn_id: 8 }
            ));
        }
        drop(_gate);
        join.await.expect("Dispatch-Task endet");
        // Aktuelle Verbindung erhält das Ergebnis mit seq-Echo; die
        // verdrängte Verbindung und der alte Spielerkanal bleiben stumm.
        let rep = player_trade_frames(&mut rx9);
        assert_eq!(rep.len(), 1);
        assert_eq!(rep[0].seq, 16);
        assert_eq!(rep[0].data["event"], "committed");
        assert_eq!(rep[0].data["idia"], 60);
        assert!(player_trade_frames(&mut rx8).is_empty());
        assert!(player_trade_frames(&mut rx2).is_empty());
        let push = player_trade_frames(&mut rx1);
        assert_eq!(push.len(), 1);
        assert_eq!(push[0].seq, 0);
        assert_eq!(push[0].data["event"], "committed");
        assert_eq!(push[0].data["idia"], 90);
        // Genau ein Commit: Revisionen +1, genau ein Spool-Batch, keine
        // Wiederholung mit neuer Verbindung.
        {
            let w = ctx.shared.lock().await;
            assert_eq!(w.players["1"].persist_revision, 1);
            assert_eq!(w.players["2"].persist_revision, 1);
            assert_eq!(w.players["1"].inventory.count_of("eisenschwert"), 1);
            assert_eq!(w.players["2"].inventory.count_of("hp_potion"), 3);
        }
        assert_eq!(ctx.persist.spool().count_batches().unwrap(), 1);
    }

    /// Fixture: Players with captured channels for the group-Dispatch-
    /// Nachweis. `conns` maps conn_id -> player index (by_conn). Returns
    /// the (tx, rx) pairs in insertion order (tx = clone of the player's
    /// own channel, usable as the connection-sender for `dispatch`).
    async fn insert_group_players(
        ctx: &Arc<Ctx>,
        spec: Vec<(&str, f64, f64)>,
        conns: Vec<(u64, usize)>,
    ) -> Vec<(mpsc::UnboundedSender<String>, mpsc::UnboundedReceiver<String>)> {
        let mut chans: Vec<(mpsc::UnboundedSender<String>, mpsc::UnboundedReceiver<String>)> = Vec::new();
        {
            let mut w = ctx.shared.lock().await;
            for (id, x, y) in &spec {
                let (ptx, rx) = mpsc::unbounded_channel();
                let mut p = crate::world::Player {
                    id: id.to_string(),
                    name: id.to_string(),
                    x: *x,
                    y: *y,
                    face: 0.0,
                    ping_ms: 0,
                    zone_id: 0,
                    hp: 100,
                    max_hp: 100,
                    lang: "de".into(),
                    account_id: 1,
                    session_id: String::new(),
                    entities: Default::default(),
                    last_activity: std::time::Instant::now(),
                    tx: ptx.clone(),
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
                    effects: Default::default(),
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
                w.players.insert(id.to_string(), p);
                chans.push((ptx.clone(), rx));
            }
            for (conn, idx) in conns {
                w.by_conn.insert(conn, spec[idx].0.to_string());
            }
        }
        chans
    }

    async fn group_c2s(
        ctx: &Arc<Ctx>,
        guard: &mut crate::security::ConnGuard,
        sec_cfg: &crate::security::SecurityCfg,
        tx: &mpsc::UnboundedSender<String>,
        conn: u64,
        seq: i64,
        msg_type: i64,
        data: serde_json::Value,
    ) {
        let frame = crate::protocol::Frame::new(seq, msg_type, data);
        assert!(
            !dispatch(ctx, tx, conn, guard, sec_cfg, frame, &Instant::now).await,
            "Group-Frame {msg_type} darf in diesem Nachweis keine Verbindung trennen"
        );
    }

    fn drain_all(rx: &mut mpsc::UnboundedReceiver<String>) -> usize {
        let mut n = 0;
        while let Ok(s) = rx.try_recv() {
            n += 1;
        }
        n
    }

    fn frames_of_type(rx: &mut mpsc::UnboundedReceiver<String>, t: i64) -> Vec<serde_json::Value> {
        let mut out: Vec<serde_json::Value> = Vec::new();
        while let Ok(s) = rx.try_recv() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                if v.get("type") == Some(&serde_json::json!(t)) {
                    out.push(v);
                }
            }
        }
        out
    }

    /// Group V1 via the REAL dispatch path: SUGGEST (leaderless player
    /// founds group) -> DECIDE accept (invitation sent) -> REACT accept
    /// (member joins). Both members get GROUP_INFO (documented payload
    /// with max_hp/max_mp); the invitee gets GROUP_INVITE_S2C exactly
    /// once. A repeated or invalid REACT changes nothing.
    #[tokio::test]
    async fn dispatch_group_suggest_decide_accept_broadcasts_group_info() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let chans = insert_group_players(
            &ctx,
            vec![("a", 0.0, 0.0), ("b", 500.0, 0.0)],
            vec![(7, 0), (8, 1)],
        ).await;
        let mut chans = chans;
        let (tx_a, rx_a) = chans.remove(0);
        let (tx_b, rx_b) = chans.remove(0);
        let mut rx_a = rx_a;
        let mut rx_b = rx_b;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let mut g2 = crate::security::ConnGuard::default();
        // 1) SUGGEST from leaderless a: group founded (a = leader).
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 1,
            crate::protocol::c2s::GROUP_SUGGEST,
            serde_json::json!({"target_id": "b"})).await;
        // 2) DECIDE accept from leader a: real invitation to b.
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 2,
            crate::protocol::c2s::GROUP_SUGGEST_DECIDE,
            serde_json::json!({"target_id": "b", "accept": true})).await;
        let inv_b = frames_of_type(&mut rx_b, crate::protocol::s2c::GROUP_INVITE_S2C);
        assert_eq!(inv_b.len(), 1, "b gets the invitation exactly once");
        // 3) REACT accept from b (conn 8): b joins, GROUP_INFO to both.
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 3,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        let gi_a = frames_of_type(&mut rx_a, crate::protocol::s2c::GROUP_INFO);
        let gi_b = frames_of_type(&mut rx_b, crate::protocol::s2c::GROUP_INFO);
        assert_eq!(gi_a.len(), 1, "a: one GROUP_INFO");
        assert_eq!(gi_b.len(), 1, "b: one GROUP_INFO");
        let members = gi_b[0]["data"]["members"].as_array().unwrap();
        assert_eq!(members.len(), 2, "two members");
        assert!(members.iter().all(|m| m.get("max_hp").is_some() && m.get("max_mp").is_some()),
            "documented payload carries max values");
        // 4) Repeated accept from b: already member -> nothing again.
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 4,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        assert!(frames_of_type(&mut rx_a, crate::protocol::s2c::GROUP_INFO).is_empty(),
            "no second join broadcast");
        // 5) Invalid group_id: nothing happens.
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 5,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 999, "accept": true})).await;
        assert!(frames_of_type(&mut rx_a, crate::protocol::s2c::GROUP_INFO).is_empty());
    }

    /// Leader rights via dispatch: a non-leader member may NOT kick or
    /// transfer; membership and leader stay untouched, no frames to the
    /// non-leader.
    #[tokio::test]
    async fn dispatch_group_nonleader_cannot_kick_or_transfer() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let chans = insert_group_players(
            &ctx,
            vec![("a", 0.0, 0.0), ("b", 1.0, 0.0)],
            vec![(7, 0), (8, 1)],
        ).await;
        let mut chans = chans;
        let (tx_a, rx_a) = chans.remove(0);
        let (tx_b, rx_b) = chans.remove(0);
        let mut rx_a = rx_a;
        let mut rx_b = rx_b;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let mut g2 = crate::security::ConnGuard::default();
        // Found the group (a leader, b member) via the documented flow.
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 1,
            crate::protocol::c2s::GROUP_SUGGEST,
            serde_json::json!({"target_id": "b"})).await;
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 2,
            crate::protocol::c2s::GROUP_SUGGEST_DECIDE,
            serde_json::json!({"target_id": "b", "accept": true})).await;
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 3,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        drain_all(&mut rx_a);
        drain_all(&mut rx_b);
        // b (non-leader) tries kick and transfer: silent rejection.
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 4,
            crate::protocol::c2s::GROUP_KICK,
            serde_json::json!({"target_id": "a"})).await;
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 5,
            crate::protocol::c2s::GROUP_TRANSFER,
            serde_json::json!({"target_id": "a"})).await;
        assert_eq!(drain_all(&mut rx_b), 0, "non-leader: no frames");
        {
            let groups = ctx.groups.lock().await;
            assert_eq!(groups.member_ids(1).len(), 2, "membership unchanged");
            assert!(groups.is_leader("a"), "leader unchanged");
        }
    }

    /// Size cap (binding decision: max. 4 including the leader): the
    /// invite of a fifth target is rejected serverseitig; the target
    /// receives no GROUP_INVITE_S2C.
    #[tokio::test]
    async fn dispatch_group_invite_caps_at_four_members() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let mut chans = insert_group_players(
            &ctx,
            vec![("a", 0.0, 0.0), ("b", 1.0, 0.0), ("c", 2.0, 0.0), ("d", 3.0, 0.0), ("e", 4.0, 0.0)],
            vec![(7, 0), (8, 1), (9, 2), (10, 3)],
        ).await;
        let mut chans = chans;
        let (tx_a, rx_a) = chans.remove(0);
        let (tx_b, rxb) = chans.remove(0);
        let (tx_c, rxc) = chans.remove(0);
        let (tx_d, rxd) = chans.remove(0);
        let (txe, rxe) = chans.remove(0);
        let mut rx_a = rx_a;
        let mut rx_b = rxb;
        let mut rx_c = rxc;
        let mut rx_d = rxd;
        let mut rx_e = rxe;
        let _ = txe;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let mut g2 = crate::security::ConnGuard::default();
        let mut g3 = crate::security::ConnGuard::default();
        let mut g4 = crate::security::ConnGuard::default();
        // a founds group with b (documented flow).
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 1,
            crate::protocol::c2s::GROUP_SUGGEST,
            serde_json::json!({"target_id": "b"})).await;
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 2,
            crate::protocol::c2s::GROUP_SUGGEST_DECIDE,
            serde_json::json!({"target_id": "b", "accept": true})).await;
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 3,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        drain_all(&mut rx_a);
        drain_all(&mut rx_b);
        // Invite c and d, both accept -> group reaches exactly 4.
        for (seq, tid) in [(10i64, "c"), (11i64, "d")] {
            group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, seq,
                crate::protocol::c2s::GROUP_INVITE,
                serde_json::json!({"target_id": tid})).await;
        }
        group_c2s(&ctx, &mut g3, &sec_cfg, &tx_c, 9, 12,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        group_c2s(&ctx, &mut g4, &sec_cfg, &tx_d, 10, 13,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        {
            let groups = ctx.groups.lock().await;
            assert_eq!(groups.member_ids(1).len(), 4, "cap: exactly 4 members");
        }
        // Fifth invite (e): rejected by the cap -> no invitation frame.
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 14,
            crate::protocol::c2s::GROUP_INVITE,
            serde_json::json!({"target_id": "e"})).await;
        assert!(frames_of_type(&mut rx_e, crate::protocol::s2c::GROUP_INVITE_S2C).is_empty(),
            "no invitation beyond the cap");
    }

    /// Group chat (Phase E): channel "group" reaches the group member
    /// DISTANCE-INDEPENDENTLY (b at 500 m), the sender exactly once, and
    /// a non-group player within range receives nothing on this channel.
    #[tokio::test]
    async fn dispatch_group_chat_far_member_yes_outsider_no() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let chans = insert_group_players(
            &ctx,
            vec![("a", 0.0, 0.0), ("b", 500.0, 0.0), ("c", 1.0, 0.0)],
            vec![(7, 0), (8, 1), (9, 2)],
        ).await;
        let mut chans = chans;
        let (tx_a, rx_a) = chans.remove(0);
        let (tx_b, rx_b) = chans.remove(0);
        let (tx_c, rx_c) = chans.remove(0);
        let mut rx_a = rx_a;
        let mut rx_b = rx_b;
        let mut rx_c = rx_c;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut g1 = crate::security::ConnGuard::default();
        let mut g2 = crate::security::ConnGuard::default();
        let mut g3 = crate::security::ConnGuard::default();
        // a and b form a group (documented flow).
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 1,
            crate::protocol::c2s::GROUP_SUGGEST,
            serde_json::json!({"target_id": "b"})).await;
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 2,
            crate::protocol::c2s::GROUP_SUGGEST_DECIDE,
            serde_json::json!({"target_id": "b", "accept": true})).await;
        group_c2s(&ctx, &mut g2, &sec_cfg, &tx_b, 8, 3,
            crate::protocol::c2s::GROUP_INVITE_REACT,
            serde_json::json!({"group_id": 1, "accept": true})).await;
        drain_all(&mut rx_a);
        drain_all(&mut rx_b);
        // a sends on the group channel: b (500 m) gets it, c (1 m, no
        // group) gets nothing; a gets own echo exactly once.
        group_c2s(&ctx, &mut g1, &sec_cfg, &tx_a, 7, 4,
            crate::protocol::c2s::CHAT,
            serde_json::json!({"channel": "group", "text": "hello group"})).await;
        let to_b = frames_of_type(&mut rx_b, crate::protocol::s2c::CHAT);
        let to_c = frames_of_type(&mut rx_c, crate::protocol::s2c::CHAT);
        let to_a = frames_of_type(&mut rx_a, crate::protocol::s2c::CHAT);
        assert_eq!(to_b.len(), 1, "far member receives (distance-independent)");
        assert_eq!(to_a.len(), 1, "sender echo exactly once");
        assert_eq!(to_c.len(), 0, "outsider receives nothing on group channel");
        // Outsider c tries the group channel: no group -> nothing sent.
        group_c2s(&ctx, &mut g3, &sec_cfg, &tx_c, 9, 5,
            crate::protocol::c2s::CHAT,
            serde_json::json!({"channel": "group", "text": "intruder"})).await;
        assert!(frames_of_type(&mut rx_a, crate::protocol::s2c::CHAT).is_empty());
        assert!(frames_of_type(&mut rx_b, crate::protocol::s2c::CHAT).is_empty());
        assert!(frames_of_type(&mut rx_c, crate::protocol::s2c::CHAT).is_empty(),
            "non-member cannot use the group channel");
    }

    /// Unauthenticated group action (no by_conn for the conn_id): the
    /// handler resolves no owner -> no state change, no frames.
    #[tokio::test]
    async fn dispatch_group_action_unauthenticated_no_effect() {
        let fixture = test_ctx().await;
        let ctx = fixture.ctx.clone();
        let chans = insert_group_players(
            &ctx,
            vec![("a", 0.0, 0.0)],
            vec![(7, 0)],
        ).await;
        let mut chans = chans;
        let (tx_a, rxa) = chans.remove(0);
        let mut rx_a = rxa;
        let sec_cfg = crate::security::SecurityCfg::from(&ctx.cfg.security);
        let mut guard = crate::security::ConnGuard::default();
        {
            let mut groups = ctx.groups.lock().await;
            groups.create_group("a", Instant::now()).ok();
        }
        // conn 42 has NO by_conn entry: the action must not touch a.
        group_c2s(&ctx, &mut guard, &sec_cfg, &tx_a, 42, 1,
            crate::protocol::c2s::GROUP_LEAVE,
            serde_json::json!({})).await;
        assert_eq!(drain_all(&mut rx_a), 0, "no frames to a");
        {
            let groups = ctx.groups.lock().await;
            assert_eq!(groups.member_ids(1).len(), 1, "group untouched");
        }
    }

}
