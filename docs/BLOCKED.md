# Blockiert: Fragen an den Nutzer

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
