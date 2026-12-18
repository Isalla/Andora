// protocol — Nachrichten-IDs des Realm-Protokolls.
// Hier ist die Quelle der Wahrheit der Serverseite. Der Godot-Client
// (shared/protocol.gd) MUSS dieselben numerischen IDs verwenden; keine
// JavaScript-Protokollquelle mehr. Bei Änderungen hier UND dort anpassen.

/// Client → Server. Vollständige ID-Liste (auch künftige Typen):
/// IDs müssen shared/protocol.gd (Godot-Client) entsprechen, kein Eintrag entfernen.
///
#[allow(dead_code)]
pub mod c2s {
    pub const HELLO: i64 = 1; // {session_id?, handoff_token?, char_id, lang}
    pub const MOVE: i64 = 2; // {dir:[x,y], seq} oder {x, y}
    pub const ATTACK: i64 = 3; // {target_id} start / {stop: true} beenden (Combat V1)
    pub const PICKUP: i64 = 4; // {loot_id} (Loot System V1)
    pub const CHAT: i64 = 5; // {channel, text}
    pub const NPC_TALK: i64 = 6; // Händler unverändert; Quest: {npc_id, action: quest_offers/quest_accept, quest_id?}, docs/Quest-System.md §27.27
    pub const AUCTION_LIST: i64 = 7; // (künftig)
    pub const AUCTION_BID: i64 = 8; // (künftig)
    pub const AUCTION_BUY: i64 = 9; // (künftig)
    pub const HEARTBEAT: i64 = 10;
    pub const PARENTAL: i64 = 11; // {action, pin}
    pub const ABILITY: i64 = 12; // {ability_id, target_id?, x?, y?} (Combat V3)
    pub const GROUP_INVITE: i64 = 13; // {target_id}
    pub const GROUP_INVITE_REACT: i64 = 14; // {group_id, accept: bool}
    pub const GROUP_SUGGEST: i64 = 15; // {target_id}
    pub const GROUP_SUGGEST_DECIDE: i64 = 16; // {target_id, accept: bool}
    pub const GROUP_LEAVE: i64 = 17;
    pub const GROUP_KICK: i64 = 18; // {target_id}
    pub const GROUP_TRANSFER: i64 = 19; // {target_id}
    /// Serverautorität V1: Attributpunkt ausgeben. Payload NUR die Aktion:
    /// {attribute: "strength"|"constitution"|"dexterity"|"intelligence"|
    ///  "wisdom"|"luck"|"endurance"}. KEINE Endwerte (kein SET_*).
    /// Der Server erhöht serverseitig um genau +1, sofern ein Punkt frei ist.
    pub const SPEND_ATTRIBUTE: i64 = 20;
    /// Spielerhandel (Dialog/Angebote, docs/Handelssystem.md §15):
    /// {action, dialog_id?, target_id?, items?, idia?, version?} mit
    /// action = request/accept/decline/offer/confirm/cancel.
    pub const PLAYER_TRADE: i64 = 21;
    /// Inventaraktionen des Teststands (docs/inventory_system.md §19):
    /// {action, item_uuid?, target_area?, target_slot?, target_bag?,
    /// count?, slot?} mit action = move/equip/unequip/use. Der Client sendet
    /// ausschließlich Absichten (Instanz-UUID, Zielslot, ggf. Menge); alle
    /// Regeln prüft der Server. Antwort: S2C 25 INVENTORY_RESULT, Erfolg
    /// pusht zusätzlich S2C 23 INVENTORY.
    pub const INVENTORY: i64 = 22;
    /// Spielertod V1 (docs/Kampfsystem.md §13): manuelle Wiederbelebung am
    /// serverseitigen Rückkehrpunkt. Payload LEER ({}) — der Client sendet
    /// ausschließlich die Absicht. HP, Position und Rückkehrpunkt bestimmt
    /// allein der Server; Werte vom Client gibt es nicht und werden nicht
    /// gelesen. Antwort: S2C 27 REVIVE_RESULT, Erfolg pusht zusätzlich das
    /// eigene STATE (S2C 4) mit der autoritativen Position und HP.
    pub const REVIVE: i64 = 23;
    /// A1 geführte Last (docs/Ausruestungsfuehrung.md §10.3):
    /// {load: "main"|"ranged"|"empty"} — reine Wechselabsicht. Der Client
    /// kann weder Werte setzen noch den 2-Sekunden-Cooldown verkürzen;
    /// alle Regeln prüft der Server. Antwort: S2C 28 LOAD_RESULT.
    pub const LOAD: i64 = 24;
}

