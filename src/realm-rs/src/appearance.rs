// appearance — Appearance-Werte der Charaktererstellung Stufe 2 (L4)
// (docs/Charaktererstellung_und_Charakterdarstellung.md, Abschnitt
// „Umsetzung Charaktererstellung Stufe 2 (L4)", 16.12.2026).
//
// Der Server kennt ausschließlich abstrakte Variantennummern: Was
// Haarvariante 2 bedeutet, entscheidet der Client („Serverseitige
// Charakterdaten"). Dieses Modul validiert fail-closed beim Anlegen und
// baut die Auslieferungsobjekte (GET /characters, SPAWN). Es enthält
// bewusst keinerlei Semantik, Asset- oder Set-Namen.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Die kanonischen, kleingeschriebenen Geschlechtswerte (abgeschlossene
/// Menge — ein anderer Wert ist eine Ablehnung, kein Nachschlagen).
pub const GENDERS: [&str; 2] = ["male", "female"];

/// Appearance eines Charakters: gespeicherte, geprüfte Werte.
/// Default ist der Bestandswert „nicht gesetzt" (leeres Geschlecht,
/// alle Varianten 0) — vorhandene Charaktere und alte Clients.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Appearance {
    pub gender: String,
    pub body: u16,
    pub face: u16,
    pub hair: u16,
    pub hair_color: u16,
    pub skin: u16,
}

/// Ganzzahlige Variante im erlaubten Bereich 0…255 (technische
/// Obergrenze des Variante-Drahts; Bruchzahlen und Vorzeichen sind
/// keine Varianten).
fn variant(v: &Value) -> Option<u16> {
    let n = v.as_i64()?;
    (0..=255).contains(&n).then_some(n as u16)
}

/// Prüft das Anlage-Objekt `appearance`: **alle sechs** Felder müssen
/// vorhanden und gültig sein (ganz oder gar nicht — kein Teilersatz).
pub fn parse(src: &Value) -> Option<Appearance> {
    let gender = src.get("gender")?.as_str()?;
    if !GENDERS.contains(&gender) {
        return None;
    }
    Some(Appearance {
        gender: gender.to_string(),
        body: variant(src.get("body")?)?,
        face: variant(src.get("face")?)?,
        hair: variant(src.get("hair")?)?,
        hair_color: variant(src.get("hair_color")?)?,
        skin: variant(src.get("skin")?)?,
    })
}

/// Baut das Auslieferungsobjekt (Drahtnamen = Doku-Feldnamen).
pub fn to_json(a: &Appearance) -> Value {
    json!({
        "gender": a.gender,
        "body": a.body,
        "face": a.face,
        "hair": a.hair,
        "hair_color": a.hair_color,
        "skin": a.skin,
    })
}

/// Überführt geladene DB-Werte in die Struktur. Negative Werte können
/// nur aus Bestandszeilen stammen (Spalten-Defaults schützen neu
/// Geschriebenes); sie lesen als 0 — Lesen schlägt nie fehl.
pub fn from_db(
    gender: String,
    body: i64,
    face: i64,
    hair: i64,
    hair_color: i64,
    skin: i64,
) -> Appearance {
    let clamp = |n: i64| n.max(0).min(u16::MAX as i64) as u16;
    Appearance {
        gender,
        body: clamp(body),
        face: clamp(face),
        hair: clamp(hair),
        hair_color: clamp(hair_color),
        skin: clamp(skin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_unset_not_invented() {
        // Der Default erfindet nichts: leeres Geschlecht, Varianten 0.
        let a = Appearance::default();
        assert_eq!(a.gender, "");
        assert_eq!(
            (a.body, a.face, a.hair, a.hair_color, a.skin),
            (0, 0, 0, 0, 0)
        );
    }

    #[test]
    fn parse_accepts_only_full_valid_objects() {
        let ok = json!({"gender": "female", "body": 2, "face": 1, "hair": 2, "hair_color": 4, "skin": 3});
        let a = parse(&ok).expect("gültiges Objekt passiert");
        assert_eq!(a.gender, "female");
        assert_eq!(
            (a.body, a.face, a.hair, a.hair_color, a.skin),
            (2, 1, 2, 4, 3)
        );
        // Obergrenze inklusive …
        assert!(parse(&json!({"gender": "male", "body": 255, "face": 0, "hair": 255, "hair_color": 0, "skin": 255})).is_some());
        // … und knapp darüber nicht.
        assert!(parse(&json!({"gender": "male", "body": 256, "face": 0, "hair": 0, "hair_color": 0, "skin": 0})).is_none());
    }

    #[test]
    fn parse_rejects_fail_closed() {
        // Unvollständig (kein Teilersatz), fremdes Geschlecht,
        // Vorzeichen, Bruchzahl, Nicht-Zahl — alles Ablehnung.
        assert!(parse(&json!({"gender": "male"})).is_none());
        assert!(parse(&json!({"gender": "weiblich", "body": 0, "face": 0, "hair": 0, "hair_color": 0, "skin": 0})).is_none());
        assert!(parse(&json!({"gender": "Male", "body": 0, "face": 0, "hair": 0, "hair_color": 0, "skin": 0})).is_none(), "kanonisch ist kleingeschrieben");
        for bad in [json!(-1), json!(1.5), json!("2"), json!(null)] {
            assert!(
                parse(&json!({"gender": "male", "body": bad, "face": 0, "hair": 0, "hair_color": 0, "skin": 0})).is_none(),
                "Wert {bad} ist keine Variante"
            );
        }
        assert!(parse(&json!(null)).is_none());
        assert!(parse(&json!("male")).is_none());
    }

    #[test]
    fn wire_uses_document_field_names() {
        let v = to_json(&Appearance {
            gender: "male".into(),
            body: 2,
            face: 1,
            hair: 2,
            hair_color: 4,
            skin: 3,
        });
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        for want in ["gender", "body", "face", "hair", "hair_color", "skin"] {
            assert!(keys.contains(&want), "Feld {want} fehlt");
        }
        assert_eq!(v["hair_color"], 4);
        // Auslieferung ist wieder Anlage-lesbar (Round-Trip).
        assert_eq!(parse(&v).unwrap().gender, "male");
    }

    #[test]
    fn from_db_clamps_without_failing() {
        let a = from_db("female".into(), -3, 7, 999_999, 0, 255);
        assert_eq!(a.gender, "female");
        assert_eq!(
            (a.body, a.face, a.hair, a.hair_color, a.skin),
            (0, 7, u16::MAX, 0, 255)
        );
    }
}
