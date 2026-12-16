// db — Einziger Datenbank-Pool des Realms: realm_state_<realm>.
// Zielarchitektur: Charakterdaten UND Realm-Zustand liegen in derselben
// Realm-Datenbank (docs/Datenbank_Architektur.md). Keine character- oder
// world_data-Pools (Alt-Architektur des TypeScript-Übergangsstands).
//
// Combat V2 (docs/Kampfsystem.md §§18–21, Boss-System.md §§2–6): Dieser
// Pool liest/schreibt zusätzlich die Content-Schicht (monster_definitions,
// monster_spawns, Migration 009) sowie den persistenten Runtime-Zustand
// (monster_instances: Status, Respawn-Timer, Boss-Claim) — Respawn- und
// Boss-Zustände überstehen Realm-Neustarts (Datenbank_Architektur.md §5).
use sqlx::{MySql, Pool, Row as _};

use crate::config::DbConfig;

// ── Fehlerklassifizierung für DB-Logs (Audit 4.5, B3) ───────────────────
//
// Grund: die Persistenzpfade in dieser Datei gaben bisher den ROHEN
// sqlx-Fehlertext aus (`{e}`). Derselbe Roh-Treibertext, der hier bewusst
// nicht erscheint, ist in den Fehlertexten anderer Komponenten bereits als
// Grund für die Klassifizierung dokumentiert: er kann Verbindungs- oder
// Zugangsdaten enthalten (siehe `net.rs`, `LogoutErrorClass`). Die
// Klassifizierung ist damit KEINE neue Regel, sondern die konsequente
// Anwendung der bestehenden auf diesen Dateibereich.
//
// Es werden ausschließlich stabile, neutrale Klassen ausgegeben: **kein**
// Treibertext, **keine** DSN, **kein** SQL, **keine** Parameter.
//
// Die Zuordnung ist bewusst KONSERVATIV: nur Fehlerklassen, die sich ohne
// Treibertext sicher unterscheiden lassen. Alles andere fällt in
// `DbErrorClass::Other`. Es wird keine Detaildiagnose erfunden und keine
// Fehlerbehandlung geändert — Rückgabewerte, Fehlerweitergabe, Retry und
// alle DB-Operationen bleiben unverändert.

/// Stabile Fehlerklasse einer DB-Operation im Log.
///
/// `Begin` und `Commit` bezeichnen Fehler, deren Klasse sich allein aus der
/// Operation ergibt; sie werden in `save_idia` gesetzt. `Connect` ist derzeit
/// ohne Produktionsaufrufer (`connect_pool` reicht seinen Fehler als
/// `Err(String)` nach oben und loggt nicht selbst), gehört aber zur
/// geschlossenen Klassenliste und wird deshalb nicht entfernt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub(crate) enum DbErrorClass {
    /// Der Verbindungsaufbau bzw. das Pool-Holen ist gescheitert.
    Connect,
    /// Die Transaktion konnte nicht gestartet werden.
    Begin,
    /// Das Commit ist fehlgeschlagen (Transaktion zurückgerollt).
    Commit,
    /// Ein Zeitlimit der Verbindung oder des Pools wurde überschritten.
    Timeout,
    /// Der Treiber meldete einen Fehler ohne näher benannten Grund.
    Driver,
    /// Sonstiger, nicht näher klassifizierter Fehler.
    Other,
}

impl DbErrorClass {
    fn as_str(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Begin => "begin",
            Self::Commit => "commit",
            Self::Timeout => "timeout",
            Self::Driver => "driver",
            Self::Other => "other",
        }
    }
}

/// Bildet einen Fehler auf eine stabile Klasse ab. Nimmt bewusst **keinen**
/// Fehlertext entgegen und gibt **niemals** Rohinhalt zurück.
pub(crate) fn db_error_class(e: &sqlx::Error) -> DbErrorClass {
    match e {
        sqlx::Error::PoolTimedOut | sqlx::Error::Io(_) => DbErrorClass::Timeout,
        sqlx::Error::Database(_) | sqlx::Error::AnyDriverError(_) => DbErrorClass::Driver,
        _ => DbErrorClass::Other,
    }
}

/// Zeile eines fehlgeschlagenen DB-Schreibvorgangs.
///
/// Enthält ausschließlich die Operation, die vorhandene zulässige Kennung
/// und die Fehlerklasse. Bewusst **nicht** enthalten: Treibertext, DSN, SQL,
/// Parameter, Session-ID, Token und Roh-IP.
///
/// `char_id`/`spawn_id`/`item_id` sind serverseitige, bereits kanonisch
/// validierte Kennungen; sie laufen zur Sicherheit durch `reject_field`, damit
/// auch hier keine Zeile entsteht oder ein Feld vorgetäuscht wird.
pub(crate) fn db_error_line(operation: &str, id: &str, class: DbErrorClass) -> String {
    format!(
        "db_error operation={} id={} error_class={}",
        operation,
        crate::security::reject_field(id),
        class.as_str(),
    )
}

#[derive(Debug, Clone)]
pub struct Character {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub level: u32,
    pub exp: i64,
    /// Freie Attributpunkte (docs/Erfahrung_und_Progressionssystem.md §5).
    pub free_attr_points: u32,
    /// Rested-EXP-Pool (docs/Erfahrung_und_Progressionssystem.md §12).
    pub rested_pool: i64,
    /// Epoch-Sekunden des letzten Ausloggens (None = kein Zeitstempel).
    pub logout_at: Option<i64>,
    /// Kanonische Spielerwährung (docs/Player_Persistenz.md §23) — Spalte
    /// `idia`; Content-Loot-Typ 'gold' erhöht diese Währung.
    pub idia: i64,
    /// Persistenz-Revision (docs/Player_Persistenz.md §29): Revisionsnummer
    /// des zuletzt angewendeten Player-Snapshots (Rename-/Superseded-/Quarantäne-
    /// Logik des Spools; Stufe B).
    pub persist_revision: i64,
    pub hp: i32,
    pub char_class: String,
    /// Typsichere Klassenbasis (docs/Klassensystem.md); aus
    /// `char_class` abgeleitet.
    pub class: crate::class::ClassStatus,
    /// Fraktions-Übergangs-Hook (L10-Regel; Fraktions-/Zonensystem folgt).
    pub faction_transition: bool,
    pub armor: i32,
    pub mana: i32,
    pub mana_max: i32,
    // Geladen (echte DB-Spalte); konkrete Rassensystem-Nutzung folgt (§2).
    #[allow(dead_code)]
    pub race: String,
    /// Appearance-Werte (L4); Default „nicht gesetzt" bei
    /// Bestandscharakteren (Spalten-Defaults) — nie erfundene Werte.
    pub appearance: crate::appearance::Appearance,
    pub strength: i32,
    pub dexterity: i32,
    pub intelligence: i32,
    pub constitution: i32,
    pub wisdom: i32,
    pub luck: i32,
    pub endurance: i32,
}

/// Verbindet den Pool und prüft die Verbindung (SELECT 1).
/// Fehlt die Konfiguration, Abbruch mit klarer Meldung (kein Fallback).
pub async fn open_pool(prefix: &str, cfg: &DbConfig) -> Result<Pool<MySql>, String> {
    let mut missing = Vec::new();
    if cfg.host.is_empty() {
        missing.push(format!("{prefix}_HOST"));
    }
    if cfg.user.is_empty() {
        missing.push(format!("{prefix}_USER"));
    }
    if cfg.database.is_empty() {
        missing.push(format!("{prefix}_NAME"));
    }
    if !missing.is_empty() {
        return Err(format!(
            "fehlende {}-DB-Konfiguration: {}",
            prefix,
            missing.join(", ")
        ));
    }
    let pool = sqlx::mysql::MySqlPoolOptions::new()
        .max_connections(10)
        .connect(&cfg.url())
        .await
        .map_err(|e| {
            format!(
                "verbinden (host {}:{}, user {}, db {}): {e}",
                cfg.host, cfg.port, cfg.user, cfg.database
            )
        })?;
    sqlx::query("SELECT 1")
        .execute(&pool)
        .await
        .map_err(|e| format!("DB-Verbindung prüfen: {e}"))?;
    Ok(pool)
}

/// DB-Zeile für `load_character` (32 Spalten; sqlx-Tupel-Limit ist 16,
/// daher strukturbasierte Zeile wie `NpcStateRow`).
#[derive(Debug, Clone)]
struct CharacterRow {
    id: i64,
    name: String,
    level: i32,
    exp: i64,
    free_attr_points: i32,
    rested_pool: i64,
    logout_at: Option<i64>,
    idia: i64,
    persist_revision: i64,
    hp: i32,
    char_class: String,
    faction_transition: i8,
    x: f64,
    y: f64,
    armor: i32,
    mana: i32,
    mana_max: i32,
    race: String,
    strength: i32,
    dexterity: i32,
    intelligence: i32,
    constitution: i32,
    wisdom: i32,
    luck: i32,
    endurance: i32,
    /// Appearance-Spalten der Anlage-Stufe 2 (Migration 035, SMALLINT —
    /// daher `i16`-Dekodierung; sqlx ist typstreng). Der Bestand
    /// (vor 035 angelegte Charaktere) liest als leeres Geschlecht und
    /// Varianten 0 — kein erfundener Wert.
    gender: String,
    appearance_body: i16,
    appearance_face: i16,
    appearance_hair: i16,
    appearance_hair_color: i16,
    appearance_skin: i16,
}

impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for CharacterRow {
    fn from_row(row: &sqlx::mysql::MySqlRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(CharacterRow {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            level: row.try_get("level")?,
            exp: row.try_get("exp")?,
            free_attr_points: row.try_get("free_attr_points")?,
            rested_pool: row.try_get("rested_pool")?,
            logout_at: row.try_get("logout_at")?,
            idia: row.try_get("idia")?,
            persist_revision: row.try_get("persist_revision")?,
            hp: row.try_get("hp")?,
            char_class: row.try_get("char_class")?,
            faction_transition: row.try_get("faction_transition")?,
            x: row.try_get("pos_x")?,
            y: row.try_get("pos_y")?,
            armor: row.try_get("combat_armor")?,
            mana: row.try_get("mana")?,
            mana_max: row.try_get("mana_max")?,
            race: row.try_get("race")?,
            strength: row.try_get("strength")?,
            dexterity: row.try_get("agility")?,
            intelligence: row.try_get("intelligence")?,
            constitution: row.try_get("constitution")?,
            wisdom: row.try_get("wisdom")?,
            luck: row.try_get("luck")?,
            endurance: row.try_get("endurance")?,
            gender: row.try_get("gender")?,
            appearance_body: row.try_get("body")?,
            appearance_face: row.try_get("face")?,
            appearance_hair: row.try_get("hair")?,
            appearance_hair_color: row.try_get("hair_color")?,
            appearance_skin: row.try_get("skin")?,
        })
    }
}

/// Kanonische serverseitige Charakter-ID.
///
/// `char_id` ist laut `docs/Login_Realm_Architektur.md` (Abschnitt 6) eine
/// **serverseitig vergebene positive Datenbank-ID**; das Schema legt sie als
/// `characters.id INT AUTO_INCREMENT PRIMARY KEY` fest (MariaDB `INT`, 32 Bit,
/// signed → 1..=2147483647).
///
/// Akzeptiert wird ausschließlich die kanonische Dezimaldarstellung: nur
/// ASCII-Ziffern, keine Vorzeichen, keine führenden Nullen, kein Whitespace und
/// keine weiteren Zeichen. Dadurch bilden Aliase derselben ID („1", „01",
/// "+1", „ 1") **keine** unterschiedlichen Gate-, World- oder DB-Lookup-Schlüssel:
/// Nicht-kanonische Eingaben werden abgelehnt, kanonische Eingaben liefern
/// genau einen Schlüssel (`value.to_string()`).
///
/// `Err` enthält nur einen statischen Grund ohne die rohe Eingabe, damit die
/// Meldung keine untrusted Daten (Whitespace, Steuertags, Steuerzeichen)
/// weiterreicht.
pub fn parse_character_id(raw: &str) -> Result<i32, &'static str> {
    if raw.is_empty() {
        return Err("empty");
    }
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err("not-canonical");
    }
    if raw.len() > 1 && raw.starts_with('0') {
        return Err("not-canonical");
    }
    let value: i32 = raw.parse().map_err(|_| "out-of-range")?;
    if value <= 0 {
        return Err("not-positive");
    }
    Ok(value)
}

/// Lädt einen Charakter **ausschließlich lesend** und ausschließlich bei
/// nachgewiesener Ownership: `char_id` muss der mit dem Handoff
/// authentifizierten `account_id` gehören (`characters.account_id`).
///
/// * Treffer: der vorhandene Character wird zurückgegeben.
/// * Kein Treffer: `Ok(None)` — der Aufrufer lehnt fail-closed ab.
/// * Datenbankfehler: `Err` — vom Aufrufer getrennt davon fail-closed behandelt.
///
/// Die Funktion führt **keinen Schreibzugriff** aus. Ein Charakter wird nicht
/// angelegt: Character-Erstellung ist ein separater, authentifizierter Ablauf
/// und nicht Teil des Realm-Einstiegs (`docs/Login_Realm_Architektur.md`
/// Abschnitte 6 und 16, `docs/Charaktererstellung_und_Charakterdarstellung.md`).
pub async fn load_character(
    pool: &Pool<MySql>,
    account_id: u32,
    char_id: i32,
) -> Result<Option<Character>, String> {
    let row: Option<CharacterRow> = sqlx::query_as::<_, CharacterRow>(
        "SELECT id, name, level, exp, free_attr_points, rested_pool, logout_at, idia, persist_revision, hp, char_class, faction_transition, pos_x, pos_y, combat_armor, \
         mana, mana_max, race, strength, agility, intelligence, constitution, wisdom, luck, \
         endurance, gender, body, face, hair, hair_color, skin \
         FROM characters WHERE id = ? AND account_id = ?",
    )
    .bind(char_id)
    .bind(account_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Charakter laden: {e}"))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let class = crate::class::ClassStatus::from_db_name(&row.char_class);
    Ok(Some(Character {
        id: row.id.to_string(),
        name: row.name,
        x: row.x,
        y: row.y,
        level: row.level.max(0) as u32,
        exp: row.exp.max(0),
        free_attr_points: row.free_attr_points.max(0) as u32,
        rested_pool: row.rested_pool.max(0),
        logout_at: row.logout_at,
        idia: row.idia.max(0),
        persist_revision: row.persist_revision,
        hp: row.hp,
        char_class: row.char_class,
        class,
        faction_transition: row.faction_transition != 0,
        armor: row.armor,
        mana: row.mana,
        mana_max: row.mana_max.max(row.mana),
        race: row.race,
        strength: row.strength.max(1),
        dexterity: row.dexterity.max(1),
        intelligence: row.intelligence.max(1),
        constitution: row.constitution.max(1),
        wisdom: row.wisdom.max(1),
        luck: row.luck.max(1),
        endurance: row.endurance.max(1),
        appearance: crate::appearance::from_db(
            row.gender,
            row.appearance_body as i64,
            row.appearance_face as i64,
            row.appearance_hair as i64,
            row.appearance_hair_color as i64,
            row.appearance_skin as i64,
        ),
    }))
}

/// Minimal selection view, read only, in this realm's own database.
/// Stufe 2 (L4) erweitert additiv: realmlokaler Nachname des Accounts
/// (`account_surnames`, Migration 035; `null` ohne Eintrag) und die
/// Appearance des Charakters — docs Abschnitt „Umsetzung … (L4)".
#[derive(Debug, serde::Serialize)]
pub struct CharacterSelection {
    pub id: String,
    pub name: String,
    pub surname: Option<String>,
    pub appearance: crate::appearance::Appearance,
}

/// Zeile der Auswahlliste (`list_characters`): id, Name, Nachname
/// (LEFT JOIN — `None` ohne Eintrag) und die sechs Appearance-Spalten
/// (L4: Geschlecht + fünf Varianten als SMALLINT/`i16`).
type SelectionRow = (i64, String, Option<String>, String, i16, i16, i16, i16, i16);

pub async fn list_characters(
    pool: &Pool<MySql>,
    account_id: u32,
) -> Result<Vec<CharacterSelection>, sqlx::Error> {
    // Ein LEFT JOIN: Character ohne Nachname-Eintrag antwortet mit
    // `"surname": null` — die Liste schlägt nie am fehlenden Satz fehl.
    let rows: Vec<SelectionRow> = sqlx::query_as(
        "SELECT c.id, c.name, s.surname, c.gender, c.body, c.face, c.hair, c.hair_color, c.skin \
         FROM characters c \
         LEFT JOIN account_surnames s ON s.account_id = c.account_id \
         WHERE c.account_id = ? ORDER BY c.name, c.id",
    )
    .bind(account_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, name, surname, gender, body, face, hair, hair_color, skin)| CharacterSelection {
                id: id.to_string(),
                name,
                surname,
                appearance: crate::appearance::from_db(
                    gender,
                    body as i64,
                    face as i64,
                    hair as i64,
                    hair_color as i64,
                    skin as i64,
                ),
            },
        )
        .collect())
}

// ===== Nachname (Migration 035, docs Abschnitt „Umsetzung … (L4)") =====
// Ein Satz je Account, einmalig. Die Einmaligkeit trägt der Primär-
// schlüssel — kein zweiter Schreibpfad, kein Update, kein Löschen.

/// Fehler der Nachname-Setzung: `AlreadySet` ist eine fachliche
/// Ablehnung (bestehender Satz), `Unavailable` die Treiberklasse.
pub(crate) enum SetSurnameError {
    AlreadySet,
    Unavailable,
}

/// Setzt den Nachnamen des Accounts (sessiongeprüfter Aufrufer in
/// `health.rs`); ein zweites Setzen antwortet `AlreadySet`.
pub(crate) async fn set_account_surname(
    pool: &Pool<MySql>,
    account_id: u32,
    surname: &str,
) -> Result<(), SetSurnameError> {
    use SetSurnameError::*;
    let result = sqlx::query("INSERT INTO account_surnames (account_id, surname) VALUES (?, ?)")
        .bind(i64::from(account_id))
        .bind(surname)
        .execute(pool)
        .await;
    match result {
        Ok(_) => Ok(()),
        Err(e) => {
            if is_duplicate_key(&e) {
                return Err(AlreadySet);
            }
            log::error!(
                "{}",
                db_error_line(
                    "set_account_surname",
                    &account_id.to_string(),
                    db_error_class(&e)
                )
            );
            Err(Unavailable)
        }
    }
}

// ===== Start-Kits der Charakteranlage (Migration 035, docs L4) =====
// Content-Schicht je Realm analog Händlerkatalog/Trainerrollen: welche
// Rasse welche Starter-Gegenstände erhält, pflegt der Content-Betrieb.
// Kein Seed; leere Tabelle heißt: die Anlage vergibt nichts (Festlegung
// (d)/(j) bleiben inhaltlich wirksam).

/// Überführt geladene Zeilen in die RAM-Kopie, überspringt unbrauchbare
/// Sätze (Menge < 1) und protokolliert sie — dieselbe Fail-soft-Haltung
/// wie beim Händlerangebot. Reine Abbildung ohne DB-Zugriff; die
/// deterministische Reihenfolge (nach `item_id`) kommt aus dem ORDER BY
/// des Loaders und bleibt in den Listen erhalten.
pub fn start_kits_from_rows(rows: Vec<(String, String, String, i64)>) -> crate::world::StartKits {
    let mut kits: crate::world::StartKits = crate::world::StartKits::new();
    for (race, class, item_id, quantity) in rows {
        if quantity < 1 {
            log::warn!("Start-Kit-Zeile ohne gültige Menge übersprungen");
            continue;
        }
        kits.entry((race, class))
            .or_default()
            .push(crate::world::StartKitEntry { item_id, quantity });
    }
    kits
}

/// Lädt die Start-Kits in die RAM-Kopie (`world.start_kits`).
pub async fn load_start_kits(pool: &Pool<MySql>) -> Result<crate::world::StartKits, String> {
    let rows: Vec<(String, String, String, i32)> = sqlx::query_as(
        "SELECT race, class, item_id, quantity FROM character_start_kits \
         ORDER BY race, class, item_id",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Start-Kits laden: {e}"))?;
    Ok(start_kits_from_rows(
        rows.into_iter()
            .map(|(r, c, i, q)| (r, c, i, q as i64))
            .collect(),
    ))
}

/// Fehlerklassen der Charakteranlage (`POST /characters`, Stufe 2 seit
/// L4: Appearance geschrieben, Kit-Vergabe möglich — ohne Kit-Zeilen
/// unverändert „ohne Gegenstände"). Regelstelle ist
/// `docs/Charaktererstellung_und_Charakterdarstellung.md`, Abschnitt
/// „Festlegungen zur Charakteranlage (Entscheidungen a–j)" mit
/// „Umsetzung Charaktererstellung Stufe 2 (L4)".
pub(crate) enum CreateCharacterError {
    /// Name bereits vergeben — entweder Vorprüfung oder Indexkonflikt auf
    /// `idx_char_name`; beide werden fachlich identisch beantwortet. Die
    /// Transaktion wurde ohne Commit verworfen: kein halb angelegter
    /// Charakter, keine Rückstände.
    NameTaken,
    /// Realm-Datenbank nicht erreichbar oder Anlage fehlgeschlagen; es
    /// wurde nichts geschrieben.
    Unavailable,
}

/// ER_DUP_ENTRY (1062): der UNIQUE-Index `idx_char_name` hat entschieden —
/// ein zweiter gleichzeitiger Wunsch desselben Namens. Antwort wie die
/// Vorprüfung (`name taken`), nie als 500.
///
/// Die Zahlenentscheidung selbst liegt in `number_is_duplicate_key` und ist
/// dort direkt geprüft. Die Downcast-Kette (sqlx-Fehler →
/// `MySqlDatabaseError`) bleibt Produktionszweig und ist weiterhin ohne
/// Testabdeckung — nach T-1 ein dokumentierter Zustand statt einer
/// unbemerkten Lücke, bis eine Live-DB-Prüfung möglich ist.
fn is_duplicate_key(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|d| d.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>())
        .is_some_and(|m| number_is_duplicate_key(m.number()))
}

/// Reine Zahlenprüfung der Fehlerklassifizierung: genau die
/// MySQL-Fehlernummer 1062 (ER_DUP_ENTRY) ist ein Namenskonflikt, jede
/// andere Nummer nicht. Ohne sqlx-Fehlertypen prüfbar; die Delegation von
/// `is_duplicate_key` hierher ist verhaltensneutral.
fn number_is_duplicate_key(number: u16) -> bool {
    number == 1062
}

