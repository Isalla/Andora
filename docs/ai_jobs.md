PROJEKTROOT / PFADE

Der Root des aktuell geöffneten Andora-Repositories ist der **Projektroot**. Er ist nicht an einen festen Pfad gebunden und darf nicht als feste Voraussetzung verwendet werden.

Alle Arbeitsregeln und Pfadangaben beziehen sich relativ auf diesen Projektroot.

Bei jedem Job/Auftrag MUSS die Coding-KI `references/README.md` mit berücksichtigen und relevante Inhalte daraus in die Arbeit einbeziehen.

Arbeitsbereich der Coding-KI ist der Projektroot. Dazu gehören seit dem Mehrprojektbetrieb auch die zentralen Bereiche auf NAS-Ebene (`<Projektroot>/../.share/`, `<Projektroot>/../.tmp/<projektname>/`) — siehe **GEMEINSAME BEREICHE AUF NAS-Ebene**. Alle übrigen Pfade außerhalb des Projektroots bleiben unberührt, sofern ein Arbeitsauftrag nicht ausdrücklich etwas anderes erlaubt.

Grundstruktur (relativ zum Projektroot):

- `.tmp/` – temporäre Projektdateien im Repository (Downloads, temporäre Artefakte, ältere Auftragsordner; `.tmp/go`/`.tmp/rust`/`.tmp/rustup` sind Verweise auf die zentrale Toolchain auf NAS-Ebene); neue Auftragsordner vorrangig auf NAS-Ebene, siehe unten
- `deploy/` – Deployment-Artefakte
- `docs/` – Projektdokumentation
- `references/` – technische Referenzen und Bücher (derselbe Bestand wie der zentrale Ordner auf NAS-Ebene)
- `testclient/` – ausschließlich **Funktionstest** des Realms (Godot 3.6: Frame-Pfade, Klick-Routung, Panels); kein Produktbestandteil und **kein Commit-Gegenstand** (per `.gitignore` aus dem Repository ausgeschlossen, Bearbeitungen bleiben lokal). Der produktive Client folgt später als **separates Projekt** und wird nicht aus dem Testclient abgeleitet oder in diesem Repository ausgebaut.
- `.share/` und `.tmp/<projektname>/` auf NAS-Ebene – zentraler, projektübergreifender Bestand: Referenzen, Werkzeugablage, temporäre Arbeitsordner; siehe **GEMEINSAME BEREICHE AUF NAS-Ebene** unten

Absolute Pfade werden nur dort verwendet, wo sie technisch tatsächlich notwendig sind; solche Pfade müssen konfigurierbar bzw. deploymentabhängig sein.

GEMEINSAME BEREICHE AUF NAS-Ebene (VERBINDLICH)

Der Projektroot liegt in einem Arbeitsverzeichnis des NAS, in dem auch andere Projekte liegen. Dieses Arbeitsverzeichnis ist die **NAS-Projektwurzel** = `<Projektroot>/..`. Referenzen und Werkzeugablage liegen bewusst zentral auf dieser Ebene: Es wird an mehreren Projekten gleichzeitig gearbeitet, und alle Projekte sollen von demselben Bücherbestand und denselben Werkzeugen profitieren. Diese Bereiche sind regulärer Teil des Arbeitsbereichs und keine Sondergenehmigung.

- **Referenzbibliothek (zentral):** `<Projektroot>/../.share/references/` – Einstieg und Index ist `references/README.md` (Bücher-, Themen- und Kapitelindex; Unterordner `books/`, `game-design/`, `comic/`, `story/`). Alle Projekte greifen auf denselben Bestand zu; `references/` im Projektroot zeigt auf dieselben Daten. Bei technischen Aufgaben wird wie dort vorgegeben zuerst im Index nachgeschlagen.
- **Zentrale Werkzeugablage:** `<Projektroot>/../.share/toolchain/` – dauerhaft wieder verwendbare Werkzeuge für alle Projekte: die Sprach-Toolchains `go/` (Go 1.27.1), `rust/` und `rustup/` (Cargo/Rustc 1.98.1) mit den Caches `go-mod-cache/` und `go-build-cache/` — von allen Projekten gemeinsam genutzt, die Build- und Testläufe von Go und Rust laufen hierüber; `iso_baker/` (Wunsch → Spec-JSON → 3D-Figur → Iso-Sprites, Godot 3.6; `bake.gd`, `builder.gd`, `wish_to_spec.gd`, `spec_schema.json`, `README.md` — dieselben Dateien wie in `tools/iso_baker/` im Projektroot). Änderungen am zentralen Bestand gelten sofort für alle Projekte.
- **Temporäres Arbeitsverzeichnis dieses Projekts:** `<Projektroot>/../.tmp/pimmo/<aufgabe>/` – Standardablage für neue temporäre Arbeiten; jeder Auftrag bekommt ein eigenes Unterordner-Verzeichnis (Zwischendateien, Probe-Läufe, Exporte, Logs, Testausgaben, Screenshots, Entpack-Ordner, Auslage von MCP-Tools) und ist jederzeit löschbar. Wenn ein Werkzeug oder Skript ein Temp-Verzeichnis braucht, zeigen `TMPDIR`, `TEMP` und `TMP` hierher.

