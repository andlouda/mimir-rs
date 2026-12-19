# Mimir in Rust: Spezifikation

Stand: 19. Dezember 2026

## Ziel und Leitlinien

Die Rust-Version von Mimir ist ein Linux-Terminal für Coding-Agenten auf SSH-Hosts: Sie zeigt, was jeder Agent tut, meldet, wer auf dich wartet, und macht Kopieren und Einfügen über SSH verlässlich. Sie entsteht in einem neuen Repository; die Go-Version (Stand v0.8.47) bleibt eingefroren daneben bestehen.

Grundlage ist die Durchsicht des Go-Codes (rund 31.000 Zeilen Go, 32.000 Zeilen Frontend) und 28 Fragen zum gewünschten Umfang.

Sechs Leitlinien entscheiden im Zweifel:

- **Sicherheit und Stabilität zuerst.** Mimir soll in sicherheitskritischen Umgebungen bis hin zum militärischen Einsatz tragen (Vorgabe vom 19. Dezember 2026). Im Zweifel gewinnt die sicherere und stabilere Lösung vor der bequemeren: bewährte Verfahren statt Eigenbau bei Kryptografie und Anmeldung, Zero Knowledge (kein Server und kein Dritter sieht Geheimnisse oder Terminal-Inhalt im Klartext), Passkeys und Hardware-Schlüssel vor Passwörtern, und im Fehlerfall sperren statt durchlassen. Diese Leitlinie geht den anderen vor.
- **Agenten zuerst.** Jede Funktion muss dem Überblick über Agenten oder der Arbeit mit ihnen dienen. Der Admin-Werkzeugkasten der Go-Version (Vorlagen, Workflows, Playbooks) entfällt.
- **Kopieren und Einfügen ist eine geprüfte Kernfunktion.** Jede Regel aus dem Abschnitt dazu hat einen automatischen Test; ein Fehler dort blockiert ein Release.
- **Der Host bleibt sauber, wenn du es willst.** Eine SSH-Verbindung ohne tmux, ohne Hooks und ohne Dateien auf dem Host ist immer möglich.
- **Der Kern entscheidet, Oberfläche und KI fragen an.** Sitzungen, Rechte und Freigaberegeln liegen im Kern. Oberfläche, eingebaute KI und später Sprache und Sync sind Clients derselben Schnittstelle.
- **Lokal zuerst.** Ohne Konto und ohne Server voll benutzbar; der Sync-Server ist eine spätere Ergänzung.

### Zielgeräte

| Gerät | Architektur | Rolle |
| --- | --- | --- |
| Raspberry Pi 5, 4 Kerne, 16 GB, NVMe | 64-Bit-ARM | Entwicklungsrechner und Zielgerät |
| Laptops | x86-64 | Zielgerät, geprüft über automatische Builds und Tests |
| Surface mit ARM | 64-Bit-ARM | nachrangig; unter Linux, bis auf Weiteres ungetestet |

Pflicht sind der Pi und x86-64. Jede Änderung wird automatisch für beide Architekturen gebaut und getestet.

### Automatisches Testen

Alle Tests laufen auf dem Pi ohne Bildschirm, damit auch ein Coding-Agent sie dort ausführen kann. Playwright scheidet aus, weil es Browser steuert und Mimir keine Webseite ist.

| Ebene | Was geprüft wird | Womit |
| --- | --- | --- |
| Kern | Terminal-Gitter, Kopierregeln, SSH gegen einen lokalen Testserver, Hooks, Zeitleiste | gewöhnliche Rust-Tests |
| Oberfläche | Ansichten, Tastatur, Maus, Auswahl | GPUIs Testumgebung mit simulierter Eingabe, ohne Fenster |
| Gesamte App | echte App unter einem unsichtbaren Wayland- oder X11-Server mit Software-Rendering; Zwischenablage, Bild-Upload, Inbox | Steuerschnittstelle des Kerns für Aktionen und Abfragen, Bildschirmfotos für die Darstellung |

Die Steuerschnittstelle dient damit zugleich als Testzugang. Ein kleiner Teil davon (Pane öffnen, Text senden, Inhalt lesen, Zwischenablage abfragen) entsteht deshalb schon in Meilenstein 1 und ist nur in einem Testmodus aktiv; die Freigabe für die KI folgt in Meilenstein 5.

### Ergebnis der GPUI-Probe auf dem Raspberry Pi

GPUI 0.3.0 läuft auf dem Pi 5 unter Debian 12 sauber und sehr flüssig mit Software-Rendering; über die Pi-GPU zeichnet es beim Scrollen fehlerhaft. Gemessen am 18. Dezember 2026 mit einem Testfenster aus 20.000 Zeilen Monospace-Text.

