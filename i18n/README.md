# Andora – Lokalisierung (i18n)

**Zweck:** Verbindliche Grundlage der Andora-Lokalisierung. Ergänzt die
i18n-Grundaussagen in `docs/architecture.md` (§ i18n) und bereitet das spätere
Lokalisierungs-/Terminologieglossar vor.

## Unterstützte Locales

| Locale | Sprache | Datei |
|---|---|---|
| `de` | Deutsch | `i18n/de.json` |
| `en` | Englisch (Master) | `i18n/en.json` |
| `zh-Hans` | 简体中文 (vereinfachtes Chinesisch) | `i18n/zh-Hans.json` |
| `zh-Hant` | 繁體中文 (traditionelles Chinesisch) | `i18n/zh-Hant.json` |

- Locale-Bezeichnungen verwenden die standardisierte BCP-47-Schreibweise
  (`zh-Hans` / `zh-Hant` für die Skriptvariante des Chinesischen).
- Pro Locale existiert genau eine Datei `i18n/<locale>.json`.
- `en.json` ist der **englische Mastertext**; neue Texte werden zuerst dort,
  anschließend in den übrigen Locales angelegt.
- Fallback-Reihenfolge bei fehlendem Key: gewähltes Locale → `en` → Key-Name.

## Regeln

- **Keine hart codierten Clienttexte.** Alle vom Spieler sichtbaren Texte
  laufen über `t("key", args)`/`localizedMessage(...)` (Godot-Autoload `I18n`).
  Der frühere serverseitige Lader (`src/realm/i18n.js`) wurde mit dem
  Legacy-Node-Realm entfernt; die `i18n/*.json`-Dateien bleiben die gemeinsame
  Quelle.
- **zh-Hans und zh-Hant sind getrennte Lokalisierungen**, keine automatische
  Schriftkonvertierung. Beide werden eigenständig gepflegt.
- **Eigennamen und Andora-Fantasybegriffe** werden nicht eigenmächtig
  sinngemäß umbenannt, solange keine verbindliche Glossarentscheidung vorliegt
  (siehe unten).

## Serverseitige Systemzeilen: Key-Resolver (Realm)

Der Realm **übersetzt nicht**. Er ist aber autoritativ darüber, **welcher Key** in
eine Spielermeldung gehört — sonst könnte jede Skriptzeile eine Übersetzung
erzwingen, die niemand gepflegt hat.

* Konfiguration `I18N_ROOT` (Realm-Umgebung, Default **leer** = Resolver inaktiv).
  Ist sie gesetzt, muss `<I18N_ROOT>/en.json` ladbar sein; sonst bricht der
  Realm-Start ab (eine ausdrücklich eingeschaltete Einrichtung, „kein halber
  Realm"). Ohne Resolver werden Key-Meldungen abgelehnt — nie ungeprüft gesendet.
* Der Resolver lädt **nur den Master** `en.json` und benutzt ihn als Key-Katalog:
  Ein Key, der im Master existiert, ist sendbar; ein unbekannter Key wird
  abgelehnt und protokolliert.
* Ausgesandt werden **Key und Argumente**, nie ein fertiger Satz: der bestehende
  `CHAT`-Frame (Kanal `system`) trägt dann `key` + `args` statt `text`.
  Übersetzt der Client mit `I18n.t(key, args)` und genau der oben dokumentierten
  Fallback-Kette. Damit gilt „keine hartcodierten Clienttexte" auch für
  serverseitig angestoßene Zeilen, und ein Sprachwechsel braucht keinen neuen
  Servertext.
* **Platzhalter sind Teil der Prüfung:** Die Argumente müssen genau die
  Platzhalter des Mastertextes abdecken — kein fehlendes, kein überzähliges
  Argument. Args sind Strings oder Zahlen, je ≤ 64 Zeichen, ohne Steuerzeichen
  und ohne geschweifte Klammern (ein Argument darf nie selbst wie ein
  Platzhalter aussehen). So kann nie ein halb aufgelöster Text (ein rohes
  `{name}`) beim Spieler landen. Der Realm normalisiert Zahlen zu Strings, der
  Client muss also keinen JSON-Typ raten.
* **Form von Keys und Platzhaltern** (prüft `src/realm-rs/src/i18n.rs` beim
  Laden des Masters und beim Senden): Key `[A-Za-z0-9_.:-]{1,128}`,
  Platzhalter `{name}` mit `[a-z0-9_]{1,32}`, höchstens 8 Platzhalter pro Text,
  Mastertext ≤ 4096 Bytes. Eine einzelne geschweifte Klammer im Master ist ein
  Ladefehler — ein kaputter Text darf nicht als „gültig" durchlaufen.
  Empfehlung für Systemzeilen-Keys: Bereichspräfix, also
  `quest.<id>.<moment>` oder `mail.<moment>`.
* Die übrigen Locales (`de`, `zh-Hans`, `zh-Hant`) werden beim Start nur
  eingelesen, um ihren Umfang und ihre Key-Abweichung gegen den Master zu melden.
  Fehlende Keys in Nicht-Master-Locales sind zulässig (Fallback nach `en`);
  Keys, die nur in einer Nicht-Master-Datei stehen, sind ein Meldungsgrund,
  weil sie niemand auflösen kann.
* Rohtext-Meldungen (`text` statt `key`) bleiben zulässig für Content, der
  bewusst wörtlich sendet; sie überspringen den Resolver.
* Neue Systemzeilen: Key zuerst in `en.json`, danach in `de.json` und den
  chinesischen Dateien — wie für alle übrigen Texte.

## Terminologie-Grundlage (Glossar-Vorbereitung)

Dieser Abschnitt ist die Startbasis für das zukünftige
Lokalisierungs-/Terminologieglossar. Solange ein Begriff nicht verbindlich
festgelegt ist, gilt:

- **Eigennamen** (z. B. `Andora`) bleiben in allen Locales identisch.
- **Noch nicht festgelegte Fantasy-/Systembegriffe** werden über die Locales
  hinweg konsistent behandelt und nicht frei neu übersetzt oder umbenannt.

| Begriff | Ort/Wirkung | Status |
|---|---|---|
| `Andora` | Spieltitel / Weltname | Eigennamen – in allen Locales unverändert (`Andora`) |
| Raid / 团队副本 | Systembegriff (de/en: `Raid`, zh-Hans/Hant: 团队副本) | vorläufige Übersetzung, Glossar-Entscheidung offen |
| Boss / 首领 | Systembegriff (de/en: `Boss`, zh-Hans/Hant: 首领) | vorläufige Übersetzung, Glossar-Entscheidung offen |
| Quest / 任务 | Systembegriff (de: `Aufgabe`, en: `Quest`, zh: 任务) | vorläufige Übersetzung, Glossar-Entscheidung offen |
| 其他 noch nicht festgelegte Fantasy-Namen (Orte, Völker, NPCs) | erscheinen bisher nicht in `i18n/*.json` | offen – vor Einführung ins Glossar nicht frei übersetzen |

> Das Glossar wird später zentral dokumentiert (siehe
> `docs/README.md` / Terminologie). Neue Texte, die noch nicht festgelegte
> Fantasy-Begriffe enthalten, werden vor der Aufnahme in die Lokalisierung
> zunächst zurückgestellt oder – falls technisch nötig – konsistent mit
> diesem Absatz behandelt.