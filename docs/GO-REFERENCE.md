# Nachschlagewerk: die Go-Version

Die Go-Version liegt unter `https://github.com/andlouda/mimir`, Stand v0.8.47 (Commit 4c12c1b). Alles Baubare liegt dort unter `app/`. Sie wird nicht weiterentwickelt und dient nur als Quelle für Logik und Erfahrungen.

```sh
git clone --depth 1 --branch v0.8.47 https://github.com/andlouda/mimir.git mimir-go
```

Umfang: rund 31.000 Zeilen Go ohne Tests, 12.000 Zeilen Go-Tests, 32.000 Zeilen Frontend (Svelte, xterm.js).

## Was sich zu portieren lohnt

Die Tests der Go-Version sind oft die beste Beschreibung des gewünschten Verhaltens. Vor dem Portieren einer Datei zuerst deren `_test.go` lesen.

### Agenten

| Pfad in `app/` | Inhalt | Verwendung im Neubau |
| --- | --- | --- |
| `agents/registry.go` | Liste der erkannten Agenten und ihrer Programmnamen | nur Claude Code und OpenCode übernehmen |
| `agents/claude.go` | Namensschema der Projektverzeichnisse von Claude Code, Auffinden der Sitzungsdatei | portieren |
| `agents/transcript.go`, `agents/state.go` | Nachrichten aus der Sitzungsdatei, Zustand aus dem Dateiende | portieren |
| `agents/activity.go` | welche Dateien ein Agent gelesen oder geändert hat | portieren für den Zustand-Reiter |
| `agents/opencode.go` | Lesen der SQLite-Datenbank von OpenCode | portieren; über SSH noch offen |
| `agents/hooks.go`, `agentsvc/hook.go`, `agentsvc/hook_scan.go` | Hook für Freigabe-Meldungen, Postfach-Verzeichnis, Zuordnung von Sitzung zu Pane über die Prozess-ID | Grundlage für `mimir-hook` und die Einmal-Freigabe |
| `agentsvc/agents.go`, `agentsvc/watch.go` | Erkennung je Pane, Zustandsmeldungen an die Oberfläche | portieren |
| `agentsvc/projects.go` | Gruppierung nach Host und Git-Verzeichnis, Notizen je Sitzung | portieren (ohne Projekte und Tasks) |
| `agentsvc/offline.go` | beendete Sitzungen auflisten | Grundlage für den Sitzungs-Browser |
| `agentsvc/rerender.go` | Umgang mit Ausgabe, die Claude Code selbst in Pane-Breite umbricht | lesen; erklärt, warum Antworten aus der Sitzungsdatei kommen |
| `agentworkspace/` | Projekte, Tasks, Zuordnungen | nicht übernehmen |

### Zeitleiste

| Pfad | Inhalt | Verwendung |
| --- | --- | --- |
| `timeline/event.go` | Ereignisformat (JSONL, Schema-Version 1) | Format unverändert übernehmen |
| `timeline/store.go` | Dateien je Sitzung, Rotation, Aufbewahrung | portieren |
| `timeline/attribution.go` | Zuordnung von Prozessen und Verbindungen zu Tool-Aufrufen | portieren |
| `timeline/from_otel.go`, `otlp/` | Telemetrie-Empfänger (OTLP über HTTP, JSON) | portieren |
| `procwatch/linux.go`, `procwatch/linux_parse.go` | Prozessbaum und Sockets über `/proc` | portieren; Windows-Teil entfällt |
| `redact/` | Schwärzung von Geheimnissen in strukturierten Daten | portieren |
| `docs/agent-timeline.md` | vollständige Beschreibung von Format, Quellen und Zuordnung | verbindliche Formatbeschreibung |

### Copy/Paste und Terminal