/// Server → Client. Vollständige ID-Liste (auch künftige Typen):
/// IDs müssen shared/protocol.gd (Godot-Client) entsprechen, kein Eintrag entfernen.
///
#[allow(dead_code)]
pub mod s2c {
    /// Einstieg nach HELLO: {you:{id,name,x,y,mana,max_mana,level}, mailboxes:[{id,x,y},...]}.
    /// WELCOME-Ausbau (M2, additiv): `mailboxes` sind reine Positionsangaben
    /// (Meter) aus `mailbox_locations` (Migration 028), beim Start geladen,
    /// danach unveränderlich. Bei leerer Tabelle leere Liste — das Feld wird
    /// nie weggelassen. Kein neuer Frame, keine neue Protokoll-ID;
    /// Reichweite/Bestand/Berechtigung bleiben ungeprüft (Mail-Inhalte laufen
    /// über die bestehende Mail-API, 18g).
    pub const WELCOME: i64 = 1;
    pub const SPAWN: i64 = 2; // {id, kind, x, y, face}; kind player|npc; npc: extra {status, aggro, claimed, name, content_id, attackable}; player: appearance {gender,body,face,hair,hair_color,skin} additiv (L4, Migration 035) — `face` im Objekt ist die Gesichtsvariante, das obere `face` bleibt die Blickrichtung; Bestand liest „nicht gesetzt" (leeres Geschlecht, Varianten 0)
    pub const DESPAWN: i64 = 3; // {id}
    pub const STATE: i64 = 4; // {id, x, y, face}; Spieler + {hp, max_hp}; NPC zusätzlich {kind, status, aggro, claimed, attackable} — attackable je Tick, ein Rollenwechsel (Quest-Override) wirkt damit sofort, ohne neuen SPAWN
    pub const DAMAGE: i64 = 5; // {id, amount, from_id, hit} (hit: miss/dodge/parry/block/normal/crit)
    pub const KILL: i64 = 6; // {id, killer_id}
    pub const LOOT: i64 = 7; // {id, kind, x, y, claimed[, item_id, count | gold]} (Loot System V1)
    pub const NPC_TEXT: i64 = 8; // Händler unverändert; Quest: {ok, action, npc_id, quests?, quest_id?, state?, rewards?, reason?}, §27.27/§27.28 (Abgabe+Belohnungen embedded; state ACTIVE/COMPLETED)
    pub const CHAT: i64 = 9; // {from, channel, text}
    pub const LEVELUP: i64 = 10; // (künftig)
    pub const SYNC: i64 = 11; // {ack_seq}
    pub const PERFGO: i64 = 12; // (künftig)
    pub const PARENTAL_STATUS: i64 = 13;
    pub const PARENTAL_BLOCKED: i64 = 14; // {reason}
    pub const PARENTAL_RESULT: i64 = 15; // {ok, reason?, unlocked?, ...}
    pub const ABILITY: i64 = 16; // {caster_id, ability_id, outcome, reason?, target_id?} (Combat V3)
    pub const EFFECT: i64 = 17; // {entity_id, action, effect_id, group, kind, duration_left_ms} (Combat V3)
    pub const GROUP_INFO: i64 = 18; // {group_id, leader_id, members:[{id,name,class,level,hp,max_hp,mp,max_mp,online,in_range,effects}]}
    pub const GROUP_INVITE_S2C: i64 = 19; // {group_id, from_id}
    pub const GROUP_TOAST: i64 = 20; // {text, kind}
    /// Serverautorität V1: Ergebnis von SPEND_ATTRIBUTE.
    /// {ok, attribute?, reason?, strength?, constitution?, dexterity?,
    ///  intelligence?, wisdom?, luck?, endurance?, free_attr_points?}
    pub const ATTRIBUTE_RESULT: i64 = 21;
    /// Spielerhandel-Antworten (docs/Handelssystem.md §15): {ok, action?,
    /// event?, reason?, dialog_id?, dialog?, commit_id?, idia?}. `seq` ist
    /// ausschließlich Korrelation und wird zurückgespiegelt.
    pub const PLAYER_TRADE: i64 = 22;
    /// Eigener Inventarzustand (Eigentümer-Sicht, kein C2S-Gegenstück):
    /// {ok, idia, base_slots, slots:[{slot, item}], bags:[{bag_id, name,
    /// slots:[...]}], equipment:{Slot: {...}}, loot_id?, reason?}.
    /// Server-Push beim Einstieg (nach WELCOME) und nach bestätigten
    /// Mutationen (Pickup, NPC-Kauf/-Verkauf/-Buyback, Spielerhandel-Commit).
    /// Pickup antwortet immer (Erfolg oder stabile Ablehnung) und trägt den
    /// aktuellen Stand. Ausschließlich an den Eigentümer, RAM-only, keine DB.
    pub const INVENTORY: i64 = 23;
    /// Eigene Spielerwerte (Mana, max. Mana, Level) aus dem autoritativen
    /// RAM-Stand. Ausschließlich an den Eigentümer: Initialwerte stehen in
    /// WELCOME (`you`), danach Push nur bei tatsächlicher Ganzzahl-Änderung
    /// (Fähigkeitsverbrauch, Regeneration, Stufenaufstieg). HP fließen hier
    /// bewusst nicht (STATE-Broadcast), Fremdwerte werden nie offengelegt.
    pub const VITALS: i64 = 24; // {mana, max_mana, level} (nur Eigentümer)
    /// Ergebnis einer C2S-22-Inventarabsicht (docs/inventory_system.md §19):
    /// {ok, action?, reason?, item_uuid?, slot?, count?}. Erfolg (ok:true)
    /// wird danach durch S2C 23 INVENTORY (seq 0, Eigentümer-Sicht)
    /// bestätigt; Ablehnung (ok:false + stabiler reason) verändert nichts.
    /// `seq` ist ausschließlich Korrelation und wird zurückgespiegelt.
    pub const INVENTORY_RESULT: i64 = 25;
    /// Serverautoritatives Wetter (docs/Weltzeit_und_Wettersystem.md). Push
    /// (seq 0) to all online players on join (after WELCOME) and on change.
    /// {weather: sunny|rain|fog|storm|snow|cloudy, intensity, sight_factor,
    ///  season: spring|summer|autumn|winter, revision}. The client only
    /// represents it; it never decides the state.
    pub const WEATHER: i64 = 26;
    /// Ergebnis einer C2S-23-Wiederbelebungsabsicht (docs/Kampfsystem.md §13):
    /// {ok, reason?} mit stabilem reason (`not_dead` | `respawn_unavailable`).
    /// Erfolg (ok:true) bestätigt ausschließlich den Ablauf — die maßgeblichen
    /// Werte (Position, HP) erhält der Eigentümer wie sonst auch über sein
    /// eigenes STATE (S2C 4, seq 0). Ablehnung verändert HP und Position nicht.
    /// `seq` ist ausschließlich Korrelation und wird zurückgespiegelt.
    pub const REVIVE_RESULT: i64 = 27;
    /// Ergebnis einer C2S-24-Wechselabsicht (docs/Ausruestungsfuehrung.md §10.3):
    /// {ok, load?, reason?, ready_in_ms?} mit stabilen reasons
    /// (`invalid_load` | `load_unavailable` | `already_handled`). Erfolg
    /// bestätigt ausschließlich die Übernahme der Führung: die neue Last
    /// wirkt nach `ready_in_ms` Millisekunden (Server-Timer, §5), die
    /// verlassene ist sofort inaktiv. `seq` ist Korrelation und wird
    /// zurückgespiegelt. Beim Einstieg sendet der Server den aktuellen Stand
    /// unaufgefordert (ok:true) inklusive verbleibender Einstiegssperre.
    pub const LOAD_RESULT: i64 = 28;
    /// Seedbasierte Welt-Übergabe (L12, docs/Tilefabrik.md §7 „Schritt H im
    /// Detail"): {world_seed, tile_m, section:{w,h}, origin:{i,j}, cols, rows,
    /// sections:[{i,j,biom,seed,art},…]} — row-major ab origin. Der Realm sagt
    /// damit Oberflächen-Abschnitte AN (Tupel statt Assetliste: nie Kacheln,
    /// Dateinamen oder Asset-Listen); Darstellung und Kachelfeld erzeugt der
    /// Client aus derselben Handreichung `content/world/biome_andora.json`.
    /// Push (seq 0), ausschließlich beim Einstieg, direkt nach WEATHER — kein
    /// C2S-Gegenstück, kein Broadcast bei Bewegung (V1, Nachziehen ist L13).
    pub const WORLD: i64 = 29;
}