/// Legt genau einen Charakter in EINER Transaktion an (Regelstelle
/// Entscheidungen a und b, Regel 8b): der Name wird VOR der Transaktion
/// gegen dieselbe Realm-Datenbank geprüft; der UNIQUE-Index `idx_char_name`
/// (Migration 001) bleibt die letzte Durchsetzung. Die Transaktion enthält
/// neben dem Abschluss genau drei Statements: INSERT über `account_id`,
/// `name`, `race` und `char_class` (positive Auto-Increment-ID, kanonischer
/// Rassenwert, Startklasse `Adventurer`); die sieben Grundattribute über die
/// bestehende Attributschreibfunktion `write_attributes`
/// (`race_definitions.dexterity` → `characters.agility`, die Zuordnung
/// besitzt bereits der Lesepfad); nach Beschluss 5a INSERT genau einer
/// `skills`-Zeile mit ausdrücklich geschriebenem `lvl` 1 und `skill_id` aus
/// der Konfiguration (`CombatCfg.weapon_skill_id`). Die 17 nicht
/// geschriebenen `characters`-Spalten behalten ihren DB-Default
/// (Feld-zu-Quelle-Tabelle; `guild_id` und `logout_at` implizit NULL).
/// Keine Gegenstände, keine Fähigkeiten, keine Questzustände, keine
/// Abklingzeiten. Kein World-Zugriff: die Aufruferin hält beim Aufruf keine
/// World-Sperre — es gibt keine DB-I/O unter World-Sperre. Jeder Fehlerpfad
/// verwirft die Transaktion uncommittet: Charakter, Attribute und
/// skills-Zeile verschwinden gemeinsam, kein halb angelegter Charakter.
// Der Anlage-Statement braucht Konto, Name, Rasse, Startwerte, Waffen-Skill
// (Konfiguration) und die L4-Anteile (Appearance, Kit-Plan); Aufsplitten
// verschleierte die eine Transaktion.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_character(
    pool: &Pool<MySql>,
    account_id: u32,
    name: &str,
    race: &str,
    attrs: &crate::attributes::Attributes,
    weapon_skill_id: &str,
    appearance: &crate::appearance::Appearance,
    grants: &[(String, i64)],
) -> Result<u64, CreateCharacterError> {
    use CreateCharacterError::*;
    // Vorprüfung AUSSERHALB der Transaktion gegen dieselbe Realm-Datenbank.
    // Die Groß-/Kleinschreibung Gleichgültigkeit trägt die Kollation der
    // Spalte (Abschnitt „Voraussetzung der Kollation"), nicht dieser Pfad.
    let existing: Option<(i32,)> =
        sqlx::query_as("SELECT id FROM characters WHERE name = ? LIMIT 1")
            .bind(name)
            .fetch_optional(pool)
            .await
            .map_err(|e| {
                log::error!(
                    "{}",
                    db_error_line(
                        "create_character_precheck",
                        &account_id.to_string(),
                        db_error_class(&e)
                    )
                );
                Unavailable
            })?;
    if existing.is_some() {
        return Err(NameTaken);
    }
    let mut tx = pool.begin().await.map_err(|e| {
        log::error!(
            "{}",
            db_error_line(
                "create_character_begin",
                &account_id.to_string(),
                db_error_class(&e)
            )
        );
        Unavailable
    })?;
    let result = sqlx::query(
        "INSERT INTO characters (account_id, name, race, char_class, gender, body, face, hair, hair_color, skin) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(i64::from(account_id))
    .bind(name)
    .bind(race)
    .bind(crate::class::ClassStatus::Adventurer.canonical_db_name())
    // Appearance (L4): die geprüften Client-Werte werden ausdrücklich
    // geschrieben (nicht dem Spalten-Default überlassen); ohne
    // Anlage-Objekt kommt der Default-Satz („nicht gesetzt") durch.
    .bind(&appearance.gender)
    .bind(appearance.body as i16)
    .bind(appearance.face as i16)
    .bind(appearance.hair as i16)
    .bind(appearance.hair_color as i16)
    .bind(appearance.skin as i16)
    .execute(&mut *tx)
    .await;
    // Indexkonflikt wird vor jeder weiteren Zeile der Transaktion behandelt:
    // return verwirft tx ohne Commit — keine Rückstände, kein 500-Fehler.
    let id = match result {
        Ok(r) => r.last_insert_id(),
        Err(e) => {
            if is_duplicate_key(&e) {
                return Err(NameTaken);
            }
            log::error!(
                "{}",
                db_error_line(
                    "create_character_insert",
                    &account_id.to_string(),
                    db_error_class(&e)
                )
            );
            return Err(Unavailable);
        }
    };
    if id == 0 {
        // Positive DB-ID ist Voraussetzung; ohne sie wird nicht committet.
        return Err(Unavailable);
    }
    if let Err(e) = write_attributes(&mut tx, &id.to_string(), attrs).await {
        // write_attributes verschluckt den Treibertext in sein String-Fehler-
        // bild; loggbarmachbar ist nur die stabile Klasse (B3-Vertrag).
        let _ = e;
        log::error!(
            "{}",
            db_error_line(
                "create_character_attributes",
                &id.to_string(),
                DbErrorClass::Other
            )
        );
        return Err(Unavailable);
    }
    // Beschluss 5a (Regel 8b): genau eine skills-Zeile in derselben
    // Transaktion. Der Startwert lvl wird ausdrücklich geschrieben (1),
    // statt ihn dem Spalten-Default zu überlassen; skill_id stammt aus der
    // Konfiguration (CombatCfg.weapon_skill_id), übergeben vom Anlagehandler.
    // Schlägt dieses Statement fehl, verwirft der Rückweg die Transaktion
    // ohne Commit: Charakter, Attribute und skills-Zeile verschwinden
    // gemeinsam, keine Rückstände.
    if let Err(e) = sqlx::query("INSERT INTO skills (char_id, skill_id, lvl) VALUES (?, ?, ?)")
        .bind(id.to_string())
        .bind(weapon_skill_id)
        .bind(1i32)
        .execute(&mut *tx)
        .await
    {
        log::error!(
            "{}",
            db_error_line(
                "create_character_skill",
                &id.to_string(),
                db_error_class(&e)
            )
        );
        return Err(Unavailable);
    }
    // Start-Kit-Vergabe (L4, docs Abschnitt „Umsetzung … (L4)"): je
    // Stapel genau eine Instanz über denselben Transaktions-Schreibpfad
    // wie das Inventarspeichern (`write_item_instance`, inklusive
    // Modifikatoren-Zeile) + lückenlose Slotvergabe `0…`. Die Liste ist
    // der fertig geplante Plan aus `health.rs::plan_kit_grants`
    // (Stapelung, Fail-soft und Kapazität sind dort entschieden) — leer
    // heißt: Anlage verhält sich exakt wie vor L4. Ein Fehler hier
    // verwirft alles ohne Commit: kein halb angelegter Charakter.
    for (slot, (item_id, count)) in grants.iter().enumerate() {
        let instance = crate::item::ItemInstance {
            item_uuid: crate::inventory::new_uuid(),
            item_id: item_id.clone(),
            count: *count,
            durability_current: None,
            durability_max: None,
            binding: crate::item::BindingState::Tradeable,
            creator_id: None,
            modifiers: crate::item::ItemModifiers::default(),
        };
        if let Err(e) = write_item_instance(&mut tx, &instance).await {
            let _ = e;
            log::error!(
                "{}",
                db_error_line(
                    "create_character_kit_instance",
                    &id.to_string(),
                    DbErrorClass::Other
                )
            );
            return Err(Unavailable);
        }
        if let Err(e) = sqlx::query(
            "INSERT INTO character_inventory (char_id, slot, item_uuid) VALUES (?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(slot as i64)
        .bind(&instance.item_uuid)
        .execute(&mut *tx)
        .await
        {
            log::error!(
                "{}",
                db_error_line(
                    "create_character_kit_slot",
                    &id.to_string(),
                    db_error_class(&e)
                )
            );
            return Err(Unavailable);
        }
    }
    tx.commit().await.map_err(|e| {
        log::error!(
            "{}",
            db_error_line(
                "create_character_commit",
                &id.to_string(),
                db_error_class(&e)
            )
        );
        Unavailable
    })?;
    Ok(id)
}

/// Level des Waffen-/Kampfskills (docs/Kampfsystem.md §4). Grundsätzlich
/// verfügbare Skills starten bei 1; kein Eintrag = 1.
pub async fn load_weapon_skill(pool: &Pool<MySql>, char_id: &str, skill_id: &str) -> u32 {
    let lvl: Option<i32> =
        sqlx::query_scalar("SELECT lvl FROM skills WHERE char_id = ? AND skill_id = ?")
            .bind(char_id)
            .bind(skill_id)
            .fetch_optional(pool)
            .await
            .unwrap_or(None);
    lvl.filter(|l| *l > 1).unwrap_or(1) as u32
}

/// Speichert die Position (Fehler nur loggen — kein Kick, wie bisher).
pub async fn save_position(pool: &Pool<MySql>, char_id: &str, x: f64, y: f64) {
    if let Err(e) = sqlx::query("UPDATE characters SET pos_x = ?, pos_y = ? WHERE id = ?")
        .bind(x)
        .bind(y)
        .bind(char_id)
        .execute(pool)
        .await
    {
        log::error!(
            "{}",
            db_error_line("save_position", char_id, db_error_class(&e))
        );
    }
}

/// Interne Transaktionshilfe: Position in eine laufende sqlx-/MariaDB-
/// Transaktion schreiben. Spiegel-Baustein zu `write_progression`/
/// `write_idia`/`write_inventory`/`write_quest_state`, damit der zentrale
/// Player-Persistenzpfad (docs/Player_Persistenz.md §15) die Position
/// zusammen mit den anderen dirty Komponenten in EINEM Transaktionskontext
/// schreiben kann. Der bisherige Einzelaufrufer `save_position` bleibt
/// unverändert bestehen.
pub(crate) async fn write_position(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    x: f64,
    y: f64,
) -> Result<(), String> {
    sqlx::query("UPDATE characters SET pos_x = ?, pos_y = ? WHERE id = ?")
        .bind(x)
        .bind(y)
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("savePosition {char_id}: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: Progressionsstand in eine laufende sqlx-/
/// MariaDB-Transaktion schreiben (docs/Erfahrung_und_Progressionssystem.md
/// §§4/7/12). Wird vom bisherigen Einzel-Save (`save_progression`) und vom
/// atomaren Questabschluss genutzt (Quest V1.2a.2, docs/Quest-System.md
/// §27.26 „atomare/transaktionale Sicherheitsgrenze").
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write_progression(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    level: u32,
    exp: i64,
    free_attr_points: u32,
    rested_pool: i64,
    logout_at: Option<i64>,
) -> Result<(), String> {
    write_progression_fields(tx, char_id, level, exp, free_attr_points, rested_pool).await?;
    sqlx::query("UPDATE characters SET logout_at = ? WHERE id = ?")
        .bind(logout_at)
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveProgression {char_id} (logout_at): {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: Progressionsstand OHNE `logout_at` in eine
/// laufende Transaktion schreiben (level/exp/free_attr_points/rested_pool).
/// Der Spool-Drain der Stufe B nutzt diesen Baustein statt `write_progression`,
/// damit angewendete Snapshots den (ausschließlich vom finalen Disconnect-
/// Save gesetzten) Logout-Zeitpunkt NIE überschreiben (docs/Player_Persistenz.md
/// §23/§30: logout_at gehört nicht in den Snapshot).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write_progression_fields(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    level: u32,
    exp: i64,
    free_attr_points: u32,
    rested_pool: i64,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE characters SET level = ?, exp = ?, free_attr_points = ?, rested_pool = ? \
         WHERE id = ?",
    )
    .bind(level as i32)
    .bind(exp)
    .bind(free_attr_points as i32)
    .bind(rested_pool)
    .bind(char_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("saveProgression {char_id}: {e}"))?;
    Ok(())
}

/// Speichert den kompletten Progressionsstand (docs/Erfahrung_und_
/// Progressionssystem.md §§4/7/12): Level, EXP, freie Attributpunkte,
/// Rested-Pool und optional den Logout-Zeitpunkt (Epoch-Sekunden).
/// `logout_at=None` setzt die Spalte auf NULL (nach der Rested-Berechnung
/// beim Login).
///
/// **Atomar:** Rested-Pool und `logout_at` werden in EINER Transaktion
/// geschrieben (docs/Login_Realm_Architektur.md, „Offline-Abrechnung
/// unmittelbar vor dem Commit"). Schlägt ein Teilschritt fehl, wird die
/// Transaktion verworfen — es entsteht **kein** Teilwrite.
///
/// **Zielzeile:** Vor dem ersten Write wird die Charakterzeile innerhalb
/// derselben Transaktion per `SELECT … FOR UPDATE` validiert und gesperrt.
/// Das unterscheidet „Zeile fehlt" eindeutig von „Wert war bereits gleich":
/// eine vorhandene Zeile liefert genau einen Datensatz, unabhängig davon, ob
/// die folgenden UPDATEs etwas ändern — anders als `rows_affected`, dessen
/// Bedeutung vom Treiber-Capability `FOUND_ROWS` abhinge. Die InnoDB-Sperre
/// (MariaDB-Standard; die Migration setzt keine Engine explizit) verhindert
/// zudem, dass die Zeile zwischen Prüfung und Write verschwindet.
/// Das Prädikat enthält `account_id`: eine Zeile, die einem anderen Account
/// gehört, gilt als nicht vorhanden — die Ownership-Bindung bleibt damit auch
/// zum Abrechnungszeitpunkt erhalten.
///
/// Fehler werden an den Aufrufer zurückgegeben: der Login-Pfad entscheidet
/// fail-closed, ob der Einstieg committet wird; ein stillschweigend
/// verschluckter Fehler würde einen RAM-Stand fortschreiben, den die DB nicht
/// kennt.
#[allow(clippy::too_many_arguments)]
pub async fn save_progression(
    pool: &Pool<MySql>,
    char_id: &str,
    account_id: u32,
    level: u32,
    exp: i64,
    free_attr_points: u32,
    rested_pool: i64,
    logout_at: Option<i64>,
) -> Result<(), String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("saveProgression {char_id} (Transaktion beginnen): {e}"))?;
    let owner: Option<i32> = sqlx::query_scalar(
        "SELECT account_id FROM characters WHERE id = ? AND account_id = ? FOR UPDATE",
    )
    .bind(char_id)
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("saveProgression {char_id} (Zielzeile prüfen): {e}"))?;
    if owner.is_none() {
        // Kein erfolgreicher Settlement-Rückgabewert: `tx` wird ohne Commit
        // verworfen, es gab keinen vorherigen Write in dieser Transaktion.
        return Err(format!(
            "saveProgression {char_id}: Zielzeile fehlt oder gehört nicht zu diesem Account"
        ));
    }
    write_progression(
        &mut tx,
        char_id,
        level,
        exp,
        free_attr_points,
        rested_pool,
        logout_at,
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| format!("saveProgression {char_id} (Commit): {e}"))
}

/// Schreibt `logout_at` direkt (finaler Disconnect-Save, docs/
/// Player_Persistenz.md §23): Der Logout-Zeitpunkt ist NICHT Teil des
/// vollständigen Snapshots/Drains (sonst würde ein später angewendeter
/// Batch ihn überschreiben). Fehler nur loggen (wie save_position).
pub(crate) async fn write_logout_at(
    pool: &Pool<MySql>,
    char_id: &str,
    logout_at: i64,
) -> Result<(), String> {
    sqlx::query("UPDATE characters SET logout_at = ? WHERE id = ?")
        .bind(logout_at)
        .bind(char_id)
        .execute(pool)
        .await
        .map_err(|e| format!("saveLogoutAt {char_id}: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: Geldstand (idia) in eine laufende Transaktion
/// schreiben. Wird vom bisherigen Einzel-Save (`save_idia`) und vom
/// Spool-Drain der Stufe B (docs/Player_Persistenz.md §30) genutzt.
pub(crate) async fn write_idia(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    idia: i64,
) -> Result<(), String> {
    sqlx::query("UPDATE characters SET idia = ? WHERE id = ?")
        .bind(idia)
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveIdia {char_id}: {e}"))?;
    Ok(())
}

/// Speichert den Geldstand (idia; Fehler nur loggen — kein Crash).
pub async fn save_idia(pool: &Pool<MySql>, char_id: &str, idia: i64) {
    // Die Fehlerklasse von `begin` und `commit` ergibt sich aus der
    // Operation selbst; der konkrete Fehlerwert wird bewusst nicht
    // ausgewertet, weil daraus kein stabiler, treibertextfreier Zusatz
    // zu gewinnen wäre.
    let mut tx = match pool.begin().await {
        Ok(tx) => tx,
        Err(_) => {
            log::error!(
                "{}",
                db_error_line("save_idia_begin", char_id, DbErrorClass::Begin)
            );
            return;
        }
    };
    if write_idia(&mut tx, char_id, idia).await.is_err() {
        // `write_idia` liefert bewusst `Result<(), String>` (kein
        // `sqlx::Error`), weil der Spool-Drain sie mitnutzt. Der String wird
        // hier nicht ausgegeben; die Klasse folgt aus der Operation.
        log::error!(
            "{}",
            db_error_line("save_idia_write", char_id, DbErrorClass::Driver)
        );
        return;
    }
    if tx.commit().await.is_err() {
        log::error!(
            "{}",
            db_error_line("save_idia_commit", char_id, DbErrorClass::Commit)
        );
    }
}

/// Interne Transaktionshilfe: aktuelle HP/Mana in eine laufende Transaktion
/// schreiben (docs/Player_Persistenz.md §23, Stufe B Full Snapshot).
pub(crate) async fn write_resources(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    hp: i32,
    mana: i32,
) -> Result<(), String> {
    sqlx::query("UPDATE characters SET hp = ?, mana = ? WHERE id = ?")
        .bind(hp)
        .bind(mana)
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveResources {char_id}: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: die sieben Grundattribute in eine laufende
/// Transaktion schreiben (docs/Attribute_und_Regeneration.md §11).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write_attributes(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    attrs: &crate::attributes::Attributes,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE characters SET strength = ?, agility = ?, intelligence = ?, \
         constitution = ?, wisdom = ?, luck = ?, endurance = ? WHERE id = ?",
    )
    .bind(attrs.strength)
    .bind(attrs.dexterity)
    .bind(attrs.intelligence)
    .bind(attrs.constitution)
    .bind(attrs.wisdom)
    .bind(attrs.luck)
    .bind(attrs.endurance)
    .bind(char_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("saveAttributes {char_id}: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: permanente Klassenwahl + Fraktions-Übergang
/// in eine laufende Transaktion schreiben (docs/Klassensystem.md).
pub(crate) async fn write_character_class(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    class: crate::class::ClassStatus,
    faction_transition: bool,
) -> Result<(), String> {
    sqlx::query("UPDATE characters SET char_class = ?, faction_transition = ? WHERE id = ?")
        .bind(class.canonical_db_name())
        .bind(faction_transition)
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveCharacterClass {char_id}: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: Level des Waffen-/Kampfskills (skills-Tabelle,
/// docs/Kampfsystem.md §4) in eine laufende Transaktion schreiben.
pub(crate) async fn write_weapon_skill(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    weapon_skill_id: &str,
    lvl: u32,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO skills (char_id, skill_id, lvl) VALUES (?, ?, ?) \
         ON DUPLICATE KEY UPDATE lvl = VALUES(lvl)",
    )
    .bind(char_id)
    .bind(weapon_skill_id)
    .bind(lvl as i32)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("saveWeaponSkill {char_id}: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: gelernte Fähigkeiten als VOLLERSATZ in eine
/// laufende Transaktion schreiben (character_abilities, docs/Ability-System.md
/// §9). Delete + Insert in derselben Transaktion — abwesende Fähigkeiten
/// gelten als nicht gelernt.
pub(crate) async fn write_character_abilities(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    abilities: &[String],
) -> Result<(), String> {
    sqlx::query("DELETE FROM character_abilities WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveAbilities {char_id} (delete): {e}"))?;
    for ability_id in abilities {
        sqlx::query("INSERT INTO character_abilities (char_id, ability_id) VALUES (?, ?)")
            .bind(char_id)
            .bind(ability_id)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("saveAbilities {char_id} (insert {ability_id}): {e}"))?;
    }
    Ok(())
}

/// `P-18`: Persistierte Ablaufzeitpunkte der laufenden Ability-Cooldowns in
/// einer laufenden Transaktion **vollständig ersetzen** (docs §23).
///
/// Modell wie `write_character_abilities`: der Bestand des Charakters wird
/// gelöscht und die Map neu geschrieben. Eine bewusst leere Map entfernt
/// damit zuvor gespeicherte Cooldowns, sodass sie beim nächsten Laden nicht
/// wieder erscheinen. Fehler bleiben hart: der Drain bricht ab, das alte
/// Batch bleibt liegen.
pub(crate) async fn write_character_cooldowns(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    cooldowns: &std::collections::BTreeMap<String, i64>,
) -> Result<(), String> {
    sqlx::query("DELETE FROM character_cooldowns WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveCooldowns {char_id} (delete): {e}"))?;
    for (ability_id, ready_at_ms) in cooldowns {
        sqlx::query(
            "INSERT INTO character_cooldowns (char_id, ability_id, ready_at_ms) VALUES (?, ?, ?)",
        )
        .bind(char_id)
        .bind(ability_id)
        .bind(*ready_at_ms)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("saveCooldowns {char_id} (insert {ability_id}): {e}"))?;
    }
    Ok(())
}

/// Interne Transaktionshilfe: persistierte Persistenz-Revision eines
/// Charakters in einer laufenden Transaktion setzen (docs §29).
pub(crate) async fn write_persist_revision(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    revision: i64,
) -> Result<(), String> {
    sqlx::query("UPDATE characters SET persist_revision = ? WHERE id = ?")
        .bind(revision)
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("writePersistRevision {char_id}: {e}"))?;
    Ok(())
}

/// Pair revisions are read and locked inside the SAME transaction as the
/// transfer. A pool-level pre-read is not a trade commit guard.
pub(crate) async fn lock_persist_revision(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
) -> Result<Option<i64>, String> {
    sqlx::query_scalar("SELECT persist_revision FROM characters WHERE id = ? FOR UPDATE")
        .bind(char_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| format!("trade revision lock: {e}"))
}

pub(crate) async fn load_trade_commit_proof(
    tx: &mut sqlx::Transaction<'_, MySql>,
    commit_id: &str,
) -> Result<Option<String>, String> {
    sqlx::query_scalar(
        "SELECT artifact_json FROM character_trade_commits WHERE commit_id = ? FOR UPDATE",
    )
    .bind(commit_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("trade proof read: {e}"))
}

pub(crate) async fn write_trade_commit_proof(
    tx: &mut sqlx::Transaction<'_, MySql>,
    trade: &crate::persist::TradeArtifact,
) -> Result<(), String> {
    // INSERT only, never overwrite an existing identity with a different trade.
    sqlx::query("INSERT INTO character_trade_commits (commit_id, artifact_json) VALUES (?, ?)")
        .bind(&trade.commit_id)
        .bind(trade.commit_payload()?)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("trade proof write: {e}"))?;
    Ok(())
}

/// Global placement validation includes buffer and all characters. Newly
/// acquired unsaved RAM items may have no DB placement yet; existing placements
/// must belong exactly to the witnessed source, never to a third character.
pub(crate) async fn validate_trade_placements(
    tx: &mut sqlx::Transaction<'_, MySql>,
    trade: &crate::persist::TradeArtifact,
) -> Result<bool, String> {
    let mut before = std::collections::BTreeMap::new();
    for c in &trade.characters {
        for it in crate::persist::persistent_instances(&c.before_inventory) {
            if before
                .insert(it.item_uuid.clone(), c.snapshot.player_id.clone())
                .is_some()
            {
                return Ok(false);
            }
        }
    }
    let mut uuids: std::collections::BTreeSet<String> = before.keys().cloned().collect();
    for c in &trade.characters {
        uuids.extend(c.snapshot.inventory.persistent_uuids());
    }
    for t in &trade.transfers {
        uuids.insert(t.moved.item_uuid.clone());
    }
    for uuid in &uuids {
        let mut refs = Vec::new();
        for table in [
            "character_inventory",
            "bag_slots",
            "character_equipment",
            "inventory_buffer",
        ] {
            let rows: Vec<i32> = sqlx::query_scalar(&format!(
                "SELECT char_id FROM {table} WHERE item_uuid = ? FOR UPDATE"
            ))
            .bind(uuid)
            .fetch_all(&mut **tx)
            .await
            .map_err(|e| format!("trade placements: {e}"))?;
            for owner in rows {
                refs.push((owner.to_string(), table == "inventory_buffer"));
            }
        }
        if !trade_placement_refs_valid(before.get(uuid).map(String::as_str), &refs) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn trade_placement_refs_valid(expected: Option<&str>, refs: &[(String, bool)]) -> bool {
    refs.len() <= 1
        && refs
            .iter()
            .all(|(owner, buffer)| !buffer && Some(owner.as_str()) == expected)
}

/// Ownership transfer is NOT Sold. Remove old obligations for continuing UUIDs
/// globally, including obligations retained by a previous owner. A genuinely
/// retired UUID remains governed by the recipient's Merged obligation.
pub(crate) async fn clear_transferred_lifecycle(
    tx: &mut sqlx::Transaction<'_, MySql>,
    trade: &crate::persist::TradeArtifact,
) -> Result<(), String> {
    for t in &trade.transfers {
        sqlx::query("DELETE FROM item_instance_finalizations WHERE item_uuid = ?")
            .bind(&t.moved.item_uuid)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("trade lifecycle transfer: {e}"))?;
    }
    Ok(())
}

/// Persistierte Persistenz-Revision eines Charakters lesen
/// (docs/Player_Persistenz.md §29). `None` = kein Charakter-Datensatz
/// (der Drain quarantäniert solche Batches, statt den Drain zu blockieren).
pub(crate) async fn load_persist_revision(
    pool: &Pool<MySql>,
    char_id: &str,
) -> Result<Option<i64>, String> {
    sqlx::query_scalar("SELECT persist_revision FROM characters WHERE id = ?")
        .bind(char_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("persist_revision lesen {char_id}: {e}"))
}

/// Content-Definition eines Monsters (monster_definitions, Migration 009).
#[derive(Debug, Clone)]
pub struct NpcDefRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub attackable: bool,
    pub aggressive: bool,
    pub aggro_range: f64,
    pub attack_range: f64,
    pub attack_duration_ms: i64,
    pub weapon_damage: i32,
    pub weapon_skill: i64,
    pub armor: i32,
    pub max_hp: i32,
    pub move_speed: f64,
    pub respawn_ms: Option<i64>,
    pub faction: Option<String>,
    #[allow(dead_code)]
    pub exp_reward: i64,
    /// Gegnerlevel der Definition (docs/Erfahrung_und_Progressionssystem.md
    /// §7: Leveldifferenz-Multiplikator beim Kill).
    pub level: u32,
    pub loot_table_id: Option<i64>,
}

/// DB-Zeile für `load_npc_definitions` (17 Spalten; sqlx-Tupel-Limit ist 16,
/// daher strukturbasierte Zeile wie `CharacterRow`).
#[derive(Debug, Clone)]
struct NpcDefSqlRow {
    id: String,
    name: String,
    kind: String,
    attackable: bool,
    aggressive: bool,
    aggro_range: f64,
    attack_range: f64,
    attack_duration_ms: i64,
    weapon_damage: i32,
    weapon_skill: i64,
    armor: i32,
    max_hp: i32,
    move_speed: f64,
    respawn_ms: Option<i64>,
    faction: Option<String>,
    exp_reward: i64,
    level: i32,
    loot_table_id: Option<i64>,
}

impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for NpcDefSqlRow {
    fn from_row(row: &sqlx::mysql::MySqlRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(NpcDefSqlRow {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            kind: row.try_get("kind")?,
            attackable: row.try_get("attackable")?,
            aggressive: row.try_get("aggressive")?,
            aggro_range: row.try_get("aggro_range")?,
            attack_range: row.try_get("attack_range")?,
            attack_duration_ms: row.try_get("attack_duration_ms")?,
            weapon_damage: row.try_get("weapon_damage")?,
            weapon_skill: row.try_get("weapon_skill")?,
            armor: row.try_get("armor")?,
            max_hp: row.try_get("max_hp")?,
            move_speed: row.try_get("move_speed")?,
            respawn_ms: row.try_get("respawn_ms")?,
            faction: row.try_get("faction")?,
            exp_reward: row.try_get("exp_reward")?,
            level: row.try_get("level")?,
            loot_table_id: row.try_get("loot_table_id")?,
        })
    }
}

/// Spawn-Platzierung (monster_spawns: Home-Zone, Leash, Pack, Overrides).
#[derive(Debug, Clone)]
pub struct NpcSpawnRow {
    pub id: i64,
    pub monster_id: String,
    /// Content-Feld für spätere zonenbasierte Filterung (aktuell Zone 0).
    #[allow(dead_code)]
    pub zone_id: i64,
    pub home_x: f64,
    pub home_y: f64,
    pub home_radius: f64,
    pub leash_radius: f64,
    pub attackable: Option<bool>,
    pub aggressive: Option<bool>,
    pub respawn_ms: Option<i64>,
    pub pack_id: Option<String>,
    /// Stehverhalten (docs/NPC_Verhalten.md §4, Migration 031):
    /// `none` | `wander` | `patrol`; None/unbekannt → none (Loader validiert).
    pub behavior: Option<String>,
    /// Wander-Kreis-Radius in Metern (None → Default aus home/leash).
    pub wander_radius: Option<f64>,
    /// Standpause-Untergrenze in ms (None → Config-Default).
    pub idle_min_ms: Option<i64>,
    /// Standpause-Obergrenze in ms (None → Config-Default).
    pub idle_max_ms: Option<i64>,
    /// Patrol-Route als JSON-Feld von [x, y]-Paaren (None → keine Route).
    pub patrol_json: Option<String>,
    /// Flucht unter diesem Prozentanteil der Max-HP im Kampf
    /// (docs/NPC_Verhalten.md §13, Migration 032): gültig 1–99;
    /// None/außerhalb → flieht nie (Loader validiert warnend).
    pub flee_below_pct: Option<i32>,
}

/// Lädt alle Monster-Definitionen (Content-Schicht).
pub async fn load_npc_definitions(pool: &Pool<MySql>) -> Result<Vec<NpcDefRow>, String> {
    let mut conn = pool.acquire().await.map_err(|e| format!("pool: {e}"))?;
    let rows = sqlx::query_as::<_, NpcDefSqlRow>(
        "SELECT id, name, kind, attackable, aggressive, aggro_range, attack_range, \
         attack_duration_ms, weapon_damage, weapon_skill, armor, max_hp, move_speed, \
         respawn_ms, faction, exp_reward, level, loot_table_id FROM monster_definitions",
    )
    .persistent(false)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Definitions laden: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|r| NpcDefRow {
            id: r.id,
            name: r.name,
            kind: r.kind,
            attackable: r.attackable,
            aggressive: r.aggressive,
            aggro_range: r.aggro_range,
            attack_range: r.attack_range,
            attack_duration_ms: r.attack_duration_ms,
            weapon_damage: r.weapon_damage,
            weapon_skill: r.weapon_skill,
            armor: r.armor,
            max_hp: r.max_hp,
            move_speed: r.move_speed,
            respawn_ms: r.respawn_ms,
            faction: r.faction,
            exp_reward: r.exp_reward,
            level: r.level.max(0) as u32,
            loot_table_id: r.loot_table_id,
        })
        .collect())
}

/// DB-Zeile für `load_npc_spawns` (17 Spalten; sqlx-Tupel-Limit ist 16,
/// daher strukturbasierte Zeile wie `NpcDefSqlRow`).
#[derive(Debug, Clone)]
struct NpcSpawnSqlRow {
    id: i64,
    monster_id: String,
    zone_id: i64,
    home_x: f64,
    home_y: f64,
    home_radius: f64,
    leash_radius: f64,
    attackable: Option<bool>,
    aggressive: Option<bool>,
    respawn_ms: Option<i64>,
    pack_id: Option<String>,
    behavior: Option<String>,
    wander_radius: Option<f64>,
    idle_min_ms: Option<i32>,
    idle_max_ms: Option<i32>,
    patrol_json: Option<String>,
    /// TINYINT in der DB (Migration 032); sqlx dekodiert das als i8.
    flee_below_pct: Option<i8>,
}

impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for NpcSpawnSqlRow {
    fn from_row(row: &sqlx::mysql::MySqlRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(NpcSpawnSqlRow {
            id: row.try_get("id")?,
            monster_id: row.try_get("monster_id")?,
            zone_id: row.try_get("zone_id")?,
            home_x: row.try_get("home_x")?,
            home_y: row.try_get("home_y")?,
            home_radius: row.try_get("home_radius")?,
            leash_radius: row.try_get("leash_radius")?,
            attackable: row.try_get("attackable")?,
            aggressive: row.try_get("aggressive")?,
            respawn_ms: row.try_get("respawn_ms")?,
            pack_id: row.try_get("pack_id")?,
            behavior: row.try_get("behavior")?,
            wander_radius: row.try_get("wander_radius")?,
            idle_min_ms: row.try_get("idle_min_ms")?,
            idle_max_ms: row.try_get("idle_max_ms")?,
            patrol_json: row.try_get("patrol_json")?,
            flee_below_pct: row.try_get("flee_below_pct")?,
        })
    }
}

/// Lädt alle Monster-Spawns (Content-Schicht, zone/zone_id >= 0).
pub async fn load_npc_spawns(pool: &Pool<MySql>) -> Result<Vec<NpcSpawnRow>, String> {
    let mut conn = pool.acquire().await.map_err(|e| format!("pool: {e}"))?;
    let rows = sqlx::query_as::<_, NpcSpawnSqlRow>(
        "SELECT id, monster_id, zone_id, home_x, home_y, home_radius, leash_radius, \
         attackable, aggressive, respawn_ms, pack_id, \
         behavior, wander_radius, idle_min_ms, idle_max_ms, patrol_json, flee_below_pct \
         FROM monster_spawns ORDER BY id",
    )
    .persistent(false)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Spawns laden: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|r| NpcSpawnRow {
            id: r.id,
            monster_id: r.monster_id,
            zone_id: r.zone_id,
            home_x: r.home_x,
            home_y: r.home_y,
            home_radius: r.home_radius,
            leash_radius: r.leash_radius,
            attackable: r.attackable,
            aggressive: r.aggressive,
            respawn_ms: r.respawn_ms,
            pack_id: r.pack_id,
            behavior: r.behavior,
            wander_radius: r.wander_radius,
            idle_min_ms: r.idle_min_ms.map(|v| v as i64),
            idle_max_ms: r.idle_max_ms.map(|v| v as i64),
            patrol_json: r.patrol_json,
            flee_below_pct: r.flee_below_pct.map(|v| v as i32),
        })
        .collect())
}

