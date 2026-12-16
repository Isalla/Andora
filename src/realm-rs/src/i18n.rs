// i18n — serverseitiger Key-Resolver für Systemzeilen
// (i18n/README.md „Serverseitige Systemzeilen“, docs/Lua-Scripting-System.md §24.4).
//
// Grundregel: **Der Realm übersetzt nicht.** Er kennt ausschließlich den Master
// (`i18n/en.json`) und ist damit autoritativ darüber, WELCHER Key in eine
// Spielermeldung gehört: ein unbekannter Key, eine falsche Argumentmenge oder
// ein injectionfähiger Wert wird abgelehnt, bevor ein Frame den Server verlässt.
// Die Übersetzung bleibt beim Client mit der dokumentierten Fallback-Kette
// (gewähltes Locale → `en` → Key-Name).
//
// Kein erfundener Datenpfad: ohne konfiguriertes `I18N_ROOT` ist der Resolver
// inaktiv, und der Key-Weg ist dann schlicht nicht benutzbar (Ablehnung statt
// Raten). Rohtext-Meldungen (`{text}`) brauchen den Resolver nicht.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use serde_json::{Map as JsonMap, Value as Json};

/// Der Master ist die einzige Locale-Datei, die der Realm liest.
pub const MASTER_LOCALE: &str = "en";
/// Die unterstützten Locales (`i18n/README.md`); nur `en` ist für den Realm
/// inhaltlich maßgeblich, die übrigen dienen dem Startbericht.
pub const SUPPORTED_LOCALES: [&str; 4] = ["de", "en", "zh-Hans", "zh-Hant"];

/// Grenzen des Katalogs (Plausibilität, keine Spieregeln).
pub const MAX_KEY_LEN: usize = 128;
pub const MAX_VALUE_BYTES: usize = 4096;
pub const MAX_PLACEHOLDER_LEN: usize = 32;
pub const MAX_PLACEHOLDERS: usize = 8;
/// Grenze eines einzelnen Arguments (Zeichen, kein ganzer Satz).
pub const MAX_ARG_BYTES: usize = 64;

/// Startbericht einer Locale-Datei (reine Betreiber-Information).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleReport {
    pub locale: String,
    /// Anzahl gelesener Keys (`0` bei Fehler/fehlender Datei).
    pub keys: usize,
    /// Keys, die im Master stehen, hier aber fehlen (erlaubt, Fallback nach `en`).
    pub missing: usize,
    /// Keys, die hier stehen, aber **nicht** im Master (kann niemand auflösen).
    pub unknown: usize,
    /// Les-/Parsefehler dieser Datei; der Master-Fehler ist ein Startfehler.
    pub error: Option<String>,
}

/// Key-Katalog aus dem Master: Key → Platzhalternamen (in Erscheinungordre).
#[derive(Debug, Clone)]
pub struct Catalog {
    master: BTreeMap<String, Vec<String>>,
    reports: Vec<LocaleReport>,
}

impl Catalog {
    /// Lädt `<root>/en.json` als Master und meldet die übrigen Locales.
    /// Ein Master-Fehler ist ein Fehler (der Aufrufer entscheidet über den
    /// Start); Fehler in Nicht-Master-Locales sind nur Bericht.
    pub fn load(root: &Path) -> Result<Self, String> {
        let master_path = root.join(format!("{MASTER_LOCALE}.json"));
        let raw = std::fs::read_to_string(&master_path)
            .map_err(|e| format!("i18n-Master {} lesen: {e}", master_path.display()))?;
        let master = parse_master(&raw)
            .map_err(|e| format!("i18n-Master {}: {e}", master_path.display()))?;

        let mut reports = vec![LocaleReport {
            locale: MASTER_LOCALE.into(),
            keys: master.len(),
            missing: 0,
            unknown: 0,
            error: None,
        }];
        for locale in SUPPORTED_LOCALES {
            if locale == MASTER_LOCALE {
                continue;
            }
            reports.push(report_locale(root, locale, &master));
        }
        Ok(Self { master, reports })
    }

    pub fn master_keys(&self) -> usize {
        self.master.len()
    }

    pub fn reports(&self) -> &[LocaleReport] {
        &self.reports
    }

    /// Key im Master bekannt?
    pub fn has(&self, key: &str) -> bool {
        self.master.contains_key(key)
    }

    /// Die Platzhalternamen des Mastertextes (ohne Duplikate).
    pub fn placeholders(&self, key: &str) -> Option<&[String]> {
        self.master.get(key).map(|v| v.as_slice())
    }

