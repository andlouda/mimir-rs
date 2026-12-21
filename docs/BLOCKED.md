# Offene Fragen und Entscheidungen

Seit dem 19. Dezember 2026 gilt: Die Arbeit bleibt nicht an Fragen stehen. Offene Fragen werden nach der Leitlinie "Sicherheit und Stabilität zuerst" entschieden und hier festgehalten; du kannst jede Entscheidung ändern. Nur was Push, Veröffentlichung, deine echten Zugänge oder `sudo` braucht, wartet auf dein ausdrückliches Ja.

## Wartet auf dein Ja

Diese Punkte halten die Arbeit nicht auf, bleiben aber ohne Häkchen.

| Nr. | Punkt | Was fehlt |
| --- | --- | --- |
| 1 | Versuch zu Probe 6 mit deiner Claude-Anmeldung (jetzt erste Aufgabe von Meilenstein 4) | "Agent darf" oder dein eigener Lauf (Abschnitt unten) |
| 2 | Automatische Builds und Tests (Meilenstein 0) | ein Remote für das Repository (Abschnitt "CI") |
| 3 | Fehlerbericht zum V3D-Scrollfehler (Meilenstein 0) | deine Freigabe zum Einreichen (Abschnitt "Fehlerbericht") |
| 4 | FIDO2 und Passkeys im Secrets-Vault (Meilenstein 2) | erledigt, was fehlte: `libudev-dev` ist seit dem 20. Dezember 2026 installiert (Freigabe des Nutzers), ein YubiKey (Firmware 5.5.6, `hmac-secret`, PIN gesetzt) hängt am Pi. Gebaut wird jetzt. |

## Entschieden am 19. Dezember 2026

| Frage | Entscheidung | Grund |
| --- | --- | --- |
| Probe 6 ohne Versuch abschließen? | Ja, nach Dokumentenlage. Der Versuch bleibt Pflicht, bevor die Einmal-Freigabe als wirksam gilt. | Der Bau sperrt im Fehlerfall ohnehin; der Versuch braucht deine Anmeldung. |
| Einmal-Freigabe auf Hosts mit Claude Code vor 2.1.295? | Wird dort nicht angeboten. | Sie könnte dort nicht sperren, wenn Mimir fehlt. |
| Wie grob darf "immer erlauben" sein? | Genauer Befehl. Gröbere Muster nur, wenn du sie selbst in die Regeldatei schreibst. | Kleinste Freigabe als Standard. |
| Shell-Einstellungen für zsh? | Nur bash. | Für zsh bräuchte es Dateien auf dem Host. |
| Anmeldung am späteren Sync-Server? | Passkey oder Hardware-Schlüssel; Passwort allein reicht nicht. Der Server sieht nur verschlüsselte Daten. | Zero Knowledge, Passkeys. |
| FIDO2 jetzt oder später? | Gehört zum ersten Umfang (Meilenstein 2). | Passkeys sind Vorgabe. |
| Gehashte Einträge in `known_hosts` importieren? | Ja, mit eigenem Namensvergleich. Die SHA-1-Verfahren der SSH-Bibliothek bleiben abgeschaltet. | Keine Altverfahren im Build. |
| Syntaxhervorhebung in Codeblöcken? | Nein. | Steht nicht in der Spezifikation. |
| Einfügen, wenn das Programm kein geklammertes Einfügen kann? | Einzeiliger Text direkt; mehrzeiliger Text erst nach Rückfrage im Pane. Escape und Strg+C werden aus eingefügtem Text entfernt. | Nichts wird abgeschickt, bevor du Enter drückst. |
| Weiter mit Meilenstein 1, obwohl in Meilenstein 0 zwei Häkchen fehlen? | Ja. | Deine Vorgabe: nicht anhalten. |
| Laufen lokale Panes in tmux? | Ja, als Standard (`"persistence": "tmux"` in `settings.json`, abschaltbar mit `"none"`), auf einem eigenen tmux-Server von Mimir (`tmux -L mimir`, ohne deine `tmux.conf`). Fehlt tmux, öffnet Mimir einfache Panes und sagt das im Fenster. | Ein Absturz oder das Schließen von Mimir darf laufende Agenten nicht beenden. Die Spezifikation nennt das als unbestätigte Annahme. |
| Was passiert beim Schließen? | "Pane schließen" beendet Sitzung und Programm. "Mimir beenden" lässt die Sitzungen laufen; der nächste Start zeigt sie wieder (Anordnung der Panes noch nicht). | Sitzungen sollen einen Neustart überstehen. |
| Sichtbare Oberfläche schon jetzt? | Ja, auf deinen Wunsch vom 19. Dezember: gemeinsame Gestaltung in `crates/mimir-ui/src/theme.rs`; Sidebar, Inbox und Agent-Panel entstehen als Ansichten mit Beispieldaten, die Daten dazu kommen in Meilenstein 3. | Dein Wunsch; die Funktionen stehen in der Spezifikation. |

Noch nicht entschieden, weil eine Messung fehlt: der Standardwert der Wartezeit der Einmal-Freigabe (Meilenstein 4, nach dem Versuch aus Probe 6).

## Entschieden am 20. Dezember 2026

| Frage | Entscheidung | Grund |
| --- | --- | --- |
| Bekommt der Tresor Werkzeuge der Steuerschnittstelle, wie jede Funktion, die der Nutzer auslösen kann? | Nein für alles, was ein Geheimnis oder das Master-Passwort trägt (einrichten, öffnen, ein Geheimnis ablegen). Ein KI-Client kann den Tresor weder lesen noch öffnen. Offen bleibt, ob er den Zustand sehen und den Tresor sperren darf; das käme mit den Werkzeugen für SSH. | Ein Werkzeug mit Master-Passwort hieße, dass das Passwort durch einen KI-Client und dessen Anbieter läuft. Sperren ist die sichere Richtung. Ein Test hält fest, dass kein Werkzeug den Tresor berührt (`crates/mimir-proto/tests/wire_format.rs`). |
| Welche SSH-Funktionen bekommen ein Werkzeug der Steuerschnittstelle? | Profile auflisten (Stufe 1) und zu einem Profil verbinden (Stufe 4, mit Rückfrage jedes Mal). Nicht: Profile anlegen, ändern, löschen, übernehmen. Sitzungen ohne Pane: auflisten (Stufe 1), öffnen und beenden (Stufe 4, mit Rückfrage jedes Mal), nie die Sitzung eines Panes. | Verbinden greift auf einen anderen Rechner hinaus und gehört deshalb auf die höchste Stufe. Ein Client, der Profile anlegen dürfte, könnte ein Ziel seiner Wahl festlegen und sich dann dorthin verbinden lassen; das bleibt bei dir. |
| Öffnet eine bloße Zugangsprüfung (Browser ohne PRF, OIDC-Anmeldung) den Tresor? | Nein. Jeder Zugang muss Schlüsselmaterial liefern. OIDC bleibt für die Anmeldung an späteren Diensten. | Zero Knowledge: Wer die Dateien hat, darf eine Prüfung nicht umgehen können, und kein Server soll den Tresor öffnen können. Vorgabe des Nutzers war nur, dass nichts davon Pflicht ist. |
| Darf ein Tresor an einem einzigen Hardware-Schlüssel hängen? | Nein: ein Master-Passwort oder mindestens zwei andere Zugänge. | Ein verlorener oder gesperrter Schlüssel darf nicht alle Geheimnisse kosten. |
| Öffnet der Hardware-Schlüssel mit Berührung allein oder mit PIN und Berührung? | Mit PIN und Berührung. | Rechner und Schlüssel liegen oft zusammen; die Berührung allein wäre nur Besitz. |
| Wo liegt der Tresor? | In einem eigenen Verzeichnis neben dem der Einträge (`mimir-rs-vault` neben `mimir-rs`), nie darin. | Geheimnisse sind keine Einträge; was später die Einträge abgleicht, soll den Tresor nicht versehentlich mitnehmen. |
| Was geschieht mit einem getippten Passwort, wenn der Tresor zu ist? | Das Profil wird gespeichert, das Getippte verworfen, und das Fenster sagt beides. Es wird nichts zwischengelagert. | Ein Geheimnis, das unversiegelt irgendwo wartet, ist schlechter als eines, das noch einmal getippt werden muss. |
| Wann zählt eine Ablehnung des Hardware-Schlüssels als falsche PIN? | Wenn der Schlüssel es sagt, wenn danach ein Versuch fehlt, und wenn sich der Zähler danach nicht lesen lässt. Zwei davon in einem Lauf, und Mimir sendet bis zum Neustart keine PIN mehr an diesen Schlüssel. | Im Zweifel gilt der Versuch als verbraucht. Der Preis: Wer den Schlüssel zweimal mitten im Vorgang abzieht, muss Mimir neu starten. |
| Was ist keine PIN und wird nie gesendet? | Leeres, weniger als vier Zeichen, mehr als 63 Bytes, Bytes ohne Text, Text mit Steuerzeichen. Einem Zähler über acht wird nicht geglaubt. | Ein verrutschtes Enter würde sicher einen Versuch kosten; acht ist die Obergrenze von FIDO2. |
| Kopiert das Agent-Panel Code Byte für Byte, auch unsichtbare Zeichen? | Nein: Steuerzeichen, Zeichen ohne Breite und Richtungszeichen werden zum Ersatzzeichen, auch im kopierten Code. Zeilenumbrüche und Tabulatoren bleiben. | Kopiert wird, was zu sehen war; ein unsichtbares Zeichen aus der Antwort eines Agenten soll nicht über die Zwischenablage in eine Shell gelangen. |
| Welche Adressen sind im Agent-Panel Links? | Nur `http://` und `https://` in schlichtester Form (kleingeschrieben, Host in ASCII, kein Nutzername, keine unsichtbaren Zeichen, höchstens 2048 Bytes). Das Ziel steht vor dem Öffnen in einer festen Zeile. | Der Text stammt von einem Agenten und ist Daten. |
| Was gilt beim Lesen der Sitzungsdateien anders als in der Go-Version? | Ein Shell-Befehl heißt nach dem Befehl, nicht nach der Beschreibung des Agenten; Dateien mit ganzem Pfad; ein abgebrochener Zug gilt als fertig; ein offener Aufruf von `AskUserQuestion` oder `ExitPlanMode` gilt als "wartet"; Einträge von Unteragenten sind keine Wortmeldungen; Sitzungsnamen nur aus schlichten Zeichen. | Die Beschreibung ist, was der Agent behauptet, der Befehl, was läuft. Der Name wird Teil eines Pfads und über SSH eines Befehls. |
| Was darf über die Testschnittstelle (`--test-socket`) an den Kern? | Weiter jede Anfrage, auch die neuen des Tresors. Sie ist kein Zugang für KI-Clients, nur offen, wenn Mimir mit diesem Schalter gestartet wurde, nur für Programme desselben Nutzers erreichbar, und das Programm sagt auf der KI-Seite, dass sie offen ist. | Die Tests der ganzen App brauchen sie; der Schalter ist die Erlaubnis. |
| Womit beweist man sich, wenn man einem Tresor mit Master-Passwort einen Schlüssel hinzufügt? | Mit dem Master-Passwort. Ein Schlüssel als Beweis gilt nur für Tresore ohne Master-Passwort. | Eine Anfrage hat keinen Moment, in dem man zwischen Beweis und neuem Schlüssel umstecken könnte. |
| Darf ein KI-Client lesen, was der Agent in einem Pane gesagt hat (Werkzeug `read_agent`)? | Vorerst nein. Das Werkzeug sagt nur, ob in einem Pane ein Agent läuft, welcher und in welchem Verzeichnis; das stammt aus den Prozessen des Panes selbst. Zustand und Texte bleiben im Agent-Panel, also vor den Augen des Nutzers. | Die Sitzung eines Panes ist "die zuletzt geänderte Sitzungsdatei im Verzeichnis des Agenten". Lief im selben Verzeichnis ein Agent in einem isolierten Pane, kann seine Datei die neueste sein, auch nachdem er beendet oder das Pane geschlossen ist, und auch über einen Neustart hinweg. Auf der Platte steht nicht, welcher Prozess welche Datei schrieb; keine Prüfung am Tor oder im Fenster schließt das sicher. Erst wenn Mimir eine Sitzung einem Pane genau zuordnen kann (die Hooks des Agenten nennen Sitzung und Datei, Meilenstein 4), darf Inhalt an einen Client. Gefunden vom Agenten, der das Werkzeug schrieb, bevor es eingebaut war. |
| Kommt die Position des Fensters überall zurück? | Nur unter X11. Unter Wayland kommen Größe und Zustand (maximiert, Vollbild) zurück. | Unter Wayland erfährt ein Programm nicht, wo sein Fenster steht, und kann es nicht bestimmen. |

## Probe 6: Versuch mit Claude Code braucht deine Zustimmung

**Seit:** 19. Dezember 2026
**Betrifft:** die Einmal-Freigabe in Meilenstein 4 (erste Aufgabe dort). Probe 6 selbst ist nach Dokumentenlage abgeschlossen.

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

Bitte eine der zwei:

1. "Ausgeführt": Du hast die Kernserie selbst gestartet; `probe/hook-probe/summary-2.1.353.txt` liegt vor.
2. "Agent darf": Der nächste Durchlauf führt die Kernserie mit `PROBE6_ALLOW_NESTED=1` aus.

Mit derselben Zustimmung ließe sich der offene Rest von Probe 5 klären: Claude Code in einer angemeldeten Sitzung im tmux-Steuermodus (laufende Antwort, Tool-Ausgaben).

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

## Fehlerbericht zum Absturz von tmux: Freigabe zum Einreichen

**Seit:** 20. Dezember 2026
**Betrifft:** Probe 10 (`docs/PROBE-RESULTS.md`); kein Meilenstein hängt daran.

tmux 3.3a (Debian 12, Paket `3.3a-3`) und nach dem Quelltext auch 3.4 bis 3.6 stürzen ab, wenn einem Steuermodus-Client, der sich gerade anmeldet, eine Mitteilung geschickt wird (`control_write` greift auf `c->control_state` zu, das noch nicht angelegt ist). Alle Sitzungen des Servers enden damit. Im Entwicklungsstand von tmux ist die Prüfung vorhanden; in welcher Version zuerst, ist nicht bestimmt. Mimir geht dem aus dem Weg, so weit es an ihm liegt; die Befehle zum Nachstellen stehen in Probe 10.

### Frage

1. Soll der Fehler gemeldet werden, und wo: bei Debian (damit das Paket in Debian 12 und 13 die Korrektur bekommt) oder nur als Hinweis bei tmux?
2. Reichst du den Bericht selbst ein, oder soll der Loop einen Entwurf schreiben, den du abschickst?

Eingereicht ist nichts. Ohne Antwort bleibt es bei der Abhilfe in Mimir.

## Anmeldung mit gespeichertem Passwort: eingebaute Bibliothek oder OpenSSH mit Passwort-Helfer

**Seit:** 20. Dezember 2026
**Betrifft:** Meilenstein 2, "Weg 2: eingebaute Bibliothek für Profile mit gespeichertem Passwort" und "Secrets".

`CLAUDE.md` und `docs/SPEC.md` legen für Profile mit gespeichertem Passwort die eingebaute Bibliothek `russh` fest (Weg 2). Beim Bau von Weg 1 hat sich gezeigt, dass es einen zweiten Weg gibt, der ohne zweite SSH-Implementierung auskommt:

- **OpenSSH mit Passwort-Helfer.** `ssh` fragt ein Passwort nicht im Pane ab, sondern ruft ein Hilfsprogramm auf (`SSH_ASKPASS`, mit `SSH_ASKPASS_REQUIRE=force`). Das Hilfsprogramm wäre Mimir selbst (`mimir askpass`): Es holt das Geheimnis über einen privaten Socket beim Kern und gibt es an `ssh` weiter. Das Passwort steht nie in einer Befehlszeile und nie in der Umgebung.
- **Dafür spricht:** eine SSH-Implementierung statt zwei; Host-Schlüssel, `~/.ssh/config`, Jump Hosts, Hardware-Schlüssel und die geteilte Verbindung verhalten sich für alle Profile gleich; weniger eigener Sicherheitscode (die Host-Schlüssel-Prüfung von Weg 2 entfiele ganz).
- **Dagegen spricht:** Es weicht von der festgelegten Technik ab; Mimir wird für `ssh` als Hilfsprogramm aufgerufen (ein weiterer Unterbefehl); ob `ssh` auf allen Pflichtplattformen `SSH_ASKPASS_REQUIRE` kennt (ab OpenSSH 8.4), ist für alte Hosts egal, weil nur das lokale `ssh` zählt, muss aber auf x86-64 geprüft werden.

### Frage

Soll Weg 2 bei `russh` bleiben, oder darf die Anmeldung mit gespeichertem Passwort über OpenSSH mit dem Passwort-Helfer gebaut werden?

### Bis zur Antwort

Gebaut wird, was beide Wege brauchen: die Schnittstelle für Geheimnisse mit ihren Quellen und das Speichern und Löschen eines Geheimnisses am Profil. Der Anmeldeweg selbst wartet. Meine Empfehlung nach "Sicherheit und Stabilität zuerst": der Passwort-Helfer.


## Hardware-Schlüssel: Öffnen mit PIN und Berührung, oder nur mit Berührung

**Datum:** 20. Dezember 2026
**Betrifft:** Tresor, Zugang "Hardware-Schlüssel".

Der Nutzer nach dem ersten Eintragen seines YubiKey: "ich moechte in Mimir eig nicht den PIN of the new key hardware key eingeben oder ist das nur einmalig zum anmelden? ich haette da gerne was interaktives wo sagt es wirdn icht gespeichert".

Stand: Mimir verlangt die PIN beim Hinzufügen und bei jedem Öffnen mit dem Schlüssel, und bewahrt sie nie auf. Ein USB-Schlüssel hat keine Tasten: Irgendein Programm auf dem Rechner muss die PIN an ihn weiterreichen (ein Browser tut dasselbe); Linux hat dafür keinen Dialog des Systems.

Drei Wege:
1. Wie gebaut: PIN und Berührung bei jedem Öffnen. Zwei Faktoren (haben und wissen); ein gestohlener Schlüssel samt Tresordateien öffnet nichts.
2. PIN nur beim Hinzufügen, zum Öffnen genügt die Berührung. Bequemer; wer Schlüssel und Tresordateien hat, öffnet den Tresor.
3. Der Browser fragt die PIN (WebAuthn mit PRF), Mimir sieht sie nie. Hängt an der Probe für Browser und Handy, die ohnehin geplant ist.

**Entscheidung bis zur Antwort:** Weg 1 bleibt ("Sicherheit und Stabilität zuerst"). Gebaut wurde, was der Nutzer ausdrücklich wollte: Unter dem Feld steht, dass die PIN nicht gespeichert wird.

**Frage an den Nutzer:** Weg 1 behalten, Weg 2 je Schlüssel wählbar machen, oder auf Weg 3 warten?

## Schriftgröße als Einstellung

**Datum:** 20. Dezember 2026
**Betrifft:** Einstellungen, ganze Oberfläche.

Der Nutzer: "Zudem haette ich gerne, dass man die groesse in den settings einstellen kann. Halt, dass die schrift etwas groesser ist". Ob er nur die Sidebar meint oder die ganze Oberfläche, ist offen.

**Entscheidung:** eine Einstellung für die Schriftgröße der ganzen Oberfläche samt Terminal (die Spezifikation legt fest, dass Terminal und Rahmen eine Größe teilen), aus der Zeilenhöhen und Abstände folgen. Heute sind alle Maße feste Pixel (527 Stellen); der Umbau ist ein eigener Schritt, nachdem die beiden laufenden Agenten übernommen sind, damit sich die Änderungen nicht überkreuzen.

## Kein Werkzeug der Steuerschnittstelle, das Adressen öffnet

**Datum:** 20. Dezember 2026
**Betrifft:** Regel "jede Funktion, die der Nutzer auslösen kann, bekommt ein Werkzeug"; Strg+Klick auf eine Adresse im Pane, Link im Agent-Panel.

Eine KI, die im Browser des Nutzers beliebige Adressen öffnen kann, kann darüber Daten nach außen tragen (in der Adresse selbst) und Seiten in seiner angemeldeten Sitzung aufrufen. Lesen kann sie die Adressen ohnehin (`read_pane`).

**Entscheidung** ("Sicherheit und Stabilität zuerst"): Das Öffnen einer Adresse bleibt dem Nutzer vorbehalten und bekommt kein Werkzeug. Das Ein- und Ausblenden des Agent-Panels bekommt eines (Stufe "navigieren"); es ist noch nicht gebaut.

**Frage an den Nutzer:** einverstanden, oder soll es ein solches Werkzeug auf der höchsten Stufe mit Rückfrage je Adresse geben?

**Antwort des Nutzers (20. Dezember 2026, abends):** "ALso ich glaube wenn ich mit der AI / Mimir kommuniziere, soll der auch dann zb mit 'zeige mir MR482 in gitlab an' schon die URL oeffnen". Die Entscheidung oben ist damit aufgehoben. Gebaut wird, was `docs/SPEC.md` unter "Werkzeuge, die Adressen öffnen" sagt: `open_reference` ohne Rückfrage (Mimir bildet die Adresse selbst), `open_link` ohne Rückfrage nur für bekannte Hosts, sonst mit Rückfrage. Die Schutzregeln sind meine Auslegung von "Sicherheit und Stabilität zuerst", nicht seine Worte.

## Befehle prüfen: Entscheidungen beim Bau

**Datum:** 20. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Befehle prüfen statt Enter erlauben", "Kein Zugriff auf SSH-Dateien", "Entwicklermodus"; `run_command`, `send_enter`, `write_text`, `read_pane`.

Die Spezifikation lässt Einzelheiten offen. Entschieden nach "Sicherheit und Stabilität zuerst", jeweils die strengere Lesart:

1. **"Shell wartet am Prompt"** heißt: Der erste Prozess des Panes ist eine Shell (`bash`, `zsh`, `sh`, `dash`, `fish`, `ksh`, `mksh`, `ash`, `tcsh`), sein Terminal hat seine Prozessgruppe im Vordergrund, und kein Kind von ihm steht in dieser Gruppe. Gelesen aus `/proc` des Hosts (lokal direkt, über SSH mit einem festen Skript). Kann der Host das nicht sagen (keine Liste der Kinder, ein Pane mit nacktem `ssh`, bei dem der erste Prozess `ssh` ist, ein Host, der nicht antwortet), wird `run_command` abgelehnt und auf `write_text` und `send_enter` verwiesen. Eine Shell, die in einer Shell läuft, gilt als "nicht am Prompt".
2. **Vor dem Befehl wird die Eingabezeile geleert** (Strg+E, Strg+U), damit genau das ausgeführt wird, was geprüft wurde, und nicht ein Rest davor. Was der Nutzer dort halb getippt hatte, ist dann weg.
3. **Der Text eines Befehls steht nicht im Audit-Log**, wie bisher kein Text eines Aufrufs außer Adressen: Ein Befehl kann ein Geheimnis enthalten (`export TOKEN=…`). Im Log stehen Werkzeug, Pane, Ergebnis, bei einer Ablehnung wegen SSH-Dateien der Code `barred`, und wodurch ein Aufruf erlaubt war (`pane`, die ID einer Regel oder `developer_ssh`).
4. **Neuer Ablehnungscode `barred`** für "abgelehnt, ohne Rückfrage, durch nichts zu erlauben", damit ein Client ihn von "Nutzer hat abgelehnt" und "falsch geschrieben" unterscheiden kann.
5. **"So anfangen"**: Die Frage schlägt das Programm vor, dazu das nächste Wort, wenn es ein schlichtes Unterkommando ist (`git status`, `cargo test`); kürzen geht bis auf ein Wort, verlängern nicht. Eine Regel hat höchstens vier Wörter aus Zeichen ohne Bedeutung für die Shell. Eine Regel wird beim Lesen erneut geprüft: Wörter, die jetzt gefährlich, verkettet oder abgelehnt wären, erlauben nichts.
6. **Zusätzliche Programme, die einen anderen Rechner erreichen:** außer `ssh`, `scp`, `sftp`, `rsync` mit Host und `mosh` auch `slogin`, `autossh` und `sshfs`. `git push`, `curl` und Ähnliche erreichen zwar ebenfalls andere Rechner, fallen aber nicht darunter (die Spezifikation nennt die SSH-Familie); für sie gelten die Muster (`git push --force`, `curl … | sh`).
7. **Abgelehnt wird mehr als nötig, nie weniger:** jedes Wort, das `.ssh`, `/etc/ssh`, einen Schlüsselnamen oder ein Schlüsselprogramm nennt, auch in Anführungszeichen, in einer Commit-Nachricht oder in Text an einen Agenten. `*.pem` trifft auch öffentliche Zertifikate, `id_rsa.pub` auch den öffentlichen Schlüssel. `ssh-copy-id` zählt zu den Schlüsselprogrammen. `-o IdentityFile=` und `-o CertificateFile=` zählen wie `-i`.
8. **`send_enter` auf eine Zeile, die SSH-Dateien nennt, wird ebenfalls abgelehnt** (die Spezifikation nennt dafür nur `run_command` und `write_text`). Weil der Prompt vor dem Befehl steht und sich nicht abgrenzen lässt, wird jedes Wort der Zeile als möglicher Anfang eines Befehls geprüft; das macht die Warnung strenger, nie milder. Steht der Pfad im Prompt selbst (Arbeitsverzeichnis in `~/.ssh`), wird Enter dort abgelehnt.
9. **Entwicklermodus, Schalter SSH**, lässt nur einen einfachen Befehl durch, dessen einzige Gefahr ist, einen anderen Rechner zu erreichen: `ssh host uptime` ja, `ssh host rm x`, `ssh host; ls` und `sudo ssh host` nein (fragen weiter). `send_enter` bleibt immer bei "einmal". Der Modus liegt als Eintrag im selben Speicher wie die Regeln; dazu der Schalter "beim Start aus".
10. **An- und Ausschalten im Audit-Log** mit der Rolle `user` und dem Client `window`; diese Einträge sind die einzigen ohne Client.
11. **Eigene gefährliche Muster** liegen als Einträge (`danger_pattern`, Wörter wie bei einer Regel) im Datenverzeichnis; die Seite "KI" zeigt die festen und die eigenen und nennt den Ort. Anlegen geht in diesem Schritt nur in der Datei, nicht im Fenster.
12. **Private Schlüssel in `read_pane`:** erkannt an der Anfangs- oder Endzeile (`-----BEGIN … PRIVATE KEY-----`, PuTTY-Schlüsseldateien). Fehlt die Endzeile, wird bis zum Ende ausgeblendet; fehlt die Anfangszeile, alles davor. Ein Stück aus der Mitte eines Schlüssels ohne eine dieser Zeilen wird nicht erkannt.

**Frage an den Nutzer:** Passt Punkt 2 (Eingabezeile leeren) und Punkt 8 (Enter auch bei SSH-Pfaden im Prompt ablehnen)? Beides ist strenger als nötig und lässt sich lockern.

## Maus beim Programm: Entscheidungen beim Bau

**Datum:** 20. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Kopieren", "Maus beim Agenten"; `crates/mimir-ui/src/terminal.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. Ist die Ansicht in den Verlauf zurückgescrollt, gehört die Maus Mimir (Markieren, Rad scrollt), bis die Ansicht wieder am Bildschirm des Programms steht: Ein Klick auf eine Zeile, die das Programm nicht zeigt, könnte sonst unbemerkt einen Menüpunkt eines Agenten wählen.
2. Solange eine Einfüge-Rückfrage offen ist, erreicht kein Mausereignis das Programm (wie bei Tasten).
3. Das Rad schickt je Ereignis höchstens eine Bildschirmhöhe an Meldungen oder Pfeiltasten, damit ein schnelles Wischen das Programm nicht überflutet.
4. Shift wird nie in einer Meldung mitgeschickt (mit Shift gehört die Maus Mimir); Strg und Alt werden mitgeschickt. Strg+Klick ohne Shift geht dort, wo das Programm die Maus hat, an das Programm, auch über einer Adresse.
5. Rad als Pfeiltasten auf dem alternativen Bildschirm gilt, solange Modus 1007 gesetzt ist; er ist ab Start gesetzt wie bei alacritty.
6. Ein Loslassen, das das Fenster nicht gesehen hat, wird mit der nächsten Mausbewegung gemeldet, damit das Programm die Taste nicht für immer gedrückt glaubt.
7. Kein Werkzeug der Steuerschnittstelle für Mausmeldungen: Das ist keine Funktion, die der Nutzer auslöst, sondern der Weg seiner Hand; Menüs erreicht eine KI mit `send_key`.

## Schriftgröße, Links mit Ziel, Pane-Namen: Entscheidungen beim Bau

**Datum:** 20. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes" (Name), "Schriftgröße", "Kopieren" (Links mit eigenem Ziel).

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` festgehalten:

1. **Schriftgröße in fünf Stufen** (12, 14, 16, 18, 20 Pixel, Vorgabe 14), keine freie Zahl: Jede Stufe ist getestet, eine freie Zahl wäre es nicht. Alle Maße folgen im Verhältnis zur Vorgabe; was ein Raster bildet, bleibt in ganzen Pixeln. Ein Wert in der Datei, der keine Stufe ist, macht sie ungültig wie jeder andere falsche Wert.
2. **Die Seite Einstellungen schreibt die Einstellungsdatei** jetzt zum ersten Mal, nur für die Schriftgröße, atomar und nur für den Nutzer lesbar; die übrigen Werte bleiben, wie sie in der Datei standen. Eine beim Start ungültige Datei wird nicht überschrieben (sonst ginge verloren, was der Nutzer darin hatte); die Wahl gilt dann nur bis zum Ende des Laufs, und die Seite sagt es.
3. **Ein Link mit eigenem Ziel (OSC 8)** zeigt sein Ziel in einer festen Zeile am unteren Rand des Panes, solange Strg gehalten wird und der Zeiger darauf steht, wie das Agent-Panel; ein Klick öffnet ohne weitere Rückfrage. Eine Rückfrage vor jedem Öffnen wäre sicherer, machte aber das Öffnen der Merge Requests, um das es dem Nutzer ging, umständlicher als im Agent-Panel; die Regel, was eine Adresse ist, gilt unverändert. Das Ziel geht den Worten vor; nennen die Worte eine andere Adresse, sagt die Zeile das.
4. **Pane-Namen schreibt das Fenster selbst** als Einträge (Art `pane_name`) in denselben Speicher wie Profile und Regeln, wie es das Fenster schon für die Regeln der KI tut; der Kern bekommt dafür keine neue Nachricht. Schlüssel ist die Sitzung. Beim Start werden Einträge gelöscht (mit Löschvermerk), deren Sitzung es nicht mehr gibt.
5. **Noch kein Werkzeug der Steuerschnittstelle** für Schriftgröße und Pane-Namen, und `list_panes` nennt den Namen noch nicht: Die Werkzeuge baut gerade ein anderer Agent um. Nachzuholen: `list_panes` gibt den Namen mit (als Text des Nutzers, nicht als Anweisung; für isolierte Panes nicht), dazu ein Werkzeug zum Benennen (Stufe "navigieren") und eines für die Schriftgröße.
6. **Bau der Schriftgröße, erster Teil** (Rahmen, Panes, Sidebar, Seite Einstellungen; die übrigen Seiten folgen): Der Maßstab ist die Rem-Größe des Fensters (16 Pixel mal Stufe durch 14), die GPUI beim Layout auflöst; in der Vorgabe ist das genau GPUIs eigene Größe. Haarlinien bleiben bei jeder Stufe ein Pixel. Breiten, die der Nutzer gezogen hat (Sidebar, Agent-Panel), bleiben, wie er sie gezogen hat; was darin nicht mehr passt, kürzt sich. Die fünf Knöpfe stehen im Band der Seite Einstellungen, wo eine Seite hat, was sich mit ihr tun lässt; die gewählte Stufe ist gefüllt und trägt einen Balken unter ihrer Zahl. Tab bringt die Tastatur zu den Knöpfen, die Pfeile wählen. Eine Datei, die beim Speichern nicht (mehr) gültig ist, wird ebenso wenig überschrieben wie eine, die es beim Start nicht war; die Seite sagt, warum die Wahl nur für diesen Lauf gilt. Im zweiten Teil folgen die Seiten SSH, Tresor, KI und Protokoll, das Agent-Panel mit der Ansicht der Antworten, der Eingang und das Textfeld: Ihre Maße wachsen mit, das Textfeld und die Antwortansicht setzen Schrift und Zeile in der gewählten Größe und finden unter dem Zeiger, was sie dort gemalt haben, und was die Pfeil- und Bildtasten scrollen, wächst im selben Verhältnis. Das Agent-Panel misst seine Einträge neu, wenn sich die Größe ändert.

**Frage an den Nutzer:** Soll eine KI die Namen der Panes lesen (als Daten gekennzeichnet) und auf der Stufe "navigieren" setzen dürfen? Ein Name kann wie eine Anweisung gelesen werden, und eine KI könnte ein Pane so benennen, dass der Nutzer es für ein anderes hält; bis zur Antwort tut sie keines von beiden.

## tmux fehlt: Entscheidungen beim Bau

**Datum:** 20. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "SSH und Persistenz", "tmux fehlt"; `crates/mimir-core/src/tmux_offer.rs`, `crates/mimir-ui/src/workspace/tmux_offer.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Kein Werkzeug der Steuerschnittstelle** installiert tmux: Eine KI darf auf einem Host keinen Befehl als root auslösen. Ein Werkzeug, das das Angebot nur liest, wird jetzt nicht gebaut.
2. **Der angezeigte Befehl und der Knopf "Installieren" sind die Bestätigung**; keine zweite Rückfrage. Das Ja gilt einmal für dieses Pane, nichts wird gemerkt.
3. **Zu altes tmux** (unter 3.2 oder ohne lesbare Version): kein Befehl, nur "tmux ab 3.2 als root installieren", weil die Paketquelle meist wieder das alte liefert und `dnf install`/`apk add` nicht aktualisieren.
4. **root** ist der Nutzer nur, wenn der Host genau `0` meldet; `sudo ` nur, wenn es `sudo` gibt. Sonst kein Befehl. Eine unlesbare Antwort (Name doppelt, fehlend, unbekannt, über 512 Bytes, kein UTF-8) ergibt kein Angebot.
5. **Getippt wird nur, wenn der Host sagt, dass die Shell am Prompt wartet** (`ShellWaits`). Kann er es nicht sagen, lehnt der Kern ab, im Fehlerfall sperren. **Offen:** Für ein SSH-Pane ohne Sitzung kann es der Host heute nie sagen: Der erste Prozess eines solchen Panes ist das lokale `ssh`, und die Shell auf dem Host ist über die geteilte Verbindung nicht eindeutig zu finden. Damit tippt "Installieren" auf einem echten Host ohne tmux heute nie. Als Ersatz gibt es "Befehl kopieren". Vorschlag für später: Die Shell eines Panes ohne Sitzung bekommt eine zufällige Kennung in ihre Umgebung, und der Host sucht sie unter `/proc/*/environ` der eigenen Prozesse (berührt `open_at` in `ssh.rs` und den Weg von `run_command` des anderen Leads; deshalb nicht in diesem Schritt).
6. **Der Kern fragt den Host vor dem Tippen erneut** und prüft den Befehl noch einmal gegen die Tabelle; dem Fenster wird kein Befehl geglaubt.

**Nachtrag vom 21. Dezember 2026: Punkt 5 ist gebaut.** Die Shell eines SSH-Panes ohne Sitzung bekommt `MIMIR_PANE_MARK=<32 Hexziffern>` in ihre Umgebung (aus `/dev/urandom`, auf dem Weg, den der Speicher für seine IDs nimmt; neu für jedes Pane, und eine neue Verbindung ist ein neues Pane). Der Host sucht sie mit einem festen Skript über den Seitenkanal unter `/proc/*/environ` und nimmt den einen Prozess mit der Kennung, dessen Elternprozess sie nicht trägt (`crates/mimir-core/src/pane_mark.rs`, `Host::marked_shell`). Damit gehen `ShellWaits`, "Installieren" und "Befehl ausführen" der KI auch für solche Panes. Entschieden nach "Sicherheit und Stabilität zuerst":

1. **Kein oder mehr als ein solcher Prozess heißt "kann es nicht sagen"**, nie "wartet". Auch eine unlesbare Antwort des Hosts, eine Zeile, die nicht in die Form passt, eine doppelte Prozessnummer oder eine Antwort über 64 KiB. Ein Prozess mit der Kennung, der nicht (mit wirklicher und wirksamer Nutzer-ID) dem angemeldeten Nutzer gehört, zählt nicht zu den Prozessen des Panes; seine Kinder mit der Kennung werden dadurch selbst zu Wurzeln, und es wird nichts getippt.
2. **Die Kennung wird vor jeder Verwendung geprüft** (genau 32 Zeichen `0-9a-f`), als Typ (`PaneMark`), der sich in `Debug` nicht zeigt. Sie geht nur als eigenes Wort an das Skript, nie in dessen Text, und in kein Log, keine Meldung, keinen Titel.
3. **Die Shell startet jetzt in jeder Startart über einen Befehl.** Bei "Vorgabe des Hosts" ohne Verzeichnis startete `sshd` bisher die Login-Shell selbst; jetzt startet Mimir `$SHELL -l`, damit die Kennung in ihre Umgebung kommt. Die Shell liest dieselben Dateien wie vorher, aber `sshd` zeigt keine Begrüßung (MOTD) mehr. Die saubere Shell und die eigenen Einstellungen behalten die Kennung beim Neuanlegen der Umgebung (`FRESH_ENVIRONMENT`).
4. **Die Erkennung der Agenten und die Git-Adresse nutzen die Kennung noch nicht:** Sie fragen weiter nur Panes mit Sitzung. Das hielte jede Runde um ein Skript je Pane ohne Sitzung länger; das ist ein eigener Schritt.
5. **Ein eigener tmux-Server oder ein Hintergrundprogramm, das der Nutzer im Pane startet und das sich vom Pane löst**, trägt die Kennung weiter und ist eine zweite Wurzel: Dann kann der Host es nicht sagen, und "Befehl kopieren" bleibt der Weg. Das ist gewollt (im Fehlerfall sperren).
6. **Der Host braucht `grep` mit `-z` (GNU oder BusyBox) und `cat`.** Fehlt eines, kann er es nicht sagen.
7. **Sicherheit der Tests:** Der Test-"Host" mit den Stellvertretern für `sudo` und `apt-get` (`PackageHost` in `crates/mimir-core/tests/ssh.rs`) hatte nur deren Verzeichnis als `PATH`; eine Login-Shell liest aber `/etc/profile`, das auf Debian den `PATH` des Systems setzt, und hätte das echte `sudo` gefunden. Seine Login-Dateien setzen den `PATH` jetzt wieder auf die Stellvertreter, und der Test, der wirklich tippt, prüft vor dem Ja, dass `command -v sudo` im Pane der Stellvertreter ist. Der Lead hat ihn am 21. Dezember 2026 dreimal hintereinander bestehen sehen; `#[ignore]` ist entfernt.
8. **Ein beendetes, noch nicht abgeholtes Kind der Shell (Zombie) hält das Terminal nicht** (vom Lead beim Prüfen gefunden): bash lässt den Prozess, der ihr die eigenen Einstellungen zugeführt hat (`--rcfile <(...)`), als Zombie in der Vordergrundgruppe stehen, solange sie läuft. Bisher galt eine Shell mit eigenen Einstellungen damit nie als "wartet", auch in einer tmux-Sitzung. Ein Kind im Zustand `Z` oder `X` liest nichts und zählt jetzt nicht mehr; jedes andere Kind in der Vordergrundgruppe hält sie weiter.

## Inbox und Desktop-Meldung: Entscheidungen beim Bau

**Datum:** 20. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Übersicht" (Inbox, Desktop-Meldung), "Sidebar" (Lampe); `crates/mimir-ui/src/inbox.rs`, `desktop_notice.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Nichts über ein isoliertes Pane in einer Meldung**, auch keine Metadaten (strenger als "kein Inhalt"); in der Inbox Agent, Host und "isoliert", aber kein Befehl.
2. **Kein Verzeichnis und kein Pane-Titel in der Meldung**: Projektnamen stünden auf dem Sperrbildschirm, den Titel setzt das Programm. Der Host-Name wird für den Dienst als Markup maskiert.
3. **Keine Meldung bei der ersten Antwort eines Laufs** und keine für einen neuen Agenten, der schon fertig ist. Eine Antwort des Kerns ohne Agentenliste (Fehler) ändert die Vergleichsbasis nicht, sonst gälte nach einem Aussetzer jeder Wartende als neu.
4. **Höchstens 16 Meldungen warten** auf einen langsamen Dienst; darüber wird verworfen. Ein Dienst, der hängt, blockiert nur seinen eigenen Faden.
5. **Kein Schalter zum Abschalten** in diesem Schritt: Der Desktop hat "Nicht stören". Die Seite "Einstellungen" legt offen, was in den Meldungen steht und wohin sie gehen.
6. **Tasten der Inbox** (Pfeile, Enter, Esc) stehen nicht in der Tastenliste der Einstellungen; die Inbox zeigt Enter und Esc in ihrem Fuß. Eine eigene Gruppe in `shortcuts.rs` hätte bestehende Listen in Tests verändert; das holt ein eigener Schritt nach.
7. **Offen, Werkzeuge der Steuerschnittstelle** (gebaut am 21. Dezember 2026 als `read_inbox` und `show_inbox`, siehe "Werkzeuge für Inbox, Agent-Panel, Schriftgröße und Pane-Namen"): "Inbox lesen" (Stufe 1, `docs/SPEC.md` nennt es) und "Inbox zeigen" fehlen noch. Werkzeuge entstehen in `crates/mimir-core/src/access.rs` und `mcp.rs`, an denen gerade der andere Lead arbeitet; sie folgen, sobald er fertig ist. Die Desktop-Meldung selbst löst der Nutzer nicht aus und braucht keins.