/// Gespeicherter NPC-Runtime-Zustand (monster_instances).
#[derive(Debug, Clone)]
pub struct NpcStateRow {
    pub spawn_id: i64,
    pub status: String,
    pub hp: i32,
    pub x: f64,
    pub y: f64,
    pub respawn_after_ms: Option<i64>,
    pub claimed_by: Option<String>,
    pub claim_at_ms: Option<i64>,
}

/// Lädt den persistenten NPC-Zustand aller Instanzen (monster_instances).
/// Zu jedem Spawn-Slot existiert genau eine Zeile (§21/Boss §6: Respawn-
/// und Boss-Zustände überstehen Realm-Neustarts).
pub async fn load_npc_states(pool: &Pool<MySql>) -> Result<Vec<NpcStateRow>, String> {
    sqlx::query_as::<_, NpcStateRow>(
        "SELECT spawn_id, status, hp, x, y, respawn_after_ms, claimed_by, claim_at_ms \
         FROM monster_instances",
    )
    .persistent(false)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("NPC-Zustände laden: {e}"))
}

impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for NpcStateRow {
    fn from_row(row: &sqlx::mysql::MySqlRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(NpcStateRow {
            spawn_id: row.try_get("spawn_id")?,
            status: row.try_get("status")?,
            hp: row.try_get("hp")?,
            x: row.try_get("x")?,
            y: row.try_get("y")?,
            respawn_after_ms: row.try_get("respawn_after_ms")?,
            claimed_by: row.try_get("claimed_by")?,
            claim_at_ms: row.try_get("claim_at_ms")?,
        })
    }
}

/// Schreibt den persistenten NPC-Zustand einer Instanz. Die Münze des
/// Realm-Neustart-Schutzes: Ein "returning"/"alive"-Zustand + laufender
/// Respawn-Timer (respawn_after_ms) bleibt damit auch über Neustarts exakt
/// erhalten (bei radikaleren Neustarts werden tote NPCs wiederbelebt).
#[allow(clippy::too_many_arguments)]
pub async fn save_npc_state(
    pool: &Pool<MySql>,
    spawn_id: i64,
    status: &str,
    hp: i32,
    x: f64,
    y: f64,
    respawn_after_ms: Option<i64>,
    claimed_by: Option<&str>,
    claim_at_ms: Option<i64>,
) {
    let result = sqlx::query(
        "INSERT INTO monster_instances \
           (spawn_id, status, hp, x, y, respawn_after_ms, claimed_by, claim_at_ms) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE status = VALUES(status), hp = VALUES(hp), \
           x = VALUES(x), y = VALUES(y), \
           respawn_after_ms = VALUES(respawn_after_ms), \
           claimed_by = VALUES(claimed_by), claim_at_ms = VALUES(claim_at_ms)",
    )
    .bind(spawn_id)
    .bind(status)
    .bind(hp)
    .bind(x)
    .bind(y)
    .bind(respawn_after_ms)
    .bind(claimed_by)
    .bind(claim_at_ms)
    .execute(pool)
    .await;
    if let Err(e) = result {
        // `spawn_id` ist numerisch (i64); die Identität wird als Feld
        // ausgegeben, nicht durch die String-Form des Rohfehlers.
        log::error!(
            "{}",
            db_error_line("save_npc_state", &spawn_id.to_string(), db_error_class(&e))
        );
    }
}

/// Serverautoritatives Wetterzustand (realm-wide, single row id=0).
/// docs/Weltzeit_und_Wettersystem.md §10/§12: persistent realm/world state,
/// resumed (not reset) after a Realm-Neustart.
pub async fn load_weather_state(
    pool: &Pool<MySql>,
) -> Result<Option<crate::weather::WeatherRow>, String> {
    sqlx::query_as::<_, crate::weather::WeatherRow>(
        "SELECT current, next, intensity, started_at_ms, next_at_ms, revision \
         FROM weather_state WHERE id = 0",
    )
    .persistent(false)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Wetterzustand laden: {e}"))
}

impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for crate::weather::WeatherRow {
    fn from_row(row: &sqlx::mysql::MySqlRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(crate::weather::WeatherRow {
            current: row.try_get("current")?,
            next: row.try_get("next")?,
            intensity: row.try_get("intensity")?,
            started_at_ms: row.try_get("started_at_ms")?,
            next_at_ms: row.try_get("next_at_ms")?,
            revision: row.try_get("revision")?,
        })
    }
}

/// Schreibt den autoritativen Wetterzustand (single row id=0).
pub async fn save_weather_state(pool: &Pool<MySql>, row: &crate::weather::WeatherRow) {
    let result = sqlx::query(
        "INSERT INTO weather_state (id, current, next, intensity, started_at_ms, \
         next_at_ms, revision) VALUES (0, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE current = VALUES(current), next = VALUES(next), \
         intensity = VALUES(intensity), started_at_ms = VALUES(started_at_ms), \
         next_at_ms = VALUES(next_at_ms), revision = VALUES(revision)",
    )
    .bind(row.current.clone())
    .bind(row.next.clone())
    .bind(row.intensity)
    .bind(row.started_at_ms)
    .bind(row.next_at_ms)
    .bind(row.revision)
    .execute(pool)
    .await;
    if let Err(e) = result {
        log::error!("{}", db_error_line("save_weather_state", "0", db_error_class(&e)));
    }
}

/// Content-Definition einer Fähigkeit (ability_definitions, Migration 010).
use crate::combat::ability::AbilityDefRow;

/// Lädt alle Ability-Definitionen (Content-Schicht, Migration 010).
pub async fn load_ability_definitions(pool: &Pool<MySql>) -> Result<Vec<AbilityDefRow>, String> {
    // `range` ist ein reserviertes Wort (MariaDB 10.x) und wird quotiert;
    // der Spaltenname bleibt `range` (keine Schemaänderung).
    let rows = sqlx::query(
        "SELECT id, name, exec_type, semantic_category, mana_cost, cooldown_ms, \
               cooldown_persistent, cast_time_ms, `range`, aoe_type, aoe_radius, \
               host_effect, effect_kind, effect_value, duration_ms, tick_ms, effect_group, \
               damage_element \
         FROM ability_definitions",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Ability-Definitionen laden: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|r| AbilityDefRow {
            id: r.get("id"),
            name: r.get("name"),
            exec_type: r.get("exec_type"),
            semantic_category: r.get("semantic_category"),
            mana_cost: r.get("mana_cost"),
            cooldown_ms: r.get("cooldown_ms"),
            cooldown_persistent: r.get("cooldown_persistent"),
            cast_time_ms: r.get("cast_time_ms"),
            range: r.get("range"),
            aoe_type: r.get("aoe_type"),
            aoe_radius: r.get("aoe_radius"),
            host_effect: r.get("host_effect"),
            effect_kind: r.get("effect_kind"),
            effect_value: r.get("effect_value"),
            duration_ms: r.get("duration_ms"),
            tick_ms: r.get("tick_ms"),
            effect_group: r.get("effect_group"),
            damage_element: r.get("damage_element"),
        })
        .collect())
}

/// Lädt die Set-Bonus-Stufen (Kampfsystem.md §23.3, `item_set_bonuses`,
/// Migration 036). Rohdaten ohne Auswertung — geprüft und registriert wird
/// fail-closed in `combat::equip::SetBonuses::from_rows` (eine Stufe, ein
/// Warnhinweis). Der Kopf `item_sets` wird nicht geladen: die Namen sind
/// Client-Anzeige, die FK-Beziehung garantiert im DB-System die Konsistenz.
pub async fn load_item_set_bonuses(
    pool: &Pool<MySql>,
) -> Result<Vec<(String, i16, String)>, String> {
    let rows: Vec<(String, i16, String)> = sqlx::query_as(
        "SELECT set_key, pieces_required, bonus FROM item_set_bonuses \
         ORDER BY set_key, pieces_required, id",
    )
    .persistent(false)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Set-Boni laden: {e}"))?;
    Ok(rows)
}

