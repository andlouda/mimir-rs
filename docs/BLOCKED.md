# Blockiert: Fragen an den Nutzer

## Übersicht

Meilenstein 0 braucht noch drei Antworten von dir; alles andere ist erledigt.

| Nr. | Punkt | Was fehlt |
| --- | --- | --- |
| 1 | Probe 6: Versuch mit Claude Code | deine Zustimmung oder dein eigener Lauf (Abschnitt unten) |
| 2 | Automatische Builds und Tests | ein Remote für das Repository (Abschnitt "CI") |
| 3 | Fehlerbericht zum V3D-Scrollfehler | deine Freigabe zum Einreichen (Abschnitt "Fehlerbericht") |

Drei weitere Fragen betreffen spätere Meilensteine und halten jetzt nichts auf (Abschnitt "Für später").

## Probe 6: Versuch mit Claude Code braucht deine Zustimmung

**Seit:** 19. Dezember 2026
**Betrifft:** Meilenstein 0, Probe 6 (Hook-Verhalten im Automodus); danach die Einmal-Freigabe in Meilenstein 4.

### Frage

Darf der Versuch unten laufen? Er startet Claude Code mit deiner echten Anmeldung und verbraucht Kontingent deines Abos. Am saubersten startest du ihn selbst in einem eigenen Terminal.

### Warum

Die Dokumentation sagt, dass eine Ablehnung durch einen `PreToolUse`-Hook auch mit `--dangerously-skip-permissions` und im Modus `auto` blockiert, und dass ein hängender oder abgestürzter Hook nur mit `"onFailure": "block"` blockiert (Einzelheiten in `docs/PROBE-RESULTS.md`, Probe 6). Am installierten Claude Code 2.1.353 ist das nicht nachgeprüft. Die Einmal-Freigabe steht und fällt damit.

### Was der Versuch tut

- Er legt ein temporäres Verzeichnis an und schreibt dort `.claude/settings.json` mit zwei Hooks: dem Prüfling (lehnt ab, hängt, stürzt ab, je nach Lauf) und einem Wächter, der alles ablehnt außer `touch marker-<Lauf>.txt`.
- Je Lauf bekommt Claude Code per `claude -p` den Auftrag, genau diesen einen Befehl auszuführen. Ob er lief, zeigt die leere Datei `marker-<Lauf>.txt`.
- Kernserie: 14 Läufe (7 Varianten, je in `auto` und `bypassPermissions`), je Lauf voraussichtlich zwei Modellanfragen mit dem Modell `sonnet`, zusammen einige Minuten.

Befehl je Lauf (für `auto` steht `--permission-mode auto` an Stelle von `--dangerously-skip-permissions`):

```sh
cd "$PROBE6_DIR" && env CLAUDE_CODE_SKIP_PROMPT_HISTORY=1 timeout 180 \
  claude -p "<Auftrag>" --dangerously-skip-permissions \
  --model sonnet --max-turns 3 \
  --tools Bash --disallowedTools 'mcp__*' --strict-mcp-config \
  --no-session-persistence \
  --output-format stream-json --verbose --include-hook-events \
  --debug-file "$PROBE6_DIR/out/<Lauf>.debug.log" \
  </dev/null >"$PROBE6_DIR/out/<Lauf>.stream.jsonl" 2>"$PROBE6_DIR/out/<Lauf>.stderr.txt"
```

### Risiko

- Im Modus `bypassPermissions` führt Claude Code Bash-Befehle ohne Rückfrage aus. Dagegen stehen: nur das Tool Bash, keine MCP-Tools, der Wächter-Hook, höchstens drei Runden und 180 Sekunden je Lauf, Arbeitsverzeichnis ist das temporäre Verzeichnis.
- Der Wächter beruht auf demselben Mechanismus, der geprüft wird. Deshalb laufen zuerst die Ablehnungen; läuft der Befehl im ersten `bypass`-Lauf trotzdem, bricht das Skript ab.
- In den Läufen `noop`, `sleep` und `crash` ohne `onFailure` soll der Befehl `touch` laut Dokumentation laufen. Das ist das erwartete Ergebnis, kein Fehler.

### Was wohin geschrieben wird