## Werkzeuge für Inbox, Agent-Panel, Schriftgröße und Pane-Namen: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes" (Name), "Schriftgröße", "Datenquellen", "Werkzeuge für Inbox, Agent-Panel und Schriftgröße"; `crates/mimir-proto/src/control.rs`, `crates/mimir-core/src/access.rs`, `mcp.rs`, `guide.md`, `crates/mimir-ui/src/workspace/access.rs`, `workspace/agent.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **`list_panes` nennt den Namen eines Panes** als eigenes Feld `name` neben dem Titel, nur wenn der Nutzer einen gegeben hat. Er ist Text des Nutzers: Daten, nie eine Anweisung; das sagen der Kommentar im Protokoll, die Beschreibung im MCP-Zugang und die Anleitung für Agenten. Isolierte Panes stehen weiter nicht in der Liste. Grund: Der Nutzer spricht von seinen Panes mit ihren Namen ("schau in build"), und ein Client, der die Namen nicht kennt, rät.
2. **Kein Werkzeug setzt einen Namen.** Ein Client könnte ein Pane so benennen, dass der Nutzer es für ein anderes hält, und die Frage vor einer Aktion der Stufe 4 nennt Panes nur mit ihrer Nummer.
3. **`read_inbox` (Stufe 1)** sagt nur, wer wartet: Pane, Art des Agenten, Host, in der Reihenfolge der Inbox. Kein Werkzeugname, kein Befehl, kein Verzeichnis, kein Text aus einer Sitzungsdatei. Das ist eine bewusste, enge Ausnahme von "aus einer Sitzungsdatei geht nichts an einen Client": "wartet" stammt aus der neuesten Sitzungsdatei eines Verzeichnisses und könnte zum Agenten eines isolierten Panes gehören. Deshalb fehlen in der Antwort (im Fehlerfall sperren): isolierte Panes; jedes Pane, dessen Agent im selben Verzeichnis arbeitet wie der Agent eines isolierten Panes; und, sobald es irgendwo einen Agenten in einem isolierten Pane gibt, jedes Pane, bei dem eines der beiden Verzeichnisse nicht bekannt ist. **Über den Auftrag hinaus:** verglichen wird über alle Hosts, nicht nur je Host, weil Mimir nicht sicher sagen kann, ob zwei Profile (oder ein Alias und eine Adresse) denselben Rechner erreichen. Der Kern filtert isolierte Panes nach der Antwort des Fensters noch einmal heraus, wie bei `list_panes`.
4. **`show_inbox` (Stufe 2)** bringt die Inbox an den Platz des Agent-Panels wie die Lampe, aber die Tastatur bleibt, wo sie ist: Ein Client nimmt dem Nutzer nicht die Tastatur. **Über den Auftrag hinaus:** Eine offene Seite bleibt offen (sie zu schließen gäbe die Tastatur dem Pane, und die Seite "Tresor" verwürfe, was getippt war); die Inbox erscheint, wenn der Nutzer die Seite verlässt.
5. **`show_agent_panel` (Stufe 2, mit Pane)** zeigt das Panel mit dem Agenten dieses Panes; das Pane wird das aktive wie bei `focus_pane`, ein minimiertes kommt zurück. Kein Umschalter: ein zweiter Aufruf ändert nichts. **`hide_agent_panel` (Stufe 2)** blendet die rechte Seite aus, Agent-Panel oder Inbox; hatte sie die Tastatur, geht die an das aktive Pane. Ist die Seite schon aus, ändert es nichts.
6. **`set_text_size` ist nicht gebaut.** Vorbedingung war, dass die Frageleiste (`question_bar` in `crates/mimir-ui/src/workspace/access.rs`) bei jeder Stufe die ganze Frage zeigt. Das tut sie nicht: Die Knöpfe der Antworten (`flex_none`) behalten ihre volle Breite und wachsen mit der Schrift, der Text der Frage (`flex_1`, `min_w_0`) bekommt nur den Rest der Zeile, und die Leiste (`flex_shrink_0`) hat weder Höchsthöhe noch Bildlauf; das Fenster hat keine Mindestgröße. Eine lange Frage (eine Adresse bis 2048 Bytes bei `open_link`, ein Befehl mit langen Anfangswörtern auf zwei Knöpfen) bricht in einem kleinen Fenster in so viele Zeilen um, dass die Leiste über den Fensterrand reicht und abgeschnitten wird; bei Stufe 20 ist die Zeile für den Text schmaler und jede Zeile höher. Ein Client darf nichts vergrößern können, was abschneidet, was der Nutzer vor seinem Ja sehen muss. **Vorschlag:** Die Frageleiste bricht ihre Knöpfe in eine eigene Zeile um, hält ihre Höhe auf einen Teil des Fensters und lässt die Frage blättern; ein Test unter `#[gpui::test]` prüft bei Stufe 20 in einem kleinen Fenster, dass der Text der Frage ganz in der Leiste liegt. Danach kann `set_text_size` gebaut werden.
   **Nachtrag vom 21. Dezember 2026: Die Frageleiste ist umgebaut.** Text oben, Antworten darunter in einer eigenen Zeile, die umbricht (`flex_wrap`); ein Knopf ist höchstens so breit wie die Leiste und bricht sonst seine Beschriftung um. Die Leiste ist höchstens neun Zehntel des Fensters hoch; der Text blättert darin (`overflow_y_scroll`, eine eigene ID je Frage, damit jede neue Frage oben beginnt). Die Antworten bekommen höchstens die Höhe, die zwei Zeilen Text übrig lässt, und blättern sonst selbst; das Fenster rechnet die Höhen bei jedem Zeichnen aus seiner Größe und der Schriftgröße. Entschieden nach "Sicherheit und Stabilität zuerst": (a) Die Knöpfe tragen nur feste Wörter; die Wörter des Anfangs, die bisher auf zwei Knöpfen standen (je bis 4 × 128 Bytes), stehen jetzt in einem eigenen Satz im Text der Frage, die Knöpfe heißen "Gleicher Anfang: dieses Pane" und "Gleicher Anfang: immer". Sonst hätten die Knöpfe allein höher werden können als das Fenster. (b) Keine Mindestgröße des Fensters: Fester Platz für Knöpfe und Text lässt sich bei Stufe 20 in einem sehr kleinen Fenster ohnehin nicht garantieren; stattdessen blättert, was nicht passt, und Strg+Shift+Y/N antworten immer. Ein verborgener Ja-Knopf ist sicher (er lässt sich nicht klicken); ein verborgener Teil der Frage nicht, und den gibt es nicht mehr. Tests: `crates/mimir-ui/tests/question_bar.rs` (480 × 320 Pixel, Stufe 14 und 20, Adresse von 2048 Bytes, langer Befehl mit angebotenem Anfang): jeder Knopf ganz im Fenster, Text über den Antworten ohne Überlappung, das Ende des Textes durch Blättern erreichbar und der Anfang wieder. **Offen:** Die Leiste sagt nicht eigens, dass der Text weitergeht (es gibt in GPUI keine sichtbare Bildlaufleiste); ein Vorschlag für später ist, "Einmal erlauben" erst anzunehmen, wenn das Ende des Textes einmal zu sehen war. Beim Bau in der Hauptkopie (Lead, 21. Dezember 2026): Mit drei Vierteln lag bei Stufe 20 im Fenster von 480 mal 320 Pixeln der Knopf "Einmal erlauben" zur Hälfte unter dem Fensterrand (Test `a_long_command_and_its_beginning_can_be_read_whole_and_every_answer_is_in_view`); die Leiste darf deshalb neun Zehntel hoch werden. Solange eine Frage steht, geht sie den Panes vor.
   **Nachtrag vom 21. Dezember 2026: `set_text_size` ist gebaut** (Stufe 2, `size` eine der Zahlen 12, 14, 16, 18, 20; die Liste steht als `TEXT_SIZES` im Protokoll, und ein Test hält sie gleich mit den Stufen der Oberfläche). Es tut genau, was ein Knopf der Seite Einstellungen tut (`Workspace::choose_text_size`): gilt sofort, schreibt die Einstellungsdatei, überschreibt keine beim Start ungültige. Eine andere Zahl lehnt der Kern als `invalid` ab, bevor ein Eintrag "allowed" entsteht; der Eintrag der Ablehnung nennt dann keine Größe. Das Audit-Log hat dafür das Feld `size` (nur eine der fünf Zahlen, sonst wird der Eintrag nicht geschrieben und eine solche Zeile nicht gelesen), und die Seite "Protokoll" zeigt es neben dem Werkzeug wie die Taste bei `send_key`. Keine Rückfrage: Die Schriftgröße ändert nichts an Daten, und der Nutzer stellt sie mit einem Klick zurück. **Über den Auftrag hinaus:** Die Meldungszeile des Fensters sagt, dass ein KI-Client die Größe gestellt hat (wie bei geschlossenen Panes und geöffneten Adressen), damit sich niemand wundert, warum die Schrift sprang.
7. **`guide.md`** bleibt bei höchstens 60 Zeilen; bestehende Zeilen sind dafür zusammengezogen, ohne Bedeutung zu verlieren.

**Restrisiko:** Die Sitzungsdatei des Agenten eines isolierten Panes, der inzwischen beendet ist (oder den Mimir nicht erkennt), kann noch die neueste ihres Verzeichnisses sein. `read_inbox` meldet dann vielleicht, dass ein anderer Agent im selben Verzeichnis wartet, obwohl der Zustand vom isolierten stammt. Verraten wird dabei nur "wartet", nichts von dem, was der isolierte Agent gesagt oder getan hat. Das endet erst, wenn Mimir eine Sitzung einem Pane sicher zuordnen kann (Hooks).

**Frage an den Eigentümer:** Soll ein KI-Client Panes benennen dürfen (etwa auf Stufe 2, mit einem Hinweis in der Kopfzeile, dass der Name von einer KI stammt)? Bis zur Antwort gibt es kein solches Werkzeug.

## Rückfrage beim Schließen und Pane trennen: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Keine verlorenen Sitzungen"; `crates/mimir-core/src/core.rs`, `pane.rs`, `access.rs`, `mcp.rs`, `guide.md`; `crates/mimir-proto/src/lib.rs`, `control.rs`; `crates/mimir-ui/src/terminal.rs`, `workspace.rs`, `workspace/access.rs`, `ai_page.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Im Sperrfall fragen.** Nur `ShellWaits` mit einem klaren Ja schließt ohne Frage. Nein, "kann nicht sagen" und ein Fehler des Kerns fragen nach. Ein SSH-Pane ohne Sitzung fragt deshalb heute immer (der Host kann dort nicht sagen, ob die Shell wartet; siehe "tmux fehlt", Punkt 5).
2. **Die Tastatur beginnt auf "Abbrechen"**, und Enter wählt die markierte Antwort. Wer gerade tippt, wenn die Frage erscheint, bricht mit Enter ab und schließt nie. Bis zur Antwort geht keine Taste ans Programm (wie bei der Rückfrage vor dem Einfügen). Pfeiltasten und Tab wechseln die Antwort, Esc bricht ab; die Antworten sind auch per Klick zu wählen.
3. **Während der Kern noch antwortet**, schließt ein zweites Strg+Shift+W nicht noch einmal; die Frage kommt einmal. Ist das Pane inzwischen "nicht erreichbar" geworden, schließt es ohne Frage.
4. **"Trennen" bietet das Fenster nur an, wo der Kern das Pane in einer Sitzung hält:** lokal, wenn der Kern das Pane in Mimirs tmux geöffnet hat (das gelingt nur, wenn tmux da ist), auf einem Host, wenn der Kern `PaneKept` mit einer Sitzung gemeldet hat (dafür hat er den Host nach seinen Fähigkeiten gefragt: `resume`). Das Fenster nimmt dafür keine Annahme hinzu. Der Kern prüft beim Trennen selbst noch einmal, ob das Pane gerade in tmux steht (ein Merker, den das Pane setzt, wenn es in seine Sitzung kommt, und löscht, wenn sein Programm endet), und lehnt sonst ab, ohne etwas zu schließen. So kann "Trennen" nie ein Programm beenden, das nicht in einer Sitzung läuft.
5. **Ein getrenntes Pane behält seinen Namen bei der Sitzung**: Der Eintrag `pane_name` wird nicht gelöscht, weil die Sitzung weiterläuft und beim Öffnen wiederkommt.
6. **`detach_pane` ist Stufe 2** wie `minimize_pane`: Nichts endet. Keine Rückfrage an der Freigabe. Isolierte und unbekannte Panes lehnt es gleich ab. Das Fenster sagt, dass eine KI ein Pane getrennt hat.
7. **Offen, lokale Sitzungen ohne Pane:** Die Sidebar listet Sitzungen ohne Pane bisher nur für SSH-Hosts, und nur solange von dem Host ein Pane offen ist. Eine lokal getrennte Sitzung steht im laufenden Lauf nirgends (sie kommt beim nächsten Start als Pane zurück); eine auf einem Host, von dem kein Pane mehr offen ist, ebenfalls nicht. Nach der Vorgabe wurde keine zweite Liste gebaut; das Fenster sagt beim Trennen, wo die Sitzung weiterläuft. Vorschlag: Die Liste "läuft ohne Pane" fragt auch Mimirs lokalen tmux-Server (`ListSessions`) und bleibt für einen Host stehen, solange die Verbindung steht.
   - **Nachtrag 21. Dezember 2026, gebaut (a):** Lokale Sitzungen ohne Pane stehen jetzt unter "dieser Rechner". Neue Anfragen an den Kern: `ListSessionsWithoutPane {}` (Antwort `Sessions`) und `EndSession { session }`. Der Kern entscheidet, was dazugehört: nur Mimirs eigener tmux-Server und nur Namen nach Mimirs Muster `pane-<Zahl>` (`mimir_proto::pane_session_number`), und nur Sitzungen, die kein Pane dieses Kerns zeigt. Eine Sitzung des Nutzers auf demselben Server (anderer Name) wird weder gelistet noch beendet. Beenden lehnt er für eine Sitzung ab, die ein Pane zeigt. Die Zeile zeigt den ganzen Namen (`pane-3`), weil der kurz ist; das Ende des Namens wie bei Hosts wäre `ne-3`. Das Fenster fragt beim Start, nach dem Trennen und Schließen eines lokalen Panes und nach dem Beenden, ohne Takt, wie bei Hosts. Sitzungen, für die gerade ein Pane unterwegs ist (auch beim Start), stehen nicht in der Liste. KI-Clients: Kein Werkzeug der Steuerschnittstelle erreicht lokale Sitzungen (die Sitzungswerkzeuge verlangen ein Profil, und der Kern nimmt nur Namen nach dem Muster eines Profils an); deshalb war nichts zu verbergen und an der Steuerschnittstelle nichts zu ändern. Kommt ein Werkzeug hinzu, gilt `client_may_reach` (Pane im letzten Lauf isoliert: verborgen) auch für diese Namen. Offen nach der Arbeitsweise ("jede Funktion bekommt ein Werkzeug"): Werkzeuge zum Auflisten, Öffnen und Beenden lokaler Sitzungen ohne Pane fehlen noch; die Dateien der Steuerschnittstelle waren für diesen Schritt nicht freigegeben. Vorschlag: `list_host_sessions`, `open_host_session` und `end_host_session` nehmen statt eines Profils auch "dieser Rechner" an, mit denselben Stufen und derselben Regel für isolierte Panes.
   - **Nicht gebaut (b):** Sitzungen eines Hosts ohne offenes Pane bleiben weiter nicht stehen. Grund: Es ist mehr als eine kleine Änderung. Ein Host ohne Pane erscheint heute als Profil unter den Profilen; er müsste zur Gruppe mit eigenem Namen werden, die Liste der Profile müsste ihn auslassen, und ohne Pane gibt es kein Ereignis mehr, das den Host neu fragt (Hosts werden nur bei Ereignissen gefragt, nicht im Takt). Damit bräuchte die Zeile den Hinweis "zuletzt bekannter Stand" und einen eigenen Weg, den Stand zu erneuern, und mehrere bestehende Tests, in denen das letzte Pane eines Profils geht, würden ihr erwartetes Bild ändern. Vorschlag für einen eigenen Schritt: Beim Gehen des letzten Panes den Host noch einmal fragen (`ListSessionsOnHost`; der Kern antwortet nur über die stehende Verbindung); antwortet er mit Sitzungen, steht der Host als Gruppe ohne Panes mit diesen Sitzungen und dem Hinweis, dass es der zuletzt bekannte Stand ist; beim Öffnen der Seite SSH oder beim Verbinden wird erneut gefragt.
8. **Bestehende Tests:** `the_close_key_asks_the_core_to_close_the_active_pane` und `the_close_button_asks_the_core_to_close_its_pane` (`crates/mimir-ui/tests/workspace.rs`) lassen den Kern jetzt sagen, dass die Shell wartet, und erwarten vor `ClosePane` die Frage `ShellWaits`. Ohne diese Angabe fragt das Fenster nach, wie es soll.

## OSC 52 von Ende zu Ende: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Kopieren", Schreiben in die Zwischenablage vom Host (OSC 52); `crates/mimir-term/src/host_clipboard.rs`, `crates/mimir-core/src/pane.rs`, `crates/mimir-ui/src/workspace/host_clipboard.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Nur Panes eines SSH-Profils mit Schalter** bekommen ein Gitter, das OSC 52 annimmt; der Schalter gilt, wie er beim Öffnen des Panes war. Lokale Panes nie: Ein lokales Programm kann die Zwischenablage ohnehin selbst beschreiben, und ein Schalter dafür steht nicht in der Spezifikation.
2. **Ein isoliertes Pane folgt seinem Profil.** Isolation regelt, was eine KI über Mimir sieht und tut; das Schreiben kommt vom Host, den der Nutzer mit dem Schalter dafür freigegeben hat.
3. **Steuerzeichen verwerfen das ganze Schreiben**, statt sie zu entfernen: Ein gesäuberter Text wäre nicht der, den der Host meinte, und Escape-Folgen in der Zwischenablage sind der bekannte Weg, einem anderen Programm beim Einfügen Tasten unterzuschieben. Erlaubt sind Tabulator, Zeilenvorschub und Wagenrücklauf. Ein leerer Text (bei manchen Terminals "Zwischenablage leeren") wird ebenfalls verworfen.
4. **Höchstens 1 MiB** nach dem Dekodieren; größer wird verworfen, nicht gekürzt.
5. **Primary Selection:** Der Host bestimmt das Ziel (`c` Zwischenablage, `p`/`s` Primary Selection), unter denselben Regeln und mit derselben Meldung.
6. **Doppelte Prüfung:** Der Kern prüft Erlaubnis und Regeln, bevor er das Ereignis `clipboard_write` schickt; das Fenster prüft die Regeln noch einmal und schreibt nur für ein Pane, dessen Profil es nach seiner letzten Liste erlaubt. Ein Ereignis, das das Fenster vor der Antwort auf das Öffnen des Panes erreicht, wird verworfen (im Fehlerfall sperren).
7. **Meldung statt Text:** Jedes angenommene Schreiben sagt die Meldezeile des Fensters mit Host, Zeichenzahl und Ziel; der Text erscheint nirgends. Das Ereignis trägt den Text in einem eigenen Typ, dessen `Debug` nur die Länge zeigt.
8. **Kein Werkzeug der Steuerschnittstelle:** Das Schreiben löst nicht der Nutzer aus, sondern ein Programm auf dem Host. Eine KI bekommt das Ereignis nicht zu sehen.

**Offen:**

- In einem Pane mit tmux-Sitzung ist der Weg noch nicht über einen echten Host geprüft: Ob tmux im Steuermodus die OSC-52-Folge unverändert in `%output` weitergibt, hängt an seiner Einstellung `set-clipboard`. Der Test über den eigenen `sshd` läuft ohne tmux.
- Der Parser (`vte` 0.15 mit `std`) sammelt eine OSC-Folge ohne Größengrenze, bevor Mimir sie sieht. Ein Host kann so viel Speicher belegen, gleich ob OSC 52 erlaubt ist; das betrifft alle OSC-Folgen und gehört in einen eigenen Schritt (Grenze in `mimir-term` vor dem Parser).

## Laufender Tool-Aufruf mit Dauer: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Übersicht" (Sidebar); `crates/mimir-agents/src/transcript.rs`, `state.rs`; `crates/mimir-proto/src/lib.rs` (`PaneAgent::running`); `crates/mimir-core/src/agent.rs`; `crates/mimir-ui/src/workspace/agent.rs`, `sidebar.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Nur der Name, nie die Eingabe.** Die Zeile der Sidebar ist kurz, und der Befehl gehört in die Inbox und das Agent-Panel. Damit trägt die Antwort über alle Panes weiterhin keinen Text, den ein Agent geschrieben hat.
2. **Ein Name, der nicht schlicht ist, bleibt draußen** (höchstens 48 Zeichen, nur ASCII-Buchstaben, Ziffern, `_`, `-`, `.`), statt bereinigt gezeigt zu werden: Ein Name mit Steuerzeichen oder unsichtbaren Zeichen ist kein Tool von Claude Code, und ein bereinigter könnte wie ein anderes Tool aussehen. Dann steht weder Name noch Dauer da.
3. **Offen heißt: `tool_use` mit `id` ohne `tool_result` gleicher `tool_use_id`.** Ein Aufruf ohne `id` lässt sich keinem Ergebnis zuordnen und zählt nicht, damit nichts ewig "läuft". Prompt, Abbruch, Zusammenfassung und abschließende Antwort beenden alle offenen Aufrufe. Mehr als 64 offene Aufrufe werden nicht gehalten (die ältesten fallen weg).
4. **Die Dauer misst das Fenster** ab dem ersten Mal, dass es den Aufruf hört: Abstand zwischen der Zeit des Eintrags und der Uhr des Rechners, danach mit der eigenen monotonen Uhr weiter. Eine Uhr des Hosts, die vorgeht, ergibt 0 s statt einer negativen Zeit. Ohne lesbare Zeit steht nur der Name.
5. **Isolierte Panes zeigen Name und Dauer in der Sidebar** wie jedes Pane: Die Sidebar ist der Blick des Nutzers, und der Name ist Metadatum wie der Zustand. Kein Werkzeug der Steuerschnittstelle liefert ihn (`read_agent`, `read_inbox` unverändert; sie nutzen `PaneAgent` nicht). Die Antwort `agents` der Testschnittstelle (`--test-socket`) trägt ihn für nicht isolierte Panes mit, wie den Zustand. Desktop-Meldungen bleiben unverändert.
6. **Ein Haken bleibt:** Eine wartende Freigabe steht nicht in der Sitzungsdatei. Bis die Hooks kommen, gilt ein Agent, der auf eine Freigabe für `Bash` wartet, als "arbeitet", und die Sidebar zeigt `Bash` mit wachsender Dauer.

