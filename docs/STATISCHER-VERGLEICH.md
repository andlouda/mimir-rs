# Mimir in Rust und Go – statischer Vergleich

**Stand 23. Dezember 2026.** Untersucht wurden der lokale Rust-Commit `ac69095d4c5bd40a04795a037088007bf0e66cff` und [andlouda/mimir v0.8.47](https://github.com/andlouda/mimir/tree/4c12c1b5adb6e3d7cc19769a66f55782eddcc669) mit Commit `4c12c1b5adb6e3d7cc19769a66f55782eddcc669`. Der Go-Tag und der beim Abruf gemeldete Standardbranch hatten dieselbe Revision. Lokale Änderungen am Rust-Arbeitsbaum sind ausgeklammert.

## Entscheidung für den Einsatz

**Für einen Linux-Arbeitsplatz mit SSH und kontrollierten Agentenzugriffen spricht mehr für Rust.** Bei einem geänderten Host-Schlüssel verlangt der Kern einen Fingerabdruck-Abgleich. Das Schreiben in die Zwischenablage ist je Profil begrenzt. Ein Kontrollaufruf kann am fehlgeschlagenen Audit-Eintrag scheitern. Diese Eigenschaften passen zum Ziel des Neubaus. Vor einer breiten Einführung würde ich die unterstützten Build-Varianten klären und die sicherheitsrelevanten Teile der großen Anfrageverarbeitung gezielt prüfen.

**Für einen gemischten Desktop-Bestand oder einen sofort benötigten System-Schlüsselbund spricht mehr für Go.** Die Anwendung hat eine vorhandene Release-Pipeline und kennt mehr Agenten. Die Backend-Dateien sind im Regelfall kleiner. Dafür kommen eine WebView, ein zweiter Paketmanager und die Schnittstelle zwischen Frontend und Go zum Prüfaufwand hinzu. Im Release-Prozess sind Teile der Prüfungen optional oder deaktiviert.

Die Ergebnisse beschreiben die beiden Anwendungen an diesen Revisionen. Aus Zeilenzahl, Testumfang oder Abhängigkeiten lassen sich weder Geschwindigkeit noch Speichernutzung oder eine allgemeine Sicherheitsrangfolge ableiten.

## Gemeinsame Messregeln

Beide Git-Stände wurden anhand derselben Kriterien untersucht. Dazu gehören Quellumfang, Dateigrößen, Funktionen, Verzweigungen, Trennung von Testcode, Abhängigkeiten, Build-Prüfungen, Release-Prozess und die fachlichen Regeln für SSH, Agenten und sensible Daten. Die Werkzeuge je Sprache unterscheiden sich. Die [Rohdaten](../benchmarks/compare/static-results.json) enthalten auch die fünf größten Dateien und Funktionen pro Bereich.

| Statische Messgröße | Rust inkl. GPUI | Go-Backend | Go-Frontend | Go gesamt |
|---|---:|---:|---:|---:|
| Dateien mit Anwendungscode | 145 | 161 | 117 | 278 |
| Anwendungszeilen | 135.509 | 31.112 | 24.791 | 55.903 |
| Testzeilen im Messbereich | 166.737 | 11.872 | 5.792 | 17.664 |
| Testzeilen je 100 Anwendungszeilen | 123,0 | 38,2 | 23,4 | 31,6 |
| Dateien mit mehr als 1.000 Anwendungszeilen | 37 | 2 | 2 | 4 |
| Funktionslänge im Median | 9 | 11 | 4 | – |
| Funktionslänge am 95. Perzentil | 59 | 53 | 25 | – |
| Längste Funktion in Zeilen | 1.556 | 357 | 265 | 357 |
| Funktionen mit mehr als 100 Zeilen | 83 | 10 | 2 | 12 |

Rust umfasst in diesem Messbereich das 2,42-Fache der Anwendungszeilen von Go einschließlich Web-Frontend. Die typische Rust-Funktion ist mit neun Zeilen kurz. Auffällig ist die Konzentration in einigen großen Dateien. Bei Rust überschreiten 25,5 % der Dateien die Marke von 1.000 Zeilen, bei Go inklusive Frontend 1,4 %. Die Schwellen dienen zur Auswahl für das Review. Ein großer Übersetzungsblock, eine Datentabelle und eine Verzweigung mit Seiteneffekten haben sehr unterschiedliche Wartungskosten.

### Wo sich ein Review lohnt

| Stelle | Gemessener Umfang | Bewertung und nächster Schritt |
|---|---:|---|
| Rust [`State::handle`](../crates/mimir-core/src/core.rs#L1537) | 1.556 Zeilen, 201 Verzweigungsstellen | Zentraler Verteiler vieler Request-Varianten. Die hohe Zahl enthält viele kurze `match`-Arme. Zuerst zusammengehörige SSH-, Vault- und Pane-Operationen mit ihren Fehlerantworten gruppieren. Reihenfolge von Prüfung, Zustandsänderung und Antwort beibehalten. |
| Rust [`run`](../crates/mimir-ui/src/main.rs#L902) | 716 Zeilen, 92 Stellen | Fensteraufbau und registrierte Rückrufe liegen zusammen. Aufbau und Ereignisbehandlung getrennt prüfen. |
| Go [`watchAgentSession`](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agentsvc/watch.go#L127) | 209 Zeilen, 45 Stellen | Dateiwechsel, Polling, Hook-Zuordnung und wartende Freigaben hängen zusammen. Die Zustandsübergänge für Sitzung und Freigabe zuerst isoliert beschreiben. |
| Go [`RunAITemplateTool`](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/ai.go#L1149) | 357 Zeilen, 26 Stellen | Richtlinien, Werkzeugauswahl und Maskierung gemeinsam prüfen. Die Trennung von lokalem und an Provider übergebenem Text ist besonders wichtig. |
| Web [`createTerminalInstance`](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/frontend/src/lib/actions/terminalActions.js#L191) | 265 Zeilen, 10 Stellen | Viele Initialisierungsaufgaben und Rückrufe. Bei Änderungen jeweils Registrierung und Freigabe der Ressourcen zusammen prüfen. |

## Statische Werkzeugergebnisse

Analyserechner war ein Raspberry Pi 5 mit Debian 12 auf ARM64. Verwendet wurden Rust 1.100.1, Go 1.25.10 und Node 22.23.4. Für den Go-Desktop wurden die benötigten GTK- und WebKit-Entwicklungsdateien in einem temporären Verzeichnis bereitgestellt. Das mit `go:embed` eingebundene Frontend wurde aus dem Lockfile gebaut.

| Prüfung | Rust | Go und Web |
|---|---|---|
| Format | `cargo fmt --all --check` bestanden | `gofmt -l` meldet nur [`app/ssh/profiles.go`](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/ssh/profiles.go#L37). Der Diff betrifft die Spaltenausrichtung. |
| Standardkonfiguration | `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` bestanden | `go vet -mod=readonly ./...` bestanden |
| Zusätzliche Konfiguration | `cargo check --locked --offline -p mimir-core --all-features` endet mit 101 und E0432/E0433 | `go vet -mod=readonly -tags 'desktop,production,webkit2_41' ./...` bestanden |
| Oberfläche | Im Workspace von Clippy erfasst | 139 JavaScript-Dateien mit `node --check` geprüft. 37 Svelte-Komponenten mit `compile(..., {generate: false})` ohne Warnung analysiert. |

**Der reproduzierbare Rust-Buildfehler betrifft das optionale Feature `system-keyring`.** [Cargo.toml](../crates/mimir-core/Cargo.toml#L30) deklariert es leer. [keyring_system.rs](../crates/mimir-core/src/keyring_system.rs#L18) importiert `secret_service`. Das Projekt dokumentiert die Zurückstellung in [BLOCKED.md](BLOCKED.md#L1304). Die Standardkonfiguration nutzt diesen Adapter nicht. Die beiden Fehlercodes haben dieselbe Ursache. Für die Freigabe entweder die optionale Abhängigkeit samt isoliertem Diensttest integrieren oder das Feature bis dahin aus dem angebotenen Satz entfernen.

## Gemeinsame Funktionen und unterschiedliche Regeln

| Kriterium | Rust | Go |
|---|---|---|
| Oberfläche und Kern | GPUI und Alacritty-Terminal. Die [Client-Schnittstelle](../crates/mimir-ui/src/client.rs#L8) ruft den Kern im selben Prozess auf. Die Modulgrenze bietet keine Prozessisolation. | [Wails bindet das App-Objekt](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/main.go#L62) an Svelte und xterm.js. Content Security Policy in `app/frontend/index.html`, DOMPurify in `app/frontend/src/lib/util.js`. |
| SSH und Schlüsselwechsel | Externes OpenSSH. [Entfernen eines alten Schlüssels](../crates/mimir-core/src/host_keys.rs#L381) prüft unter anderem gesendeten Fingerabdruck, eingetipptes Ende und Host-Zuordnung. Bei der nächsten Verbindung folgt die Annahme des neuen Schlüssels. | Go-SSH und eigener Known-Hosts-Speicher. [Unbekannte oder geänderte Schlüssel](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/app_ssh.go#L202) stoppen den Verbindungsversuch. Der Dialog warnt und zeigt den Fingerabdruck. [Nach Bestätigung](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/app_ssh.go#L519) kann der alte Eintrag ersetzt werden. |
| Geheimnisse | [Datei-Vault](../crates/mimir-core/src/secrets.rs#L4779) mit Argon2id und XChaCha20-Poly1305. [Prozesshärtung](../crates/mimir-core/src/harden.rs#L58) begrenzt Core-Dumps. Bei unvollständiger Härtung entfällt der [Passwort-Helfer](../crates/mimir-ui/src/main.rs#L305). | [System-Schlüsselbund und Datei-Backend](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/ssh/secrets.go#L138) mit Argon2id und AES-GCM. Mehrere Entsperrverfahren einschließlich Hardware-Schlüssel. |
| Zwischenablage über OSC 52 | Keine Leseantwort. [Profilfreigabe](../crates/mimir-core/src/pane.rs#L560) und [Textprüfung](../crates/mimir-term/src/host_clipboard.rs#L8) vor dem Schreiben. Höchstens 1 MiB und nur bestimmte Steuerzeichen. | Der [Provider](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/frontend/src/lib/terminals/osc52Clipboard.js#L9) gibt beim Lesen eine leere Zeichenfolge zurück. Nichtleeren Text reicht er an die Zwischenablage weiter. Die Rust-Profilprüfung ist an dieser Stelle nicht vorhanden. |
| Rechte für Agenten | [Unix-Socket](../crates/mimir-core/src/access_server.rs#L485) prüft die Benutzerkennung. Der [Kern](../crates/mimir-core/src/access.rs#L3138) verweigert Aufrufe bei gescheiterter Audit-Aufzeichnung. | [KI-Vorlagen](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/ai.go#L1149) prüfen Ausführungsfreigabe und Provider-Regeln. Die [Agentenbrücke](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/app_agent_mask.go) bietet Maskierung. Das ist ein anderer Arbeitsablauf als die Rust-Kontrollschnittstelle. |
| Lokaler Melde-Hook | [Auswahl definierter Felder](../crates/mimir-hook/src/main.rs#L254), maximal 1 MiB Eingabe und 4.096 Byte pro Meldung über einen Unix-Socket. Separate Prüf- und Aufzeichnungsmodi. | [Bis zu 2 MiB Eingabe](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agentsvc/hook.go#L24). [Gekürzte und maskierte Daten](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agents/hooks.go#L148) werden für den Beobachter in eine Cache-Datei mit Modus 0600 geschrieben. |
| Agenten und Sitzungen | [Zwei Agenten](../crates/mimir-agents/src/registry.rs#L8). Der [Claude-Parser](../crates/mimir-agents/src/transcript.rs#L46) verarbeitet bis zu 16 MiB, 4 MiB pro Zeile und 2.000 Gesprächsbeiträge. | [Sechs Agenten](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agents/registry.go#L34), für drei ist Transkriptzugriff markiert. [Dateileser](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agents/transcript.go#L12) mit 3 MiB Dateiende, standardmäßig 12 zurückgegebenen Nachrichten und Cache für 16 Auswertungen. |

### Drei Fälle für die fachliche Vergleichbarkeit

Die folgenden Resultate sind aus dem Code abgeleitet. Sie sind als Testvorgaben für einen späteren Lauf geeignet.

1. **Zwei gleich nahe Agenten.** Unter PID 100 stehen in der Reihenfolge der Prozessliste zuerst `300 100 claude`, dann `200 100 opencode`. [Rust](../crates/mimir-agents/src/process.rs#L213) sortiert pro Ebene nach PID und wählt OpenCode. [Go](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agents/process.go#L123) folgt hier der Eingabereihenfolge und wählt Claude. Für Zeitmessungen mit identischem Sollwert genau einen Treffer vorsehen. Mehrdeutige Bäume als eigenen Funktionstest behandeln.
2. **Unicode im Arbeitsverzeichnis.** Für `/p/🚀` ergibt [Rust](../crates/mimir-agents/src/claude.rs#L79) den Namen `-p---` und [Go](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agents/claude.go#L14) den Namen `-p--`. Rust zählt UTF-16-Einheiten, Go Unicode-Codepunkte. Welche Variante eine konkrete Claude-Code-Version schreibt, bleibt offen.
3. **Offene Nutzerfrage.** Bei einem offenen `AskUserQuestion` am Ende des Transkripts erkennt [Rust](../crates/mimir-agents/src/state.rs#L107) den Wartezustand. [Go](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/agents/state.go#L58) meldet in der reinen Transkriptauswertung zunächst `working`. Hooks können das sichtbare Ergebnis beeinflussen. Die Zustandsfunktion allein bildet die Anzeige nicht vollständig ab.

## CI, Abhängigkeiten und empfohlene Reihenfolge

1. **Go-Release absichern.** Der [Release-Workflow](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/.github/workflows/release.yml#L76) installiert Wails mit `@latest`. Er setzt `-SkipChecks` unter Windows und `--skip-audit` unter Linux und macOS. Das [Linux-Skript](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/app/scripts/release-linux.sh#L45) behält Go-Tests und Race-Tests bei. `govulncheck` hängt von der lokalen Verfügbarkeit ab. Vor Veröffentlichung dieselben verpflichtenden Prüfungen auf exakt dem Release-Commit verlangen, die Wails-CLI fest versionieren und Schreibrechte auf den Veröffentlichungsjob beschränken.
2. **Rust-Buildvarianten eindeutig machen.** Das oben beschriebene Keyring-Feature klären. Die [Rust-CI](../.github/workflows/ci.yml#L39) prüft Debian 12 auf x86-64 und ARM64 mit Format, Clippy und Tests unter dem Lockfile. Im untersuchten Workflow fehlen ein Release-Job und Aufrufe der vorhandenen Desktop-E2E-Skripte. Die [Go-CI](https://github.com/andlouda/mimir/blob/4c12c1b5adb6e3d7cc19769a66f55782eddcc669/.github/workflows/ci.yml#L19) führt auf Linux, Windows und macOS Frontend-Tests, Playwright und Go-Race-Tests auf. macOS ist im Release-Workflow experimentell.
3. **Beide Lieferketten nachvollziehbar halten.** Keine der zwei Rust- und neun Go-Workflow-Referenzen auf Actions ist auf eine vollständige Commit-SHA festgelegt. Versionen fixieren und Aktualisierungen kontrolliert einspielen. Der Rust-Workspace deklariert 23 direkte externe Laufzeitabhängigkeiten und 749 externe Lockfile-Einträge. Go führt 10 direkte und 31 indirekte Module. Das Frontend hat 10 direkte und 6 Entwicklungsabhängigkeiten sowie 148 Paketpfade im Lockfile. Diese Zählweisen sind unterschiedlich und sagen nichts über die Anzahl erreichbarer Schwachstellen. Für Releases Komponentenlisten und Prüfergebnisse je Zielarchitektur erzeugen.
4. **Große Funktionen schrittweise aufteilen.** Zuerst die in der Tabelle genannten Zustandsübergänge mit Verhaltensprüfungen absichern. Für beide Varianten die drei abweichenden Fälle oben als explizite Spezifikation führen. So bleiben fachliche Unterschiede bei einer späteren Optimierung sichtbar.

## Reproduktion und Grenzen

Die [Messroutine](../benchmarks/compare/static.py) liest die oben festgelegten Commits mit `git archive`. Sie benötigt Python ab 3.11 und die [versionierten Parser](../benchmarks/compare/requirements.txt). Vom Rust-Repository aus genügen folgende Schritte mit einer vorhandenen Go-Kopie oder einem frischen Klon in einem temporären Verzeichnis.

```sh
work=$(mktemp -d)
git clone --depth 1 --branch v0.8.47 https://github.com/andlouda/mimir.git "$work/go"
python3 -m venv "$work/venv"
"$work/venv/bin/python" -m pip install -r benchmarks/compare/requirements.txt
"$work/venv/bin/python" -B benchmarks/compare/test_static.py
"$work/venv/bin/python" -B benchmarks/compare/static.py "$work/go" > "$work/result.json"
diff -u benchmarks/compare/static-results.json "$work/result.json"
```

- Gezählt sind physische Zeilen einschließlich Kommentaren und Leerzeilen. Rust umfasst die `.rs`-Dateien unter `crates/` ohne Build-Skript. Tests unter `tests/`, `secrets_tests.rs` und per Syntaxbaum zugeordnete `#[cfg(test)]`-Abschnitte zählen getrennt. Go umfasst `.go` unter `app/`, mit `_test.go` und `internal/testenv` als Testcode. Web umfasst JS, CSS und Svelte in `frontend/src` und `frontend/tests`. Testverzeichnisse und `.test.js` bzw. `.spec.js` sind Testcode. Übersetzungsdateien, generierte Wails-Bindings, externe Pakete, Bau- und Hilfsskripte sowie die separaten Rust-E2E-Skripte liegen außerhalb des Zeilenvergleichs. Testzeilen messen keine Abdeckung.
- Die Funktionsanalyse erfasst Rust-`fn`, Go-Funktionen und Methoden sowie JS-Funktionen, Methoden und Pfeilfunktionen einschließlich der Svelte-Skriptbereiche. Verschachtelte JS-Funktionen zählen separat, Rust-Closures und Go-Funktionsliterale zum umgebenden Code. Keine Makroexpansion. Verzweigungsstellen zählen Bedingungen, Schleifen, Fallarme und in JS ternäre Ausdrücke. Das ist keine zyklomatische Komplexität. Perzentile nutzen den nächsthöheren Rang. Für `&raw[start..end]` wird der Bezeichner in der Parserkopie positionsgleich umbenannt, weil die Rust-Grammatik die Stelle sonst als Zeiger-Syntax liest. Der Originalcode blieb unverändert.
- Die Werkzeugprüfungen oben liefen auf den angegebenen Revisionen mit den Standardzielen des Rechners. Für Go vorher in `app/frontend` mit `npm ci --ignore-scripts` und `npm run build` die eingebetteten Dateien erzeugen, anschließend in `app/` prüfen. Für die Produktionsflags werden GTK 3 und WebKitGTK 4.1 samt Entwicklungsdateien benötigt.
- Kein Start der Desktop-Apps, kein Ausführen ihrer Tests, kein Zugriff auf echte SSH-Hosts, Schlüsselbunde oder Agentensitzungen. Keine Laufzeit-, Speicher-, Abdeckungs- oder CVE-Messung, keine Bestätigung der tatsächlichen CI-Läufe. Der Vergleich prüft ausgewählte Kontrollen im Quellcode und Workflow. Er ist keine Freigabe für einen sicherheitskritischen Einsatz.
