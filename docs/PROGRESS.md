# Fortschritt

## Stand
Aktueller Meilenstein: 0
Letzter Durchlauf: 18. Dezember 2026, Workspace angelegt und Probe 2 Teilschritt 1 (Gitter, Auswahl, Kopierregeln ohne Fenster) erledigt.

## In Arbeit
- Probe 2 (Terminal-Element auf GPUI mit eigener Auswahl), zerlegt in:
  1. [x] `mimir-term`: Gitter über `alacritty_terminal`, eigene Auswahl, Kopierregeln; Abnahmetest 1 und 2 auf Gitter-Ebene.
  2. [ ] `mimir-ui`: GPUI als Abhängigkeit (`gpui = "=0.3.0"`, `gpui_platform` wie in `probe/Cargo.toml`), Terminal-Element, das die Zeilen aus `Terminal::row_text` zeichnet und die Auswahl hervorhebt.
  3. [ ] Maus: Drücken/Ziehen/Loslassen auf Zellen abbilden, Ziehen über den Rand scrollt in den Verlauf (`scroll_display` + `viewport_to_grid`).
  4. [ ] Prototyp-Programm mit lokalem PTY oder eingespeister Ausgabe; Abnahmetest 1 und 2 im Prototyp, Start unter Xvfb mit Software-Rendering, Bildschirmfoto; Eintrag in `PROBE-RESULTS.md`, Häkchen setzen.

## Erledigt (neueste zuerst)
- 18.12.2026 Probe 2, Teilschritt 1 und Cargo-Workspace: `mimir-term` mit `Terminal`, `Selection`, `GridPoint`; 13 Tests in `crates/mimir-term/tests/copy_rules.rs`.

## Erkenntnisse
- `. "$HOME/.cargo/env"` vor jedem cargo-Aufruf. Netzwerk zu crates.io geht.
- Cargo 1.100 warnt bei ungenutzten Abhängigkeiten (auch in `[workspace.dependencies]`); interne Crates deshalb erst eintragen, wenn sie benutzt werden.
- `alacritty_terminal` 0.26.0: `Term::new(Config, &impl Dimensions, VoidListener)`, Parser ist `alacritty_terminal::vte::ansi::Processor` (`advance(&mut term, bytes)`). `Term::bounds_to_string(start, end)` lässt den Umbruch bei `WRAPLINE` schon weg und behandelt Tabs und breite Zeichen; Mimir entfernt danach nur noch Leerzeichen am Ende jeder Zeile. Zeilen im Verlauf haben negative Nummern (`Line(-1)` ist die zuletzt herausgescrollte).
- Leerzeichen mit Hintergrundfarbe zählen für das Gitter als Inhalt; ohne eigenes Abschneiden blieben sie in der Kopie.
- Noch nicht umgesetzt (Meilenstein 1, nicht Probe 2): Rahmenzeichen von Agenten-Boxen entfernen, "Ausgabe des letzten Befehls kopieren" (braucht Befehlsgrenzen). In der Probe steht `Terminal::all_text()` für "per Befehl kopieren".
- Vorhanden: `tmux`, `Xvfb`, `xsel`, `grim`. Nicht gefunden: `weston`, `sway`, `cage`, `wl-copy`, `xclip`. Ein unsichtbarer Wayland-Server fehlt also; für Probe 4 und den Gesamt-App-Test unter Wayland ist das eine Frage an den Nutzer (Systempaket).
- Git-Identität ist nur lokal im Repository gesetzt (`andlouda`); der Nutzer kann sie ändern.

## Nachweise
- (noch keine)