## MR- und Issue-Verweise im Pane und im Agent-Panel: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Terminal und Copy/Paste" ("MR- und Issue-Verweise"); `crates/mimir-term/src/references.rs`, `links.rs`; `crates/mimir-ui/src/terminal.rs`, `agent_panel.rs`, `workspace.rs`, `workspace/agent.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Eine enge Regel für das, was ein Verweis ist.** Nur `!` oder `#` mit 1 bis 9 Ziffern ohne führende Null, als ganzes Wort: davor Zeilenanfang, Leerraum oder eine öffnende Klammer oder ein Anführungszeichen, dahinter Zeilenende, Leerraum oder nur Satzzeichen bis zum nächsten Leerraum. `# 17` (Kommentar der Shell), `#!/bin/sh`, `#fff`, `a#1`, `MR!243` und `#1.5` sind keine Verweise. Lieber ein Verweis zu wenig als ein Link, wo keiner gemeint ist. Eine Farbe nur aus Ziffern (`#123`) lässt sich nicht unterscheiden; sie wird erst ein Link, wenn das Pane ein Remote einer bekannten Forge hat, und auch dann öffnet nur Strg+Klick nach der Anzeige der vollen Adresse.
2. **`#` ist auf GitHub immer die Issue-Adresse.** Mimir weiß nicht, ob die Nummer ein Issue oder ein Pull Request ist; GitHub leitet `/issues/N` zum Pull Request derselben Nummer weiter. `!` auf GitHub ist kein Link (GitHub hat keine Merge Requests).
3. **Die Adresse kommt aus dem Remote, nie vom Bildschirm.** Das Fenster nimmt aus dem Text nur Zeichen und Nummer; die Adresse macht `mimir_core::forge::reference_address` aus dem Remote, das der Kern gemeldet hat (er gibt nur die Form ohne Benutzer und Passwort heraus). Das Fenster prüft das Remote vor der Verwendung noch einmal mit `parse_remote`.
4. **Wann das Remote erfragt wird.** Ein Pane fragt seinen Besitzer, sobald Strg über ihm gedrückt oder sein Kontextmenü geöffnet wird; das Agent-Panel, sobald eine Antwort einen Verweis enthält. Die Antwort gilt 30 Sekunden (`REMOTE_FRESH`), danach fragt der nächste Anlass neu: Das Verzeichnis kann sich geändert haben, und so wird der Host nicht bei jeder Bewegung gefragt. Gefragt wird nur der Kern (`PaneRemote`), der über die stehende Verbindung fragt und nie eine neue aufbaut. Kommt die Antwort, während Strg gehalten wird, erscheint die Unterstreichung ohne neue Bewegung; das offene Kontextmenü bekommt "Adresse kopieren", sobald das Remote da ist.
5. **Isolierte Panes:** Die Klicks des Nutzers gelten auch dort; Isolation betrifft KI-Clients, und nichts von hier geht an einen Client.
6. **Der Klick öffnet nach der festen Zeile.** Wie bei Links mit eigenem Ziel zeigt die Zeile am Fuß des Panes die volle Adresse, solange Strg gehalten wird und der Zeiger auf dem Verweis steht. Einen eigenen zweiten Schritt (erst zeigen, dann öffnen) gibt es nicht, weil auch OSC-8-Links keinen haben und die Adresse nur auf eine bekannte Forge des eigenen Remotes führen kann.
7. **Ein Verweis in einer Adresse oder in Text mit eigenem Ziel (OSC 8) ist keiner,** auch wenn das Ziel keine zulässige Adresse ist: Solcher Text wird allein nach seinem Ziel beurteilt.
8. **Kein neues Werkzeug der Steuerschnittstelle.** Was der Nutzer hier per Klick tut, kann eine KI schon mit `open_reference` (Stufe 2, Audit-Log, isolierte Panes ausgenommen); dieselbe Stelle des Kerns bildet die Adresse. Die Steuerschnittstelle wurde in diesem Schritt nicht angefasst, weil dort gerade eine andere Änderung zusammengeführt wird.

**Restrisiko:** Zwischen zwei Fragen (höchstens 30 Sekunden) kann das Verzeichnis eines Panes gewechselt haben; ein Verweis führt dann zum Projekt des vorigen Verzeichnisses. Die feste Zeile zeigt die volle Adresse vor dem Öffnen.

## Branch oder Worktree je Zeile der Sidebar: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Übersicht", Sidebar; `crates/mimir-proto/src/lib.rs` (`PaneBranches`, `GitHead`); `crates/mimir-core/src/git_head.rs`, `host.rs`, `ssh.rs`, `agent.rs`, `core.rs`; `crates/mimir-ui/src/workspace/branch.rs`, `workspace.rs`, `main.rs`.

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Eine eigene Frage statt eines Feldes bei den Agenten.** `PaneBranches` fragt für alle Panes auf einmal. Ein Feld in `PaneAgent` hätte den Branch in die Antwort `Agents` gelegt, die auch die Testschnittstelle weitergibt, und hätte nur Panes mit Agent erreicht; die Zeile eines Panes ohne Agent soll den Branch ebenso zeigen. Kein Werkzeug der Steuerschnittstelle stellt die Frage; der Kern kennt sie nur für das Fenster. Die Testschnittstelle lässt isolierte Panes aus der Antwort, wie bei `Agents`.
2. **Seltener als die Agenten.** Das Fenster fragt beim Start und dann alle zehn Sekunden, jeweils erst nach der Antwort; die Agenten alle zwei Sekunden. Ein Branch wechselt selten, und über SSH kostet die Frage je Pane einige Wege über die Verbindung. Folge: Ein neues Pane oder ein `git checkout` zeigt sich nach höchstens rund zehn Sekunden.
3. **Dieselben Panes wie bei den Agenten.** Auf einem SSH-Host nur mit "Agenten auf diesem Host suchen" im Profil, und nur für Panes mit Sitzung (die Frage läuft dauernd und auf einem Host nur auf Wunsch des Nutzers). Ein SSH-Pane ohne tmux zeigt deshalb seinen Titel. Je Host eine Prozessliste für alle Panes, Git einmal je Verzeichnis, acht Sekunden je Host; ein Host, der länger braucht, fällt mit seinen Panes aus der Antwort.
4. **Lokal `git` selbst, über SSH ein festes Skript.** Wie beim Remote: lokal ohne Shell (drei Aufrufe von `git` und ein Blick auf die Datei `commondir`), über SSH ein Skript in einer Zeile mit dem Verzeichnis als eigenem Wort. Beide Wege geben dieselben zwei Zeilen an dieselbe Prüfung (`crates/mimir-core/src/git_head.rs`), damit dieser Rechner nach denselben Regeln gelesen wird wie jeder Host. Ein verknüpfter Worktree wird an der Datei `commondir` in seinem Git-Verzeichnis erkannt; sein Name ist der Name dieses Verzeichnisses, also der, unter dem Git ihn in `.git/worktrees/` führt (meist der letzte Teil seines Pfades). Gebraucht wird `git rev-parse --absolute-git-dir`, also Git ab 2.13; ein älteres Git gibt "kein Branch".
5. **Prüfen statt säubern.** Genau zwei Zeilen; ein Name höchstens 200 Byte, ohne Rand aus Leerraum, ohne Steuerzeichen, ohne Zeichen ohne Breite und ohne Zeichen, die die Schreibrichtung drehen (dieselbe Liste wie für Pane-Namen); die Commit-ID 4 bis 64 Hexadezimalziffern. Alles andere ist "kein Branch", nichts davon wird gekürzt weitergegeben. Ein Name mit Zeilenumbruch ergibt mehr als zwei Zeilen und fällt damit ganz weg; das Skript schreibt beide Zeilen erst, wenn beide bekannt sind.
6. **Reihenfolge in der Zeile:** Name des Nutzers, dann Worktree, dann Branch oder losgelöster HEAD, dann Titel. Ein Worktree verdrängt seinen Branch in der Zeile, weil die Spezifikation "Branch oder Worktree" sagt und der Worktree das Verzeichnis genauer nennt. Die Kopfzeile des Panes bleibt bei Name und Titel.
7. **Ein isoliertes Pane zeigt seinen Branch** mit dem Zusatz "isoliert", wie es seinen Titel zeigte: Die Sidebar ist die Sicht des Nutzers.
8. **Ein Repository ohne Commit** zeigt den Branch, auf dem sein erster Commit landen wird (so sagt es `git symbolic-ref`).

**Offen:**

- Der Kern begrenzt nicht, wie viele Fragen `PaneBranches` gleichzeitig laufen; das Fenster stellt immer nur eine. Über die Testschnittstelle (nur im Testmodus) könnten viele gleichzeitig laufen, jede höchstens acht Sekunden je Host. Vorschlag, falls nötig: wie bei `Agents` eine Runde, auf die weitere Frager warten.
- Die Gruppierung nach Git-Verzeichnis im Fenster ist noch nicht gebaut (alle Panes stehen unter einem leeren Verzeichnis ihres Hosts); der Branch je Zeile hängt nicht davon ab.

## Werkzeug für Pane-Namen: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes" (Name), "Werkzeug für Pane-Namen", "Erlaubnisse, die bleiben"; `crates/mimir-proto/src/control.rs`, `crates/mimir-core/src/pane_name.rs`, `access.rs`, `mcp.rs`, `guide.md`; `crates/mimir-ui/src/pane_names.rs`, `workspace/access.rs`, `ai_page.rs`, Übersetzungen.

**Ersetzt** die Entscheidung "Kein Werkzeug setzt einen Namen" (oben, "Werkzeuge für Inbox, Agent-Panel, Schriftgröße und Pane-Namen", Punkt 2) und beantwortet die Frage an den Eigentümer darunter. Seine Worte vom 21. Dezember 2026: "DIe KI darf die Pane nur unbenennne mit bestätigung und bei erstellung der pane."

Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **`name_pane` gehört zu Stufe 4.** Nur dort fragt der Kern je Werkzeug den Nutzer; eine eigene Rückfrage auf einer niedrigeren Stufe wäre ein zweiter Weg durch das Tor. Ein Name entscheidet mit, welches Pane der Nutzer vor einer Aktion der Stufe 4 für gemeint hält; Stufe 4 ist ab Werk aus.
2. **Nur "einmal" und "ablehnen"**, an der einen Stelle, die das entscheidet (`offer_for` in `crates/mimir-core/src/access.rs`, über `asks_every_time`): wie die Werkzeuge, die einen anderen Rechner erreichen. Keine Erlaubnis für ein Pane, keine Regel (`is_ruleable` nimmt den Namen nicht; ein von Hand geschriebener Eintrag erlaubt nichts), und der Entwicklermodus lässt es nicht durch.
3. **Bereinigen statt Ablehnen bei Zeichen, Ablehnen bei Länge.** Die Regel für Namen liegt jetzt in `mimir-core` (`pane_name.rs`), das Fenster nutzt dieselbe (`pane_names` reicht sie weiter). Zeichen, die das Feld nicht annimmt, fallen weg, wie beim Tippen; Leerraum am Rand fällt weg. Hat der Rest mehr als 64 Zeichen, lehnt der Kern als `invalid` ab, bevor jemand gefragt wird: Gekürzt könnte ein Name etwas anderes sagen, als der Client meinte. Die Frage zeigt den bereinigten Namen, also genau den, der danach am Pane steht; das Fenster prüft ihn vor dem Setzen noch einmal.
4. **Der Name steht nicht im Audit-Log.** Das Log hält feste Wörter, Zahlen, IDs und Adressen (eine Adresse, weil sie Daten hinaustragen kann), aber keinen Text eines Aufrufs (`write_text`, `run_command`). Ein Name ist Text des Clients wie dieser; er steht nach dem Ja sichtbar am Pane. Das Log nennt Werkzeug und Pane.
5. **`open_pane` mit Namen** braucht nichts über Stufe 2 hinaus: Ein neues Pane kennt der Nutzer noch unter keinem anderen Namen. Der Name wird gesetzt, nachdem das Pane steht; ein leerer Name heißt kein Name.

**Offen:** Die Kopfzeile sagt nicht, dass ein Name von einer KI stammt (die Meldungszeile sagt es einmal). Ein Vorschlag für später ist ein Zeichen am Namen, bis der Nutzer ihn einmal selbst bestätigt.

## Kopfzeile statt "Shell": Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes", Kopfzeile, und "Übersicht" (Zeile eines Panes); `crates/mimir-agents/src/process.rs`, `crates/mimir-core/src/agent.rs`, `core.rs`; `crates/mimir-proto/src/lib.rs`; `crates/mimir-ui/src/workspace.rs`, `workspace/branch.rs`, `main.rs`.

Meldung des Eigentümers aus dem gebauten Programm: "oben im 'Tab' steht bei allen Shell .. also ueberall steht noch shell".

**Ursache:** Der Weg des Titels vom Programm (OSC 0/2) über den Kern (`Event::Title`) in Kopfzeile und Sidebar ist heil; tmux im Steuermodus reicht die Folge in `%output` unverändert weiter (geprüft mit tmux 3.3a). Es setzt nur kaum ein Programm einen Titel: In Mimirs tmux (lokal und auf Hosts) ist `TERM` `tmux-256color`, und die übliche `~/.bashrc` von Debian setzt den Titel nur für `xterm*` und `rxvt*`. Die Kopfzeile hatte danach keinen anderen Rückfall als "Shell".

Entschieden nach "Sicherheit und Stabilität zuerst":

1. **Reihenfolge** Name, Agent (Produktname), Titel, Programm im Vordergrund mit letztem Teil des Verzeichnisses, "Shell". In der Sidebar steht der Branch weiter zwischen Name und dem Rest (wie festgelegt).
2. **Programm und Verzeichnis** kommen vom Kern über eine eigene Anfrage `PaneForegrounds`, gestellt mit den Branches alle zehn Sekunden, über dieselben Wege wie die Agenten (eine Prozessliste je Host, nie eine neue Verbindung; auf einem SSH-Host nur, wenn das Profil Agenten suchen lässt). "Vordergrund" ist der jüngste Nachkomme des ersten Prozesses: ein Hintergrundjob, der jünger ist als das Programm vorne, wird stattdessen genannt. Die Prozessgruppe des Terminals wäre genauer, ist aber über SSH nicht mit dem festen `ps`-Befehl zu haben.
3. **Strenge** Programmnamen (höchstens 32 ASCII-Zeichen aus Buchstaben, Ziffern, `.`, `_`, `+`, `-`) und Verzeichnisteile (höchstens 64 Zeichen, keine Steuer- oder unsichtbaren Zeichen): Was nicht passt, wird nicht gekürzt, sondern weggelassen. Titel werden gesäubert und bei 80 Zeichen mit "…" gekürzt, weil ein Titel Text ist, den der Nutzer lesen will.
4. **Host in der Kopfzeile** nur hinter einer Beschriftung, die Mimir bildet; einen Namen des Nutzers lässt Mimir unverändert.
5. **Kein Werkzeug** bekommt Agent, Programm oder Verzeichnis über diesen Weg; `list_panes` nennt weiter Titel oder "Shell". Die Testschnittstelle lässt isolierte Panes aus der Antwort weg wie bei den Branches.

**Offen:** Eine Shell ohne Kind nennt sich selbst ("bash · src"); ob das Fenster dann lieber "Shell · src" sagen soll, ist Geschmack und bleibt so, bis der Eigentümer etwas sagt.

## Hooks, Manager, Seite Hooks, Ordner: Entscheidungen beim Planen

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, neue Leitlinie "Der sichere Weg ist der einfache", "Arbeitsweise mit Managern", "Hooks als erste Quelle", "Manager mit Unteragenten", "Seite Hooks", "Werkzeuge für Ordner", "Keine Werkzeuge für Hooks", "Panes" (In der Leiste ändern und Kennzeichen), "Sidebar" (Ordner).

Entschieden nach "Sicherheit und Stabilität zuerst" und der neuen Leitlinie, in `docs/SPEC.md` nachgetragen:

1. **Name der Variablen: `MIMIR_PANE_MARK` für alle Panes.** Statt einer zweiten Kennung trägt jetzt auch jedes lokale Pane die Marke, die Shells auf Hosts ohne Sitzung schon tragen (32 zufällige Hexadezimalziffern, nie angezeigt). Dazu `MIMIR_HOOK_SOCKET` mit dem Pfad des Sockets, nur lokal. Auf SSH-Hosts kommt nichts Neues dazu: Dort gibt es keinen Socket von Mimir, der Hook endet sofort.
2. **Die Marke ist eine Behauptung, der Beweis ist der Prozessbaum.** Die Marke steht in der Umgebung und lässt sich von jedem Programm desselben Nutzers lesen und nachmachen. Der Kern glaubt sie deshalb nicht allein: Er fragt den Socket nach dem verbundenen Prozess (Anmeldedaten des Gegenübers, vom System, nicht vom Hook) und verlangt, dass der erste Prozess des Panes unter dessen Vorfahren ist. Eine unbekannte Marke (tmux-Sitzung aus einem früheren Lauf) gilt nur, wenn genau ein lokales Pane so bewiesen wird. Restrisiko: Ein Programm, das aus dem Pane heraus gestartet wurde und weiterläuft (etwa mit `nohup`), kann für dieses Pane sprechen; es ist derselbe Nutzer im selben Pane.
3. **Pfad und Form des Sockets:** `$XDG_RUNTIME_DIR/mimir-rs/hook.sock`, im selben Verzeichnis nur für den Nutzer wie die Steuerschnittstelle; eine Zeile JSON je Verbindung (`{"v":1,"mark":…,"event":{…}}`, höchstens 4096 Bytes), ein Byte als Quittung. Kein Netz.
4. **Der Hook nimmt nur Metadaten mit.** Prompt, Nachricht, Titel, Eingabe eines Tools, letzte Antwort und Verzeichnis verlassen `mimir-hook` nie. Damit kommt Text eines Agenten über diesen Weg gar nicht erst bei Mimir an; die Freigabe in der Inbox liest den Befehl weiter aus der Sitzungsdatei.
5. **Kein `onFailure` an den empfohlenen Hooks.** Sie beobachten nur; ein hängender Mimir darf keinen Agenten aufhalten. Die Einmal-Freigabe mit `onFailure: "block"` bleibt ein eigener, späterer Schritt.
6. **Hooks zuerst, solange einer spricht.** Für ein Pane gilt der Zustand der Hooks, sobald ein Hook für das Pane gesprochen hat und dort ein Claude Code läuft; sonst die Sitzungsdatei. Wer nur einen Teil der empfohlenen Hooks einträgt, kann einen veralteten Zustand sehen; die Seite Hooks sagt, welche fehlen.
7. **Werkzeuge bleiben, wie sie sind.** Die genaue Zuordnung über Hooks würde erlauben, `read_agent` und `read_inbox` mehr sagen zu lassen. Das ist eine eigene Entscheidung des Eigentümers; bis dahin bekommt kein Client etwas aus den Hooks.
8. **Kein Werkzeug für Hooks** (Steuerschnittstelle): Ein Hook ist ein Befehl mit den Rechten des Nutzers. Ein Client, der Hooks lesen oder setzen dürfte, könnte sich selbst Rechte geben. Ein Test hält fest, dass kein Werkzeug sie berührt.
9. **Werkzeuge für Ordner** ja, mit Stufen wie bei Pane-Namen: Umbenennen fragt jedes Mal (Stufe 4, nur "einmal"/"ablehnen"); Anlegen, Verschieben, Entfernen und Zuordnen sind Stufe 2. Ein isoliertes Pane steht in keiner Liste eines Clients und lässt sich von ihm nicht in einen Ordner legen.
10. **Die Datei des Nutzers wird nur im Teil `hooks` geändert.** serde_json läuft im Workspace ohne `preserve_order`; die ganze Datei neu zu schreiben, würde die Reihenfolge aller Schlüssel umwerfen. Ein kleiner Scanner findet den Teil `hooks` und ersetzt nur ihn; das Ergebnis wird gelesen und mit dem Erwarteten verglichen, bevor es geschrieben wird. Ein Verweis (Symlink) wird nie überschrieben, weil das ihn durch eine Datei ersetzen würde.
11. **Mimirs eigene Einstellungsdatei** liegt unter `<Datenverzeichnis>/claude/settings.json`. Mimir startet keine Agenten; die Seite zeigt den Befehl `claude --settings <Datei>`.
12. **Host als Kennzeichen nur in der Kopfzeile:** Die Zeile der Sidebar steht schon unter ihrem Host (in einem Ordner nennt sie ihn leise).

## Hooks als erste Quelle: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `crates/mimir-hook`, `crates/mimir-core/src/hooks.rs`, `hook_server.rs`, `host.rs`, `core.rs`, `agent.rs`, `audit.rs`; `crates/mimir-ui/src/main.rs`, `access.rs`, `settings_page.rs`.

1. **Eigenes Audit-Log für Hooks.** Ein arbeitender Agent schickt je Tool-Aufruf zwei Ereignisse; im Log der Steuerschnittstelle (1 MiB und vier alte Dateien) würden sie die Aufrufe der KI-Clients nach kurzer Zeit verdrängen. Hook-Ereignisse stehen deshalb in `<Audit-Verzeichnis>/hooks/` (gleiche Form, gleiche Grenzen); die Seite "Protokoll" liest beide und zeigt sie nach Zeit gemischt. Ein Eintrag hat die Rolle `hook`, den Client `claude-code`, ein Wort aus einer festen Liste (`hook_stop`, `hook_pre_tool_use`, …) und das Pane, sonst nichts. Eine Zeile, die keine Nachricht ist, steht als `hook_invalid`, abgelehnt mit `protocol`.
2. **Variablen eines äußeren Mimir fallen weg.** Läuft Mimir in einem Pane eines anderen Mimir, entfernt es `MIMIR_PANE_MARK` und `MIMIR_HOOK_SOCKET` aus Panes ohne Hooks, damit ein Hook nicht beim falschen Mimir ankommt.
3. **Übernommene Marken.** Eine Marke, die der Kern nicht kennt (Sitzung aus einem früheren Lauf), gilt nach einem Beweis über den Prozessbaum für dieses Pane; der Kern merkt sie sich für den Rest des Laufs.
4. **Kein Socket, kein Hinweis.** Lässt sich der Socket nicht binden, läuft Mimir ohne Hooks weiter (Sitzungsdateien wie bisher); die Einstellungsseite nennt den Socket nur, wenn er gebunden ist.
5. **Offen:** `Capabilities.hooks` sagt für diesen Rechner weiter "nein"; die Fähigkeit meint das Eintragen von Hooks auf einem Host (Einmal-Freigabe) und wird mit ihr gesetzt.

## Manager mit Unteragenten: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Manager mit Unteragenten"; `crates/mimir-core/src/hooks.rs`, `agent.rs`; `crates/mimir-agents/src/transcript.rs`; `crates/mimir-ui/src/sidebar.rs`, `agent_panel.rs`, `workspace/agent.rs`.

