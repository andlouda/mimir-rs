# Fortschritt

## Stand
Aktueller Meilenstein: 1
Letzter Durchlauf: 19. Dezember 2026. Der Nutzer hat vorgegeben: nicht an Fragen anhalten, selbst nach "Sicherheit und Stabilität zuerst" entscheiden. Meilenstein 0 ist bis auf zwei Punkte fertig, die sein Ja brauchen (Remote für die CI, Einreichen des Fehlerberichts); die Abnahme von Meilenstein 0 durch den Nutzer steht aus. Meilenstein 1 hat begonnen.

## In Arbeit
- Meilenstein 1, nächster Schritt: Gesamt-App-Test mit den Abnahmetests 1, 2 und 5 unter X11 und Wayland, mit echter Maus- und Tastatureingabe von außen (`e2e/input-helper.py`, von einem Unteragenten geschrieben, noch ungeprüft) und dem Testzugang für Abfragen. Für Wayland: labwc mit einer Fensterregel `MoveTo 0,0` ohne Rahmen, damit die Lage des Fensters bekannt ist.
- Vier Unteragenten schreiben seit 19.12.2026 mittags Code in eigenen Arbeitskopien unter `.claude/worktrees/` (ohne zu bauen): tmux-Anbindung im Kern, Terminal-Funktionen (eine Zeile, Rahmenzeichen, Suche, Maus-Meldungen), Panes mit der Maus (umsortieren, Trenner, Fokus), Eingabe-Helfer. Ihr Code wird einzeln übernommen: lesen, bauen, Tests laufen lassen, Gegenprobe, dann committen.
- Danach offen in Meilenstein 1: tmux-Sitzung als zweite Art von Pane im Kern (Vorlage: `crates/mimir-term/tests/tmux_control.rs`), Rechtsklick-Menü, "Ausgabe des letzten Befehls kopieren" und "Als eine Zeile kopieren", Rahmenzeichen von Agenten-Boxen beim Kopieren entfernen, Auswahl mitwandern lassen bei neuer Ausgabe, Maus-Meldungen an Programme und Shift+Ziehen, Suche im Verlauf, Panes per Ziehen umsortieren und Trenner ziehen, Tastaturprotokoll von kitty für Shift+Enter in Claude Code.

## Stand von Meilenstein 1 (Häkchen erst nach dem Gesamt-App-Test)
- Lokale Panes über PTY: Kern fertig und getestet (`mimir-core`: `pty.rs`, `pane.rs`, `core.rs`), Oberfläche angeschlossen; noch ohne tmux.
- Terminal-Gitter und Verlauf: Antworten an Programme, Modi, Obergrenzen, Zeilen als gestaltete Textstücke, Tastenkodierung, Einfügeregeln; alles ohne Fenster getestet.
- Kopieren beim Markieren, Strg+Shift+C, Primary Selection: aus Probe 2 vorhanden. Einfügen über Strg+Shift+V und Mittelklick, immer über die Einfügeregeln des Kerns, mit Rückfrage im Pane.
- Splits als Baum: Modell fertig (`split.rs`), Teilen und Schließen per Tastatur; Ziehen fehlt.

## Wartet auf den Nutzer (hält nichts auf)
- CI: `.github/workflows/ci.yml` und `ci/run-in-container.sh`. Der Workflow lief noch nie; es fehlt ein Remote.
- V3D-Fehlerbericht: Entwurf in `probe/v3d-bug-report.md`, nicht eingereicht.
- Versuch zu Probe 6 mit der Anmeldung des Nutzers: erste Aufgabe von Meilenstein 4.