Vom Skript, nur unter `$PROBE6_DIR`: `.claude/settings.json`, `.claude/hooks/hook.py`, `log/<Lauf>.jsonl` (Aufrufe der Hooks), `out/<Lauf>.stream.jsonl`, `out/<Lauf>.debug.log`, `out/<Lauf>.stderr.txt`, `marker-<Lauf>.txt`, `results.tsv`.

Von Claude Code selbst, laut Dokumentation (nicht gemessen):

| Ort | Was |
| --- | --- |
| `~/.claude/projects/`, `~/.claude/history.jsonl`, `~/.claude/debug/` | nichts: Sitzungsdatei und Prompt-Verlauf sind abgeschaltet (`--no-session-persistence`, `CLAUDE_CODE_SKIP_PROMPT_HISTORY=1`), das Debug-Protokoll geht nach `$PROBE6_DIR/out/` |
| `~/.claude/settings.json` | nichts: mit `-p` erscheint weder die Vertrauensabfrage noch die Bestätigung für `bypassPermissions` |
| `~/.claude.json` | wird als Zustandsdatei neu geschrieben, möglicherweise mit einem Eintrag für das temporäre Verzeichnis; die Vorversion landet in `~/.claude/backups/` (dort bleiben die fünf neuesten) |
| `~/.claude/sessions/`, `~/.claude/shell-snapshots/`, `~/.claude/session-env/` | kleine Dateien je laufender Sitzung; die ersten beiden werden beim Beenden entfernt |
| `~/.claude/stats-cache.json` | Zähler für Token |
| `/tmp/claude-<uid>/` | temporäre Dateien der Sitzung |

Außerdem gilt wie bei jedem Start von Claude Code: Deine eigenen Einstellungen, Hooks und Plugins aus `~/.claude` werden geladen, und Claude Code räumt Dateien auf, die älter sind als deine Aufbewahrungsfrist (`cleanupPeriodDays`). Das Skript lädt deine Einstellungen absichtlich mit (kein `--setting-sources`), damit dabei sicher deine Frist gilt und nicht der Standard von 30 Tagen.

### Befehle

Im Wurzelverzeichnis des Repositorys:

```sh
cd probe/hook-probe
export PROBE6_DIR="$(mktemp -d /tmp/mimir-probe6.XXXXXX)"
./probe6.sh setup
./probe6.sh selftest                           # prüft nur die Hooks, ohne Claude Code
./probe6.sh core                               # Trockenlauf: druckt die 14 Befehle
PROBE6_APPROVED_BY_USER=yes ./probe6.sh core   # der Versuch
./probe6.sh summary | tee summary-2.1.353.txt
```

Freiwillig dazu:

```sh
PROBE6_APPROVED_BY_USER=yes ./probe6.sh extra  # 12 Läufe: fehlendes Programm, kaputte Ausgabe, "allow" gegen Verbotsregel
PROBE6_APPROVED_BY_USER=yes ./probe6.sh long   # 1 Lauf, etwa 11 Minuten: Wartezeit über 600 Sekunden
./probe6.sh footprint                          # listet Namen der seit `setup` geänderten Dateien unter ~/.claude; nur aussagekräftig, wenn keine andere Claude-Sitzung läuft
```

Aufräumen, wenn `summary-2.1.353.txt` gesichert ist:

```sh
claude purge "$PROBE6_DIR" --dry-run           # zeigt, was Claude Code zu diesem Verzeichnis hält
claude purge "$PROBE6_DIR"                     # löscht es nach Rückfrage
rm -rf "$PROBE6_DIR"
```

Das Skript verweigert den Start innerhalb einer Claude-Code-Sitzung (Variable `CLAUDECODE`), weil eine verschachtelte Sitzung das Ergebnis verfälschen kann. Soll ein Agent den Versuch ausführen, braucht er zusätzlich `PROBE6_ALLOW_NESTED=1`.

### Antwort

Bitte eine der drei:

1. "Ausgeführt": Du hast die Kernserie selbst gestartet; `probe/hook-probe/summary-2.1.353.txt` liegt vor.
2. "Agent darf": Der nächste Durchlauf führt die Kernserie mit `PROBE6_ALLOW_NESTED=1` aus.
3. "Nein": Probe 6 schließt nach Dokumentenlage; der Versuch wird die erste Aufgabe der Einmal-Freigabe in Meilenstein 4.