| Pfad | Inhalt | Verwendung |
| --- | --- | --- |
| `app_paste_image.go`, `frontend/src/lib/actions/imagePasteActions.js`, `frontend/src/lib/terminals/clipboardImage.js` | Bild aus der Zwischenablage auf den Host legen und Pfad einfügen | Verhalten übernehmen; schlug in der Praxis unbemerkt fehl, deshalb mit sichtbarem Status und Test |
| `frontend/src/lib/terminals/osc52Clipboard.js` | OSC 52 nur schreibend | Regel übernehmen (je Profil schaltbar, Lesen nie) |
| `frontend/src/lib/terminals/droppedPaths.js` | Pfade gezogener Dateien quoten | Quoting für POSIX-Shells übernehmen |
| `frontend/src/lib/agents/sendToAgent.js`, `app_agent_mask.go`, `dlp/` | "An Agent senden", maskierte Brücke, Erkennung von IPs und Hostnamen | portieren für Meilenstein 5 |
| `terminal/tmux_options.go` | tmux-Einstellungen für den unsichtbaren Modus, OSC-52-Override | lesen; Rückfall, falls der Steuermodus nicht trägt |
| `terminal/coalesce.go` | Zusammenfassen von PTY-Ausgabe in kurze Intervalle | Idee übernehmen |
| `docs/TERMINAL_STABILITY_NOTES.md` | Fehlerbilder der Go-Version und Regressionsliste | als Checkliste für eigene Tests |

### SSH und Secrets

| Pfad | Inhalt | Verwendung |
| --- | --- | --- |
| `ssh/profiles.go` | Profilformat (`ssh_profiles.json`) | nur für den Import |
| `ssh/known_hosts.go` | Prüfung und Bestätigung von Host-Schlüsseln | Verhalten übernehmen |
| `ssh/secrets.go` | Vault: Argon2id, Umschlagverschlüsselung, Schlüssel-Slots | Aufbau übernehmen, Dateiformat neu |
| `terminal/ssh_session.go` | SSH-Sitzung mit PTY, Wiederverbinden | lesen |
| `docs/adr/ADR-0011-fido2-hardware-key-unlock.md`, `ADR-0012-portable-vault-export-import.md` | Entscheidungen zu FIDO2 und Vault-Export | lesen vor Meilenstein 2 |
| `docs/ssh-user-guide.md` | Profilfelder, tmux-Verhalten, RC-Modi | lesen |

### KI

| Pfad | Inhalt | Verwendung |
| --- | --- | --- |
| `ai_providers.go`, `ai_endpoint.go`, `ai_test_connection.go` | Anbieter-Aufrufe, Verbindungstest | portieren (OpenAI-kompatibel und Claude-API) |
| `ai_identifier_mask.go`, `ai_term_detector.go` | Maskierung von Bezeichnern | portieren |
| `docs/SECURITY_PRINCIPLES.md`, `docs/AGENT_CONTEXT_PRINCIPLES.md` | Rangfolge: Guardrails vor Nutzerentscheidung vor Projektkontext vor KI-Interpretation | Grundsätze übernehmen |

## Was nicht übernommen wird

`template/`, `templates/`, `workflow/`, `tools/`, `aiflow/` (Tool-Flow), `history/`, `recording/`, `dotenv/`, `folder/` (neu gebaut), `app_sftp.go`, `desktop/`, alle Windows- und WSL-Zweige, das gesamte Svelte-Frontend.

## Speicherorte der Go-Version (für den Import)

| Daten | Ort |
| --- | --- |
| SSH-Profile | `~/.config/mimir/ssh_profiles.json` |
| Bekannte Hosts | `~/.config/mimir/known_hosts` |
| Zeitleiste | `~/.config/mimir/agent-timeline/<session_id>.jsonl` |
| Secrets (wird nicht importiert) | `~/.config/mimir/ssh_secrets.enc` |

Die Rust-Version nutzt ein eigenes Konfigurationsverzeichnis und fasst die Dateien der Go-Version nur lesend an.