## Erledigt (neueste zuerst)
- 19.12.2026 "Als eine Zeile kopieren" im Menü; Auswahlen werden ohne den Rahmen einer Agenten-Box kopiert (`TerminalView::selected_text`).
- 19.12.2026 Panes mit der Maus: Trenner ziehen, Pane am Kopf auf ein anderes ziehen, Fokus mit Strg+Shift+Pfeil (`workspace.rs`, `split.rs`; von einem Unteragenten geschrieben, hier gelesen, gebaut, getestet).
- 19.12.2026 `mimir-term`: eine Zeile, Rahmenzeichen, Suche, Maus-Meldungen (von einem Unteragenten geschrieben); eigene Textentnahme `Terminal::text_between` statt der fehlerhaften der Bibliothek.
- 19.12.2026 Gesamt-App-Test (`e2e/run.sh`, `e2e/acceptance.py`, `e2e/input-helper.py`): Abnahmetests 1, 2 und 5 am echten Programm unter X11 und Wayland, ohne tmux. Dabei gefunden und behoben: Ein Befehl, der Bildschirm und Verlauf löscht, ließ die gemerkte Stelle seines Anfangs falsch stehen.
- 19.12.2026 "Ausgabe des letzten Befehls kopieren": Das Gitter merkt sich, wo Enter gedrückt wurde, und zählt die Zeilen mit, die den Verlauf verlassen (`Terminal::mark_command_submitted`, `last_command_output`); Eintrag im Rechtsklick-Menü.
- 19.12.2026 Rechtsklick-Menü im Pane (Kopieren, Einfügen).
- 19.12.2026 Steuerschnittstelle im Testmodus: Server in `crates/mimir-core/src/control.rs`, Antworten des Fensters in `crates/mimir-ui/src/test_interface.rs`, Schalter `--test-socket`; sauberes Beenden bei SIGTERM, SIGINT und SIGHUP.
- 19.12.2026 Zeichenweg: Einstellung `rendering` und Schalter `--render` (`crates/mimir-ui/src/startup.rs`), Hilfe und Fehlermeldungen der Kommandozeile zweisprachig, Hinweiszeile im Fenster.
- 19.12.2026 Programm `mimir` (`crates/mimir-ui/src/main.rs`): Fenster mit Arbeitsbereich, Kern in eigenen Threads.
- 19.12.2026 Arbeitsbereich (`workspace.rs`) mit Panes im Split-Baum, Anbindung an den Kern über `CoreClient`; Rückfrage vor mehrzeiligem Einfügen; Übersetzungsdateien Deutsch und Englisch.
- 19.12.2026 Terminal-Ansicht: Tasten, Einfügewunsch, passende Gittergröße, Farben und Attribute, Cursor.
- 19.12.2026 Kern (`mimir-core`) mit Panes hinter Anfragen, Antworten und Ereignissen; Nachrichten in `mimir-proto` mit festgelegter JSON-Form.
- 19.12.2026 `mimir-term`: Antworten an Programme, Obergrenze für Steuersequenzen (1 MiB) und Gittergröße (1000 x 500), Einfügeregeln, Tastenkodierung.
- 19.12.2026 Programm im PTY (`mimir-core/src/pty.rs`).
- 19.12.2026 Leitlinie "Sicherheit und Stabilität zuerst" in `SPEC.md` und `CLAUDE.md`; offene Punkte danach entschieden (`BLOCKED.md`); Probe 6 nach Dokumentenlage abgeschlossen.
- 19.12.2026 Mindestgröße des Gitters (zwei Spalten, eine Zeile) in `mimir-term`, Speichergrenze für alle von cargo gestarteten Programme.
- 19.12.2026 Versionen: alle Bausteine in `docs/VERSIONS.md` festgelegt und gegen crates.io geprüft, Rust in `rust-toolchain.toml` gepinnt; der ganze Satz löst auf und besteht `cargo check` auf dem Pi ohne zusätzliche Systempakete.
- 19.12.2026 Probe 3: Agenten-Antworten als Markdown mit Auswahl über Blockgrenzen; Abnahmetest 3 besteht mit simulierter Maus und im echten Fenster unter X11 und Wayland (`probe/markdown-probe.sh all`: 4 von 4).
- 19.12.2026 Probe 2: Terminal-Element mit eigener Auswahl; Abnahmetest 1 und 2 bestehen mit simulierter Maus und im echten Fenster unter X11 und Wayland (`probe/terminal-probe.sh all`: 8 von 8).
- 19.12.2026 Probe 4: Zwischenablage über GPUI trägt für Text, Primary Selection und Bild lesen, unter X11 und Wayland (`probe/clipboard-probe.sh all`: 24 bestanden, 4 Lücken beim Bild schreiben).
- 19.12.2026 Probe 6, Teil Dokumentation: Ablehnung durch einen `PreToolUse`-Hook blockiert laut Dokumentation in jedem Rechte-Modus; "blockiert bei fehlendem Mimir" braucht `onFailure: "block"` (Claude Code ab 2.1.295). Alle 50 Zitate gegen die Quelle geprüft.
- 19.12.2026 Probe 5: tmux-Steuermodus trägt; 10 Tests in `crates/mimir-term/tests/tmux_control.rs`, dazu ein von Hand gestarteter Test mit dem echten Claude Code. Zeichenverlust des Parsers bei geteilten Zeichen in `Terminal::feed` behoben.
- 18.12.2026 Probe 7: `#[gpui::test]` läuft ohne Bildschirm-Server (`crates/mimir-ui/tests/headless_probe.rs`).
- 18.12.2026 Probe 2, Teilschritt 1 und Cargo-Workspace: `mimir-term` mit `Terminal`, `Selection`, `GridPoint`; 13 Tests in `crates/mimir-term/tests/copy_rules.rs`.

