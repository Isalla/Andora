# Andora – NPC-Sprachsystem

**Status:** Fachliche Spezifikation / geplante Erweiterung, noch kein Implementierungsauftrag  
**Stand:** 27.10.2026  
**Zielsystem:** Godot 3.6 (GDScript 2), Rust-Realm, Go-Coordinator, externer STT-/TTS-Dienst  
**Sprache der Projektdokumentation:** Deutsch

## 1. Ziel und Abgrenzung

Das bestehende NPC-Freitext-Gesprächssystem soll später optional um Spracheingabe (Speech-to-Text, STT) und Sprachausgabe (Text-to-Speech, TTS) ergänzt werden. Spieler können weiterhin vollständig schriftlich mit NPCs interagieren. Die Sprachfunktionen sind eine alternative Ein- und Ausgabe, kein eigener NPC-Dialogpfad und keine Voraussetzung für Quests, Handel oder sonstige Spielinhalte.

**Nicht Bestandteil dieser Version:** Spieler-Voice-Chat, öffentliche Wiedergabe privater NPC-Gespräche, allgemeine frei konfigurierbare Tastenbelegung, verpflichtende Sprachinteraktion.

## 2. Verbindliche Produktentscheidungen

| Bereich | Vorgabe |
|---|---|
| Texteingabe | Immer verfügbar; alle NPC-Dialoge und Spielinhalte bleiben vollständig per Text nutzbar. |
| Spracheingabe | Optional in der Nutzung; kein eigener globaler Aktivierungsschalter erforderlich. Aufnahme ausschließlich bei gedrückter Push-to-Talk-Taste und geöffnetem NPC-Dialog. |
| Standardtaste | **Linke Alt-Taste** (`Left Alt`); `V` ist ausdrücklich ungeeignet, da es im Textdialog geschrieben wird. |
| AltGr / Kombinationen | Rechte Alt-Taste (`AltGr`) und andere Alt-Tastenkombinationen dürfen nicht versehentlich eine Aufnahme starten. |
| Sprachausgabe | Global in den Clienteinstellungen über eine Checkbox ein-/ausschaltbar. Ausgangsvorschlag: standardmäßig **aus**; endgültigen Default vor Implementierung bestätigen. |
| NPC-Antwort | Immer als Text im NPC-Dialog; nur bei aktivierter Sprachausgabe zusätzlich Audio. |
| Privatsphäre | Andere Spieler erhalten weder die Mikrofonaufnahme noch das erzeugte Audio eines privaten NPC-Gesprächs. |
| Stimmidentität | Jeder NPC hat ein dauerhaft zugeordnetes Stimmprofil; konsistente Stimme über Gespräche hinweg. |
| Mehrsprachigkeit | Architektur soll mehrere Eingabe- und Ausgabesprachen ermöglichen; konkreter Sprachumfang hängt von gewähltem Modell ab. |
| Berechnung | STT/TTS außerhalb des Raspberry-Pi-4-Spielclients auf separater Rechenhardware. |
| Tastenbelegung | Frei konfigurierbare Spieler-Tastenbelegung als **spätere Erweiterung**, kein Blocker für V1. |

## 3. Barrierefreiheit

1. Spieler, die nicht sprechen können oder möchten, verwenden den vollständigen NPC-Textchat.
2. Gehörlose und schwerhörige Spieler erhalten alle Antworten und relevanten Informationen im sichtbaren Textdialog.
3. Kein Questziel, Hinweis, Handelsschritt oder sonstiger Spielmechanismus darf ausschließlich durch gesprochene Sprache zugänglich sein.
4. Spracheingabe und Sprachausgabe sind funktional unabhängig: Text-Eingabe mit Audio-Ausgabe, Spracheingabe mit Text-Ausgabe und reine Textkommunikation müssen möglich sein.
5. STT-Erkennungsergebnisse sollen vor dem Absenden sichtbar und korrigierbar sein, damit Erkennungsfehler nicht unbeabsichtigt an den NPC gesendet werden. Die konkrete UX ist vor Umsetzung festzulegen.
6. Wenn STT/TTS ausfällt oder nicht erreichbar ist, bleibt der NPC-Textdialog uneingeschränkt verwendbar.

## 4. Bedienung im Godot-3.6-Client

### 4.1 Textmodus

- NPC-Dialog öffnen, Nachricht eintippen, wie bisher absenden.
- Bei ausgeschalteter Sprachausgabe ausschließlich Textantwort anzeigen.
- Bei eingeschalteter Sprachausgabe dieselbe Antwort zusätzlich abspielen.

### 4.2 Push-to-Talk