    /// Prüft `args` gegen die Platzhalter des Mastertextes und normalisiert sie
    /// zu einem Objekt aus Strings (der Client muss nicht raten, welcher
    /// JSON-Typ kommt). Rückgabe: `None`, wenn der Text keine Platzhalter hat.
    pub fn normalize_args(
        &self,
        key: &str,
        args: Option<&Json>,
    ) -> Result<Option<JsonMap<String, Json>>, String> {
        let required: &[String] = self
            .placeholders(key)
            .ok_or_else(|| format!("unbekannter i18n-Key '{key}'"))?;
        let given = match args {
            None | Some(Json::Null) => None,
            Some(Json::Object(map)) => Some(map.clone()),
            Some(other) => {
                return Err(format!(
                    "args müssen ein Objekt sein, sind {}",
                    type_name(other)
                ))
            }
        };

        if required.is_empty() {
            if given.as_ref().map(|m| !m.is_empty()).unwrap_or(false) {
                return Err(format!(
                    "'{key}' hat keine Platzhalter, args enthalten {}",
                    given.unwrap_or_default().len()
                ));
            }
            return Ok(None);
        }

        let given = given.ok_or_else(|| format!("'{key}' erwartet args für {required:?}"))?;
        let mut out = JsonMap::new();
        for name in required {
            let value = given
                .get(name)
                .ok_or_else(|| format!("'{key}' fehlt Argument '{name}'"))?;
            let text = arg_text(name, value)?;
            out.insert(name.clone(), Json::String(text));
        }
        for extra in given.keys() {
            if !required.iter().any(|n| n == extra) {
                return Err(format!("'{key}' hat kein Platzhalter '{extra}'"));
            }
        }
        Ok(Some(out))
    }
}

/// Ein Argument: String oder Zahl, ≤ 64 Zeichen, ohne Steuerzeichen und ohne
/// geschweifte Klammern (ein Arg darf nie wie ein Platzhalter aussehen, sonst
/// könnte eine naive Client-Substitution ihn erneut ersetzen).
fn arg_text(name: &str, value: &Json) -> Result<String, String> {
    let text = match value {
        Json::String(s) => s.clone(),
        Json::Number(n) => n.to_string(),
        other => {
            return Err(format!(
                "Argument '{name}' hat den Typ {}",
                type_name(other)
            ))
        }
    };
    if text.is_empty() || text.trim().is_empty() {
        return Err(format!("Argument '{name}' ist leer"));
    }
    if text.len() > MAX_ARG_BYTES {
        return Err(format!(
            "Argument '{name}' ist {} Bytes (max. {MAX_ARG_BYTES})",
            text.len()
        ));
    }
    if text.chars().any(|c| c.is_control()) {
        return Err(format!("Argument '{name}' enthält Steuerzeichen"));
    }
    if text.contains('{') || text.contains('}') {
        return Err(format!("Argument '{name}' enthält geschweifte Klammern"));
    }
    Ok(text.trim().to_string())
}

/// Master-Datei: flaches Objekt aus String-Werten, gültige Key- und
/// Platzhalternamen. Jeder Verstoß nennt den betroffenen Key.
fn parse_master(raw: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let doc: Json = serde_json::from_str(raw).map_err(|e| format!("JSON ungültig: {e}"))?;
    let obj = doc
        .as_object()
        .ok_or_else(|| format!("Master muss ein Objekt sein, ist {}", type_name(&doc)))?;
    if obj.is_empty() {
        return Err("Master ist leer".to_string());
    }
    let mut out = BTreeMap::new();
    for (key, value) in obj {
        check_key_name(key)?;
        let text = value
            .as_str()
            .ok_or_else(|| format!("'{key}': Wert ist {}", type_name(value)))?;
        if text.is_empty() {
            return Err(format!("'{key}': leerer Wert"));
        }
        if text.len() > MAX_VALUE_BYTES {
            return Err(format!(
                "'{key}': Wert ist {} Bytes (max. {MAX_VALUE_BYTES})",
                text.len()
            ));
        }
        out.insert(key.clone(), placeholders(text)?);
    }
    Ok(out)
}

