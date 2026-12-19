// worldgen — L12-Übergabe: der Realm sagt Welt-Abschnitte an, nie Assetlisten
// (docs/Tilefabrik.md §7 „Schritt H im Detail").
//
// Vertrag (identisch in content/world/biome_andora.json, Export des Werkzeugs
// `tools/tilefabrik`, und dort als Textfelder `vertrag.sm64`/`vertrag.ableitung`):
//   * Ein Abschnitt = 12×10 Kacheln, 1 Kachel = 2,0 m (`tile_m`).
//   * Ableitung rein integer (u64, wrap-around), KEIN Floating-Point — damit
//     sprachübergreifend bitgenau reproduzierbar (Client-Renderer L13):
//       sm64(x):  z = x + 0x9E3779B97F4A7C15;
//                 z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9;
//                 z = (z ^ (z >> 27)) * 0x94D049BB133111EB;
//                 sm64 = z ^ (z >> 31)
//       h = sm64(world_seed + i·0x9E3779B97F4A7C15 + j·0xC2B2AE3D27D4EB4F)
//       biom = karten_biome (nach Key sortiert)[h mod K]
//       art  = biom.arten[(h >> 32) mod len(arten)]
//       abschnitts_seed = sm64(h ^ 0xD1B54A32D192ED03) & 0x1FFFFFFFFFFFFF
//         (53 Bit — JSON-Zahl bleibt double-sicher beim Client)
//   * Höhlen-Biome (generator "hoehlen") erscheinen nie im Oberflächen-Fenster.
//   * Gesendet werden die fertigen Tupel (S2C 29 WORLD, Push seq 0 beim
//     Einstieg): der Server ist maßgeblich und kann später Sonder-Abschnitte
//     (Quest-Gebiete) gezielt überschreiben, ohne das Protocol zu ändern.
//
// Die Kachelfeld-Generatoren (karten_generator/hoehlen_generator) bleiben die
// normative Referenz IM WERKZEUG; der Realm baut bewusst keine Felder (heute
// keine Kollision/Spawns aus Feldern), und Float-Rausch-Bitgenauigkeit über
// Sprachgrenzen ist ausdrücklich KEIN Übergabe-Vertrag — nur die Integer-
// Tupel. Parität Client↔Werkzeug prüft L13.

use serde_json::{json, Value};

use crate::config::WorldCfg;
use crate::protocol::{s2c, Frame};

/// Handreichung des Werkzeugs (tilefabrik --build -> content/world/).
/// Per `include_str!` eingebettet: versioniert, offline testbar, kein
/// Laufzeit-IO. Nach einer Spec-Änderung: Export neu installieren und
/// den Realm neu bauen (Grenze: Heißwechsel ist kein V1-Thema).
pub const HANDREICHUNG: &str = include_str!("../../../content/world/biome_andora.json");

/// Biome-Auszug der Handreichung, für die Ableitung relevant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Biom {
    pub key: String,
    pub arten: Vec<String>,
}

fn doc() -> &'static Value {
    static DOC: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    DOC.get_or_init(|| {
        serde_json::from_str(HANDREICHUNG).expect("content/world/biome_andora.json: ungueltiges JSON")
    })
}

/// Karten-Biome nach Key sortiert — die feste Reihenfolge der Ableitung.
pub fn karten_biome() -> Vec<Biom> {
    let mut v: Vec<Biom> = doc()["biome"]
        .as_object()
        .expect("biome-Objekt")
        .iter()
        .filter(|(_, e)| e["generator"].as_str() == Some("karten"))
        .map(|(k, e)| Biom {
            key: k.clone(),
            arten: e["arten"]
                .as_array()
                .expect("arten-Liste")
                .iter()
                .map(|a| a.as_str().expect("art als String").to_string())
                .collect(),
        })
        .collect();
    v.sort_by(|a, b| a.key.cmp(&b.key));
    v
}