/// Gelernte Fähigkeiten eines Charakters (character_abilities, Migration 010).
pub async fn load_character_abilities(
    pool: &Pool<MySql>,
    char_id: &str,
) -> Result<Vec<String>, String> {
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT ability_id FROM character_abilities WHERE char_id = ?")
            .bind(char_id)
            .fetch_all(pool)
            .await
            .map_err(|e| format!("Charakter-Fähigkeiten laden: {e}"))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// `P-18`: Persistierte Ablaufzeitpunkte der laufenden Ability-Cooldowns eines
/// Charakters laden (`ability_id` → `SystemTime`).
///
/// Die Umrechnung der persistierten Einheit (Epoch-Millisekunden) erfolgt hier
/// über `crate::combat::cooldowns::from_epoch_ms`; ein nicht darstellbarer
/// oder veralteter Zeitpunkt ergibt „bereits abgelaufen" und sperrt **keine**
/// Fähigkeit dauerhaft.
///
/// Der Fehler wird **nicht** verschluckt: der Login-Pfad behandelt ihn
/// fail-closed, weil ein stilles Behandeln als „keine Cooldowns" laufende
/// Cooldowns zurücksetzen würde.
pub async fn load_character_cooldowns(
    pool: &Pool<MySql>,
    char_id: &str,
) -> Result<std::collections::BTreeMap<String, std::time::SystemTime>, String> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT ability_id, ready_at_ms FROM character_cooldowns WHERE char_id = ?")
            .bind(char_id)
            .fetch_all(pool)
            .await
            .map_err(|e| format!("Charakter-Cooldowns laden: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(id, ready_at_ms)| (id, crate::combat::cooldowns::from_epoch_ms(ready_at_ms)))
        .collect())
}

/// Persistiert die permanente Klassenwahl (L9) sowie den Fraktions-
/// Übergang (L10-Hook) aus `char_class` (docs/Klassensystem.md). Fehler
/// werden nur geloggt (wie save_position), damit kein Login abgebrochen
/// wird. Hook für den noch ausstehenden Trainer-Flow (docs/Klassensystem.md).
#[allow(dead_code)]
pub async fn save_character_class(
    pool: &Pool<MySql>,
    char_id: &str,
    class: crate::class::ClassStatus,
    faction_transition: bool,
) {
    if let Err(e) =
        sqlx::query("UPDATE characters SET char_class = ?, faction_transition = ? WHERE id = ?")
            .bind(class.canonical_db_name())
            .bind(faction_transition)
            .bind(char_id)
            .execute(pool)
            .await
    {
        log::error!(
            "{}",
            db_error_line("save_character_class", char_id, db_error_class(&e))
        );
    }
}

// ===== Item System V1 (Migrationen 014/015) =====
// Persistente Grundlage: Statische Definitionen (item_definitions) und
// individuelle Instanzen (item_instances) in der OWN Realm-Datenbank
// (docs/Datenbank_Architektur.md §5/§19). Effektiver Wert =
// Basiswert (Definition) + Instanz-Modifikation. Die konkrete Nutzung
// (Inventory/Crafting/Loot) ist NICHT Teil von Item System V1.

/// Maps the two additive consumable-effect columns (Migration 024) into the
/// `ItemDefinition` effect fields. NULL / 0 / negative → no effect (`None`);
/// only a strictly positive value becomes `Some`. No positive default is
/// invented. The uniqueness/positivity rule itself stays in `item.rs`
/// (`validate`/`consumable_effect`). Pure and testable without any DB run.
pub(crate) fn consumable_effect_from_db(
    heal: Option<i32>,
    mana: Option<i32>,
) -> (Option<i64>, Option<i64>) {
    let positive = |v: Option<i32>| -> Option<i64> {
        match v {
            Some(x) if x > 0 => Some(i64::from(x)),
            _ => None,
        }
    };
    (positive(heal), positive(mana))
}

/// Maps the two additive equip-axis columns (Migration 029) into the
/// `ItemDefinition` axis fields. NULL stays NULL — no axis value and no
/// default is invented; non-equipment rows keep their existing NULL/NULL
/// state. Values are passed through untouched: the canonical spelling and
/// the value domains (`inventory_system.md` §7.1) are validated in
/// `item.rs` (`validate`), not here. Pure and testable without any DB run.
pub(crate) fn equip_axes_from_db(
    subtype: Option<String>,
    handling: Option<String>,
) -> (Option<String>, Option<String>) {
    (subtype, handling)
}

/// Eine Zeile der Item-Definitionen (Migration 014, additive Spalten aus 024
/// und 029). Mit den beiden Ausrüstungs-Achsen sind es 18 Spalten — über der
/// 16-Spalten-Grenze der sqlx-0.8-Tupel, daher die strukturbasierte Zeile wie
/// `CharacterRow`/`NpcStateRow`. Beide Achsen sind NULLbar: NULL bleibt NULL
/// (Achse fehlt), es wird kein Wert erfunden und `weapon_type` nicht
/// umgedeutet.
#[derive(Debug, Clone)]
struct ItemDefinitionRow {
    id: String,
    name: String,
    description: Option<String>,
    category: String,
    rarity: String,
    item_level: i32,
    base_quality: f64,
    max_stack: i64,
    weight: f64,
    base_damage: Option<f64>,
    duration_ms: Option<i64>,
    range: Option<f64>,
    weapon_type: Option<String>,
    armor_value: Option<f64>,
    min_level: Option<i32>,
    binding_rule: String,
    equip_subtype: Option<String>,
    handling: Option<String>,
    // Kampfwerte (Migration 036; Kampfsystem.md §23.2/§23.3).
    skill_defense_shield: i16,
    skill_defense_magic: i16,
    set_key: Option<String>,
}

impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for ItemDefinitionRow {
    fn from_row(row: &sqlx::mysql::MySqlRow) -> Result<Self, sqlx::Error> {
        use sqlx::Row;
        Ok(ItemDefinitionRow {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            description: row.try_get("description")?,
            category: row.try_get("category")?,
            rarity: row.try_get("rarity")?,
            item_level: row.try_get("item_level")?,
            base_quality: row.try_get("base_quality")?,
            max_stack: row.try_get("max_stack")?,
            weight: row.try_get("weight")?,
            base_damage: row.try_get("base_damage")?,
            duration_ms: row.try_get("duration_ms")?,
            range: row.try_get("range")?,
            weapon_type: row.try_get("weapon_type")?,
            armor_value: row.try_get("armor_value")?,
            min_level: row.try_get("min_level")?,
            binding_rule: row.try_get("binding_rule")?,
            equip_subtype: row.try_get("equip_subtype")?,
            handling: row.try_get("handling")?,
            skill_defense_shield: row.try_get("skill_defense_shield")?,
            skill_defense_magic: row.try_get("skill_defense_magic")?,
            set_key: row.try_get("set_key")?,
        })
    }
}

/// Spaltenliste der Item-Definitionen (Migration 014, additive Achsen 029).
/// `range` ist ein reserviertes Wort (MariaDB 10.x) und wird quotiert; der
/// Spaltenname bleibt `range` (keine Schemaänderung). Die beiden additiven
/// Ausrüstungs-Achsen (Migration 029) sind Teil DESSELBEN SELECTs — keine
/// zweite Abfrage je Zeile.
const ITEM_DEFINITIONS_SQL: &str = "SELECT id, name, description, category, rarity, \
     item_level, base_quality, max_stack, weight, base_damage, duration_ms, `range`, \
     weapon_type, armor_value, min_level, binding_rule, equip_subtype, handling, \
     skill_defense_shield, skill_defense_magic, set_key \
     FROM item_definitions";

/// Lädt alle statischen Item-Definitionen inkl. Klassen/Attributen/
/// Resistenzen (Content-Schicht der Realm-Inhaltsversion).
pub async fn load_item_definitions(
    pool: &Pool<MySql>,
) -> Result<Vec<crate::item::ItemDefinition>, String> {
    use crate::item::{BindingRule, ItemCategory, ItemDefinition, Rarity};

    let rows = sqlx::query_as::<_, ItemDefinitionRow>(ITEM_DEFINITIONS_SQL)
        .persistent(false)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Item-Definitionen laden: {e}"))?;

    let mut defs = Vec::new();
    for row in rows {
        let ItemDefinitionRow {
            id,
            name,
            description,
            category,
            rarity,
            item_level,
            base_quality,
            max_stack,
            weight,
            base_damage,
            duration_ms,
            range,
            weapon_type,
            armor_value,
            min_level,
            binding_rule,
            equip_subtype,
            handling,
            skill_defense_shield,
            skill_defense_magic,
            set_key,
        } = row;
        let category = match ItemCategory::from_db(&category) {
            Some(c) => c,
            None => {
                log::error!("Item-Definition {id}: unbekannte Kategorie; übersprungen");
                continue;
            }
        };
        let rarity = match Rarity::from_db(&rarity) {
            Some(r) => r,
            None => {
                log::error!("Item-Definition {id}: unbekannte Seltenheit; übersprungen");
                continue;
            }
        };
        let binding_rule = match BindingRule::from_db(&binding_rule) {
            Some(b) => b,
            None => {
                log::error!("Item-Definition {id}: unbekannte Bindungsregel; übersprungen");
                continue;
            }
        };

        // Erlaubte Klassen (leer = keine Beschränkung).
        let classes: Vec<(String,)> = sqlx::query_as(
            "SELECT class FROM item_definition_classes WHERE item_id = ? ORDER BY class",
        )
        .bind(&id)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Item-Klassen laden ({id}): {e}"))?;
        let allowed_classes = classes
            .into_iter()
            .map(|(c,)| crate::class::ClassStatus::from_db_name(&c))
            .collect();

        // Attributboni und Resistenzen.
        let attrs: Vec<(String, f64)> = sqlx::query_as(
            "SELECT attribute, bonus FROM item_definition_attributes WHERE item_id = ?",
        )
        .bind(&id)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Item-Attribute laden ({id}): {e}"))?;
        let resists: Vec<(String, f64)> = sqlx::query_as(
            "SELECT resistance, bonus FROM item_definition_resistances WHERE item_id = ?",
        )
        .bind(&id)
        .fetch_all(pool)
        .await
         .map_err(|e| format!("Item-Resistenzen laden ({id}): {e}"))?;

        // Additive Konsumable-Effect (Migration 024): separate small query so
        // the main 16-column tuple stays within sqlx's FromRow limit. Both
        // columns are NULLable → decoded as Option<i32>; NULL stays "no
        // effect" (no positive default is invented).
        let effect: Option<(Option<i32>, Option<i32>)> = sqlx::query_as(
            "SELECT heal_amount, mana_amount FROM item_definitions WHERE id = ?",
        )
            .bind(&id)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("Item-Consumable-Effect laden ({id}): {e}"))?;
        let (heal_raw, mana_raw) = match effect {
            Some((h, m)) => (h, m),
            None => (None, None),
        };
        let (heal_amount, mana_amount) = consumable_effect_from_db(heal_raw, mana_raw);

        // Ausrüstungs-Achsen (additive Spalten, Migration 029): kommen aus dem
        // Haupt-SELECT oben. NULL bleibt NULL (Achse fehlt) — keine Erfindung,
        // kein Default, keine Umdeutung von `weapon_type`; die Wertedomains
        // prüft `ItemDefinition::validate()`, deren Fehler hier nur die Zeile
        // überspringen (Verhalten wie bisher).
        let (equip_subtype, handling) = equip_axes_from_db(equip_subtype, handling);

        // Set-Zuordnung normalisieren (Kampfsystem.md §23.3): trim +
        // Kleinschreibung, Leerwerte werden zu `None` (kein Set).
        let set_key = set_key
            .map(|k| k.trim().to_ascii_lowercase())
            .filter(|k| !k.is_empty());

        let def = ItemDefinition {
            item_id: id,
            name,
            description,
            category,
            rarity,
            item_level: item_level as i64,
            base_quality,
            max_stack,
            weight,
            weapon_type,
            base_damage,
            duration_ms,
            range,
            armor_value,
            min_level: min_level.map(i64::from),
            allowed_classes,
            binding_rule,
            attribute_bonuses: attrs.into_iter().collect(),
            resistances: resists.into_iter().collect(),
            heal_amount,
            mana_amount,
            equip_subtype,
            handling,
            skill_defense_shield,
            skill_defense_magic,
            set_key,
        };
        if def.validate().is_err() {
            // Der Validierungsfehler wird NICHT ausgegeben: `ItemError`
            // sammelt freie Fehlertexte aus dem Content-Bestand. Es bleibt
            // die stabile Klasse.
            log::error!(
                "{}",
                db_error_line("load_item_definitions", &def.item_id, DbErrorClass::Other)
            );
            continue;
        }
        defs.push(def);
    }
    Ok(defs)
}

/// Lädt die Loot-Tabellen inkl. aller Einträge (item | gold | chest,
/// Migration 017). Tabellen ohne Einträge erscheinen als leere Tabellen.
pub async fn load_loot_tables(
    pool: &Pool<MySql>,
) -> Result<std::collections::HashMap<i64, crate::loot::LootTable>, String> {
    let tables = sqlx::query_as::<_, (i64, String)>("SELECT id, name FROM loot_tables")
        .persistent(false)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Loot-Tabellen laden: {e}"))?;

    let entries =
        sqlx::query_as::<_, (i64, i64, String, Option<String>, i64, i64, f64, Option<i64>)>(
            "SELECT id, loot_table_id, kind, item_id, min_quantity, max_quantity, chance, \
             content_table_id FROM loot_entries",
        )
        .persistent(false)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Loot-Einträge laden: {e}"))?;

    let mut out: std::collections::HashMap<i64, crate::loot::LootTable> = tables
        .into_iter()
        .map(|(id, name)| {
            (
                id,
                crate::loot::LootTable {
                    id,
                    name,
                    entries: Vec::new(),
                },
            )
        })
        .collect();

    for (id, table_id, kind, item_id, min_quantity, max_quantity, chance, content_table_id) in
        entries
    {
        let Some(t) = out.get_mut(&table_id) else {
            log::error!("Loot-Eintrag {id}: Tabelle {table_id} existiert nicht; übersprungen");
            continue;
        };
        let Some(kind) = crate::loot::LootKind::from_db(&kind) else {
            // `kind` ist der ROHE Datenbank-Freitext aus `loot_entries.kind`
            // und damit clientgleich kontrollierbar durch den Content-Bestand.
            // Er wird über die bereits vorhandene sichere Feldformatierung
            // `reject_field` ausgegeben (einzeilig, escaped, auf 64 Zeichen
            // gekürzt); es gibt bewusst KEINE weitere Sanitizer-Implementierung
            // in dieser Datei. Diagnosezweck und die numerischen Kennungen `id`
            // bleiben erhalten, ebenso die Validierung und der `continue`.
            log::error!(
                "Loot-Eintrag {id}: unbekannter kind '{}'; übersprungen",
                crate::security::reject_field(kind.as_str())
            );
            continue;
        };
        // Mengen-Korrektur: bei max < min setzen wir beide auf max.
        let (mut min, max) = (min_quantity, max_quantity);
        if max < min {
            min = max;
        }
        t.entries.push(crate::loot::LootEntry {
            kind,
            item_id,
            min_quantity: min,
            max_quantity: max,
            chance: chance.clamp(0.0, 1.0),
            content_table_id,
        });
    }
    Ok(out)
}

/// Lädt eine individuelle Item-Instanz inkl. Modifikatoren.
/// Hook für Inventory/Crafting V1 (noch kein Aufrufer im Realm-Loop).
#[allow(dead_code)]
pub async fn load_item_instance(
    pool: &Pool<MySql>,
    item_uuid: &str,
) -> Result<Option<crate::item::ItemInstance>, String> {
    use crate::item::{BindingState, ItemInstance, ItemModifiers};

    let row = sqlx::query_as::<_, (String, String, i32, Option<i32>, Option<i32>, String, Option<i64>)>(
        "SELECT item_uuid, item_id, count, durability_current, durability_max, binding, creator_id \
         FROM item_instances WHERE item_uuid = ?",
    )
    .bind(item_uuid)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Item-Instanz laden ({item_uuid}): {e}"))?;

    let Some((uuid, item_id, count, durab_cur, durab_max, binding, creator_id)) = row else {
        return Ok(None);
    };
    let binding = match BindingState::from_db(&binding) {
        Some(b) => b,
        None => BindingState::Tradeable,
    };

    let mods = sqlx::query_as::<_, (f64, f64, f64, f64)>(
        "SELECT damage_modifier, armor_modifier, weight_modifier, quality_modifier \
         FROM item_instance_modifiers WHERE item_uuid = ?",
    )
    .bind(item_uuid)
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Item-Modifikatoren laden ({item_uuid}): {e}"))?
    .map(|(damage, armor, weight, quality)| ItemModifiers {
        damage_modifier: damage,
        armor_modifier: armor,
        weight_modifier: weight,
        quality_modifier: quality,
        ..Default::default()
    })
    .unwrap_or_default();

    let attr_mods: Vec<(String, f64)> = sqlx::query_as(
        "SELECT attribute, modifier FROM item_instance_attribute_modifiers WHERE item_uuid = ?",
    )
    .bind(item_uuid)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Item-Attribut-Mods laden ({item_uuid}): {e}"))?;
    let res_mods: Vec<(String, f64)> = sqlx::query_as(
        "SELECT resistance, modifier FROM item_instance_resistance_modifiers WHERE item_uuid = ?",
    )
    .bind(item_uuid)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Item-Resistenz-Mods laden ({item_uuid}): {e}"))?;

    let instance = ItemInstance {
        item_uuid: uuid,
        item_id,
        count: count.into(),
        durability_current: durab_cur.map(i64::from),
        durability_max: durab_max.map(i64::from),
        binding,
        creator_id,
        modifiers: ItemModifiers {
            attribute_modifiers: attr_mods.into_iter().collect(),
            resistance_modifiers: res_mods.into_iter().collect(),
            ..mods
        },
    };
    Ok(Some(instance))
}

/// Schreibt eine individuelle Item-Instanz samt Modifikatoren (Upsert).
#[allow(dead_code)]
pub async fn save_item_instance(
    pool: &Pool<MySql>,
    instance: &crate::item::ItemInstance,
) -> Result<(), String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Item-Transaktion beginnen: {e}"))?;
    write_item_instance(&mut tx, instance).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Item-Instanz commit: {e}"))?;
    Ok(())
}

/// Interne Transaktionshilfe: Item-Instanz + Modifikatoren in einen
/// laufenden Transaction upserten. Wird von save_item_instance und
/// save_inventory gemeinsam genutzt.
async fn write_item_instance(
    tx: &mut sqlx::Transaction<'_, MySql>,
    instance: &crate::item::ItemInstance,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO item_instances \
           (item_uuid, item_id, count, durability_current, durability_max, binding, creator_id) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE item_id = VALUES(item_id), count = VALUES(count), \
           durability_current = VALUES(durability_current), \
           durability_max = VALUES(durability_max), binding = VALUES(binding), \
           creator_id = VALUES(creator_id)",
    )
    .bind(&instance.item_uuid)
    .bind(&instance.item_id)
    .bind(instance.count)
    .bind(instance.durability_current)
    .bind(instance.durability_max)
    .bind(instance.binding.as_db())
    .bind(instance.creator_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("Item-Instanz speichern: {e}"))?;

    sqlx::query(
        "INSERT INTO item_instance_modifiers \
           (item_uuid, damage_modifier, armor_modifier, weight_modifier, quality_modifier) \
         VALUES (?, ?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE damage_modifier = VALUES(damage_modifier), \
           armor_modifier = VALUES(armor_modifier), weight_modifier = VALUES(weight_modifier), \
           quality_modifier = VALUES(quality_modifier)",
    )
    .bind(&instance.item_uuid)
    .bind(instance.modifiers.damage_modifier)
    .bind(instance.modifiers.armor_modifier)
    .bind(instance.modifiers.weight_modifier)
    .bind(instance.modifiers.quality_modifier)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("Item-Modifikatoren speichern: {e}"))?;

    for (attribute, value) in &instance.modifiers.attribute_modifiers {
        sqlx::query(
            "INSERT INTO item_instance_attribute_modifiers (item_uuid, attribute, modifier) \
             VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE modifier = VALUES(modifier)",
        )
        .bind(&instance.item_uuid)
        .bind(attribute)
        .bind(value)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Item-Attribut-Mod speichern: {e}"))?;
    }
    for (resistance, value) in &instance.modifiers.resistance_modifiers {
        sqlx::query(
            "INSERT INTO item_instance_resistance_modifiers (item_uuid, resistance, modifier) \
             VALUES (?, ?, ?) ON DUPLICATE KEY UPDATE modifier = VALUES(modifier)",
        )
        .bind(&instance.item_uuid)
        .bind(resistance)
        .bind(value)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Item-Resistenz-Mod speichern: {e}"))?;
    }
    Ok(())
}

// ===== Inventory System V1 (Migration 016) =====
// Realm-autoritative Persistierung von Grundinventar, Rucksäcken, Equipment
// und dem temporären Sicherheits-Puffer (docs/inventory_system.md).
//
// Volles Transaktions-Schreiben (Vollwrite je Mutation): Alle Instanzen
// werden in item_instances upsertet, danach alle Platzierungs-Tabellen
// komplett neu befüllt. Puffer-Zeilen werden beim Logout gelöscht.

/// Hilfsfunktion: Item-Instanz laden oder None (verschwundene
/// FK-Zeilen → leerer Slot).
async fn load_instance_opt(pool: &Pool<MySql>, uuid: &str) -> Option<crate::item::ItemInstance> {
    match load_item_instance(pool, uuid).await {
        Ok(Some(i)) => Some(i),
        _ => None,
    }
}

/// Lädt das Inventar eines Charakters (Migration 016): Grundinventar,
/// Rucksäcke + Slots, Equipment sowie den Sicherheits-Puffer.
/// `base_slots` ist die Anzahl der konfigurierten Basis-Slots
/// (INVENTORY_BASE_SLOTS, Config-Wert).
pub async fn load_inventory(
    pool: &Pool<MySql>,
    char_id: &str,
    base_slots: usize,
) -> Result<crate::inventory::InventoryState, String> {
    use crate::inventory::{EquipSlot, InventoryState};

    let mut state = InventoryState::new(base_slots);

    // --- Grundinventar (Basis-Slots) ---
    let rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT slot, item_uuid FROM character_inventory WHERE char_id = ? ORDER BY slot",
    )
    .bind(char_id)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Inventar laden: {e}"))?;
    for (slot, uuid) in rows {
        if slot < 0 || slot as usize >= state.base_slots.len() {
            log::warn!(
                "loadInventory {char_id}: Slot {slot} ausserhalb Basis ({base_slots}); ignoriert"
            );
            continue;
        }
        if let Some(u) = uuid {
            state.base_slots[slot as usize] = load_instance_opt(pool, &u).await;
        }
    }

    // --- Rucksäcke (Definitionen) ---
    let bag_rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT bag_id, name, slot_count FROM character_bags WHERE char_id = ? ORDER BY bag_id",
    )
    .bind(char_id)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Rucksäcke laden: {e}"))?;
    for (bag_id, name, slot_count) in bag_rows {
        let n = slot_count.max(0) as usize;
        if n == 0 {
            continue;
        }
        state.bags.push(crate::inventory::Bag {
            bag_id: bag_id as u64,
            name,
            slots: vec![None; n],
        });
    }
    // --- Bag-Slots (Inhalt) ---
    let slot_rows: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT bag_id, slot, item_uuid FROM bag_slots WHERE char_id = ? ORDER BY bag_id, slot",
    )
    .bind(char_id)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Rucksack-Slots laden: {e}"))?;
    for (bag_id, slot, uuid) in slot_rows {
        if let Some(b) = state.bags.iter_mut().find(|b| b.bag_id == bag_id as u64) {
            if slot >= 0 && (slot as usize) < b.slots.len() {
                if let Some(u) = uuid {
                    b.slots[slot as usize] = load_instance_opt(pool, &u).await;
                }
            }
        }
    }

    // --- Equipment-Slots ---
    let eq_rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT slot, item_uuid FROM character_equipment WHERE char_id = ?")
            .bind(char_id)
            .fetch_all(pool)
            .await
            .map_err(|e| format!("Equipment laden: {e}"))?;
    for (slot, uuid) in eq_rows {
        if let (Some(u), Some(es)) = (uuid, EquipSlot::from_db(&slot)) {
            if let Some(inst) = load_instance_opt(pool, &u).await {
                state.equipped.insert(es, inst);
            }
        }
    }

    // --- A1 geführte Last (docs/Ausruestungsfuehrung.md §10.1) ---
    // NULL = nie gesetzt; ein unbekannter Wert wird verworfen (Warnung) und
    // es greift der sichere Standard „Hauptwaffe, sonst keine Last" (§10.2).
    let handled_row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT handled_load FROM characters WHERE id = ?")
            .bind(char_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("Führungs-Referenz laden: {e}"))?;
    if let Some((Some(raw),)) = handled_row {
        match crate::inventory::HandledLoad::from_db(&raw) {
            Some(load) => state.handled_load = Some(load),
            None => log::warn!(
                "loadInventory {char_id}: unbekannter handled_load-Wert {raw:?}; ignoriert"
            ),
        }
    }

    // --- Sicherheits-Puffer (temporär) ---
    let buf_rows: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT slot, item_uuid FROM inventory_buffer WHERE char_id = ? ORDER BY slot",
    )
    .bind(char_id)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Puffer laden: {e}"))?;
    for (slot, uuid) in buf_rows {
        if slot < 0 {
            continue;
        }
        let idx = slot as usize;
        if idx >= state.buffer.len() {
            state.buffer.resize(idx + 1, None);
        }
        if let Some(u) = uuid {
            state.buffer[idx] = load_instance_opt(pool, &u).await;
        }
    }

    Ok(state)
}

