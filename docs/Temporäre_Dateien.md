## Temporäre Dateien

Für **dauerhafte Projektdateien und bewusst über Arbeitsschritte/Sessions
erhaltene lokale Hilfsmittel** ist der projektinterne Ordner

`.tmp`

(relativ zum Projektroot, dem Root des aktuell geöffneten Andora-Repositories)
zu verwenden. **Ausnahme im Mehrprojektbetrieb:** Die gemeinsam genutzten
Werkzeug-Toolchains (Go, Rust) und persistenten Toolchain-Caches liegen zentral
auf NAS-Ebene unter `<Projektroot>/../.share/toolchain/` (siehe Abschnitt
„Projekt-Toolchains" unten); die Projektverweise `.tmp/go`, `.tmp/rust`,
`.tmp/rustup` zeigen dorthin. Neue temporäre Auftragsordner liegen vorrangig
unter `<Projektroot>/../.tmp/pimmo/<aufgabe>/`.

Dauerhafte Projektdateien dürfen den Projektroot nicht verlassen und
dürfen nicht in systemweiten temporären Verzeichnissen abgelegt werden.

### Kurzlebige Arbeits- und Zwischendaten

Sämtliche temporären Arbeits- und Zwischendaten liegen ausschließlich unter
`<Projektroot>/.tmp/`, bei Bedarf in Zweck-Unterverzeichnissen. Systemweite
Verzeichnisse wie `/tmp`, `/var/tmp` oder `/tmp/opencode` sind keine
Schreibziele. Die Regel gilt für Dateien, die ein Auftrag oder ein Werkzeug
bewusst anlegt. Wählt ein Werkzeug seinen Temp-Pfad selbst, ist `TMPDIR` auf
`<Projektroot>/.tmp/tmp` zu setzen; schreibt es trotzdem außerhalb, ist das
ein Befund und zu melden, kein stillschweigend hingenommener Zustand.

Grund: Das System liegt auf einer SD, der Projektroot auf einer HDD.
Systemweite Verzeichnisse können auf der SD liegen (`/`, `/var/tmp`);
Schreiblast auf der SD ist zu vermeiden, weil ihre Lebensdauer das Risiko
trägt. `/tmp` ist auf diesem Host ein tmpfs und damit flüchtig: Nach einem
Neustart existieren dort keine Artefakte mehr. Prüfnachweise, die über einen
Auftrag hinaus belegt bleiben sollen, gehören deshalb in `.tmp/` auf der HDD.
Zweiter Grund: Projektgrenze.

Grund der `TMPDIR`-Vorgabe ist die Projektgrenze, nicht die SD-Schonung:
`/tmp` ist ein tmpfs. Ein großer Build schreibt außerdem gegen die Größe
dieses tmpfs; meldet ein Lauf „No space left on device", obwohl auf der
HDD Platz ist, ist das die tmpfs-Grenze und kein Plattenproblem.

Es gelten zwei Grenzen:

* **Keine Schreibvorgänge außerhalb des Projektroots.**
* **Atomare projektinterne Schreibvorgänge** bleiben an ihrem jeweiligen Ort:
  temporäre Dateien, die Teil einer sicheren Rename-/Persistenzlogik sind,
  werden weiterhin dort erzeugt, wo der atomare Vorgang stattfindet
  (z. B. die `.tmp-*`-Write-Dateien der Coordinator-Queue unter
  `COORDINATOR_DATA_DIR`). Ein Umweg über `/tmp` würde die atomic-rename-
  Garantie auf demselben Dateisystem brechen.

Projekt-Toolchains (Go, Rust, Mod-/Build-Caches) liegen dauerhaft zentral in
`.share/toolchain/` (NAS-Ebene) und werden von allen Projekten gemeinsam genutzt;
`.tmp/go`, `.tmp/go-mod-cache`, `.tmp/go-build-cache`, `.tmp/rust` und
`.tmp/rustup` im Projekt sind Verweise dorthin.

Systemweite Installationen oder sonstige persistente Änderungen außerhalb
des Projektroots bleiben weiterhin zustimmungspflichtig (siehe
`OpenCode_Session_Pflege.md`).

### Einschlägige Fälle im Projekt

Dies gilt insbesondere für:

* temporäre Arbeitsdateien und Zwischenstände
* generierte temporäre Konfigurationen
* Build-/Hilfsdateien, sofern deren Speicherort steuerbar ist
* temporäre Queue- und Recovery-Dateien (zwingend projektintern, siehe oben)

→ Diese liegen in `.tmp/` (bei Bedarf mit passenden Unterverzeichnissen)
bzw. am Ort des jeweiligen atomaren Schreibvorgangs, niemals in
systemweiten temporären Verzeichnissen.

## Projekt-Toolchains (zentral in `.share/toolchain/`)

Die Build- und Test-Toolchains liegen zentral auf NAS-Ebene unter
`<Projektroot>/../.share/toolchain/` und werden von allen Projekten gemeinsam
genutzt. Die bisherigen Projektwege `.tmp/go`, `.tmp/go-mod-cache`,
`.tmp/go-build-cache`, `.tmp/rust` und `.tmp/rustup` sind Verweise auf die
zentralen Ordner und bleiben gültige Schreibweisen — bestehende Anleitungen
funktionieren darüber unverändert weiter. Die Coding-KI verwendet diese
Toolchains für Bauen und Testen und installiert keine systemweiten Toolchains.

| Toolchain | Zentraler Speicherort (`<Projektroot>/../.share/toolchain/…`) | Gültiger Verweis im Projekt |
|---|---|---|
| Go | `go/go-toolchain/bin/go` | `.tmp/go/go-toolchain/bin/go` |
| Go-Mod-Cache | `go-mod-cache` | `.tmp/go-mod-cache` |
| Go-Build-Cache | `go-build-cache` | `.tmp/go-build-cache` |
| Rust (rustup + rustc + cargo) | `rust` (bin: `rust/bin`) und `rustup` (rustup-Instanz) | `.tmp/rust`, `.tmp/rustup` |

Rust-Toolchain aktivieren: die zentrale `env.sh` bestimmt ihren Pfad
dateileitend und funktioniert aus jedem Verzeichnis, auch ohne
Projektbezug:

```sh
# zentral, aus beliebiger Lage
source <Projektroot>/../.share/toolchain/rust/env.sh

# bzw. vom Projektroot aus – derselbe Effekt über den Verweis
source .tmp/rust/env.sh
```

Sie setzt `CARGO_HOME` und `RUSTUP_HOME` auf die zentralen Ordner und ergänzt
`PATH`. Alternativ explizit (ohne Source-Datei), mit `$WS` als NAS-Projektwurzel
(`= <Projektroot>/..`):

```sh
export CARGO_HOME="$WS/.share/toolchain/rust"
export RUSTUP_HOME="$WS/.share/toolchain/rustup"
export PATH="$CARGO_HOME/bin:$PATH"
```

Temporäres Verzeichnis für Build- und Testläufe ist der Auftragsordner auf
NAS-Ebene (Standard für neue Aufträge) oder das projektinterne `.tmp/`;
`/tmp` u. ä. bleiben tabu:

```sh
# $TMPROOT = <Projektroot>/../.tmp/pimmo/<aufgabe>  (Standard)
#        oder <Projektroot>/.tmp                    (projektintern)
mkdir -p "$TMPROOT/tmp"
export TMPDIR="$TMPROOT/tmp"
```

Bauen/Testen des Realm-Server (Rust) mit der zentralen Toolchain:

```sh
source <Projektroot>/../.share/toolchain/rust/env.sh
export TMPDIR="<Projektroot>/../.tmp/pimmo/<aufgabe>/tmp"; mkdir -p "$TMPDIR"
cargo build --manifest-path src/realm-rs/Cargo.toml
cargo test  --manifest-path src/realm-rs/Cargo.toml
```

Go direkt aufrufen (gofmt, vet, build, test) und dabei die zentralen Caches
verwenden — die Umgebungsvariablen nur dann setzen, wenn sie nicht schon
global zeigen; die Projektverweise `.tmp/go-mod-cache` und `.tmp/go-build-cache`
führen an dieselben Orte:

```sh
GO=<Projektroot>/../.share/toolchain/go/go-toolchain/bin/go
GOMODCACHE=<Projektroot>/../.share/toolchain/go-mod-cache \
GOCACHE=<Projektroot>/../.share/toolchain/go-build-cache \
  "$GO" build ./...
```

Die Rust-Toolchain umfasst `rustc`, `cargo` und `rustup` im Profil `minimal`
(Toolchain `stable-aarch64-unknown-linux-gnu`). Fehlt der zentrale Bestand, wird
die Toolchain zentral neu bezogen — der Download ist vorher rückzubestätigen
(siehe Installationsregel in `docs/ai_jobs.md`):

```sh
WS=<Projektroot>/..   # NAS-Projektwurzel
mkdir -p "$TMPROOT/tmp"; export TMPDIR="$TMPROOT/tmp"
CARGO_HOME="$WS/.share/toolchain/rust" RUSTUP_HOME="$WS/.share/toolchain/rustup" \
  "$WS/.share/toolchain/rustup/rustup-init" -y --profile minimal
```

Einzelne Projekte legen keine eigenen Kopien der Sprach-Toolchains mehr an;
neue Werkzeuge für mehrere Projekte kommen nach `.share/toolchain/<werkzeug>/`.