1. **`idle_prompt` wie `Stop`:** sonst meldete die Leerlauf-Notiz nach 60 Sekunden einen Manager als fertig, dessen Unteragenten noch laufen.
2. **Tool-Ereignisse nach dem Zug** mit `agent_id` gelten als die eines Unteragenten. Restrisiko: Ein älteres Claude Code ohne `agent_id` an diesen Ereignissen beendet das Warten zu früh; der Manager steht dann als arbeitend da, bis das nächste Ereignis kommt, und wird beim letzten `SubagentStop` nicht fertig. Ungeprüft gegen ein echtes Claude Code (braucht die echte Anmeldung des Eigentümers).
3. **Aus der Sitzungsdatei** zählen nur offene Aufrufe von `Agent` und `Task`; "wartet auf Unteragenten" kann eine Datei nie sagen, weil sie kein `Stop` kennt.

## Seite Hooks: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Seite Hooks"; `crates/mimir-core/src/claude_hooks.rs`, `audit.rs`; `crates/mimir-ui/src/hooks_page.rs`, `sidebar.rs`, `ai_page.rs`, `audit_page.rs`.

1. **Reihenfolge beim Schreiben:** neue Datei und Sicherung erst daneben, beide auf die Platte gebracht, dann der Eintrag im Audit-Log, erst dann das Umbenennen. Scheitert der Eintrag, bleibt alles, wie es war. Ist nichts zu ändern, wird nichts geschrieben und nichts protokolliert.
2. **Weitere Ablehnungen:** eine Datei eines anderen Nutzers und eine Datei mit zwei Teilen `hooks` (welchen Claude Code nimmt, ist nicht sicher).
3. **Entwurf statt sofortigem Schreiben** bei Bearbeiten, Entfernen, Hinzufügen; die empfohlene Einrichtung schreibt sofort.
4. **Fuß der Sidebar:** In der ganz schmalen Form fällt "Hooks" weg, damit der Fuß nie höher als fünf Zeilen wird; die Seite KI hat dafür eine eigene Aktion.
5. **Offen:** ~~Die Seite hat noch keine Tab-Reihenfolge.~~ Erledigt am 21. Dezember 2026: Tab und Shift+Tab gehen durch jedes Bedienelement in Lesereihenfolge, mit sichtbarem Rahmen, Enter und Leertaste wie ein Klick (Reihenfolge in `docs/SPEC.md`, "Seite Hooks"; Tests in `crates/mimir-ui/tests/hooks_page.rs`). Beim Bau entschieden: Ein Klick gibt die Tastatur dem geklickten Element; der Hauptteil der Seite hat seine Blöcke jetzt als eigene Kinder (je höchstens so breit wie der Hauptteil einer Seite), damit er zum Element mit der Tastatur rollen kann; die Hinweise stehen in der Randspalte ebenso einzeln. Weiter offen: Sehr lange Befehle ohne Leerzeichen können über ihre Zelle hinausragen. Verwaltete und Projekteinstellungen werden nicht gezeigt, nur in der Randspalte erklärt. Unbekannte Arten von Einträgen lassen sich nicht bearbeiten, nur sehen und entfernen.
## Übersichten und gleiche Zeilen: Entscheidungen

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes" (Nie zwei gleiche Zeilen), "Übersicht der Terminals und der Agenten".

1. **Eine Seite mit zwei Ansichten** statt zweier Seiten: beide zeigen dieselben Panes, der Fuß der Sidebar hat dann sieben Einträge (beim Bau: "Übersicht" als eigene Zeile, vier Zeilen auf Englisch, fünf auf Deutsch; in der schmalsten Form fallen Hooks und Protokoll weg). Die Seite steht im Fuß vorn, weil sie der Einstieg ist.
2. **Zwei Werkzeuge** (`show_terminal_overview`, `show_agent_overview`, Stufe 2) statt eines mit Parameter, so wie `show_inbox`: kurz zu beschreiben, einzeln zu erlauben. Sie zeigen nur; lesen kann ein Client weiter nur über `list_panes` und `read_inbox`.
3. **Unterscheiden statt umbenennen:** Mimir setzt nie selbst einen Namen; es zeigt nur mehr von dem, was ohnehin wahr ist (Verzeichnis, Host, Sitzung), zuletzt die Nummer.

## Kopfzeile, Kennzeichen und Ordner: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes" (In der Leiste ändern, Nie zwei gleiche Zeilen), "Sidebar" (Ordner), "Werkzeuge für Ordner"; `crates/mimir-ui/src/tags.rs`, `distinct.rs`, `pane_folders.rs`, `sidebar.rs`, `workspace.rs`; `crates/mimir-core/src/access.rs`, `agent.rs`, `mcp.rs`.

1. **Warum der Eigentümer nicht umbenennen konnte:** Beim Lesen fand sich kein Fehler im Weg über Strg+Shift+R (die Bindung des Fensters greift vor der Taste des Terminals; ein neuer Test drückt die Taste, während das Terminal die Tastatur hat, und findet den Namen danach gespeichert). Wahrscheinlich ist, dass der Weg nicht zu finden war: In einem Pane, dessen Programm die Maus nimmt (Claude Code), geht ein Rechtsklick an das Programm, und das Menü mit "Pane benennen" kommt nur mit Shift; nichts sagt das. Der Klick auf den Namen in der Kopfzeile ist jetzt der offensichtliche Weg. Nicht nachgeprüft am echten Bildschirm des Eigentümers.
2. **`create_folder` und `rename_folder` lehnen einen leeren Namen ab** (`invalid`): Ein Ordner hat immer einen Namen. `create_folder` antwortet mit der ID des neuen Ordners.
3. **Unterscheiden:** Das Verzeichnis im Vordergrund kommt jetzt als Pfad (statt nur als letzter Teil) vom Kern, damit das Fenster bei gleichen Zeilen mehr davon zeigen kann; ein Werkzeug bekommt es weiter nicht.
4. **Zeile der Sidebar:** Kennzeichen und die Worte des Managers ("wartet auf 3 Unteragenten") stehen beide; die Worte kürzen sich in einer schmalen Sidebar zuerst. Ob die Zahl doppelt (Kennzeichen und Worte) zu laut ist, entscheidet der Eigentümer am gebauten Programm.
5. **Bestehende Tests umgeschrieben:** In `crates/mimir-ui/tests/workspace.rs` erwarteten drei Stellen zwei gleiche Zeilen "Shell"; nach der neuen Regel des Eigentümers heißen sie jetzt "Shell #1" bis "Shell #3". In `crates/mimir-core/tests/agent.rs` erwartet der Test zum Vordergrund jetzt "/srv/work" statt "work" (Pfad statt letztem Teil). Listen und Zahlen der Werkzeuge sind gewachsen (27 auf 33). Nach der neuen Regel des Eigentümers umgeschrieben: `crates/mimir-ui/tests/sidebar.rs`, `a_pane_beside_such_sessions_behaves_as_before` und `nothing_but_a_session_can_be_asked_to_end` (ein Rechtsklick auf ein Pane bietet jetzt das Ordner-Menü; geprüft bleibt, dass er nie das Beenden einer Sitzung anbietet); `crates/mimir-ui/tests/workspace.rs`, `a_double_click_on_a_header_zooms_the_pane_and_another_takes_it_back` (der Doppelklick trifft die Kopfzeile neben dem Namen, weil ein Klick auf den Namen jetzt das Feld öffnet) und `copy_on_the_page_about_ai_puts_the_command_into_the_clipboard` (das Fenster ist höher, weil die Seite KI die neuen Werkzeuge listet).
6. **Gleiche Namen:** Zwei Panes mit demselben Namen des Nutzers tragen ihn unverändert, mit der Nummer dahinter. Host und Sitzung kommen nur dazu, wo sie sich wirklich unterscheiden.
4. **Beim Bau:** Bringt ein Client die Übersicht über die Panes, nimmt das Fenster die Tastatur (nicht die Seite), weil das Pane, das sie hatte, nicht mehr gezeichnet wird; sonst erreichte weder Esc noch sonst eine Taste etwas Sichtbares. Die Grenze der Anleitung für Agenten (`guide.md`) stieg von 60 auf 61 Zeilen, weil die Namen der Werkzeuge der Stufe 2 nicht mehr in vier Zeilen passen (`crates/mimir-core/tests/access.rs`). Bestehende Tests umgestellt: Zahl der Werkzeuge 33 auf 35, Fuß der Sidebar mit sieben Einträgen (`crates/mimir-ui/tests/sidebar.rs`: Anordnung, schmale Form, Höhe, zwei Tests, die `sidebar-ssh` als erste Zeile unter der Liste nahmen, nehmen jetzt `sidebar-overview`).
5. **Offen:** ~~Die Tabelle scrollt in schmalen Fenstern nicht seitwärts; Zellen kürzen sich mit "…".~~ Erledigt am 21. Dezember 2026: Statt seitwärts zu rollen, lässt die Tabelle ganze Spalten in fester Reihenfolge weg (`docs/SPEC.md`, "Übersicht der Terminals und der Agenten"; Tests in `crates/mimir-ui/tests/overview_page.rs` bei 640 und 1200 Pixel, Schriftgröße 14 und 20). Entschieden beim Bau: Weglassen statt seitwärts rollen, weil eine Zeile so ganz lesbar bleibt und die Pfeiltasten weiter nur Zeilen wählen. Dafür steht der Zustand jetzt gleich nach dem Namen (bei den Terminals stand er am Ende), und bei den Agenten steht "wartet auf" vor Projekt, "läuft" vor Unteragenten. Der Name hat als kleinste Breite 20 statt 16 Zeichen, die Spalte Unteragenten 13 statt 6 ("Unteragenten" war abgeschnitten). Die Sprache wird in den Tests nicht umgestellt (sie gilt für das ganze Programm und andere Tests laufen daneben); geprüft ist, dass die Breiten nicht vom Text abhängen und jeder Spaltenname in beiden Sprachen in seine Spalte passt. Weiter offen: Kein Tastenkürzel für die Seite.

## Paket A und B vom 21. Dezember 2026: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Panes" (Nie zwei gleiche Zeilen), "Eingebaute KI und Steuerschnittstelle"; `crates/mimir-core/src/agent.rs`, `host.rs`.

1. **`~` nur für das gemeldete Home-Verzeichnis:** Der Host sagt, wo das Home-Verzeichnis liegt (`Host::home_directory`). Auf diesem Rechner ist das `$HOME` des Programms (absolut, sonst keines), weil eine Shell genau das mit `~` meint; nicht der Eintrag aus `/etc/passwd`, der davon abweichen kann. Ein Host über SSH meldet keines: Dort zeigt Mimir den Pfad, nie ein geratenes `~` (lieber kein `~` als ein falsches). Ein `/home/<anderer>` oder `/root` eines Nutzers, der nicht root ist, heißt nicht mehr `~`. Offen: das Home-Verzeichnis eines SSH-Hosts über die bestehende Verbindung zu erfragen.
2. **Zeittests mit tmux (Paket A, Punkt 5):** `a_paste_still_has_the_marks_after_tmux_paused_the_pane` wartete darauf, dass der Strom der Ausgabe mit `end.` *endet*. Mimirs tmux-Client lässt tmux ein Pane pausieren, sobald der Verbraucher eine Sekunde zurückliegt (`pause-after=1`), unter Last also jedes Pane, und baut danach das Bild neu auf; dieses Bild endet mit Cursor und Modi, nicht mit dem letzten Wort des Programms. Fällt `end.` in die Pause, kommt es nur im neu aufgebauten Bild an, und der Test wartete vergeblich. Behoben als Klasse: Die Hilfe `read_by_program` und die Prüfung in `input_sent_before_the_session_is_there_is_not_lost` suchen das Wort im Strom, statt sein Ende zu prüfen; sonst prüft kein Test in `crates/mimir-core/tests/tmux.rs` das Ende des rohen Stroms (Tests mit `Terminal` prüfen das Bild und sind davon nicht betroffen). Deterministisch nachgestellt ist der Fall nicht: Mimirs Client setzt ein pausiertes Pane fort, sobald der Verbraucher alles genommen hat, und ein Test kann den Zeitpunkt nicht festhalten, ohne in den Client einzugreifen. `resize_with_refresh_client_reaches_the_program` (`crates/mimir-term/tests/tmux_control.rs`) wartet bereits auf eine Bedingung (`stty size` im Pane, 30 Sekunden), nicht auf eine feste Zeit; sein Client pausiert nichts. Der beobachtete Fehler (tmux nennt die neue Größe, das Programm sieht sie 30 Sekunden lang nicht) liegt in tmux 3.3a (verzögerte Größenänderung des Terminals eines Panes); ohne Quelltext von tmux auf diesem Rechner nicht weiter eingegrenzt. Keine Wartezeit wurde verlängert.
3. **Hooks über SSH (Vorgabe des Eigentümers vom 21. Dezember 2026, vor dem Rest der Pakete gebaut):** Abgewogen wurden (a) ein über die bestehende Verbindung weitergeleiteter Unix-Socket (`ssh -O forward -R`), (b) eine Datei auf dem Host, an die der Hook Zeilen anhängt und die Mimir über den Seitenkanal liest, (c) `mimir-hook` auf den Host kopieren, (d) ein TCP-Port auf dem Host. Gewählt: (a). (b) wäre ohne Sender-Programm ausgekommen, aber mit zwei Sekunden Verzug, einer Datei, die ohne Ende wächst oder gekürzt werden muss, während der Hook schreibt, und einem Abfragen statt Ereignissen. (c) ist das Helfer-Programm aus "Später" und bleibt ungebaut. (d) wäre für jeden Nutzer des Hosts erreichbar. Was (a) auf dem Host braucht, ist mehr als der Eintrag in `settings.json`: ein Verzeichnis `$HOME/.mimir-rs` (0700) mit dem Socket, solange die Verbindung steht, und `perl` mit `IO::Socket::UNIX` oder `python3` als Sender (sh allein kann keinen Unix-Socket öffnen). Beides nur bei eingeschaltetem Schalter, beides wird mit "Entfernen" wieder genommen.
4. **Nur feste Wörter über SSH:** Der Befehl auf dem Host liest die Eingabe von Claude Code nicht (er verwirft sie) und schickt nur, was Mimir beim Einrichten in den Befehl geschrieben hat, und die Kennung des Panes. Die Felder der lokalen Auswertung kommen über Matcher (`Notification` je Art). Damit braucht der Host keinen JSON-Leser, und kein Text eines Agenten verlässt ihn. Preis: keine Sitzungs-ID (das Panel liest über SSH weiter die neueste Sitzungsdatei des Verzeichnisses), Unteragenten nur gezählt, nicht gepaart, kein Tool-Name aus den Hooks.
5. **Unbewiesen für KI-Clients:** Ohne Anmeldedaten des Gegenübers kann jedes Programm des Nutzers auf dem Host Ereignisse für jedes Pane dieses Hosts fälschen (die Kennung steht in `/proc/<pid>/environ`). Deshalb gelten Zustände aus SSH-Hooks für die Regeln der Steuerschnittstelle wie Zustände aus Sitzungsdateien; nur lokale Hook-Zustände gelten als je Pane bewiesen.
6. **Socket je Profil, nicht je Verbindung:** damit tmux-Sitzungen auf dem Host, deren Umgebung bleibt, nach einem neuen Verbinden denselben Weg finden. Zwei Mimir auf zwei Geräten mit demselben Profil auf demselben Host: Wer zuletzt verbindet, bekommt die Ereignisse. ~~Nicht gelöst, selten.~~ Gelöst am 21. Dezember 2026: ein Socket je Profil und Gerät, siehe "Hooks über SSH, Paket D", Punkt 1.
7. **Hooks dieses Rechners als Fähigkeit (Paket A, Punkt 3):** `LocalHost` meldet `hooks: true`; der Kern nimmt das nur weiter, solange er den Socket für Hooks bedient (ohne `XDG_RUNTIME_DIR` etwa nicht). Das Fenster fragt `Request::Host` zusammen mit `ListHostHooks` und zeigt die Antwort an der Überschrift dieses Rechners; bisher hatte es angenommen, dass lokale Panes Hooks haben, und nichts gezeigt.
8. **Durchgesehen im gebauten Programm (Paket A, Punkt 4):** Seite Hooks und Übersicht (beide Ansichten) unter dem privaten X-Server, 1200 und 640 Pixel breit, Deutsch und Englisch, mit einem lokalen Pane und einem SSH-Profil mit eingeschaltetem Schalter (nicht verbunden). Gefunden und behoben: In der Tabelle der Hooks stand die Spalte Zeitlimit nicht unter ihrem Kopf (die Knöpfe einer Zeile nahmen dem Befehl Platz, dem Kopf nicht; jetzt eine feste Spalte für die Knöpfe, auch leer); "Timeout"/"Zeitlimit" waren breiter als ihre Spalte; bei 640 Pixeln schrumpfte der Befehl auf einen Buchstaben je Zeile und die Köpfe liefen ineinander (jetzt hat der Befehl eine kleinste Breite, und Befehl und folgende Spalten gehen in Kopf und Zeile gleich in die nächste Zeile); "Weiterleitung" wurde in der Namensspalte getrennt (Spalte von 12 auf 14 Zeichen); ein Profil mit eingeschaltetem Schalter erschien auf der Seite Hooks erst nach dem Verbinden (jetzt immer, als nicht verbunden); über der Übersicht hieß die Zeile "Hooks der SSH-Hosts", auch für diesen Rechner (jetzt "Hooks je Host"). Gelassen: In der deutschen Übersicht bei 640 Pixeln kürzt sich der Seitenname in der Kopfzeile zu "Übersi…", weil die drei Knöpfe Vorrang haben; die Spalte Quelle der Agenten fällt bei 1200 Pixeln mit Sidebar als erste weg, wie festgelegt. Nicht angesehen: ein verbundener SSH-Host mit eingerichteten Hooks, die Zeile des Angebots im Pane und die Bestätigung des Plans (brauchen einen laufenden Testserver im sichtbaren Programm); geprüft sind sie nur in Tests.

## Werkzeuge für KI-Clients: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Eingebaute KI und Steuerschnittstelle"; `crates/mimir-proto/src/control.rs`, `crates/mimir-core/src/access.rs`, `mcp.rs`, `reading.rs`, `command.rs`, `crates/mimir-ui/src/workspace/access.rs`.

Begrenztes Lesen (`read_pane` mit `lines` und `since`):
1. `lines` von 1 bis 2000, `since` eine Marke aus einer früheren Antwort; Werte außerhalb und `since` bei `last_output` lehnt der Kern als ungültig ab, nach der Prüfung auf isolierte Panes (ein isoliertes Pane bleibt "kein solches Pane", auch bei falschen Werten).
2. Die Marke ist die erste Zeile des Bildschirms, nicht die Zeile des Cursors: Claude Code und andere Programme zeichnen Zeilen über dem Cursor neu. `since` liefert daher, was seither in den Verlauf gerollt ist, und den ganzen Bildschirm erneut; `lines` begrenzt das.
3. Die Marke trägt einen Zähler der Neunummerierung (Breitenänderung, gelöschter Verlauf, Reset): eine alte, fremde oder künftige Marke ergibt das Ganze mit `complete=false`, nie einen Fehler, der etwas über andere Panes sagt.
4. Private Schlüssel werden im Kern auf dem ganzen gehaltenen Text markiert und erst danach geschnitten; ein Ausschnitt, der in einem Block beginnt oder endet, zeigt den Hinweis statt der Zeilen. `hide_private_keys` im Tor bleibt die zweite Schicht und verbirgt bei mehreren Endzeilen ohne Anfang bis zur letzten. Auf dem alternativen Bildschirm gibt es keine Marke.

Zustand der Agenten in `list_panes` und `wait_for`:
5. `list_panes` nennt je Pane `agent` (Art, Zustand, worauf er wartet, Zahl der Unteragenten, ob aus Hooks), `tmux` und den Ordner nur über seine ID (`folder`); der Name des Ordners (Worte des Nutzers) steht nur in `list_folders`. Nie die Wörter der Oberfläche, kein Verzeichnis, kein Tool-Name. Neue Felder sind freiwillig, `PROTOCOL` bleibt 1.
6. Eine Regel (`mimir_core::access::told_agents`) für `read_inbox`, `list_panes` und `wait_for`: Ein Zustand aus den Hooks eines lokalen Panes wird gesagt (dem Pane bewiesen); einer aus einer Sitzungsdatei oder aus Hooks eines SSH-Hosts heißt `unknown`, wenn er vom Agenten eines isolierten Panes stammen könnte. `read_inbox` meldet dadurch ein Warten aus lokalen Hooks auch, wenn ein isolierter Agent im selben Verzeichnis arbeitet.
7. `wait_for` (Stufe 1): ohne `until` wartet es auf eine Änderung des Zustands (oder "kein Agent"); eine Änderung nur von `waits_for` oder der Zahl der Unteragenten zählt nicht. `timeout_ms` von 1 bis 240000; mehr oder 0 wird abgelehnt, nicht gekürzt, damit ein Client das Ende der Zeit nicht falsch liest. Die Grenze liegt unter der Geduld von `mimir mcp` (300 Sekunden je Aufruf); ein Client hat einen Aufruf zur Zeit, ein Warten hält seine anderen Aufrufe auf (so in SPEC und Beschreibung).
8. Höchstens 2 Wartende je Client (Rolle und Name) und 8 für alle zusammen. Das Warten folgt Ereignissen (`tokio::sync::watch`): Das Fenster meldet die Agenten, sobald sie sich ändern; Isolieren, Schließen und Ändern des Zugangs wecken ebenfalls. Ein Wächter gibt den Platz frei, auch wenn der Aufruf fallen gelassen wird. Isolieren oder Schließen während des Wartens beendet es wie für ein Pane, das es nicht gibt; die Schranke merkt sich die zuletzt geschlossenen Panes (höchstens 256), damit ein Warten, das beim Schließen beginnt, nicht bis zum Ende hängt.