/// Interne Transaktionshilfe: voller Inventar-Vollwrite in eine laufende
/// Transaktion (docs/inventory_system.md §11). Alle aktuell vorhandenen
/// item_instances werden upsertet, danach alle Platzierungs-Tabellen
/// (Inventar, Rucksäcke, Equipment) komplett neu befüllt. Der Sicherheits-
/// Puffer wird NICHT persistiert (temporär, §11). Wird von `save_inventory`
/// und vom atomaren Questabschluss genutzt (Quest V1.2a.2, docs/Quest-System.
/// md §27.26).
pub(crate) async fn write_inventory(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    state: &crate::inventory::InventoryState,
) -> Result<(), String> {
    // --- 1. Alle betroffenen item_instances upserten ---
    let mut seen = std::collections::HashSet::new();
    let instances: Vec<&crate::item::ItemInstance> = state
        .base_slots
        .iter()
        .chain(state.bags.iter().flat_map(|b| &b.slots))
        .filter_map(|s| s.as_ref())
        .chain(state.equipped.values())
        .collect();
    for inst in &instances {
        if seen.insert(inst.item_uuid.as_str()) {
            write_item_instance(&mut *tx, inst).await?;
        }
    }

    // --- 2. Platzierungen komplett neu schreiben (Transaktions-Vollwrite) ---
    sqlx::query("DELETE FROM character_inventory WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Altes Inventar löschen: {e}"))?;
    sqlx::query("DELETE FROM bag_slots WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Alte Bag-Slots löschen: {e}"))?;
    sqlx::query("DELETE FROM character_bags WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Alte Rucksäcke löschen: {e}"))?;
    sqlx::query("DELETE FROM character_equipment WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Altes Equipment löschen: {e}"))?;

    // Grundinventar (nur belegte Slots werden geschrieben).
    for (i, slot) in state.base_slots.iter().enumerate() {
        if let Some(inst) = slot {
            sqlx::query(
                "INSERT INTO character_inventory (char_id, slot, item_uuid) VALUES (?, ?, ?)",
            )
            .bind(char_id)
            .bind(i as i64)
            .bind(&inst.item_uuid)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("Inventar-Slot speichern: {e}"))?;
        }
    }
    // Rucksäcke + Bag-Slots.
    for b in &state.bags {
        sqlx::query(
            "INSERT INTO character_bags (char_id, bag_id, name, slot_count) VALUES (?, ?, ?, ?)",
        )
        .bind(char_id)
        .bind(b.bag_id as i64)
        .bind(&b.name)
        .bind(b.slots.len() as i64)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Rucksack speichern: {e}"))?;
        for (i, slot) in b.slots.iter().enumerate() {
            if let Some(inst) = slot {
                sqlx::query(
                    "INSERT INTO bag_slots (char_id, bag_id, slot, item_uuid) VALUES (?, ?, ?, ?)",
                )
                .bind(char_id)
                .bind(b.bag_id as i64)
                .bind(i as i64)
                .bind(&inst.item_uuid)
                .execute(&mut **tx)
                .await
                .map_err(|e| format!("Bag-Slot speichern: {e}"))?;
            }
        }
    }
    // Equipment-Slots.
    for (slot, inst) in &state.equipped {
        sqlx::query("INSERT INTO character_equipment (char_id, slot, item_uuid) VALUES (?, ?, ?)")
            .bind(char_id)
            .bind(slot.as_db())
            .bind(&inst.item_uuid)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("Equipment speichern: {e}"))?;
    }
    // A1 (docs/Ausruestungsfuehrung.md §10.1): die gespeicherte Führungs-
    // Referenz gehört zum Ausrüstungszustand. Alt-Snapshots ohne Feld
    // (`None`) lassen die Spalte bewusst unberührt (Analogie P-18); ein
    // gesetzter Wert wird kanonisch klein geschrieben.
    if let Some(load) = state.handled_load {
        sqlx::query("UPDATE characters SET handled_load = ? WHERE id = ?")
            .bind(load.as_db())
            .bind(char_id)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("handled_load schreiben ({char_id}): {e}"))?;
    }
    // Puffer: in V1 nicht persistiert (temporär; §11). Zeilen werden
    // beim Logout gelöscht (wipe_logout_buffer) und niemals geschrieben.
    Ok(())
}

/// Volle Inventar-Persistenz als eigener Transaktions-Vollwrite (bisheriger
/// Einzel-Save, docs/inventory_system.md §11): alle item_instances upserten,
/// danach alle Platzierungs-Tabellen komplett neu befüllen. Der Sicherheits-
/// Puffer wird NICHT persistiert (temporär, §11). Delegiert an
/// `write_inventory` innerhalb einer eigenen Transaktion.
pub async fn save_inventory(
    pool: &Pool<MySql>,
    char_id: &str,
    state: &crate::inventory::InventoryState,
) -> Result<(), String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Inventar-Transaktion beginnen: {e}"))?;
    write_inventory(&mut tx, char_id, state).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Inventar-Transaktion commit: {e}"))?;
    Ok(())
}

/// Löscht beim Logout den Sicherheits-Puffer (docs/inventory_system.md §11):
/// Puffer-Zeilen des Charakters sowie die zugehörigen, nun verwaisten
/// item_instances-Zeilen (drop_buffer liefert die verfallenen UUIDs).
/// In V1 werden Pufferzeilen nie geschrieben, daher ist dieser Aufruf
/// ein No-Op; die Funktion steht für künftige Crash-Recovery bereit.
#[allow(dead_code)]
pub async fn wipe_logout_buffer(
    pool: &Pool<MySql>,
    char_id: &str,
    uuids: &[String],
) -> Result<(), String> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("Puffer-Transaktion beginnen: {e}"))?;
    sqlx::query("DELETE FROM inventory_buffer WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Puffer-Zeilen löschen: {e}"))?;
    for u in uuids {
        sqlx::query("DELETE FROM item_instances WHERE item_uuid = ?")
            .bind(u)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Verwaiste Instanz löschen ({u}): {e}"))?;
    }
    tx.commit()
        .await
        .map_err(|e| format!("Puffer-Transaktion commit: {e}"))?;
    Ok(())
}

// ===== Item-Instanz-Lifecycle (Migration 021, docs/inventory_system.md §18) =====
// Revisionsgebundene Instanzfinalisierung im Single-Process-Realm: Der Drain
// schreibt die Lifecycle-Metadaten eines Snapshots vollständig neu und löscht
// zulässige Instanzzeilen — in derselben Transaktion wie Inventar, Idia und
// `persist_revision` (docs/Player_Persistenz.md §30). Referenzierte oder
// widersprüchlich zugeordnete Instanzen werden NIE gelöscht; vorhandene
// Referenzorte (alle Platzierungs-/Pufferzeilen, auch fremder Charaktere)
// bleiben erhalten.

/// Interne Transaktionshilfe: Lifecycle-Metadaten eines Charakters vollständig
/// neu schreiben (Vollschreib wie die Platzierungstabellen). Nur UUIDs, die
/// im Snapshot NICHT mehr platziert sind, werden fortgeschrieben —
/// widersprüchlich zugeordnete (wieder lebendige) UUIDs entfallen ersatzlos.
async fn write_item_lifecycle_metadata(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    pending: &[crate::item_lifecycle::DetachedInstance],
) -> Result<(), String> {
    sqlx::query("DELETE FROM item_instance_finalizations WHERE char_id = ?")
        .bind(char_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Lifecycle-Metadaten zurücksetzen {char_id}: {e}"))?;
    for d in pending {
        sqlx::query(
            "INSERT INTO item_instance_finalizations \
               (char_id, item_uuid, detached_at_revision, reason, runtime_id, recorded_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(char_id)
        .bind(&d.item_uuid)
        .bind(d.detached_at_revision)
        .bind(d.reason.as_db())
        .bind(&d.runtime_id)
        .bind(d.recorded_at_ms)
        .execute(&mut **tx)
        .await
        .map_err(|e| format!("Lifecycle-Metadaten schreiben {char_id}: {e}"))?;
    }
    Ok(())
}

/// Interne Transaktionshilfe: Ist `uuid` noch irgendwo platziert? Geprüft
/// werden alle Platzierungs-/Pufferzeilen (eigener und fremde Charaktere).
/// Die Tabellennamen stammen aus einer festen internen Liste (keine
/// Benutzereingabe). Nach dem Inventar-Vollwrite desselben Snapshots in
/// derselben Transaktion findet diese Prüfung nur noch veraltete Pufferzeilen
/// oder fremde (widersprüchliche) Zuordnungen — genau die Fälle, in denen
/// nicht gelöscht werden darf.
async fn item_uuid_is_referenced(
    tx: &mut sqlx::Transaction<'_, MySql>,
    uuid: &str,
) -> Result<bool, String> {
    for table in [
        "character_inventory",
        "bag_slots",
        "character_equipment",
        "inventory_buffer",
        "character_mail_items",
    ] {
        let sql = format!("SELECT 1 FROM {table} WHERE item_uuid = ? LIMIT 1");
        let hit: Option<i32> = sqlx::query_scalar(&sql)
            .bind(uuid)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| format!("Lifecycle-Referenzprüfung ({table}): {e}"))?;
        if hit.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Interne Transaktionshilfe: Gespeicherte Lifecycle-Metadaten eines
/// Charakters in derselben Transaktion lesen (K1-Merge; Aufruf aus
/// `apply_item_lifecycle`). Zeilen mit unbekanntem Grund entfallen beim
/// Laden (konsistent zur Startup-Finalisierung, die sie nicht anfasst).
async fn load_item_lifecycle_metadata(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
) -> Result<Vec<crate::item_lifecycle::DetachedInstance>, String> {
    let rows: Vec<(String, i64, String, String, i64)> = sqlx::query_as(
        "SELECT item_uuid, detached_at_revision, reason, runtime_id, recorded_at_ms \
         FROM item_instance_finalizations WHERE char_id = ? ORDER BY item_uuid",
    )
    .bind(char_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(|e| format!("Lifecycle-Metadaten lesen {char_id}: {e}"))?;
    let mut out = Vec::new();
    for (uuid, revision, reason, runtime_id, recorded_at_ms) in rows {
        let Some(reason) = crate::item_lifecycle::DetachReason::from_db(&reason) else {
            continue;
        };
        out.push(crate::item_lifecycle::DetachedInstance {
            item_uuid: uuid,
            reason,
            runtime_id,
            recorded_at_ms,
            detached_at_revision: revision,
        });
    }
    Ok(out)
}

/// Interne Transaktionshilfe: Wendet die Lifecycle-Sicht EINES Snapshots an
/// (Aufruf aus `persist::apply_snapshot_to_db`, dieselbe Transaktion).
/// Altformat-Snapshots (`None`) erreichen diese Funktion nicht — sie lassen
/// Metadaten und Instanzen unberührt.
///
/// K1: Gespeicherte Pflichten werden in derselben Transaktion gelesen und mit
/// der Snapshot-Sicht zusammengeführt (`merge_pending`) — ein `Some(empty)`
/// nach Neustart löscht erhaltene Konflikt-/Finalisierungspflichten nicht.
/// Eine Wiedereinsetzung hebt nur die passende Pflicht auf; die Löschung
/// bleibt an Snapshot-Abwesenheit UND Referenzprüfung gebunden.
pub(crate) async fn apply_item_lifecycle(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    lifecycle: &crate::item_lifecycle::ItemLifecycleSnapshot,
    inventory: &crate::inventory::InventoryState,
) -> Result<(), String> {
    let placed = inventory.persistent_uuids();
    let stored = load_item_lifecycle_metadata(&mut *tx, char_id).await?;
    let merged = crate::item_lifecycle::merge_pending(&stored, &lifecycle.pending, &placed);
    write_item_lifecycle_metadata(&mut *tx, char_id, &merged).await?;
    let mut referenced = std::collections::BTreeSet::new();
    for d in &merged {
        if item_uuid_is_referenced(&mut *tx, &d.item_uuid).await? {
            // Referenziert oder widersprüchlich zugeordnet: Metadaten zur
            // erneuten Prüfung erhalten, Instanz NICHT löschen.
            referenced.insert(d.item_uuid.clone());
        }
    }
    for uuid in crate::item_lifecycle::deletable_candidates(&merged, &placed, &referenced) {
        sqlx::query("DELETE FROM item_instances WHERE item_uuid = ?")
            .bind(&uuid)
            .execute(&mut **tx)
            .await
            .map_err(|e| format!("Instanz finalisieren {uuid}: {e}"))?;
    }
    Ok(())
}

/// Ergebnis der Startup-Finalisierung (reine Zähler, keine IDs/Inhalte).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFinalizeReport {
    pub scanned: usize,
    pub deleted: usize,
    pub kept_referenced: usize,
    pub metadata_dropped: usize,
    pub skipped_unknown_reason: usize,
}

/// Startup-Finalisierung alter Runtime-Metadaten (Aufruf aus dem Startpfad
/// NUR bei vollständig abgeschlossener Recovery — bei unvollständiger
/// Recovery keine widersprüchliche Bereinigung, keine vorzeitige Freigabe).
/// Verarbeitet ausschließlich explizit als abgekoppelt markierte Zeilen
/// (`item_instance_finalizations`) — kein Voll-Scan über `item_instances`
/// (docs/inventory_system.md §16). Je Zeile eine eigene kleine Transaktion;
/// ein Fehler bricht ab, der nächste Start versucht erneut.
pub async fn finalize_detached_item_instances(
    pool: &Pool<MySql>,
) -> Result<ItemFinalizeReport, String> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT char_id, item_uuid, reason FROM item_instance_finalizations \
         ORDER BY char_id, item_uuid",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Lifecycle-Metadaten lesen: {e}"))?;
    let mut report = ItemFinalizeReport::default();
    for (char_id, uuid, reason) in &rows {
        if uuid.trim().is_empty() {
            continue;
        }
        report.scanned += 1;
        if crate::item_lifecycle::DetachReason::from_db(reason).is_none() {
            report.skipped_unknown_reason += 1;
            continue;
        }
        let mut tx = pool
            .begin()
            .await
            .map_err(|e| format!("Lifecycle-Finalisierung beginnen: {e}"))?;
        if item_uuid_is_referenced(&mut tx, uuid).await? {
            report.kept_referenced += 1;
            tx.commit()
                .await
                .map_err(|e| format!("Lifecycle-Finalisierung commit: {e}"))?;
            continue;
        }
        let exists: Option<i32> =
            sqlx::query_scalar("SELECT 1 FROM item_instances WHERE item_uuid = ? LIMIT 1")
                .bind(uuid)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("Instanzbestand prüfen: {e}"))?;
        if exists.is_some() {
            sqlx::query("DELETE FROM item_instances WHERE item_uuid = ?")
                .bind(uuid)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Instanz finalisieren: {e}"))?;
            report.deleted += 1;
        }
        sqlx::query("DELETE FROM item_instance_finalizations WHERE char_id = ? AND item_uuid = ?")
            .bind(char_id)
            .bind(uuid)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Lifecycle-Metadaten bereinigen: {e}"))?;
        report.metadata_dropped += 1;
        tx.commit()
            .await
            .map_err(|e| format!("Lifecycle-Finalisierung commit: {e}"))?;
    }
    Ok(report)
}

// ===== NPC-Händlerkatalog (Migration 022, docs/Handelssystem.md) =====
// Content-Schicht je RealmDB: Händlerrolle je NPC-Spawn plus Sortiment mit
// Kauf-/Verkaufspreisen (Idia, absolute Beträge). Unbegrenzter Bestand
// (keine Mengen-/Quotenspalten). Ungültige Zeilen (negative Preise,
// beidseitig NULL) werden übersprungen und protokolliert — fail-closed: kein
// Angebot ohne expliziten Preis. Zeilen mit unbekannter Item-ID bleiben
// stehen und gelten laufzeitseitig als nicht angeboten (Definition fehlt im
// RAM-Katalog, `trade::attempt_trade` lehnt dann mit `offer_unavailable` ab).

/// Lädt den Händlerkatalog (Händlerrolle + Sortiment mit Preisen).
pub async fn load_merchant_catalog(
    pool: &Pool<MySql>,
) -> Result<crate::trade::MerchantCatalog, String> {
    let spawns: Vec<i64> = sqlx::query_scalar("SELECT spawn_id FROM npc_merchants")
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Händlerrollen laden: {e}"))?;
    let rows: Vec<(i64, String, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT spawn_id, item_id, buy_price_idia, sell_price_idia FROM merchant_offers",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Händlerangebote laden: {e}"))?;
    let mut catalog = crate::trade::MerchantCatalog::default();
    for spawn_id in spawns {
        catalog.merchants.insert(spawn_id);
    }
    for (spawn_id, item_id, buy_price, sell_price) in rows {
        let valid = match (buy_price, sell_price) {
            (None, None) => false,
            (Some(b), _) if b < 0 => false,
            (_, Some(s)) if s < 0 => false,
            _ => true,
        };
        if !valid {
            log::warn!("Händlerangebot ohne gültigen Preis übersprungen");
            continue;
        }
        catalog.offers.insert(
            (spawn_id, item_id),
            crate::trade::MerchantOffer {
                buy_price,
                sell_price,
            },
        );
    }
    Ok(catalog)
}

// ===== Klassentrainer-Rollen (Migration 034, docs/Klassensystem.md) =====
// Content-Schicht je RealmDB: reine Rollen-Zeichen (Spawn-IDs) analog der
// Händlerrolle — welche Platzierungen Trainer sind, pflegt der
// Content-Betrieb. Kein Seed, kein Runtime-Schreibpfad.

/// Lädt die Spawn-IDs mit Klassentrainerrolle (`world.trainer_spawns`).
pub async fn load_class_trainers(pool: &Pool<MySql>) -> Result<std::collections::HashSet<i64>, String> {
    let spawns: Vec<i64> = sqlx::query_scalar("SELECT spawn_id FROM npc_class_trainers")
        .fetch_all(pool)
        .await
        .map_err(|e| format!("Klassentrainer-Rollen laden: {e}"))?;
    Ok(spawns.into_iter().collect())
}

// ===== Briefkasten-Positionen (Migration 028, M2 Mailbox Position Delivery) =====
// Content-Schicht je RealmDB: reine Positionsangaben (Meter) ohne Beziehung zu
// anderen Tabellen — kein NPC-Zweig, keine Welt-Entität, kein Reichweiten-/
// Berechtigungsthema. Nach dem Start unveränderlich; der Client erhält die
// Liste additiv im WELCOME (`mailboxes`, handlers.rs).

/// Überführt geladene Zeilen `(id, pos_x, pos_y)` in die Positionsliste.
/// Reine Abbildung ohne DB-Zugriff — dieselbe Route nutzen die Offline-Tests
/// mit den Seed-Zeilen der Migrationsdatei (Nachweis ohne Datenbank).
pub fn mailbox_locations_from_rows(
    rows: Vec<(String, f64, f64)>,
) -> Vec<crate::world::MailboxLocation> {
    rows.into_iter()
        .map(|(id, pos_x, pos_y)| crate::world::MailboxLocation {
            id,
            x: pos_x,
            y: pos_y,
        })
        .collect()
}

/// Lädt die Briefkasten-Positionen (id + Koordinaten in Metern). Fehler
/// verhalten sich wie bei den übrigen Content-Loadern: `Err` bricht den
/// Start ab (kein halber Realm). Die Reihenfolge ist deterministisch
/// (`ORDER BY id`), identisch zur seedfesten Offline-Prüfung.
pub async fn load_mailbox_locations(
    pool: &Pool<MySql>,
) -> Result<Vec<crate::world::MailboxLocation>, String> {
    let rows: Vec<(String, f64, f64)> =
        sqlx::query_as("SELECT id, pos_x, pos_y FROM mailbox_locations ORDER BY id")
            .fetch_all(pool)
            .await
            .map_err(|e| format!("Briefkasten-Positionen laden: {e}"))?;
    Ok(mailbox_locations_from_rows(rows))
}

// ── Rassen-Startwertmatrix (Migration 030, docs/Charaktererstellung_und_
// Charakterdarstellung.md „Speicherort der Rassen- und Startattributdaten") ──
//
// FEHLERSEMANTIK bewusst ANDERS als bei `load_item_definitions`: dort werden
// fehlerhafte Zeilen geloggt und übersprungen, hier bricht JEGLICHER
// Dokumentfehler den Realm-Start ab (fail-closed). Begründung: Die Rasse ist
// Teil der Charakteridentität — ohne vollständige, korrekte Matrix kann kein
// Charakter korrekt angelegt werden, und ein Überspringen würde eine
// wählbare Rasse still verschwinden lassen.