/// Drahtformat einer Nachricht: {seq, type, data} als JSON-Frame.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    #[serde(default)]
    pub seq: i64,
    #[serde(rename = "type")]
    pub msg_type: i64,
    #[serde(default)]
    pub data: serde_json::Value,
}

impl Frame {
    pub fn new(seq: i64, msg_type: i64, data: serde_json::Value) -> Self {
        Self {
            seq,
            msg_type,
            data,
        }
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| r#"{"seq":0,"type":0,"data":{}}"#.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // IDs müssen shared/protocol.gd (Godot-Client) entsprechen.
    #[test]
    fn ids_match_shared_protocol() {
        assert_eq!(c2s::HELLO, 1);
        assert_eq!(c2s::MOVE, 2);
        assert_eq!(c2s::CHAT, 5);
        assert_eq!(c2s::NPC_TALK, 6);
        assert_eq!(c2s::HEARTBEAT, 10);
        assert_eq!(c2s::PARENTAL, 11);
        assert_eq!(c2s::ABILITY, 12);
        assert_eq!(s2c::WELCOME, 1);
        assert_eq!(s2c::SPAWN, 2);
        assert_eq!(s2c::DESPAWN, 3);
        assert_eq!(s2c::STATE, 4);
        assert_eq!(s2c::NPC_TEXT, 8);
        assert_eq!(s2c::CHAT, 9);
        assert_eq!(s2c::SYNC, 11);
        assert_eq!(s2c::PARENTAL_STATUS, 13);
        assert_eq!(s2c::PARENTAL_BLOCKED, 14);
        assert_eq!(s2c::PARENTAL_RESULT, 15);
        assert_eq!(s2c::ABILITY, 16);
        assert_eq!(s2c::EFFECT, 17);
        assert_eq!(s2c::GROUP_INFO, 18);
        assert_eq!(s2c::GROUP_INVITE_S2C, 19);
        assert_eq!(s2c::GROUP_TOAST, 20);
        assert_eq!(c2s::GROUP_INVITE, 13);
        assert_eq!(c2s::GROUP_INVITE_REACT, 14);
        assert_eq!(c2s::GROUP_SUGGEST, 15);
        assert_eq!(c2s::GROUP_SUGGEST_DECIDE, 16);
        assert_eq!(c2s::GROUP_LEAVE, 17);
        assert_eq!(c2s::GROUP_KICK, 18);
        assert_eq!(c2s::GROUP_TRANSFER, 19);
        assert_eq!(c2s::SPEND_ATTRIBUTE, 20);
        assert_eq!(c2s::PLAYER_TRADE, 21);
        assert_eq!(c2s::INVENTORY, 22);
        assert_eq!(s2c::ATTRIBUTE_RESULT, 21);
        assert_eq!(s2c::PLAYER_TRADE, 22);
        assert_eq!(s2c::INVENTORY, 23);
        assert_eq!(s2c::VITALS, 24);
        assert_eq!(s2c::INVENTORY_RESULT, 25);
        assert_eq!(s2c::WEATHER, 26);
        assert_eq!(c2s::REVIVE, 23);
        assert_eq!(s2c::REVIVE_RESULT, 27);
        assert_eq!(c2s::LOAD, 24);
        assert_eq!(s2c::LOAD_RESULT, 28);
    }

    #[test]
    fn frame_roundtrip() {
        let f = Frame::new(7, s2c::SYNC, serde_json::json!({"ack_seq": 7}));
        let s = f.encode();
        let back: Frame = serde_json::from_str(&s).unwrap();
        assert_eq!(back.seq, 7);
        assert_eq!(back.msg_type, s2c::SYNC);
    }
}