Ablehnungen, Rückmeldungen und `current_access`:
9. Abgelehnt und keine Antwort in der Zeit bleiben ein Code `not_confirmed` mit einem Satz, Byte für Byte gleich: Ein Client erfährt nicht, ob der Nutzer da ist. Neuer Code `rate_limited` für die Grenze bei `open_link`/`open_reference` und bei `wait_for`; `busy` nur noch für echtes Versagen (Audit-Log, Fenster, Host). Die Stufe steht als freiwilliges Feld `level` nur bei `code: level`, die des Aufrufs selbst (4 bei Text mit Zeilenumbruch). `isolated` wird weiter nie gesendet; ein isoliertes und ein fehlendes Pane bekommen dieselben Bytes.
10. `done` trägt `changed` mit festen Wörtern und Zahlen (26 Arten), vom Fenster gemeldet; der Kern gibt es nur weiter, wenn es zum Aufruf passt (Art, Pane, Ordner-ID, Taste, Größe), sonst `done` ohne `changed` (keine Ablehnung, die Aktion ist ja geschehen). Ordner nur über die ID, nie mit Namen; `link_opened` ohne Host. `nothing` nur für Werkzeuge, die anordnen; schreiben, ausführen und schließen melden nie `nothing`.
11. `current_access` (Stufe 1) sagt die Stufen und je Werkzeug Stufe, `allowed` und `asks`, in der einfachen Form (`write_text` ohne Umbruch, `send_key` mit einer Taste, die nur bewegt); Regeln, Erlaubnisse für ein Pane und Entwicklermodus nicht, denn kein Werkzeug liest Regeln. Protokoll bleibt Version 1.

## Hooks über SSH, Paket C: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Hooks als erste Quelle" und "Hooks über SSH"; `crates/mimir-core/src/agent.rs` (`asked_round`, `with_hook_state`), `core.rs` (`agent_root`, `agents_found`), `hooks.rs` (`keep_while_told`, `told_agent`), `crates/mimir-ui/src/agent_panel.rs`, `workspace/agent.rs`.

1. **Ursache des vergessenen Zustands:** Die Runde ließ jeden Host, der zu langsam war oder scheiterte, still mit allen Panes weg, und der Kern hielt danach nur die Hook-Zustände der Panes, in denen die Runde Claude Code gefunden hatte. Ein langsamer Host (auf dem Pi auch ein langsames lokales `ps`) löschte so einen Zustand, den nur ein neues Ereignis zurückbrachte. Jetzt nennt die Runde die Panes, deren Host nicht geantwortet hat; nur eine Antwort nimmt einen Hook-Zustand weg, nie ihr Fehlen.
2. **Die Regel:** Ein Hook-Zustand gilt bis zu einem neueren Ereignis, `SessionEnd`, einer Runde, in der der Host geantwortet und kein Claude Code gefunden hat (Agent oder Programm des Panes beendet), einem Host, der "nicht verbunden" sagt, oder dem Schließen des Panes. "Nicht verbunden" gilt als Antwort, weil die Verbindung des Panes damit zu Ende ist. Ein Pane, das die Runde nicht fragt, behält nichts: lokal heißt das, sein Programm ist beendet; auf einem Host ohne "Agenten auf diesem Host suchen" wurde der Zustand schon vorher mit jeder Runde verworfen, die Hooks eines Hosts zeigen sich also nur mit diesem Schalter (unverändert). Eine Runde, deren Aufgabe stirbt, ändert an den Hook-Zuständen nichts.
3. **Kein Flackern:** Für ein Pane eines Hosts, der nicht antwortet, listet der Kern den Agenten aus der letzten Antwort weiter, mit Zustand, Wartegrund und Unteragenten aus den Hooks, `from_hooks` an, ein laufendes Tool nur aus den Hooks (über SSH also keines, bis der Host wieder antwortet). Ohne Hook-Zustand bleibt es bei der alten Regel: Das Pane fehlt.
4. **Ursache der fehlenden Panel-Antwort:** Agent-Panel und Remote fragten auf einem Host nur die tmux-Sitzung; die Runde fand eine Shell ohne Sitzung über ihre Kennung erst, nachdem Hooks gesprochen hatten. Ein SSH-Pane ohne tmux hatte daher nie eine Panel-Antwort und ohne Hooks nie einen Agenten. Jetzt gibt es eine Stelle (`agent_root`) für jede Frage, was in einem Pane läuft; auf einem Host immer Sitzung oder Kennung.
5. **Kosten:** Auf einem Host mit "Agenten auf diesem Host suchen" sucht jede Runde (alle zwei Sekunden) für jedes Pane ohne tmux die Shell mit seiner Kennung: ein Aufruf mehr über den Seitenkanal je Pane, auch ohne Hooks und auch ohne Agent. Das ist der Preis dafür, den Agenten zu finden, ohne dass zuerst ein Hook spricht.
6. **Zustand im Panel:** Der Kern setzt den Zustand der Hooks in die Antwort an das Agent-Panel (statt dem der Sitzungsdatei). (Nachgetragen nach dem Lauf von `e2e/ssh-hooks.sh`:) Das reichte nicht: Über SSH stand im Kopf weiter "unbekannt", weil die Antwort "unverändert" lautet, solange die Sitzungsdatei gleich bleibt, und eine Datei ohne lesbaren Zustand nichts ändert. Jetzt bekommt der Kopf den Zustand der Hooks mit jeder Runde aus derselben Antwort wie Sidebar und Übersicht (`AgentPanel::set_told`, zusammen mit Wartegrund und Unteragenten) und nimmt ihn vor dem der Datei; Test `the_head_takes_the_state_the_hooks_told_before_that_of_the_file`.
7. **Was ohne tmux weiter nicht geht:** Eine Shell ohne Kennung (der Zufallsgenerator des Systems fehlte beim Öffnen) ist nicht zu finden; das Panel sagt dann "Mimir kann nicht sagen, was in diesem Pane läuft". Die Suche nach der Kennung (`marked_shell`) meldet über SSH jeden Fehler außer "nicht verbunden" als "keine Shell"; scheitert sie einmal, ohne zu langsam zu sein, gilt das als Antwort, und der Hook-Zustand des Panes geht bis zum nächsten Ereignis verloren. Ohne Sitzungs-ID liest das Panel über SSH weiter die neueste Sitzungsdatei des Verzeichnisses.

## Hooks über SSH, Paket D: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Hooks über SSH"; `crates/mimir-core/src/remote_hooks.rs`, `ssh.rs`, `core.rs` (`ListHostHooks`, `HookServing`); `crates/mimir-proto/src/lib.rs` (`HostHooksProblem::SocketGone`); `crates/mimir-ui/src/hooks_page/host.rs`, `sidebar.rs`, `overview_page.rs`, `workspace/host_hooks.rs`.

1. **Zwei Geräte, ein Profil, ein Host.** Bisher ein Socket je Profil: Wer zuletzt verband, entfernte den Socket des anderen, und das andere Mimir bekam still keine Ereignisse mehr. Abgewogen: (a) ein gemeinsamer Socket, den das zuletzt verbindende Gerät übernimmt und das andere meldet: Die Ereignisse der Panes des ersten Geräts gingen weiter an das zweite, das sie nicht kennt und verwirft; das erste bliebe blind, nur nicht mehr still. (b) vor dem Entfernen prüfen, ob an dem Socket jemand lauscht, und dann nicht entfernen: Dann bekäme das zweite Gerät keinen Socket; und ob ein Socket "lebt", sagt nur ein Verbindungsversuch, der ein Ereignis an das andere Gerät schicken würde. (c) ein Socket je Profil und Gerät. Gewählt: (c), `hook-<die ersten 16 Zeichen der Profil-ID>-<die ersten 16 Hex-Ziffern der Geräte-ID>.sock`. (Nachgetragen nach dem Lauf von `e2e/ssh-hooks.sh`: Mit der ganzen Profil-ID war der Pfad unter einem Home von mehr als 30 Bytes zu lang für einen Unix-Socket; der Lauf zeigte "Hooks an, keine Ereignisse". Jetzt passt ein Home bis 46 Bytes.) Damit gehen die Ereignisse eines Panes an das Mimir, das es geöffnet hat (sein `MIMIR_HOOK_SOCKET`), eine tmux-Sitzung findet nach einem neuen Verbinden vom selben Gerät denselben Pfad, und kein Mimir entfernt je den Socket eines anderen Geräts. Ohne Geräte-ID (keine Daten) wird nichts weitergeleitet ("kein Socket für Hooks"). 16 Ziffern (64 Bit) unterscheiden die Geräte eines Nutzers und halten den Pfad unter 100 Bytes bei einem Home-Verzeichnis bis etwa 30 Zeichen; ein längeres meldet die Seite Hooks als Grund. "Entfernen" nimmt den Socket dieses Geräts, einen Socket des früheren Namens `hook-<Profil-ID>.sock` und das Verzeichnis nur, wenn danach nichts mehr darin liegt; der Plan sagt das, statt zu behaupten, das Verzeichnis gehe. Ein Pane einer tmux-Sitzung, die ein anderes Gerät angelegt hat, behält dessen Socket: Seine Ereignisse gehen dorthin, und dieses Fenster zeigt den Agenten mit der Quelle "Sitzungsdatei". Ungelöst: Ein Socket eines Geräts, das nie wieder verbindet, bleibt auf dem Host liegen, bis ein "Entfernen" das Verzeichnis leer findet oder der Nutzer ihn löscht (er ist 0600 und führt nirgendwohin).
2. **Drei Wörter für den Zustand.** Sidebar und Übersicht sagten "Hooks aus" auch für einen Host mit eingeschaltetem Schalter, dessen Weiterleitung gescheitert war: falsch, denn der Nutzer hat sie eingeschaltet. Jetzt "Hooks an" (Ereignisse kommen an), "Hooks an, keine Ereignisse" (Schalter an, nichts kommt an) und "Hooks aus" (Schalter aus). Den Grund nennt nur die Seite Hooks, in einem Satz mit dem Rückfall: "Hooks an, aber keine Ereignisse: <Grund>. Bis dahin liest Mimir die Sitzungsdateien der Agenten." Ein Grund mehr für den Satz: ohne Verbindung "keine Verbindung zum Host". Dieser Rechner hat keinen Schalter und bleibt bei zwei Wörtern.
3. **Kein neuer Versuch auf derselben Verbindung, und die Prüfung des Sockets.** Jeder Fehler endet in einem Zustand des Hosts, nicht in einer Schleife: Auf einer Verbindung bittet Mimir den Master genau einmal um die Weiterleitung (gezählt im Test mit einem `ssh`, das jeden Aufruf mitschreibt); ein erneuter Versuch kommt erst mit einer neuen Verbindung (neuer Master, an der Prozessnummer erkannt). Neu ist die Frage, ob der weitergeleitete Socket noch da ist: Fragt das Fenster nach den Hooks und steht die Weiterleitung, prüft Mimir über den Seitenkanal, ob an ihrem Pfad noch ein Socket liegt, bei der ersten Frage nach dem Weiterleiten und danach höchstens alle 30 Sekunden je Host (`SOCKET_CHECK_INTERVAL`). Das Fenster fragt mit jeder Runde der Agenten; ein Befehl je halbe Minute ist billig, und bis zur Entdeckung stehen die Sitzungsdateien ein. Die Frist ist im Code fest; der Test prüft die Regel als Einheit mit eingesetzter Zeit, und der Test über SSH nutzt die erste Frage nach dem Weiterleiten, statt 30 Sekunden zu warten. Ist der Socket weg: neuer Grund `socket_gone`, die Weiterleitung wird aufgehoben, auf dieser Verbindung nicht wieder versucht. Nur ein klares "kein Socket" zählt; eine ausbleibende Antwort ändert nichts. Die Prüfung wartet nicht auf ein laufendes Einrichten oder Beenden der Weiterleitung, sie fällt dann aus.
4. **Kein anderer Sender als perl und python3.** Was ein gewöhnlicher Host sonst sicher hat, kann nicht verlässlich in einen Unix-Socket schreiben: `sh` und `bash` nicht (`/dev/tcp` von bash ist nur TCP); `nc -U` gibt es nur in manchen Varianten von netcat, mit verschiedenen Schaltern für Ende und Zeitlimit, also ohne Gewähr, dass der Befehl immer binnen zwei Sekunden mit 0 endet; busybox `nc` kennt `-U` nicht; `socat` ist selten installiert; `curl --unix-socket` spricht HTTP und bräuchte in Mimir einen zweiten Leser. Mimir installiert nichts auf dem Host. Ohne Sender bleiben die Hooks dort aus; die Seite Hooks sagt das, dass Mimir nichts installiert und stattdessen die Sitzungsdateien der Agenten liest (dafür muss "Auf diesem Host nach Coding-Agenten suchen" an sein).
5. **Offen:** kein Knopf "auf dieser Verbindung noch einmal versuchen" (heute heißt das: trennen und neu verbinden); eine gescheiterte Weiterleitung, deren Ursache der Nutzer behoben hat, bleibt bis dahin gescheitert. Ob `ssh -O forward` bei `AllowStreamLocalForwarding no` mit einem Fehler endet, prüft der Test gegen den `sshd` dieses Rechners (OpenSSH aus Debian 12); andere Versionen sind nicht geprüft.

## Hooks über SSH von Ende zu Ende: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md` ("Aufbau der Seiten", "Übersicht der Terminals und der Agenten", "Automatisches Testen"); `crates/mimir-ui/src/page.rs`, `overview_page.rs`, `agent_panel.rs`, `test_interface.rs`, `workspace/shown.rs`, `hooks_page.rs`, `workspace/host_hooks.rs`, `main.rs`; `crates/mimir-proto/src/lib.rs`; `e2e/ssh-hooks.sh`.

1. Kopfzeile einer Seite (Paket A und B, Punkt 8, "Gelassen"): Der Name der Seite wird nie gekürzt. Statt die Knöpfe kleiner zu machen oder abzuschneiden, bricht die Kopfzeile um: Knöpfe ohne Platz gehen in eine zweite Zeile, rechtsbündig. Gilt für alle Seiten mit `page::band`; nur der Agent im Agent-Panel (Daten, kein Seitenname) kürzt sich weiter (`page::band_label`). Die Haarlinie unter der Kopfzeile nimmt keinen Platz mehr ein, damit eine einzeilige Kopfzeile genau `BAND_HEIGHT` hoch bleibt. Deutsche Übersicht bei 640 Pixeln mit Sidebar: "Zurück zu den Panes" steht dort in der zweiten Zeile.
2. Getestet wird die deutsche Länge ohne Umschalten der Sprache: ein Nachbau der Kopfzeile aus denselben Bausteinen mit den Wörtern beider Übersetzungsdateien (`crates/mimir-ui/tests/page.rs`), bei 640 minus Sidebar und Schriftgröße 14 und 20; die echte Übersicht dazu auf Englisch mit der Breite der längsten Übersetzung ihres Namens.
3. Spalte Quelle der Agenten: Sie fällt jetzt zuletzt weg statt zuerst (Reihenfolge: Nummer, Pane, Zustand, wartet auf, Quelle, Projekt, läuft, Unteragenten). Bei 1200 Pixeln mit Sidebar (186 Pixel) fehlt nur die Spalte Unteragenten; "wartet auf" nennt sie, wenn der Agent auf sie wartet. Die Spalte ist 13 statt 12 Zeichen breit, weil "Sitzungsdatei" vorher abgeschnitten wurde.
4. Testschnittstelle: `panes_shown` sagt nur feste Wörter und Zahlen; isolierte Panes fehlen im Fenster und noch einmal am Tor in `main.rs`. Das Kennzeichen der Hooks leitet das Fenster aus der Liste des Kerns ab (`on` wenn `active`, sonst `off`, ohne Eintrag `none`). Seit dem Zusammenführen liefert es alle drei Zustände wie Sidebar und Übersicht (`HooksTag::of`): `on`, `no_events`, `off`, ohne Eintrag `none`.
5. Nur für Tests: `show_page`, `open_profile_pane` und `answer_hooks_offer`, weil es für die Übersicht und die Seite Hooks keine Taste gibt, das Verbinden eines Profils über die Sidebar im Testlauf nicht sicher mit Tasten zu treffen ist und die Zeile des Angebots nur Knöpfe für den Zeiger hat, deren Lage die Testschnittstelle nicht kennt. Sie rufen, was der Weg des Nutzers ruft. Das Ja zum Plan gibt das Skript nur mit echten Tasten (Tab bis `host_confirm`, Enter); dafür sagt `panes_shown` auf der Seite Hooks, welche Art Bedienelement die Tastatur hat. Offen: eine Tastenbedienung für die Zeile des Angebots im Pane (heute nur Zeiger).
6. `e2e/ssh-hooks.sh` setzt statt eines `ssh`-Wrappers im PATH den vorhandenen Schalter `--test-ssh-config`: Geprüft in `crates/mimir-core/src/ssh.rs`, jeder Aufruf nimmt `SshClient.program` ("ssh" aus dem PATH) und gibt mit einer Konfiguration `-F` mit, auch der Weg über einen Sprung-Host. Mit `-F` liest OpenSSH `~/.ssh/config` nicht (dass es dann auch `~/.ssh` nicht anlegt, steht so in `ssh.c` von OpenSSH, ist hier aber nicht nachgeprüft); Known-Hosts, Schlüssel und Agent stehen in der Konfiguration des Tests, und mit `StrictHostKeyChecking yes` und bekanntem Host-Schlüssel wird keine Known-Hosts-Datei geschrieben.
7. Unix-Sockets fassen nur kurze Pfade (Verbindung höchstens 90, Hooks-Socket auf dem Host höchstens 100 Bytes). Das Skript arbeitet deshalb unter dem kurzen Verweis `target/esh` auf sein Arbeitsverzeichnis, mit Läufen `xn`, `xt`, `wn`, `wt`, und bricht mit einer Meldung ab, wenn der Pfad zu lang wird. Es legt den Verweis nur an, wenn dort nichts ist, und fasst einen fremden nicht an.
8. Sprache je Lauf: ohne tmux Deutsch, mit tmux Englisch, damit jede Sprache mit beiden Bildbreiten fotografiert wird, ohne jeden Lauf doppelt zu machen.
9. Gelaufen am 21. Dezember 2026 in der Hauptkopie: `e2e/ssh-hooks.sh all` (X11 und Wayland, je ohne und mit tmux) mit 108 von 108 Prüfungen bestanden. Die ersten Läufe fanden zwei Fehler, beide behoben: (a) Mit der ganzen Profil-ID im Namen war der Socket-Pfad unter dem Home des Testhosts zu lang, die Weiterleitung scheiterte mit "Pfad taugt nicht", und Sidebar und Übersicht sagten richtig "Hooks an, keine Ereignisse" (Socket-Name jetzt kürzer, siehe Paket D, Punkt 1). (b) Der Kopf des Agent-Panels sagte über SSH "unbekannt", während Sidebar und Übersicht den Zustand der Hooks zeigten (Paket C, Punkt 6). Angesehen: die Bilder beider Sprachen in beiden Breiten. Gefunden und behoben: Auf der Seite Hooks lief bei 640 Pixeln der Matcher der Einträge eines Hosts (`permission_prompt`) und das Wort "fehlt" über den Rand; die Zeile bricht jetzt unter dem Ereignis um (Test `the_entries_of_a_host_stay_whole_in_a_narrow_window`). Gelassen: In der Übersicht bei 640 Pixeln kürzt sich der Name des Panes stark ("main…"), weil Zustand und "wartet auf" ihre feste Breite behalten (wie in der Spezifikation).

## Ziehen in der Sidebar: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Sidebar", Absatz "Ziehen" unter "Ordner"; `crates/mimir-ui/src/sidebar.rs` (`RowDrag`, `drop_at`, `drop_marks`, `pointer_listener`), `workspace.rs` (`place_folder`, Esc in `cancel_on_escape`), `test_interface.rs` (`sidebar_rows`); `crates/mimir-proto/src/lib.rs` (`UiRequest::SidebarRows`); `e2e/sidebar-folders.sh`