- Sprachaufnahme darf nur bei **geöffnetem, aktivem NPC-Dialog** starten.
- **Linke Alt-Taste gedrückt halten:** Aufnahme starten; **loslassen:** Aufnahme beenden.
- `AltGr`, Menü-/Systemkombinationen und andere Alt-Kürzel dürfen nicht als Push-to-Talk gewertet werden.
- Der Fokus im Texteingabefeld darf nicht zu unbeabsichtigten Aufnahmen oder verlorenen Texteingaben führen.
- Schließen des Dialogs, Fokusverlust oder Verbindungsabbruch muss die Aufnahme kontrolliert abbrechen.
- Keine dauerhafte Mikrofonüberwachung; keine automatische Aktivierung durch bloße Sprache.
- Mikrofonberechtigung erst bei Bedarf anfordern; bei Ablehnung weiterhin Textchat anbieten.
- Aufnahmelänge und Dateigröße begrenzen; Grenzwerte erst nach Messungen festlegen.

### 4.3 Einstellungen

- Globale Clienteinstellung: **„NPC-Sprachausgabe“** mit Checkbox.
- Einstellung lokal persistent speichern und beim Start wiederherstellen.
- Spracheingabe benötigt zunächst keinen gesonderten Ein-/Ausschalter, da sie nur durch bewussten Tastendruck aktiviert wird.
- Später: freie Tastenbelegung mit Konfliktprüfung, Tastaturlayout-/Plattformbeachtung und barrierefreier Alternativbelegung.

## 5. Vorgesehener Datenfluss

```text
Godot-3.6-Client
  ├─ Textnachricht ──────────────────────────────┐
  └─ Push-to-Talk → Audio → STT → erkannter Text ┤
                                                 ▼
                                 bestehender NPC-Dialogpfad
                                 Rust-Realm / Go-Coordinator
                                                 │
                                         NPC-Textantwort
                                                 │
                            ┌────────────────────┴───────────────────┐
                            ▼                                        ▼
                    NPC-Dialogtext                           TTS (optional)
                            │                                        │
                            └────────────────────┬───────────────────┘
                                                 ▼
                                     nur anfragender Client
```

**Integrationsprinzip:** Bestehende Zuständigkeiten, Session-/NPC-Zuordnung, Reichweitenprüfungen, Autorisierung und Serverautorität bleiben erhalten. Audio darf keinen alternativen Weg zu Spielaktionen eröffnen. Der Coordinator verarbeitet weiterhin Text und erzeugt Text; STT und TTS sind ergänzende Dienste. Die genaue Dienstanbindung und Audio-Transportstrecke werden vor der Implementierung anhand der tatsächlichen Codebasis entworfen.

## 6. Privatsphäre und Netzwerk

- Private NPC-Gespräche sind **keine räumlich hörbaren Weltgeräusche**.
- Sprachaufnahme, Transkript und NPC-Audio dürfen nicht an andere Spieler gebroadcastet werden.
- Audio und Textantwort werden dem richtigen Spieler, der richtigen Session und dem richtigen NPC-Dialog zugeordnet; veraltete Antworten nach Dialogwechsel dürfen nicht falsch abgespielt werden.
- Keine ungewollte dauerhafte Speicherung von Mikrofonaufnahmen; etwaige Speicherung, Logging und Löschfristen sind vor Umsetzung ausdrücklich festzulegen.
- Discord oder andere externe Kommunikationsprogramme sind unabhängig: Wenn Discord das Mikrofon ebenfalls verwendet, kann es die Sprache des Spielers weiterhin übertragen. Andora kann dies nicht unterbinden.
- Transport, Zugriffsschutz, Missbrauchsbegrenzung, Eingabevalidierung und Ressourcenlimits sind vor Freigabe zu prüfen.

## 7. NPC-Stimmen und Mehrsprachigkeit

- Stimmprofile werden eindeutig und dauerhaft an NPC-Identitäten gebunden, nicht zufällig je Anfrage gewählt.
- Ein Profil kann Modellkennung, Voice-/Referenzkennung, Sprache, Sprechtempo und Stilvorgaben enthalten – **nur soweit das ausgewählte TTS-Modell diese Parameter tatsächlich unterstützt**.
- Beispiel: Borin erhält eine tiefe, raue, mürrische Stimme; seine Identität muss auch bei unterschiedlichen Emotionen oder Sprachen erkennbar bleiben.
- Sprache und Stimme dürfen nicht als Grundlage für serverautoritative Entscheidungen dienen.
- Mehrsprachige Antworten sind wünschenswert, aber erst nach Modelltests zuzusagen.
- Referenzstimmen dürfen nur mit den erforderlichen Nutzungsrechten verwendet werden.

## 8. Ressourcen und Laufzeitverhalten

- Zielclient ist ein Raspberry Pi 4 mit Godot 3.6; auf dem Client nur Aufnahme, Anzeige, Wiedergabe und erforderliche leichte Vor-/Nachverarbeitung.
- STT-/TTS-Inferenz erfolgt auf einem separaten Dienst; Latenz, VRAM-/RAM-Bedarf und Parallelität müssen mit realer Hardware gemessen werden.
- Streaming ist eine mögliche Optimierung, keine zugesicherte V1-Funktion.
- Wiederverwendbare, unveränderliche NPC-Äußerungen können später zwischengespeichert werden, sofern Sprache, Stimme und Kontext korrekt berücksichtigt werden.
- Keine pauschale 64-Stimmen-Grenze annehmen; Audiokanalgrenzen sind von Plattform, Audio-Engine und Hardware abhängig.
- **Öffentliche NPC-Umgebungsstimmen** (z. B. Marktschreier) sind ein eigenes, späteres Feature mit Distanz-/Lautstärkeregelung und gehören nicht zum privaten Dialog-Audio.