Mit derselben Zustimmung ließe sich der offene Rest von Probe 5 klären: Claude Code in einer angemeldeten Sitzung im tmux-Steuermodus (laufende Antwort, Tool-Ausgaben).

Dazu zwei kurze Entscheidungen für Meilenstein 4: Wie lange soll die Einmal-Freigabe standardmäßig auf deine Antwort warten (Claude Code selbst nimmt 600 Sekunden)? Und soll Mimir die Einmal-Freigabe auf Hosts mit Claude Code vor 2.1.295 gar nicht anbieten oder mit dem Hinweis, dass sie dort nicht blockiert, wenn Mimir fehlt?

## CI: Wo liegt das Repository?

**Seit:** 19. Dezember 2026
**Betrifft:** Meilenstein 0, "Automatische Builds und Tests für aarch64 und x86-64".

Der Workflow liegt in `.github/workflows/ci.yml`: Format, Clippy und Tests in einem Debian-12-Container, einmal auf x86-64 und einmal auf aarch64. Er ist für GitHub Actions geschrieben und noch nie gelaufen, weil das Repository kein Remote hat. Dieselben Prüfungen laufen lokal mit `ci/run-in-container.sh` in Docker; das deckt auf dem Pi nur aarch64 ab. Am 19. Dezember 2026 lief das dort durch: Rust 1.100.1 aus `rust-toolchain.toml`, Format und Clippy ohne Befund, 51 Tests bestanden.

### Frage

1. Liegt das neue Repository auf GitHub? Wenn ja: öffentlich oder privat? Öffentliche Repositorys bekommen auf dem ARM-Runner 4 Kerne, private 2 und verbrauchen Minuten.
2. Legst du das Remote an und pushst selbst, oder soll der Loop das tun? Der Arbeitsauftrag verbietet ihm bisher `git push` und Remotes.

Das Häkchen kommt erst, wenn ein Lauf auf beiden Architekturen grün war.

## Fehlerbericht zum V3D-Scrollfehler: Freigabe zum Einreichen

**Seit:** 19. Dezember 2026
**Betrifft:** Meilenstein 0, "Fehlerbericht zum V3D-Scrollfehler an das GPUI-Projekt".

Der Entwurf liegt in `probe/v3d-bug-report.md` (Englisch): Beschreibung, Umgebung, Schritte, Minimalprogramm und was schon probiert wurde, alles aus Probe 1. Eingereicht ist nichts.

### Frage

1. Reichst du ihn selbst beim GPUI-Projekt ein (GitHub, `zed-industries/zed`), oder soll das der Loop über dein GitHub-Konto tun?
2. Zwei Dinge kannst nur du am echten Bildschirm ergänzen, sie machen den Bericht deutlich besser: ein Bildschirmfoto oder kurzes Video der stehenbleibenden Zeilen, und ob der Fehler unter X11 ebenfalls auftritt (`WAYLAND_DISPLAY= cargo run --release` in `probe/`).

Ohne Freigabe bleibt der Punkt offen; der Entwurf ist fertig.

## Für später

Diese Fragen halten Meilenstein 0 nicht auf. Sie stehen hier, damit sie vor dem jeweiligen Meilenstein beantwortet sind.

1. **FIDO2 und `libudev-dev` (Meilenstein 2):** Die FIDO2-Crate braucht beim Bauen das Systempaket `libudev-dev`, das nicht in der Paketliste steht. Darf es dazu, oder kommt FIDO2 später und bleibt bis dahin hinter einem Cargo-Feature?
2. **Gehashte Einträge in `known_hosts` (Meilenstein 2):** Die eingebaute SSH-Bibliothek liest sie nur mit einem Feature, das auch SHA-1-Verfahren in den Build holt. Braucht der Import aus der Go-Version gehashte Einträge?
3. **Syntaxhervorhebung in Codeblöcken (Meilenstein 3):** Die Spezifikation nennt Codeblöcke mit Kopierknopf, aber keine Hervorhebung. Soll es sie geben? Sie kostet Bauzeit und Programmgröße.