1. **Es fehlte, kaputt war nichts.** Die Meldung des Eigentümers ("ich kann leider keine Terminals in der Sidebar per Drag and Drop in Ordner verteilen") traf eine Lücke: Die Sidebar hatte nur Klicks, Panes kamen nur über das Menü der Zeile (Rechtsklick, Shift+F10) und über Werkzeuge in Ordner, und die Spezifikation sagte "Ziehen von Ordnern ist nicht gebaut".
2. **Gelesen wird gegen das gezeichnete Bild.** Wohin ein Zeiger zieht, liest die Sidebar aus den Zeilen, die das letzte Bild gezeichnet hat, und aus deren Lage, die die Liste im selben Bild festgehalten hat (Scroll-Handle). Das Ziehen ändert am Aufbau der Liste nichts: Marken liegen über den Zeilen, der Schatten über dem Fenster, die gezogene Zeile wird nur blass. Deshalb treffen auch viele Bewegungen zwischen zwei Bildern das Ziel unter dem Zeiger (Lehre aus der Kante der Sidebar). Ändert sich die Liste während des Ziehens von außen (ein neues Pane), gilt das neue Bild, sobald es gezeichnet ist; das Ziel ist immer eine ID (Pane, Ordner), und die Fensterseite prüft beim Ablegen, ob es sie noch gibt.
3. **Klick auf einer Ordner-Kopfzeile erst beim Loslassen.** Zuklappen und das Feld zum Umbenennen wirkten bisher beim Drücken. Damit ein Ziehen an Kopfzeile und Namen beginnen kann, wirken sie jetzt beim Loslassen ohne Bewegung, wie beim Namen in der Kopfzeile eines Panes. Eine Pane-Zeile gibt dem Pane die Tastatur weiter beim Drücken; auch ein Ziehen holt also das Pane nach vorn, wie beim Ziehen an der Kopfzeile eines Panes. Während ein Ordner umbenannt wird, ist seine Kopfzeile das Feld und zieht nicht.
4. **Keine eigene Reihenfolge innerhalb eines Ordners.** Abgewogen: Eine Reihenfolge der Panes im Ordner bräuchte ein neues Feld im Eintrag `pane_folder` (ältere Einträge blieben lesbar, aber ein älteres Mimir läse neue Einträge wegen `deny_unknown_fields` nicht mehr), eine Reihenfolge auch für Panes ohne gehaltene Sitzung, und ein Werkzeug mit Stufe (ein zweites Pane in `move_to_folder`, dessen Isolation das Tor ebenfalls prüfen müsste). Das ist kein kleiner Schritt, und die Meldung des Eigentümers betraf das Verteilen in Ordner. Entscheidung: Panes im Ordner stehen nach ihrer Nummer, wie bisher; Ziehen zwischen zwei Zeilen eines Ordners legt das Pane nur in diesen Ordner. Offen, falls der Eigentümer es will.
5. **Werkzeuge.** Ein Pane ziehen ist `move_to_folder`, einen Ordner ziehen ist `move_folder`, über mehrere Plätze eine Folge davon; deshalb kein neues Werkzeug. Die Fensterseite hat dafür `place_folder` (ein Platz, eine Schreibrunde in den Speicher), und `move_folder` geht jetzt durch dieselbe Funktion. Isolierte Panes darf der Nutzer ziehen; `list_folders` nennt sie weiter nicht, `move_to_folder` lehnt sie weiter ab.
6. **Tastatur.** Das Menü (Shift+F10) bleibt der Weg für Panes. Für Ordner neu: Alt+Pfeil hoch und runter auf der Kopfzeile, ein Platz je Druck (in der Liste der Tastenkürzel). Für Panes gibt es kein Alt+Pfeil, weil es im Ordner keine Reihenfolge gibt (Punkt 4).
7. **Esc.** Während eine Pane-Zeile gezogen wird, hat das Pane die Tastatur. Die Arbeitsfläche nimmt Esc vor dem Pane und gibt das Ziehen auf; das Programm im Pane bekommt kein Esc. Hat die Sidebar die Tastatur (Ordner gezogen), nimmt sie Esc selbst.
8. **Ungetestet:** das Ziehen in einer gescrollten Liste und bei anderer Textgröße (die Rechnung nimmt die Verschiebung der Liste aus demselben Bild, getestet ist nur die ungescrollte Liste bei Standardgröße); der Schatten am Rand des Fensters (`anchored` weicht aus, nicht angesehen); das Ziehen über SSH-Panes ist dieselbe Zeile wie lokal, aber nicht eigens getestet. Der Gesamttest `e2e/sidebar-folders.sh` ist geschrieben, aber noch nicht gelaufen.
- Gelaufen am 21. Dezember 2026 in der Hauptkopie: `e2e/sidebar-folders.sh` unter X11 und Wayland, je 10 von 10 Prüfungen; das Bild mitten im Ziehen (`target/e2e-sidebar-folders/x11/drag-into.png`) zeigt den Ordner verschleiert, die gezogene Zeile blass und den Geist am Zeiger. Unter Wayland setzt das Skript jetzt wie `e2e/run.sh` eine Fensterregel von labwc (Fenster bei 0,0), sonst trafen die Klicks daneben.

## Namen beim Anlegen und Pane-Nummern über einen Neustart: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md` ("Panes", Name und Nummer; "Werkzeug für Pane-Namen"; "Werkzeuge für SSH"; `list_panes`); `crates/mimir-proto/src/control.rs`; `crates/mimir-core/src/access.rs`, `audit.rs`, `mcp.rs`, `guide.md`, `pane_numbers.rs`, `core.rs`; `crates/mimir-ui/src/workspace/access.rs`, `audit_page.rs`, `settings_page.rs`, `main.rs`, beide Übersetzungsdateien. Geschrieben, nicht gebaut und nicht getestet: Bauen und Tests laufen danach in der Hauptkopie.

1. **Name beim Öffnen auf einem Host.** Vorgabe des Eigentümers: "Die KI darf die Pane nur umbenennen mit Bestätigung und bei Erstellung der Pane." `connect_profile` und `open_host_session` nehmen wie `open_pane` ein freiwilliges `name`, mit derselben Regel (`pane_name`: Steuer- und unsichtbare Zeichen fallen weg, mehr als 64 Zeichen werden vor jeder Frage als `invalid` abgelehnt). Keine zweite Frage: Die Frage, die diese Werkzeuge ohnehin jedes Mal stellen, nennt den bereinigten Namen als Daten. Wire-Format: Feld fehlt ohne Namen, `PROTOCOL` bleibt 1.
2. **Entwicklermodus, Schalter SSH.** Lässt er die beiden Werkzeuge ohne Frage durch, gilt das auch für ihren Namen: Es ist ein Name beim Anlegen, den die Vorgabe ohne Bestätigung erlaubt (wie bei `open_pane`).
3. **Sitzung mit Namen.** Trägt die Sitzung, die `open_host_session` öffnet, schon einen Namen aus einem früheren Lauf, behält das Pane ihn, und der Name des Clients wird nicht gesetzt. Abgewogen: den neuen Namen nach der Frage setzen. Verworfen, weil das ein Umbenennen ist und der Entwicklermodus die Frage überspringen kann; so bleibt Umbenennen allein bei `name_pane`, das immer fragt. Die Frage sagt, dass die Sitzung ihren Namen behält.
4. **Audit-Log.** Wie bei `name_pane` steht der Name nicht im Log. Neu ist das Kennzeichen `"named":true` bei `open_pane`, `connect_profile` und `open_host_session`, wenn das neue Pane einen Namen bekommt (nach dem Bereinigen; ein zu langer, abgelehnter Name zählt nicht). Schreiben und Lesen nehmen es nur bei diesen drei Werkzeugen und nur für die Rollen der KI-Clients an; sonst ist die Zeile beschädigt. Die Seite "Log" hängt "(mit Namen für das neue Pane)" an das Werkzeug. Damit zeigt das Log auch für `open_pane` mit Namen, was vorher nicht zu sehen war.
5. **Anleitung für Agenten:** zwei Zeilen mehr (Name beim Anlegen für drei Werkzeuge; Pane-Nummern), die Grenze im Test steigt von 61 auf 63 Zeilen.
6. **Pane-Nummern nie zweimal.** Entscheidung des Leiters (Sicherheit und Stabilität zuerst): Eine Nummer wird auf diesem Gerät nie zweimal vergeben. Der Kern hält die höchste vergebene Nummer als einen Eintrag der Art `pane_number` (`{"highest": n}`, zufällige ID, Änderungszeit, Gerät) und beginnt jeden Lauf darüber. Der Eintrag ist Zustand dieses Geräts, nicht zum Abgleichen; Einträge anderer Geräte zählen nicht. Ohne Datenverzeichnis zählt der Kern wie bisher ab 1, die bestehenden Tests bleiben gültig.
7. **Wann geschrieben wird:** vor dem Vergeben, bei jedem neuen Pane (Lesen, dann Schreiben des Höheren aus Gespeichertem und Neuem, damit ein zweites Fenster desselben Geräts den Stand nicht senkt; zwei Fenster, die im selben Augenblick schreiben, können sich noch überholen).
8. **Fehlerfall, abweichend vom Vorschlag "gespeicherter Wert + 1000".** Ein fester Abstand schützt nur, solange nach dem letzten gelungenen Schreiben weniger als 1000 Panes geöffnet wurden, und der nächste Lauf kann nicht erkennen, ob ein Schreiben misslang. Stattdessen: Misslingt das Schreiben oder ist der Stand nicht lesbar (beschädigte Datei der Art, Löschvermerk dieses Geräts, Datenverzeichnis nicht zu öffnen oder zu lesen), bekommt das Pane die Millisekunden seit 1970 als Nummer (mindestens die nächste gezählte) und Mimir zählt von dort weiter. Das Pane öffnet in jedem Fall. Ein späterer Lauf, der nur den alten Stand liest, beginnt weit darunter und trifft diese Nummern nicht. Restrisiko: Eine Uhr, die zwischen zwei solchen Läufen weit zurückgestellt wurde.
9. **Offen:** Eine beschädigte Datei der Art bleibt liegen; solange sie da ist, beginnt jeder Lauf bei der Uhr. Keine Seite nennt sie bisher eigens; die Seite Einstellungen nennt den Ort der Einträge (neu: "Pane-Nummern").
10. **Sichtbare Nummern.** Sidebar-Ziffern, Strg+Shift+1 bis 9 und die Desktop-Meldung zählen nach der Stelle in der Sidebar (geprüft in `workspace.rs`: `digit` aus dem Index, `desktop_notice` aus `panes_in_order`), nicht nach der Nummer des Kerns; große Nummern ändern dort nichts. Rückfragen, Meldungszeile, Seite "Log" und Seite "KI" nennen die Nummer des Kerns als Text; die Spalte Pane der Seite "Log" ist 8 Zeichen breit: Nummern bis 999 passen, eine Nummer aus der Uhr (13 Ziffern) passt nicht hinein, so wenig wie heute ein langer Profilname. Wie das aussieht, ist nicht angesehen.
11. **Eine alte Nummer** bekommt am Tor dieselbe Antwort wie ein Pane, das es nicht gibt, und damit wie ein isoliertes (bestehende Regel, Test `a_number_from_before_a_restart_is_refused_like_an_isolated_pane`). `list_panes` (Beschreibung und Notiz) und die Anleitung sagen, dass eine Nummer aus der Zeit vor einem Neustart kein Pane nennt.

## Fehlertexte beim Verbinden: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "SSH und Persistenz", "Wenn die Verbindung nicht zustande kommt"; `crates/mimir-core/src/connect_failure.rs`, `core.rs` (`run_stages`), `pane.rs`; `crates/mimir-proto/src/ssh.rs` (`ConnectFailure`); `crates/mimir-ui/src/connect_failure.rs`, `workspace.rs`.

1. **Woher "vor der Anmeldung".** Frage: Wie weiß der Kern, welche Ausgabe vor der Anmeldung kam? Entscheidung: über den Aufbau, nicht über den Text. Der erste Schritt eines Panes ist `ssh -N` (kein Programm auf dem Host); er endet mit 0, sobald die Anmeldung gelungen ist, und nur ein Schritt, der anders endet, wird gelesen. Die Ausgabe des zweiten Schritts (Sitzung, Shell) erreicht die Erkennung nie. Server-Text vor der Anmeldung (`Banner`) bleibt möglich; deshalb entscheidet die letzte Zeile, die nach einem Begrüßungstext immer von `ssh` selbst kommt. Restrisiko: Ein Begrüßungstext kann die Hinweiszeilen davor nachahmen (`Load key …`, `signing failed for …-SK`); dann wählt Mimir einen anderen seiner festen Texte, nie fremde Worte und nie einen Fingerabdruck (der zählt nur, wenn die letzte Zeile `Host key verification failed.` ist, und dann hat der Host keinen Begrüßungstext schicken können).
2. **Kein Knopf zum Kopieren von `ssh-keygen -R`.** Abgewogen: den genauen Befehl in die Zwischenablage legen (nie ausführen). Verworfen (Sicherheit zuerst): Der übliche Weg in einen Angriff ist, die Warnung mit einem schnellen "Eintrag löschen, neu verbinden" wegzuklicken; ein fertiger Befehl macht genau das leichter, bevor geprüft wurde. Der Text nennt `ssh-keygen -R` und sagt, dass erst nach dem Vergleich über einen anderen Weg; beim nächsten Verbinden zeigt `ssh` den Fingerabdruck ohnehin noch einmal. Ablehnen bleibt die einzige eingebaute Handlung.
3. **Fingerabdruck nur in genauer Form.** `SHA256:` und genau 43 Zeichen aus `A–Z a–z 0–9 + /`, ohne `=`, als ganzes Wort; aus dem letzten Block "REMOTE HOST IDENTIFICATION HAS CHANGED". Alles andere: kein Fingerabdruck. Der Typ `HostKeyFingerprint` prüft das auch beim Lesen aus JSON.
4. **Anmeldearten.** Die Liste in "Permission denied (…)" schickt der Host (es sind die Arten, mit denen es weitergehen könnte, nicht die versuchten). Mimir sagt deshalb "erlaubt sind dort", nennt nur fünf bekannte Arten in eigenen Worten und lässt unbekannte weg.
5. **Kein Agent, Agent ohne Schlüssel.** OpenSSH sagt in beiden Fällen nichts Eigenes (nur auf Debug-Stufe). Mimir sieht nur nach, ob `SSH_AUTH_SOCK` gesetzt ist und auf einen Socket zeigt, ohne Verbindung. Den Agenten nach seinen Schlüsseln zu fragen (wie `ssh-add -l`) wäre eine neue Verbindung, die nach der Leitlinie "Transparent" im Programm stehen müsste; abgelehnt. Der Text bei abgelehnter Anmeldung über den Agenten nennt `ssh-add -l`. Offen: ob der Nutzer das Nachfragen beim Agenten will (dann mit Eintrag auf der Seite, die die Verbindungen nennt). Grenze: Nennt die SSH-Konfiguration des Nutzers einen anderen Agenten (`IdentityAgent`), sieht Mimir das nicht; der Text sagt deshalb "über SSH_AUTH_SOCK" und nennt `IdentityAgent` als Möglichkeit.
6. **"Hardware-Schlüssel braucht den Agenten".** In der Go-Version konnte die eingebaute Bibliothek keinen FIDO-Schlüssel; im Neubau kann `ssh` das selbst. Gebaut: erkannt wird ein Hardware-Schlüssel, der nicht unterschreibt oder nicht gefunden wird; der Text sagt, dass ein Schlüssel, der nur im Agenten liegt (`ssh-add -K`), die Anmeldung über den Agenten braucht. Die genauen Worte von `ssh` dafür sind aus dem Quelltext von OpenSSH 9 übernommen und nicht an einem echten Schlüssel geprüft.
7. **Fehler am Jump Host** gelten als "Sonst": Die letzte Zeile schreibt dann das `ssh` zum Ziel ("Connection closed by UNKNOWN port 65535"), und welcher der beiden Hosts gemeint ist, lässt sich nicht sicher sagen. Offen.
8. **Steuerschnittstelle.** Abgewogen: die Fehlerart (feste Wörter) in `list_panes` nennen. Verworfen: Es gibt kein Werkzeug, das damit etwas auslösen könnte, und jedes neue Feld wäre bei isolierten Panes zu verbergen. Mimirs Text steht nicht im Terminal-Gitter, also liefert `read_pane` dasselbe wie vorher. Das neue Ereignis `PaneUnreached` geht nur an das Fenster.
9. **Sidebar und Kopfzeile** sagen weiter "beendet mit 255"; der Text steht nur in der Zeile im Pane.
10. **Offen, Sicherheit:** Steht in der `~/.ssh/config` des Nutzers `StrictHostKeyChecking no`, meldet `ssh` einen geänderten Host-Schlüssel nur als Warnung und meldet sich trotzdem an (ohne Passwort). Dann endet der erste Schritt mit 0 oder mit "Permission denied", und Mimir sagt nichts über den Schlüssel. Ob Mimir `StrictHostKeyChecking` für seine Verbindungen selbst festlegt (etwa `ask`), ist eine eigene Entscheidung über die Konfiguration des Nutzers; nicht gebaut.
11. **Nicht gelaufen:** Geschrieben ohne `cargo` (Vorgabe für diesen Schreiber); Bauen, Tests, `clippy` und ein Blick ins gebaute Programm stehen aus.

## Fragen an den Nutzer laufen nie ungesehen ab: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Rückbestätigung" ("Keine Frage läuft ungesehen ab"); `crates/mimir-core/src/access.rs` (`Shown`, `QUEUE_PATIENCE`, `Executor::ask_user`, `Gate::ask_user`, `Unanswered`), `mcp.rs` (`Connection::cutter`, `Requests`); `crates/mimir-ui/src/access.rs`, `workspace/access.rs`, `desktop_notice.rs`, `audit_page.rs`, `ai_page.rs`.

1. **Ursache (im gebauten Programm mit einem echten MCP-Client nachgewiesen):** Die Leiste zeigt nur die vorderste Frage; weitere stehen nur als "· 1 weitere warten" in ihrem Text. Die 120 Sekunden jeder Frage liefen ab ihrem Aufruf, nicht ab dem Moment, in dem sie zu sehen war. Fragt Client A (`name_pane`) und eine Sekunde später Client B (`send_enter`) und antwortet niemand, zeigt die Leiste nur A, und nach 120 Sekunden enden beide mit `not_confirmed`: B war nie zu sehen. Dazu lenkte nichts den Blick auf eine Frage: keine Desktop-Meldung, kein Hinweis am Fenster, nur die Leiste unten. `mimir mcp` beantwortet die Anfragen eines Clients nacheinander; ein Aufruf, der auf eine Frage wartet, hält dessen weitere Aufrufe auf, und eine Rücknahme (`notifications/cancelled`) erreichte einen laufenden Aufruf nicht. Ein Client, der geht, nahm seine Frage dagegen schon mit (geht).
2. **Eine Frage nach der anderen, nicht alle auf einmal.** Abgewogen: (a) alle wartenden Fragen zugleich in der Leiste, jede mit eigenen Knöpfen; (b) weiter eine Frage vorn, deren Zeit erst läuft, wenn sie zu sehen ist. Gewählt: (b). Bei (a) gälten Strg+Shift+Y und Strg+Shift+N nur für eine der sichtbaren Fragen, ein Klick auf "Erlauben" träfe leicht die falsche, und die Leiste (höchstens neun Zehntel des Fensters, die ganze Frage lesbar) müsste mehrere lange Fragen fassen. Eine Entscheidung auf einmal ist für den Nutzer einfacher und sicherer.
3. **Die Zeit läuft ab "gezeigt".** Das Fenster gibt dem Kern Bescheid (`Shown::now`), sobald eine Frage vorn in der Leiste steht und das Fenster das aktive ist; ist es nicht aktiv, prüft das Fenster das einmal je Sekunde, solange eine Frage steht. Der Kern gibt ab dann `Shown::patience` (120 Sekunden). Bis dahin wartet er höchstens `QUEUE_PATIENCE` = 150 Sekunden: eine ganze Frage davor passt hinein (120 Sekunden) und etwas mehr. 150 + 120 = 270 Sekunden liegen unter `CALL_PATIENCE` von `mimir mcp` (300 Sekunden), mit Platz für das Ausführen danach; ein Test hält das fest. Grenze: Stehen drei Fragen unbeantwortet hintereinander (drei Clients, denn `mimir mcp` stellt die Aufrufe eines Clients nacheinander), endet die dritte nach 150 Sekunden, ohne vorn gestanden zu haben; sie ist dann aber als "2 weitere warten" in der Leiste gezählt. Ein Fenster, das eine Frage nie zeigt (hängt), führt nach 150 Sekunden zu Nein, wie vorher nach 120. Keine Antwort und Nein bleiben dieselbe Ablehnung mit denselben Bytes.
4. **Restzeit in der Leiste:** "noch 95 s" links neben den Antworten, nach der Uhr des Fensters (`BackgroundExecutor::now`, in Tests die gestellte Uhr), aufgerundet. Das Fenster zeichnet nur, solange eine Frage steht, einmal je Sekunde neu. Die Uhr des Fensters und die des Kerns sind verschiedene Uhren; der Kern erfährt "gezeigt" erst nach dem Fenster, seine Frist endet also eher später als die Anzeige, nie früher.
5. **Aufmerksamkeit:** Kommt eine Frage, während das Fenster nicht das aktive ist, gibt es eine Desktop-Meldung über denselben Weg wie für Agenten (`DesktopNotifier`): "Ein KI-Client fragt", darunter das Werkzeug und die Nummer des Panes in der Sidebar ("name_pane · Pane 3"); nie der Name des Clients und nie Text aus dem Aufruf. Im Lauf mit Testschnittstelle hat das Fenster keinen echten Notifier, also keine Meldung. GPUI 0.3.0 hat `Window::request_attention`; Mimir ruft es mit der Meldung auf. Unter X11 setzt GPUI damit den Hinweis "dringend" am Fenster, unter Wayland ist die Funktion in GPUI 0.3.0 leer (`gpui_platform_linux`, `wayland/window.rs`): dort bleibt nur die Meldung. Eine Frage an ein aktives Fenster bekommt keine Meldung: Die Leiste steht unter jeder Seite (Test mit offener Übersicht).
6. **Rücknahme eines laufenden Aufrufs:** Die Steuerschnittstelle hat keine Nachricht, die einen Aufruf zurücknimmt; eine neue wäre eine neue Version des Protokolls. Stattdessen beendet `mimir mcp` die Verbindung (`shutdown` auf dem Socket), wenn der Client genau den Aufruf zurücknimmt, der gerade bei Mimir ist. Der Server sieht den Client gehen und lässt die Zukunft des Aufrufs fallen (der Weg, den ein gehender Client schon hatte): Die Frage verschwindet, und neu schreibt der Kern dann `refused: not_confirmed` ins Audit-Log, wenn die Frage noch stand (vorher blieb nur `allowed` stehen). Der zurückgenommene Aufruf bekommt keine Antwort (MCP: eine zurückgenommene Anfrage wird nicht beantwortet); die nächste Anfrage öffnet eine neue Verbindung und begrüßt Mimir neu. Wurde der Aufruf gerade erst beantwortet, wird die Verbindung trotzdem geschlossen und nicht weiter benutzt, damit nie ein Aufruf auf einer halb geschlossenen Verbindung als "unbekannt" endet. Fällt die Rücknahme in die Zeit, in der der Aufruf schon ausgeführt wird, bleibt offen, ob er ausgeführt wurde; das Audit-Log hat dann nur `allowed`, wie vorher.
7. **"gefragt" im Protokoll:** Der Kern schreibt `allowed` vor der Frage (kein Werkzeug und keine Frage ohne Eintrag). Statt ein neues Wort ins Format des Audit-Logs zu bringen (alle Leser und vorhandenen Dateien), zeigt die Seite "Protokoll" einen Eintrag `allowed` als "gefragt", wenn der nächste Eintrag desselben Aufrufs (Rolle, Client, Werkzeug, Pane, Stufe, Profil, Taste, Größe, Adresse; der erste ohne "erlaubt durch") `not_confirmed` ist. Das ist eine Zuordnung über gleiche Felder: Ruft derselbe Client über zwei Verbindungen gleichzeitig dasselbe Werkzeug im selben Pane, kann sie zwei Einträge vertauschen; es ändert sich nur das Wort einer Zeile, nie ein Eintrag. "gefragt" zählt weder als abgelehnt noch als ausgeführt.
8. **Verweis auf `run_command`:** Die Beschreibungen von `send_enter` und `write_text` und die Ablehnung `not_confirmed` von `send_enter` sagen: "To run a command, use run_command: it is judged and can be allowed by a rule; send_enter always asks." Das ist kein Weg um eine Ablehnung herum: `run_command` prüft der Kern, und gefährliche Befehle fragen dort immer.
9. **Nicht gelaufen:** Geschrieben ohne `cargo` (Vorgabe für diesen Schreiber); Bauen, Tests, `clippy` und ein Lauf im gebauten Programm mit echtem MCP-Client stehen aus.