/// Bericht (kein Fehler) über eine Nicht-Master-Locale.
fn report_locale(
    root: &Path,
    locale: &str,
    master: &BTreeMap<String, Vec<String>>,
) -> LocaleReport {
    let path = root.join(format!("{locale}.json"));
    let fail = |e: String| LocaleReport {
        locale: locale.into(),
        keys: 0,
        missing: 0,
        unknown: 0,
        error: Some(e),
    };
    let raw = match std::fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) => return fail(format!("Datei fehlt: {e}")),
    };
    let doc = match serde_json::from_str::<Json>(&raw) {
        Ok(d) => d,
        Err(e) => return fail(format!("JSON ungültig: {e}")),
    };
    let obj = match doc.as_object() {
        Some(o) => o,
        None => return fail(format!("Objekt erwartet, ist {}", type_name(&doc))),
    };
    let mut unknown = 0usize;
    for key in obj.keys() {
        if !master.contains_key(key) {
            unknown += 1;
        }
    }
    let missing = master.keys().filter(|k| !obj.contains_key(*k)).count();
    LocaleReport {
        locale: locale.into(),
        keys: obj.len(),
        missing,
        unknown,
        error: None,
    }
}

/// Key-Form: `[A-Za-z0-9_.:-]{1,128}` — dieselbe Form, die der Master in
/// `i18n/*.json` verwendet, damit Keys in Log, Frame und Client gleich
/// aussehen und ein Key nie Log-Injection trägt.
pub fn check_key_name(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_KEY_LEN {
        return Err(format!(
            "Key-Name hat die Länge {} (max. {MAX_KEY_LEN})",
            key.len()
        ));
    }
    if !key
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
    {
        return Err(format!("Key '{key}' enthält unerlaubte Zeichen"));
    }
    Ok(())
}

/// Platzhalter eines Textes: `{name}` mit `[a-z0-9_]{1,32}`, Duplikate zählen
/// einmal. Eine einzelne Klammer ist ein kaputter Text → Fehler.
fn placeholders(text: &str) -> Result<Vec<String>, String> {
    let bytes = text.as_bytes();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let rest = &bytes[i + 1..];
                let end = rest
                    .iter()
                    .position(|b| *b == b'}')
                    .ok_or_else(|| format!("Platzhalter ohne '}}' in: {text}"))?;
                let name = &text[i + 1..i + 1 + end];
                if name.is_empty() || name.len() > MAX_PLACEHOLDER_LEN {
                    return Err(format!("Platzhalter '{{{name}}}' hat keine gültige Länge"));
                }
                if !name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
                {
                    return Err(format!("Platzhalter '{{{name}}}' hat keine gültige Form"));
                }
                if !out.iter().any(|n| n == name) {
                    out.push(name.to_string());
                }
                i += end + 2;
            }
            b'}' => return Err(format!("einzelnes '}}' in: {text}")),
            // UTF-8-Fortsetzungsbtes sind >= 0x80, deshalb ist das Hier-Weiter-
            // rücken um ein Byte immer zeichengrenzentreu.
            _ => i += 1,
        }
    }
    if out.len() > MAX_PLACEHOLDERS {
        return Err(format!(
            "{} Platzhalter (max. {MAX_PLACEHOLDERS})",
            out.len()
        ));
    }
    Ok(out)
}

fn type_name(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "bool",
        Json::Number(_) => "zahl",
        Json::String(_) => "string",
        Json::Array(_) => "array",
        Json::Object(_) => "objekt",
    }
}

/// Prozessweiter Katalog (eine Key-Tabelle pro Realm-Prozess, wie die
/// Lua-Kaskade). Ohne `I18N_ROOT` ist er nie gesetzt.
static GLOBAL: OnceLock<Catalog> = OnceLock::new();

/// Setzt den Katalog (einmalig; weitere Aufrufe werden ignoriert).
pub fn set_global(catalog: Catalog) -> bool {
    GLOBAL.set(catalog).is_ok()
}

pub fn global() -> Option<&'static Catalog> {
    GLOBAL.get()
}

