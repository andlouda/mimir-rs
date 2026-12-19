# Fortschritt

## Stand
Aktueller Meilenstein: 1
Letzter Durchlauf: 19. Dezember 2026. Der Nutzer hat vorgegeben: nicht an Fragen anhalten, selbst nach "Sicherheit und Stabilität zuerst" entscheiden. Meilenstein 0 ist bis auf zwei Punkte fertig, die sein Ja brauchen (Remote für die CI, Einreichen des Fehlerberichts); die Abnahme von Meilenstein 0 durch den Nutzer steht aus. Meilenstein 1 hat begonnen.

## In Arbeit
- Lokale Panes über PTY: `mimir-proto` bekommt Pane-Kennung und die ersten Nachrichten, `mimir-core` startet eine Shell in einem PTY (`pty-process`, `tokio`), liefert die Ausgabe als Ereignisse und nimmt Eingabe und Größenänderung an. Tests zuerst, gegen echte Programme (`printf`, `cat`, `stty size`).

## Wartet auf den Nutzer (hält nichts auf)
- CI: `.github/workflows/ci.yml` und `ci/run-in-container.sh`. Der Workflow lief noch nie; es fehlt ein Remote.
- V3D-Fehlerbericht: Entwurf in `probe/v3d-bug-report.md`, nicht eingereicht.
- Versuch zu Probe 6 mit der Anmeldung des Nutzers: erste Aufgabe von Meilenstein 4.

## Erledigt (neueste zuerst)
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
- (noch keine)