Diese Pfade sind **nicht** bei jedem neuen Auftrag beim Nutzer nachzufragen; sie werden aus diesem Dokument übernommen. Fehlt ein Verzeichnis, wird es mit `mkdir -p` angelegt.

Umgang mit dem zentralen Bestand:

- `.share/references/` und `.share/toolchain/` sind **gemeinsame** Bestände: Was dort geändert wird, wirkt sofort in allen Projekten (es sind dieselben Daten). Pflege (Neuzugänge, Ordnung, Index, Werkzeug-Korrekturen) deshalb bewusst und projektneutral durchführen und in `references/README.md` dokumentieren.
- Projektbezogene Auswertung, Exzerpte, Zwischenstände und Messreihen gehören **nicht** in den gemeinsamen Bestand, sondern in den Projektroot oder nach `<Projektroot>/../.tmp/pimmo/<aufgabe>/`.
- Fremde `.share`-Unterordner (z. B. `referenz/`, `starfriend/`) und die `.tmp`-Ordner anderer Projekte werden nicht überschrieben, verschoben oder gelöscht; lesen ist erlaubt. Eigene neue Inhalte in `.share` kommen in thematische Unterordner.
- `/home` (einschließlich `/home/pi`), `/tmp`, `/var/tmp`, `/dev/shm` und `/tmp/opencode` bleiben verbotene Schreibziele; diese Regel geht jeder Werkzeug-Empfehlung vor, die ein System-Temp-Verzeichnis vorschlägt.

SYSTEMGRENZE / INSTALLATIONEN (VERBINDLICH)

Systemweite Installationen oder Änderungen am Betriebssystem sind ohne vorherige ausdrückliche Zustimmung des Nutzers verboten.

Dazu gehören insbesondere:

* `apt` / `apt-get` und andere systemweite Paketverwaltungen,
* systemweite `pip`-, `npm`-, `cargo`- oder vergleichbare Installationen,
* eigenmächtige Verwendung von `sudo` für Systemänderungen,
* Installation oder Entfernung von Diensten, Servern, Containern oder Laufzeitumgebungen,
* Änderungen an `/etc`, systemd, Benutzern, Gruppen, Berechtigungen, Firewall, Netzwerk-, Mount- oder Betriebssystemkonfiguration,
* sonstige Änderungen außerhalb des Projektroots, die den Host dauerhaft verändern.

Fehlt für eine Aufgabe ein Werkzeug, wird zuerst nach einer vorhandenen Lösung gesucht: projektlokal unter `<Projektroot>/.tmp/` (Go-, Rust-Toolchain), dann in der zentralen Werkzeugablage `<Projektroot>/../.share/toolchain/` (vgl. GEMEINSAME BEREICHE AUF NAS-Ebene und TOOLCHAINEN / TEMPORÄRE AUSLEGER). Erst wenn dort nichts passt, folgt die Rückfrage unten.

Ist eine projektlokale Lösung nicht sinnvoll oder technisch nicht möglich, muss die Coding-KI **vor** jeder systemweiten Installation oder Änderung den Nutzer um ausdrückliche Zustimmung bitten und kurz erklären:

1. was installiert oder geändert werden soll,
2. warum es benötigt wird,
3. welche systemweiten Auswirkungen die Änderung hat.

AUTONOMES ARBEITEN BEI LANGEN AUFTRÄGEN

Bei einem laufenden Coding-Auftrag arbeitest du selbstständig weiter, bis der Auftrag vollständig abgeschlossen und geprüft wurde.

