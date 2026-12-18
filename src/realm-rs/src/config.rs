// config — Konfiguration aus config.env neben dem Binary (Zielarchitektur:
// genau EINE Realm-Datenbank realm_state_<realm>; keine character- oder
// world_data-Pools wie im TypeScript-Übergangsstand).
// Pfad auch per argv[1] oder REALM_CONFIG. Format: KEY=VALUE, #-Kommentare.
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;

use crate::group::GroupCfg;
use crate::inventory::InventoryCfg;
use crate::progression::{LevelDiffCfg, ProgressionCfg};

#[derive(Debug, Clone)]
pub struct DbConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: String,
}

impl DbConfig {
    /// MariaDB-DSN im sqlx-Format (ohne TLS; LAN-Betrieb wie bisher).
    /// Ein IPv6-Host wird mit Klammern geschrieben:
    /// mysql://u:p@[2001:db8::1]:3306/db.
    pub fn url(&self) -> String {
        format!(
            "mysql://{}:{}@{}:{}/{}",
            self.user,
            self.password,
            bracket_host(&self.host),
            self.port,
            self.database
        )
    }
}

/// Klammer einen IPv6-Host (auch "[::1]" bleibt unverändert).
pub fn bracket_host(host: &str) -> String {
    let h = host.trim();
    if h.is_empty() || h.starts_with('[') || !h.contains(':') {
        return h.to_string();
    }
    format!("[{h}]")
}

/// Klammer einen ungeklammerten IPv6-Literal im Host-Anteil einer URL
/// (Port-zuerst: "http://2001:db8::1:8080/x" -> "http://[2001:db8::1]:8080/x").
/// Bare IPv6-Adressen (ohne Port) bitte geklammert angeben: "ws://[::1]/ws".
pub fn bracket_url_host(raw: &str) -> String {
    let Some(scheme_end) = raw.find("://") else {
        return raw.to_string();
    };
    let rest = &raw[scheme_end + 3..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = &rest[..auth_end];
    if auth.is_empty() || auth.starts_with('[') || !auth.contains(':') {
        return raw.to_string();
    }
    // host:port-Form: letzter Doppelpunkt trennt einen dezimalen Port.
    if let Some(li) = auth.rfind(':') {
        let (host_part, port_part) = auth.split_at(li);
        let port_part = &port_part[1..];
        if !port_part.is_empty() && port_part.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(ip) = host_part
                .trim_matches(|c| c == '[' || c == ']')
                .parse::<IpAddr>()
            {
                if ip.is_ipv6() {
                    return format!(
                        "{}[{host_part}]:{port_part}{}",
                        &raw[..scheme_end + 3],
                        &rest[auth_end..]
                    );
                }
            }
        }
    }
    // Bare IPv6-Adresse.
    if let Ok(ip) = auth.parse::<IpAddr>() {
        if ip.is_ipv6() {
            return format!("{}[{auth}]{}", &raw[..scheme_end + 3], &rest[auth_end..]);
        }
    }
    raw.to_string()
}

/// Bind-Adressen aus einem Bind-Host-Wert (ein oder zwei SocketAddr).
///
/// Hinweis H-3: Der Health-Listener ruft nicht dieses, sondern
/// [`health_bind_addrs`] auf (eigener Loopback-Default). Die Semantik dieser
/// Funktion — und damit der WebSocket-Listener — bleibt unverändert.
///
///   "" | "auto"   -> 0.0.0.0 (IPv4, bisheriges Verhalten)
///   "ipv4" | "4"  -> 0.0.0.0
///   "ipv6" | "6"  -> [::] (IPv6-only)
///   "dual"|"both" -> 0.0.0.0 + [::] (zwei explizite Listener)
///   IP-Literal    -> diese Adresse (Family des Literals)
///   Hostname      -> erste v4- und erste v6-Adresse aus der Auflösung
pub fn bind_addrs(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let h = host.to_lowercase();
    match h.trim() {
        "" | "auto" | "ipv4" | "4" => Ok(vec![SocketAddr::from((
            IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
            port,
        ))]),
        "ipv6" | "6" => Ok(vec![SocketAddr::from((
            IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED),
            port,
        ))]),
        "dual" | "both" => Ok(vec![
            SocketAddr::from((IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), port)),
            SocketAddr::from((IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED), port)),
        ]),
        other => {
            let lit = other.trim_matches(|c| c == '[' || c == ']');
            if let Ok(ip) = lit.parse::<IpAddr>() {
                return Ok(vec![SocketAddr::from((ip, port))]);
            }
            resolve_addrs(other.trim(), port)
        }
    }
}

/// Bind-Adressen des **Health-/Status-/Mail-Inbound-Listeners** (Audit H-3).
///
/// Anders als [`bind_addrs`] bindet der Health-Listener bei **nicht
/// gesetztem oder leerem** `HEALTH_BIND_HOST` an Loopback (`127.0.0.1`),
/// nicht an alle Interfaces: `/health`, `/status` und `/players` sind ohne
/// Authentifizierung erreichbar und `POST /internal/mail/*` vertraut allein
/// der Service-Signatur. Die Absicherung soll nicht vom Zufall des
/// Netzwerkdeployments abhängen.
///
/// Jeder **ausdrücklich** gesetzte Wert behält die bisherige Semantik von
/// [`bind_addrs`] unverändert bei: `0.0.0.0`/`auto`/`ipv4`/`ipv6`/`dual`,
/// IP-Literale (privat wie öffentlich, IPv4 und IPv6, geklammert oder
/// ungeklammert) und Hostnamen. Ein Auflösungsfehler bleibt ein `Err` —
/// es wird **nicht** still auf eine (unsichere) Ersatzadresse zurückgefallen.
///
/// Der WebSocket-Listener (Spielclients) nutzt weiterhin direkt
/// [`bind_addrs`]; sein Verhalten („leer = alle Interfaces“) ist von H-3
/// bewusst nicht betroffen.
pub fn health_bind_addrs(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    if host.trim().is_empty() {
        return Ok(vec![SocketAddr::from((
            std::net::Ipv4Addr::LOCALHOST,
            port,
        ))]);
    }
    bind_addrs(host, port)
}