/// splitmix64-Finalizer (u64, wrap-around) — der vertragliche Hash-Kern.
pub fn sm64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Standard-Ableitung eines Oberflächen-Abschnitts -> (biom, seed, art).
/// Rein integer; die Formel steht wortgleich in der Handreichung.
pub fn ableitung(world_seed: u64, i: i64, j: i64) -> (String, u64, String) {
    let birome = karten_biome();
    assert!(!birome.is_empty(), "Handreichung enthaelt keine karten-Biome");
    let h = sm64(
        world_seed
            .wrapping_add((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
            .wrapping_add((j as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)),
    );
    let b = &birome[(h % birome.len() as u64) as usize];
    let art = b.arten[((h >> 32) % b.arten.len() as u64) as usize].clone();
    (b.key.clone(), sm64(h ^ 0xD1B5_4A32_D192_ED03) & 0x1F_FFFF_FFFF_FFFF, art)
}

/// Fest verdrahtete Montage-Plaene der Siedlungen (Doku § 7 Schritt I,
/// Schnitt IV): Objekt-Motive (Namen aus dem `objekte_atlas`-Block der
/// Handreichung) mit Zellen-Offset vom Siedlungsursprung. Grundrisse laut
/// Atlas-Manifest: cottage 3×2, taverne 3×3, marktstand 3×3, brunnen 2×2,
/// fass 1×1 — die Pläne sind per Konstruktion überlappungsfrei, größte
/// Erstreckung 7×6 Zellen (marktflecken).
pub const SIEDLUNGSPLAENE: &[(&str, &[(&str, i64, i64)])] = &[
    ("weiler", &[("cottage", 0, 0), ("brunnen", 4, 0), ("fass", 0, 3)]),
    ("hof", &[("cottage", 0, 0), ("fass", 3, 0), ("fass", 3, 1)]),
    ("marktflecken", &[("taverne", 0, 0), ("marktstand", 4, 0), ("brunnen", 1, 4)]),
];

/// Hoechstens eine Siedlung je Oberflaechen-Abschnitt (Doku § 7 Schnitt IV):
/// eigener Hash ueber dem Abschnitts-Seed (xxHash-Konstante, damit
/// unabhaengig von der Tupel-Ableitung), Verdichtung jede 7. Stelle
/// (~14 % der Nicht-Wuesten-Abschnitte), Wueste nie. Der Ursprung wird so
/// gewaehlt, dass jeder Plan vollstaendig im Abschnitt bleibt (Rand 1 Zelle;
/// geteilt durch die groesste Erstreckung 7×6). Der Realm kennt das Relief
/// nicht und prueft kein Gelaende — er sagt nur Bestand und Lage an, der
/// Client passt ein (Einpass-Regel) und ueberdeckt nichts.
pub fn siedlung(seed: u64, x0: i64, y0: i64, sw: i64, sh: i64, biom: &str) -> Option<Vec<(&'static str, i64, i64)>> {
    if biom == "wueste" {
        return None;
    }
    let h = sm64(seed ^ 0x632B_E59B_D9B4_E019);
    if h % 7 != 0 {
        return None;
    }
    let (_, plane) = SIEDLUNGSPLAENE[((h >> 8) % SIEDLUNGSPLAENE.len() as u64) as usize];
    let ox = x0 + 1 + (sm64(h ^ 1) % (sw as u64 - 7)) as i64;
    let oy = y0 + 1 + (sm64(h ^ 2) % (sh as u64 - 6)) as i64;
    Some(plane.iter().map(|(m, dx, dy)| (*m, ox + dx, oy + dy)).collect())
}

/// S2C 29 WORLD: Einstieg-Fenster (2·radius+1 im Quadrat) um die
/// Spielerkachel, row-major ab origin (i zuerst). Push seq 0, Eigentümer.
pub fn frame(cfg: &WorldCfg, x: f64, y: f64) -> Frame {
    let vertrag = &doc()["vertrag"];
    let sw = vertrag["section"]["w"].as_u64().unwrap_or(12) as i64;
    let sh = vertrag["section"]["h"].as_u64().unwrap_or(10) as i64;
    let tile_m = vertrag["tile_m"].as_f64().unwrap_or(2.0);
    let r = cfg.radius.max(0);
    let oi = ((x / tile_m).floor() as i64).div_euclid(sw) - r;
    let oj = ((y / tile_m).floor() as i64).div_euclid(sh) - r;
    let n = (2 * r + 1) as usize;
    let mut sections = Vec::with_capacity(n * n);
    let mut siedlungen: Vec<Value> = Vec::new();
    for dj in 0..n as i64 {
        for di in 0..n as i64 {
            let (biom, seed, art) = ableitung(cfg.seed, oi + di, oj + dj);
            sections.push(json!({"i": oi + di, "j": oj + dj,
                                 "biom": biom, "seed": seed, "art": art}));
            // Siedlungs-Ansage (additiv, § 7 Schnitt IV): Bestand und Lage,
            // nie Gelaendefreiheit — die prueft der einpassende Client.
            if let Some(plane) = siedlung(seed, (oi + di) * sw, (oj + dj) * sh, sw, sh,
                                          sections.last()
                                              .and_then(|s| s["biom"].as_str())
                                              .unwrap_or("")) {
                siedlungen.push(json!({
                    "id": siedlungen.len(),
                    "i": oi + di, "j": oj + dj,
                    "motive": plane.iter().map(|(m, x, y)| json!({
                        "motiv": m, "x": x, "y": y })).collect::<Vec<_>>(),
                }));
            }
        }
    }
    Frame::new(
        0,
        s2c::WORLD,
        json!({
            "world_seed": cfg.seed,
            "tile_m": tile_m,
            "section": {"w": sw, "h": sh},
            "origin": {"i": oi, "j": oj},
            "cols": n, "rows": n,
            "sections": sections,
            "siedlungen": siedlungen,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> WorldCfg {
        WorldCfg { seed: 20_261_218, radius: 2 }
    }

    #[test]
    fn sm64_goldener_vektor() {
        // Referenzwert aus der Python-Implementierung des Vertrags.
        assert_eq!(sm64(0), 0xE220_A839_7B1D_CDAF);
    }

    #[test]
    fn handreichung_karten_biome_sortiert_und_vollstaendig() {
        let b = karten_biome();
        let keys: Vec<&str> = b.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(keys, ["andora", "steppe", "sumpf", "wueste"]);
        for e in &b {
            assert_eq!(e.arten, ["seen", "kueste", "fluss"], "Bauarten {}", e.key);
        }
        // Hoehlen-Biome sind registriert, aber nie Oberflächenkandidaten.
        assert!(doc()["biome"].get("hoehle").is_some());
        assert!(!keys.contains(&"hoehle"));
    }

    #[test]
    fn ableitung_deterministisch_und_im_bereich() {
        let birome = karten_biome();
        for i in -100..100 {
            for j in -100..100 {
                let a = ableitung(20_261_218, i, j);
                assert_eq!(a, ableitung(20_261_218, i, j));
                let b = birome.iter().find(|b| b.key == a.0).expect("biom registriert");
                assert!(b.arten.contains(&a.2), "art {} ausserhalb {}", a.2, a.0);
                assert!(a.1 <= 0x1F_FFFF_FFFF_FFFF, "seed ueber 53 Bit");
            }
        }
    }

    #[test]
    fn ableitung_alle_biome_und_bauarten_im_grossen_fenster() {
        use std::collections::HashSet;
        let mut seen_b = HashSet::new();
        let mut seen_a = HashSet::new();
        for i in 0..200 {
            for j in 0..200 {
                let (b, _, a) = ableitung(4242, i, j);
                seen_b.insert(b);
                seen_a.insert(a);
            }
        }
        assert_eq!(seen_b.len(), 4, "alle vier Karten-Biome");
        assert_eq!(seen_a.len(), 3, "alle drei Bauarten");
    }

    #[test]
    fn fenster_geometrie_row_major_um_den_spieler() {
        let f = frame(&cfg(), 0.0, 0.0);
        assert_eq!(f.msg_type, s2c::WORLD);
        assert_eq!(f.seq, 0);
        let d = &f.data;
        assert_eq!(d["origin"]["i"], -2);
        assert_eq!(d["origin"]["j"], -2);
        assert_eq!(d["cols"], 5);
        assert_eq!(d["rows"], 5);
        let secs = d["sections"].as_array().unwrap();
        assert_eq!(secs.len(), 25);
        assert_eq!(secs[0]["i"], -2); // erste Zeile j=-2, i aufsteigend
        assert_eq!(secs[4]["i"], 2);
        assert_eq!(secs[5]["j"], -1);
        // Mittlere Kachel = Spielerkachel (0,0) und identisch mit Direkt-ableitung
        assert_eq!(secs[12]["i"], 0);
        assert_eq!(secs[12]["j"], 0);
        let (biom, seed, art) = ableitung(cfg().seed, 0, 0);
        assert_eq!(secs[12]["biom"], biom);
        assert_eq!(secs[12]["seed"], seed);
        assert_eq!(secs[12]["art"], art);
        assert_eq!(d["section"]["w"], 12);
        assert_eq!(d["section"]["h"], 10);
        assert_eq!(d["tile_m"], 2.0);
        assert_eq!(d["world_seed"], 20_261_218);
    }

    #[test]
    fn fenster_folgt_der_spielerkachel() {
        // 26 m ostwaerts = Kachel 13 -> Abschnitt i = 1 -> origin 1-2 = -1
        let d = frame(&cfg(), 26.0, 0.0).data;
        assert_eq!(d["origin"]["i"], -1);
        assert_eq!(d["origin"]["j"], -2);
    }

    #[test]
    fn goldenes_fenster_pinnt_die_standardwelt() {
        // Aus der Python-Referenz des Vertrags erzeugt (Nr. 44): pinnt die
        // Ableitung ueber Rust-Versionen hinweg. Aendere diese Zahlen nur
        // zusammen mit Export + Doku §7 H (Vertragsbruch sonst!).
        let d = frame(&cfg(), 0.0, 0.0).data;
        let s = d["sections"].as_array().unwrap();
        let at = |i: i64, j: i64| -> (String, u64, String) {
            let e = &s[((j + 2) * 5 + (i + 2)) as usize];
            (e["biom"].as_str().unwrap().into(), e["seed"].as_u64().unwrap(),
             e["art"].as_str().unwrap().into())
        };
        assert_eq!(at(-2, -2), ("sumpf".into(), 1_292_821_397_359_737u64, "kueste".into()));
        assert_eq!(at(-1, -2), ("sumpf".into(), 2_518_870_413_879_788u64, "kueste".into()));
        assert_eq!(at(0, -2), ("sumpf".into(), 4_978_687_378_517_434u64, "fluss".into()));
        assert_eq!(at(0, 0), ("steppe".into(), 7_623_200_269_099_266u64, "seen".into()));
        assert_eq!(at(2, 2), ("steppe".into(), 8_650_965_852_975_790u64, "fluss".into()));
    }

    #[test]
    fn siedlungsplaene_ueberlappungsfrei_und_in_der_erstreckung() {
        // Grundriss-Groessen aus dem Atlas-Manifest (Doku § 7 Schnitt IV);
        // die Plaene müssen ohne Zellueberlappung auskommen und duerfen die
        // groesste Erstreckung 7×6 nicht ueberschreiten (Rand-Regel oben).
        let g = |m: &str| match m {
            "cottage" => (3, 2),
            "taverne" => (3, 3),
            "marktstand" => (3, 3),
            "brunnen" => (2, 2),
            "fass" => (1, 1),
            _ => panic!("motiv {m} unbekannt"),
        };
        use std::collections::HashSet;
        for (name, plane) in SIEDLUNGSPLAENE {
            let mut felder: HashSet<(i64, i64)> = HashSet::new();
            let (mut bx, mut by) = (0i64, 0i64);
            for (m, dx, dy) in *plane {
                let (w, hgt) = g(m);
                for a in 0..w {
                    for b in 0..hgt {
                        assert!(felder.insert((dx + a, dy + b)), "ueberlappung in {name}/{m}");
                    }
                }
                bx = bx.max(dx + w);
                by = by.max(dy + hgt);
            }
            assert!(bx <= 7 && by <= 6, "{name}: Erstreckung {bx}×{by}");
        }
    }

    #[test]
    fn siedlung_deterministisch_dichte_und_bereich() {
        use std::collections::HashSet;
        let mut typen: HashSet<String> = HashSet::new();
        let (mut n_sied, mut n_kand) = (0u64, 0u64);
        for i in 0..120 {
            for j in 0..120 {
                let (biom, seed, _) = ableitung(4242, i, j);
                let s = siedlung(seed, i * 12, j * 10, 12, 10, &biom);
                assert_eq!(s, siedlung(seed, i * 12, j * 10, 12, 10, &biom));
                if biom == "wueste" {
                    assert_eq!(s, None, "Wueste traegt nie");
                    continue;
                }
                n_kand += 1;
                if let Some(plane) = s {
                    n_sied += 1;
                    typen.insert(plane.iter().map(|p| p.0).collect::<Vec<_>>().join("+"));
                    for (_, x, y) in &plane {
                        assert!(*x >= i * 12 && *x <= i * 12 + 11, "x aus Abschnitt");
                        assert!(*y >= j * 10 && *y <= j * 10 + 9, "y aus Abschnitt");
                    }
                }
            }
        }
        assert_eq!(typen.len(), 3, "alle drei Plaene im Grossfenster: {typen:?}");
        // Dichte ~ 1/7; Toleranzband gegen Hash-Ausreisser.
        let prozent = 100.0 * n_sied as f64 / n_kand as f64;
        assert!((8.0..20.0).contains(&prozent), "Dichte {prozent:.1}% ungewoehnlich");
    }

    #[test]
    fn fenster_traegt_siedlungen_additiv() {
        // Goldenes Fenster (world_seed 20261218, radius 2): 5 Siedlungen,
        // alle drei Plaene — gespiegelt aus der Python-Referenz (Nr. 48).
        let d = frame(&cfg(), 0.0, 0.0).data;
        let ss = d["siedlungen"].as_array().expect("siedlungen-Feld");
        assert_eq!(ss.len(), 5, "golden: 5 Siedlungen");
        for (k, s) in ss.iter().enumerate() {
            assert_eq!(s["id"], k);
            let (si, sj) = (s["i"].as_i64().unwrap(), s["j"].as_i64().unwrap());
            assert!((-2..=2).contains(&si) && (-2..=2).contains(&sj), "Fenster {si},{sj}");
            for m in s["motive"].as_array().unwrap() {
                let x = m["x"].as_i64().unwrap();
                let y = m["y"].as_i64().unwrap();
                assert!((si * 12..=si * 12 + 11).contains(&x), "x {x} in {si}");
                assert!((sj * 10..=sj * 10 + 9).contains(&y), "y {y} in {sj}");
            }
        }
        // Fest gepinnt (Python-Spiegellauf, Nr. 48): erste Siedlung = „hof"
        // in Abschnitt (0,-2), vierte = „marktflecken" in (-1,1).
        assert_eq!(ss[0]["i"], 0);
        assert_eq!(ss[0]["j"], -2);
        let m0 = ss[0]["motive"].as_array().unwrap();
        let xy = |m: &serde_json::Value| {
            (m["x"].as_i64().unwrap(), m["y"].as_i64().unwrap())
        };
        assert_eq!(m0.len(), 3);
        assert_eq!(m0[0]["motiv"], "cottage");
        assert_eq!(xy(&m0[0]), (5, -18));
        assert_eq!(m0[1]["motiv"], "fass");
        assert_eq!(xy(&m0[1]), (8, -18));
        assert_eq!(m0[2]["motiv"], "fass");
        assert_eq!(xy(&m0[2]), (8, -17));
        assert_eq!(ss[3]["i"], -1);
        assert_eq!(ss[3]["j"], 1);
        // Ids fortlaufend, Abschnitt (i,j) traegt hoechstens eine Siedlung.
        let keys: Vec<(i64, i64)> = ss
            .iter()
            .map(|s| (s["i"].as_i64().unwrap(), s["j"].as_i64().unwrap()))
            .collect();
        let ein: std::collections::HashSet<_> = keys.iter().copied().collect();
        assert_eq!(ein.len(), keys.len(), "eine Siedlung je Abschnitt");
    }

    #[test]
    fn protokoll_id_ist_mit_dem_client_synchron() {
        // Muster der Struktur-Invarianten-Tests (include_str! ueber Crate-
        // Grenzen): shared/protocol.gd muss WORLD = 29 gespiegelt haben.
        let gd = include_str!("../../../shared/protocol.gd");
        assert!(gd.contains("\"WORLD\": 29"), "shared/protocol.gd: WORLD fehlt/anderer ID");
    }
}