## Erkenntnisse
- `Term::bounds_to_string` aus `alacritty_terminal` 0.26.0 nicht benutzen: Endet der Bereich in der Füllzelle vor einem breiten Zeichen der nächsten Zeile, liest die Funktion die Zeile darüber statt der darunter (`term/mod.rs:623-630`) und bricht in der ersten Zeile ab. `Terminal::text_between` liest die Zellen selbst.
- Unteragenten, die nur schreiben: Ihr Code baute fast ohne Nacharbeit, aber erst die Gegenprobe (Fehler einbauen, Tests müssen scheitern) zeigt, ob die Tests etwas prüfen. Ein Agent, den eine abgelaufene Anmeldung abbricht, lässt sich mit `SendMessage` an seine Kennung fortsetzen.
- Der Scratchpad-Ordner ist `/tmp/claude-1000/s/200139580336/scratchpad`; Sicherungen für Gegenproben nur dort ablegen, nicht daneben.
- Gesamt-App-Test: `cargo test` kann `target/debug/mimir` mit den Test-Features von GPUI neu linken. Vor `e2e/run.sh` deshalb immer `cargo build -p mimir-ui --bin mimir`.
- Ohne Fenstermanager (Xvfb) gehen Tasten an das Fenster unter dem Zeiger: vor `x-key` den Zeiger ins Fenster setzen. Unter Wayland lebt ein virtueller Zeiger nur für einen Aufruf des Helfers; eine gehaltene Maustaste braucht deshalb einen einzigen langen Aufruf (`Desktop.hold_until` in `e2e/acceptance.py`), den ein SIGTERM beendet und der dabei loslässt.
- Unter labwc legt eine Fensterregel (`rc.xml`: `<windowRule identifier="*" serverDecoration="no"><action name="MoveTo" .../>`) das Fenster an eine bekannte Stelle; ein Wayland-Programm kann das nicht selbst.
- `alacritty_terminal` löscht bei "Bildschirm löschen" (`CSI 2 J`) nichts, sondern schiebt die Zeilen in den Verlauf. `Terminal` erkennt `CSI 2 J`, `CSI 3 J` und den vollen Reset selbst im Datenstrom (`Scan` in `terminal.rs`), weil der Parser das nicht meldet.
- `Terminal::feed` gibt lange Stücke in Teilen von 2048 Bytes an den Parser und schneidet danach den Verlauf auf die gewünschte Länge zurück; nur so lässt sich zählen, wie viele Zeilen ihn verlassen. Ein Teil darf nie mitten in einem Zeichen enden, sonst verliert der Parser eines (`tests/split_feed.rs`).
- Die Stelle eines Befehls merkt sich nur die Ansicht, in der Enter gedrückt wurde (`TerminalView::key_down`). Eingabe über den Testzugang (`input`) setzt keine Marke; im Gesamt-App-Test kommt Enter deshalb von der echten Tastatur.
- Zusicherungen mit sehr langen Texten nicht mit `assert_eq!` schreiben, wenn die Ausgabe gelesen wird: Der Unterschied zweier Texte mit 5000 Zeilen füllt 700 KB. Besser Länge und erste Abweichung melden oder die Ausgabe in eine Datei unter `target/` lenken.
- Das Konfigurationsverzeichnis heißt `mimir-rs` (`$XDG_CONFIG_HOME/mimir-rs/settings.json`), getrennt von `mimir/` der Go-Version. Eigene Entscheidung vom 19.12.2026; der Nutzer kann den Namen ändern.
- Start der App für Versuche: immer mit leerer Umgebung und eigenem `HOME` unter einem eigenen Xvfb oder labwc (`probe/headless.sh`), nie in der Sitzung des Nutzers. `pgrep -n -x mimir` findet den Prozess; die Kinder von `timeout` sind nicht die Panes.
- `probe/headless.sh` setzt `LC_ALL=C.UTF-8`; die Oberfläche ist dort deshalb Englisch, auch wenn `LANG` Deutsch sagt.
- **Vor jedem Commit `ci/check.sh` und nur bei Erfolg committen:** `if ci/check.sh > target/check.log 2>&1; then git commit ...; else grep -n error -A8 target/check.log; fi`. Eine Pipe (`| tail`) oder ein `;` dahinter verschluckt den Fehlerstatus; das ist am 19.12.2026 zweimal passiert und wurde per `--amend` berichtigt.
- Der Parser (vte 0.15.0) hält eine Steuersequenz (OSC) ohne Grenze im Speicher, bis sie endet. `Terminal::feed` lässt deshalb höchstens 1 MiB davon durch.
- Der Kern rechnet mit, die Oberfläche hält nur eine Kopie des Gitters. Beide bekommen dieselben Bytes; eine Größenänderung kommt als Ereignis `Resized` an der Stelle im Ausgabestrom, ab der sie gilt. Antworten an Programme (Cursor-Abfrage und so weiter) schreibt nur der Kern.
- Kein Aufruf im Pane-Task des Kerns darf warten (`try_write`, eigene Warteschlange für Ereignisse); sonst hängt ein Pane, dessen Programm nicht liest oder dessen Client keine Ereignisse abholt.
- Die Auswahlschleife im PTY-Task ist `biased`: Kind-Ende, Größe, Eingabe, dann Ausgabe. Mit zufälliger Reihenfolge kam eine Größenänderung in 1 von 40 Läufen nach der Eingabe an.
- Eine Mutation zum Gegenprüfen eines Tests nur an Dateien, die schon committet sind (`git checkout` stellt sie wieder her); bei neuen Dateien vorher eine Kopie in den Scratchpad legen.
- GPUI-Tests: Ein Umriss (`outline`) erscheint in `painted_quads` als vier Quads in Zellengröße mit je eigener `content_mask`. `VisualContext` muss für `cx.focus(&view)` importiert sein.
- `rust-i18n`: Texte in `crates/mimir-ui/locales/{de,en}.yml` (eine Zeile je Schlüssel), `t!("schlüssel", name = wert)`; ein Test vergleicht Schlüssel und Platzhalter beider Dateien.
- **Last auf dem Pi:** Am 18.12.2026 fror der Rechner ein, harter Neustart. Es liefen rund zwölf Agenten (Last 9 bis 10, mehrere Builds zugleich), und 75 Sekunden vor dem Einfrieren startete einer einen Test, der ohne Ende Speicher belegt. Am 19.12. belegte derselbe Test allein 14 GB, bis der Kernel ihn beendete. Seitdem: höchstens zwei Unteragenten, ein Build gleichzeitig, nichts unter `/tmp`, Tests nur über `cargo` (Grenze 4 GB je Programm aus `.cargo/config.toml`), fremden Code erst lesen. Einzelheiten in `CLAUDE.md`, Abschnitt "Last auf dem Pi".
- `alacritty_terminal` 0.26.0 verträgt kein Gitter mit einer Spalte: Ein breites Zeichen bricht ab (`grid/mod.rs:439`), und ein Verkleinern auf eine Spalte mit breiten Zeichen im Gitter belegt Speicher ohne Ende. `Terminal::new` und `Terminal::resize` halten deshalb mindestens zwei Spalten und eine Zeile.
- Zwischenergebnisse der abgebrochenen Agenten liegen in `recovered/` (nicht in Git, aus den Sitzungsprotokollen wiederhergestellt): je Agent ein Ordner mit `_STATE.md` und den geretteten Dateien. Ungeprüft; vor dem Übernehmen nachvollziehen.
- `rust-toolchain.toml` pinnt Rust 1.100.1; rustup führt das als eigene Toolchain neben `stable` (auf dem Pi installiert).
- `. "$HOME/.cargo/env"` vor jedem cargo-Aufruf. Netzwerk zu crates.io geht.
- Cargo 1.100 warnt bei ungenutzten Abhängigkeiten (auch in `[workspace.dependencies]`); interne Crates deshalb erst eintragen, wenn sie benutzt werden.
- `alacritty_terminal` 0.26.0: `Term::new(Config, &impl Dimensions, VoidListener)`, Parser ist `alacritty_terminal::vte::ansi::Processor` (`advance(&mut term, bytes)`). `Term::bounds_to_string(start, end)` lässt den Umbruch bei `WRAPLINE` schon weg und behandelt Tabs und breite Zeichen; Mimir entfernt danach nur noch Leerzeichen am Ende jeder Zeile. Zeilen im Verlauf haben negative Nummern (`Line(-1)` ist die zuletzt herausgescrollte).
- Leerzeichen mit Hintergrundfarbe zählen für das Gitter als Inhalt; ohne eigenes Abschneiden blieben sie in der Kopie.
- Synchronisierte Ausgabe (`CSI ? 2026 h`): Der Parser hält sie zurück und beendet sie nicht von selbst. Meilenstein 1 braucht den Zeitablauf (`Processor::stop_sync` nach 150 ms); bisher gibt es nur `Terminal::sync_update_pending`.
- tmux-Steuermodus: Blöcke mit Flags 0 in `%begin` gehören zum Startbefehl und können nach der ersten eigenen Antwort kommen. Vergleiche mit `capture-pane` nur, wenn keine synchronisierte Ausgabe offen ist.
- Zwischenablage: GPUI setzt sie unter Wayland nur nach einem Tastendruck oder Mausklick im Fenster und schreibt nie Bilder. Ein Lesen im schreibenden Prozess kommt aus GPUIs eigener Kopie; Tests brauchen einen zweiten Prozess (`probe/clipboard-helper.py`).
- Probe-Skripte teilen sich `probe/headless.sh` (eigener Xvfb, eigenes labwc, leere Umgebung). Im echten Fenster lassen sich Mausereignisse über `Window::dispatch_event` einspeisen; unter Wayland braucht das Kopieren davor einen echten Tastendruck (`clipboard-helper.py wl-key`).
- Server im Hintergrund in Skripten mit `(exec env -i ... server) &` starten. Ohne `exec` ist `$!` nur die Subshell, und der Server überlebt das Skript.
- Terminal-Element, bewusst noch nicht gebaut (Meilenstein 1): Farben und Attribute je Zelle, breite Zeichen im Raster (`shape_line` mit `force_width` zählt Glyphen, nicht Spalten), Größe des Gitters an das Pane anpassen, Auswahl mitwandern lassen, wenn während des Markierens neue Ausgabe kommt, Shift+Ziehen bei Programmen mit Mausmodus, Einfügen.
- Markdown-Ansicht: `TextLayout`-Abfragen brechen vor dem ersten Layout ab; nur Layouts des letzten Bildes verwenden. `div`-Maus-Listener feuern nur über dem Element, für Ziehen über den Rand fensterweite Listener in einem eigenen Element registrieren.
- GPUI 0.3.0: Nachschlagewerk zu Element, Text, Maus, Zeitgebern, Zwischenablage, Tasten und Tests in `crates/mimir-ui/GPUI-NOTES.md` (Englisch, mit Fundstellen in den Crate-Quellen). Vor dem Raten dort nachsehen.
- GPUI-Tests haben Platzhalter-Schriftmaße (Zeichenbreite 0,6 der Schriftgröße). Positionen immer aus `TerminalView::geometry()` ableiten. `run_until_parked` bewegt die Uhr nicht; Zeitgeber laufen mit `cx.executor().advance_clock(..)`.
- Noch nicht umgesetzt (Meilenstein 1, nicht Probe 2): Rahmenzeichen von Agenten-Boxen entfernen, "Ausgabe des letzten Befehls kopieren" (braucht Befehlsgrenzen). In der Probe steht `Terminal::all_text()` für "per Befehl kopieren".
- Vorhanden: `tmux`, `Xvfb`, `xsel`, `grim`, `scrot`, `labwc`, `wayfire`. Nicht gefunden: `weston`, `sway`, `cage`, `wl-copy`, `wl-paste`, `xclip`. Unsichtbarer Wayland-Server: `labwc` oder `wayfire` mit `WLR_BACKENDS=headless` und eigenem `XDG_RUNTIME_DIR`.
- Auf dem Rechner läuft die echte Sitzung des Nutzers (`wayland-0`, `:0`). GUI-Programme immer mit `env -u WAYLAND_DISPLAY -u DISPLAY` und eigenem Server starten, nie dort Fenster öffnen oder die Zwischenablage anfassen.
- GPUIs Feature `test-support` verändert Laufzeitcode; nur als Dev-Abhängigkeit. Probe-Programme mit Fenster deshalb in `probe/` (eigenes Paket außerhalb des Workspace), gebaut mit `CARGO_TARGET_DIR=<Repo>/target`, damit der GPUI-Build geteilt wird.
- Der Build-Lock in `target/` gilt für alle cargo-Aufrufe; "Blocking waiting for file lock" heißt warten, nicht abbrechen.
- Git-Identität ist nur lokal im Repository gesetzt (`andlouda`); der Nutzer kann sie ändern.