| Zeichenweg | Ergebnis |
| --- | --- |
| Vulkan auf der Pi-GPU (V3D 7.1, Mesa 24.2.8) | startet; beim Scrollen bleiben alte Zeilen stehen, bis das Fenster neu gezeichnet wird |
| Vulkan mit Software-Rendering (llvmpipe) | sauber, sehr flüssig |
| OpenGL | startet nicht: keine Zeichenfläche für das Backend |
| Fertiger Zed-Build | startet nicht: verlangt GCC 14, Debian 12 hat GCC 12 |

Der erste vollständige Build des Testprogramms dauerte 12 Minuten 34 Sekunden, ein Neubau nach einer Änderung 7 Sekunden.

Folgen für Mimir:

- **Zeichenweg wählbar:** Eine Einstellung und ein Startschalter legen fest, ob Mimir die GPU oder Software-Rendering nutzt. Auf der Pi-GPU ist Software-Rendering der Standard, bis der Fehler behoben ist.
- **Fehlerbericht:** Das Testprogramm geht als Minimalfall an das GPUI-Projekt.
- **Release-Builds auf altem System:** Fertige Mimir-Builds entstehen auf Debian 12, damit sie auf Rechnern mit älteren Bibliotheken starten.
- **Noch zu messen:** Software-Rendering mit vielen Panes, großem Fenster und Hintergrundbild, während Agenten den Prozessor belasten.

## Umfang

Aus der Go-Version kommt etwa ein Drittel der Funktionen mit; neu sind Einmal-Freigabe, Sitzungs-Browser, Kostenübersicht, Port-Weiterleitung und die Steuerschnittstelle für die KI.

| Bereich | Erster Umfang | Entfällt | Später |
| --- | --- | --- | --- |
| Plattform | Linux, Wayland und X11 | Windows, macOS, WSL |  |
| Agenten | Claude Code, OpenCode | Codex, Gemini, Aider, Hermes |  |
| Agenten-Übersicht | Sidebar nach Host + Git-Verzeichnis, Badge, Desktop-Meldung, zentrale Inbox, Einmal-Freigabe | Projekte und Tasks |  |
| Agent-Panel | Antwort mit Links, MR-Verweisen und Codeblöcken; Sitzungszustand; Zeitleiste; kleine Lastanzeige | Prozess-Tab in voller Breite |  |
| Zeitleiste | Hook-Ereignisse, Telemetrie-Empfänger, Prozess- und Netzbeobachtung lokal |  | Prozess- und Netzbeobachtung auf SSH-Hosts |
| Neu für Agenten | Sitzungs-Browser, Token- und Kostenübersicht | Prompt an mehrere, Worktree-Verwaltung |  |
| Copy/Paste | Kopieren beim Markieren, Strg+Shift+C/V, Rechts- und Mittelklick, Bilder und Dateien zum Host | Dateien vom Host zurück |  |
| SSH | OpenSSH plus eingebaute Bibliothek, Jump Hosts, Port-Weiterleitung, gespeicherte Passwörter, Shell-Einstellungen ohne Dateien | SFTP-Dateibrowser, RC-Upload-Modi |  |
| Persistenz | tmux als Standard, Installationsangebot, nackter Modus |  | eigener Helfer auf dem Host |
| Oberfläche | Splits, Ordner, Minimieren, Verlaufssuche, Hintergrundbilder, Deutsch und Englisch |  |  |
| KI | Eingebaute KI per API-Aufruf, Steuerschnittstelle mit Rechte-Stufen, maskierte Brücke | Vorlagen, Workflows, Playbooks | Sprachsteuerung |
| Sonstiges | Notizen, Terminal-Mitschnitt, Audit-Log, Secrets-Vault, Selbst-Update | Befehlshistorie, .env-Betrachter | Aufnahme und GIF, Sync-Server |

## Architektur

Mimir besteht aus einem Kern, der alle Sitzungen und Agentendaten hält, und einer nativen GPU-Oberfläche ohne WebView. Beide sprechen über eine nachrichtenbasierte Schnittstelle miteinander.

```text
 Clients                         Kern                          Ziele
+--------------------------+    +--------------------------+    +---------------------------+
| Oberflaeche              |--->| Sitzungen und Verlauf    |    | SSH-Host                  |
| GPUI, ohne WebView       |    | SSH und Seitenkanal      |SSH |  - tmux-Sitzung           |
+--------------------------+    | Agentendaten, Zeitleiste |--->|  - Claude Code, OpenCode  |
| Eingebaute KI            |--->| Freigaberegeln           |    |  - Hook: Einmal-Freigabe  |
| API-Aufruf, Rechte-Stufen|    | Rechte-Stufen, Audit-Log |    +---------------------------+
+--------------------------+    | Secrets-Vault            |--->| Lokale Shell              |
: Sprache (spaeter)        :...>|                          |    +---------------------------+
: Sync-Server (spaeter)    :...>|                          |
+..........................+    +--------------------------+
```