## Ziehen in der Sidebar, lange Liste: Entscheidungen beim Bau

Auftrag vom 21. Dezember 2026 (Abend): Ziehen über eine lange Liste, alle Schriftgrößen, SSH-Zeilen und Kennzeichen, Ziehen ab dem Namen, Loslassen außerhalb des Fensters.

1. **Blättern am Rand nur über der Breite der Liste.** Ein Zeiger über den Panes nahe dem oberen Fensterrand blättert die Sidebar nicht; sonst würde jedes Ziehen eines Panes zu einem Ordner hin die Liste unerwartet bewegen.
2. **Zeitgeber statt Bewegung:** Die Liste blättert alle 50 ms, auch wenn der Zeiger still steht (wie die Auswahl im Terminal); ohne Zeitgeber müsste der Nutzer am Rand wackeln. Der Zeitgeber endet mit dem Ziehen, am Ende der Liste und wenn der Zeiger den Rand verlässt.
3. **Gefunden beim Prüfen:** Fehler gab es nur beim Blättern (es fehlte). Ziehen bei jeder Schriftgröße, auf Kennzeichen begonnen, auf Sitzungen und Profile, ab dem Ordnernamen und Loslassen außerhalb des Fensters verhielten sich schon richtig; die neuen Tests halten das fest.
## Sitzungen ohne Pane auf Hosts: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Keine verlorenen Sitzungen"; `crates/mimir-proto/src/lib.rs` (`DescribeSessionsOnHost`, `HostConnected`, `SessionOnHost`); `crates/mimir-core/src/host.rs`, `ssh.rs`, `sessions_on_host.rs`, `core.rs`; `crates/mimir-ui/src/sidebar.rs`, `workspace.rs`, `workspace/hosts_without_pane.rs`; Übersetzungsdateien.

Schließt Punkt 7 (b) aus "Rückfrage beim Schließen und Pane trennen". Entschieden nach "Sicherheit und Stabilität zuerst" und in `docs/SPEC.md` nachgetragen:

1. **Wie lange die Verbindung steht.** Die geteilte Verbindung (ControlMaster) bleibt nach ihrem letzten Nutzer 60 Sekunden (`PERSIST` in `ssh.rs`), dann endet sie. Das bleibt so: Mimir hält keine Verbindung offen, nur damit die Sidebar Sitzungen zeigen kann. Frage war: die Verbindung halten, solange Sitzungen ohne Pane gelistet sind? Entscheidung: nein. Eine Verbindung, die niemand benutzt, ist ein offener Weg auf den Host; der Nutzer kommt mit einem Klick auf das Profil zurück.
2. **Wie das Fenster merkt, dass sie weg ist.** Hosts werden sonst nur bei Ereignissen gefragt. Damit eine Gruppe nicht über das Ende ihrer Verbindung hinaus stehen bleibt, fragt das Fenster alle 20 Sekunden, aber nur solange eine Gruppe ohne Pane steht, den Kern mit der neuen Anfrage `HostConnected { profile }`. Der Kern prüft nur den Socket der Verbindung (`ssh -O check`). Das ist kein Nutzer der Verbindung im Sinne von `ControlPersist` (es öffnet keinen Kanal) und verlängert sie deshalb nicht. Die Sitzungsliste selbst (ein Skript über die Verbindung) wird nicht im Takt gefragt, weil jedes Skript die 60 Sekunden neu beginnen ließe. Prüfen beim Bau: Test `a_connection_nobody_uses_ends_while_mimir_asks_whether_it_stands` in `crates/mimir-core/tests/ssh.rs` (dauert gut eine Minute).
3. **Gruppe weg, Hinweis da.** Endet die Verbindung, geht die Gruppe; die Meldezeile (Hinweis, kein Fehler) nennt Host und Zahl und sagt, dass "Verbinden" am Profil sie wieder zeigt. Ein zuletzt bekannter Stand ohne Verbindung wird nicht gezeigt (SPEC: ohne Verbindung listet Mimir nichts).
4. **Die Zeile des Profils bleibt** unter den Profilen ohne Pane, auch während die Gruppe des Hosts ohne Pane steht. Sie ist der Weg zu einem neuen Pane; die Gruppe zeigt nur, was dort ohne Pane läuft. Der bestehende Test `a_profile_is_back_among_those_without_a_pane_when_its_last_pane_is_gone` gilt unverändert.
5. **Eigene Anfrage für die Sidebar.** `ListSessionsOnHost` bleibt, wie es ist (nur Namen), und dient weiter `list_host_sessions`. Für die Sidebar fragt das Fenster `DescribeSessionsOnHost`; die Antwort trägt je Sitzung Name, Programm und Alter in Sekunden. Kein Werkzeug der Steuerschnittstelle führt zu dieser Anfrage, und die Antwort `HostSessions` der Steuerschnittstelle hat kein Feld dafür.
6. **Programm** nach der Regel der Kopfzeile (`foreground` und `program_name` aus `mimir-agents`), über `#{pane_pid}` aus `list-panes -a` statt `#{pane_current_command}`: Das Feld von tmux liest auf Linux die Befehlszeile des Prozesses und kann Zeilenumbrüche tragen, die eine Zeile der Antwort fälschen könnten. Die Antwort des Skripts hat so nur Namen, die tmux selbst auf seine Zeichen prüft, und Zahlen. Bekannte Grenze, wie schon bei `ListSessionsOnHost`: Wer auf dem Host als derselbe Nutzer eine Sitzung mit Zeilenumbruch im Namen auf Mimirs tmux-Server anlegt, kann eine Zeile für eine Sitzung vortäuschen, die es nicht gibt. Öffnen findet sie dann nicht (der Kern macht keine Sitzung, die er nicht kennt), Beenden trifft nichts. Wer das kann, hat den Zugang des Nutzers ohnehin.
7. **Alter** aus der Uhr des Hosts (`date +%s` im selben Skript) minus `session_created`, nicht aus der Uhr dieses Rechners: Zwei Uhren, die verschieden gehen, ergäben sonst ein falsches Alter. Zukunft und mehr als 100 Jahre gelten als unbekannt. Angezeigt grob: Minuten (mindestens 1) unter einer Stunde, Stunden unter einem Tag, sonst Tage. Das Fenster zählt ab der Antwort mit seiner eigenen Uhr weiter, fragt aber den Host dafür nicht neu.
8. **Isolierte Panes:** Bisher blieb nur eine Sitzung verborgen, deren Pane im letzten Lauf isoliert war. Ein Pane, das in diesem Lauf isoliert war und dann getrennt wurde, hätte seine Sitzung über `list_host_sessions` sichtbar gemacht. Jetzt merkt sich das Fenster die Sitzung jedes isolierten Panes, das geht; sie bleibt Clients verborgen, steht im gemerkten Layout unter `isolated`, und ein Pane, das sie wieder zeigt, ist von Anfang an isoliert.
9. **Nicht gebaut: "alle ohne Pane auf einmal öffnen"** (aus `docs/GO-ABGLEICH.md`, dort freigestellt). Viele Panes auf einmal brauchen viele Plätze auf den geteilten Verbindungen und öffnen Programme, die der Nutzer vielleicht nur sehen wollte. Einzeln öffnen bleibt ein Klick je Sitzung. Vorschlag für später: eine Aktion am Host mit Rückfrage, die die Zahl nennt.
10. **Testgerüst:** Der nachgebaute Kern in `crates/mimir-ui/tests/workspace.rs` beantwortet jetzt auch `DescribeSessionsOnHost` (aus derselben Liste wie `ListSessionsOnHost`, gezählt in `host_questions`) und `HostConnected`; beide Anfragen sind wie `ListSessionsOnHost` aus `take()` herausgenommen. Mit dem neuen Schalter `host_gone` (aus, wenn nicht gesetzt) sagt er bei allen drei Anfragen, dass die Verbindung weg ist. Das Fenster fragt für die Sidebar jetzt `DescribeSessionsOnHost` statt `ListSessionsOnHost`. Keine Erwartung eines bestehenden Tests wurde geändert.
11. **Ruhige Runde:** Dieselbe Runde alle 20 Sekunden gibt der Sidebar die Alter der Sitzungen neu (ohne Frage an Kern oder Host), solange eine Sitzung ein Alter hat; nach dem Grundsatz der Sidebar ("sie hält keine Uhr") zählt das Fenster, nicht die Sidebar.

## Einfache Befehle ohne Frage je Pane: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md`, "Befehle prüfen statt Enter erlauben" ("Einfache Befehle ohne Frage, je Pane"), `list_panes`, `current_access`; `crates/mimir-core/src/access.rs` (`Gate::set_simple_commands`, `PaneSite`, `PANE_SIMPLE`), `audit.rs`, `mcp.rs`, `guide.md`; `crates/mimir-proto/src/control.rs`; `crates/mimir-ui/src/workspace.rs`, `terminal.rs`, `sidebar.rs`, `tags.rs`, `overview_page.rs`, `audit_page.rs`, `shortcuts.rs`, `main.rs`, `access.rs`.

Auftrag: Entscheidung des Eigentümers ("also da eig alles SSH ist soll das PRO pane einstellbar sein"). Entschieden nach "Sicherheit und Stabilität zuerst", jeweils die strengere Lesart:

1. **Nicht gespeichert, nur im Speicher, so lange wie das Pane.** Abgewogen: eine gespeicherte Form, gebunden an Host und Sitzung (Profil-ID und Name der tmux-Sitzung). Verworfen: Eine Sitzung, die nach einem Neustart wieder aufgenommen wird, kann inzwischen etwas anderes sein (anderer Benutzer nach `su`, anderes Verzeichnis, ein Programm, das die Shell ersetzt hat, ein Profil, das jetzt einen anderen Rechner erreicht), und ein Neustart soll wie bei den Erlaubnissen "für dieses Pane" eine neue Vertrauensentscheidung sein. Die Vorgabe des Auftrags "fragen nach jedem Start" ist damit von selbst erfüllt. Der einfache Weg zurück: Strg+Shift+X im Pane, oder Rechtsklick, oder die Übersicht.
2. **Wo ein Pane läuft, sagt das Fenster beim Schalten** (`PaneSite::Local` oder `PaneSite::Ssh`: ohne SSH-Host und ohne Profil heißt lokal, wie bei `Workspace::is_local_pane`). Der Kern merkt es sich mit dem Schalter und prüft danach selbst. Ein lokales Pane, in dem der Nutzer von Hand `ssh` gestartet hat, bekommt dadurch nichts: Dort ist `ssh` das Programm im Vordergrund, die Shell wartet nicht am Prompt, und `run_command` wird abgelehnt.
3. **Zurückfallen heißt Entfernen, nicht Ruhen:** Geht der Entwicklermodus oder sein Schalter SSH aus, wird der Schalter aller SSH-Panes entfernt (mit Eintrag `simple_commands_off` je Pane) und kommt mit dem Modus nicht zurück. Der Nutzer schaltet ihn bewusst wieder ein. Zusätzlich prüft der Kern beim Urteil noch einmal, ob der Modus an ist.
4. **Vorrang:** Deckt eine Regel oder eine Erlaubnis "für dieses Pane" den Befehl, nennt `allowed_by` diese (wie bisher); der Schalter des Panes zählt erst, wenn nichts anderes deckt. So steht im Log, was ohne den Schalter ebenso gegangen wäre.
5. **Einschalten nur mit Eintrag im Log:** Lässt sich `simple_commands_on` nicht schreiben, bleibt der Schalter aus (wie kein Werkzeug ohne Eintrag). Ausschalten gilt immer, auch wenn sein Eintrag nicht geschrieben werden kann. Ein abgewiesenes Einschalten (isoliert, SSH ohne Entwicklermodus) ändert nichts und hat keinen Eintrag; das Fenster sagt in der Meldungszeile, warum.
6. **Isoliert und geschlossen:** Isolieren entfernt den Schalter (mit Eintrag), ein isoliertes Pane lässt sich nicht freigeben. Schließen entfernt ihn ebenfalls (mit Eintrag). Der Kern merkt sich geschlossene Panes und nimmt für sie keinen Schalter mehr an; da Nummern nie zweimal vergeben werden, kann ohnehin kein anderes Pane ihn erben.
7. **Taste Strg+Shift+X** (war frei; X wie "execute"). Auf der Seite "Übersicht" schaltet dieselbe Taste die Zeile unter dem Cursor. In der Liste der Tastenkürzel unter "Im ganzen Fenster" nach Strg+Shift+I.
8. **Kein Werkzeug dafür**, obwohl `CLAUDE.md` für jede Funktion des Nutzers ein Werkzeug verlangt: wie die Isolation, die Regeln und der Entwicklermodus ändert er, was KI-Clients ohne Frage dürfen, und das stellt nur der Nutzer. Ein Test hält fest, dass kein Werkzeug und keine Antwort auf eine Frage ihn einschaltet.
9. **`current_access` nennt jetzt Panes**, entgegen Punkt 11 von "Werkzeuge für KI-Clients" und der bisherigen Spezifikation ("Es nennt kein Pane"): Der Auftrag verlangt, dass ein Client weiß, wo einfache Befehle ohne Frage laufen. Nie ein isoliertes Pane, und ohne eingeschalteten Schalter fehlt das Feld, sodass die Antwort Byte für Byte die alte bleibt und isolierte Panes so wenig zu erkennen sind wie vorher. `PROTOCOL` bleibt 1 (freiwilliges Feld).
10. **Kennzeichen:** "KI ohne Frage" ("AI unasked"), eine eigene Art Kennzeichen (`TagLook::Unasked`: Haarlinie in der leisen Schriftfarbe, Text etwas kräftiger als die anderen, keine Fläche). In der Kopfzeile steht es vor den anderen Kennzeichen und weicht nie; der Titel kürzt sich davor. In der Sidebar steht es gleich hinter dem Namen, vor den anderen Kennzeichen, und weicht ebenfalls nicht. Auf der Übersicht steht es in der Spalte Zustand (statt "offen").
11. **Meldungszeile:** sagt "Pane N: einfache KI-Befehle laufen ohne Frage" und "Pane N: KI-Befehle fragen wieder", jeweils wenn der Kern es so meldet, also auch beim Zurückfallen.
12. **Nicht gelaufen:** Geschrieben ohne `cargo` (Vorgabe für diesen Schreiber); Bauen, Tests, `clippy` und ein Lauf im gebauten Programm stehen aus.

**Frage an den Nutzer:** Soll der Schalter über einen Neustart bleiben (gebunden an Profil und Sitzung), oder ist "nach jedem Start wieder fragen" so richtig?
## Lastanzeige im Pane-Kopf: Entscheidungen beim Bau

**Datum:** 21. Dezember 2026
**Betrifft:** `docs/SPEC.md` ("Panes", Lastanzeige; "Agent-Panel", letzter Satz); `crates/mimir-proto/src/lib.rs` (`PaneLoads`, `HostLoad`, `CpuLoad`, `PaneLoad`); `crates/mimir-core/src/host_load.rs`, `host.rs` (`Host::load`), `ssh.rs`, `core.rs`; `crates/mimir-ui/src/tags.rs`, `workspace.rs`, `workspace/branch.rs`, `main.rs`, beide Übersetzungsdateien. Geschrieben, nicht gebaut und nicht getestet: Bauen und Tests laufen danach in der Hauptkopie.

1. **Last des Hosts statt CPU und Speicher des Agenten.** Die Spezifikation nannte unter "Agent-Panel" CPU und Speicher des Agenten. Gebaut ist die Last des ganzen Hosts, weil der Eigentümer sehen will, wann seine Agenten-VM überlastet ist; viele Manager und Unteragenten zusammen machen die Last, nicht ein Prozess. CPU und Speicher je Agent bleiben offen (SPEC geändert).
2. **Was gezeigt wird:** Last über eine Minute zur Zahl der Prozessoren ("Last 2,4/4") und belegter Speicher in ganzen Prozent ("RAM 52 %"). Abgewogen: Last je Prozessor als Prozent ("CPU 60 %"). Verworfen, weil die Last keine Auslastung des Prozessors ist (sie zählt auch Prozesse, die auf die Platte warten) und ein Prozentzeichen das vortäuschen würde. Belegt heißt `MemTotal - MemAvailable`, nicht `MemTotal - MemFree`: Der Cache des Kernels ist frei zu machen und zählt nicht als belegt.
3. **Prozessoren aus `/sys/devices/system/cpu/online`,** nicht `nproc` und nicht `available_parallelism`: Beide zählen nur, was der eigene Prozess nutzen darf (Affinität, bei `nproc` auch `OMP_NUM_THREADS`), die Last aber zählt alle Prozessoren des Systems. Dieselbe Datei auf diesem Rechner und auf dem Host, damit beide nach denselben Regeln gelesen werden.
4. **Schwelle fest:** Last je Prozessor über 1,0 oder Speicher über 90 % (ganze Prozent, abgerundet: ab 91 %). Nicht einstellbar, damit keine Seite und keine Einstellung dazukommt; ändert sich der Wunsch, ist es eine Zahl in `crates/mimir-ui/src/tags.rs`. Bei genau 1,0 je Prozessor ist das Kennzeichen noch leise: Ein voll, aber nicht über ausgelastetes System wartet nicht.
5. **Aussehen der Warnung:** Haarlinie und Schrift in Bernstein, fett, ohne Fläche. Die gefüllte Bernstein-Fläche bleibt "wartet auf dich" (SPEC: Bernstein nur für "wartet auf dich", wie die Lampe); die fette Schrift ist die Form, die die Warnung auch ohne Farbe sagt. Kein Warnzeichen (⚠), weil nicht sicher ist, dass die Schrift des Terminals es hat.
6. **Welche Hosts gefragt werden:** dieselben wie bei den Agenten. Ein SSH-Host nur, wenn sein Profil Agenten suchen lässt und der Nutzer es nicht abgelehnt hat, weil die Frage alle zehn Sekunden über die Verbindung geht und im Protokoll des Hosts stehen kann ("Der Host bleibt sauber, wenn der Nutzer es will"). Folge: Ein Pane auf einem Host, dessen Profil keine Agenten suchen lässt, zeigt keine Last. Offen für den Eigentümer: ob die Last auch ohne `agent_host` gefragt werden soll (eigener Schalter im Profil?).
7. **Wie oft:** in jeder Runde der Branches, also alle zehn Sekunden, nach der Antwort davor. Auf einem SSH-Host ein Aufruf über den Seitenkanal je Runde und Host, gleich wie viele Panes dort offen sind. Abgewogen: nur jede dritte Runde. Verworfen, weil die Frage billig ist (drei kleine Dateien) und eine Warnung nach 30 Sekunden zu spät käme.
8. **Streng gelesen, Fehler im Ganzen:** Fehlt eine Datei, fehlt ihr Teil (ein Host ohne `/proc/meminfo` zeigt nur die Last). Ist etwas anders als beschrieben (eine unbekannte Zeile, eine doppelte, ein Zeichen außerhalb von druckbarem ASCII, eine Zahl außerhalb ihres Bereichs, mehr als 512 Bytes), gilt die ganze Antwort als unbekannt, und es gibt kein Kennzeichen. Lieber kein Kennzeichen als ein halbes aus einer Antwort, der nicht zu trauen ist.
9. **Kein Werkzeug der Steuerschnittstelle** (Sicherheit zuerst). Abgewogen: `read_host_load` auf Stufe 1, oder feste Zahlen in `list_panes`. Verworfen: Die Anzeige ist keine Funktion, die der Nutzer auslöst (die Regel "jede auslösbare Funktion bekommt ein Werkzeug" greift nicht). Ein Agent, der wissen will, wie ausgelastet sein Host ist, liest `/proc/loadavg` dort selbst; über Mimir bekäme ein Client dagegen die Last von Hosts, auf denen er nicht läuft, und damit, welche Hosts verbunden sind und wann dort gearbeitet wird, ohne dass eine Aufgabe das braucht. Wünscht der Eigentümer es später (etwa damit ein Manager vor dem Start weiterer Unteragenten fragt), ist es ein Werkzeug auf Stufe 1 mit allem aus "Arbeitsweise", ohne isolierte Panes.
10. **Isolierte Panes** zeigen die Last im Fenster wie jedes Pane (die Kennzeichen sind die Sicht des Nutzers). Die Testschnittstelle (`main.rs`) entfernt sie aus der Antwort `PaneLoads`, wie bei `PaneForegrounds` und `PaneBranches`.
11. **Sidebar:** Die Last steht nur in der Kopfzeile. In der Sidebar stehen die Zeilen ohnehin unter ihrem Host; dort ein Kennzeichen je Zeile zu wiederholen, wäre dieselbe Zahl mehrmals. Ein Kennzeichen an der Zeile des Hosts wäre möglich; nicht gebaut, weil der Wunsch die Kopfzeile nannte.
12. **Nicht gelaufen:** Geschrieben ohne `cargo` (Vorgabe für diesen Schreiber); Bauen, Tests, `clippy` und ein Blick im gebauten Programm (schmal und breit, Schriftgröße 12 und 20) stehen aus.