## 9. Modell- und Technologieauswahl: offen

Drama 3 ist ein zu prüfender Kandidat, **keine festgelegte Abhängigkeit**. Ebenso können andere geeignete deutsche bzw. mehrsprachige STT-/TTS-Modelle evaluiert werden. Vor einer Auswahl müssen mindestens nachgewiesen werden:

- Deutsche Sprachqualität, verständliche Aussprache und konsistente NPC-Stimmen.
- Tatsächlicher Speicherbedarf und Latenz auf verfügbarer Hardware.
- Gleichzeitige Anfragen, Warteschlangen und Fehlerverhalten.
- Nutzungsbedingungen/Lizenz für den geplanten Spieleinsatz.
- Reproduzierbare Bereitstellung und geeignete Schnittstelle zur bestehenden Architektur.

## 10. Umsetzungsschritte für Qwen (später, nach ausdrücklicher Beauftragung)

1. **Read-only Bestandsaufnahme:** Tatsächlichen NPC-Freitextpfad, Godot-Input-Verarbeitung, Einstellungen, Audiofähigkeit, Authentifizierung und Transport dokumentieren. Keine Dateinamen, APIs oder Zustände erfinden.
2. **Technikentscheidung:** STT-/TTS-Dienst und Schnittstellen anhand Messungen und Lizenzprüfung vorschlagen; Rückfragen bei offenen Produktentscheidungen.
3. **Kleine, getrennt prüfbare Änderungen:** Zunächst globale TTS-Checkbox und unveränderte Textfunktion, dann private TTS-Ausgabe, danach Push-to-Talk/STT-Eingabe.
4. **Tests:** Text-only, TTS an/aus und Neustart-Persistenz, Mikrofon verweigert, Alt/AltGr/Tastenkombinationen, Dialogabbruch, parallele Spieler, falsche Session, STT-/TTS-Ausfall, deutsche Aussprache und NPC-Stimmkonstanz.
5. **Freigabe:** Nachweis, dass vorhandene NPC-Dialoge, Quests und serverautoritative Aktionen unverändert funktionieren. Berichte und Projektdokumentation auf Deutsch.

**Projektregel:** Der lokale, gitignorierte `testclient/` ist kein zu committender Bestandteil und kein Release-Blocker. Versionierte gemeinsame Protokolldateien sind separat zu beurteilen. Bei späteren Sicherheits-Audit-Fixes gilt weiterhin: jeder einzelne Befund bekommt seinen eigenen Commit und Push nach Prüfung und Freigabe.

## 11. Abnahmekriterien

- [ ] Ohne Mikrofon und ohne TTS sind sämtliche NPC-Interaktionen per Text möglich.
- [ ] Alle gesprochenen NPC-Antworten erscheinen vollständig auch als Text.
- [ ] Globale TTS-Checkbox funktioniert und bleibt nach Client-Neustart erhalten.
- [ ] Aufnahme startet nur bei gedrückter linker Alt-Taste im aktiven NPC-Dialog.
- [ ] `V`, `AltGr` und Alt-Tastenkombinationen lösen keine unbeabsichtigte Aufnahme aus.
- [ ] Andere Spieler erhalten weder Aufnahme noch privates NPC-Audio.
- [ ] Gleichzeitige Dialoge verschiedener Spieler bleiben sauber getrennt.
- [ ] Jeder NPC behält seine konfigurierte Stimme über mehrere Gespräche.
- [ ] Ausfall von STT/TTS blockiert niemals den Textdialog.
- [ ] Keine Sprachfunktion kann Spielregeln oder serverautoritative Prüfungen umgehen.
- [ ] Client bleibt auf Raspberry Pi 4 ressourcenschonend.

## 12. Bewusst offene Punkte

- Welches STT-/TTS-Modell und welcher Dienst werden verwendet?
- Soll TTS beim ersten Start standardmäßig deaktiviert sein? (Vorgeschlagen: ja.)
- Wird ein STT-Transkript vor dem Absenden bestätigt oder direkt versendet? (Vorgeschlagen: editierbar/bestätigbar.)
- Welche Sprachen sind zum Start tatsächlich verfügbar?
- Welche Aufnahme-/Audioformate, Transportwege und Größenlimits passen zur vorhandenen Implementierung?
- Wie werden Serverlast, Parallelität, Timeouts und mögliche Audiocaches konkret begrenzt?

**Wichtig:** Dieses Dokument beschreibt die vereinbarte Zielrichtung. Es autorisiert noch keine Codeänderungen, Migrationen, Commits oder Pushes.