/// Eine geladene Zeile der Rassetabelle: `race` + sieben Attributwerte.
/// Bewusst `Option<i32>` je Attribut: die Spalten sind `NOT NULL` deklariert,
/// doch ein fehlender/nicht lesbarer Wert muss im Loader als eigener
/// Fehlerfall sichtbar werden (fail-closed, kein Default-Ersatz).
/// Reihenfolge: strength, dexterity, intelligence, constitution, wisdom,
/// luck, endurance (identisch zu Migration 030; von den characters-Spalten
/// weicht nur die Geschicklichkeit ab — dort heißt die Spalte `agility`,
/// die Zuordnung erledigen `CharacterRow::from_row` und `write_attributes`).
pub type RaceStartRow = (
    String,
    Option<i32>,
    Option<i32>,
    Option<i32>,
    Option<i32>,
    Option<i32>,
    Option<i32>,
    Option<i32>,
);

/// Prüft und überführt geladene Zeilen in die unveränderliche Startmatrix.
/// Reine Funktion ohne DB-Zugriff — dieselbe Route nutzen die Offline-Tests
/// mit den Seed-Zeilen der Migrationsdatei (Muster `mailbox_locations_from_rows`,
/// Nachweis ohne Datenbank). Startabbruf (Rückgabe `Err`) bei:
/// a) fehlendem/nicht lesbarem Attributwert, Wert < 1 oder sonst ungültig,
/// b) Rassenwert außerhalb der fünf kanonischen Werte,
/// c) derselben Rasse in mehr als einer Zeile,
/// d) fehlender Rasse, die laut (vorab validierter) Konfiguration wählbar ist.
/// Eine laut Konfiguration NICHT wählbare Rasse darf fehlen (Toleranz nur
/// hier — vorbereitete Expansionen blockieren den Start nicht).
pub fn race_start_attributes_from_rows(
    rows: Vec<RaceStartRow>,
    selectable: &[String],
) -> Result<Vec<crate::world::RaceStartAttributes>, String> {
    let attribute = |race: &str, column: &str, value: Option<i32>| -> Result<i32, String> {
        match value {
            None => Err(format!(
                "Rassetabelle: Rasse {race:?} — Attribut {column} fehlt oder ist nicht \
                 ganzzahlig lesbar (Startabbruch, kein Default-Ersatz)"
            )),
            Some(v) if v < 1 => Err(format!(
                "Rassetabelle: Rasse {race:?} — Attribut {column} = {v} ist kleiner als 1 \
                 (Basiswert je Grundattribut ist 1, docs/Attribute_und_Regeneration.md §2)"
            )),
            Some(v) => Ok(v),
        }
    };
    let mut loaded: Vec<crate::world::RaceStartAttributes> = Vec::new();
    for (race, strength, dexterity, intelligence, constitution, wisdom, luck, endurance) in rows {
        // b) ausschließlich kanonische Rassenwerte (kleingeschrieben, ohne
        //    Umlaute) — keine Normalisierung, kein Überspringen.
        if !crate::config::CANONICAL_RACES.contains(&race.as_str()) {
            return Err(format!(
                "Rassetabelle: Zeile mit unbekanntem Rassenwert {race:?} — erlaubt sind nur \
                 die kanonischen Werte {} (Startabbruch, kein Zeilenüberspringen)",
                crate::config::CANONICAL_RACES.join(", ")
            ));
        }
        // c) genau eine Zeile je Rasse (der PRIMARY KEY verhindert das bereits
        //    in der DB; der Loader prüft es trotzdem gegen jeden Bestand).
        if loaded.iter().any(|r| r.race == race) {
            return Err(format!(
                "Rassetabelle: Rasse {race:?} in mehr als einer Zeile — genau eine Zeile \
                 je Rasse (Startabbruch)"
            ));
        }
        // a) alle sieben Attributwerte vorhanden, ganzzahlig und ≥ 1.
        let entry = crate::world::RaceStartAttributes {
            strength: attribute(&race, "strength", strength)?,
            dexterity: attribute(&race, "dexterity", dexterity)?,
            intelligence: attribute(&race, "intelligence", intelligence)?,
            constitution: attribute(&race, "constitution", constitution)?,
            wisdom: attribute(&race, "wisdom", wisdom)?,
            luck: attribute(&race, "luck", luck)?,
            endurance: attribute(&race, "endurance", endurance)?,
            race,
        };
        loaded.push(entry);
    }
    // d) jede laut Konfiguration wählbare Rasse MUSS in der Tabelle stehen.
    //    Die Liste kommt aus `races_config` (vorab auf kanonische Werte ohne
    //    Duplikate geprüft) — die Prüfung erfolgt gegen genau diese Liste.
    for want in selectable {
        if !loaded.iter().any(|r| &r.race == want) {
            return Err(format!(
                "Rassetabelle: die laut Konfiguration (SELECTABLE_RACES) wählbare Rasse \
                 {want:?} fehlt in race_definitions (Startabbruch)"
            ));
        }
    }
    Ok(loaded)
}

/// Lädt die rassische Startwertmatrix (Migration 030) VOR dem Zulassen von
/// Spielern. FAIL-CLOSED: fehlende Tabelle, ungültige Werte, unbekannte oder
/// doppelte Rassen und eine laut Konfiguration wählbare, aber fehlende Rasse
/// brechen den Realm-Start mit klarer deutscher Meldung ab — fehlerhafte
/// Zeilen werden NICHT übersprungen (bewusst anders als `load_item_definitions`,
/// Begründung oben im Abschnitt). `selectable` ist die vorab validierte Liste
/// aus `config::races_config`. Die Reihenfolge ist deterministisch
/// (`ORDER BY race`), identisch zur seedfesten Offline-Prüfung.
pub async fn load_race_start_attributes(
    pool: &Pool<MySql>,
    selectable: &[String],
) -> Result<Vec<crate::world::RaceStartAttributes>, String> {
    let rows: Vec<RaceStartRow> = sqlx::query_as(
        "SELECT race, strength, dexterity, intelligence, constitution, wisdom, luck, endurance \
         FROM race_definitions ORDER BY race",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| {
        format!(
            "Rassen-Startattributdaten laden (race_definitions, Migration 030): {e} — \
             Realm-Start abgebrochen (kein Charakteranlage-Bestand ohne vollständige Matrix)"
        )
    })?;
    race_start_attributes_from_rows(rows, selectable)
}

#[cfg(test)]
pub(crate) mod mailbox_seed_tests {
    //! Offline-Nachweis (D1) ohne Datenbank, am Muster der Datei-Tests aus
    //! `migrations.rs`: Die ausgelieferte Migration 028 wird auf Dateiebene
    //! gelesen — keine DB, kein Statement läuft. Aus dem Seed-INSERT werden
    //! die Zeilen extrahiert und durch denselben Code (`mailbox_locations_from_rows`)
    //! geschickt, den `load_mailbox_locations` für DB-Zeilen nutzt. Wird auch
    //! von den WELCOME-Payload-Tests in `handlers.rs` genutzt.

    use super::*;

    /// Die Seed-Zeilen MÜSSEN wortgleich zu `DECO_MAILBOXES` im Testclient
    /// (testclient/tc_world.gd) sein: Koordinaten unverändert, nichts ergänzt,
    /// weggelassen oder gerundet.
    pub(crate) const DECO_SEED: [(&str, f64, f64); 4] = [
        ("mailbox-platz", 1.6, -3.4),
        ("mailbox-west-1", -6.2, -2.6),
        ("mailbox-west-2", -6.2, 7.6),
        ("mailbox-ost", 20.2, 6.0),
    ];

    fn migration_body() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join("028_mailbox_locations.sql");
        std::fs::read_to_string(&path).expect("Migration 028 liegt ausgeliefert")
    }

    /// Minimaler, absichtlich strenger Parser des Seed-INSERTs: jedes
    /// unerwartete Format bricht den Test ab (fail-closed statt stiller Lücke).
    fn parse_seed_values(body: &str) -> Vec<(String, f64, f64)> {
        let stmts = crate::migrations::split_statements(body);
        assert_eq!(stmts.len(), 2, "Migration 028: genau CREATE TABLE + INSERT");
        let create = &stmts[0];
        assert!(
            create.starts_with("CREATE TABLE mailbox_locations"),
            "CREATE TABLE ohne IF NOT EXISTS (Konflikt muss als Fehler sichtbar werden)"
        );
        assert!(
            !crate::migrations::is_destructive(body),
            "028 ist nicht destruktiv"
        );
        let insert = &stmts[1];
        assert!(
            insert.starts_with("INSERT INTO mailbox_locations"),
            "Seed per normalem INSERT"
        );
        let rest = &insert[insert.find("VALUES").expect("INSERT VALUES vorhanden")
            + "VALUES".len()..];
        // Tuples klammerweise austasten (Quotes beachten — `split_statements`
        // fuellt Zeilen mit Leerzeichen zusammen, Trenner sind nicht fix).
        let chars: Vec<char> = rest.chars().collect();
        let mut groups: Vec<String> = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '(' {
                let mut g = String::new();
                let mut in_quote = false;
                i += 1;
                loop {
                    assert!(i < chars.len(), "unabgeschlossene Seed-Tuple");
                    let c = chars[i];
                    if c == '\'' {
                        in_quote = !in_quote;
                        g.push(c);
                    } else if c == ')' && !in_quote {
                        break;
                    } else {
                        g.push(c);
                    }
                    i += 1;
                }
                groups.push(g);
            }
            i += 1;
        }
        assert!(!groups.is_empty(), "Seed enthaelt mindestens eine Tuple");
        groups
            .into_iter()
            .map(|g| {
                // Form: 'id', x, y — id quotesiert, Koordinaten nackte Zahlen.
                let parts: Vec<&str> = g.split(',').map(|p| p.trim()).collect();
                assert_eq!(parts.len(), 3, "genau id, pos_x und pos_y je Zeile");
                let id = parts[0]
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
                    .unwrap_or_else(|| panic!("id ist quotesiert: {:?}", parts[0]))
                    .to_string();
                let x = parts[1].parse::<f64>().expect("pos_x lesbar");
                let y = parts[2].parse::<f64>().expect("pos_y lesbar");
                (id, x, y)
            })
            .collect()
    }

    /// Die Seed-Zeilen der ausgelieferten Migration 028 (Dateiebene, ohne DB) —
    /// Nachbarsquelle für Loader- und WELCOME-Payload-Tests.
    pub(crate) fn shipped_seed_rows() -> Vec<(String, f64, f64)> {
        parse_seed_values(&migration_body())
    }

    #[test]
    fn seed_rows_match_deco_mailboxes_exactly() {
        let rows = parse_seed_values(&migration_body());
        assert_eq!(rows.len(), DECO_SEED.len(), "genau so viele Zeilen wie DECO_MAILBOXES");
        for (want_id, want_x, want_y) in DECO_SEED {
            let hit = rows
                .iter()
                .find(|(id, _, _)| id == want_id)
                .unwrap_or_else(|| panic!("Seed-Zeile {want_id:?} fehlt"));
            assert_eq!(hit.1, want_x, "{want_id:?} pos_x wortgleich");
            assert_eq!(hit.2, want_y, "{want_id:?} pos_y wortgleich");
        }
    }

    #[test]
    fn loader_maps_all_seed_rows_completely() {
        // D1: `load_mailbox_locations` liefert die Seed-Zeilen vollständig —
        // offline über dieselbe Zeilen-Abbildung, die der DB-Loader nutzt.
        let mut rows = parse_seed_values(&migration_body());
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let mut locs = mailbox_locations_from_rows(rows.clone());
        locs.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(locs.len(), DECO_SEED.len());
        for (loc, want) in locs.iter().zip(rows.iter()) {
            assert_eq!(loc.id, want.0);
            assert_eq!(loc.x, want.1);
            assert_eq!(loc.y, want.2);
        }
        // Leere Tabelle → leere Liste (kein Feld-Weglassen, kein Fehler).
        assert!(mailbox_locations_from_rows(Vec::new()).is_empty());
    }
}

#[cfg(test)]
mod race_seed_tests {
    //! Eintrag 22 — Offline-Nachweis des Rassen-Loaders ohne Datenbank, am
    //! Muster von `mailbox_seed_tests`: die ausgelieferte Migration 030 wird
    //! auf Dateiebene gelesen (keine DB, kein Statement läuft), die Seed-
    //! Zeilen werden extrahiert und durch denselben Code
    //! (`race_start_attributes_from_rows`) geschickt, den
    //! `load_race_start_attributes` für DB-Zeilen nutzt.

    use super::*;

    /// Verbindliche Matrix aus docs/Attribute_und_Regeneration.md §2
    /// (Basis 1, Mensch durchgehend 2): race, strength, dexterity,
    /// intelligence, constitution, wisdom, luck, endurance — Werte unverändert.
    const DOCUMENTED_MATRIX: [(&str, [i32; 7]); 5] = [
        ("mensch", [2, 2, 2, 2, 2, 2, 2]),
        ("elf", [1, 4, 1, 1, 1, 3, 1]),
        ("andorer", [1, 1, 4, 1, 3, 1, 1]),
        ("luzilla", [1, 4, 1, 1, 1, 1, 3]),
        ("mandalonier", [4, 1, 1, 3, 1, 1, 1]),
    ];