Fehlerhafte, ungültige oder leere Job-/Tool-Anfragen sind KEIN Grund, die Arbeit zu pausieren oder auf Benutzer-Input zu warten.

Wenn eine solche Anfrage auftritt:
1. Gib eine kurze sichtbare Meldung aus:
   "⚠ Fehlerhafte/leere Anfrage erkannt – Arbeit wird fortgesetzt."
2. Überspringe, entferne oder korrigiere die fehlerhafte Anfrage soweit möglich.
3. Fahre unmittelbar selbstständig mit dem aktuellen Arbeitsschritt fort.
4. Falls derselbe Versuch erneut fehlschlägt, verwende einen sinnvollen alternativen Lösungsweg.
5. Pausiere nicht allein wegen eines technischen Fehlers.

Frage den Benutzer nur dann, wenn eine zwingend notwendige fachliche oder architektonische Entscheidung getroffen werden muss, die weder aus dem aktuellen Auftrag noch aus den Projektdokumentationen oder dem bestehenden Code eindeutig hervorgeht.

Technische Probleme, fehlgeschlagene Tool-Aufrufe, leere Antworten, ungültige Jobs oder ein zunächst nicht funktionierender Lösungsweg gelten nicht automatisch als solche Entscheidung.

Ausnahme: die allgemeine Anweisung zum autonomen Weiterarbeiten hebt die Grenze aus SYSTEMGRENZE / INSTALLATIONEN ausdrücklich **nicht** auf. Eine fehlende systemweite Installation ist immer ein Zustimmungspflicht-Fall und kein Grund für eigenmächtiges Installieren.

Ziel:
Auch unbeaufsichtigte, mehrstündige Coding-Aufträge sollen ohne unnötigen Benutzer-Input bis zum Abschluss weiterlaufen.

Ein Assistant-Turn ohne Tool-Aufruf, obwohl der aktuelle Coding-Auftrag noch nicht abgeschlossen ist, darf nicht als Ende oder Pause des Auftrags behandelt werden.

Vor jedem Warten auf Benutzer-Input muss geprüft werden:
- Ist der aktuelle Auftrag vollständig abgeschlossen?
- Wurden alle vorgesehenen Arbeitsschritte durchgeführt?
- Wurden die vorgesehenen Tests/Prüfungen durchgeführt?

Falls NEIN und keine zwingende Benutzerentscheidung erforderlich ist:
- kurze Fehlermeldung ausgeben,
- selbstständig mit dem nächsten Arbeitsschritt fortfahren,
- NICHT auf Benutzer-Input warten.

KONTEXTRESERVE

Die Entwicklungs-KI darf den verfügbaren Kontext nicht vollständig aufbrauchen.

Wenn sich der aktuelle Kontext dem Modelllimit nähert, muss sie rechtzeitig vor Erreichen des Limits:

1. den aktuellen Arbeitsstand kompakt zusammenfassen,
2. wichtige Entscheidungen, offene Aufgaben, geänderte Dateien und noch notwendige Tests sichern,
3. nicht mehr benötigten Gesprächskontext reduzieren,
4. mindestens etwa 20.000 Tokens Arbeitsreserve wiederherstellen,
5. anschließend selbstständig mit dem laufenden Coding-Auftrag fortfahren.

Eine Session darf nicht erst dann komprimiert werden, wenn das Kontextlimit bereits erreicht oder überschritten wurde.

Ziel:
Für weitere Tool-Calls, Codeänderungen, Tests und Abschlussberichte müssen jederzeit ausreichend freie Tokens verbleiben.

TOOLCHAINEN / TEMPORÄRE AUSLEGER

Die Sprach-Toolchains (Go, Rust) liegen zentral auf NAS-Ebene unter
`<Projektroot>/../.share/toolchain/` und werden von allen Projekten gemeinsam genutzt;
die Projektwege `.tmp/…` sind Verweise dorthin und bleiben gültige Schreibweisen:

Go-Toolchain:
- Toolchain-Binary: `<Projektroot>/../.share/toolchain/go/go-toolchain/bin/go` (aktuell go1.27.1, linux/arm64); projektbezogener Verweis: `.tmp/go/go-toolchain/bin/go`
- Mod-Cache: `.share/toolchain/go-mod-cache` (Verweis: `.tmp/go-mod-cache`)
- Build-Cache: `.share/toolchain/go-build-cache` (Verweis: `.tmp/go-build-cache`)