## Nachweise
- CI-Prüfungen im frischen Debian-12-Container auf dem Pi (aarch64), 19.12.2026: `ci/run-in-container.sh` -> Rust 1.100.1, `fmt` und `clippy` ohne Befund, 51 Tests bestanden, 1 von Hand zu startender Test übersprungen. Baut als Nutzer nach `target/ci-container/` (3,9 GB), Docker-Image `mimir-ci:debian12` (897 MB).
- Meilenstein 1, Code der Unteragenten, 19.12.2026: Jeder Teil wurde gelesen, dann gebaut und getestet; zusätzlich je drei absichtliche Fehler eingebaut, die die Tests alle fanden (Terminal-Funktionen: Tabellenzeile verliert Seiten, Suche ohne Groß-/Kleinschreibung, falscher Code für das Mausrad; Panes: abgelegtes Pane wird nicht verschoben, Trenner läuft falsch herum, linke und rechte Zone vertauscht). `ci/check.sh` danach: 410 Tests bestanden.
- Meilenstein 1, breite Zeichen, 19.12.2026: `Terminal::new(5, 4, 100)` mit `abcd日本` und `row_text(0)` brach in `alacritty_terminal` 0.26.0 ab (`grid/storage.rs:225`, `assertion failed: positive < self.len`). Mit eigener Textentnahme bestehen `a_wide_character_pushed_to_the_next_row_is_copied_once` und `a_padding_cell_in_the_oldest_row_is_copied_as_nothing` in `crates/mimir-term/tests/copy_rules.rs`.
- Meilenstein 1, Gesamt-App-Test, 19.12.2026: `e2e/run.sh all` (Programm frisch mit `cargo build -p mimir-ui --bin mimir` gebaut) -> je sechs Zeilen PASS unter X11 (eigener Xvfb, XTEST) und Wayland (eigenes labwc ohne Bildschirm, virtueller Zeiger und virtuelle Tastatur), 0 fehlgeschlagen:
  - Pane mit 80 x 24 Zellen (Fenster 678 x 463 Pixel).
  - Test 1: 300 Zeichen, von bash über vier Zeilen umbrochen, mit der Maus markiert -> eine Zeile, 300 Bytes, in Zwischenablage und Primary Selection (gelesen von einem zweiten Programm).
  - Test 2 per Ziehen: 5.000 Zeilen, Maus über den oberen Rand hinaus gehalten -> 562.099 Bytes, byte-gleich zur Datei; 8.772 Zeilen in rund 29 Sekunden gescrollt.
  - Test 2 per Befehl: Rechtsklick, "Ausgabe des letzten Befehls kopieren" -> dieselben 562.099 Bytes.
  - Test 5: 40 Zeilen `touch ...` aus der Zwischenablage eines zweiten Programms mit Strg+Shift+V eingefügt -> vor Enter keine Datei, nach Enter alle 40.
  - SIGTERM -> Exit-Code 0, Socket entfernt, kein Prozess übrig.
  Bildschirmfotos in `target/e2e/<x11|wayland>/end.png` angesehen. Nicht abgedeckt: tmux, ein echter Bildschirm, x86-64.