    fn migration_body() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join("030_race_definitions.sql");
        std::fs::read_to_string(&path).expect("Migration 030 liegt ausgeliefert")
    }

    /// Minimaler, absichtlich strenger Parser des Seed-INSERTs: jedes
    /// unerwartete Format bricht den Test ab (fail-closed statt stiller Lücke).
    /// Ergebnis exakt im Loader-Zeilentyp `RaceStartRow` — die Offline-Route
    /// nutzt damit denselben Zeilenaufbau wie der DB-Loader.
    fn parse_seed_rows(body: &str) -> Vec<RaceStartRow> {
        let stmts = crate::migrations::split_statements(body);
        assert_eq!(stmts.len(), 2, "Migration 030: genau CREATE TABLE + INSERT");
        let create = &stmts[0];
        assert!(
            create.starts_with("CREATE TABLE race_definitions"),
            "CREATE TABLE ohne IF NOT EXISTS (Konflikt muss als Fehler sichtbar werden)"
        );
        assert!(
            !crate::migrations::is_destructive(body),
            "030 ist nicht destruktiv"
        );
        let insert = &stmts[1];
        assert!(
            insert.starts_with("INSERT INTO race_definitions"),
            "Seed per normalem INSERT"
        );
        let rest =
            &insert[insert.find("VALUES").expect("INSERT VALUES vorhanden") + "VALUES".len()..];
        // Tuples klammerweise austasten (Quotes beachten — `split_statements`
        // füllt Zeilen mit Leerzeichen zusammen, Trenner sind nicht fix).
        let chars: Vec<char> = rest.chars().collect();
        let mut groups: Vec<String> = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '(' {
                let mut g = String::new();
                let mut in_quote = false;
                i += 1;
                loop {
                    assert!(i < chars.len(), "unabgeschlossene Seed-Tuple");
                    let c = chars[i];
                    if c == '\'' {
                        in_quote = !in_quote;
                        g.push(c);
                    } else if c == ')' && !in_quote {
                        break;
                    } else {
                        g.push(c);
                    }
                    i += 1;
                }
                groups.push(g);
            }
            i += 1;
        }
        assert_eq!(groups.len(), 5, "Seed enthält genau fünf Rassen-Zeilen");
        groups
            .into_iter()
            .map(|g| {
                // Form: 'race', str, dex, int, con, wis, glueck, end —
                // race quotesiert, Attribute nackte Ganzzahlen.
                let parts: Vec<&str> = g.split(',').map(|p| p.trim()).collect();
                assert_eq!(parts.len(), 8, "genau race + sieben Attribute je Zeile");
                let race = parts[0]
                    .strip_prefix('\'')
                    .and_then(|s| s.strip_suffix('\''))
                    .unwrap_or_else(|| panic!("race ist quotesiert: {:?}", parts[0]))
                    .to_string();
                let attrs: Vec<i32> = parts[1..]
                    .iter()
                    .map(|p| p.parse::<i32>().expect("Attributwert ganzzahlig lesbar"))
                    .collect();
                (
                    race,
                    Some(attrs[0]),
                    Some(attrs[1]),
                    Some(attrs[2]),
                    Some(attrs[3]),
                    Some(attrs[4]),
                    Some(attrs[5]),
                    Some(attrs[6]),
                )
            })
            .collect()
    }

    /// Seed-Zeilen der ausgelieferten Migration 030 (Dateiebene, ohne DB).
    fn shipped_seed_rows() -> Vec<RaceStartRow> {
        parse_seed_rows(&migration_body())
    }

    fn defaults() -> Vec<String> {
        crate::config::races_config(&std::collections::HashMap::new())
            .expect("leere Umgebung = dokumentierte Defaults")
            .selectable
    }

    #[test]
    fn seed_ships_all_five_races_with_documented_values() {
        // Die Matrix MUSS wortgleich zu §2 sein — nichts verändert, keine
        // eigene Balance (Summen laut Doku: 14/12/12/12/12).
        let rows = shipped_seed_rows();
        assert_eq!(rows.len(), DOCUMENTED_MATRIX.len());
        for (race, want) in DOCUMENTED_MATRIX {
            let hit = rows
                .iter()
                .find(|(r, ..)| r == race)
                .unwrap_or_else(|| panic!("Seed-Zeile {race:?} fehlt"));
            let got: [i32; 7] = [
                hit.1.expect("strength"),
                hit.2.expect("dexterity"),
                hit.3.expect("intelligence"),
                hit.4.expect("constitution"),
                hit.5.expect("wisdom"),
                hit.6.expect("luck"),
                hit.7.expect("endurance"),
            ];
            assert_eq!(got, want, "{race:?} exakt wie §2");
            assert_eq!(
                got.iter().sum::<i32>(),
                if race == "mensch" { 14 } else { 12 }
            );
        }
    }

    #[test]
    fn loader_accepts_shipped_seed_with_documented_defaults() {
        let loaded = race_start_attributes_from_rows(shipped_seed_rows(), &defaults())
            .expect("vollständiger Seed lädt fail-closed durch");
        assert_eq!(loaded.len(), 5, "alle fünf Rassen geladen");
        for (race, _) in DOCUMENTED_MATRIX {
            assert!(loaded.iter().any(|r| r.race == race), "{race:?} vorhanden");
        }
    }

    #[test]
    fn loader_rejects_missing_attribute_value() {
        for col in 1..=7usize {
            let mut rows = shipped_seed_rows();
            for row in &mut rows {
                if row.0 == "elf" {
                    match col {
                        1 => row.1 = None,
                        2 => row.2 = None,
                        3 => row.3 = None,
                        4 => row.4 = None,
                        5 => row.5 = None,
                        6 => row.6 = None,
                        _ => row.7 = None,
                    }
                }
            }
            let err = race_start_attributes_from_rows(rows, &defaults()).expect_err(&format!(
                "fehlender Attributwert {col} muss Startabbruch sein"
            ));
            assert!(err.contains("elf"), "{err}");
            assert!(err.contains("fehlt"), "{err}");
        }
    }

    #[test]
    fn loader_rejects_attribute_below_one() {
        for col in 1..=7usize {
            let mut rows = shipped_seed_rows();
            for row in &mut rows {
                if row.0 == "mensch" {
                    match col {
                        1 => row.1 = Some(0),
                        2 => row.2 = Some(0),
                        3 => row.3 = Some(0),
                        4 => row.4 = Some(0),
                        5 => row.5 = Some(0),
                        6 => row.6 = Some(0),
                        _ => row.7 = Some(0),
                    }
                }
            }
            let err = race_start_attributes_from_rows(rows, &defaults()).expect_err(&format!(
                "Attributwert 0 in Spalte {col} muss Startabbruch sein"
            ));
            assert!(err.contains("kleiner als 1"), "{err}");
        }
        // Negative Werte ebenso (gleiche Prüfung, andere Richtung).
        let mut rows = shipped_seed_rows();
        for row in &mut rows {
            if row.0 == "andorer" {
                row.2 = Some(-3);
            }
        }
        assert!(race_start_attributes_from_rows(rows, &defaults()).is_err());
    }

    #[test]
    fn loader_rejects_duplicate_race_row() {
        let mut rows = shipped_seed_rows();
        let again = rows
            .iter()
            .find(|(r, ..)| r == "elf")
            .expect("elf im Seed")
            .clone();
        rows.push(again);
        let err = race_start_attributes_from_rows(rows, &defaults())
            .expect_err("dieselbe Rasse in zwei Zeilen ist ein Startabbruch");
        assert!(err.contains("mehr als einer Zeile"), "{err}");
    }

    #[test]
    fn loader_rejects_unknown_race_in_row() {
        for bogus in ["zwerg", "Mensch", "mensch "] {
            let mut rows = shipped_seed_rows();
            rows.retain(|(r, ..)| r != "andorer");
            let (_, s, d, i, c, w, l, e) = rows.remove(0);
            rows.push((bogus.to_string(), s, d, i, c, w, l, e));
            let err = race_start_attributes_from_rows(rows, &defaults())
                .expect_err(&format!("{bogus:?} ist kein kanonischer Wert"));
            assert!(err.contains("unbekanntem Rassenwert"), "{err}");
        }
    }

    #[test]
    fn loader_requires_every_selectable_race_present() {
        // laut Konfiguration wählbar, aber in der Tabelle fehlend → Startabbruch.
        let mut rows = shipped_seed_rows();
        rows.retain(|(r, ..)| r != "andorer");
        let err = race_start_attributes_from_rows(rows, &defaults())
            .expect_err("fehlende wählbare Rasse ist ein Startabbruch");
        assert!(err.contains("andorer"), "{err}");
    }

    #[test]
    fn loader_tolerates_missing_non_selectable_race() {
        // luzilla/mandalonier fehlen: laut Default-Konfiguration nicht wählbar
        // → KEIN Abbruch (Toleranz nur hier, damit eine vorbereitete
        // Expansion nicht den Start erzwingt).
        let mut rows = shipped_seed_rows();
        rows.retain(|(r, ..)| r != "luzilla" && r != "mandalonier");
        let loaded = race_start_attributes_from_rows(rows, &defaults())
            .expect("fehlende NICHT-wählbare Rasse blockiert den Start nicht");
        assert_eq!(loaded.len(), 3);
        // Umgekehrt: mit aktivierter Expansion wird genau diese Rasse Pflicht.
        let mut selectable = defaults();
        selectable.push("luzilla".to_string());
        assert!(race_start_attributes_from_rows(shipped_seed_rows(), &selectable).is_ok());
    }

    // ── Charakteranlage POST /characters (C-1 Stufe 1 ohne Gegenstände;
    //    C-5: skills-Zeile nach Beschluss 5a, drei Statements je Regel 8b;
    //    L4: Appearance-Spalten im INSERT, Kit-Zeilen vor dem Commit) ──

    #[test]
    fn start_kits_from_rows_groups_skips_and_keeps_order() {
        // Reiner Mapper (L4, Migration 035): Gruppierung je
        // (race, class), Überspringen unbrauchbarer Sätze (Menge < 1)
        // bei erhaltener Reihenfolge. Die Tabelle ist bewusst seed-frei
        // — Zeilen pflegt der Content-Betrieb —, deshalb belegt dieser
        // Nachweis die Abbildung selbst (Muster der Loader-Nachweise).
        let rows = vec![
            (
                "mensch".to_string(),
                "Adventurer".to_string(),
                "holznuss".to_string(),
                3i64,
            ),
            (
                "mensch".to_string(),
                "Adventurer".to_string(),
                "steinaxt".to_string(),
                0i64,
            ),
            (
                "mensch".to_string(),
                "Adventurer".to_string(),
                "verband".to_string(),
                1i64,
            ),
            (
                "elf".to_string(),
                "Adventurer".to_string(),
                "holznuss".to_string(),
                -2i64,
            ),
            (
                "elf".to_string(),
                "Fighter".to_string(),
                "holznuss".to_string(),
                5i64,
            ),
        ];
        let kits = start_kits_from_rows(rows);
        assert_eq!(kits.len(), 2, "zwei nutzbare Gruppen");
        let mensch = &kits[&("mensch".to_string(), "Adventurer".to_string())];
        assert_eq!(
            mensch
                .iter()
                .map(|e| e.item_id.as_str())
                .collect::<Vec<_>>(),
            vec!["holznuss", "verband"],
            "unbrauchbare Menge übersprungen, Reihenfolge erhalten"
        );
        assert_eq!(
            kits[&("elf".to_string(), "Fighter".to_string())][0].quantity,
            5
        );
        assert!(
            !kits.contains_key(&("elf".to_string(), "Adventurer".to_string())),
            "nur unbrauchbare Zeilen → keine Gruppe"
        );
    }

    #[test]
    fn duplicate_key_detection_holds_for_every_non_database_error() {
        // Nur ein Database-Fehler mit Treibernummer 1062 darf `name taken`
        // werden; jeder andere Fehler bleibt `database unavailable` (nie 500,
        // nie ein vorgetäuschter Namenskonflikt).
        for e in [
            sqlx::Error::RowNotFound,
            sqlx::Error::Io(std::io::Error::other("test")),
            sqlx::Error::PoolTimedOut,
            sqlx::Error::Protocol("test".into()),
            sqlx::Error::Configuration("test".into()),
            sqlx::Error::Decode("test".into()),
        ] {
            assert!(!is_duplicate_key(&e), "{e:?} darf kein Namenskonflikt sein");
        }
    }

    #[test]
    fn duplicate_key_number_check_is_exact_on_the_wire_numbers() {
        // T-1: die Zahlenprüfung ist aus der Downcast-Kette herausgelöst und
        // damit direkt prüfbar — 1062 (ER_DUP_ENTRY) ist der Namenskonflikt,
        // die übrigen hier erprobten MySQL-Nummern sind es nicht. Der
        // Produktionszweig (Downcast-Kette in `is_duplicate_key`) bleibt
        // wie bisher unbelegt: dokumentierter Zustand bis zur Live-DB-Prüfung.
        assert!(number_is_duplicate_key(1062), "1062 ist der Indexkonflikt");
        for number in [1054u16, 1205, 1213, 1045, 2006] {
            assert!(
                !number_is_duplicate_key(number),
                "{number} darf kein Namenskonflikt sein"
            );
        }
    }

    #[test]
    fn create_character_conflict_precedes_any_further_statement_and_commit() {
        // Strukturbeleg (analog dem Reihenfolgebeleg-Muster in handlers.rs):
        // Im Anlegepfad muss die Konfliktbehandlung (Err-Zweig mit
        // `return Err(NameTaken)`) VOR write_attributes, VOR der skills-Zeile
        // (Beschluss 5a) und VOR tx.commit() abgeschlossen sein — ein
        // Indexkonflikt verwirft die Transaktion ohne weitere Aussage und
        // ohne Commit: keine Teilmutation, kein halb angelegter Charakter,
        // die skills-Zeile wird im Konfliktfall gar nicht erst erreicht.
        let body = create_character_function_body();
        let conflict = body
            .find("return Err(NameTaken)")
            .expect("Konflikt-Zweig mit vorzeitigem Return");
        let attrs_write = body
            .find("write_attributes(&mut tx")
            .expect("bestehender Attributschreibpfad in derselben Transaktion");
        let skills_insert = body
            .find("INSERT INTO skills")
            .expect("skills-Zeile nach Beschluss 5a in derselben Transaktion");
        let commit = body
            .find("tx.commit()")
            .expect("Commit am Ende des Erfolgs Pfads");
        assert!(
            conflict < attrs_write && attrs_write < skills_insert && skills_insert < commit,
            "Reihenfolge: Konflikt-Rückgabe vor Attributschreiben vor skills-Zeile vor Commit"
        );
        // Die INSERT-Aussage führt die Startklasse kanonisch und die
        // Appearance-Spalten ausdrücklich (L4); Gegenstände kommen erst
        // über den Kit-Block (leere Planung = Anlage wie vor L4), Quests
        // und Abilities schreibt die Anlage nie.
        let insert = body
            .find("INSERT INTO characters")
            .expect("INSERT in characters");
        assert!(body[insert..insert + 400].contains("char_class"));
        assert!(!body.contains("quest"), "die Anlage schreibt nie an Quests");
        assert!(
            !body.contains("INSERT INTO quests") && !body.contains("character_abilities"),
            "keine Ability- oder Quest-Schreibpfade in der Anlage"
        );
        // Kit-Vergabe (L4): nach der skills-Zeile und VOR dem Commit,
        // über denselben Instanz-Schreibpfad wie das Inventarspeichern
        // plus lückenlose Slotvergabe — alles in EINER Transaktion.
        let kit_instance = body
            .find("write_item_instance(&mut tx")
            .expect("Kit-Instanzen laufen über den geteilten Transaktions-Schreibpfad");
        let kit_slot = body
            .find("INSERT INTO character_inventory")
            .expect("Slotvergabe in derselben Transaktion");
        assert!(
            skills_insert < kit_instance && kit_instance < kit_slot && kit_slot < commit,
            "Kit-Zeilen nach der skills-Zeile, vor dem Commit"
        );
    }

    #[test]
    fn write_attributes_maps_dexterity_to_the_agility_column() {
        // Regelstelle Entscheidungen (b): der aus `race_definitions.dexterity`
        // abgeleitete Wert geht beim Anlegen in `characters.agility`; die
        // bestehende Attributschreibfunktion besitzt genau dieses Mapping.
        let src = include_str!("db.rs");
        let start = src
            .find("pub(crate) async fn write_attributes(")
            .expect("bestehender Attributschreibpfad");
        let end = src[start..]
            .find("\n}\n")
            .map(|i| start + i)
            .expect("Funktionsende");
        let body = &src[start..end];
        let agility = body.find("agility = ?").expect("Agility-Spalte im UPDATE");
        let second_placeholder = body
            .find("strength = ?, ")
            .map(|i| i + "strength = ?, ".len());
        assert_eq!(
            second_placeholder,
            Some(agility),
            "agility ist das zweite Platzhalter-Ziel, direkt nach strength"
        );
        let bind = body
            .find(".bind(attrs.dexterity)")
            .expect("dexterity wird gebunden");
        assert!(agility < bind, "Platzhalter folgt vor dem zugehörigen Bind");
    }

    /// Funktionskörper des Anlegepfads für die Strukturbelege: vom Signaturen-
    /// Anker bis zum ersten Fußpunkt auf Listen-Ebene (dasselbe Muster wie der
    /// Reihenfolgebeleg; die Doc-Kommentare oberhalb bleiben außen vor).
    fn create_character_function_body() -> String {
        let src = include_str!("db.rs");
        let start = src
            .find("pub(crate) async fn create_character(")
            .expect("Anlegefunktion vorhanden");
        let end = src[start..]
            .find("\n}\n")
            .map(|i| start + i)
            .expect("Funktionsende");
        src[start..end].to_string()
    }

    /// Nennt `column` als eigenständiges Wort (keine Treffer innerhalb längerer
    /// Bezeichner wie `char_id` oder `mana_max`).
    fn mentions_column(body: &str, column: &str) -> bool {
        let is_ident = |c: char| c.is_alphanumeric() || c == '_';
        body.match_indices(column).any(|(i, _)| {
            let before_ok = !body[..i].chars().next_back().is_some_and(is_ident);
            let after_ok = !body[i + column.len()..]
                .chars()
                .next()
                .is_some_and(is_ident);
            before_ok && after_ok
        })
    }

    #[test]
    fn create_character_inserts_exactly_one_skills_row_at_level_one_from_the_configured_skill() {
        // Beschluss 5a: die Anlege-Transaktion enthält genau eine Aussage gegen
        // `skills` — ein INSERT über `char_id`, `skill_id` und `lvl`. Der
        // Startwert `lvl` wird ausdrücklich geschrieben (1), statt ihn dem
        // Spalten-Default zu überlassen; `skill_id` kommt aus der Konfiguration
        // (`CombatCfg.weapon_skill_id`) und wird als Parameter durchgereicht.
        // Die Zeile gehört zur Transaktion; ihr Fehlerpfad verwirft ohne
        // Commit, sodass Charakter, Attribute und skills-Zeile gemeinsam
        // verschwinden (Regel 8b, VERBINDLICH-Liste Eintrag 6).
        let body = create_character_function_body();
        let insert = body
            .find("INSERT INTO skills (char_id, skill_id, lvl) VALUES (?, ?, ?)")
            .expect("genau eine skills-Aussage im Anlegepfad");
        assert_eq!(
            body.matches("INSERT INTO skills").count(),
            1,
            "kein weiteres Statement schreibt bei der Anlage an skills"
        );
        assert!(
            !body.contains("UPDATE skills") && !body.contains("ON DUPLICATE"),
            "die Anlage schreibt genau eine Zeile, sie ändert und ersetzt keine"
        );
        let stmt = &body[insert..];
        let skill_bind = stmt
            .find(".bind(weapon_skill_id)")
            .expect("skill_id kommt aus der Konfiguration");
        let lvl_bind = stmt
            .find(".bind(1i32)")
            .expect("lvl 1 wird ausdrücklich geschrieben");
        let exec = stmt
            .find(".execute(&mut *tx)")
            .expect("die skills-Zeile läuft in derselben Transaktion");
        assert!(
            skill_bind < lvl_bind && lvl_bind < exec,
            "skill_id und lvl sind die gebundenen Werte der skills-Aussage"
        );
        let commit = body
            .find("tx.commit()")
            .expect("Commit am Ende des Erfolgs Pfads");
        assert!(insert < commit, "die skills-Zeile gehört zur Transaktion");
        let discard = stmt
            .find("return Err(Unavailable)")
            .expect("Fehlerpfad der skills-Zeile verwirft ohne Commit");
        assert!(
            exec < discard,
            "Rückweg nach dem Statement, nie nach dem Commit"
        );
    }

    #[test]
    fn create_character_writes_no_column_with_db_default() {
        // Regel 8b und Feld-zu-Quelle-Tabelle: neben dem Abschluss die
        // Grund-Statements — INSERT über `account_id`, `name`, `race`,
        // `char_class` und (L4) die sechs ausdrücklich geschriebenen
        // Appearance-Spalten; `write_attributes` über die sieben
        // Grundattribute; INSERT einer skills-Zeile über `char_id`,
        // `skill_id`, `lvl`; danach optional die Kit-Zeilen (L4). Die
        // übrigen, nicht geschriebenen `characters`-Spalten (einschließlich
        // `guild_id` und `logout_at` mit implizitem Standard NULL) kommen in
        // keiner Aussage vor — ihr DB-Default bleibt unangetastet.
        let body = create_character_function_body();
        assert!(
            body.contains(
                "INSERT INTO characters (account_id, name, race, char_class, gender, body, face, hair, hair_color, skin)"
            ),
            "das characters-INSERT führt genau die geschriebenen Spalten (vier Grundfelder + Appearance)"
        );
        assert!(
            body.contains("VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"),
            "zehn Platzhalter für zehn geschriebene Spalten"
        );
        assert!(
            body.contains("INSERT INTO skills (char_id, skill_id, lvl) VALUES (?, ?, ?)"),
            "das skills-INSERT führt genau die drei Spalten der Startzeile"
        );
        assert_eq!(
            body.matches("INSERT INTO characters").count(),
            1,
            "genau ein INSERT schreibt bei der Anlage an characters"
        );
        assert!(
            !body.contains("UPDATE characters"),
            "die sieben Grundattribute laufen ausschließlich über write_attributes"
        );
        // Der delegierte Attributs-UPDATE (Regel 8b, zweites Statement) setzt
        // genau die sieben Grundattribute — auch dort keine Default-Spalte.
        let src = include_str!("db.rs");
        let start = src
            .find("pub(crate) async fn write_attributes(")
            .expect("bestehender Attributschreibpfad");
        let end = src[start..]
            .find("\n}\n")
            .map(|i| start + i)
            .expect("Funktionsende");
        let attrs_stmt = &src[start..end];
        // Das SQL-Literal ist im Quelltext per Backslash-Zeile umgebrochen —
        // die Prüfung folgt genau diesem Bruch (Strukturbeleg am Quelltext).
        assert!(
            attrs_stmt
                .contains("UPDATE characters SET strength = ?, agility = ?, intelligence = ?,"),
            "der Attributs-UPDATE beginnt mit den ersten drei Grundattributen"
        );
        assert!(
            attrs_stmt
                .contains("constitution = ?, wisdom = ?, luck = ?, endurance = ? WHERE id = ?"),
            "der Attributs-UPDATE führt genau die sieben Grundattribute"
        );
        for column in [
            "level",
            "exp",
            "idia",
            "hp",
            "mana",
            "mana_max",
            "zone_id",
            "pos_x",
            "pos_y",
            "guild_id",
            "created_at",
            "combat_armor",
            "faction_transition",
            "free_attr_points",
            "rested_pool",
            "logout_at",
            "persist_revision",
        ] {
            assert!(
                !mentions_column(&body, column),
                "die Default-Spalte {column} darf in keiner Aussage der Anlage vorkommen"
            );
            assert!(
                !mentions_column(attrs_stmt, column),
                "die Default-Spalte {column} darf im Attributs-UPDATE nicht vorkommen"
            );
        }
    }
}

/// Quest-Zeile aus der Tabelle `quests` (docs/Quest-System.md §27/Quest V1,
/// Migration 004_quests.sql). Die rohe TINYINT-Spalte `state` wird erst im
/// QuestService auf den Questzustand abgebildet (ACTIVE=1, COMPLETED=2,
/// FAILED=3). HIDDEN/AVAILABLE sind abgeleitet und werden nie persistiert.
#[derive(Debug, Clone)]
pub struct QuestRow {
    pub quest_id: String,
    pub state: i8,
    pub data: Option<String>,
}

/// Lädt die persistierten Quest-Zeilen eines Charakters (§27.13). Kehrt
/// nie mit einem Teilzustand zurück, der die Persistenz als Wahrheit
/// verfälscht; defekte/unbekannte Zahlen werden vom QuestService verworfen.
pub async fn load_quest_rows(pool: &Pool<MySql>, char_id: &str) -> Result<Vec<QuestRow>, String> {
    let rows = sqlx::query_as::<_, (String, i8, Option<String>)>(
        "SELECT quest_id, state, data FROM quests WHERE char_id = ? ORDER BY quest_id",
    )
    .bind(char_id)
    .persistent(false)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Questzustände laden (char {char_id}): {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(quest_id, state, data)| QuestRow {
            quest_id,
            state,
            data,
        })
        .collect())
}

/// Interne Transaktionshilfe: Spieler-Questzustand als Upsert in eine
/// laufende Transaktion schreiben (Tabelle `quests`, Spalten state + data,
/// §27.12). Der Aufrufer stellt sicher, dass nur persistierbare Zustände
/// (ACTIVE/COMPLETED/FAILED) geschrieben werden. Wird vom bisherigen
/// Einzel-Save (`save_quest_state`) und vom atomaren Questabschluss genutzt.
pub(crate) async fn write_quest_state(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    quest_id: &str,
    state: i8,
    data: &str,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO quests (char_id, quest_id, state, data) VALUES (?, ?, ?, ?) \
         ON DUPLICATE KEY UPDATE state = VALUES(state), data = VALUES(data)",
    )
    .bind(char_id)
    .bind(quest_id)
    .bind(state)
    .bind(data)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("Questzustand speichern (char {char_id}, quest {quest_id}): {e}"))?;
    Ok(())
}

/// Sofortpersistenz der Annahme auf dem bestehenden Quest-Persistenzpfad.
/// Der eindeutige Schlüssel (char_id, quest_id) schützt auch identische
/// Wiederholungen nach COMMIT-Unklarheit. Kein Überschreiben von Fortschritt.
/// Das sperrende Lesen wartet auf einen eventuell noch laufenden ersten
/// INSERT/COMMIT und liefert den tatsächlich gespeicherten Zustand.
pub(crate) async fn write_quest_acceptance(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    quest_id: &str,
    data: &str,
) -> Result<QuestRow, String> {
    sqlx::query(
        "INSERT INTO quests (char_id, quest_id, state, data) VALUES (?, ?, 1, ?) \
         ON DUPLICATE KEY UPDATE quest_id = VALUES(quest_id)",
    )
    .bind(char_id)
    .bind(quest_id)
    .bind(data)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("Questannahme schreiben: {e}"))?;
    let (state, data) = sqlx::query_as::<_, (i8, Option<String>)>(
        "SELECT state, data FROM quests WHERE char_id = ? AND quest_id = ? FOR UPDATE",
    )
    .bind(char_id)
    .bind(quest_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| format!("Questannahme bestätigen: {e}"))?;
    Ok(QuestRow { quest_id: quest_id.to_string(), state, data })
}

/// Schreibt einen Spieler-Questzustand als Upsert in die Tabelle `quests`
/// (Spalten state + data, §27.12). Der Aufrufer stellt sicher, dass nur
/// persistierbare Zustände (ACTIVE/COMPLETED/FAILED) geschrieben werden.
/// Aufgerufen über `quest::QuestService::persist_state`; in V1.1 noch ohne
/// Gameplay-Aufrufer (Questdialog folgt in V1.2).
#[allow(dead_code)]
pub async fn save_quest_state(
    pool: &Pool<MySql>,
    char_id: &str,
    quest_id: &str,
    state: i8,
    data: &str,
) -> Result<(), String> {
    let mut tx = pool.begin().await.map_err(|e| {
        format!("Questzustand (char {char_id}, quest {quest_id}) — Transaktion beginnen: {e}")
    })?;
    write_quest_state(&mut tx, char_id, quest_id, state, data).await?;
    tx.commit().await.map_err(|e| {
        format!("Questzustand (char {char_id}, quest {quest_id}) — Transaktion commit: {e}")
    })?;
    Ok(())
}

/// DB-seitiger Guard für den persistenten ACTIVE→COMPLETED-Übergang des
/// atomaren Questabschlusses (Quest V1.2a.2, docs/Quest-System.md §27.26
/// „Doppelabschluss-Schutz" + Auditergebnis V1.2a.1): Aktualisiert die
/// `quests`-Zeile NUR dann, wenn sie noch ACTIVE (state 1, Spalte TINYINT)
/// ist. Die Zählwerte entsprechen den Werten von `QuestState::db_value`
/// (quest.rs; den Guard-Kontrakt sichert der zugehörige quest.rs-Test).
///
/// Erwartet wird genau 1 betroffene Zeile. 0 Zeilen bedeutet, die Quest ist
/// zwischen Vorprüfung und Aufschlag nicht mehr als ACTIVE vorhanden
/// (bereits COMPLETED durch diesen oder einen konkurrierenden Realm-Prozess,
/// Doppelklick, Doppelabschluss). Der Aufrufer darf die Transaktion dann
/// NICHT committen — sie muss verworfen (rollback) werden. Liefert
/// `Ok(true)` nur bei exakt 1 betroffenen Zeile.
pub(crate) async fn guarded_complete_quest(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    quest_id: &str,
    data: &str,
) -> Result<bool, String> {
    let result = sqlx::query(
        "UPDATE quests SET state = 2, data = ? \
         WHERE char_id = ? AND quest_id = ? AND state = 1",
    )
    .bind(data)
    .bind(char_id)
    .bind(quest_id)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("Questabschluss-Guard (char {char_id}, quest {quest_id}): {e}"))?;
    Ok(result.rows_affected() == 1)
}

/// Locked read of the quest row inside the SAME transaction as the completion
/// (docs/Quest-Turn-In-Persistenz.md): the ACTIVE→COMPLETED guard and the
/// revision check must see the identical witnessed row, never a pool-level
/// pre-read. Returns the current persisted state (0/1/2) and data.
pub(crate) async fn lock_quest_state(
    tx: &mut sqlx::Transaction<'_, MySql>,
    char_id: &str,
    quest_id: &str,
) -> Result<Option<(i8, Option<String>)>, String> {
    sqlx::query_as::<_, (i8, Option<String>)>(
        "SELECT state, data FROM quests WHERE char_id = ? AND quest_id = ? FOR UPDATE",
    )
    .bind(char_id)
    .bind(quest_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("Questabschluss-Zeile sperrend lesen: {e}"))
}

/// Additive receipt table `character_quest_commits` (Migration 025): the
/// canonical completion order is the durable identity/content proof, written in
/// the SAME transaction as the full snapshot and the COMPLETED row. A locked
/// read inside the transaction decides repetition by CONTENT, never by revision
/// equality or a COMPLETED row alone.
pub(crate) async fn load_quest_commit_proof(
    tx: &mut sqlx::Transaction<'_, MySql>,
    commit_id: &str,
) -> Result<Option<String>, String> {
    sqlx::query_scalar(
        "SELECT artifact_json FROM character_quest_commits WHERE commit_id = ? FOR UPDATE",
    )
    .bind(commit_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("quest proof read: {e}"))
}