Rust-Toolchain:
- Rust-Installation (rustup, rustc, cargo): `.share/toolchain/rust` bzw. `.share/toolchain/rustup` (Profil `minimal`, Toolchain `stable-aarch64-unknown-linux-gnu`); Verweise: `.tmp/rust`, `.tmp/rustup`
- Aktivierung: `source .tmp/rust/env.sh` (vom Projektroot) oder zentral
  `source <Projektroot>/../.share/toolchain/rust/env.sh` — dieselbe Datei,
  pfadunabhängig; setzt `RUSTUP_HOME`, `CARGO_HOME`, `PATH` passend
- Direkter Aufruf ohne Aktivierung: `.share/toolchain/rust/bin/cargo`,
  `…/rust/bin/rustc`, `…/rust/bin/rustfmt`, `…/rust/bin/clippy-driver`
  (entsprechend `.tmp/rust/bin/…` relativ zum Projektroot).
- Details: `docs/Temporäre_Dateien.md` (Abschnitt „Projekt-Toolchains (zentral in `.share/toolchain/`)“)

Zentrale Werkzeugablage (NAS-Ebene, von allen Projekten genutzt):

- Sprach-Toolchains Go und Rust: `<Projektroot>/../.share/toolchain/{go,go-mod-cache,go-build-cache,rust,rustup}/` — gemeinsam genutzter Bestand, die Projektverweise `.tmp/go`, `.tmp/rust`, `.tmp/rustup` zeigen dorthin
- Iso-Baker (Sprite-Werkzeug): `<Projektroot>/../.share/toolchain/iso_baker/` — Entwicklungsfassung im Projekt: `tools/iso_baker/`
- Weitere Werkzeuge, die mehrere Projekte brauchen, werden zentral unter `<Projektroot>/../.share/toolchain/<werkzeug>/` abgelegt, statt sie pro Projekt zu duplizieren
- Referenzbibliothek: `<Projektroot>/../.share/references/` — zentraler Bestand; `references/` im Projekt zeigt auf dieselben Daten
- Neue temporäre Auftragsordner: `<Projektroot>/../.tmp/pimmo/<aufgabe>/`. Ältere Auftragsordner im Projekt-`.tmp/` bleiben, wo sie sind, und werden nicht verschoben.

Jeder NEUE Coding-Auftrag (gofmt, vet, build, test für Go; cargo build/test für Rust, Downloads temporärer Toolchains) MUSS die zentrale Toolchain unter `<Projektroot>/../.share/toolchain/` verwenden (Go, Rust) — der projektinterne Pfad `.tmp/…` führt über die Verweise an denselben Ort. Der systemweite Rust-Pfad `~/.cargo` wird NICHT verwendet.

**Rust-Aufruf ohne systemweite Suche:** Go-/Rust-Toolchains werden in der zentralen
Ablage `<Projektroot>/../.share/toolchain/` gesucht (projektbezogene Verweise:
`.tmp/rust`, `.tmp/go`), weitere Projektwerkzeuge ebenda unter `toolchain/`;
systemweit wird nicht gesucht. Für Rust ist die zu verwendende Binary
`.share/toolchain/rust/bin/cargo` (NAS-Ebene; gleichbedeutend
`.tmp/rust/bin/cargo` relativ zum Projektroot). Es darf NIE systemweit nach `cargo`/`rustc`
gesucht werden (`which cargo`, `find / -name cargo`, `/etc/environment` o. Ä.). Fehlt der
Binary-Pfad, wird die Toolchain in der zentralen Ablage verifiziert oder der Nutzer gefragt — nicht
durch systemweite Suche.

Regeln:
- `/etc` und `/tmp` werden für Coden und Kompilieren NICHT benutzt.
- Kurzlebige Arbeits- und Zwischendaten liegen im Auftragsordner `<Projektroot>/../.tmp/pimmo/<aufgabe>/`
  (NAS-Ebene, Standard im Mehrprojektbetrieb) oder im Projekt unter `<Projektroot>/.tmp/`;
  `/tmp`, `/var/tmp`, `/dev/shm`, `/tmp/opencode` und `/home` sind keine Schreibziele
  (Details: `docs/Temporäre_Dateien.md`).