- Meilenstein 1, lokale Panes und Gitter, 19.12.2026: `ci/check.sh` -> 275 Tests bestanden, darunter 14 zum Programm im PTY (`crates/mimir-core/tests/pty.rs`), 23 zum Kern (`tests/core.rs`), 15 zur Ausgabe des letzten Befehls (`crates/mimir-term/tests/command_output.rs`, auch bei vollem Verlauf und nach Größenänderung) und die Tests zu Antworten, Grenzen, Tasten, Einfügen und Darstellung in `crates/mimir-term/tests/`.
- Meilenstein 1, Steuerschnittstelle, 19.12.2026: 10 Tests in `crates/mimir-core/tests/control.rs` (25 Läufe in Folge ohne Ausfall), 6 in `crates/mimir-ui/tests/test_interface.rs`, 10 zur JSON-Form in `crates/mimir-proto/tests/wire_format.rs`. Am laufenden Programm unter eigenem Xvfb (`--test-socket`, Python-Client): `list_panes` -> `[1]`; `input` mit `echo hello-from-the-test` -> `read_pane` zeigt Befehl und Ausgabe; `pane_geometry` -> Gitter 118 x 34 bei 1000 x 650 Pixeln, Zelle 8,43 x 18; `resize_window` auf 675 x 500 -> Gitter 80 x 26, und `stty size` im Pane meldet `26 80`; `read_clipboard` -> leer; unbekannte Anfrage -> Fehler `invalid`. Socket mit Modus 0600. Nach SIGTERM: Exit-Code 0, Socket entfernt, Shell des Panes beendet.
- Meilenstein 1, Zeichenweg, 19.12.2026: 14 Tests in `crates/mimir-ui/tests/startup.rs`. Dazu Starts unter eigenem Xvfb ohne gesetztes `VK_ICD_FILENAMES`: ohne Schalter und mit `{"rendering": "software"}` läuft die App ohne Meldung des GPU-Wegs; mit `--render gpu` und mit `{"rendering": "gpu"}` meldet Vulkan "No DRI3 support detected" (der GPU-Weg wurde genommen); eine fehlerhafte Einstellungsdatei erscheint als Hinweiszeile im Fenster. Die Shell im Pane hat `TERM=xterm-256color` und kein `VK_ICD_FILENAMES` (`/proc/<pid>/environ`).
- Meilenstein 1, 19.12.2026, Beobachtung des Nutzers: `./target/debug/mimir` in seiner echten Wayland-Sitzung auf dem Pi, "was ich seh funktioniert". Kein Protokoll, keine Einzelheiten.
- Meilenstein 1, erster Start, 19.12.2026: `target/debug/mimir` unter eigenem Xvfb zeigt ein Pane mit Bash-Prompt und Cursor (Bildschirmfoto geprüft).