/// Start-Hilfe für `main.rs`: lädt bei gesetztem Root, sonst inaktiv.
/// Ein Konfigurationsfehler ist ein Fehler des Aufrufers (Realm-Start bricht
/// ab — eine ausdrücklich eingeschaltete Einrichtung wird nicht still
/// übergangen).
pub fn init(root: &str) -> Result<Option<usize>, String> {
    let trimmed = root.trim();
    if trimmed.is_empty() {
        log::info!("i18n: I18N_ROOT leer — Key-Resolver inaktiv (nur Rohtext-Zeilen)");
        return Ok(None);
    }
    let catalog = Catalog::load(Path::new(trimmed))?;
    for report in catalog.reports() {
        match &report.error {
            Some(e) => log::warn!(
                "i18n: locale {}: {e} (nicht maßgeblich — der Client fällt auf '{}' zurück)",
                report.locale,
                MASTER_LOCALE
            ),
            None => log::info!(
                "i18n: locale {} = {} keys (fehlend ggü. master: {}, nicht im master: {})",
                report.locale,
                report.keys,
                report.missing,
                report.unknown
            ),
        }
    }
    let keys = catalog.master_keys();
    if !set_global(catalog) {
        log::warn!("i18n: Katalog bereits registriert — weiterer Katalog verworfen");
    }
    Ok(Some(keys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "andora-i18n-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn catalog_with(master: &str) -> Catalog {
        let dir = temp_dir("catalog");
        std::fs::write(dir.join("en.json"), master).unwrap();
        Catalog::load(&dir).expect("Master lädt")
    }

    /// Der Master ist die einzige maßgebliche Datei; die übrigen Locales werden
    /// nur berichtet (Umfang, fehlende und fremde Keys).
    #[test]
    fn loads_master_and_reports_other_locales() {
        let dir = temp_dir("locales");
        std::fs::write(
            dir.join("en.json"),
            r#"{"hello":"Hello","welcome":"Welcome {name}","raid":"Raid {name} started"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("de.json"), r#"{"hello":"Hallo"}"#).unwrap();
        let cat = Catalog::load(&dir).unwrap();
        assert_eq!(cat.master_keys(), 3);
        assert_eq!(cat.placeholders("welcome").map(|v| v.len()), Some(1));
        assert_eq!(cat.placeholders("hello").map(|v| v.len()), Some(0));
        let reports = cat.reports();
        let de = reports.iter().find(|r| r.locale == "de").unwrap();
        assert_eq!((de.keys, de.missing, de.unknown), (1, 2, 0));
        // zh-Dateien fehlen hier bewusst: gemeldeter Fehler, kein Ladeabbruch.
        let zh = reports.iter().find(|r| r.locale == "zh-Hans").unwrap();
        assert!(zh.error.is_some());
        assert_eq!(reports.iter().find(|r| r.locale == "en").unwrap().keys, 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Ein kaputter/unlesbarer Master ist ein Fehler (der Aufrufer bricht den
    /// Start ab), eine fremde Locale ist nur ein Bericht.
    #[test]
    fn broken_master_is_an_error_broken_locale_is_a_report() {
        for bad in [
            "{ not json",
            r#"["array statt objekt"]"#,
            "{}",
            r#"{"ok":42}"#,
            r#"{"ok":""}"#,
            r#"{"ok":"Text {mit leer"}"#,
            r#"{"ok":"{GROSS}"}"#,
            r#"{"ok":"}"}"#,
            r#"{"ok":"{platzhalter_name_der_sicherlich_laenger_als_zweiunddreissig_zeichen_ist}"}"#,
            r#"{"leer{  }x":"text"}"#,
            r#"{"":"leerer key"}"#,
        ] {
            let dir = temp_dir("bad-master");
            std::fs::write(dir.join("en.json"), bad).unwrap();
            assert!(Catalog::load(&dir).is_err(), "Master muss ablehnen: {bad}");
        }
        let dir = temp_dir("bad-locale");
        std::fs::write(dir.join("en.json"), r#"{"ok":"text"}"#).unwrap();
        std::fs::write(dir.join("de.json"), "kein json").unwrap();
        let cat = Catalog::load(&dir).expect("Nicht-Master-Fehler bricht nichts ab");
        let de = cat.reports().iter().find(|r| r.locale == "de").unwrap();
        assert!(de.error.is_some());
    }

    /// Doppele Platzhalter zählen einmal; Zahlen sind als Platzhalter erlaubt.
    #[test]
    fn placeholder_extraction_is_ordered_and_deduplicated() {
        let cat = catalog_with(
            r#"{"a":"{b} und {a} und {b}","b":"x{c1}y","c":"{a}{b}{c}{d}{e}{f}{g}{h}"}"#,
        );
        assert_eq!(cat.placeholders("a").unwrap(), ["b", "a"]);
        assert_eq!(cat.placeholders("b").unwrap(), ["c1"]);
        assert_eq!(cat.placeholders("c").unwrap().len(), 8);
        // Ein neunter Platzhalter wäre eine Format-Überschreitung.
        let dir = temp_dir("too-many");
        std::fs::write(
            dir.join("en.json"),
            r#"{"c":"{a}{b}{c}{d}{e}{f}{g}{h}{i}"}"#,
        )
        .unwrap();
        assert!(Catalog::load(&dir).is_err());
    }

    /// Args müssen GENAU die Platzhalter abdecken; normalisiert wird zu Strings.
    #[test]
    fn args_must_match_placeholders_exactly() {
        let cat = catalog_with(r#"{"plain":"nackt","one":"Hallo {name}","two":"{a}/{b}"}"#);
        // Passend (Zahl wird zum String).
        let ok = cat
            .normalize_args("one", Some(&json!({"name": 42})))
            .unwrap()
            .expect("args vorhanden");
        assert_eq!(ok["name"], Json::String("42".into()));
        assert_eq!(
            cat.normalize_args("two", Some(&json!({"a": "x", "b": "y"})))
                .unwrap()
                .map(|m| m.len()),
            Some(2)
        );
        for (key, args, grund) in [
            ("one", json!({}), "fehlendes Argument"),
            (
                "one",
                json!({"name": "x", "extra": "y"}),
                "überzähliges Argument",
            ),
            ("one", json!({"name": {"t": 1}}), "falscher Typ objekt"),
            ("one", json!({"name": true}), "falscher Typ bool"),
            ("one", json!({"name": null}), "falscher Typ null"),
            ("one", json!({"name": ""}), "leer"),
            ("one", json!({"name": "   "}), "nur leerzeichen"),
            ("one", json!({"name": "a\nb"}), "steuerzeichen"),
            ("one", json!({"name": "{b}"}), "geschweifte klammer"),
            ("one", json!({"name": "x".repeat(65)}), "zu lang"),
            ("one", json!("text statt objekt"), "args sind kein objekt"),
            ("plain", json!({"x": "y"}), "args ohne platzhalter"),
        ] {
            let err = cat
                .normalize_args(key, Some(&args))
                .err()
                .unwrap_or_else(|| panic!("{grund}: musste ablehnen ({args})"));
            assert!(!err.is_empty(), "{grund}: Grund fehlt");
        }
        // args dürfen fehlen, wenn der Text keine Platzhalter hat.
        assert!(cat.normalize_args("plain", None).unwrap().is_none());
        assert!(cat
            .normalize_args("plain", Some(&json!({})))
            .unwrap()
            .is_none());
        // Fehlende args bei Platzhalter-Text: abgelehnt.
        assert!(cat.normalize_args("two", None).is_err());
        // Unbekannter Key.
        assert!(cat
            .normalize_args("fremd", Some(&json!({"a": "x"})))
            .is_err());
    }

    /// `has` ist die einzige Master-Prüfung des Realm — Übersetzung passiert
    /// anderweitig.
    #[test]
    fn has_only_reflects_the_master() {
        let dir = temp_dir("has");
        std::fs::write(dir.join("en.json"), r#"{"known":"ja"}"#).unwrap();
        std::fs::write(dir.join("de.json"), r#"{"only_de":"nur deutsch"}"#).unwrap();
        let cat = Catalog::load(&dir).unwrap();
        assert!(cat.has("known"));
        assert!(!cat.has("only_de"), "ein Nur-Deutsch-Key ist nicht sendbar");
        let de = cat.reports().iter().find(|r| r.locale == "de").unwrap();
        assert_eq!(de.unknown, 1, "berichteter Fremdschlüssel");
    }

    /// Der echte Repo-Master lädt (der Resolver muss mit dem tatsächlichen
    /// Bestand arbeiten können, nicht nur mit Mustern).
    #[test]
    fn real_repository_master_loads() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../i18n");
        let cat = Catalog::load(&root).expect("i18n/en.json im Repo lädt");
        assert!(
            cat.master_keys() > 300,
            "Masterumfang: {}",
            cat.master_keys()
        );
        assert!(cat.has("raid_started"));
        assert_eq!(cat.placeholders("raid_started").unwrap(), ["name"]);
        assert!(cat.has("game_title"));
    }

    /// Key-Formgrenze.
    #[test]
    fn key_name_rules() {
        assert!(check_key_name("quest.tc_q_wolves.accepted").is_ok());
        assert!(check_key_name("a:b-c_d.0").is_ok());
        assert!(check_key_name("mit leer").is_err());
        assert!(check_key_name("uñicode").is_err());
        assert!(check_key_name(&"x".repeat(MAX_KEY_LEN + 1)).is_err());
    }
}