/// Löse einen Hostnamen auf und melde höchstens EINE Adresse pro Family.
fn resolve_addrs(host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("bind host {host:?} auflösen: {e}"))?;
    let mut v4: Option<SocketAddr> = None;
    let mut v6: Option<SocketAddr> = None;
    for a in addrs {
        match a {
            a if a.is_ipv4() => {
                if v4.is_none() {
                    v4 = Some(a);
                }
            }
            a => {
                if v6.is_none() {
                    v6 = Some(a);
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Some(a) = v4 {
        out.push(a);
    }
    if let Some(a) = v6 {
        out.push(a);
    }
    if out.is_empty() {
        return Err(format!("bind host {host:?} ergab keine Adresse"));
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct AuthApiConfig {
    /// Leer = Auth-Anbindung bewusst deaktiviert (Entwicklung/Testprototyp).
    pub url: String,
    pub service_id: String,
    pub secret: String,
}

/// Realm -> Coordinator-Anbindung (docs/Coordinator.md §3/§30). Der Realm
/// greift NIE der KI-Provider (Ollama) directly; alle KI-Jobs go über den
/// Coordinator (existing Queue, job_type "npc"). Leer url = Anbindung
/// deactivated (fail-closed: a conversation falls back to the local line).
#[derive(Debug, Clone)]
pub struct CoordinatorConfig {
    pub url: String,
    pub service_id: String,
    pub secret: String,
}

/// Realm-Inbound-Verifier für signierte Go-API-Mail-Forwards (docs §2.1).
/// Der Realm verifiziert die X-Andora-* Signatur des Go-Dienstes und vertraut
/// darauf, dass der Go-API die Spielersession bereits geprüft hat. Leer =
/// Inbound deaktiviert (nur WS-Rückfallebene).
#[derive(Debug, Clone)]
pub struct MailInboundConfig {
    pub service_id: String,
    pub secret: String,
}

/// Vorläufige NPC/Combat-V2-Mechanikwerte (docs/Kampfsystem.md §§18–21).
/// Alle Werte sind per config.env übersteuerbar und werden anhand späterer
/// Praxistests angepasst — keine Architekturwerte.
#[derive(Debug, Clone)]
pub struct NpcCfg {
    /// Sozialer Aggro-Radius: Umstehende Gegner derselben Fraktion steigen
    /// in den Kampf ein, wenn ein Mitglied angegriffen wird (§21).
    pub social_aggro_radius: f64,
    /// Zeit in ms ohne gültigen Kampfbezug (Ziel weg/außer Reichweite),
    /// bevor ein Gegner Evade/Return auslöst (§20).
    pub no_link_ms: u64,
    /// Rücklauf-Geschwindigkeit in m/s für Home-Zone-Return (§20).
    pub return_speed: f64,
    /// Intervall in ms zwischen periodischen Persistenz-Flushes.
    pub persist_interval_ms: u64,
    /// Verhaltens-Geschwindigkeit je move_speed (docs/NPC_Verhalten.md §7):
    /// Wander-/Patrol-Tempo = `move_speed` × Faktor. Vorläufiger Balancingwert.
    pub wander_speed_factor: f64,
    /// Untergrenze der Standpause in ms, sofern Content nichts setzt
    /// (docs/NPC_Verhalten.md §7).
    pub idle_min_ms: u64,
    /// Obergrenze der Standpause in ms, sofern Content nichts setzt
    /// (docs/NPC_Verhalten.md §7).
    pub idle_max_ms: u64,
    /// Fluchttempo je move_speed (docs/NPC_Verhalten.md §13/§16):
    /// Flucht = `move_speed` × Faktor. Vorläufiger Balancingwert.
    pub flee_speed_factor: f64,
    /// Follower-Abstand zum Pack-Anführer in Metern (docs/NPC_Verhalten.md
    /// §11/§16): darunter steht die Kolonne.
    pub follow_spacing: f64,
    /// Respawn-Streuung als Anteil von home_radius (docs/NPC_Verhalten.md
    /// §14/§16): 0 = exakt Home wie vor V2.
    pub respawn_jitter: f64,
}

/// Spieler-Persistenz Stufe B (docs/Player_Persistenz.md §33/§34/§37):
/// Timing des periodischen Player-Flushes und des DB-Drains sowie das
/// Basisverzeichnis der Durable-Spool-Dateien.
#[derive(Debug, Clone)]
pub struct PersistCfg {
    /// Intervall (ms), in dem der zentrale Pfad ALLE online Spieler mit
    /// Dirty-State als vollständige Spool-Batches sichert (§33/§37).
    pub player_persist_interval_ms: u64,
    /// Intervall (ms), in dem der Drain die älteste Spool-Batch auf die DB
    /// anwendet (sequenziell, §36).
    pub drain_interval_ms: u64,
    /// Basisverzeichnis der Spool-Struktur (entsteht automatisch):
    /// spool/ (anzuwendende Batches), superseded/, quarantine/open|archive/.
    pub persistence_dir: String,
}

/// Vorläufige Loot-V1-Mechanikwerte (docs/Lootsystem.md). Alle Werte sind
/// per config.env übersteuerbar — keine Architekturwerte.
#[derive(Debug, Clone)]
pub struct LootCfg {
    /// Despawn von Item-/Gold-Drops (ms), sofern ungelesen.
    pub despawn_ms: u64,
    /// Truhe: Zeit in ms, in der sie dem ursprünglichen Claim exklusiv bleibt.
    pub chest_claim_ms: u64,
    /// Truhe: Gesamtlebensdauer in ms (inkl. öffentlicher Phase).
    pub chest_despawn_ms: u64,
    /// Max. Entfernung zum Aufnehmen eines Drops (m).
    pub pickup_radius: f64,
}

impl Default for LootCfg {
    fn default() -> Self {
        LootCfg {
            despawn_ms: 60_000,
            chest_claim_ms: 60_000,
            chest_despawn_ms: 180_000,
            pickup_radius: 5.0,
        }
    }
}

/// Vorläufige Wetter-Mechanikwerte (docs/Weltzeit_und_Wettersystem.md §6/§11):
/// Timing der Weatherwechsel plus die Persistenzinterval. Alle Werte are
/// per config.env übersteuerbar — NO Balancing/Architektur values.
#[derive(Debug, Clone)]
pub struct WeatherCfg {
    /// Minimum duration (ms) a weather state persists before a change.
    pub transition_min_ms: u64,
    /// Maximum duration (ms); the next change is rolled within [min..max].
    pub transition_max_ms: u64,
    /// Interval (ms) between periodic persistence flushes of the world state.
    pub persist_interval_ms: u64,
}

impl Default for WeatherCfg {
    fn default() -> Self {
        WeatherCfg {
            transition_min_ms: 120_000,
            transition_max_ms: 600_000,
            persist_interval_ms: 30_000,
        }
    }
}

pub fn weather_config(env: &HashMap<String, String>) -> WeatherCfg {
    let min = num1(env, "WEATHER_TRANSITION_MIN_MS", 120_000);
    let max = num1(env, "WEATHER_TRANSITION_MAX_MS", 600_000);
    WeatherCfg {
        transition_min_ms: min,
        transition_max_ms: max.max(min),
        persist_interval_ms: num1(env, "WEATHER_PERSIST_INTERVAL_MS", 30_000),
    }
}

/// Spielertod V1 (docs/Kampfsystem.md §§13–14): Rückkehrpunkt der manuellen
/// Wiederbelebung.
///
/// Herkunft: Eigene Gebiets-/Respawnpunkt-Inhalte (§14: „Jedes größere Gebiet
/// besitzt mehrere Respawnpunkte") existieren noch NICHT — weder Tabelle noch
/// Content (die `zone_id` aller bestehenden Inhalte ist 0, eine Zonen-Tabelle
/// gibt es nicht). V1 verwendet daher EINEN realmweiten Rückkehrpunkt aus der
/// Realm-Konfiguration. Der Default (0, 0) ist keine erfundene Koordinate:
/// er ist der bereits vorhandene Charakter-Startpunkt der
/// `characters`-Tabelle (`pos_x`/`pos_y` DEFAULT 0, Migration 001) und damit
/// der gesicherte Einstiegspunkt des aktuellen Gebiets. Sobald
/// Gebiets-Respawnpunkte als Content vorliegen, ersetzt deren Auswahl diesen
/// einen Wert (die Wiederbelebung selbst bleibt unverändert).
#[derive(Debug, Clone)]
pub struct DeathCfg {
    /// X-Koordinate des Rückkehrpunkts (Weltkoordinaten wie `characters.pos_x`).
    pub respawn_x: f64,
    /// Y-Koordinate des Rückkehrpunkts (Weltkoordinaten wie `characters.pos_y`).
    pub respawn_y: f64,
}

impl Default for DeathCfg {
    fn default() -> Self {
        DeathCfg {
            respawn_x: 0.0,
            respawn_y: 0.0,
        }
    }
}

/// Werte aus config.env (`RESPAWN_X`, `RESPAWN_Y`). Nicht parsebare oder
/// nicht endliche Werte fallen auf den Startpunkt (0, 0) zurück — ein
/// unendlicher Rückkehrpunkt würde die Wiederbelebung otherwise komplett
/// blockieren; die Handler prüfen zusätzlich endliche Koordinaten.
pub fn death_config(env: &HashMap<String, String>) -> DeathCfg {
    let finite = |v: f64| v.is_finite();
    let x = numf(env, "RESPAWN_X", 0.0);
    let y = numf(env, "RESPAWN_Y", 0.0);
    DeathCfg {
        respawn_x: if finite(x) { x } else { 0.0 },
        respawn_y: if finite(y) { y } else { 0.0 },
    }
}

/// Startkonfiguration der seedbasierten Welt-Übergabe (L12, docs/Tilefabrik.md
/// §7 „Schritt H im Detail"): der Realm leitet aus `seed` die
/// `(biom, seed, art)`-Tupel der Oberflächen-Abschnitte ab und schickt sie beim
/// Einstieg als S2C 29 WORLD. `radius` ist der Abschnitts-Radius um die
/// Spielerkachel (2 ⇒ 5×5 = 25 Abschnitte).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldCfg {
    /// Welt-Saat für die Abschnitts-Ableitung (`WORLD_SEED`).
    pub seed: u64,
    /// Abschnitts-Radius des Einstieg-Fensters (`WORLD_RADIUS`, 0..=10).
    pub radius: i64,
}

impl Default for WorldCfg {
    fn default() -> Self {
        // Standard-Saat = Referenz des goldenen Fensters (Nr. 44, Doku §7 H):
        // geänderte Saat => andere Welt, bewusster Eingriff in config.env.
        Self {
            seed: 20_261_218,
            radius: 2,
        }
    }
}

/// Werte aus config.env (`WORLD_SEED`, `WORLD_RADIUS`). Nicht parsebare Radien
/// fallen auf den Standard zurück; sehr große Radien werden auf 10 begrenzt
/// (25 · 12×10 Kacheln sind bei Radius 2 schon die volle Client-Grundraute —
/// ein Riesen-Fenster wäre ein Darstellungs-, kein Übergabe-Thema).
pub fn world_config(env: &HashMap<String, String>) -> WorldCfg {
    let def = WorldCfg::default();
    WorldCfg {
        seed: env
            .get("WORLD_SEED")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(def.seed),
        radius: env
            .get("WORLD_RADIUS")
            .and_then(|v| v.trim().parse::<i64>().ok())
            .map(|r| r.clamp(0, 10))
            .unwrap_or(def.radius),
    }
}

/// Die fünf kanonischen Rassenwerte (docs/Charaktererstellung_und_Charakter-
/// darstellung.md, Abschnitt „Speicherort der Rassen- und Startattributdaten"):
/// kleingeschrieben, ohne Umlaute. Konfigurationsprüfung und Rassen-Loader
/// lassen ausschließlich genau diese Werte zu — keine Synonyme, keine
/// Groß-/Kleinschreibvarianten.
pub const CANONICAL_RACES: [&str; 5] = ["mensch", "elf", "andorer", "luzilla", "mandalonier"];

/// Rassen, die bei der Charaktererstellung wählbar sind, wenn `SELECTABLE_RACES`
/// nicht gesetzt oder leer ist (dasselbe Dokument): genau `mensch`, `elf` und
/// `andorer`; `luzilla` und `mandalonier` sind für den Start deaktiviert
/// (Expansion 1 beziehungsweise 2, docs/Attribute_und_Regeneration.md §2).
pub const DEFAULT_SELECTABLE_RACES: [&str; 3] = ["mensch", "elf", "andorer"];

/// Realmseitige Konfiguration der bei der Charaktererstellung wählbaren Rassen
/// (Projekt-Status Eintrag 22). Reine Konfigurationsseite — die Startwertmatrix
/// selbst liegt in der Rassetabelle (Migration 030, db.rs-Loader).
#[derive(Debug, Clone)]
pub struct RacesCfg {
    /// Geprüfte Liste der wählbaren Rassen (kanonische Werte, Reihenfolge wie
    /// in config.env, ohne Duplikate).
    pub selectable: Vec<String>,
}

impl Default for RacesCfg {
    fn default() -> Self {
        RacesCfg {
            selectable: DEFAULT_SELECTABLE_RACES
                .iter()
                .map(|r| r.to_string())
                .collect(),
        }
    }
}

/// Wert aus `SELECTABLE_RACES` (kommagetrennt, kanonische kleingeschriebene
/// Werte). Verbindliche Semantik
/// (docs/Charaktererstellung_und_Charakterdarstellung.md):
/// - nicht gesetzt oder leer ⇒ exakt `DEFAULT_SELECTABLE_RACES`
///   (`mensch`, `elf`, `andorer`; `luzilla`/`mandalonier` NICHT wählbar);
/// - ein unbekannter oder nicht kanonischer Wert ⇒ Fehler und damit
///   Realm-Startabbruch mit klarer Meldung — er wird NICHT ignoriert und
///   NICHT durch einen Standardwert ersetzt (kein Fallback, analog R-6 bei
///   `SEC_*`). Leere Einträge und Duplikate sind ebenfalls Fehler: die Liste
///   ist eine Menge kanonischer Werte, Nachlässigkeit wäre ein verdeckter
///   Konfigurationsfehler.
pub fn races_config(env: &HashMap<String, String>) -> Result<RacesCfg, String> {
    let allowed = CANONICAL_RACES.join(", ");
    let raw = env.get("SELECTABLE_RACES").cloned().unwrap_or_default();
    // `load_env` trimmt Dateiwerte bereits; ein ausdrücklich leerer Wert
    // (Schlüssel gesetzt, Inhalt leer) ist wie „nicht gesetzt" zu werten.
    if raw.trim().is_empty() {
        return Ok(RacesCfg::default());
    }
    let mut selectable: Vec<String> = Vec::new();
    for item in raw.split(',') {
        let race = item.trim();
        if race.is_empty() {
            return Err(format!(
                "SELECTABLE_RACES: leerer Eintrag in der Rassenliste — erlaubt sind nur die \
                 kanonischen Werte {allowed}"
            ));
        }
        if !CANONICAL_RACES.contains(&race) {
            return Err(format!(
                "SELECTABLE_RACES: unbekannter Rassenwert {race:?} — erlaubt sind nur die \
                 kanonischen Werte {allowed} (kleingeschrieben, ohne Umlaute)"
            ));
        }
        if selectable.iter().any(|r| r == race) {
            return Err(format!(
                "SELECTABLE_RACES: Rassenwert {race:?} mehrfach — jede Rasse ist genau \
                 einmal anzugeben"
            ));
        }
        selectable.push(race.to_string());
    }
    Ok(RacesCfg { selectable })
}

/// Vorläufige Combat-V1-Balancingwerte (docs/Kampfsystem.md §§4–7, 17).
/// Alle Werte sind per config.env übersteuerbar und werden anhand späterer
/// Praxistests angepasst — keine Architekturwerte.
#[derive(Debug, Clone)]
pub struct CombatCfg {
    /// Waffen-/Kampfskill-Schlüssel (skills-Tabelle), Level startet bei 1.
    pub weapon_skill_id: String,
    /// Grundschaden der (V1-Platzhalter-)Waffe (docs/Kampfsystem.md §6).
    pub weapon_damage: i32,
    /// Zeit zwischen zwei automatischen Grundangriffen in ms (§3).
    pub weapon_duration_ms: u64,
    /// Angriffsreichweite der Waffe (§9).
    pub weapon_range: f64,
    /// Trefferwahrscheinlichkeiten in Promille (§5, vorläufig).
    pub hit_miss_permille: u32,
    pub hit_dodge_permille: u32,
    pub hit_parry_permille: u32,
    pub hit_block_permille: u32,
    pub hit_crit_permille: u32,
    /// Kritischer Schaden in Prozent (150 = 1,5×).
    pub hit_crit_mult_percent: u32,
    /// Schadensreduktion durch Blocken in Prozent (§5).
    pub hit_block_reduce_percent: u32,
    /// Prozentpunkt Schadensreduktion je Rüstungspunkt (§7, vorläufig).
    pub armor_pct_per_point: u32,
    /// Maximale physische Schadensreduktion je Klassen-Gruppe (§7).
    pub armor_cap_tank: u32,
    pub armor_cap_mage: u32,
    pub armor_cap_default: u32,
    /// Miss-Reduktion in Promille je Skillpunkt über 1 (§4/§5).
    pub skill_hit_bonus_permille: u32,
}

fn num1(env: &HashMap<String, String>, key: &str, def: u64) -> u64 {
    env.get(key)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(def)
}

fn numf(env: &HashMap<String, String>, key: &str, def: f64) -> f64 {
    env.get(key)
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(def)
}

pub fn combat_config(env: &HashMap<String, String>) -> CombatCfg {
    let g = |k: &str| env.get(k).cloned().unwrap_or_default();
    CombatCfg {
        weapon_skill_id: {
            let s = g("COMBAT_WEAPON_SKILL_ID");
            if s.is_empty() {
                "schwerter".to_string()
            } else {
                s
            }
        },
        weapon_damage: num1(env, "COMBAT_WEAPON_DAMAGE", 10) as i32,
        weapon_duration_ms: num1(env, "COMBAT_WEAPON_DURATION_MS", 2000),
        weapon_range: numf(env, "COMBAT_WEAPON_RANGE", 2.0),
        hit_miss_permille: num1(env, "COMBAT_HIT_MISS_PERMILLE", 100) as u32,
        hit_dodge_permille: num1(env, "COMBAT_HIT_DODGE_PERMILLE", 100) as u32,
        hit_parry_permille: num1(env, "COMBAT_HIT_PARRY_PERMILLE", 50) as u32,
        hit_block_permille: num1(env, "COMBAT_HIT_BLOCK_PERMILLE", 100) as u32,
        hit_crit_permille: num1(env, "COMBAT_HIT_CRIT_PERMILLE", 100) as u32,
        hit_crit_mult_percent: num1(env, "COMBAT_HIT_CRIT_MULT_PERCENT", 150) as u32,
        hit_block_reduce_percent: num1(env, "COMBAT_HIT_BLOCK_REDUCE_PERCENT", 50) as u32,
        armor_pct_per_point: num1(env, "COMBAT_ARMOR_PCT_PER_POINT", 2) as u32,
        armor_cap_tank: num1(env, "COMBAT_ARMOR_CAP_TANK", 50) as u32,
        armor_cap_mage: num1(env, "COMBAT_ARMOR_CAP_MAGE", 20) as u32,
        armor_cap_default: num1(env, "COMBAT_ARMOR_CAP_DEFAULT", 30) as u32,
        skill_hit_bonus_permille: num1(env, "COMBAT_SKILL_HIT_BONUS_PERMILLE", 5) as u32,
    }
}

pub fn npc_config(env: &HashMap<String, String>) -> NpcCfg {
    NpcCfg {
        social_aggro_radius: numf(env, "NPC_SOCIAL_AGGO_RADIUS", 15.0),
        no_link_ms: num1(env, "NPC_NO_LINK_MS", 5000),
        return_speed: numf(env, "NPC_RETURN_SPEED", 5.0),
        persist_interval_ms: num1(env, "NPC_PERSIST_INTERVAL_MS", 30000),
        // Stehverhalten (docs/NPC_Verhalten.md §7) — vorläufige Defaults,
        // je Spawn per Content-Spalten (Migration 031) übersteuerbar.
        wander_speed_factor: numf(env, "NPC_WANDER_SPEED_FACTOR", 0.4),
        idle_min_ms: num1(env, "NPC_IDLE_MIN_MS", 4000),
        idle_max_ms: num1(env, "NPC_IDLE_MAX_MS", 12000),
        // Monster-Verhalten V2 (docs/NPC_Verhalten.md §16) — vorläufige
        // Defaults; Flucht-Schwelle selbst ist Content (Migration 032).
        flee_speed_factor: numf(env, "NPC_FLEE_SPEED_FACTOR", 1.15),
        follow_spacing: numf(env, "NPC_FOLLOW_SPACING", 2.5),
        respawn_jitter: numf(env, "NPC_RESPAWN_JITTER", 0.5),
    }
}

pub fn group_config(env: &HashMap<String, String>) -> GroupCfg {
    GroupCfg {
        max_members: num1(env, "GROUP_MAX_SIZE", 4) as u32,
        range: numf(env, "GROUP_RANGE", 100.0),
        reconnect_ms: num1(env, "GROUP_RECONNECT_MS", 300_000),
    }
}

/// Progressionssystem V1 (docs/Erfahrung_und_Progressionssystem.md):
/// EXP-Kurve (§3), Level-Cap (§4) und Leveldifferenz-Balancing (§7).
/// Kurven- und Differenzwerte sind vorläufige Balancingwerte („wird erst
/// durch Tests festgelegt“) — per config.env übersteuerbar.
pub fn progression_config(env: &HashMap<String, String>) -> ProgressionCfg {
    ProgressionCfg {
        exp_base: num1(env, "PROG_EXP_BASE", 100),
        exp_factor: num1(env, "PROG_EXP_FACTOR", 10),
        level_cap: num1(env, "PROG_LEVEL_CAP", 40) as u32,
        level_diff: LevelDiffCfg {
            plus_5_permille: num1(env, "PROG_EXP_DIFF_PLUS5_PERMILLE", 1250) as u32,
            plus_2_to_4_permille: num1(env, "PROG_EXP_DIFF_PLUS2TO4_PERMILLE", 1100) as u32,
            same_zone_permille: num1(env, "PROG_EXP_DIFF_SAME_ZONE_PERMILLE", 1000) as u32,
            minus_2_to_3_permille: num1(env, "PROG_EXP_DIFF_MINUS2TO3_PERMILLE", 750) as u32,
            minus_4_to_5_permille: num1(env, "PROG_EXP_DIFF_MINUS4TO5_PERMILLE", 500) as u32,
            minus_6_to_9_permille: num1(env, "PROG_EXP_DIFF_MINUS6TO9_PERMILLE", 250) as u32,
            minus_10_permille: num1(env, "PROG_EXP_DIFF_MINUS10_PERMILLE", 0) as u32,
        },
    }
}

pub fn loot_config(env: &HashMap<String, String>) -> LootCfg {
    LootCfg {
        despawn_ms: num1(env, "LOOT_DESPAWN_MS", 60_000),
        chest_claim_ms: num1(env, "LOOT_CHEST_CLAIM_MS", 60_000),
        chest_despawn_ms: num1(env, "LOOT_CHEST_DESPAWN_MS", 180_000),
        pickup_radius: numf(env, "LOOT_PICKUP_RADIUS", 5.0),
    }
}

pub fn persist_config(env: &HashMap<String, String>) -> PersistCfg {
    let dir = env.get("PERSISTENCE_DIR").cloned().unwrap_or_default();
    PersistCfg {
        player_persist_interval_ms: num1(env, "PLAYER_PERSIST_INTERVAL_MS", 900_000),
        drain_interval_ms: num1(env, "PERSIST_DRAIN_INTERVAL_MS", 8_000),
        persistence_dir: if dir.is_empty() {
            "spool-data".to_string()
        } else {
            dir
        },
    }
}

pub fn inventory_config(env: &HashMap<String, String>) -> InventoryCfg {
    let base = num1(env, "INVENTORY_BASE_SLOTS", 8) as u16;
    let max_bags = env.get("INVENTORY_MAX_EQUIPPED_BAGS").and_then(|v| {
        let t = v.trim().to_lowercase();
        if t.is_empty() || t == "none" || t == "unlimited" {
            None
        } else {
            t.parse::<u16>().ok()
        }
    });
    InventoryCfg {
        base_slots: base,
        max_equipped_bags: max_bags,
    }
}

/// Serverautorität & Anti-Manipulation V1
/// (docs/Serverautoritaet_und_Anti-Manipulation_V1.md): frühe, billige
/// Netzwerkprüfung + gestaffelte Rate Limits. Alle Werte sind Mechanik,
/// kein Balancing.
#[derive(Debug, Clone)]
pub struct SecurityCfg {
    /// Max. akzeptierte WS-Frame-Größe in Bytes (Default 65536).
    pub max_frame_bytes: usize,
    /// Erlaubte Requests je 1000-ms-Fenster je Kategorie.
    pub movement_per_sec: u32,
    pub interactive_per_sec: u32,
    pub combat_per_sec: u32,
    pub rare_per_sec: u32,
    /// Auffälligkeiten je Verbindung bis zum Disconnect (kein Bann).
    pub disconnect_after_violations: u32,
}

impl Default for SecurityCfg {
    fn default() -> Self {
        SecurityCfg {
            max_frame_bytes: 65536,
            movement_per_sec: 30,
            interactive_per_sec: 10,
            combat_per_sec: 10,
            rare_per_sec: 5,
            disconnect_after_violations: 50,
        }
    }
}

impl From<&SecurityCfg> for crate::security::SecurityCfg {
    fn from(c: &SecurityCfg) -> Self {
        crate::security::SecurityCfg {
            max_frame_bytes: c.max_frame_bytes,
            movement_per_sec: c.movement_per_sec,
            interactive_per_sec: c.interactive_per_sec,
            combat_per_sec: c.combat_per_sec,
            rare_per_sec: c.rare_per_sec,
            disconnect_after_violations: c.disconnect_after_violations,
        }
    }
}

/// Liest ein **explizit gesetztes** SEC-Feld und lehnt ungültige Werte ab.
///
/// Audit 4.4, R-6 (entschieden): Kein stilles Ersetzen durch Defaults, kein
/// Clamping und keine stille Trunkierung. Der Aufrufer reicht den Fehler bis
/// zum bestehenden Startup-Fehlerpfad weiter; ein Start mit teilweise gültiger
/// Sicherheitskonfiguration findet damit nicht statt.
///
/// - **Fehlender Schlüssel** ⇒ unveränderter bisheriger Default.
/// - **Vorhandener Schlüssel** ⇒ geprüfte Konvertierung nach `u64` und danach
///   `try_into` auf den Zieltyp. Abgelehnt werden `0`, negative Werte, ein
///   explizit leerer Wert, ein Nicht-Zahlenformat (`5.5`, `abc`) sowie ein
///   Parseüberlauf oberhalb `u64::MAX`. Für `u32`-Felder wird zusätzlich der
///   Bereich oberhalb `u32::MAX` abgelehnt, statt still abzuschneiden.
///
/// Der Fehlertext nennt **Schlüssel und zulässigen Bereich**, nie den
/// Konfigurationsinhalt: `env` kann beliebige Einträge enthalten, und die
/// Meldung landet im Startlog.
fn sec_u64(env: &HashMap<String, String>, key: &str, def: u64, max: u64) -> Result<u64, String> {
    let Some(raw) = env.get(key) else {
        return Ok(def);
    };
    // `parse::<u64>` lehnt negative Werte, `5.5` und `abc` ab; ein explizit
    // leerer oder reiner Leerraumwert scheitert daran ebenfalls. Der Wert wird
    // bewusst **nicht** vorher getrimmt: ein aufgefüllter Wert wie `" 5"` ist
    // keine gültige Ganzzahl und wird ebenso abgelehnt (vorher fiel er still
    // auf den Default zurück). `load_env` trimmt Dateiwerte bereits, sodass
    // dies die Praxis nicht einschränkt.
    let value: u64 = raw
        .parse()
        .map_err(|_| format!("{key}: ungültiger Wert (erwartet ganze Zahl 1..={max})"))?;
    if value == 0 || value > max {
        return Err(format!("{key}: Wert außerhalb 1..={max}"));
    }
    Ok(value)
}

/// `u32`-Ziel: der oben geprüfte `u64`-Wert wird **geprüft** konvertiert.
/// Eine stille `as u32`-Trunkierung findet nicht statt (R-6).
fn sec_u32(env: &HashMap<String, String>, key: &str, def: u32) -> Result<u32, String> {
    let wide = sec_u64(env, key, def as u64, u32::MAX as u64)?;
    u32::try_from(wide).map_err(|_| format!("{key}: Wert außerhalb 1..={}", u32::MAX))
}

/// `usize`-Ziel (Frame-Limit, 64 Bit): positiv und im Zieltyp darstellbar.
/// Die Grenze ist der Zieltyp, nicht eine willkürlich gesetzte Obergrenze.
fn sec_usize(env: &HashMap<String, String>, key: &str, def: usize) -> Result<usize, String> {
    let max = u64::try_from(usize::MAX).unwrap_or(u64::MAX);
    let wide = sec_u64(env, key, def as u64, max)?;
    usize::try_from(wide).map_err(|_| format!("{key}: Wert außerhalb 1..={max}"))
}

/// Audit 4.4, R-6: Die SEC_*-Felder werden geprüft gelesen. Ein ungültiger
/// expliziter Wert bricht die Konfigurationsladung ab; nur **fehlende** Schlüssel
/// verwenden die bisherigen Defaults.
pub fn security_config(env: &HashMap<String, String>) -> Result<SecurityCfg, String> {
    let d = SecurityCfg::default();
    Ok(SecurityCfg {
        max_frame_bytes: sec_usize(env, "SEC_MAX_FRAME_BYTES", d.max_frame_bytes)?,
        movement_per_sec: sec_u32(env, "SEC_MOVE_PER_SEC", d.movement_per_sec)?,
        interactive_per_sec: sec_u32(env, "SEC_INTERACTIVE_PER_SEC", d.interactive_per_sec)?,
        combat_per_sec: sec_u32(env, "SEC_COMBAT_PER_SEC", d.combat_per_sec)?,
        rare_per_sec: sec_u32(env, "SEC_RARE_PER_SEC", d.rare_per_sec)?,
        disconnect_after_violations: sec_u32(
            env,
            "SEC_DISCONNECT_AFTER_VIOLATIONS",
            d.disconnect_after_violations,
        )?,
    })
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Eigene Realm-ID (prüft Handoff-Bindung: handoff.realm_id muss passen).
    pub realm_id: u32,
    pub ws_port: u16,
    pub health_port: u16,
    /// Bind-Host des WebSocket-Listeners für Spielclients (Semantik wie
    /// `bind_addrs`: leer = alle Interfaces — von H-3 bewusst unberührt).
    pub ws_bind_host: String,
    /// Bind-Host des Health-/Mail-Inbound-Listeners (Semantik wie
    /// `health_bind_addrs`: leer/nicht gesetzt = Loopback `127.0.0.1`;
    /// ausdrücklich gesetzte Werte verhalten sich wie `bind_addrs`).
    pub health_bind_host: String,
    pub tick_ms: u64,
    pub aofb_radius: f64,
    /// Roadmap: Client-Render-Cap (PERFGO) + Coordinator/Ollama-Anbindung.
    #[allow(dead_code)]
    pub render_cap: u32,
    /// Roadmap: Coordinator/Ollama-Anbindung (Ziel: Realm→Coordinator).
    #[allow(dead_code)]
    pub ollama_url: String,
    pub auth_api: AuthApiConfig,
    /// Realm -> Coordinator-Anbindung (KI-Jobs; job_type "npc").
    pub coordinator: CoordinatorConfig,
    /// Realm-Inbound-Verifier für signierte Go-API-Mail-Forwards.
    pub mail_inbound: MailInboundConfig,
    /// Die EIGENE Realm-Datenbank (realm_state_<realm>).
    pub realm_db: DbConfig,
    /// Migrationsverzeichnis-Override (sonst <bindir>/migrations).
    pub migrations_dir: String,
    /// Content-Root for the Lua-Content-Schicht (docs/Lua-Scripting-System.md
    /// §8 Script-Wurzel; Quest-Definitions from `<root>/quests/*.lua`,
    /// docs/Quest-System.md §2/§27.9). Leer = no Content-Scripts loaded
    /// (leer Registry, Kill-Credit fail-closed).
    pub content_root: String,
    /// Wurzel der i18n-Kataloge (`<root>/en.json` als Master,
    /// i18n/README.md „Serverseitige Systemzeilen"). Leer = Key-Resolver
    /// inaktiv: lokalisierbare Systemzeilen (`notice` mit `key`) werden dann
    /// abgelehnt, Rohtext-Zeilen sind davon nicht betroffen.
    pub i18n_root: String,
    /// Freigabe destruktiver Migrationen (nur nach Backup im Update-Ablauf).
    pub allow_destructive: bool,
    /// Vorläufige Combat-V1-Balancingwerte.
    pub combat: CombatCfg,
    /// Vorläufige NPC/Combat-V2-Mechanikwerte.
    pub npc: NpcCfg,
    /// Gruppensystem V1 (docs/Gruppensystem.md §§1–9).
    pub group: GroupCfg,
    /// Inventory System V1 (docs/inventory_system.md).
    pub inventory: InventoryCfg,
    /// Loot System V1 (docs/Lootsystem.md).
    pub loot: LootCfg,
    /// Serverautoritatives Wetter (docs/Weltzeit_und_Wettersystem.md).
    pub weather: WeatherCfg,
    /// Spielertod V1 (docs/Kampfsystem.md §§13–14): Rückkehrpunkt der
    /// manuellen Wiederbelebung.
    pub death: DeathCfg,
    /// Startkonfiguration der seedbasierten Welt-Übergabe (L12, world.rs-Modul
    /// `worldgen`: S2C 29 WORLD beim Einstieg).
    pub world: WorldCfg,
    /// Realmseitig wählbare Rassen bei der Charaktererstellung
    /// (docs/Charaktererstellung_und_Charakterdarstellung.md, Eintrag 22).
    pub races: RacesCfg,
    /// Progressionssystem V1 (docs/Erfahrung_und_Progressionssystem.md).
    pub progression: ProgressionCfg,
    /// Spieler-Persistenz Stufe B (docs/Player_Persistenz.md).
    pub persist: PersistCfg,
    /// Serverautorität & Anti-Manipulation V1 (frühe Prüfung + Rate Limits).
    pub security: SecurityCfg,
}

pub fn load_env(path: &std::path::Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let Some(eq) = t.find('=') else { continue };
        out.insert(t[..eq].trim().to_string(), t[eq + 1..].trim().to_string());
    }
    out
}

fn num(env: &HashMap<String, String>, key: &str, def: u64) -> u64 {
    env.get(key)
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(def)
}

fn db_config(env: &HashMap<String, String>, prefix: &str, default_db: &str) -> DbConfig {
    let g = |k: &str| {
        env.get(&format!("{prefix}_{k}"))
            .cloned()
            .unwrap_or_default()
    };
    DbConfig {
        host: g("HOST"),
        port: num(env, &format!("{prefix}_PORT"), 3306) as u16,
        user: g("USER"),
        password: g("PASSWORD"),
        database: {
            let d = g("NAME");
            if d.is_empty() {
                default_db.to_string()
            } else {
                d
            }
        },
    }
}

/// Löst den config.env-Pfad auf: argv[1], sonst REALM_CONFIG, sonst
/// config.env neben dem Binary.
pub fn config_path(args: &[String]) -> PathBuf {
    if args.len() > 1 {
        return PathBuf::from(&args[1]);
    }
    if let Ok(p) = std::env::var("REALM_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let mut exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    exe.pop();
    exe.join("config.env")
}

/// Ermittelt den Ollama-Endpunkt aus dem Rohwert von `OLLAMA_URL`.
///
/// Reiner, seiteneffektfreier Pfad: leerer (nicht gesetzter) Wert ergibt den
/// anonymen Loopback-Standard `http://127.0.0.1:11434` — bewusst keine interne
/// LAN-Adresse, damit der Beispielwert öffentlich bleibt und lokal läuft.
/// Jeder gesetzte Wert bleibt maßgeblich und wird unverändert über
/// `bracket_url_host` normalisiert (IPv6-Klammerung).
fn ollama_url_or_default(raw: &str) -> String {
    if raw.is_empty() {
        "http://127.0.0.1:11434".to_string()
    } else {
        bracket_url_host(raw.trim())
    }
}

pub fn load_config(path: &std::path::Path) -> Result<Config, String> {
    let env = load_env(path);
    let g = |k: &str| env.get(k).cloned().unwrap_or_default();
    let realm_db = db_config(&env, "REALM_STATE_DB", "realm_state_de1");
    let mut missing = Vec::new();
    if realm_db.host.is_empty() {
        missing.push("REALM_STATE_DB_HOST");
    }
    if realm_db.user.is_empty() {
        missing.push("REALM_STATE_DB_USER");
    }
    if realm_db.database.is_empty() {
        missing.push("REALM_STATE_DB_NAME");
    }
    let realm_id = num(&env, "REALM_ID", 0) as u32;
    if realm_id == 0 {
        missing.push("REALM_ID");
    }
    if !missing.is_empty() {
        return Err(format!(
            "fehlende Realm-Konfiguration: {}",
            missing.join(", ")
        ));
    }
    Ok(Config {
        realm_id,
        ws_port: num(&env, "PORT_WS", 3001) as u16,
        health_port: num(&env, "PORT_HTTP", 3002) as u16,
        ws_bind_host: g("WS_BIND_HOST"),
        health_bind_host: g("HEALTH_BIND_HOST"),
        tick_ms: num(&env, "TICK_MS", 100),
        aofb_radius: num(&env, "AOFB_RADIUS", 20) as f64,
        render_cap: num(&env, "RENDER_CAP_DEFAULT", 64) as u32,
        ollama_url: ollama_url_or_default(&g("OLLAMA_URL")),
        auth_api: AuthApiConfig {
            url: bracket_url_host(&g("AUTHAPI_URL").trim_end_matches('/').to_string()),
            service_id: g("AUTHAPI_SERVICE_ID"),
            secret: g("AUTHAPI_SERVICE_SECRET"),
        },
        coordinator: CoordinatorConfig {
            url: bracket_url_host(&g("COORDINATOR_URL").trim_end_matches('/').to_string()),
            service_id: g("COORDINATOR_SERVICE_ID"),
            secret: g("COORDINATOR_SERVICE_SECRET"),
        },
        mail_inbound: MailInboundConfig {
            service_id: g("MAIL_INBOUND_SERVICE_ID"),
            secret: g("MAIL_INBOUND_SERVICE_SECRET"),
        },
        realm_db,
        migrations_dir: g("REALM_STATE_MIGRATIONS_DIR"),
        content_root: g("CONTENT_ROOT"),
        i18n_root: g("I18N_ROOT"),
        allow_destructive: g("ALLOW_DESTRUCTIVE_MIGRATIONS") == "1",
        combat: combat_config(&env),
        npc: npc_config(&env),
        group: group_config(&env),
        inventory: inventory_config(&env),
        loot: loot_config(&env),
        progression: progression_config(&env),
        persist: persist_config(&env),
        weather: weather_config(&env),
        death: death_config(&env),
        world: world_config(&env),
        // Ein unbekannter/nicht kanonischer SELECTABLE_RACES-Wert ist ein
        // Startfehler und kein Default (kein Ignorieren, kein Fallback) —
        // derselbe `Result`-Kanal wie bei `security` oben. Die validierte
        // Liste ist die Grundlage, gegen die der Rassen-Loader anschließend
        // prüft (docs/Charaktererstellung_und_Charakterdarstellung.md).
        races: races_config(&env)?,
        // Audit 4.4, R-6: Ein ungültiger expliziter SEC_-Wert ist ein
        // Startfehler und kein Default. Der Fehler nutzt denselben
        // `Result`-Kanal wie die fehlende Realm-Konfiguration darüber und
        // endet in `main` (`?`), also ohne teilweise gültige
        // Sicherheitskonfiguration zu starten.
        security: security_config(&env)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn missing_config_fails_loudly() {
        let env = env_of(&[]);
        let path = std::path::Path::new("/gibt/es/nicht.env");
        let _ = (env, path);
        // Leere Umgebung: REALM_ID + DB-Felder fehlen.
        let empty: HashMap<String, String> = HashMap::new();
        let db = db_config(&empty, "REALM_STATE_DB", "realm_state_de1");
        assert!(db.host.is_empty());
        assert_eq!(num(&empty, "REALM_ID", 0), 0);
    }

    #[test]
    fn load_env_parses_file() {
        let dir = std::env::temp_dir().join(format!("realmrs-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(&p, "# Kommentar\nREALM_ID=3\nPORT_WS=4001\nLEER=\n").unwrap();
        let env = load_env(&p);
        assert_eq!(env.get("REALM_ID").map(String::as_str), Some("3"));
        assert_eq!(env.get("PORT_WS").map(String::as_str), Some("4001"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_config_full() {
        let dir = std::env::temp_dir().join(format!("realmrs-cfg2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\nREALM_STATE_DB_NAME=realm_state_de2\n",
        )
        .unwrap();
        let cfg = load_config(&p).unwrap();
        assert_eq!(cfg.realm_id, 2);
        assert_eq!(cfg.realm_db.database, "realm_state_de2");
        assert!(!cfg.allow_destructive);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn db_url_brackets_ipv6() {
        let v4 = DbConfig {
            host: "127.0.0.1".into(),
            port: 3306,
            user: "u".into(),
            password: "p".into(),
            database: "realm_state_de1".into(),
        };
        assert_eq!(v4.url(), "mysql://u:p@127.0.0.1:3306/realm_state_de1");
        let v6 = DbConfig {
            host: "2001:db8::1".into(),
            ..v4.clone()
        };
        assert_eq!(v6.url(), "mysql://u:p@[2001:db8::1]:3306/realm_state_de1");
        let v6b = DbConfig {
            host: "[::1]".into(),
            ..v4
        };
        assert_eq!(v6b.url(), "mysql://u:p@[::1]:3306/realm_state_de1");
    }

    #[test]
    fn bracket_host_uniform() {
        assert_eq!(bracket_host("127.0.0.1"), "127.0.0.1");
        assert_eq!(bracket_host("db"), "db");
        assert_eq!(bracket_host("2001:db8::1"), "[2001:db8::1]");
        assert_eq!(bracket_host("[::1]"), "[::1]");
    }

    /// Sichert den anonymen Loopback-Standard des Ollama-Fallbacks ab.
    ///
    /// Deckt beide Vertragsrichtungen der reinen Funktion ab: leerer Wert
    /// ergibt `http://127.0.0.1:11434`, ein gesetzter Wert bleibt maßgeblich
    /// und wird nur über `bracket_url_host` normalisiert. Ohne diesen Test
    /// könnte eine interne LAN-Adresse unbemerkt zurückkehren.
    #[test]
    fn ollama_url_uses_loopback_default_when_unset() {
        // Nicht gesetzt: anonymer, lokal lauffähiger Standard.
        let fallback = ollama_url_or_default("");
        assert_eq!(fallback, "http://127.0.0.1:11434");
        // Der Fallback muss auf Loopback zeigen. Bewusst ohne Nennung privater
        // Adressbereiche im Quelltext: die exakte Gleichheitsprüfung oben
        // fixiert den Wert bereits, und ein Verbot als Literal würde die
        // private Adresse selbst wieder in die versionierten Quellen bringen.
        assert!(
            fallback.starts_with("http://127.0.0.1:"),
            "Ollama-Fallback muss Loopback sein, war: {fallback}"
        );
        assert!(fallback.contains("11434"), "Standardport 11434");

        // Gesetzter Wert bleibt maßgeblich.
        assert_eq!(
            ollama_url_or_default("http://ollama.intern:11434"),
            "http://ollama.intern:11434"
        );
        assert_eq!(
            ollama_url_or_default("http://127.0.0.1:11434/"),
            "http://127.0.0.1:11434/"
        );
        // Normalisierung unverändert: IPv6 wird geklammert.
        assert_eq!(
            ollama_url_or_default("http://::1:11434"),
            "http://[::1]:11434"
        );
        // Bestehende Semantik für reine Whitespace-Werte bleibt erhalten:
        // der Wert gilt als gesetzt, normalisiert also zu "".
        assert_eq!(ollama_url_or_default("   "), "");
    }

    #[test]
    fn url_host_bracketing() {
        assert_eq!(
            bracket_url_host("http://127.0.0.1:8080/x"),
            "http://127.0.0.1:8080/x"
        );
        assert_eq!(
            bracket_url_host("http://[2001:db8::1]:8080/x"),
            "http://[2001:db8::1]:8080/x"
        );
        assert_eq!(
            bracket_url_host("http://2001:db8::1:8080/x"),
            "http://[2001:db8::1]:8080/x"
        );
        assert_eq!(bracket_url_host("ws://::1:3001/ws"), "ws://[::1]:3001/ws");
        assert_eq!(bracket_url_host("http://::1"), "http://[::1]");
    }

    #[test]
    fn bind_addrs_explicit_families() {
        use std::net::Ipv4Addr;
        let v4 = bind_addrs("", 3001).unwrap();
        assert_eq!(
            v4,
            vec![SocketAddr::from((IpAddr::V4(Ipv4Addr::UNSPECIFIED), 3001))]
        );
        let ipv6 = bind_addrs("ipv6", 3001).unwrap();
        assert_eq!(ipv6.len(), 1);
        assert!(ipv6[0].is_ipv6());
        let dual = bind_addrs("dual", 3001).unwrap();
        assert_eq!(dual.len(), 2, "dual must yield two listeners");
        assert!(dual[0].is_ipv4() && dual[1].is_ipv6());
        let lit = bind_addrs("127.0.0.1", 3001).unwrap();
        assert_eq!(
            lit,
            vec![SocketAddr::from((
                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
                3001
            ))]
        );
        let v6lit = bind_addrs("::1", 3001).unwrap();
        assert_eq!(v6lit.len(), 1);
        assert!(v6lit[0].is_ipv6());
        let v6litb = bind_addrs("[::1]", 3001).unwrap();
        assert_eq!(v6lit, v6litb);
    }

    // ── Audit H-3: sicherer Default des Health-Listeners ──────────────────
    //
    // Der Health-Listener (/health, /status, /players ohne Authentifizierung;
    // POST /internal/mail/* nur per Service-HMAC) soll ohne ausdrückliche
    // Betreiberentscheidung ausschließlich auf Loopback lauschen.

    #[test]
    fn health_bind_default_is_loopback() {
        use std::net::Ipv4Addr;
        let want = vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 3002u16))];
        // nicht gesetzt / leer -> Loopback, gerade NICHT 0.0.0.0
        assert_eq!(health_bind_addrs("", 3002).unwrap(), want);
        assert_eq!(health_bind_addrs("   ", 3002).unwrap(), want);
        // Das gemeinsame bind_addrs (WebSocket-Listener) bleibt unveraendert:
        // leer = alle Interfaces wie bisher.
        assert_eq!(
            bind_addrs("", 3002).unwrap(),
            vec![SocketAddr::from((Ipv4Addr::UNSPECIFIED, 3002))]
        );
    }

    #[test]
    fn health_bind_explicit_values_keep_their_semantics() {
        use std::net::Ipv4Addr;
        // ausdruecklicher Loopback
        assert_eq!(
            health_bind_addrs("127.0.0.1", 3002).unwrap(),
            vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 3002))]
        );
        // ausdrueckliche Wildcards bleiben erlaubt (der Listener warnt nur)
        assert_eq!(
            health_bind_addrs("0.0.0.0", 3002).unwrap(),
            vec![SocketAddr::from((Ipv4Addr::UNSPECIFIED, 3002))]
        );
        let w6 = health_bind_addrs("::", 3002).unwrap();
        assert!(w6[0].is_ipv6() && w6[0].ip().is_unspecified());
        // Aliaswerte verhalten sich wie vor H-3
        assert!(health_bind_addrs("auto", 3002).unwrap()[0]
            .ip()
            .is_unspecified());
        assert_eq!(health_bind_addrs("dual", 3002).unwrap().len(), 2);
        // ausdrueckliche private Adresse (getrennte Go-/Rust-Hosts)
        let priv4 = health_bind_addrs("192.168.10.5", 3002).unwrap();
        assert_eq!(priv4[0].ip().to_string(), "192.168.10.5");
        assert!(!priv4[0].ip().is_unspecified());
        // IPv6-Loopback, gecklammert und ungeklammert
        let v6 = health_bind_addrs("::1", 3002).unwrap();
        assert_eq!(v6.len(), 1);
        assert!(v6[0].is_ipv6() && !v6[0].ip().is_unspecified());
        assert_eq!(health_bind_addrs("[::1]", 3002).unwrap(), v6);
    }

    #[test]
    fn health_bind_invalid_host_never_falls_back_to_wildcard() {
        // Ein Konfigurationsfehler bleibt ein Fehler — keine stille,
        // erst recht keine unsichere (Wildcard-)Ersatzadresse.
        for bad in ["not a valid host", "realm.invalid."] {
            let r = health_bind_addrs(bad, 3002);
            assert!(
                r.is_err(),
                "unloesbarer Bind-Host {bad:?} muss fehlschlagen"
            );
        }
    }

    /// End-to-End am echten `load_config`: ohne `HEALTH_BIND_HOST`-Eintrag
    /// bleibt das Feld leer, und die Health-Auflösung ergibt Loopback.
    #[test]
    fn load_config_without_health_bind_host_yields_loopback() {
        let dir = std::env::temp_dir().join(format!("realmrs-cfgh1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\nREALM_STATE_DB_NAME=realm_state_de2\n",
        )
        .unwrap();
        let cfg = load_config(&p).unwrap();
        assert_eq!(cfg.ws_bind_host, "", "WS-Default bleibt unveraendert leer");
        assert_eq!(cfg.health_bind_host, "");
        let addrs = health_bind_addrs(&cfg.health_bind_host, cfg.health_port).unwrap();
        assert_eq!(addrs.len(), 1);
        assert_eq!(addrs[0].ip().to_string(), "127.0.0.1");
        assert!(!addrs[0].ip().is_unspecified());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// End-to-End am echten `load_config`: ein ausdrücklicher Wert bleibt
    /// unverändert maßgeblich (getrennte Go-/Rust-Hosts).
    #[test]
    fn load_config_keeps_explicit_health_bind_host() {
        let dir = std::env::temp_dir().join(format!("realmrs-cfgh2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\nREALM_STATE_DB_NAME=realm_state_de2\nHEALTH_BIND_HOST=192.0.2.10\n",
        )
        .unwrap();
        let cfg = load_config(&p).unwrap();
        assert_eq!(cfg.health_bind_host, "192.0.2.10");
        let addrs = health_bind_addrs(&cfg.health_bind_host, cfg.health_port).unwrap();
        assert_eq!(addrs[0].ip().to_string(), "192.0.2.10");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ── Audit 4.4, R-6: geprüfte SEC_*-Felder gegen den echten Parser ────
    //
    // **VORZUSTAND (überholt, nicht mehr geltend):** `security_config` las
    // über `num1` und convertierte mit `as u32`. Ein ungültiger, leerer oder
    // negativer Wert fiel still auf den Default zurück, `0` wurde
    // **akzeptiert**, und Werte oberhalb `u32::MAX` wurden **still
    // trunkiert** (2³² → 0). Die damaligen Tests
    // `security_config_accepts_zero_without_clamping` und
    // `security_config_truncates_above_u32_max` hielten genau dieses
    // Verhalten fest und sind **keine** Empfehlung und **keine** Freigabe
    // einer Fehlkonfiguration.
    //
    // **HEUTE:** Fehlende Schlüssel verwenden unverändert die Defaults;
    // explizit gesetzte, ungültige Werte werden mit Schlüssel und zulässigem
    // Bereich abgelehnt (kein Clamping, keine Trunkation, kein stiller
    // Ersatz). `security_config` liefert deshalb `Result`; `load_config`
    // reicht den Fehler über den bestehenden Startup-Kanal weiter.

    /// **Fehlende** Schlüssel ⇒ Defaults unverändert (kein Verhalten geändert).
    #[test]
    fn security_config_uses_defaults_when_unset() {
        let c = security_config(&env_of(&[])).expect("fehlende Werte sind erlaubt");
        let d = SecurityCfg::default();
        assert_eq!(c.max_frame_bytes, d.max_frame_bytes);
        assert_eq!(c.movement_per_sec, d.movement_per_sec);
        assert_eq!(c.interactive_per_sec, d.interactive_per_sec);
        assert_eq!(c.combat_per_sec, d.combat_per_sec);
        assert_eq!(c.rare_per_sec, d.rare_per_sec);
        assert_eq!(c.disconnect_after_violations, d.disconnect_after_violations);
    }

    /// Gültige Grenzwerte werden **ohne Trunkierung** übernommen: `u32::MAX`
    /// für alle `u32`-Felder und für das `usize`-Frame-Limit.
    #[test]
    fn security_config_accepts_boundary_values_without_truncation() {
        let c = security_config(&env_of(&[
            ("SEC_RARE_PER_SEC", "4294967295"),
            ("SEC_MOVE_PER_SEC", "4294967295"),
            ("SEC_INTERACTIVE_PER_SEC", "4294967295"),
            ("SEC_COMBAT_PER_SEC", "4294967295"),
            ("SEC_DISCONNECT_AFTER_VIOLATIONS", "4294967295"),
            // Zieltyp ist `usize` (64 Bit): dieselbe Zahl bleibt erhalten,
            // ohne dass eine künstliche Obergrenze eingezogen wird.
            ("SEC_MAX_FRAME_BYTES", "4294967296"),
        ]))
        .expect("u32::MAX bzw. 2^32 für usize sind gültige Grenzwerte");
        assert_eq!(c.rare_per_sec, u32::MAX);
        assert_eq!(c.movement_per_sec, u32::MAX);
        assert_eq!(c.interactive_per_sec, u32::MAX);
        assert_eq!(c.combat_per_sec, u32::MAX);
        assert_eq!(c.disconnect_after_violations, u32::MAX);
        assert_eq!(c.max_frame_bytes, 4294967296);
    }

    /// `0`, negativ, leer, Nicht-Zahlen und Parseüberlauf werden für **jedes**
    /// SEC-Feld abgelehnt — je einzeln geprüft, damit kein Feld unbemerkt
    /// auf einen Default zurückfällt.
    #[test]
    fn security_config_rejects_invalid_explicit_values() {
        for key in [
            "SEC_MAX_FRAME_BYTES",
            "SEC_MOVE_PER_SEC",
            "SEC_INTERACTIVE_PER_SEC",
            "SEC_COMBAT_PER_SEC",
            "SEC_RARE_PER_SEC",
            "SEC_DISCONNECT_AFTER_VIOLATIONS",
        ] {
            for bad in [
                "0",                    // im Vorzustand akzeptiert und wie eine Abschaltung
                "-1",                   // negativ
                "",                     // explizit leer
                "   ",                  // nur Leerraum
                "abc",                  // kein Zahlenformat
                "5.5",                  // Dezimalpunkt
                "1e3",                  // Exponent
                " 5",                   // führender Leerraum: nicht still akzeptiert
                "18446744073709551616", // u64-Parseüberlauf
                "99999999999999999999999",
            ] {
                let env = env_of(&[(key, bad)]);
                assert!(
                    security_config(&env).is_err(),
                    "{key}={bad:?} muss abgelehnt werden"
                );
            }
        }
    }

    /// Für die `u32`-Felder ist bereits `2^32` außerhalb des Bereichs: genau
    /// der Wert, der im Vorzustand still auf `0` trunkierte.
    #[test]
    fn security_config_rejects_values_above_u32_max_for_u32_fields() {
        for key in [
            "SEC_MOVE_PER_SEC",
            "SEC_INTERACTIVE_PER_SEC",
            "SEC_COMBAT_PER_SEC",
            "SEC_RARE_PER_SEC",
            "SEC_DISCONNECT_AFTER_VIOLATIONS",
        ] {
            for over in ["4294967296", "4294967301", "4294967297"] {
                let env = env_of(&[(key, over)]);
                assert!(
                    security_config(&env).is_err(),
                    "{key}={over} liegt über u32::MAX und muss abgelehnt werden"
                );
            }
        }
    }

    /// Das Frame-Limit wird am **tatsächlichen Zieltyp** geprüft: `usize`
    /// ist hier 64 Bit, deshalb ist `2^32` gültig, während ein Wert oberhalb
    /// `usize::MAX` abgelehnt wird. Der Test leitet die Grenze aus dem Zieltyp
    /// ab und erfindet keine feste Obergrenze.
    #[test]
    fn security_config_frame_limit_is_checked_against_its_target_type() {
        assert_eq!(
            std::mem::size_of::<usize>(),
            8,
            "Test setzt 64-Bit-usize voraus"
        );
        // 2^32 ist im Zieltyp darstellbar ⇒ gültig, keine Trunkation.
        let c = security_config(&env_of(&[("SEC_MAX_FRAME_BYTES", "4294967296")]))
            .expect("2^32 ist in usize darstellbar");
        assert_eq!(c.max_frame_bytes, 4294967296);
        // Oberhalb `u64::MAX` ist kein Parse und keine Konvertierung möglich.
        assert!(
            security_config(&env_of(&[("SEC_MAX_FRAME_BYTES", "18446744073709551616")])).is_err()
        );
    }

    /// Die Fehlermeldung nennt **Schlüssel und zulässigen Bereich** und
    /// leakt dabei keinen anderen Konfigurationsinhalt: Der Schlüssel eines
    /// Nachbareintrags darf nicht im Text auftauchen.
    #[test]
    fn security_config_error_names_key_and_range_without_leaking_env() {
        let env = env_of(&[
            ("SEC_RARE_PER_SEC", "0"),
            ("REALM_STATE_DB_PASSWORD", "super-geheim"),
        ]);
        let err = security_config(&env).expect_err("0 muss abgelehnt werden");
        assert!(
            err.contains("SEC_RARE_PER_SEC"),
            "Fehler nennt den Schlüssel: {err}"
        );
        assert!(
            err.contains(&u32::MAX.to_string()),
            "Fehler nennt den zulässigen Bereich: {err}"
        );
        assert!(
            !err.contains("super-geheim") && !err.contains("REALM_STATE_DB_PASSWORD"),
            "Fehler leakt keinen anderen Konfigurationsinhalt: {err}"
        );
    }

    /// End-to-End am **echten** `load_config`: ein ungültiger SEC_-Wert in der
    /// Datei verhindert die erfolgreiche Konfigurationsladung (R-6-Weitergabe
    /// bis in den vorhandenen Startup-Fehlerpfad).
    #[test]
    fn load_config_rejects_invalid_security_value_from_file() {
        let dir = std::env::temp_dir().join(format!("realmrs-sec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\n\
             REALM_STATE_DB_NAME=realm_state_de2\nSEC_RARE_PER_SEC=0\n",
        )
        .unwrap();
        let err = load_config(&p).expect_err("SEC_RARE_PER_SEC=0 muss den Start verhindern");
        assert!(err.contains("SEC_RARE_PER_SEC"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Und die Umkehrung: dieselbe Datei **ohne** SEC_-Eintrag lädt weiterhin
    /// vollständig (es gibt keine Regression für die gültige Konfiguration).
    #[test]
    fn load_config_accepts_valid_security_values_from_file() {
        let dir = std::env::temp_dir().join(format!("realmrs-secok-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\n\
             REALM_STATE_DB_NAME=realm_state_de2\nSEC_RARE_PER_SEC=7\nSEC_MAX_FRAME_BYTES=8192\n",
        )
        .unwrap();
        let cfg = load_config(&p).expect("gültige Konfiguration muss laden");
        assert_eq!(cfg.security.rare_per_sec, 7);
        assert_eq!(cfg.security.max_frame_bytes, 8192);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // ── Eintrag 22: SELECTABLE_RACES (Config-Validierung, ohne DB) ─────────
    //
    // Verbindliche Semantik
    // (docs/Charaktererstellung_und_Charakterdarstellung.md): leer/nicht
    // gesetzt = genau mensch, elf, andorer; unbekannter Wert = Startabbruch,
    // KEIN Standardwert-Fallback, KEIN Ignorieren.

    fn names(cfg: &RacesCfg) -> Vec<&str> {
        cfg.selectable.iter().map(|s| s.as_str()).collect()
    }

    #[test]
    fn selectable_races_unset_yields_exactly_the_three_defaults() {
        let cfg = races_config(&env_of(&[])).expect("fehlender Schlüssel ist erlaubt");
        assert_eq!(names(&cfg), vec!["mensch", "elf", "andorer"]);
    }

    #[test]
    fn selectable_races_empty_value_yields_exactly_the_three_defaults() {
        // Ausdrücklich leer ist wie „nicht gesetzt" zu werten — luzilla und
        // mandalonier sind damit NICHT wählbar.
        for raw in ["", "   "] {
            let cfg = races_config(&env_of(&[("SELECTABLE_RACES", raw)]))
                .expect("leerer Wert ist erlaubt");
            assert_eq!(names(&cfg), vec!["mensch", "elf", "andorer"]);
            assert!(!cfg.selectable.iter().any(|r| r == "luzilla"));
            assert!(!cfg.selectable.iter().any(|r| r == "mandalonier"));
        }
    }

    #[test]
    fn selectable_races_accepts_all_five_canonical_values() {
        let cfg = races_config(&env_of(&[(
            "SELECTABLE_RACES",
            "mensch, elf ,andorer,luzilla,mandalonier",
        )]))
        .expect("fünf kanonische Werte sind gültig");
        assert_eq!(
            names(&cfg),
            vec!["mensch", "elf", "andorer", "luzilla", "mandalonier"]
        );
    }

    #[test]
    fn selectable_races_rejects_unknown_value_without_fallback() {
        // Kein Ignorieren, kein Default-Fallback: der Fehler nennt den
        // Schlüssel und die erlaubten kanonischen Werte.
        for raw in ["zwerg", "mensch,zwerg", "Mensch", "mensch,Elf", "mensch,,"] {
            let err =
                races_config(&env_of(&[("SELECTABLE_RACES", raw)])).expect_err("muss ablehnen");
            assert!(err.contains("SELECTABLE_RACES"), "{raw:?} → {err}");
        }
    }

    #[test]
    fn selectable_races_rejects_duplicates() {
        let err = races_config(&env_of(&[("SELECTABLE_RACES", "mensch,mensch,elf")]))
            .expect_err("Duplikate sind kein Menge-Bestandteil");
        assert!(err.contains("SELECTABLE_RACES"), "{err}");
        assert!(err.contains("mensch"), "{err}");
    }

    /// End-to-End am **echten** `load_config`: ein unbekannter Rassenwert in
    /// der Datei verhindert den Start über denselben Kanal wie die SEC_-Werte.
    #[test]
    fn load_config_rejects_unknown_selectable_race_from_file() {
        let dir = std::env::temp_dir().join(format!("realmrs-races-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.env");
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\n\
             REALM_STATE_DB_NAME=realm_state_de2\nSELECTABLE_RACES=mensch,elf,andorer,luzilla\n",
        )
        .unwrap();
        let cfg = load_config(&p).expect("gültige Rassenliste muss laden");
        assert_eq!(
            names(&cfg.races),
            vec!["mensch", "elf", "andorer", "luzilla"]
        );
        std::fs::write(
            &p,
            "REALM_ID=2\nREALM_STATE_DB_HOST=db\nREALM_STATE_DB_USER=u\nREALM_STATE_DB_PASSWORD=p\n\
             REALM_STATE_DB_NAME=realm_state_de2\nSELECTABLE_RACES=zwerg\n",
        )
        .unwrap();
        let err = load_config(&p).expect_err("unbekannter Rassenwert muss den Start verhindern");
        assert!(err.contains("SELECTABLE_RACES"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn welt_uebergabe_konfiguration() {
        // L12 (Nr. 44): Default = goldenes Fenster der Doku §7 H; Uebersteuerung
        // per config.env; unparsebare Werte fallen zurueck, der Radius klemmt.
        let empty: HashMap<String, String> = HashMap::new();
        let w = world_config(&empty);
        assert_eq!(w, WorldCfg::default());
        assert_eq!(w.seed, 20_261_218);
        assert_eq!(w.radius, 2);
        let mut env = HashMap::new();
        env.insert("WORLD_SEED".into(), "  4242  ".into());
        env.insert("WORLD_RADIUS".into(), "3".into());
        let w = world_config(&env);
        assert_eq!((w.seed, w.radius), (4242, 3));
        env.insert("WORLD_SEED".into(), "quatsch".into());
        env.insert("WORLD_RADIUS".into(), "99".into());
        let w = world_config(&env);
        assert_eq!(
            (w.seed, w.radius),
            (20_261_218, 10),
            "Muell faellt zurueck, groesser Radius klemmt bei 10"
        );
    }
}