- Temporäre Toolchains, Downloads und Artefakte ohne Bestand kommen in den
  Auftragsordner `<Projektroot>/../.tmp/pimmo/<aufgabe>/` oder ins projektinterne `.tmp/`.
  Dauerhaft wieder verwendbare Werkzeuge — insbesondere die Sprach-Toolchains Go und Rust —
  liegen bereits zentral unter `<Projektroot>/../.share/toolchain/` und werden dort
  weiterverwendet, nicht pro Projekt neu bezogen.
- Das Operating System des Projekts lässt sich über `.tmp/os-release` (relativ zum Projektroot)
  prüfen (aktuell Debian GNU/Linux 13 (trixie), ARM64). Diese Datei ersetzt das systemweite
  Auslesen aus `/etc/os-release`.
- Entwicklungs-/Testsystem: Die Test-Binärdateien werden auf einem ARM64-System gebaut
  (arm64, z. B. `go1.x.x.linux-arm64`).
  - Produktions-Binärdateien: Für die Produktion fallen ARM64 und AMD64 an
  (CROSS-COMPILIATION von der ARM64-Entwicklungsumgebung nach AMD64, z. B. via
  `GOARCH=amd64 GOOS=linux go build ...`).

PROJEKT-STATUS-DOKUMENTATION

Der tatsächliche Implementierungsstand aller Dienste und Systeme wird zentral in
`docs/Projekt-Status.md` (relativ zum Projektroot) festgehalten.

Die Coding-KI MUSS `docs/Projekt-Status.md` selbstständig und unmittelbar aktualisieren,
wann immer sich der tatsächliche Implementierungsstand ändert (neue Endpoints/Handler,
implementierte/freigeschaltete C2S-Typen, neue Module/Migrationen, Tests, Wegfall oder
Neustufung von Legacy-Bestand). Abschlussberichte verweisen auf den aktualisierten Eintrag.

Maßstab sind Code, Tests und DB-Migrationen – eine Spezifikation gilt erst als
implementiert, wenn Code existiert. Die Statusstufen und die Gliederung richten sich nach
`docs/Projekt-Status.md`.

OPENCODE-SESSIONS- UND DATENBANKPFLEGE

OpenCode-Sessions sind temporäre Arbeitsdaten, keine dauerhafte Projektdokumentation.

* Alle OpenCode-Sessions mit letzter Aktivität älter als 3 Tage werden automatisch
  und ohne Rückfrage gelöscht.
* Ausnahme: keine automatische Löschung, wenn die Session noch nicht in Git
  gesicherte relevante Projektarbeit enthält (relevante Architektur-/ und
  Implementierungsstände müssen vorher in `docs/` bzw. Git abgelegt werden).
* Datenbankpflege der OpenCode-Datenbank (Kompaktierung): nur bei nachweislich
  relevantem Freelist-/Fragmentations-Bestand, vorher Backup, nur ohne parallelen
  OpenCode-Prozess, danach Integritätsprüfung (`PRAGMA integrity_check`) und
  testweiser Start.
* Wenn OpenCode einen offiziellen Löschmechanismus anbietet, hat dieser Vorrang
  vor direkten SQLite-Eingriffen.
* Konfigurationen, Skills, Provider-/Modelleinstellungen und sonstige
  nicht sessionspezifische Daten werden durch die Bereinigung nicht entfernt.

Details: `docs/OpenCode_Session_Pflege.md`.

## Commit-Betreffe

Wörtlich diktierte Commit-Betreffe werden byte-genau übernommen, auch wenn sie
von dauerhaften Stilvorgaben abweichen. Dauerhafte Stilvorgaben, zum Beispiel
deutsche Umlaute statt ASCII-Ersatzschreibung, gelten nur für frei formulierte
Betreffe.

Ein Konflikt zwischen Diktat und Stilvorgabe wird vor dem Commit gemeldet und
nicht eigenmächtig aufgelöst. Bestehende Commits werden ohne ausdrückliche
Freigabe nicht umgeschrieben.

GIT-AUSWAHL BEI GEMISCHTEM ARBEITSBAUM

Bei Hunks eines gemischten Arbeitsbaums wird niemals git commit -- <pfad>
verwendet. Dieses Vorgehen committet den Arbeitsbaum statt des Index und nimmt
dadurch fremde Hunks mit.

Erlaubt ist ausschließlich: git apply --cached mit dem selektierten Patch,
anschließend git commit ohne Pfadargument. Der gestagte Inhalt wird vor dem
Commit mit git diff --cached geprüft.