Alle Clients nutzen dieselbe Schnittstelle des Kerns.

Die gestrichelten Clients kommen später und brauchen keinen Umbau, weil sie dieselbe Schnittstelle nutzen wie die Oberfläche.

Der Kern ist von Anfang an eine eigene Crate mit dieser Schnittstelle. Bis Meilenstein 4 läuft er im selben Prozess wie die Oberfläche; ab Meilenstein 5 als eigener Prozess hinter einem Unix-Socket. Dieselbe Schnittstelle nutzen dann die eingebaute KI, später Sprache und der Sync-Server. Lokale Sitzungen überleben einen Neustart der Oberfläche bis dahin über tmux.

| Aufgabe | Baustein | Bemerkung |
| --- | --- | --- |
| Oberfläche | [GPUI](https://phoronix.com/news/Zed-Splits-Out-GPUI) | seit 9. Dezember 2026 in eigenem Repository, noch vor Version 1.0 |
| Panels, Markdown, Andocken | [GPUI Kit / gpui-component](https://github.com/longbridge/gpui-component) | liefert Markdown-Darstellung und ein Dock-Layout |
| Terminal-Zustand | [alacritty\_terminal](https://docs.rs/alacritty_terminal) | Parser und Gitter; kennt weiche Umbrüche je Zeile |
| Terminal-Element | Eigenbau auf GPUI | [gpui-terminal](https://docs.rs/gpui-terminal) als Vorlage; dort fehlen Auswahl und Verlauf, also genau der Teil, der hier zählt |
| SSH, Standard | System-OpenSSH in einem PTY | \~/.ssh/config, ProxyJump, Agent und Hardware-Keys gelten unverändert |
| SSH, eingebaut | [russh](https://docs.rs/crate/russh/0.66.0) | für Profile mit gespeichertem Passwort; kann PTY-Sitzungen und Port-Weiterleitung |
| Agenten-Hooks | [Claude-Code-Hooks](https://code.claude.com/docs/en/hooks) | Ereignisse und Freigabeentscheidung |
| Laufzeit und Daten | tokio, SQLite, JSON-Dateien | SQLite für Zeitleiste und Sitzungsindex, Dateien für Einstellungen |

Die Versionen werden in Meilenstein 0 festgelegt. GPUI ist das größte technische Risiko, weil es noch keine stabile Version hat; Tauri mit xterm.js auf demselben Kern ist nur eine Notlösung, falls GPUI in Meilenstein 0 scheitert. Tauri nutzt unter Linux dasselbe WebKitGTK wie die Go-Version und brächte deren Darstellungsfehler unter Wayland und die GPU-Einschränkungen wieder mit.

## Terminal und Copy/Paste

Auswahl, Verlauf und Zwischenablage gehören immer Mimir, nie tmux und nie dem Programm im Pane. Damit entfallen die Überschneidungen der Go-Version, in der xterm.js, tmux und der Agent je nach Modus um Maus und Verlauf konkurrierten.

### Kopieren

- **Bedienung:** Markieren kopiert sofort. Zusätzlich Strg+Shift+C, Rechtsklick-Menü und die Primary Selection für Mittelklick.
- **Umbrüche:** Eine Zeile, die das Terminal nur wegen der Pane-Breite umbricht, wird als eine Zeile kopiert. Leerzeichen am Zeilenende und Rahmenzeichen von Agenten-Boxen werden entfernt.
- **Vom Programm umbrochener Text:** „Als eine Zeile kopieren“ bleibt im Kontextmenü für URLs und lange Befehle.
- **Lange Ausgaben:** Die Auswahl läuft beim Ziehen über den Rand in den Verlauf weiter. Dazu kommen zwei Befehle ohne Ziehen: „Ausgabe des letzten Befehls kopieren“ und „letzte Agenten-Antwort kopieren“.
- **Agenten-Antworten:** Antworten und Codeblöcke kommen aus der Sitzungsdatei des Agenten, nicht vom Bildschirm. Der Text ist damit exakt, unabhängig von Breite und Umbruch.
- **Maus beim Agenten:** Hat ein Programm die Maus übernommen, markiert Shift+Ziehen. Der Pane-Kopf zeigt das an.
- **Links:** URLs werden auch über Zeilenumbrüche hinweg erkannt. Verweise wie `!243` oder `#17` werden über das Git-Remote des Verzeichnisses zur vollen Adresse aufgelöst, hervorgehoben und sind per Klick zu öffnen oder zu kopieren.

### Einfügen

- **Text:** Strg+Shift+V, Rechtsklick und Mittelklick fügen immer als geklammertes Einfügen ein, damit mehrzeiliger Text nicht zeilenweise ausgeführt wird.
- **Steuerzeichen:** Zeichen, mit denen eingefügter Text die Klammer verlassen oder Tasten auslösen könnte (Escape, Strg+C), werden vor dem Einfügen entfernt.
- **Programme ohne geklammertes Einfügen:** Hat das Programm im Pane das geklammerte Einfügen nicht eingeschaltet, fügt Mimir einzeiligen Text direkt ein. Mehrzeiligen Text hält es zurück und fragt im Pane nach, bevor etwas gesendet wird; so gilt "nichts wird abgeschickt, bevor du Enter drückst" auch dort.
- **Bilder zum SSH-Host:** Ein Bild in der Zwischenablage wird über die bestehende Verbindung nach `~/.cache/mimir/paste/` hochgeladen, der Pfad landet im Prompt. Der Pane-Kopf zeigt Fortschritt und Fehler. In der Go-Version schlug das unbemerkt fehl; hier ist ein stiller Fehler ein Release-Blocker.
- **Dateien zum SSH-Host:** Eine auf das Pane gezogene Datei wird auf dieselbe Weise hochgeladen. Bei lokalen Panes wird nur der Pfad eingefügt.
- **Schreiben in die Zwischenablage vom Host (OSC 52):** je Profil schaltbar, Standard aus. Lesen der Zwischenablage durch den Host ist nie erlaubt.

### Verlauf mit tmux

Mimir führt den Verlauf selbst. Der bevorzugte Weg ist der Steuermodus von tmux, in dem tmux die rohe Ausgabe liefert und Mimir sie in sein eigenes Gitter schreibt. Probe 5 hat das bestätigt (`PROBE-RESULTS.md`): Die Ausgabe kommt vollständig und byte-gleich an, auch bei Agenten-Oberflächen. Der Rückfall auf das Verfahren der Go-Version entfällt. Mimir setzt für seine Sitzungen die Verlaufsgrenze von tmux passend zum eigenen Verlauf, damit sich das Gitter nach einem Abbruch wieder füllen lässt.

### Abnahmetests

Jeder Test läuft unter Wayland und X11, lokal und über SSH, mit und ohne tmux:

1. 300 Zeichen lange Befehlszeile in 80 Spalten kopieren: Ergebnis ist eine Zeile ohne Zusatzzeichen.
2. 5.000 Zeilen Ausgabe per Befehl und per Ziehen kopieren: Ergebnis ist vollständig und byte-gleich zur Quelle.
3. Codeblock aus einer Claude-Code-Antwort kopieren: Einrückung und Leerzeilen stimmen mit der Sitzungsdatei überein.
4. Screenshot in Claude Code und in OpenCode auf einem SSH-Host einfügen: Der Agent hängt das Bild an.
5. 40 Zeilen Text in einen Agenten einfügen: Nichts wird abgeschickt, bevor du Enter drückst.
6. `!243` in einem GitLab-Verzeichnis anklicken: Die richtige Merge-Request-Seite öffnet sich.

## SSH und Persistenz

Jedes SSH-Profil legt fest, wie die Sitzung gehalten wird; tmux ist der Standard, und eine Verbindung ganz ohne Spuren bleibt immer wählbar.

| Modus | Was auf dem Host passiert | Wiederaufnahme nach Abbruch |
| --- | --- | --- |
| tmux (Standard) | Mimir startet oder betritt eine eigene tmux-Sitzung je Pane | ja, samt laufendem Agenten |
| Nackt | nur die Shell, nichts wird angelegt | nein; der Pane-Kopf sagt das deutlich |
| Helfer (später) | ein Mimir-Programm im Home-Verzeichnis hält die Sitzung | ja, ohne tmux und ohne root |

**tmux fehlt:** Mimir erkennt das beim Verbinden und bietet die Installation an. Es zeigt den Paketbefehl für apt, dnf, pacman oder apk und führt ihn erst nach deiner Bestätigung aus. Ohne Bestätigung läuft die Sitzung nackt weiter.

**Zwei Verbindungswege:**

- **System-OpenSSH** ist der Standard. Mimir startet `ssh` in einem PTY, deine `~/.ssh/config` gilt unverändert. Eine geteilte Verbindung (ControlMaster) dient als Seitenkanal für Uploads, Sitzungsdateien und Hooks, ohne zweite Anmeldung.
- **Eingebaute Bibliothek** für Profile mit gespeichertem Passwort. Host-Schlüssel werden beim ersten Kontakt bestätigt und danach geprüft, wie in der Go-Version. Unsichere Altverfahren bleiben abgeschaltet.

**Funktionen je Profil:** Jump Hosts, lokale und entfernte Port-Weiterleitung, gespeichertes Passwort oder Passphrase im Vault.

**Shell-Einstellungen ohne Dateien:** Eine lokale Datei mit Aliasen und Prompt reist beim Verbindungsaufbau im Startbefehl mit und wird von bash direkt aus dem Speicher gelesen. Auf dem Host entsteht keine Datei, und `~/.bashrc` wird nicht angefasst. Die Größe ist auf einige zehn Kilobyte begrenzt. Für zsh ist der Weg offen, siehe offene Punkte.

**Übernahme aus der Go-Version:** einmaliger Import von `ssh_profiles.json` und `known_hosts`.

## Agentenmanagement

Mimir erkennt Claude Code und OpenCode in jedem Pane, lokal wie über SSH, und führt alle Agenten in einer Übersicht zusammen. Es startet keine Agenten selbst; das tust du im Pane oder später die KI über die Steuerschnittstelle.

### Übersicht

- **Sidebar:** gruppiert nach Host und Git-Verzeichnis, je Zeile Branch oder Worktree, Zustand (arbeitet, wartet, fertig) und der gerade laufende Tool-Aufruf mit Dauer.
- **Inbox:** eine Liste aller Agenten, die auf dich warten, über alle Hosts. Jeder Eintrag nennt Agent, Host, Verzeichnis, das Tool und den genauen Befehl.
- **Desktop-Meldung:** wenn ein Agent fertig ist oder wartet und sein Pane nicht vorne liegt. Die Meldung enthält nur Metadaten, keinen Terminal-Inhalt.

### Einmal-Freigabe

Jeder Tool-Zugriff eines Agenten muss je Host einmal von dir bestätigt werden, auch wenn der Agent im Automodus läuft. Danach gilt die Antwort als Regel.

1. Ein Hook auf dem Host meldet jeden Tool-Aufruf vor der Ausführung an Mimir.
2. Kennt Mimir für Tool und Befehlsmuster schon eine Regel, antwortet es sofort.
3. Sonst erscheint ein Eintrag in der Inbox. Du wählst: einmal erlauben, immer erlauben, ablehnen, immer ablehnen.
4. Ablehnung blockiert den Aufruf, und der Agent bekommt deinen Grund zu lesen. Erlaubnis lässt den Aufruf in die normale Rechteprüfung des Agenten weiterlaufen.

Der Hook kann nur verschärfen: Er lockert keine Verbotsregel des Agenten und gibt nie selbst eine Erlaubnis aus. Ist Mimir nicht erreichbar oder läuft die Wartezeit ab, wird der Aufruf blockiert. Das verlangt laut Probe 6 den Eintrag `"onFailure": "block"` am Hook und damit Claude Code ab Version 2.1.295 auf dem Host; ohne ihn lässt Claude Code den Aufruf bei einem hängenden oder fehlenden Hook durch. Die Einmal-Freigabe schützt vor Fehlgriffen des Agenten. Sie ist keine Sperre gegen jemanden, der die Einstellungen des Kontos ändern darf, denn Hooks lassen sich dort abschalten. Die Regeln liegen in einer lesbaren Datei je Host und lassen sich in den Einstellungen ändern. Die Funktion ist je Host abschaltbar und braucht die Erlaubnis, Hooks auf dem Host einzutragen.

Über SSH erreicht der Hook Mimir durch einen zurückgeleiteten Socket der bestehenden Verbindung. Fehlt der, dient ein Postfach-Verzeichnis auf dem Host als Rückfall, wie in der Go-Version.

### Agent-Panel

| Reiter | Inhalt |
| --- | --- |
| Antwort | letzte Antwort als formatierter Text; Codeblöcke mit Kopierknopf; Links und MR-Verweise hervorgehoben |
| Zustand | Sitzungstitel, erster und letzter Prompt, Token je Modell mit Cache-Anteil, verlinkte Pull und Merge Requests, Zusammenfassung nach dem Verdichten des Kontexts |
| Zeitleiste | Tool-Aufrufe mit Dauer und Ergebnis, Freigaben, Start und Stopp; Unteragenten eingerückt |

CPU und Speicher des Agenten stehen als kleine Anzeige im Pane-Kopf.

### Zeitleiste

Die Zeitleiste übernimmt das Format der Go-Version: eine JSONL-Datei je Sitzung mit denselben Feldern, damit vorhandene Auswertungen weiter funktionieren.

- **Hook-Ereignisse:** lokal und über SSH.
- **Telemetrie-Empfänger:** lokal wie bisher. Neu über SSH: Der Empfänger wird durch die bestehende Verbindung auf den Host zurückgeleitet. In der Go-Version waren SSH-Panes davon ausgenommen.
- **Prozess- und Netzbeobachtung:** lokal über `/proc`. Auf SSH-Hosts erst mit dem Helfer.
- **Schwärzung:** Geheimnisse werden vor dem Schreiben ersetzt, Prompt-Texte nie gespeichert.

### Sitzungs-Browser und Kosten

- **Sitzungs-Browser:** alle Sitzungen je Host, auch beendete, mit Titel, Verzeichnis, Datum und Volltextsuche. „Fortsetzen“ öffnet ein Pane im richtigen Verzeichnis und tippt den Fortsetzen-Befehl ein, ohne ihn abzuschicken.
- **Token und Kosten:** Summen je Agent, Host, Tag und Modell aus den Sitzungsdateien. Kosten sind eine Schätzung aus einer änderbaren Preistabelle; mit Abo zeigt Mimir nur Token.

### Datenquellen

| Agent | Lokal | Über SSH |
| --- | --- | --- |
| Claude Code | Sitzungsdateien, Hooks, Telemetrie | dieselben über den Seitenkanal |
| OpenCode | SQLite-Datenbank | offen; die Go-Version konnte das nicht, siehe offene Punkte |

## Eingebaute KI und Steuerschnittstelle

Die eingebaute KI ist ein gewöhnlicher API-Aufruf an ein Modell deiner Wahl, das über feste Werkzeuge des Kerns Panes und App bedienen darf. Sie ist kein Coding-Agent und ersetzt weder Claude Code noch OpenCode.

**Anbieter:** ein OpenAI-kompatibler Endpunkt (deckt lokale Modelle wie Ollama ab) und die Claude-API. Der Verbindungstest aus v0.8.47 bleibt.

**Werkzeuge der Schnittstelle:** Inbox lesen, Agentenstatus und Zeitleiste abfragen, eine wartende Freigabe erklären, Pane öffnen, schließen oder in den Vordergrund holen, sichtbaren Text eines Panes lesen, Text in ein Pane schreiben, Freigabe beantworten.

| Stufe | Die KI darf | Standard |
| --- | --- | --- |
| 1 Lesen | Inbox, Status, Zeitleiste und Pane-Inhalt lesen und erklären | an |
| 2 Navigieren | Panes öffnen, anordnen, in den Vordergrund holen | an |
| 3 Schreiben | Text in ein Pane einfügen, ohne Enter | aus |
| 4 Ausführen | Enter senden und Freigaben beantworten | aus, jede Aktion mit Rückbestätigung |

Drei Regeln gelten unabhängig vom Modell:

- **Der Kern prüft die Stufe,** nicht das Modell. Ein Werkzeugaufruf oberhalb der erlaubten Stufe wird abgelehnt und im Audit-Log vermerkt.
- **Terminal-Inhalt ist kein Auftrag.** Text aus Panes, Sitzungsdateien und Hooks wird dem Modell als Daten übergeben. Steht dort eine Anweisung, löst sie nichts aus.
- **Maskierte Brücke für ausgehende Aufrufe.** Bevor Pane-Inhalt an einen entfernten Anbieter geht, ersetzt Mimir Geheimnisse, IP-Adressen und Hostnamen durch Platzhalter und übersetzt Antworten zurück. Bei einem lokalen Modell ist das abschaltbar.

Die maskierte Brücke schützt nur, was Mimir selbst sendet. Was Claude Code oder OpenCode auf dem Host lesen, geht an deren Anbieter; dort greifen im ersten Umfang die Einmal-Freigabe und später das DLP-Gateway.

**Notizen** bleiben als Markdown-Panel mit „An Agent senden“.

## Secrets, Protokolle, Update

- **Secrets:** System-Schlüsselbund zuerst. Fehlt er, eine verschlüsselte Datei mit Master-Passwort (Argon2id) und optionalem FIDO2-Schlüssel als zweitem Zugang. Export und Import als portabler, verschlüsselter Vault. Die Datei der Go-Version wird nicht gelesen; Passwörter gibst du einmal neu ein.
- **Terminal-Mitschnitt:** Ausgabe je Pane auf der Platte, nach Neustart wieder sichtbar. Größe und Aufbewahrung sind einstellbar.
- **Audit-Log:** Verbindungen, Host-Schlüssel-Entscheidungen, Hook-Installationen, Freigaben und jede Aktion der KI mit Stufe.
- **Selbst-Update:** Download von GitHub Releases, SHA256-Prüfung, Austausch beim Neustart.
- **Sprache der Oberfläche:** Deutsch und Englisch.

## Später

Diese Funktionen sind nicht im ersten Umfang, bestimmen aber Entscheidungen der Architektur.

| Funktion | Was sie braucht | Heute schon vorbereitet durch |
| --- | --- | --- |
| Sprachsteuerung | Spracherkennung und Sprachausgabe als weiterer Client | Steuerschnittstelle und Rechte-Stufen |
| Sync-Server, selbst gehostet | Konto mit Anmeldung; gleicht Panes und Layout, SSH-Profile und Agenten-Stand ab; Secrets bleiben lokal | Kern als eigener Prozess; Zustand als versionierte Dokumente |
| Helfer auf dem Host | ein statisches Programm im Home-Verzeichnis | Persistenz-Modus je Profil; Seitenkanal |
| Prozess- und Netzbeobachtung über SSH | der Helfer | Zeitleisten-Format |
| Aufnahme und GIF | Asciicast-Schreiber am Ausgabestrom | Terminal-Mitschnitt |

### DLP-Gateway für Agenten

Ein Gateway zwischen Claude Code und der Claude-API kann prüfen und verändern, was der Agent selbst sendet. Claude Code lässt sich über `ANTHROPIC_BASE_URL` auf ein solches Gateway richten, und laut [Dokumentation](https://code.claude.com/docs/en/llm-gateway) bleibt dabei die Abo-Anmeldung aktiv, solange keine eigene Gateway-Anmeldung gesetzt ist.

- **Stufe 1, schwärzen und sperren:** Geheimnisse in Tool-Ergebnissen und Dateiinhalten werden vor dem Versand ersetzt oder die Anfrage wird abgelehnt; jede Anfrage steht im Audit-Log.
- **Stufe 2, umkehrbar maskieren:** IP-Adressen und Hostnamen werden durch Platzhalter ersetzt und in den Antworten zurückübersetzt, auch mitten im gestreamten Tool-Aufruf.
- **Ort:** Das Gateway muss dort laufen, wo der Agent läuft. Ein Agent in tmux arbeitet weiter, wenn Mimir geschlossen ist; ein Gateway auf deinem Rechner würde ihn dann anhalten. Auf SSH-Hosts gehört es deshalb in den Helfer.
- **Pflege:** Das Gateway muss neue Header und Funktionen von Claude Code durchreichen, sonst fallen diese Funktionen aus.
- **Offen:** ob OpenCode sich genauso umleiten lässt.

## Meilensteine

Sieben Schritte, jeder mit einem prüfbaren Ergebnis; ab Meilenstein 2 ist Mimir für die tägliche Arbeit benutzbar.

| Nr. | Inhalt | Fertig, wenn |
| --- | --- | --- |
| 0 | Technik-Proben: zuerst Zed auf dem Raspberry Pi 5 als Vulkan-Probe für GPUI; dann GPUI-Terminal-Element mit Auswahl, Textauswahl über formatierten Markdown-Text, Zwischenablage unter Wayland und X11, tmux-Steuermodus mit Claude Code, Hook-Verhalten im Automodus | zu jeder Probe steht eine Entscheidung im Repository; nur wenn Terminal-Auswahl oder Markdown-Auswahl in GPUI nicht lösbar sind, wechselt die Oberfläche auf die Notlösung Tauri |
| 1 | Terminal-Kern: lokale Panes, Splits, Verlauf, Suche, Kopieren und Einfügen, Steuerschnittstelle im Testmodus | Abnahmetests 1, 2 und 5 bestehen lokal |
| 2 | SSH: beide Verbindungswege, tmux-Modus, nackter Modus, tmux-Installationsangebot, Shell-Einstellungen ohne Dateien, Bild- und Datei-Upload, Secrets-Vault, Profil-Import | Abnahmetests 1 bis 5 bestehen über SSH; eine Sitzung übersteht App-Neustart und Verbindungsabbruch |
| 3 | Agenten sehen: Erkennung, Sidebar, Agent-Panel, Desktop-Meldung, Inbox, Links und MR-Verweise | Abnahmetests 3 und 6 bestehen; ein wartender Agent auf einem SSH-Host erscheint binnen 3 Sekunden in der Inbox |
| 4 | Agenten kontrollieren: Hooks, Einmal-Freigabe, Zeitleiste komplett, Sitzungs-Browser, Token und Kosten | ein unbekannter Befehl im Automodus wartet auf deine Antwort; die Zeitleisten-Datei ist mit dem Format der Go-Version lesbar |
| 5 | Kern als eigener Prozess, Steuerschnittstelle, eingebaute KI mit Rechte-Stufen und maskierter Brücke, Notizen | die KI beantwortet „wer wartet und warum?“ korrekt; ein Aufruf über der erlaubten Stufe wird abgelehnt und protokolliert |
| 6 | Abrundung: Ordner, Minimieren, Hintergrundbilder, Deutsch und Englisch, Audit-Log-Ansicht, Selbst-Update, Port-Weiterleitung in der Oberfläche | erste Version, die die Go-Version im Alltag ersetzt |

Aufwandsschätzungen fehlen bewusst: Sie hängen am Ergebnis von Meilenstein 0.

## Annahmen und offene Punkte

**Annahmen, die du nicht ausdrücklich bestätigt hast:**

- tmux ist reine Persistenzschicht; Maus, Auswahl und Verlauf gehören immer Mimir.
- Mimir installiert tmux nie ohne Bestätigung je Host.
- Allow/Deny-Knöpfe kommen über die Einmal-Freigabe wieder in den Umfang, obwohl sie in der Befragung nicht angekreuzt waren.
- Lokale Panes laufen ebenfalls in tmux, bis der Kern ein eigener Prozess ist. Umgesetzt als Standard mit Abschalter: Mimir nutzt einen eigenen tmux-Server ohne die Konfiguration des Nutzers; ohne tmux auf dem Rechner laufen die Panes direkt und enden mit Mimir, und das Fenster sagt das.
- Die Lizenz bleibt MIT, der Name bleibt Mimir.

**Offene Punkte:**

- [ ] OpenCode über SSH: Datenbank über den Seitenkanal abfragen oder kopieren? Klärung in Meilenstein 3.
- [ ] Einmal-Freigabe im Automodus: Laut Claude-Code-Dokumentation blockiert die Ablehnung eines Hooks in jedem Rechte-Modus, auch bei abgeschalteter Rechteprüfung (Probe 6 in `PROBE-RESULTS.md`). Die Bestätigung durch einen Versuch am installierten Claude Code ist die erste Aufgabe von Meilenstein 4 und braucht deine Zustimmung (`BLOCKED.md`); vorher wird die Einmal-Freigabe nicht als wirksam ausgegeben.
- [x] Einmal-Freigabe auf Hosts mit Claude Code vor 2.1.295: wird dort nicht angeboten, weil sie nicht sperren kann, wenn Mimir fehlt (entschieden am 19. Dezember 2026 nach der Leitlinie "Sicherheit und Stabilität zuerst").
- [ ] Einmal-Freigabe: Standardwert der Wartezeit auf deine Antwort (Claude Code selbst nimmt 600 Sekunden). Wird in Meilenstein 4 nach dem Versuch aus Probe 6 festgelegt; bei Zeitablauf wird in jedem Fall gesperrt.
- [ ] Einmal-Freigabe für OpenCode: Gibt es dort einen gleichwertigen Hook?
- [x] Shell-Einstellungen ohne Dateien für zsh: nur bash. Für zsh entsteht kein temporäres Verzeichnis auf dem Host (entschieden am 19. Dezember 2026; der Host bleibt sauber).
- [x] Muster der Einmal-Freigabe: „Immer erlauben“ gilt für den genauen Befehl. Gröbere Muster wie `git *` entstehen nur, wenn du sie selbst in die Regeldatei schreibst; zusammengesetzte Befehle werden Teil für Teil geprüft (entschieden am 19. Dezember 2026).
- [ ] Welches lokale Modell soll die eingebaute KI zuerst unterstützen, und auf welcher Hardware?
- [x] Sync-Server: Anmeldung mit Passkey oder Hardware-Schlüssel; ein Passwort allein reicht nicht. Der Server sieht nur verschlüsselte Daten (entschieden am 19. Dezember 2026).

* [ ] Raspberry Pi: Reicht Software-Rendering auch mit vielen Panes und unter Last? Die erste Probe war sauber und flüssig, siehe Ergebnis der GPUI-Probe.
* [ ] Surface mit ARM unter Linux: dieselbe Zed-Probe wie auf dem Pi, weil der Grafiktreiber dort ein anderer ist.

## Quellen

- Go-Version: [andlouda/mimir, v0.8.47](https://github.com/andlouda/mimir/releases/tag/v0.8.47), Commit 4c12c1b
- [Phoronix: Zed Editor Splits Out Its GPUI Rust UI Framework](https://phoronix.com/news/Zed-Splits-Out-GPUI)
- [gpui-component](https://github.com/longbridge/gpui-component)
- [gpui-terminal auf docs.rs](https://docs.rs/gpui-terminal)
- [russh 0.66.0 auf docs.rs](https://docs.rs/crate/russh/0.66.0)
- [Claude Code: Hooks](https://code.claude.com/docs/en/hooks)