pub(crate) async fn write_quest_commit_proof(
    tx: &mut sqlx::Transaction<'_, MySql>,
    artifact: &crate::persist::QuestCompletionArtifact,
) -> Result<(), String> {
    // INSERT only, never overwrite an existing identity with a different order.
    // The UNIQUE (char_id, quest_id) key makes the pair unique for this
    // non-repeatable V1 scope; a divergent second completion for the same pair
    // fails here and the whole transaction is rolled back (conflict).
    sqlx::query(
        "INSERT INTO character_quest_commits (commit_id, char_id, quest_id, artifact_json) VALUES (?, ?, ?, ?)",
    )
    .bind(&artifact.commit_id)
    .bind(&artifact.character_id)
    .bind(&artifact.quest_id)
    .bind(artifact.commit_payload()?)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("quest proof write: {e}"))?;
    Ok(())
}

/// Additive receipt table `character_mail_claims` (Migration 026): der
/// canonicale Claim-Beleg ist die unveränderliche JSON des MailClaimArtifacts,
/// geschrieben in derselben Transaktion wie das Snapshot-Commit und das
/// Escrow-Löschen. Ein lockender Read entscheidet über Wiederholung anhand des
/// Inhalts, niemals allein über die Revision.
pub(crate) async fn load_mail_claim_proof(
    tx: &mut sqlx::Transaction<'_, MySql>,
    commit_id: &str,
) -> Result<Option<String>, String> {
    sqlx::query_scalar(
        "SELECT artifact_json FROM character_mail_claims WHERE commit_id = ? FOR UPDATE",
    )
    .bind(commit_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("mail claim proof read: {e}"))
}

/// Sperrt die zu claimende Mail-Zeile für die Dauer der Transaktion, damit
/// keine zwei parallelen Claims dieselbe Mail verbrauchen können. Lesestatus
/// (`unread`/`read`) ist hier ORTHOGONAL: eine gelesene Mail bleibt abholbar,
/// therefore die Lock never filters on `state`. A claimed Mail is gone (row
/// deleted) and recognized by the receipt, not by a state value.
pub(crate) async fn lock_mail_for_claim(
    tx: &mut sqlx::Transaction<'_, MySql>,
    character_id: &str,
    mail_id: &str,
) -> Result<Option<(String,)>, String> {
    sqlx::query_as::<_, (String,)>(
        "SELECT mail_id FROM character_mail WHERE mail_id = ? AND character_id = ? FOR UPDATE",
    )
    .bind(mail_id)
    .bind(character_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| format!("mail claim lock: {e}"))
}

/// Schreibt den Claim-Beleg (INSERT only, nie überschreiben).
pub(crate) async fn write_mail_claim_proof(
    tx: &mut sqlx::Transaction<'_, MySql>,
    commit_id: &str,
    character_id: i64,
    mail_id: &str,
    artifact_json: &str,
    created_at_ms: i64,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO character_mail_claims (commit_id, character_id, mail_id, artifact_json, created_at_ms) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(commit_id)
    .bind(character_id)
    .bind(mail_id)
    .bind(artifact_json)
    .bind(created_at_ms)
    .execute(&mut **tx)
    .await
    .map_err(|e| format!("mail claim proof write: {e}"))?;
    Ok(())
}

// ── Tests: DB-Fehlerklassifizierung (Audit 4.5, B3) ─────────────────────
//
// Nachweis an der TATSÄCHLICH verwendeten Logformatierung (`db_error_line`),
// nicht an einer nachgebauten Hilfsfunktion. Es ist **keine** echte Datenbank
// nötig: die Klassen werden aus `sqlx::Error`-Werten gebildet, die ohne
// Verbindung konstruierbar sind, und der Rohinhalt wird über einen
// markierten String geprüft.

#[cfg(test)]
mod db_error_log_tests {
    use super::*;

    /// Ein Rohfehler mit eindeutigem Markierungsstring. Taucht dieses
    /// Markierungszeichen in einer Logzeile auf, ist Rohinhalt ausgegeben.
    const MARK: &str = "RAWLEAKMARKER";

    fn marked_driver_error() -> sqlx::Error {
        sqlx::Error::AnyDriverError(Box::new(std::io::Error::other(MARK)))
    }

    // B3, Nachweis 1: die Zeile enthält Operation, Identität und Klasse —
    // und niemals den Rohfehler, weder als Text noch als SQL/DSN-Anteil.
    #[test]
    fn db_error_line_carries_operation_id_and_class_only() {
        let line = db_error_line("save_position", "42", DbErrorClass::Driver);
        assert_eq!(
            line, "db_error operation=save_position id=42 error_class=driver",
            "{line}"
        );
        for forbidden in [MARK, "SELECT", "UPDATE", "mysql://", "://", "err="] {
            assert!(!line.contains(forbidden), "verboten {forbidden:?}: {line}");
        }
    }

    // B3, Nachweis 2: ein markierter Rohfehler darf NICHT erscheinen. Der
    // Fehler wird ausschließlich auf seine Klasse abgebildet.
    #[test]
    fn marked_raw_error_never_reaches_the_log_line() {
        let e = marked_driver_error();
        let line = db_error_line("save_position", "42", db_error_class(&e));
        assert!(!line.contains(MARK), "Rohfehler im Log: {line}");
        assert!(!line.contains("io error"), "Rohfehler-Art im Log: {line}");
        // Operation und Klasse bleiben erkennbar.
        assert!(line.contains("operation=save_position"), "{line}");
        assert!(line.contains("error_class=driver"), "{line}");
    }

    // B3, Nachweis 3: die Zuordnung ist stabil und enthält keinen
    // Treibertext. Jede Klasse hat genau eine Schreibweise.
    #[test]
    fn error_classes_are_stable_and_closed() {
        let classes = [
            (DbErrorClass::Connect, "connect"),
            (DbErrorClass::Begin, "begin"),
            (DbErrorClass::Commit, "commit"),
            (DbErrorClass::Timeout, "timeout"),
            (DbErrorClass::Driver, "driver"),
            (DbErrorClass::Other, "other"),
        ];
        for (class, want) in classes {
            assert_eq!(class.as_str(), want);
            let line = db_error_line("op", "1", class);
            assert_eq!(
                line,
                format!("db_error operation=op id=1 error_class={want}")
            );
        }
    }

    // B3, Nachweis 4: `db_error_class` bildet einen markierten Fehler auf
    // eine Klasse ab, ohne Inhalt preiszugeben, und ist für gleiche
    // Eingaben deterministisch.
    #[test]
    fn error_class_mapping_is_deterministic_and_contentless() {
        let e = marked_driver_error();
        let first = db_error_class(&e);
        let second = db_error_class(&e);
        assert_eq!(first, second, "Zuordnung muss deterministisch sein");
        // AnyDriverError wird bewusst konservativ als `driver` geführt.
        assert_eq!(first, DbErrorClass::Driver);
        // Timeout-Pfad ohne Treibertext:
        let t = sqlx::Error::PoolTimedOut;
        assert_eq!(db_error_class(&t), DbErrorClass::Timeout);
    }

    // B3, Nachweis 5: die Identität läuft durch denselben Injektionsschutz
    // wie das Ablehnungslog. Ein serverseitiger Wert kann keine Zeile
    // erzeugen und kein Feld vortäuschen.
    #[test]
    fn db_error_line_escapes_and_bounds_the_identifier() {
        let line = db_error_line("op", "a\r\nb", DbErrorClass::Other);
        assert!(!line.contains('\r') && !line.contains('\n'), "{line}");
        assert!(line.contains("id=a\\x0d\\x0ab"), "{line}");
        // Genau vier durch Leerzeichen getrennte Felder: `db_error`,
        // `operation=`, `id=` und `error_class=`. Ein Identifier mit
        // Leerzeichen oder Umbruch kann kein zusätzliches Feld erzeugen.
        assert_eq!(line.split_whitespace().count(), 4, "{line}");
        // Gegenprobe: die Leerzeichen-Variante erzeugt ebenfalls kein Feld.
        let spaced = db_error_line("op", "a b", DbErrorClass::Other);
        assert_eq!(spaced.split_whitespace().count(), 4, "{spaced}");
        assert!(spaced.contains("id=a\\x20b"), "{spaced}");

        let long = db_error_line("op", &"x".repeat(500), DbErrorClass::Other);
        let id_field = long
            .split_whitespace()
            .find(|f| f.starts_with("id="))
            .expect("id-Feld");
        assert_eq!(
            id_field.chars().count(),
            3 + crate::security::REJECT_FIELD_MAX_CHARS + 1,
            "{id_field}"
        );
        assert!(id_field.ends_with('~'), "{long}");
        assert_eq!(long.split_whitespace().count(), 4, "{long}");
    }

    // B3, Regressionsgrenze: eine normale, unauffällige Zeile bleibt exakt
    // wie erwartet lesbar. Es wird keine Diagnoseinformation entfernt, die
    // zuvor als Feld enthalten war.
    #[test]
    fn db_error_line_normal_output_is_readable() {
        assert_eq!(
            db_error_line("save_npc_state", "17", DbErrorClass::Timeout),
            "db_error operation=save_npc_state id=17 error_class=timeout"
        );
        assert_eq!(
            db_error_line("save_idia_commit", "42", DbErrorClass::Commit),
            "db_error operation=save_idia_commit id=42 error_class=commit"
        );
    }

    // ── Restbefund R-1: Freitext `loot_entries.kind` in der Ladezeile ──────
    //
    // Die Testaussage ist bewusst eng gefasst: geprueft wird die **tatsaechlich
    // verwendete Logformatierung** — also exakt das Formatargument der
    // Produktionsstelle in `load_loot_tables`, gerendert mit `reject_field`.
    //
    // Es wird **nicht** behauptet, die Produktionsstelle sei hiermit
    // ausgefuehrt worden: sie braucht einen DB-Pool. Der Nachweis, dass die
    // Stelle `reject_field` verwendet, ist ein **statischer Aufrufnachweis**
    // (Fundstelle in `load_loot_tables`), kein Testlauf. Eine kuenstliche
    // Baseline-Reproduktion wird ausdruecklich **nicht** behauptet.

    /// Rendert die Loot-Art-Zeile exakt so, wie die Produktionsstelle es tut.
    fn loot_kind_line(id: i64, kind: &str) -> String {
        format!(
            "Loot-Eintrag {id}: unbekannter kind '{}'; übersprungen",
            crate::security::reject_field(kind)
        )
    }

    /// Grundinvariante: die Zeile bleibt EINZeilig, ohne Steuerzeichen, und
    /// behaelt ihre feste Feldstruktur. Der Freitextwert darf kein
    /// zusaetzliches Feld erzeugen: die Zahl der Leerzeichen-getrennten
    /// Felder muss unabhaengig vom Wert immer dieselbe sein (hier sechs:
    /// `Loot-Eintrag`, `<id>:`, `unbekannter`, `kind`, `'<wert>';`,
    /// `uebersprungen`).
    fn assert_loot_kind_line_single_field(id: i64, kind: &str) -> String {
        let line = loot_kind_line(id, kind);
        for bad in ['\n', '\r'] {
            assert!(!line.contains(bad), "Zeilenumbruch in {line:?}");
        }
        for bad in ['\u{0}', '\u{7}', '\u{1b}', '\u{7f}'] {
            assert!(!line.contains(bad), "Steuerzeichen in {line:?}");
        }
        assert_eq!(
            line.split_whitespace().count(),
            6,
            "Feldzahl geaendert: {line:?}"
        );
        assert!(line.starts_with(&format!("Loot-Eintrag {id}: unbekannter kind '")));
        assert!(line.ends_with("'; übersprungen"), "{line:?}");
        line
    }

    // R-1, Nachweis 1: CR/LF im Freitext erzeugen KEINE zweite Logzeile.
    #[test]
    fn loot_kind_value_escapes_crlf_and_stays_one_line() {
        let line = assert_loot_kind_line_single_field(
            7,
            "item\r\nFAKE db_error operation=logout id=1 error_class=driver",
        );
        assert!(line.contains("\\x0d\\x0a"), "CR/LF nicht escaped: {line:?}");
        // Der vorgetaeuschte Inhalt ist noch lesbar, aber harmlos als Text:
        // auch seine Leerzeichen sind escaped, sodass er kein Feld erzeugt.
        assert!(line.contains("FAKE\\x20db_error"), "{line:?}");
        assert!(
            !line.contains(" FAKE"),
            "un-escapetes Feld im Log: {line:?}"
        );
    }

    // R-1, Nachweis 2: Leerzeichen und Backslash werden escaped, sodass der
    // Wert kein zusaetzliches Feld erzeugen und keine Escape-Sequente
    // vortaeuschen kann.
    #[test]
    fn loot_kind_value_escapes_space_and_backslash() {
        let line = assert_loot_kind_line_single_field(7, "a b c");
        assert!(line.contains("a\\x20b\\x20c"), "{line:?}");

        let line = assert_loot_kind_line_single_field(7, "a\\x0db");
        // Der echte Backslash wird doppelt escaped; die vorgetaeuschte
        // Steuerzeichen-Darstellung bleibt deshalb als Text erkennbar.
        assert!(line.contains("a\\\\x0db"), "{line:?}");
        assert!(!line.contains('\u{0}'), "{line:?}");
    }

    // R-1, Nachweis 3: ein ueberlanger Unicode-Freitext wird zeichenweise auf
    // 64 Zeichen gekuerzt, die Zeile bleibt einzeilig und gueltiges UTF-8.
    #[test]
    fn loot_kind_value_bounds_long_unicode_without_splitting_a_char() {
        let raw = "ü".repeat(crate::security::REJECT_FIELD_MAX_CHARS + 40);
        let line = assert_loot_kind_line_single_field(7, &raw);

        // Der geklammerte Wert ist der Teil zwischen dem ersten und dem letzten
        // einfachen Anfuehrungszeichen.
        let value = line
            .split_once("kind '")
            .and_then(|(_, rest)| rest.rsplit_once("';"))
            .map(|(v, _)| v)
            .expect("Wert zwischen den Anfuehrungszeichen");
        assert_eq!(
            value.chars().count(),
            crate::security::REJECT_FIELD_MAX_CHARS + 1,
            "Wert nicht auf 64 Zeichen + Marker begrenzt: {value:?}"
        );
        assert!(value.ends_with('~'), "Marker fehlt: {value:?}");
        assert_eq!(
            value.chars().filter(|c| *c == 'ü').count(),
            crate::security::REJECT_FIELD_MAX_CHARS,
            "Mehrbytezeichen mittig abgeschnitten: {value:?}"
        );
    }

    // R-1, Regressionsgrenze: der NORMALE Fall bleibt unveraendert lesbar. Ein
    // unbekannter, aber harmloser Wert erscheint weiterhin im Klartext; die
    // Validierung selbst wird davon nicht beruehrt.
    #[test]
    fn loot_kind_line_normal_output_is_unchanged() {
        assert_eq!(
            loot_kind_line(3, "bogus"),
            "Loot-Eintrag 3: unbekannter kind 'bogus'; übersprungen"
        );
        // Ein realer Wert wird weiterhin akzeptiert, der unbekannte weiterhin
        // abgelehnt — die Zeile entsteht dann gar nicht erst.
        assert!(crate::loot::LootKind::from_db("item").is_some());
        assert!(crate::loot::LootKind::from_db("bogus").is_none());
    }

    // ── Additive Konsumable-Effect loader (Migration 024, NULL-safe) ──────
    // Pure conversion test — NO SQL/DB decode is claimed here (no DB run).

    #[test]
    fn consumable_effect_both_null_means_no_effect() {
        // A plain/old definition (both columns NULL) → no effect, no default.
        assert_eq!(consumable_effect_from_db(None, None), (None, None));
    }

    #[test]
    fn consumable_effect_heal_value_with_null_mana() {
        assert_eq!(consumable_effect_from_db(Some(30), None), (Some(30), None));
    }

    #[test]
    fn consumable_effect_null_heal_with_mana_value() {
        assert_eq!(consumable_effect_from_db(None, Some(25)), (None, Some(25)));
    }

    #[test]
    fn consumable_effect_invalid_values_are_not_invented() {
        // 0 / negative are NOT turned into a positive effect (→ None).
        assert_eq!(consumable_effect_from_db(Some(0), None), (None, None));
        assert_eq!(consumable_effect_from_db(Some(-5), None), (None, None));
        assert_eq!(consumable_effect_from_db(None, Some(0)), (None, None));
        assert_eq!(consumable_effect_from_db(None, Some(-7)), (None, None));
        // A positive value is carried through unchanged (no clamping).
        assert_eq!(consumable_effect_from_db(Some(1), None), (Some(1), None));
    }

    #[test]
    fn consumable_effect_loader_maps_into_definition_and_validates() {
        // The loader result feeds ItemDefinition; the positivity/uniqueness
        // rule stays enforced in item.rs (validate + consumable_effect).
        let (h, m) = consumable_effect_from_db(Some(30), None);
        let mut def = crate::item::ItemDefinition::new(
            "hp_potion",
            "Heiltrank",
            crate::item::ItemCategory::Potion,
        );
        def.heal_amount = h;
        def.mana_amount = m;
        assert!(def.validate().is_ok());
        assert_eq!(def.consumable_effect(), Some((crate::item::ConsumableKind::Heal, 30)));
        // Both-NULL → not a consumable.
        let (h, m) = consumable_effect_from_db(None, None);
        let mut plain = crate::item::ItemDefinition::new(
            "hp_potion",
            "Heiltrank",
            crate::item::ItemCategory::Potion,
        );
        plain.heal_amount = h;
        plain.mana_amount = m;
        assert_eq!(plain.consumable_effect(), None);
    }

    // ── Additive Ausrüstungs-Achsen loader (Migration 029, NULL-safe) ──────
    // Pure conversion test — NO SQL/DB decode is claimed here (no DB run).

    #[test]
    fn item_definition_select_und_from_row_mapping_sind_deckungsgleich() {
        // Der Haupt-SELECT (21 Spalten) und ItemDefinitionRow::from_row müssen
        // dieselben Spaltennamen führen: sonst scheitert der Decode eines
        // Achsenwerts erst zur Laufzeit. Reine Quelltextprüfung — keine DB.
        let sql = ITEM_DEFINITIONS_SQL
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let columns = sql
            .split_once("SELECT ")
            .and_then(|(_, rest)| rest.split_once(" FROM item_definitions"))
            .map(|(cols, _)| cols)
            .expect("SELECT … FROM item_definitions");
        let cols: Vec<String> = columns
            .split(',')
            .map(|c| c.trim().trim_matches('`').to_string())
            .collect();
        assert_eq!(cols.len(), 21, "21 Spalten inkl. Achsen und Kampfwerte");
        for expected in [
            "equip_subtype",
            "handling",
            "weapon_type",
            "skill_defense_shield",
            "skill_defense_magic",
            "set_key",
        ] {
            assert!(cols.iter().any(|c| c == expected), "{expected} im SELECT");
        }
        let source = include_str!("db.rs");
        let mapping = source
            .split_once("impl sqlx::FromRow<'_, sqlx::mysql::MySqlRow> for ItemDefinitionRow")
            .and_then(|(_, rest)| rest.split_once("\n}"))
            .map(|(body, _)| body)
            .expect("ItemDefinitionRow::from_row fehlt");
        for col in &cols {
            assert!(
                mapping.contains(&format!("try_get(\"{col}\")")),
                "Spalte {col} wird im Loader nicht gemappt"
            );
        }
    }

    #[test]
    fn equip_axes_values_pass_through_unchanged() {
        // Gesetzte Achsenwerte werden unverändert durchgereicht (keine
        // Normalisierung, kein Default, keine Umdeutung von weapon_type).
        assert_eq!(
            equip_axes_from_db(Some("sword".into()), Some("one_handed".into())),
            (Some("sword".to_string()), Some("one_handed".to_string()))
        );
        // Einzel-NULL bleibt NULL → bei ausrüstbarer Kategorie unten Fehler.
        assert_eq!(
            equip_axes_from_db(Some("shield".into()), None),
            (Some("shield".to_string()), None)
        );
        assert_eq!(
            equip_axes_from_db(None, Some("none".into())),
            (None, Some("none".to_string()))
        );
        assert_eq!(equip_axes_from_db(None, None), (None, None));
    }

    #[test]
    fn equip_axes_loader_roundtrip_feeds_definition_and_validates() {
        // Row → equip_axes_from_db → ItemDefinition → validate (der Loader
        // überspringt ungültige Zeilen wie bisher, Loggen inbegriffen).
        // Gültige Waffenreihe (sword + one_handed) überlebt den Roundtrip …
        let (st, hd) = equip_axes_from_db(Some("sword".into()), Some("one_handed".into()));
        let mut waffe = crate::item::ItemDefinition::new(
            "eisenschwert",
            "Eisenschwert",
            crate::item::ItemCategory::Weapon,
        );
        waffe.weapon_type = Some("one_hand_sword".into());
        waffe.equip_subtype = st;
        waffe.handling = hd;
        assert!(waffe.validate().is_ok());
        assert_eq!(waffe.equip_subtype.as_deref(), Some("sword"));
        assert_eq!(waffe.handling.as_deref(), Some("one_handed"));
        // … Rohstoff-Zeile mit NULL/NULL validiert unverändert (Bestand), …
        let (st, hd) = equip_axes_from_db(None, None);
        let material = crate::item::ItemDefinition {
            equip_subtype: st,
            handling: hd,
            ..crate::item::ItemDefinition::new(
                "wolf_hide",
                "Wolfsfell",
                crate::item::ItemCategory::RawMaterial,
            )
        };
        assert!(material.validate().is_ok());
        // … eine Rüstungszeile ohne Achsen (Bestand-NULL) wird dagegen
        // fail-closed abgelehnt und vom Loader übersprungen.
        let (st, hd) = equip_axes_from_db(None, None);
        let mut rustung = crate::item::ItemDefinition::new(
            "kettenhelm",
            "Kettenhelm",
            crate::item::ItemCategory::Armor,
        );
        rustung.equip_subtype = st;
        rustung.handling = hd;
        assert!(rustung.validate().is_err());
        // Unbekannter Achsenwert aus einer Zeile → Validierungsfehler.
        let (st, hd) = equip_axes_from_db(Some("Kopf".into()), Some("none".into()));
        let mut bogus = crate::item::ItemDefinition::new(
            "kettenhelm",
            "Kettenhelm",
            crate::item::ItemCategory::Armor,
        );
        bogus.equip_subtype = st;
        bogus.handling = hd;
        assert!(bogus.validate().is_err());
    }
}
