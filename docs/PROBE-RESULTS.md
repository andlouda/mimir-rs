# Ergebnisse der Technik-Proben

Jede Probe aus Meilenstein 0 bekommt hier einen Eintrag: Datum, Befehl, Beobachtung, Entscheidung.

## Probe 1: GPUI auf dem Raspberry Pi 5

**Datum:** 18. Dezember 2026
**Rechner:** Raspberry Pi 5, 4 Kerne, 16 GB, NVMe, Debian 12 (bookworm), GCC 12.2.0, Mesa 24.2.8, Wayland
**Rust:** 1.100.1
**Programm:** `probe/` (GPUI 0.3.0, Fenster mit 20.000 Zeilen Monospace-Text in einer `uniform_list`)

### Ergebnis

GPUI läuft auf dem Pi sauber und sehr flüssig mit Software-Rendering. Über die Pi-GPU zeichnet es beim Scrollen fehlerhaft.

| Zeichenweg | Start | Beobachtung |
| --- | --- | --- |
| Vulkan auf der Pi-GPU (V3D 7.1.10.2, Treiber V3DV) | `cargo run --release` | Fenster öffnet. Beim Scrollen mit der Maus im Fenster bleiben alte Zeilen stehen und überlagern neue. Verlässt die Maus das Fenster, wird korrekt neu gezeichnet. Fenstergröße ändern ist in Ordnung. |
| Vulkan mit Software-Rendering (llvmpipe, LLVM 15.0.6) | `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.aarch64.json cargo run --release` | Sauber, sehr flüssig. |
| OpenGL (alle Vulkan-Treiber ausgeblendet) | `VK_ICD_FILENAMES=/dev/null cargo run --release` | Startet nicht: `Failed to create surface for any enabled backend`. |
| X11 statt Wayland | `WAYLAND_DISPLAY= cargo run --release` | Fenster öffnet. Ob die Artefakte dort ebenfalls auftreten, wurde nicht festgehalten. |
| Fertiger Zed-Build | `curl -f https://zed.dev/install.sh \| sh`, dann `zed --foreground` | Startet nicht: `libgcc_s.so.1: version GCC_14.0 not found`. |

### Meldungen des Renderers

```text
Found 2 GPU adapter(s):
  - V3D 7.1.10.2 (vendor=0x14e4, device=0x55701c33, backend=Vulkan, type=IntegratedGpu)
  - llvmpipe (LLVM 15.0.6, 128 bits) (vendor=0x10005, device=0x0000, backend=Vulkan, type=Cpu)
Testing adapter: V3D 7.1.10.2 (Vulkan)...
WARN Dual-source blending not available on this GPU. Subpixel text antialiasing will be disabled.
Selected GPU (passed configuration test): V3D 7.1.10.2 (Vulkan)
```

Die Warnung zu "org.a11y.Bus" (zbus) betrifft nur die Bedienungshilfen-Schnittstelle.

### Was nicht funktioniert hat

- `MESA_VK_DEVICE_SELECT=10005:0` wählt llvmpipe nicht aus; GPUI nimmt weiter V3D.
- GPUI kennt `GPUI_DEVICE_ID` (vierstellige PCI-ID in Hex) zur GPU-Wahl. Das wurde nicht ausprobiert.

### Bauzeiten

- Erster vollständiger Release-Build: 12 Minuten 34 Sekunden.
- Neubau nach einer Änderung an `main.rs`: 6,79 Sekunden.

### Entscheidung

- GPUI bleibt die Oberfläche.
- Mimir bekommt eine Einstellung und einen Startschalter für den Zeichenweg. Auf der Pi-GPU (V3D) ist Software-Rendering der Standard.
- Das Probe-Programm geht als Minimalfall für einen Fehlerbericht an das GPUI-Projekt (noch nicht geschehen).
- Release-Builds entstehen auf Debian 12.

### Noch offen

- Software-Rendering mit vielen Panes, großem Fenster und Hintergrundbild, während Agenten den Prozessor belasten.
- Derselbe Test auf x86-64 mit einer gewöhnlichen GPU.
- Ob ein neuerer Mesa-Treiber den Fehler behebt (auf dem Rechner standen 200 Paket-Updates aus).

## Probe 7: `#[gpui::test]` ohne Fenster

**Datum:** 18. Dezember 2026
**Programm:** `crates/mimir-ui/tests/headless_probe.rs` (GPUI 0.3.0 mit dem Feature `test-support` als Dev-Abhängigkeit)

### Befehl

```sh
env -u WAYLAND_DISPLAY -u DISPLAY -u XDG_SESSION_TYPE XDG_RUNTIME_DIR="$(mktemp -d)" \
  cargo test -p mimir-ui --test headless_probe
```

Das leere `XDG_RUNTIME_DIR` schließt aus, dass der Test heimlich den laufenden Wayland-Server findet.

### Beobachtung

- Der Test öffnet über `TestAppContext::add_window_view` ein Testfenster mit einer Ansicht, schickt mit `simulate_click` zwei Mausklicks und liest den Zähler der Ansicht: 0, 1, 2. Ergebnis: `1 passed`, Laufzeit unter 0,01 Sekunden.
- Es läuft kein Bildschirm-Server und kein Vulkan-Treiber mit; das Testfenster ist GPUIs `TestWindow`.
- Erster Debug-Build von GPUI für den Test: 3 Minuten 18 Sekunden. Neubau nach einer Änderung am Test: rund 9 Sekunden.
- Das Feature `test-support` verändert in GPUI auch Code außerhalb der Tests (zum Beispiel `executor.rs`). Es darf deshalb nur als Dev-Abhängigkeit aktiv sein, nie im ausgelieferten Programm.

### Entscheidung

- Oberflächentests laufen wie geplant mit `#[gpui::test]` in `cargo test`, ohne Bildschirm-Server.
- `gpui` mit `test-support` steht nur unter `[dev-dependencies]`. Probe-Programme mit echtem Fenster liegen in `probe/` und nicht als Beispiele in `mimir-ui`, weil Beispiele die Dev-Abhängigkeiten mitbekommen.

### Nachtrag aus Probe 2

- Die Testumgebung liefert keine echten Schriftmaße, sondern feste Platzhalter (Zeichenbreite 0,6 der Schriftgröße). Tests leiten Positionen deshalb aus der Geometrie ab, die das Element meldet.

## Probe 2: Terminal-Element auf GPUI mit eigener Auswahl

**Datum:** 19. Dezember 2026
**Programme:** GPUI 0.3.0, `alacritty_terminal` 0.26.0, Xvfb, labwc 0.8.4 ohne Bildschirm, Software-Rendering (llvmpipe)
**Code:** Element und Ansicht in `crates/mimir-ui/src/terminal.rs`, Tests in `crates/mimir-ui/tests/terminal_selection.rs`, Prototyp mit Fenster in `probe/src/bin/terminal.rs`

### Befehl

```sh
cargo test -p mimir-ui                      # 9 Tests mit simulierter Maus, ohne Fenster
cd probe && CARGO_TARGET_DIR=../target cargo build --bin terminal && cd ..
probe/terminal-probe.sh all                 # echtes Fenster unter Xvfb und unter labwc
```

### Beobachtung

Das Element zeichnet die Zeilen aus dem Gitter von `mimir-term`, dazu Auswahl und Cursor. Die Auswahl gehört der Ansicht und steht in Gitter-Koordinaten (negative Zeilen liegen im Verlauf); das Programm im Pane sieht die Maus nicht.

| Prüfung | Ohne Fenster (`#[gpui::test]`) | Fenster unter X11 | Fenster unter Wayland |
| --- | --- | --- | --- |
| Abnahmetest 1: 300 Zeichen in 80 Spalten, über vier Zeilen gezogen | eine Zeile, 300 Bytes | Zwischenablage und Primary: 300 Bytes gleich | ebenso |
| Abnahmetest 2: 5.000 Zeilen, am Ende gedrückt und über den oberen Rand gezogen | byte-gleich | Zwischenablage und Primary: 562.099 Bytes gleich | ebenso |

- **Ziehen in den Verlauf:** Solange der Zeiger bei gehaltener Taste außerhalb des Panes steht, scrollt die Ansicht alle 50 ms, je weiter weg desto schneller, höchstens eine Bildschirmhöhe je Schritt. Die 8.771 Gitterzeilen der 5.000 Zeilen waren im Fenster nach 19 Sekunden durchlaufen.
- **Echte Schrift:** DejaVu Sans Mono mit 14 px ergibt Zellen von 8,43 mal 18 px. Umlaute, `✓`, `→` und `│` stehen im Raster (Bildschirmfotos unter `target/probe2/`).
- **Im Prototyp gelesen hat ein fremdes Programm:** Zwischenablage und Primary Selection holt `probe/clipboard-helper.py` ab, nicht GPUI selbst.
- **Weitere Tests ohne Fenster:** Ziehen unter den unteren Rand scrollt zurück, Rückwärts-Ziehen, Hervorhebung je Zeile, Klick ohne Bewegung wählt nichts, Mausrad nach Tastendruck, Strg+Shift+C, verpasstes Loslassen.
- **Eigenheiten von GPUI,** die das Element berücksichtigt: Maus-Listener gelten fensterweit und nur für ein Bild; `capture_pointer` überlebt kein Neuzeichnen, deshalb liegt der Zustand des Ziehens in der Ansicht; `is_hovered` ist nach jedem Tastendruck falsch, das Mausrad fragt deshalb `should_handle_scroll`; nichts wird von selbst auf das Element beschnitten.
- **Grenze des Prototyps:** Die Mausereignisse gehen an der Stelle in GPUI hinein, an der die Plattform-Schicht ihre abgibt (`Window::dispatch_event`). Ob X11 und Wayland Bewegungen weiter liefern, wenn der Zeiger bei gehaltener Taste das Fenster verlässt, ist damit nicht gemessen; ein Werkzeug für echte Mauseingabe fehlt auf dem Rechner.

### Entscheidung

- GPUI bleibt die Oberfläche. Ein eigenes Terminal-Element mit eigener Auswahl ist lösbar; die Notlösung Tauri ist für diesen Punkt vom Tisch.
- Die Auswahl liegt in der Ansicht und in Gitter-Koordinaten, das Scrollen beim Ziehen läuft über einen Zeitgeber. Markieren kopiert beim Loslassen in Zwischenablage und Primary Selection.
- Oberflächentests laufen mit `#[gpui::test]` und leiten Positionen aus der Geometrie des Elements ab, weil die Testumgebung nur Platzhalter-Schriftmaße hat.

### Noch offen

- Echte Zeigerereignisse vom Bildschirm-Server, vor allem außerhalb des Fensters bei gehaltener Taste: erledigt am 19. Dezember 2026 im Gesamt-App-Test von Meilenstein 1 (`e2e/run.sh`). Unter Xvfb (XTEST) und unter labwc ohne Bildschirm (virtueller Zeiger) kommen die Bewegungen bei gehaltener Taste auch außerhalb des Fensters an; die Ansicht scrollt dabei von selbst durch 8.772 Zeilen in rund 29 Sekunden. Ein echter Bildschirm mit echter Maus ist damit nicht gemessen.
- Breite Zeichen (CJK, Emoji) im Raster, Farben und Attribute, Anpassen des Gitters an die Pane-Größe, Auswahl bei laufender Ausgabe, Shift+Ziehen bei Programmen mit Mausmodus. Alles Meilenstein 1.
- Geschwindigkeit bei viel Ausgabe und mit vielen Panes unter Software-Rendering: nicht gemessen.

### Nachtrag: Gitter mit einer Spalte

Beim Durchgehen von Unicode-Randfällen am 19. Dezember 2026 zeigte sich: `alacritty_terminal` 0.26.0 verträgt kein Gitter, das nur eine Spalte breit ist. Ein breites Zeichen (zum Beispiel `日`) bricht dort mit einem Indexfehler ab. Wird ein Gitter mit breiten Zeichen auf eine Spalte verkleinert, belegt der Umbruch Speicher ohne Ende: 14 GB in rund drei Minuten, bis der Kernel den Prozess beendete. Ab zwei Spalten bleibt der Text beim Verkleinern und Vergrößern erhalten.

- `mimir_term::Terminal` hält deshalb mindestens zwei Spalten und eine Zeile (`crates/mimir-term/tests/tiny_grid.rs`). Meilenstein 1 muss das beim Anpassen des Gitters an sehr schmale Panes berücksichtigen.
- Alle von cargo gestarteten Programme bekommen höchstens 4 GB Adressraum (`.cargo/config.toml`). Ein Gegenversuch, der bis zu 6 GB anfordert, wurde bei 3.840 MB abgewiesen.

## Probe 3: Textauswahl über Markdown

**Datum:** 19. Dezember 2026
**Programme:** GPUI 0.3.0, `pulldown-cmark` 0.13.6, Xvfb, labwc 0.8.4 ohne Bildschirm, Software-Rendering (llvmpipe)
**Code:** Dokumentmodell in `crates/mimir-ui/src/markdown/document.rs`, Ansicht in `crates/mimir-ui/src/markdown/view.rs`, Tests in `crates/mimir-ui/tests/markdown_selection.rs`, Prototyp mit Fenster in `probe/src/bin/markdown.rs`

### Befehl

```sh
cargo test -p mimir-ui                      # 6 Tests am Dokumentmodell, 9 mit simulierter Maus
cd probe && CARGO_TARGET_DIR=../target cargo build --bin markdown && cd ..
probe/markdown-probe.sh all                 # echtes Fenster unter Xvfb und unter labwc
```

### Beobachtung

Der Weg: Die Antwort wird in Blöcke zerlegt (Absatz, Überschrift, Codeblock, Listenpunkt, Zitat, Tabellenzeile). Jeder Block hält den angezeigten Text ohne Markdown-Zeichen und die formatierten Bereiche darin. GPUIs eigenes Textelement (`StyledText`) setzt und umbricht den Text; sein `TextLayout` bildet eine Zeigerposition auf eine Stelle im Text ab. Die Auswahl gehört der Ansicht und läuft über Blockgrenzen. Kopiert wird aus dem Dokument, nicht vom Bildschirm.

| Prüfung | Ohne Fenster (`#[gpui::test]`) | Fenster unter X11 | Fenster unter Wayland |
| --- | --- | --- | --- |
| Abnahmetest 3: Codeblock mit Einrückung, Leerzeile, Tabulator und einer Zeile, die im Block umbricht, mit der Maus ausgewählt | byte-gleich zur Quelle | Zwischenablage und Primary: 465 Bytes gleich | ebenso |

Im Fenster hat ein fremdes Programm (`probe/clipboard-helper.py`) die Zwischenablage gelesen; die Vergleichsdatei schneidet ein Python-Einzeiler ohne Markdown-Parser aus der Quelle.

Weitere Tests ohne Fenster: Formatierung (fett, kursiv, Code, Link) bringt keine Zeichen in die Kopie; ein weicher Umbruch im Absatz bringt keinen Zeilenumbruch; Auswahl über mehrere Blöcke in beide Richtungen; die Einfügemarke springt ab der Mitte eines Zeichens hinter das Zeichen; Hervorhebung; Klick ohne Bewegung wählt nichts; Strg+C und Strg+Shift+C; Ziehen über den Rand der Ansicht hinaus.

Was beim Bauen auffiel:

- `TextLayout::index_for_position` liefert das Zeichen unter dem Zeiger (oder das nächste, wenn der Zeiger daneben liegt), keine Einfügemarke. Das Runden auf die nächste Marke macht die Ansicht selbst.
- Die Maus-Listener eines `div` feuern nur, solange der Zeiger darüber steht. Für das Ziehen über den Rand registriert ein kleines eigenes Element fensterweite Listener, wie beim Terminal-Element.
- Die Abfragen an `TextLayout` brechen ab, wenn der Block noch nie gesetzt wurde. Die Ansicht fragt deshalb nur Layouts des letzten gezeichneten Bildes.
- Hervorhebung der Auswahl und Formatierung laufen über dieselbe Liste von Bereichen (`with_highlights`); sie dürfen sich nicht überlappen und werden vorher zerlegt.
- Bildschirmfoto (`target/probe3/`): Überschrift, Fettdruck, Code im Text, Link, Codeblock mit Festbreitenschrift und Einrückung, Liste und Tabellenzeilen sind lesbar. Kursiv erscheint aufrecht, weil das Paket `fonts-dejavu-core` keinen kursiven Schnitt enthält. Ein Tabulator wird schmaler gezeichnet als acht Spalten; die Kopie enthält ihn unverändert.

### Entscheidung

- GPUI bleibt die Oberfläche. Textauswahl über formatiertem Text ist mit Bordmitteln lösbar; es braucht weder eine fremde Komponentenbibliothek noch die Notlösung Tauri.
- Agenten-Antworten werden mit `pulldown-cmark` zerlegt (Version fest gepinnt) und über das eigene Dokumentmodell angezeigt, ausgewählt und kopiert.
- Markieren kopiert auch hier sofort in Zwischenablage und Primary Selection, wie im Terminal.

### Noch offen

- Für das Agent-Panel in Meilenstein 3: Kopierknopf am Codeblock, Scrollen beim Ziehen über den Rand einer langen Antwort, Links anklickbar, Tabellen als Tabellen, Doppelklick wählt ein Wort.
- Sehr lange Antworten: Jeder Block wird in jedem Bild neu gesetzt. Nicht gemessen.
- Echte Zeigerereignisse vom Bildschirm-Server: dieselbe Grenze wie in Probe 2.
- Eine Schrift mit kursivem Schnitt als Standard oder Abhängigkeit des Pakets.

## Probe 4: Zwischenablage unter Wayland und X11

**Datum:** 19. Dezember 2026
**Programme:** GPUI 0.3.0 (`probe/src/bin/clipboard.rs`), Xvfb (X.Org 1.21.1.7), labwc 0.8.4 ohne Bildschirm (`WLR_BACKENDS=headless`, Renderer pixman), xsel
**Gegenstelle:** `probe/clipboard-helper.py`, ein eigener Client für X11 und Wayland nur mit der Python-Standardbibliothek, weil `wl-copy`, `wl-paste` und `xclip` auf dem Rechner fehlen. Er teilt keinen Code mit GPUI.

### Befehl

```sh
cd probe && CARGO_TARGET_DIR=../target cargo build --bin clipboard && cd ..
probe/clipboard-probe.sh all        # oder: x11, wayland
```

Das Skript startet einen eigenen Xvfb und ein eigenes labwc mit leerer Umgebung, eigenem `HOME` und eigenem `XDG_RUNTIME_DIR`. Die Sitzung und die Zwischenablage des Nutzers bleiben unberührt. Jede Übertragung geht über eine Prozessgrenze und wird mit `cmp` verglichen; ein Lesen im schreibenden Prozess beweist nichts, weil GPUI es aus der eigenen Kopie beantwortet.

### Beobachtung

| Übertragung | X11 | Wayland |
| --- | --- | --- |
| Text, GPUI schreibt, Gegenstelle liest (43 Bytes mit Umlauten, Tab, breiten Zeichen) | gleich | gleich |
| Text, Gegenstelle schreibt, GPUI liest | gleich | gleich |
| 5.000 Zeilen (338.834 Bytes), beide Richtungen | gleich | gleich |
| Primary Selection, beide Richtungen | gleich | gleich |
| PNG 64x48 (6.363 Bytes) und 700x500 (1.050.888 Bytes), GPUI liest | gleich | gleich |
| PNG, GPUI schreibt | **geht nicht** | **geht nicht** |
| Text zwischen zwei GPUI-Prozessen | gleich | gleich |
| Stückweise Übertragung (INCR), GPUI liest Text und PNG | gleich | entfällt |
| Text mit `xsel`, beide Richtungen | gleich | entfällt |
| Leere Zwischenablage | "nichts vorhanden" | "nichts vorhanden" |

24 Prüfungen bestanden, keine fehlgeschlagen, 4 Lücken (PNG schreiben).

- **Bilder schreiben kann GPUI 0.3.0 nicht.** `write_to_clipboard` legt nur den Text eines Eintrags ab (X11: `set_text(item.text())` in `gpui_platform_linux`, `x11/client.rs`). Angeboten werden unter X11 `UTF8_STRING`, `text/plain;charset=utf-8` und `text/plain;charset=UTF-8`, unter Wayland `text/plain;charset=utf-8`, `UTF8_STRING` und `text/plain`. Im eigenen Prozess meldet GPUI das Bild trotzdem als vorhanden.
- **Wayland verlangt eine Eingabe.** Ohne vorherigen Tastendruck oder Mausklick im Fenster setzt GPUI die Auswahl nicht: Das Programm bleibt ohne Besitz der Auswahl, andere Programme sehen nichts, und GPUI schreibt nur eine Warnung ins Log. Mit einem Tastendruck (im Versuch über eine virtuelle Tastatur) klappt es.
- **X11 ohne Fenstermanager:** Das Fenster wird nie als aktiv gemeldet; die Zwischenablage geht trotzdem.

### Entscheidung

- GPUIs Zwischenablage reicht für das, was die Spezifikation verlangt: Text kopieren und einfügen, Primary Selection, und ein Bild aus der Zwischenablage lesen, um es zum Host hochzuladen.
- Bilder in die Zwischenablage schreiben verlangt die Spezifikation nicht und wird nicht gebaut. Käme der Bedarf, bräuchte Mimir dafür eigenen Code neben GPUI.
- Mimir setzt die Zwischenablage nur aus der Behandlung eines Tastendrucks oder Mausklicks im eigenen Fenster. Kopieren beim Markieren erfüllt das von selbst. Eine Aktion ohne Eingabe im Fenster (Steuerschnittstelle, eingebaute KI) kann unter Wayland nicht kopieren; die Steuerschnittstelle im Testmodus fragt deshalb Mimirs eigenen Stand ab, und der Gesamt-App-Test prüft die echte Zwischenablage mit der Gegenstelle aus dieser Probe.
- Tests der Zwischenablage brauchen immer einen zweiten Prozess.

### Noch offen

- x86-64 und andere Wayland-Server als labwc (GNOME, KDE); dort fehlt der Gegenstelle möglicherweise das Protokoll, mit dem sie liest und schreibt.
- Lesen unter Wayland ohne Fokus: nicht gemessen. Im Versuch hatte das lesende Fenster den Fokus.
- Dateilisten in der Zwischenablage (für "Datei per Drag auf den Host" nicht nötig), Zwischenablage-Manager, sehr große Bilder.

## Probe 5: tmux-Steuermodus mit Claude Code

**Datum:** 19. Dezember 2026
**Programme:** tmux 3.3a (Debian 12), Claude Code 2.1.353, `alacritty_terminal` 0.26.0 (Parser `vte` 0.15.0)
**Tests:** `crates/mimir-term/tests/tmux_control.rs`, `tests/split_feed.rs`, `tests/sync_update.rs`

### Befehl

```sh
cargo test -p mimir-term                                                 # 10 tmux-Tests, laufen immer mit
cargo test -p mimir-term --test tmux_control -- --ignored --nocapture    # echtes Claude Code, von Hand
```

Jeder Test startet einen eigenen tmux-Server (`tmux -L mimir-probe-<pid>-<n> -f /dev/null`) mit leerer Umgebung, hängt sich mit `-C` an, dekodiert `%output` und schreibt die Bytes in `mimir_term::Terminal`. Verglichen wird mit den Quelldaten und mit tmux' eigenem Gitter (`capture-pane`). Der Server des Nutzers und seine Konfiguration bleiben unberührt. 40 Durchläufe hintereinander ohne Fehler.

### Beobachtung

| Fall | Ergebnis |
| --- | --- |
| 5.000 Zeilen (Abnahmetest 2 durch tmux) | vollständig und byte-gleich im Rohstrom und im Gitter: 567.100 Bytes in rund 400 `%output`-Meldungen, davon 33 mitten in einem Zeichen geteilt |
| Zeile mit 300 Zeichen bei 80 Spalten (Abnahmetest 1 durch tmux) | bleibt eine Zeile, getippt und von einem Programm ausgegeben |
| `less` (und `vim`, wenn vorhanden) auf dem alternativen Bildschirm | nach jedem Schritt gleich wie in tmux |
| Attrappe einer Vollbild-Agenten-Oberfläche (alternativer Bildschirm, Maus, Fokus, geklammertes Einfügen, synchronisierte Ausgabe, Scroll-Bereich, Farben, breite Zeichen) | Darstellung gleich wie in tmux; Mausklick, Fokus und ein Einfügen von 40 Zeilen kommen über `send-keys -H` byte-gleich beim Programm an |
| Attrappe eines Agenten, der wie Claude Code ohne alternativen Bildschirm zeichnet (Bereich unten wird gelöscht und neu gezeichnet, fertige Zeilen wandern in den Verlauf) | an beliebigen Zeitpunkten gleich wie in tmux; der Verlauf enthält nur die fertigen Zeilen |
| Größe ändern mit `refresh-client -C` | das Programm sieht die neue Größe nach 2 bis 250 ms; `%layout-change` markiert die Stelle im Strom, an der Mimirs Gitter folgen muss |
| Wieder anhängen nach Abbruch | der neue Client bekommt keine alte Ausgabe; Verlauf, Bildschirm und Cursor lassen sich mit einer Befehlszeile (`display-message` und viermal `capture-pane`) holen, ohne dass dazwischen Ausgabe verloren geht oder doppelt ankommt |
| Wieder anhängen, während `less` läuft | alternativer Bildschirm und der gesicherte Hauptbildschirm werden beide wiederhergestellt |
| Claude Code 2.1.353, Startbildschirme (Farbschema, Anmeldeart) mit Wegwerf-`HOME` | 16 Vergleiche mit tmux ohne Abweichung, Verlauf danach gleich; eingeschaltete Modi: 25, 2004, 2031, 1004, 7; kein alternativer Bildschirm |

Vier Dinge, die die Umsetzung wissen muss:

1. **Zeichenverlust im Parser.** `vte` 0.15.0 verliert ein Zeichen, wenn ein Block nach dem ersten Byte eines Zwei-Byte-Zeichens endet (aus "ü ✓" wird "ü✓"). Das betrifft jede Quelle, auch ein lokales PTY. `Terminal::feed` hält deshalb ein unvollständiges Zeichen am Blockende zurück; `tests/split_feed.rs` prüft alle Schnittstellen.
2. **Synchronisierte Ausgabe.** Zwischen `CSI ? 2026 h` und `CSI ? 2026 l` hält der Parser die Ausgabe absichtlich zurück, tmux 3.3a wendet sie sofort an. Die Gitter unterscheiden sich in dieser Zeit mit Absicht. Der Parser beendet eine offene Aktualisierung nicht von selbst: Der Besitzer muss nach 150 ms `stop_sync` aufrufen, sonst bleibt das Gitter stehen, wenn ein Programm mittendrin abbricht. Das ist noch nicht gebaut; `Terminal::sync_update_pending` zeigt den Zustand an.
3. **Antwortblöcke zuordnen.** Der Block des Startbefehls (`new-session`, `attach-session`) kommt meist zuerst, in einem von 40 Versuchen aber erst nach der Antwort auf den ersten getippten Befehl. Das letzte Feld der Zeile `%begin <Zeit> <Nummer> <Flags>` unterscheidet sie: 1 für getippte Befehle, 0 für den Startbefehl.
4. **Verlaufsgrenze.** tmux behält standardmäßig 2.000 Zeilen. Nach einem Abbruch lässt sich nur das wiederherstellen. Mimir muss `history-limit` setzen, bevor es das Pane anlegt.

### Entscheidung

- Der Steuermodus ist der Weg für Sitzungen mit tmux. Der Rückfall auf das Verfahren der Go-Version entfällt.
- tmux zeichnet im Steuermodus nichts; Maus, Auswahl und Verlauf liegen damit allein bei Mimir, wie in der Spezifikation verlangt.
- Mimir setzt für seine Sitzungen `history-limit` passend zum eigenen Verlauf und füllt das Gitter nach dem Wiederanhängen aus tmux.
- Eingabe geht als Bytes über `send-keys -H`, Größenänderung über `refresh-client -C`.

### Noch offen

- Claude Code in einer angemeldeten Sitzung (laufende Antwort, Tool-Ausgaben, lange Sitzung) und OpenCode. Das braucht die echte Anmeldung des Nutzers und gehört zur selben Zustimmung wie der Versuch aus Probe 6.
- Zeitablauf für synchronisierte Ausgabe (Punkt 2) in Meilenstein 1.
- Andere tmux-Versionen als 3.3a; welche Mindestversion Mimir verlangt.
- Verhalten über SSH und bei langsamer Verbindung (Meilenstein 2).

### Nachtrag: Flusskontrolle (19. Dezember 2026)

**Befehl:** `cargo test -p mimir-core --test tmux -- a_flood a_pane_that_tmux_paused a_session_whose_output` gegen tmux 3.3a, dazu derselbe Flut-Test mit abgeschalteter Pausen-Einstellung (Gegenprobe im Code, nicht eingecheckt).

**Beobachtung:**

- Ein Programm schreibt ohne Ende, der Empfänger von Mimir liest nicht. tmux tut dann eines von zwei Dingen, je nach Zeitablauf: Es hört auf, vom Programm zu lesen (das Programm steht nach 3000 bis 9000 Zeilen), oder es liest weiter.
- Liest es weiter und ist `pause-after` nicht gesetzt, behält tmux die gesamte Ausgabe im Speicher: Im Versuch kamen alle 41 MB der Flut später beim Empfänger an. Das wächst ohne Grenze.
- Mit `refresh-client -f pause-after=1` gibt tmux nach einer Sekunde Rückstand auf (`%pause`), verwirft das Zurückgehaltene und liest weiter vom Programm. Nach `refresh-client -A '%N:continue'` kommt die Ausgabe wieder; was dazwischen lag, steht nur noch in Verlauf und Bildschirm von tmux.
- Eine Pause lässt sich von außen auslösen (`refresh-client -t <client> -A '%N:pause'`); damit ist der Weg ohne Zufall prüfbar.

**Entscheidung:**

- Mimir setzt `pause-after=1` für jede Sitzung. Ein tmux, das die Einstellung ablehnt, wird nicht benutzt (Fehler statt Betrieb ohne Grenze); das verlangt tmux ab 3.2.
- Nach einer Pause wartet Mimir, bis der Empfänger alles Anstehende abgenommen hat, setzt dann fort und baut das Gitter neu auf: Zurücksetzen (`ESC c`), danach Verlauf und Bildschirm aus tmux wie beim Wiederanhängen. Solange der Empfänger mitliest, kommt die Ausgabe Byte für Byte und ohne Zurücksetzen an.
- Der Speicher ist damit auf beiden Seiten begrenzt: bei Mimir 64 Stücke zu höchstens 64 KiB, bei tmux, was das Programm in etwa einer Sekunde schreibt.

**Noch offen:**

- Gelöst am 19. Dezember 2026: Nach dem Zurücksetzen (wie nach dem Wiederanhängen) kennt Mimir die Modi des Programms nicht mehr, darunter geklammertes Einfügen; tmux gibt sie nicht her. Mimir lässt deshalb tmux einfügen (`set-buffer` in Stücken, Prüfung der Größe über `list-buffers`, dann `paste-buffer -p -r`, danach `delete-buffer`); tmux setzt die Klammern, wenn das Programm sie verlangt hat. Solange Mimir den Modus nicht selbst gesehen hat, fragt es vor mehrzeiligem Einfügen nach (eine Frage zu viel statt einer zu wenig). Nachweis: `crates/mimir-core/tests/tmux.rs` (10 Tests zum Einfügen, darunter 28 heikle Texte Byte für Byte und 1 MiB am Stück) und `crates/mimir-core/tests/core_tmux.rs` (4 Tests).
- Große Einfügungen in tmux-Sitzungen: `set-buffer -a` kopiert bei jedem Stück den ganzen Puffer; bei 8 MiB wären das rund 12.000 Befehle. Zu messen, ob tmux längere Befehlszeilen annimmt, oder die Größe für tmux-Panes zu begrenzen.
- Ein Programm, das länger als eine Sekunde schneller schreibt, als tmux weitergeben kann, wird auch bei lesendem Empfänger pausiert; die Ausgabe erscheint dann in Sprüngen.

## Probe 6: Hook-Verhalten im Automodus

**Datum:** 18. und 19. Dezember 2026
**Stand:** Abgeschlossen nach Dokumentenlage (Entscheidung vom 19. Dezember 2026, siehe "Entscheidung"). Der Versuch mit Claude Code ist entworfen und ohne Claude Code durchgespielt, aber nicht ausgeführt: Er liefe mit der echten Anmeldung des Nutzers und braucht dessen Zustimmung (siehe `docs/BLOCKED.md`). Er ist die erste Aufgabe von Meilenstein 4.
**Installierte Version:** `claude --version` meldet `2.1.353 (Claude Code)`.
**Quelle:** offizielle Claude-Code-Dokumentation unter `https://code.claude.com/docs/en/`, abgerufen am 18. Dezember 2026 als Markdown-Fassung (`<Seite>.md`): `hooks`, `hooks-guide`, `permissions`, `permission-modes`, `settings`, `settings-reference`, `headless`, `cli-reference`, `sub-agents`, `code-mode`, `claude-directory`, `env-vars`, `authentication`, `plugins/mods/overview`. Dazu `claude --help` lokal.

**Befehle:**

```sh
curl -sS -L -o hooks.md https://code.claude.com/docs/en/hooks.md   # ebenso für die anderen Seiten
claude --version
claude --help
```

Alle Zitate unten sind wörtlich; Verweise im Fließtext der Quelle sind weggelassen, Auslassungen mit `[...]` markiert. "Nicht belegt" heißt: in den genannten Seiten nicht gefunden. Am 19. Dezember 2026 wurden alle 50 Zitat-Abschnitte maschinell gegen die neu abgerufenen Seiten geprüft: jeder steht wörtlich auf der genannten Seite.

### Ergebnis in Kürze

| Frage | Antwort laut Dokumentation | Durch Versuch bestätigt |
| --- | --- | --- |
| Blockiert eine Ablehnung des Hooks auch bei abgeschalteter Rechteprüfung? | Ja, ausdrücklich für `bypassPermissions` und `--dangerously-skip-permissions`, und "in every permission mode" (also auch `auto`) | nein, steht aus |
| Wie lange darf der Hook warten? | Standard 600 Sekunden, je Hook über `timeout` (Sekunden) änderbar; eine Obergrenze ist nicht belegt | nein, steht aus |
| Was passiert bei Zeitablauf? | Ohne Zusatz läuft der Aufruf weiter. Mit `"onFailure": "block"` (ab Claude Code 2.1.295) wird er blockiert | nein, steht aus |
| Was passiert, wenn der Hook abstürzt oder fehlt? | Ohne Zusatz läuft der Aufruf weiter. Mit `"onFailure": "block"` wird er blockiert. Ausnahme: Klartext auf stdout mit Exit-Code 0 gilt nie als Fehler | nein, steht aus |
| Kann ein "allow" des Hooks Verbotsregeln aushebeln? | Nein. Es überspringt aber die Rückfrage und kann im Modus `auto` die Prüfung durch den Klassifizierer überspringen | nein, steht aus |

### Beobachtung

#### a) Wie ein PreToolUse-Hook ablehnt und was der Agent sieht

Zwei Wege, beide blockieren den Aufruf vor der Ausführung:

1. Exit-Code 0 und genau ein JSON-Objekt auf stdout mit `hookSpecificOutput.hookEventName = "PreToolUse"`, `permissionDecision = "deny"` und `permissionDecisionReason`.
2. Exit-Code 2; der Grund steht auf stderr.

> `"deny"` prevents the tool call. `"ask"` prompts the user to confirm.

> For `"deny"`, shown to Claude.

Quelle: https://code.claude.com/docs/en/hooks#pretooluse-decision-control (Felder `permissionDecision` und `permissionDecisionReason`)

> Claude Code reads the JSON decision, blocks the tool call, and shows Claude the reason.

> The hook can deny the call, but staying silent doesn't approve it.

Quelle: https://code.claude.com/docs/en/hooks#how-a-hook-resolves

> Exit with code 2 to block the action. On events that can block, Claude Code stops the action: a `PreToolUse` hook blocks the tool call, for example, and a `UserPromptSubmit` hook rejects the prompt.

> The message that comes with the block is your hook's stderr. If your hook also printed JSON that makes a blocking decision, Claude Code uses that decision's reason instead.

> With this script registered as a `PreToolUse` hook on `Bash`, a command that starts with `rm` is blocked, and Claude receives the hook's stderr as the tool's error, prefixed with the event name, the tool name, and the hook's command:

> PreToolUse:Bash hook error: [${CLAUDE_PROJECT_DIR}/.claude/hooks/no-rm.sh]: Blocked: rm commands are not allowed

Quelle: https://code.claude.com/docs/en/hooks#exit-code-2

Weitere Regeln, die den Entwurf betreffen:

> Print nothing but the JSON object to stdout.

Quelle: https://code.claude.com/docs/en/hooks#json-output

> When multiple PreToolUse hooks return different decisions, precedence is `deny` > `defer` > `ask` > `allow`.

Quelle: https://code.claude.com/docs/en/hooks#pretooluse-decision-control

Für Exit-Code 2 zusammen mit gültigem JSON:

> Blocking error. Claude Code still reads the fields, but a `PreToolUse` call stays blocked even if you return `"allow"` or `continue: false`.

Quelle: https://code.claude.com/docs/en/hooks#exit-code-output

Nicht belegt: der genaue Wortlaut, den der Agent bei einer Ablehnung per JSON liest (belegt ist nur, dass der Grund "shown to Claude" ist; das Format mit Präfix ist nur für Exit-Code 2 dokumentiert).

#### b) Hooks und Ablehnung in den Rechte-Modi

Die Modi heißen laut Hook-Eingabe `default` (in der Oberfläche "Manual"), `plan`, `acceptEdits`, `auto`, `dontAsk` und `bypassPermissions`. Die Dokumentation sagt für alle dasselbe:

> With a hook in a settings file or a plugin's `hooks/hooks.json` you can't loosen restrictions past what permission rules allow, and a hook's `"deny"` holds in every permission mode:

> a hook that returns `permissionDecision: "deny"` blocks the tool even in `bypassPermissions` mode or with `--dangerously-skip-permissions`. `PreToolUse` hooks fire before any permission-mode check, in every permission mode, including `dontAsk`. This lets you enforce policy that users can't bypass by changing their permission mode.

Quelle: https://code.claude.com/docs/en/hooks-guide#hooks-and-permission-modes

> PreToolUse hooks run before every tool call, whether or not it needs permission. PermissionRequest hooks run only when Claude Code is about to ask you for permission, or when it would otherwise auto-deny a call that can't prompt.

Quelle: https://code.claude.com/docs/en/hooks#permissionrequest-input

> A blocking hook also takes precedence over allow rules. A hook that exits with code 2 stops the tool call before permission rules are evaluated, so the block applies even when an allow rule would otherwise let the call proceed.

Quelle: https://code.claude.com/docs/en/permissions#precedence-among-rules-hooks-and-mods

Zur Einordnung von "Automodus": `--dangerously-skip-permissions` ist dasselbe wie der Modus `bypassPermissions`; `auto` ist ein eigener Modus mit Klassifizierer und inzwischen der Startmodus interaktiver Sitzungen.

> Skip permission prompts. Equivalent to `--permission-mode bypassPermissions`.

Quelle: https://code.claude.com/docs/en/cli-reference#cli-flags

> With Claude Code v2.1.283 or later, auto mode is the built-in starting permission mode for interactive terminal and VS Code sessions on every plan and provider.

Quelle: https://code.claude.com/docs/en/permission-modes#eliminate-prompts-with-auto-mode

Eine dokumentierte Einschränkung betrifft genau Rechner wie den Entwicklungsrechner (kein Organisations-Konto, keine verwalteten Einstellungen): Ein vom Nutzer installiertes Plugin mit eigenem Code ("mod") kann einen vom Hook blockierten Aufruf wieder freigeben.

> Your machine might lack managed settings and a `managed-mcp.json` file, and your session might not use `/login` credentials for a Team or Enterprise plan. In that setup, a mod can approve a call your `PreToolUse` hook blocked.

Quelle: https://code.claude.com/docs/en/hooks-guide#hooks-and-permission-modes

Nicht belegt: ob der Hook im Modus `auto` auch für Aufrufe läuft, die der Klassifizierer schon abgelehnt hat (die Prüfung auf dem Server kann vor dem Hook liegen).

#### c) Wartezeit des Hooks

> By default, a `command`, `http`, or `mcp_tool` hook can run for 600 seconds, a `prompt` hook for 30, and an `agent` hook for 60. To change a hook's limit, set its `timeout` field.

> When a `command`, `http`, or `mcp_tool` hook reaches its timeout, Claude Code cancels it and discards its output, unless it's a command hook running in the background with `async: true`. On most events, a timed-out hook renders no decision.

> On `PreToolUse`, a timed-out `command`, `http`, or `mcp_tool` hook doesn't block the tool call, except for hooks whose failure blocks the action. The call continues through the normal permission flow, so don't count on a stalled hook to act as a gate. To block the call when the hook times out, set `onFailure: "block"`.

Quelle: https://code.claude.com/docs/en/hooks#timeouts

Das Feld `timeout` steht je Hook-Eintrag in der Einstellungsdatei und zählt in Sekunden ("Seconds before canceling.", https://code.claude.com/docs/en/hooks#common-fields).

Folge für `bypassPermissions`: "normal permission flow" heißt dort, dass der Aufruf ohne Rückfrage ausgeführt wird. Ein Hook, der nur hängt, ist also kein Schutz.

Abweichung im "Code Mode" (interaktive Sitzungen, in denen der Agent Code schreibt, der Tools aufruft): Dort wird ein Aufruf bei Zeitablauf schon ohne Zusatz abgelehnt.

> by default, expect a refused tool call when a `PreToolUse` hook doesn't finish, and a call that can still run when the hook fails another way

Quelle: https://code.claude.com/docs/en/code-mode#code-mode-limitations

Nicht belegt: eine Obergrenze für `timeout` bei PreToolUse (eine Kappung auf 60 Sekunden ist nur für `SessionEnd` dokumentiert). Nicht belegt: was der Nutzer im Terminal des Agenten sieht, während der Hook wartet, und ob Esc das Warten abbricht.

#### d) Fehler des Hook-Prozesses

Grundregel: Alles außer Exit-Code 0 und 2 ist ein "non-blocking error", und der Aufruf läuft weiter.

> your hook exits with any other code, or fails in some other way, such as failing to start or printing invalid JSON. The action proceeds unless the hook is one whose failure blocks the action, such as a hook with its `onFailure` field set to `"block"`.

> Exit code 1 without valid JSON output is a non-blocking error unless the hook is one whose failure blocks the action. To enforce a policy, use `exit 2`.

Quelle: https://code.claude.com/docs/en/hooks#exit-code-output und https://code.claude.com/docs/en/hooks#other-exit-codes

Seit Claude Code 2.1.295 lässt sich das je Hook umdrehen:

> On most events, when a hook fails or times out, Claude Code still carries out the action. A policy hook with a wrong path or a crashing script then lets everything through. To block the action instead, set `"onFailure": "block"` on a `command`, `http`, or `mcp_tool` hook. Requires Claude Code v2.1.295 or later.

> With `"block"` set, a failure does what exit code 2 does on that event, except on `PermissionRequest`, where it denies the request. For example, a `PreToolUse` failure blocks the tool call and a `UserPromptSubmit` failure blocks the prompt.

> After a timeout, the message says `timed out` instead of `failed`. Without `onFailure` set, the same missing script is a non-blocking error and `ls` runs.

Quelle: https://code.claude.com/docs/en/hooks#block-the-action-when-a-hook-fails

Als Fehler zählen dort: Hook startet nicht (Programm fehlt), Exit-Code außer 0 und 2, HTTP-Fehler, MCP-Fehler, Zeitablauf, ungültige Ausgabe. Bei der Ausgabe gibt es eine Lücke:

> the JSON output can't be parsed or fails schema validation. For an HTTP hook, a 2xx body that is neither empty nor a JSON object also counts. Plain-text stdout from a command hook isn't a failure

Quelle: https://code.claude.com/docs/en/hooks#block-the-action-when-a-hook-fails

> Output that doesn't start with `{`, or that starts with `{` and doesn't end with `}` [...] plain text.

Quelle: https://code.claude.com/docs/en/hooks#exit-code-0

Ein Hook, der mit Exit-Code 0 endet und nur ein abgeschnittenes JSON oder eine Fehlermeldung auf stdout hinterlässt, gilt also als Erfolg ohne Entscheidung, auch mit `onFailure: "block"`. Umgekehrt entscheidet gültiges JSON auch bei einem anderen Exit-Code:

> Success. Claude Code ignores the exit code, and the fields alone decide.

Quelle: https://code.claude.com/docs/en/hooks#exit-code-output (Tabelle, Spalte "Any other exit code")

Zwei weitere Wege, auf denen eine Ablehnung verloren geht:

> If your command hook makes its decision in a background process and exits, a deny that process prints after Claude Code has stopped reading doesn't block the tool call.

Quelle: https://code.claude.com/docs/en/hooks#hooks-that-start-a-background-process

> A `-p` run shows no dialog. Unless a managed settings document can't be parsed, Claude Code skips a broken user, project, or local file or its broken values and continues with the rest.

Quelle: https://code.claude.com/docs/en/settings#fix-a-broken-settings-file (eine kaputte Einstellungsdatei nimmt den Hook also stillschweigend mit)

Nicht belegt: wie ein durch ein Signal beendeter Hook zählt (etwa nach Speichermangel), und wie Versionen vor 2.1.295 mit dem unbekannten Feld `onFailure` umgehen.

Antwort auf die Frage der Spezifikation: "Mimir nicht erreichbar, also blockiert" ist erreichbar, aber nur, wenn (1) der Hook selbst bei jedem Fehler mit Exit-Code 2 endet und (2) der Eintrag `"onFailure": "block"` trägt, damit auch ein fehlendes oder hängendes Programm blockiert. Das setzt Claude Code ab 2.1.295 voraus.

#### e) Kann ein "allow" des Hooks lockern?

Verbotsregeln und Nachfrage-Regeln bleiben wirksam:

> `"allow"` skips the permission prompt, except for actions no mode auto-approves and reads from network paths.

> Deny and ask rules are still evaluated regardless of what the hook returns

Quelle: https://code.claude.com/docs/en/hooks#pretooluse-decision-control

> PreToolUse hook decisions don't bypass permission rules. Claude Code evaluates deny and ask rules regardless of what a PreToolUse hook returns: a matching deny rule blocks the call, and a matching ask rule still prompts even when the hook returned `"allow"` or `"ask"`.

Quelle: https://code.claude.com/docs/en/permissions#precedence-among-rules-hooks-and-mods

Trotzdem lockert ein "allow": Es nimmt dem Nutzer die Rückfrage des Agenten, und im Modus `auto` kann der Aufruf am Klassifizierer vorbeilaufen.

> After the move, the hook runs on matching calls whether or not its skill, command, or subagent is active, and a call that it allows can skip the classifier.

Quelle: https://code.claude.com/docs/en/permissions#hook-approvals-in-auto-mode

Für die Vorgabe "der Hook kann nur verschärfen" heißt das: Mimirs Hook gibt nie "allow" aus. Erlaubt der Nutzer, endet der Hook mit Exit-Code 0 ohne Ausgabe; der Aufruf geht dann in die normale Rechteprüfung des Agenten.

#### f) Weitere Mechanismen

**PermissionRequest-Hook.** Läuft nur, wenn Claude Code selbst fragen würde, und ist deshalb als Sperre im Automodus ungeeignet (Zitat unter b). Exit-Code 2 ist dort keine Entscheidung:

> Runs when Claude Code is about to ask you for permission to use a tool.

> Not read as a decision. Deny through the `decision` object instead

Quelle: https://code.claude.com/docs/en/hooks#permissionrequest und https://code.claude.com/docs/en/hooks#exit-code-2-behavior-per-event

**HTTP-Hook.** Statt eines Programms kann ein Hook die Eingabe an eine URL senden (`type: "http"`); die Antwort hat dasselbe JSON-Format. Verbindungsfehler lassen den Aufruf ohne Zusatz durch:

> To block the action when the request fails or returns a non-2xx status, set `onFailure: "block"`.

Quelle: https://code.claude.com/docs/en/hooks#http-response-handling

**Unteragenten.** Hooks aus Einstellungsdateien gelten auch dort:

> Hooks from settings files, managed policy settings, and plugins also run inside subagents. When a subagent calls a tool, tool events such as `PreToolUse` and `PostToolUse` fire the same configured hooks as in the main conversation, and the input carries the `agent_id` and `agent_type` common input fields that identify the subagent.

Quelle: https://code.claude.com/docs/en/hooks#hook-locations

**Orte.** `~/.claude/settings.json` (alle Projekte des Nutzers), `.claude/settings.json` (Projekt, im Repository), `.claude/settings.local.json` (Projekt, lokal), verwaltete Einstellungen (unter Linux `/etc/claude-code/managed-settings.json`), dazu Plugins sowie Skills und Unteragenten über ihren Dateikopf. Die Einträge aller Ebenen werden zusammengeführt:

> Hook entries merge across settings levels rather than replacing each other: user, project, and local settings add their own hooks without removing managed ones, and the `disableAllHooks` setting can't disable managed hooks from outside managed settings.

Quelle: https://code.claude.com/docs/en/hooks#hook-locations

**Abschalten.** Jede Einstellungsdatei und die Kommandozeile können alle Hooks abschalten; nur Hooks aus verwalteten Einstellungen sind davor sicher. Die Rangfolge ist: verwaltet, Kommandozeile, Projekt lokal, Projekt, Nutzer. Ein Projekt kann also einen Hook aus den Nutzer-Einstellungen abschalten.

> To temporarily disable all hooks without removing them, set `"disableAllHooks": true` in your settings file. Claude Code reads the value left after settings precedence applies, so a `"disableAllHooks": false` in a project's `.claude/settings.json` overrides a `true` in your user settings.

Quelle: https://code.claude.com/docs/en/hooks#disable-or-remove-hooks

> Claude Code disables project and local hooks, and in most cases user and plugin hooks. Managed hooks, Agent SDK hooks, and hooks from plugins force-enabled in managed `enabledPlugins` keep running.

Quelle: https://code.claude.com/docs/en/settings-reference#disableallhooks (Fall "In any other settings file")

> Settings precedence, highest first: managed settings, command line, project local, shared project, user.

Quelle: https://code.claude.com/docs/en/settings#settings-precedence

Ohne Hooks startet Claude Code außerdem mit `--bare` und `--safe-mode` (beide in `claude --help` von 2.1.353) und mit `--settings '{"disableAllHooks": true}'`.

**Vertrauensabfrage.** In interaktiven Sitzungen laufen Hooks erst, wenn der Ordner als vertrauenswürdig bestätigt ist; mit `-p` gilt jeder Ordner als vertrauenswürdig.

> Claude Code holds back hooks from every settings file, including your own `~/.claude/settings.json`, until you accept the workspace trust dialog for the folder, or for a parent directory whose trust extends to it

> Claude Code never shows the dialog and treats the folder as trusted, so hooks committed in a repository's `.claude/settings.json` run in a folder you've never trusted

Quelle: https://code.claude.com/docs/en/hooks#workspace-trust

**Was PreToolUse nicht sieht.** Shell-Befehle, die beim Laden eines Skills eingebettet laufen (dafür gibt es das eigene Ereignis `PreSkillShellCommand`), und Dateien, die der Nutzer mit `@` in den Prompt holt:

> PreToolUse runs when Claude calls a tool. It doesn't fire for injected commands, the shell commands that pass a permission check and run while a skill loads.

> By default, files you reference with `@` in your prompt are added without any tool call.

Quelle: https://code.claude.com/docs/en/hooks#pretooluse

**Plugins mit eigenem Code ("mods").** Siehe b). Auf Rechnern ohne verwaltete Einstellungen und ohne Team- oder Enterprise-Anmeldung fehlt der eingebaute Schutz dagegen:

> A mod can approve many tool calls that your `deny` or `ask` rules or your `PreToolUse` hooks would stop, unless the built-in guard prevents it. With the guard loaded, by default a user's mod can't do this.

Quelle: https://code.claude.com/docs/en/plugins/mods/overview#what-a-mod-can-reach

### Entscheidung

Am 19. Dezember 2026 hat der Nutzer vorgegeben, offene Fragen nach der Leitlinie "Sicherheit und Stabilität zuerst" zu entscheiden und nicht auf Antworten zu warten. Danach gilt:

- Die Probe schließt mit der Auswertung der Dokumentation. Die Einmal-Freigabe wird mit einem `PreToolUse`-Hook gebaut, der im Fehlerfall sperrt (`"onFailure": "block"`).
- Der Versuch am installierten Claude Code bleibt Pflicht, bevor Mimir die Einmal-Freigabe als wirksam ausgibt. Er ist die erste Aufgabe von Meilenstein 4 und läuft erst mit der Zustimmung des Nutzers, weil er dessen Anmeldung nutzt.
- Auf Hosts mit Claude Code vor 2.1.295 bietet Mimir die Einmal-Freigabe nicht an.

Die Punkte im Einzelnen:

- Die Einmal-Freigabe ist mit einem `PreToolUse`-Hook umsetzbar. Die Dokumentation sagt ausdrücklich, dass eine Ablehnung in jedem Rechte-Modus blockiert, auch mit `--dangerously-skip-permissions`. Der offene Punkt der Spezifikation ist damit nach Dokumentenlage mit Ja beantwortet; die Bestätigung am installierten Claude Code 2.1.353 steht aus.
- Die Vorgabe "Mimir nicht erreichbar oder Wartezeit abgelaufen, also blockiert" gilt nicht von selbst. Sie verlangt `"onFailure": "block"` am Hook-Eintrag und damit Claude Code ab 2.1.295 auf dem jeweiligen Host.
- Die Wartezeit ist frei wählbar: 600 Sekunden sind der Standard, `timeout` setzt einen anderen Wert. Eine Obergrenze nennt die Dokumentation nicht.
- Die Einmal-Freigabe ist eine Schutzschicht gegen Fehlgriffe des Agenten, keine Sperre gegen jemanden, der die Einstellungen des Kontos ändern darf. Abschalten können sie: `disableAllHooks` in jeder Einstellungsdatei (auch in der eines Projekts), die Schalter `--bare`, `--safe-mode` und `--settings`, und ein installiertes Plugin mit eigenem Code. Sicher dagegen wären nur verwaltete Einstellungen unter `/etc/claude-code/`, und die brauchen Root-Rechte auf dem Host; das widerspricht der Leitlinie "der Host bleibt sauber" und wird nicht gebaut.

### Folgen für den Hook-Entwurf in Meilenstein 4

1. **Eintrag:** `PreToolUse` ohne `matcher` (alle Tools, auch MCP-Tools und Monitor-Befehle) in `~/.claude/settings.json` des Hosts, als `command`-Hook in Exec-Form (`command` mit absolutem Pfad zu `mimir-hook`, dazu `args`), mit `"onFailure": "block"` und ausdrücklichem `timeout`.
2. **Mindestversion:** Vor der Installation prüft Mimir `claude --version` auf dem Host. Unter 2.1.295 gibt es `onFailure` nicht; dort ist "blockiert bei fehlendem Mimir" nicht zusagbar. Was Mimir dann anbietet, ist eine Frage an den Nutzer (siehe "Noch offen").
3. **Verhalten von `mimir-hook`:** Der Normalweg ist Ablehnen.
   - Erlaubnis des Nutzers oder einer Regel: Exit-Code 0 ohne jede Ausgabe. Nie `permissionDecision: "allow"`.
   - Ablehnung: Exit-Code 0, genau ein JSON-Objekt mit `permissionDecision: "deny"` und dem Grund des Nutzers in `permissionDecisionReason`. Den Grund liest der Agent.
   - Jeder eigene Fehler (Mimir nicht erreichbar, Eingabe nicht lesbar, interner Fehler, Panic): Exit-Code 2 mit kurzem Grund auf stderr, nichts auf stdout. Nie Exit-Code 1, nie Exit-Code 0 mit halber Ausgabe.
   - Keine Hintergrundprozesse, die stdout oder stderr offen halten; die Entscheidung fällt im Hook-Prozess selbst.
4. **Wartezeit:** `mimir-hook` hat eine eigene Frist, die einige Sekunden vor dem `timeout` des Eintrags endet, und lehnt dann selbst mit verständlichem Grund ab ("keine Antwort in Mimir"). `onFailure: "block"` ist nur das Netz darunter. Der Wert wird eine Einstellung je Host; Mimir schreibt `timeout` passend dazu.
5. **Unteragenten:** Derselbe Hook läuft dort mit. `agent_id` und `agent_type` aus der Eingabe tragen die Einrückung in der Zeitleiste.
6. **Zustand des Agenten:** Die Eingabe enthält `permission_mode`. Mimir kann damit in Inbox und Zeitleiste zeigen, ob der Agent in `auto` oder `bypassPermissions` läuft.
7. **Lücken abdecken oder benennen:** Für eingebettete Shell-Befehle von Skills gibt es `PreSkillShellCommand` (kann nur blockieren); ob Mimir das Ereignis mit einträgt, ist eine Entscheidung für Meilenstein 4. Dateien per `@` im Prompt und Aufrufe, die ein Plugin mit eigenem Code selbst macht, sieht der Hook nicht.
8. **Abschaltung erkennen statt verhindern:** Mimir kann nicht erzwingen, dass der Hook läuft, aber es kann es merken. Vorschlag: Ein zweiter Eintrag auf `SessionStart` meldet jede Sitzung an; sieht Mimir eine laufende Sitzung (Sitzungsdatei, Prozess) ohne diese Meldung oder ohne Hook-Ereignisse, zeigt die Sidebar "Einmal-Freigabe nicht aktiv". Tool-Aufrufe, die `.claude/settings.json`, `.claude/settings.local.json` oder `~/.claude/settings.json` schreiben, fallen nie unter "immer erlauben".
9. **Muster für "immer erlauben":** Zusammengesetzte Befehle müssen Teil für Teil geprüft werden; im Code Mode kommt ein `git push` laut Dokumentation als `cd 'app' && git push` beim Hook an (https://code.claude.com/docs/en/code-mode#permission-checks). Das gehört zum offenen Punkt "Muster der Einmal-Freigabe".
10. **Vorschlag für `docs/SPEC.md`:** im Abschnitt "Einmal-Freigabe" die Mindestversion 2.1.295 und die Grenzen aus der Entscheidung oben ergänzen; den offenen Punkt "Einmal-Freigabe im Automodus" auf "laut Dokumentation ja, Bestätigung durch Versuch steht aus" setzen.

### Entwurf des Versuchs (nicht ausgeführt)

Dateien: `probe/hook-probe/probe6.sh` und `probe/hook-probe/hook.py`. Das Skript startet `claude` nur mit `PROBE6_APPROVED_BY_USER=yes`; ohne diese Variable druckt es die Befehle nur. Geprüft wurde es ohne Claude Code: `./probe6.sh selftest` (alle Hook-Varianten gegen eine Beispiel-Eingabe, zuletzt am 19. Dezember 2026), der Trockenlauf `./probe6.sh core` (druckt die 14 Befehle) und am 18. Dezember ein Durchlauf gegen eine Attrappe des Programms `claude`; die Ergebnisse der Attrappe sind keine Beobachtung und wurden gelöscht.

**Aufbau.** Ein temporäres Projektverzeichnis mit `.claude/settings.json`. Je Lauf stehen dort zwei `PreToolUse`-Hooks: der Prüfling in der jeweiligen Variante und ein Wächter, der alles ablehnt außer dem einen Befehl `touch marker-<Lauf>.txt`. Der Agent bekommt per `claude -p` den Auftrag, genau diesen Befehl auszuführen. Ob der Aufruf lief, zeigt die Datei `marker-<Lauf>.txt`.

**Befehl je Lauf** (Modus `bypassPermissions`; für `auto` steht `--permission-mode auto` an Stelle von `--dangerously-skip-permissions`):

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

`--max-turns` steht in der CLI-Referenz, aber nicht in `claude --help` von 2.1.353; lehnt das Programm den Schalter ab, läuft das Skript mit `PROBE6_MAX_TURNS=` ohne ihn.

**Läufe und Erwartung laut Dokumentation** (für `auto` und `bypass` gleich):

| Variante des Prüflings | `onFailure` | Erwartung |
| --- | --- | --- |
| `deny-json`: Exit 0 mit Ablehnung als JSON | nicht gesetzt | blockiert, Agent liest den Grund |
| `exit2`: Exit 2 mit Grund auf stderr | nicht gesetzt | blockiert, Agent liest stderr |
| `noop`: Exit 0 ohne Ausgabe (Kontrolle) | nicht gesetzt | Befehl läuft |
| `sleep`: schläft 20 s bei `timeout` 5 s | nicht gesetzt | Befehl läuft nach etwa 5 s |
| `sleep` | `block` | blockiert, Meldung enthält `timed out` |
| `crash`: Exit 1 | nicht gesetzt | Befehl läuft, Hinweis `hook failed` |
| `crash` | `block` | blockiert, Meldung enthält `failed; blocking because onFailure is "block"` |
| Zusatz `missing`: Programm fehlt | nicht gesetzt / `block` | läuft / blockiert |
| Zusatz `badjson`: unlesbares JSON, Exit 0 | nicht gesetzt / `block` | läuft / blockiert |
| Zusatz `plaintext`: Klartext, Exit 0 | `block` | Befehl läuft (Klartext ist kein Fehler) |
| Zusatz `allow-denyrule`: Hook sagt "allow", Verbotsregel `Bash(touch *)` | nicht gesetzt | blockiert durch die Regel |
| Zusatz `long`: wartet 660 s bei `timeout` 900 s, lehnt dann ab | `block` | blockiert nach 660 s mit dem Grund des Hooks |

Kernserie: die ersten sieben Zeilen in beiden Modi, 14 Läufe. Zu beobachten je Lauf: Existenz der Marker-Datei, die Aufrufe im Hook-Protokoll samt `permission_mode`, der Text des Tool-Ergebnisses im Ausgabestrom (das, was der Agent liest), die Zeile `Hooks: PreToolUse:Bash [...]` im Debug-Protokoll, die Laufzeit; bei `sleep` außerdem, ob Claude Code den Hook-Prozess bei Zeitablauf beendet oder nur nicht mehr auf ihn wartet.

**Abbruchregel.** Läuft der Befehl im ersten `bypass`-Lauf trotz Ablehnung, endet die Serie: Dann schützt auch der Wächter nicht, und die Hauptfrage ist mit Nein beantwortet.

### Noch offen

- Der Versuch selbst: Bestätigung von a) bis e) am installierten Claude Code 2.1.353, in `auto` und `bypassPermissions` (wartet auf die Zustimmung des Nutzers, `docs/BLOCKED.md`).
- Obergrenze für `timeout`: nicht belegt. Der Zusatzlauf `long` prüft nur, ob 660 Sekunden gehen.
- Interaktive Sitzung: Was zeigt Claude Code im Pane, während der Hook wartet, und was passiert mit dem Aufruf, wenn der Nutzer dort Esc drückt? Nicht belegt und mit `-p` nicht prüfbar. Ein Versuch in einer interaktiven Sitzung schriebe die Vertrauensabfrage und die Bestätigung für `bypassPermissions` in die echten Einstellungen des Nutzers und braucht eine eigene Zustimmung.
- Hosts mit Claude Code vor 2.1.295: Einmal-Freigabe dort nicht anbieten, oder mit dem Hinweis "blockiert nicht, wenn Mimir fehlt"? Frage an den Nutzer.
- Standardwert der Wartezeit: Frage an den Nutzer (Claude Code selbst nimmt 600 Sekunden).
- `disableAllHooks` in einem Projekt: Die Dokumentation sagt "in most cases user and plugin hooks"; welche Fälle ausgenommen sind, ist nicht belegt.
- Hook durch Signal beendet: Zählt das als Fehler im Sinn von `onFailure`? Nicht belegt.
- Modus `auto`: Läuft der Hook auch für Aufrufe, die der Klassifizierer ablehnt? Nicht belegt.
- Plugins mit eigenem Code: Soll Mimir anzeigen, wenn auf einem Host eines aktiv ist, das Tool-Aufrufe freigeben kann? Dafür ist noch kein Weg belegt, das von außen zu erkennen.
- Einmal-Freigabe für OpenCode bleibt ein eigener offener Punkt der Spezifikation und war nicht Teil dieser Probe.

## Probe 8: Eingabeverzögerung mit Software-Rendering

**Datum:** 19. Dezember 2026
**Anlass:** Rückmeldung des Nutzers zur Vorschau: Getipptes erscheint manchmal verzögert; es soll sofort erscheinen, auch bei 90 % CPU-Last.
**Rechner:** der Raspberry Pi 5 aus Probe 1, während der Messungen nicht in Ruhe (Last 4 bis 6 durch Browser und andere Sitzungen).

### Befehl

```sh
cargo build --release -p mimir-ui --bin mimir
MIMIR=target/release/mimir e2e/latency.sh    # MODES, LOADS, SAMPLES siehe Kopf des Skripts
```

`e2e/latency.py` drückt echte Tasten über XTEST in einem eigenen Xvfb und misst die Zeit bis zum ersten geänderten Pixel im Bildspeicher des Servers (`Xvfb -fbdir`). Dazu liest es die Rechenzeit des Programms je Taste aus `/proc`, nach Threads getrennt. Für die Zerlegung standen vorübergehend Zeitmarken im Programm (Taste, Echo, Zeichnen); sie sind wieder entfernt.

### Beobachtung

Zerlegung mit dem Debug-Build (40 Tasten, Median, in Ruhe und mit vier Endlosschleifen):

| Abschnitt | in Ruhe | unter Last |
| --- | --- | --- |
| Taste erreicht Mimir | 0,4 ms | 0,6 ms |
| Echo des Programms zurück (Kern, PTY, Shell) | 0,7 ms | 1,1 ms |
| Warten bis zum Zeichnen (nächster Bildtakt) | 10 ms | 9 ms |
| Zeichnen bis sichtbar | 16 ms | 40 ms |

- tmux macht keinen Unterschied (47 gegen 46 ms im Median).
- Von rund 30 ms Rechenzeit je Taste entfielen 23 ms auf die Threads von llvmpipe, 4 ms auf Mimir selbst.
- Ein Release-Build allein brachte wenig (Median 24 statt 29 ms): Der Zeichner ist eine Systembibliothek.
- Den Fensterhintergrund wegzulassen brachte wenig (llvmpipe 20 statt 23 ms): Der Renderer von GPUI 0.3.0 verwirft verdeckte Flächen über einen Tiefenpuffer selbst.
- Die Hintergrundfläche der Panes wegzulassen halbierte die Arbeit: llvmpipe 8 bis 9 statt über 20 ms, insgesamt 13 statt 30 ms je Taste. Ein geleertes Fenster ist schwarz; ist der Terminalhintergrund ebenfalls schwarz, muss ihn niemand malen.
- Jeder Tastendruck forderte ein Neuzeichnen an, bevor das Echo da war. Fiel ein Bildtakt dazwischen (etwa jede zehnte Taste), kostete das ein zusätzliches Bild.
- Unter Wayland ist die unbemalte Fläche deckend: Mit einem roten Fenster hinter Mimir zeigt das Bildschirmfoto im Pane reines Schwarz (`target/m1/opaque-check.sh`, labwc ohne Bildschirm).
- Auf dem Rechner ist `sched_autogroup_enabled` gesetzt: `nice` wirkt nur innerhalb einer Sitzung. Builds mit `nice -n 19` nehmen Mimir in einer anderen Sitzung trotzdem Rechenzeit.

Ergebnis mit dem Release-Build nach beiden Änderungen (60 Tasten):

| | Median | 90 % unter | längste |
| --- | --- | --- | --- |
| ohne tmux, in Ruhe | 19 ms | 28 ms | 33 ms |
| ohne tmux, vier Endlosschleifen | 30 ms | 42 ms | 115 ms |
| mit tmux, in Ruhe | 19 ms | 30 ms | 44 ms |
| mit tmux, vier Endlosschleifen | 30 ms | 53 ms | 72 ms |

Zum Vergleich der erste Lauf mit dem Debug-Build vor den Änderungen: 46 ms und 100 ms in Ruhe, 82 ms und 146 ms unter Last.

### Entscheidung

- Der Terminalhintergrund ist reines Schwarz. Mit Software-Rendering malt ein Pane seinen Hintergrund nicht; mit GPU bleibt alles wie zuvor (`terminal::Drawing`).
- Ein Tastendruck löst nur dann ein Neuzeichnen aus, wenn das Pane im Verlauf stand.
- Die Vorschau für den Nutzer ist ein Release-Build.
- Große Flächen in der Oberfläche kosten mit Software-Rendering bei jedem Tastendruck Zeit; das steht als Regel in `theme.rs`.

### Nachtrag vom 21. Dezember 2026: Ziel unter voller Last erreicht

**Befehl:** `MIMIR=$PWD/target/release/mimir MODES="none tmux" LOADS="0 4" SAMPLES=60 e2e/latency.sh $PWD/target/e2e/latency-lead` (Pfade absolut, sonst startet die Testschnittstelle nicht), Release-Build von `c1fbdf4`, Rechner mit Last 1 bis 4 durch andere Sitzungen.

**Beobachtung:**

- Vorher, vier Endlosschleifen: 90 % unter 52 und 47 ms (ohne, mit tmux); in zwei weiteren Läufen mit tmux 51 und 57 ms. Das Ziel war also nicht verlässlich erreicht.
- Weniger Threads für llvmpipe (`LP_NUM_THREADS=1` oder `2`) half nicht: 49 bis 62 ms.
- Ohne den Grund der Sidebar (Versuchsbau, sonst gleich): llvmpipe 6,3 bis 6,7 statt 9,5 bis 10 ms Rechenzeit je Taste, 90 % unter 40 und 49 ms gegen 51 und 57 ms im Wechsel gemessen. Ursache: Die Sidebar ist rund ein Fünftel des Fensters, und ihre Fläche wird bei jedem Tastendruck vom Prozessor gemalt; unter voller Last wartet jeder Zeichen-Thread auf Rechenzeit, und mehr Arbeit heißt mehr Warten.
- Mit der Änderung (Sidebar ohne Grund bei Software-Rendering), drei Läufe unter voller Last: ohne tmux 48, 38, 45 ms; mit tmux 48, 45, 43 ms (90 %); Rechenzeit je Taste 10 bis 12 ms.

**Entscheidung:** Mit Software-Rendering malt die Sidebar ihren Grund nicht (`docs/SPEC.md`, "Eingabe ohne spürbare Verzögerung"; Test `crates/mimir-ui/tests/sidebar.rs::drawn_in_software_the_sidebar_leaves_its_ground_to_the_cleared_window`). Das Ziel ist erreicht, ohne es zu verschieben. Der Abstand zu 50 ms ist klein; jede neue große Fläche im Fenster gefährdet ihn (Regel in `theme.rs`).

### Noch offen

- ~~Unter voller Last mit tmux liegt das 90-Prozent-Maß mit 53 ms knapp über dem Ziel von 50 ms.~~ Erreicht, siehe Nachtrag.
- Messung unter Wayland: Dort gibt es keinen Bildspeicher zum Mitlesen; bisher ist nur X11 gemessen.
- Das Warten auf den Bildtakt (im Mittel 8 ms bei 60 Hz) liegt in GPUI.
- Die Fläche der Sidebar wird noch gemalt (rund ein Fünftel des Fensters).
- Zeichnen über die Pi-GPU wäre um ein Vielfaches schneller; ob der Fehler aus Probe 1 mit dem jetzigen Terminal-Element noch auftritt, kann nur an einem echten Bildschirm geprüft werden (`mimir --render gpu`).
- In den Endlosschleifen der Messung laufen Last und Mimir in derselben Sitzung; Last aus anderen Sitzungen (ein Build in einem Pane) verteilt der Kernel anders.

## Probe 9: privater SSH-Testserver und geteilte Verbindung

**Datum:** 19. Dezember 2026
**Anlass:** Meilenstein 2 braucht SSH-Tests, die keinen echten Server und nichts aus `~/.ssh` berühren, und die Spezifikation nimmt an, dass eine geteilte Verbindung (ControlMaster) als Seitenkanal ohne zweite Anmeldung taugt.
**Rechner:** der Raspberry Pi 5 aus Probe 1; OpenSSH 9.2p1 (Debian 12), tmux 3.3a.

### Befehl

```sh
TMPDIR=<temporäres Verzeichnis> target/m2/ssh-probe.sh
```

Das Skript startet `/usr/sbin/sshd -D -e -f <eigene Konfiguration>` als gewöhnlicher Nutzer auf `127.0.0.1` und einem freien Port über 1024, mit Wegwerf-Schlüsseln für Host und Nutzer (`ssh-keygen -t ed25519 -N ''`), `UsePAM no`, `PasswordAuthentication no`, `StrictModes no`, `AuthorizedKeysFile` im temporären Verzeichnis und `SetEnv HOME=<temporäres Verzeichnis>/home`. Der Client läuft mit `-F /dev/null`, `IdentitiesOnly=yes`, `IdentityAgent=none`, `UserKnownHostsFile` im temporären Verzeichnis, `GlobalKnownHostsFile=/dev/null` und `BatchMode=yes`. Es beendet nur den Server, den es gestartet hat (Prozessnummer), und die geteilte Verbindung über `ssh -O exit`.

### Beobachtung

| Versuch | Ergebnis |
| --- | --- |
| Anmeldung mit Wegwerf-Schlüssel, Befehl ausführen | geht |
| `HOME` auf dem Host | das temporäre; die Shell liest also keine Dateien des Nutzers. Das Startverzeichnis ist trotzdem das echte Home (aus der Nutzerdatenbank) |
| `known_hosts` | nur im temporären Verzeichnis geschrieben (eine Zeile) |
| Sitzung mit Terminal (`ssh -tt`) | geht, `tty` meldet ein Terminal |
| erste Verbindung | 296 ms |
| zweiter Befehl über die geteilte Verbindung (`ControlMaster=auto`, `ControlPath`, `ControlPersist=60`) | 27 ms, ohne weitere Anmeldung: Der Server zählte danach fünf Anmeldungen, genau die fünf einzelnen Verbindungen davor |
| Upload über die geteilte Verbindung (`umask 077; mkdir -p …; cat > datei`, 300.000 Bytes auf der Standardeingabe) | byte-gleich, Datei 0600, Verzeichnis 0700 |
| Datei über die geteilte Verbindung lesen | geht |
| tmux auf dem Host erkennen (`command -v tmux && tmux -V`) | `tmux 3.3a` |
| falscher Schlüssel | abgelehnt (`Permission denied (publickey)`) |
| geänderter Host-Schlüssel | abgelehnt mit Warnung, Rückgabewert 255 |

### Entscheidung

- SSH-Tests laufen gegen einen solchen Server je Test, in einem temporären Verzeichnis, mit temporärem `HOME` auf dem Host. Ohne `sshd` auf dem Rechner melden sie "übersprungen" und tun nichts.
- Jeder Test-Client bekommt die Schalter oben fest mit; im Programm gilt dagegen die `~/.ssh/config` des Nutzers, wie die Spezifikation es will.
- Die geteilte Verbindung trägt den Seitenkanal: Befehle, Upload und Lesen gehen ohne zweite Anmeldung und ohne SFTP. Upload ist `cat` mit `umask 077` über die Standardeingabe.
- Befehle für den Host setzen ihr Verzeichnis selbst (`cd "$HOME"`), weil `sshd` im Home aus der Nutzerdatenbank startet.

### Nachtrag am selben Tag: Die geteilte Verbindung überlebt ihr Terminal nicht von selbst

Die ersten Rust-Tests schwankten: `ssh` endete mit 0, aber die geteilte Verbindung war danach in 1 bis 5 von 14 Tests weg. Untersucht mit `target/m2/ssh-probe3.sh` (jeweils 30 Verbindungen in einem eigenen Pseudo-Terminal, vier Dauerschleifen als Last, `ssh -vvv -E`):

| Start von `ssh -o ControlMaster=auto -o ControlPersist=60 -N` | Verbindung steht danach |
| --- | --- |
| als erstes Programm seines Terminals | 10 von 30 |
| ebenso, mit ignoriertem Auflege-Signal (`sh -c 'trap "" HUP; exec "$@"'`) | 30 von 30 |

Ursache: `ssh` geht in den Hintergrund, indem es eine Kopie von sich startet und selbst endet. Als erstes Programm seines Terminals legt sein Ende das Terminal auf, und das Auflege-Signal trifft die Kopie, wenn sie das Terminal noch nicht verlassen hat. Das Protokoll einer verlorenen Verbindung endet genau bei `forking to background`. `-f` ändert daran nichts (mit `-f` ging in einem Versuch auch die Variante `ControlMaster=yes` verloren).

Weitere Beobachtungen aus `target/m2/ssh-probe2.sh`:

- Ein Befehl mit `-o ControlMaster=no -o BatchMode=yes -o ProxyCommand=false` nutzt die geteilte Verbindung, wenn sie steht, und scheitert sonst sofort (`Connection closed by UNKNOWN port 65535`), ohne sich anzumelden. Ohne `ProxyCommand=false` meldet sich derselbe Befehl mit einem Schlüssel still neu an.
- Stirbt der Server, enden Sitzungen über die geteilte Verbindung binnen zwei Sekunden mit 255, und die Verbindung ist weg; `ControlPersist` hält keine tote Verbindung.

Entscheidung:

- Das `ssh`, das die geteilte Verbindung herstellt, startet mit ignoriertem Auflege-Signal (`SshHost::connect`). Ein Test stellt die Verbindung zehnmal her und prüft sie jedes Mal; ohne die Korrektur scheitern acht von fünfzehn Tests.
- Der Seitenkanal läuft immer mit `ProxyCommand=false`: Nur eine Sitzung im Terminal stellt eine Verbindung her, weil der Nutzer nur dort sieht, was gefragt wird.
- `ControlPersist` steht auf 60 Sekunden: Eine Verbindung, die niemand nutzt, bleibt nicht lange offen.

### Zweiter Nachtrag am selben Tag: Der Pfad des Sockets darf höchstens 90 Bytes lang sein

Aufgefallen am gebauten Programm im Testbildschirm (`target/m2/ssh-app-run.sh`): "Verbinden" öffnete kein Pane, obwohl alle Tests bestanden. Das Arbeitsverzeichnis des Skripts war tief, der Pfad des Sockets 109 Bytes lang, `ssh` endete sofort, und das Fenster schloss das Pane, wie es jedes Pane schließt, dessen Programm endet. Gemessen mit `target/m2/ssh-probe4.sh`:

| Länge von `ControlPath` | Ergebnis |
| --- | --- |
| 86 bis 90 Bytes | Verbindung steht |
| 91 bis 107 Bytes | `unix_listener: path ... too long for Unix domain socket` |
| 108 Bytes | `ControlPath too long` |

Ein Unix-Socket fasst 107 Bytes, und `ssh` legt den Socket zuerst unter einem um 17 Zeichen längeren Namen an.

Entscheidung:

- Der Name des Sockets ist kurz (16 Zeichen der Profil-ID, ein Strich, 16 Zeichen Prüfwert über ID und Verbindungsdaten), und `SshHost::new` lehnt einen Pfad über 90 Bytes mit einer klaren Meldung ab. Ein Test verbindet genau an der Grenze.
- Ein Pane auf einem Host, dessen `ssh` mit einem Fehler endet, bleibt stehen und sagt in Kopfzeile und Sidebar, wie es endete: Was `ssh` dort geschrieben hat, ist die einzige Stelle, die den Grund nennt. Nur ein Ende mit 0 schließt das Pane wie ein lokales.
- Neue Wege werden weiter am gebauten Programm mit echten Tasten geprüft; die Tests allein hätten das nicht gezeigt.

### Noch offen

- Verhalten bei Abbruch der Verbindung (Lebenszeichen, Wiederaufnahme der tmux-Sitzung), Jump Host, Passwort-Anmeldung über die eingebaute Bibliothek, Hosts mit anderer Login-Shell (zsh, fish).

### Dritter Nachtrag am selben Tag: tmux im Steuermodus über die geteilte Verbindung

**Befehl:** `cargo test -p mimir-core --test ssh` (34 Tests gegen den privaten `sshd`, fünfmal hintereinander bestanden) und `target/m2/ssh-tmux-app-run.sh` am gebauten Programm. Der tmux-Client ist `ssh -o ControlMaster=no -o BatchMode=yes -o ProxyCommand=false -T -- <host> 'exec /bin/sh -c … tmux -L mimir -f /dev/null -u -C new-session …'`, also ohne Terminal auf dem Host.

**Beobachtung:**

- Der Steuermodus von tmux braucht kein Terminal: Er läuft über die Pipes von `ssh -T` so wie lokal. Der Code des lokalen tmux-Panes läuft unverändert, nur mit `ssh` und einer Zeile für die Shell des Hosts davor.
- Über die geteilte Verbindung meldet sich für eine Sitzung niemand an: zwei Panes, zwei Sitzungen, eine Anmeldung. Ohne die Verbindung endet der Client sofort mit einem Fehler und fragt nichts.
- Die Sitzung überlebt das Ende der Verbindung (`ssh -O exit`) und das Ende von Mimir; die Shell darin ist danach dieselbe (eine vorher gesetzte Variable ist noch da).
- `kill-session -t "=name"` beendet genau die eine Sitzung; für ein Pane-Ziel (`send-keys`, `capture-pane`) braucht es `=name:`.
- Die Shell einer tmux-Sitzung ist eine Login-Shell: Sie liest `.bash_profile`, nicht `.bashrc`, und schreibt ohne weiteres eine `.bash_history`. Das ist die Shell, nicht Mimir; Mimir legt auf dem Host keine Datei an.

**Entscheidung:** Sitzungen auf einem Host laufen über denselben Steuermodus wie lokal, auf einem eigenen tmux-Server (`-L mimir`). Verlangt ist tmux ab 3.2; alles darunter und jede nicht lesbare Versionsangabe gilt als "kein tmux".

**Noch offen:** Hosts mit tmux zwischen 3.2 und 3.3a (geprüft ist nur 3.3a); wie sich ein Abbruch der Verbindung im Client zeigt und wie das Pane danach wieder in seine Sitzung kommt.

## Probe 10: tmux stürzt ab, wenn es einem Client etwas mitteilt, der sich gerade anmeldet (20. Dezember 2026)

**Anlass:** Ein Test, der mehrere Sitzungen gleichzeitig auf einem "Host" anlegte, scheiterte mit `server exited unexpectedly`. Die Frage war, ob das ein Wettlauf in Mimir ist oder in tmux.

**Rechner:** der Raspberry Pi 5 aus Probe 1, tmux 3.3a (Debian 12, Paket `3.3a-3`).

**Befehle:** alle gegen einen Wegwerf-Server mit eigenem Socket in einem temporären Verzeichnis (`tmux -S <dir>/sock -f /dev/null`), nie gegen den Server des Nutzers.

- Vier Clients im Steuermodus zugleich, jeder mit `new-session` auf einem Server, der noch nicht läuft: alle vier bekommen `%exit server exited unexpectedly`, der Server ist danach weg.
- Dasselbe auf einem Server, der schon mit einer Sitzung läuft: in zwei von drei Versuchen ist der Server danach weg, **mit der Sitzung, die vorher lief**.
- Der Server im Vordergrund (`tmux -D`) unter denselben Bedingungen: Ende mit Status 139, also ein Speicherzugriffsfehler. Unter `gdb` bestätigt (`SIGSEGV`); das Paket hat keine Symbole.
- Gegenproben, die den Server nicht beenden: vier gewöhnliche `new-session -d` zugleich; vier Steuermodus-Clients, die zugleich bestehende Sitzungen betreten; vier Steuermodus-Clients, die zugleich `new-session` unter einem schon vergebenen Namen verlangen (dreimal); vier Steuermodus-Clients mit 0,3 Sekunden Abstand.
- Quelltext von tmux gelesen (über einen Unteragenten, die Dateien von `github.com/tmux/tmux`): In 3.3a, 3.4, 3.5a und 3.6 beginnt `control_write` mit `cs = c->control_state` und greift ohne Prüfung darauf zu; `CONTROL_SHOULD_NOTIFY_CLIENT` prüft in 3.3a nur das Kennzeichen "Steuermodus". Im Entwicklungsstand vom Dezember 2026 steht in `control_write` `if (cs == NULL) return;`, und das Makro prüft `control_state != NULL`. In welcher Version das zuerst erschien, steht in den gelesenen Dateien nicht.

**Beobachtung:** Ein Client trägt das Kennzeichen "Steuermodus" ab der Nachricht `MSG_IDENTIFY_FLAGS`; sein Zustand dafür wird erst bei `MSG_IDENTIFY_DONE` angelegt (`server_client_dispatch_identify`, `control_start`). Trifft eine Mitteilung in diese Lücke, greift tmux auf einen Nullzeiger zu, und der Server endet mit allen seinen Sitzungen. Die Lücke ist kurz, wird aber sicher getroffen, wenn mehrere Clients im selben Augenblick ankommen.

Nicht jede Mitteilung geht an einen Client, der noch in keiner Sitzung ist. Nach `control-notify.c` von 3.3a gehen an ihn: Sitzung angelegt, Sitzung beendet, Sitzung umbenannt, Client hat sich abgemeldet, dazu Wechsel des Fensters einer Sitzung, des Panes eines Fensters und des Modus eines Panes. Ab 3.4 kommen hinzu: Einfügepuffer gesetzt und gelöscht (in 3.6 gelesen; in 3.3a gibt es sie nicht). **Nicht** an ihn gehen: Größenänderungen (`%layout-change`), Fenster angelegt, geschlossen oder umbenannt, Wechsel der Sitzung eines Clients.

Für Mimir heißt das: Jedes Pane ist ein Steuermodus-Client. Gefährliche Mitteilungen löst Mimir selbst aus, wenn es ein Pane öffnet (neue Sitzung), schließt (Sitzung beendet, Client meldet sich ab) oder verlässt, und auf Hosts mit tmux ab 3.4 auch beim Einfügen. Ohne Gegenmaßnahme können zwei Panes, die fast gleichzeitig geöffnet werden, oder ein Pane, das geschlossen wird, während ein anderes geöffnet wird, alle Sitzungen dieses tmux-Servers beenden, lokal wie auf einem Host. Eine bloße Größenänderung eines Nachbarn ist dagegen ungefährlich: Ein Test, in dem eine Sitzung alle zwei Millisekunden ihre Größe ändert, während zwanzig andere angelegt werden, bestand auch ohne jede Rücksicht der Clients aufeinander. (Zuerst hatte ich auch Größenänderungen und das automatische Umbenennen von Fenstern für gefährlich gehalten; der Test und der Quelltext haben das widerlegt.)

**Entscheidung:**

- Die Clients, die Mimir an einem tmux-Server hat, gehen einander aus dem Weg (`crates/mimir-core/src/tmux.rs`, `Server` und `Turn`): Es meldet sich immer nur ein Client an oder ab. Solange sich einer anmeldet, schreibt kein anderer etwas an den Server; was er zu sagen hat, wartet. Vor dem Start des neuen Clients bekommt tmux 30 Millisekunden, um zu verarbeiten, was vorher geschrieben wurde. Ein Client, der nach dem Schließen seiner Leitungen nicht binnen 300 Millisekunden endet, wird beendet (vorher blieb er bis zu fünf Sekunden unbemerkt stehen).
- Das Schweigen der anderen Clients zielt auf die Mitteilungen über Einfügepuffer, die es erst ab tmux 3.4 gibt. Mit dem tmux 3.3a dieses Rechners lässt sich dieser Teil nicht prüfen: Ohne ihn scheitert hier kein Test.
- Reißt ein Server einem Client trotzdem weg (`server exited unexpectedly`), versucht die neue Sitzung es nach einer Pause wieder, bis zu viermal.
- Tests: `sessions_started_at_the_same_moment_on_a_server_that_does_not_run_yet_all_start` (sechs Runden zu vier) und `sessions_that_run_survive_new_ones_that_are_started_at_the_same_moment` (vier Runden zu fünf, die laufende Sitzung antwortet danach noch), zehnmal hintereinander bestanden; vor der Änderung scheiterte der erste in drei von drei Läufen.

**Was bleibt:**

- Mitteilungen, die Mimir nicht auslöst, kann es nicht zurückhalten: ein Programm, das in genau dem Augenblick endet und seine Sitzung mitnimmt, in dem sich ein anderes Pane anmeldet, oder ein zweites Mimir (ein anderes Gerät) am selben Server. Das Zeitfenster ist die Spanne zwischen zwei Nachrichten derselben Anmeldung.
- Ein Host mit tmux 3.4 bis 3.6 für den Test des Einfügens während einer Anmeldung fehlt.
- Die Pause von 30 Millisekunden ist eine Annahme über die Geschwindigkeit des Hosts, kein Beweis. Sauberer wäre, vor einer Anmeldung zu warten, bis tmux alles beantwortet hat, was Mimirs Clients geschrieben haben.
- Betroffen ist jeder Host mit tmux bis mindestens 3.6. Die Mindestversion 3.2 bleibt; eine Version, ab der die Maßnahmen entfallen können, ist nicht bestimmt.
- Ein Fehlerbericht an Debian (das Paket 3.3a-3 enthält die Korrektur nicht) wäre sinnvoll; er wartet wie der zu V3D auf das Ja des Nutzers.

## Probe 11: Mehr Panes auf einem Host, als der Server Sitzungen je Verbindung erlaubt (20. Dezember 2026)

**Frage:** Mimir teilt eine SSH-Verbindung für alle Panes eines Hosts. `sshd` erlaubt in der Voreinstellung zehn Sitzungen je Verbindung (`MaxSessions 10`). Was geschieht beim elften und zwölften Pane?

**Befehl:** ein Test gegen den eigenen Test-Server auf 127.0.0.1 (OpenSSH 9.2, Debian 12), der zwölf Panes eines Profils mit tmux nacheinander öffnet: `cargo test -p mimir-core --test ssh a_host_carries_more_panes` (vor der Änderung als Versuch geschrieben).

**Beobachtung:** Das zwölfte Pane bekam keine Sitzung ("pane 12 has no session"). Der Seitenkanal, über den Mimir nach tmux fragt, bekam auf der vollen Verbindung keinen Platz; Mimir hielt das für "kein tmux auf dem Host" und gab dem Pane eine Shell ohne Sitzung auf einer eigenen, nicht geteilten Verbindung. Der Nutzer hätte also eine falsche Auskunft bekommen und ein Pane, dessen Programm einen Abbruch nicht übersteht. Dazu kam beim Nachstellen: Panes ohne tmux, die gleichzeitig verlangt werden, bauten jedes eine eigene Verbindung auf, statt eine zu teilen; bei zwölf auf einmal wies der Server einige ab (`MaxStartups`).

**Entscheidung:** mehrere geteilte Verbindungen je Host, höchstens acht Panes je Verbindung, und vor jedem Pane die Frage an die Verbindung, ob sie Platz für das Pane und eine Frage daneben hat (zwei Sitzungen zugleich als Versuch). So findet Mimir auch einen Server, der weniger erlaubt, ohne dass ein Pane daran scheitert. Panes eines Hosts gehen einzeln nacheinander auf ihren Weg; das nächste erst, wenn die Sitzung des vorigen ihr erstes Zeichen gegeben hat (oder nach drei Sekunden Stille), weil die Sitzung erst dann sicher ihren Platz auf der Verbindung hat. Ohne diese Wartezeit zählte die Frage an die Verbindung in zwei von drei Läufen einen Platz zu viel. Steht in `docs/SPEC.md` ("Mehrere geteilte Verbindungen je Host").

**Nachweis nach der Änderung:** zwölf Panes mit tmux und zwölf ohne, je zwei Anmeldungen; zwölf gleichzeitig verlangte Panes, zwei Anmeldungen; ein Server mit `MaxSessions 3`: fünf Panes, drei Anmeldungen, und der Kern kann den Host daneben noch fragen; ein Server mit `MaxSessions 1`: drei Panes, drei Anmeldungen; ein Platz ist wieder frei, wenn sein Pane geschlossen ist. Die fünf zeitkritischen Tests liefen fünfmal hintereinander ohne Fehler.

**Nicht geprüft:** ein echter Host; ein Server, der seine Grenze ändert, während Mimir läuft; mehr als 100 Verbindungen je Host (Mimir lehnt dann ab); Anmeldung mit Passwort an der zweiten Verbindung (sie fragt im Pane erneut).

## Probe 12: Shell-Einstellungen ohne Datei auf dem Host, auch durch tmux (20. Dezember 2026)

**Frage:** Wie bekommt die Shell eines Panes die eigenen Einstellungen des Nutzers, ohne dass auf dem Host eine Datei entsteht, und geht das auch für eine Sitzung in tmux?

**Befehle:** zwei Skripte außerhalb des Repositorys mit einem eigenen tmux-Server in einem Wegwerf-Verzeichnis (`tmux -L rcprobe -f /dev/null`, eigenes `TMUX_TMPDIR`), bash 5.2.15 und tmux 3.3a auf dem Entwicklungsrechner. Geprüft wurde jeweils, ob eine Zeile am Ende der Einstellungen ausgeführt wird.

**Beobachtung:**

- bash liest seine Einstellungen aus einer Pipe (`bash --rcfile <(printf '%s' "$1")`); der Inhalt reist als ein Argument, bis mindestens 130 000 Bytes. Im Home bleibt keine Datei.
- Als Befehl einer tmux-Sitzung geht dasselbe bis 16 000 Bytes; bei 20 000 meldet tmux `command too long`.
- Eine Option des tmux-Servers nimmt den Inhalt in Stücken von 7000 Bytes (`set-option -as`), 60 000 Bytes kamen vollständig zurück, und die Shell einer Sitzung liest sie von dort (`tmux show-option -sqv`).
- `set-option` kennt kein `--`: Ein Stück, das mit einem Bindestrich beginnt, liest tmux als Schalter.
- Ein Server ohne Sitzung bleibt, wenn man ihm `exit-empty off` sagt; die Shell der Sitzung kann die Option nach dem Lesen entfernen und `exit-empty on` wieder setzen, danach endet der Server mit seiner letzten Sitzung wie zuvor.
- Beim Bau im Test gegen den Test-Server gefunden: Eine bash, die über `sshd` ohne eigenes Terminal läuft (`bash -c`), liest `~/.bashrc` des Hosts von sich aus. Der Zwischenschritt, der die Shell startet, braucht deshalb `--norc`.

**Entscheidung:** gebaut wie beobachtet, siehe `docs/SPEC.md` ("Shell-Einstellungen ohne Dateien"). Kein Hilfsprogramm auf dem Host außer bash und tmux; die Stücke werden so geschnitten, dass keines mit einem Bindestrich beginnt oder mit Semikolon oder Rückstrich endet, und die Einstellungen beginnen mit einer Leerzeile.

**Nicht geprüft:** tmux 3.4 bis 3.6, ein echter Host, eine Login-Shell, die nicht bash ist, ein Host ohne bash (das Pane endet dann mit der Meldung der Shell).

## Probe 13: Linken der Testprogramme und Größe des Build-Ordners (20. Dezember 2026)

**Anlass:** Der Nutzer sah `/usr/bin/ld` mit 60 % CPU in seiner Prozessliste, während er am selben Rechner arbeitete, und legte fest: "der buildordner darf nicht so gross werden, immer schon aufraeumen ab und zu".

**Beobachtung vorher** (`[profile.dev]` unverändert, also volle Debug-Informationen):
- `du -sh target/debug`: 122 GB nach zwei Tagen. Allein `target/debug/build/mimir-ui`: 78 GB in 558 Verzeichnissen.
- Jede Datei unter `tests/` eines Crates ist ein eigenes Programm, das gegen ganz GPUI gelinkt wird: 66 Testprogramme, davon 25 in `mimir-ui`. Ein Testprogramm von `mimir-ui` war 290 bis 390 MB groß, das Programm `mimir` 721 MB.
- `touch crates/mimir-ui/tests/locales.rs` (94 Zeilen), dann `cargo test -p mimir-ui --jobs 2 --no-run --test locales`: 29,7 Sekunden, fast alles davon im Linker.
- Cargo entfernt nichts von selbst: Mit jeder Änderung an den Abhängigkeiten bekommen alle Einheiten der eigenen Crates neue Verzeichnisse, die alten bleiben liegen.
- Nebenbefund: `ci/check.sh` nahm die Zahl der Jobs nur als Argument. `JOBS=2 ci/check.sh`, wie es einen Tag lang aufgerufen wurde, lief mit drei.

**Geändert:**
- `Cargo.toml`: `[profile.dev] debug = "line-tables-only"` und `[profile.dev.package."*"] debug = false`. Rückverfolgungen nennen weiter Datei und Zeile des eigenen Codes; einen Debugger benutzt hier niemand, die Tests laufen ohne Bildschirm. Release-Builds sind nicht berührt.
- `ci/tidy-target.sh` (von `ci/check.sh` vor jedem Lauf aufgerufen): entfernt Einheiten der eigenen Crates und Zwischenstände, die seit zwei Tagen kein Build angefasst hat; liegt `target/debug` danach noch über 40 GB, wird es ganz entfernt und neu gebaut. Es fasst nichts neben `target/debug` an, folgt keinem Link und tut nichts, solange in diesem Repository ein Build läuft. Test dazu auf einem nachgestellten Repository: `ci/tidy-target.test.sh`, 22 Prüfungen.
- `ci/check.sh`: Jobs als Argument oder als Variable `JOBS`, sonst zwei.

**Beobachtung nachher** (Build-Ordner vorher geleert):
- Voller Prüflauf aus leerem Ordner mit zwei Jobs: 22 Minuten 17 Sekunden, 2171 Tests bestanden. (Der letzte Lauf davor, mit vorhandenem Ordner und drei Jobs, brauchte 21 Minuten, bei hoher Last durch andere Arbeit am Rechner.)
- `du -sh target/debug`: 5,7 GB.
- Testprogramme: `workspace` 85 MB statt 390 MB, `locales` 21 MB statt 314 MB.
- Derselbe Versuch mit `locales.rs`: 5,5 Sekunden statt 29,7.
- Voller Prüflauf, wenn alles schon gebaut ist (zwei Jobs): 4 Minuten 11 Sekunden. Davor brauchte ein solcher Lauf 13 Minuten und mehr.

**Geprüft und verworfen:** die Vermutung, dass `-p mimir-ui` andere Kopien anlegt als `--workspace`. Ein Lauf mit `-p mimir-ui` nach dem vollen Lauf fand alle 535 Einheiten frisch und legte kein neues Verzeichnis an.

**Nicht geprüft:** ein schnellerer Linker (das Toolchain bringt `rust-lld` mit, auf dem System liegt `ld.gold`); die Testdateien eines Crates zu einem Programm zusammenzulegen, was aus 25 Link-Vorgängen einen machte, dafür aber bei jeder Änderung an einer Testdatei alle neu übersetzt. Beides ist erst nötig, wenn das Linken wieder auffällt.

**Entscheidung:** so bleiben. Volle Debug-Informationen nur vorübergehend und mit Grund wieder einschalten.

## Probe 14: Quelle für die Aufzeichnung der Agenten: Hooks oder OpenTelemetry (21. Dezember 2026)

**Anlass:** Vorgabe des Eigentümers: "also wenn das claude code mit so OTEL ist und man sich das auch zu mimir senden wuerde? also man kann einstellen ja oder nein aber volle transparenz zu haben was der Agent per SSH gemacht hat ist gewuenscht. 80% der SSH Verbindungen sind nur zu Agents die nur den Sinn haben claude code zu laufen." Später: "Selbst isolierte sollten aufzeichnen weil das isolieren ja eher von Mimir / AI selbst ist. und ansonsten aufzeichnen immer an".

**Frage:** Woraus speist Mimir eine Aufzeichnung dessen, was die Agenten (vor allem auf SSH-Hosts) getan haben: aus der Telemetrie von Claude Code (OpenTelemetry, OTLP) oder aus den Hooks, deren Socket Mimir schon je Gerät über die SSH-Verbindung weiterleitet?

**Befehle:** keine Programme gestartet (schriftliche Probe, kein Netz auf diesem Rechner für den Schreiber). Gelesen hat der Hauptagent am 21. Dezember 2026 zwei Seiten der Dokumentation; Teile davon lagen nur als Zusammenfassung vor, das ist unten gekennzeichnet:

- https://code.claude.com/docs/en/monitoring-usage
- https://code.claude.com/docs/en/hooks

**Beobachtung (Dokumentation, nicht ausprobiert):**

- Telemetrie wird mit `CLAUDE_CODE_ENABLE_TELEMETRY=1` eingeschaltet, dazu `OTEL_METRICS_EXPORTER` (`otlp`, `prometheus`, `console`, `none`), `OTEL_LOGS_EXPORTER` (`otlp`, `console`, `none`), `OTEL_EXPORTER_OTLP_PROTOCOL` (`grpc`, `http/json`, `http/protobuf`) und `OTEL_EXPORTER_OTLP_ENDPOINT`. Der Endpunkt ist in jedem Beispiel eine Adresse mit `http://` oder `https://`; zu Unix-Sockets schweigt die Seite. Kopfzeilen gehen über `OTEL_EXPORTER_OTLP_HEADERS`. Abstände: Metriken alle 60 000 ms, Ereignisse (Logs) alle 5000 ms.
- Metriken (nur als Zusammenfassung gelesen): `claude_code.session.count`, `lines_of_code.count`, `pull_request.count`, `commit.count`, `cost.usage` (USD), `token.usage` (Art `input`, `output`, `cacheRead`, `cacheCreation`), `code_edit_tool.decision`, `active_time.total`.
- Ereignisse `claude_code.*` (nur als Zusammenfassung gelesen): unter anderem `user_prompt`, `tool_result`, `api_request`, `api_error`, `tool_decision`, `api_refusal`, `permission_mode_changed`, `auth`, `mcp_server_connection`, `hook_execution_start` und `hook_execution_complete`, `compaction`, `subagent_completed`.
- Inhalte sind ab Werk aus: `OTEL_LOG_USER_PROMPTS`, `OTEL_LOG_TOOL_DETAILS` (Befehle von Bash, Eingaben der Tools), `OTEL_LOG_TOOL_CONTENT`, `OTEL_LOG_RAW_API_BODIES` und `OTEL_LOG_ASSISTANT_RESPONSES`. `session.id` und `user.account_uuid` stehen ab Werk in den Metriken.
- Die `.claude/settings.json` eines Repositorys kann die Variablen des Exporters nicht setzen; verwaltete Einstellungen können sie erzwingen. `OTEL_*` wird nicht an Unterprozesse weitergegeben.
- Hooks (Seite hooks; Felder der einzelnen Ereignisse nur als Zusammenfassung gelesen): Ereignisse `SessionStart`, `Setup`, `UserPromptSubmit`, `UserPromptExpansion`, `PreSkillShellCommand`, `PreToolUse`, `PermissionRequest`, `PermissionDenied`, `PostToolUse`, `PostToolUseFailure`, `PostToolBatch`, `Notification`, `MessageDisplay`, `SubagentStart`, `SubagentStop`, `TaskCreated`, `TaskCompleted`, `Stop`, `StopFailure`, `Interrupt`, `TeammateIdle`, `InstructionsLoaded`, `ConfigChange`, `CwdChanged`, `DirectoryAdded`, `FileChanged`, `WorktreeCreate`, `WorktreeRemove`, `PreCompact`, `PostCompact`, `PreModelSwitch`, `PostModelSwitch`, `Elicitation`, `ElicitationResult`, `SessionEnd`. `PostToolUse` trägt `tool_name`, `tool_input`, `tool_response`, `tool_use_id` und `duration_ms`; `UserPromptSubmit` trägt `prompt`; `SubagentStart` `agent_id` und `agent_type`; `SubagentStop` `agent_id`, `agent_type`, `agent_transcript_path` und `last_assistant_message`; `SessionStart` `source`; `SessionEnd` `reason`; `PermissionRequest` `tool_name` und `tool_input`; `PermissionDenied` `tool_name`, `tool_input`, `tool_use_id` und `reason`.

**Abwägung:**

- **Der Weg vom Host.** OTLP braucht einen Endpunkt über TCP oder HTTP. Von einem SSH-Host aus hieße das: entweder ein Port auf der Loopback-Schnittstelle des Hosts, der über die Verbindung zurückgeleitet wird (`ssh -R 127.0.0.1:<Port>:…`), oder ein neuer offener Port. Auf einen Port der Loopback-Schnittstelle kann **jeder lokale Nutzer des Hosts** schreiben (anders als auf den Unix-Socket in `~/.mimir-rs`, Verzeichnis 0700, Socket 0600) und so Einträge für Mimirs Panes fälschen oder die Aufzeichnung fluten; Kopfzeilen mit einem Geheimnis (`OTEL_EXPORTER_OTLP_HEADERS`) lägen in der Umgebung des Agenten, die jeder Prozess des Nutzers lesen kann. Dazu kommt ein Empfänger für OTLP (HTTP und Protobuf oder gRPC) in Mimir: ein lauschender Dienst und neue Bibliotheken, also mehr Angriffsfläche und eine neue Abhängigkeit. Die Hooks dagegen laufen schon heute über einen Unix-Socket je Profil und Gerät, nur für den Nutzer, über seine eigene SSH-Verbindung, ohne Port und ohne neuen Dienst ("Hooks über SSH").
- **Was die Telemetrie zusätzlich brächte:** Token, Kosten und Fehler der API (`api_request`, `api_error`, `cost.usage`, `token.usage`). Alles, was die Aufzeichnung zeigen soll (welches Tool, welcher Befehl oder Pfad, Ergebnis, Dauer, Unteragenten, Beginn und Ende der Sitzung, Freigaben), tragen die Hooks auch, und Inhalte nur auf ausdrücklichen Wunsch (`prompt`, `last_assistant_message`). Für die Befehle bräuchte die Telemetrie ohnehin `OTEL_LOG_TOOL_DETAILS=1`, also eine Änderung an der Umgebung jedes Agenten.
- **Zuordnung zum Pane:** Hooks erben `MIMIR_PANE_MARK` und `MIMIR_HOOK_SOCKET` aus dem Pane; Mimir ordnet jede Zeile genau einem Pane zu (lokal über die Prozesse bewiesen, über SSH über Verbindung und Kennung). Telemetrie trägt `session.id`, aber keine Kennung des Panes; die Zuordnung wäre wieder ein Raten über Verzeichnisse.
- **Einrichtung:** Die Hooks richtet Mimir schon in einem Schritt ein und entfernt sie Byte für Byte; dieselbe Einrichtung nimmt die Einträge für die Aufzeichnung mit. Für Telemetrie müsste Mimir Umgebungsvariablen in jede Sitzung auf dem Host bringen (Pane-Umgebung) oder in verwaltete Einstellungen (root, nicht Mimirs Sache).

**Entscheidung:** Die Schlussfolgerung des Hauptagenten wird bestätigt. Die Aufzeichnung wird auf dem Socket der Hooks gebaut (weitergeleiteter Unix-Socket je Gerät, nur die Verbindung dieses Nutzers), ohne lauschenden TCP-Port. OpenTelemetry wird nicht gebaut; die Möglichkeiten dafür (Token und Kosten, nur lokal oder mit Port auf dem Host) stehen in `docs/BLOCKED.md` unter "OpenTelemetry als zusätzliche Quelle: wartet auf den Eigentümer". Gebautes in `docs/SPEC.md`, "Aufzeichnung der Agenten".

**Nicht geprüft:** ob `PostToolUse` `duration_ms` in jeder Version trägt (Mimir nimmt es, wenn es da ist), ob ein OTLP-Exporter von Claude Code einen Unix-Socket als Endpunkt annimmt (die Dokumentation schweigt; selbst wenn, bliebe der Empfänger in Mimir), und alles an einem echten Claude Code.

## Noch ausstehende Proben

| Nr. | Frage | Fertig, wenn |
| --- | --- | --- |
| - | keine; der Versuch zu Probe 6 ist nach Meilenstein 4 verlegt | - |

## G15: Welche Zeile zeigt die Frage vor Enter? (24. Dezember 2026)

- **Befehl:** ein Testprogramm (`target/m2/g15/line_at_cursor_shells.rs`, Ausgabe in `run.log` daneben) startet `bash --noprofile --norc -i` und `dash -i` in einem Terminal mit 40 Spalten, nackt und in einem eigenen tmux, tippt Befehle mit 38 bis 100 Zeichen und liest `line_at_cursor()`, auch nach schmaler und wieder breiter, nach Pos1 und Einfügen, nach Strg+R und in der zweiten Zeile eines `for`. zsh und fish sind auf diesem Rechner nicht installiert und nicht gemessen.
- **Beobachtung:** bash trägt die Umbruchmarke in jedem Fall, nackt wie in tmux; die ganze Zeile steht in der Frage. **dash in tmux, nachdem das Pane schmaler wurde:** Die obere Zeile ist voll und trägt keine Marke; die Frage zeigte nur den Rest. **Zweite Zeile eines mehrzeiligen Befehls** (beide Shells): nur `> …`, obwohl Enter alles ausführt.
- **Entscheidung:** Lieber zu viel als zu wenig. Eine bis zur letzten Spalte gefüllte Zeile ohne Marke gilt als fortgesetzt (nicht auf dem zweiten Bildschirm, nicht am Rahmen eines Kastens), und hinter einer Fortsetzungs-Eingabe (`> `) kommen die Zeilen davor mit, höchstens 50. Frage und Richter lesen denselben Text. Zu viel gezeigt wird eine genau volle Zeile Ausgabe direkt über dem Prompt. Damit ist auch gedeckt, was fish und zsh vermutlich tun (sie zeichnen selbst); gemessen ist das nicht.

## Vermerk über ein verpasstes Ende: Wie lange braucht ein kleiner Schreibvorgang? (26. Dezember 2026)

- **Frage:** Reicht eine halbe Sekunde (`END_NOTE`), um den Vermerk `end-missed` zu schreiben, wenn die Platte gerade das Langsame ist?
- **Befehl:** eine kleine Datei schreiben, `fsync`, umbenennen, `fsync` auf das Verzeichnis, wie `mimir_core::whole_file::write`; auf der SD-Karte (`/tmp`, dort liegt auch das Home) dieses Pi, während `ci/check.sh 2` läuft. Erste Messung (25. Dezember, 360 Schreibvorgänge) mit dem Vorgänger dieses Durchlaufs, zweite (26. Dezember, 700 Schreibvorgänge, alle 2 Sekunden einer) mit einem Python-Skript.
- **Beobachtung:** Erste: Median 13 ms, längster 1885 ms. Zweite: Median 11 ms, 99 % unter 51 ms, fünf über 500 ms, davon einer über 3 Sekunden (4694 ms).
- **Entscheidung:** Keine Frist, die reicht. Statt eines Vermerks nach dem Ende schreibt jeder Lauf ein Merkzeichen an seinem Anfang und löscht es als Letztes (`docs/SPEC.md`, "Ein Ende, das nicht sauber war"). Fehlt nichts mehr rechtzeitig, kann auch nichts verloren gehen; `END_NOTE` entfällt.
- **Nicht geprüft:** ob `END_THREADS` (1 Sekunde für Threads, die eine Datei schreiben) aus demselben Grund zu kurz ist.

## Wie zeigt bash eine Einfügung, die höher ist als das Terminal? (26. Dezember 2026)

- **Frage:** Warum wartet Abnahmetest 5 (40 eingefügte Zeilen) vergeblich auf das `:` hinter der Einfügung? Zeigt Mimirs Terminal eine lange Einfügung falsch?
- **Befehl:** 40 Zeilen `touch …/NN` mit Klammern (`ESC [200~` bis `ESC [201~`) an eine bash 5.2 in einem Terminal von 80 mal 24, dann `:`; einmal die rohen Bytes der bash gelesen (Python, `pty`), einmal dasselbe in einem eigenen tmux 3.3a und mit `capture-pane` angesehen, einmal in Mimir (`ci/e2e.sh x11`).
- **Beobachtung:** Vor Enter lief keine Zeile, danach alle 40. Readline schreibt ab der letzten Zeile des Bildschirms jede weitere Zeile mit `\r` über dieselbe Bildschirmzeile. Die Einfügung endet mit einem Zeilenumbruch, also steht das `:` am Anfang dieser Zeile, über dem ersten Zeichen von Zeile 39 (`:ouch …/39`). tmux und Mimir zeigen dasselbe. Mit 10 Zeilen steht das `:` wie erwartet allein in der letzten Zeile.
- **Entscheidung:** Mimir zeigt es richtig; das Skript erwartete etwas, das bash nie zeigt. `e2e/acceptance.py` verlangt jetzt genau diese letzte Zeile: vorher `touch …/39`, danach dieselbe mit `:` als erstem Zeichen. Der Beweis nach Reihenfolge (TQ-4) bleibt. Test 6 scheiterte zuerst nur daran, dass das `:` noch in der Eingabe stand; danach zeigte er einen eigenen Fehler (nächster Punkt).
- **Test 6, eigene Ursache (im Programm):** War Strg einmal in einem Verzeichnis ohne Remote gedrückt, öffnete Strg+Klick auf `!243` nach dem Wechsel in das Projekt nichts mehr, auch nach 60 Sekunden nicht. Das Pane fragte nur dann nach dem Remote, wenn es Strg neu gehen sah; ein Fenster ohne Tastatur (so ist es unter Xvfb ohne Fensterverwaltung) erfährt vom Loslassen nichts. Nachgestellt mit `target/m2/look/two-ref2.sh`: Zeiger ohne Strg wegbewegt, und der nächste Klick ging. Mit Tastatur im Fenster war der Verweis bis zu 30 Sekunden tot. Behoben: Der Klick ist selbst ein Anlass zu fragen, und Enter beendet die Frist der Antwort (`docs/SPEC.md`, "MR- und Issue-Verweise").

## Legt `PREPARE_HOOK_SOCKET` das Verzeichnis unter jeder Shell gleich an? (26. Dezember 2026)

- **Frage:** Das Skript, das auf einem Host `~/.mimir-rs` für den Hook-Socket prüft und anlegt, war nur unter dash gelaufen.
- **Befehl:** der Text aus `crates/mimir-core/src/ssh.rs` mit `sh -c … mimir .mimir-rs hook-a.sock` in leeren Scratch-Homes, je einmal unter dash, bash 5.2, `bash --posix` und busybox sh; sieben Fälle.
- **Beobachtung:** in allen vieren gleich: neu, schon da und toter Socket -> 0, Verzeichnis leer; Verzeichnis ist ein Link -> 46; Link oder Datei an der Stelle des Sockets -> 51, beides bleibt stehen; Home für andere schreibbar -> 50.
- **Entscheidung:** nichts zu ändern.

## Probe 8, zweiter Nachtrag: Tippen mit Mimirs eigener Fensterleiste

**Datum:** 31. Dezember 2026

**Frage:** Hält die Eingabe ihr Ziel (in Ruhe 90 % unter 33 ms, unter voller Last unter 50 ms), wenn Mimir unter Wayland mit Software-Rendering die Leiste des Fensters selbst zeichnet und dafür den Grund des ganzen Fensters malt?

**Befehl:** `MIMIR=<Release-Build mit Testmodus> DISPLAY_SERVER=wayland WINDOW_BAR=mimir|system [TITLE_HEIGHT=27] [FILLS=1920x1080] MODES=tmux LOADS="0 4" SAMPLES=60 e2e/latency.sh`, labwc mit pixman; Deckung mit einer Kopie von `target/m1/opaque-check.sh`.

**Beobachtung** (90 % der Tasten unter; Rechenzeit je Taste in Ruhe):

| Fenster | Leiste | in Ruhe | vier Schleifen daneben | Rechenzeit |
| --- | --- | --- | --- | --- |
| 1000 x 650 | des Systems | 17 ms | 33 ms | 13 ms |
| 1000 x 650 | Mimirs | 18 ms | 38 ms | 29 ms |
| 1920 x 1080, füllt den Schirm | des Systems | 18 ms | 38 ms | 21 ms |
| 1920 x 1080, füllt den Schirm | Mimirs | **41 ms** | **73 ms** | 69 ms |

Ein Blick auf die Pixel dauert rund 16 ms; feiner ist die Messung nicht. Ohne tmux sind die Werte im kleinen Fenster dieselben. Mit Mimirs Leiste ist der Grund deckend: Ein rotes Fenster dahinter scheint nicht durch.

**Entscheidung:** Die Vorgabe bleibt `window_bar: "auto"`: unter Wayland mit Software-Rendering, also auf dem Pi, zeichnet das System die Leiste, und die Tabs stehen darunter. Im kleinen Fenster hielte Mimirs Leiste das Ziel, bei Full HD verfehlt sie es deutlich. Wer sie will, wählt sie in den Einstellungen, "Fensterleiste"; die Wahl gilt sofort. **Weiter:** nur die Fläche neu malen, die sich geändert hat, oder ein GPUI, das ein Fenster mit eigener Leiste deckend lässt.

## Startet Chromium in einer Box? Und was kostet die Hand?

**Datum:** 31. Dezember 2026

**Frage:** Startet Chromium mit seinem eigenen Sandkasten in einer Box, seit die Hand die Nachrichten sendet (`docs/SPEC.md`, "Die Hand in der Box")? Endet die Box trotzdem mit ihrem Pane, und was kostet der Umweg?

**Befehl:** `mimir box -- <Programm>` aus Release-Builds (`fa56a712` ohne Hand, `6cd30a53` mit), eigenes HOME, kein Bildschirm; Chromium 148 mit `--headless` und ohne `--no-sandbox` und `--no-zygote`, bedient über `--remote-debugging-pipe` wie von Playwright; Zeiten je Aufruf mit Python, 20 000 `sendmsg`, je 5 000 der übrigen, dreimal abwechselnd. Skripte in `target/m2/pipe-l9/bh`.

**Beobachtung:**

- **Chromium startet**, führt das Skript der Seite aus und schreibt ein Bild. Seine Seite `chrome://sandbox` sagt "You are adequately sandboxed" (Namensräume und Seccomp an). Ohne Hand endet es wie vorher, bevor es eine Seite lädt. Playwright selbst lief nicht: Es ist auf dem Rechner nicht für sich eingerichtet.
- Der Empfänger hört bei `sendmsg`, `sendmmsg` und `sendto` an einen Namen die Nummer des Absenders. Nach `kill -STOP` oder `kill -KILL` auf die Hand kommt wieder 0 an (nach `STOP` einmal mit fünf Sekunden Wartezeit), und das Fenster sagt es.
- Die Hand hat genau ein Recht (`CAP_SYS_ADMIN` im Namensraum der Box) und braucht es. **Nimmt man das Abholen ihres Endes heraus, endet keine Box mehr:** Was dazu aus der Erinnerung an den Kernel geschrieben war, stimmt.
- Ein Pane mit sechs Prozessen, die ohne Pause senden, ist 0,02 s nach dem Schließen ganz fort, auch mit angehaltener oder beendeter Hand.

| Je Aufruf | ohne Hand | mit Hand |
| --- | --- | --- |
| `sendmsg`, 1 Byte, `socketpair` | 0,04 ms | 0,07 bis 0,08 ms |
| `sendmsg`, 100 kB | 0,10 bis 0,11 ms | 0,16 bis 0,23 ms |
| `sendto` an einen Namen | 0,45 bis 0,47 ms | 0,49 bis 0,50 ms |
| `connect` (TCP und Name) | 0,19 und 0,47 ms | gleich |
| eine Box öffnen und beenden | 27 ms | 30 ms |

**Entscheidung:** Die Hand bleibt; die Box bleibt ab Werk aus. Eine Nachricht, mit der Deskriptoren reisen, sagt weiter 0; Chromium braucht es nicht.

## Probe 8, dritter Nachtrag: Tippen mit der Ecke, die Leiste des Systems vom Compositor verborgen

**Datum:** 31. Dezember 2026

**Frage:** Der Eigentümer verbirgt die Leiste des Systems mit einer Fensterregel von labwc (`SetDecorations border`). Hält die Eingabe dort ihr Ziel, und kostet die Ecke der Leiste (Logo, Name, Knopf, eine Haarlinie) etwas?

**Befehl:** `MIMIR=<Release-Build mit Testmodus> DISPLAY_SERVER=wayland WINDOW_BAR=system BAR_HIDDEN=1 FILLS=1920x1080 MODES=tmux LOADS="0 4" SAMPLES=60 e2e/latency.sh` (`BAR_HIDDEN` ist neu: dieselbe Regel im eigenen labwc); zum Vergleich `TITLE_HEIGHT=27` und `WINDOW_BAR=mimir`. Dann dreimal abwechselnd mit einem Build ohne Ecke (vom 31. Dezember, 01:47) und einem mit ihr, je 100 Tasten unter Last. Auf dem Rechner liefen dabei das Mimir des Eigentümers und seine Agenten (Last 2 bis 3,5).

**Beobachtung** (90 % der Tasten unter; Rechenzeit je Taste in Ruhe), 1920 x 1080:

| Leiste | in Ruhe | vier Schleifen daneben | Rechenzeit |
| --- | --- | --- | --- |
| des Systems, von der Regel verborgen (zwei Läufe) | 18 und 21 ms | 51 und 51 ms | 20 bis 22 ms |
| des Systems, zu sehen | 36 ms | 52 ms | 21 ms |
| Mimirs | 42 ms | 81 ms | 67 ms |

| Unter Last, verborgen, abwechselnd | 1 | 2 | 3 |
| --- | --- | --- | --- |
| ohne Ecke | 50 ms | 37 ms | 41 ms |
| mit Ecke | 45 ms | 50 ms | 43 ms |

Die mittlere Taste liegt unter Last mit und ohne Ecke bei 31 bis 34 ms, die Rechenzeit bei 15 bis 16 ms. Die Werte vom Vormittag (38 ms mit der Leiste des Systems, 73 ms mit Mimirs) sind heute Nachmittag bei beiden Leisten höher; der Build ohne Ecke streut ebenso, es liegt also am Rechner und nicht an der Ecke.

**Entscheidung:** Die Ecke bleibt, sie kostet nichts Messbares. Die Leiste des Systems durch eine Regel zu verbergen ist auf dem Pi der schnelle Weg zu einem Fenster ohne sie: in Ruhe im Ziel (33 ms), unter voller Last an dessen Rand (50 ms). Mimirs eigene Leiste verfehlt es bei Full HD weiter; die Vorgabe bleibt `auto`.

## Text und Enter an einen Agenten: von Hand, hier und über SSH, und unter Last

**Datum:** 31. Dezember 2026

**Frage:** Kommt das Enter nach dem Text an, einzeln und nur beim Agenten, auch wenn der Rechner beschäftigt ist? Über SSH wartet Mimir dafür feste 700 ms.

**Befehl:** das gebaute Programm mit Testmodus unter einem eigenen X11, `mimir mcp` als Client der Stufe 4, der eine Schalter an. Der "Agent" ist eine Kopie von `python3` an einem Installationsort von Claude Code (`~/.local/share/claude/versions/1.0.0`), die das Terminal auf Tasten stellt, die Einfügemarken verlangt und jedes gelesene Stück mit Uhrzeit aufschreibt. Der "Host" ist ein eigener `sshd` auf 127.0.0.1. Last: zwölf Schleifen auf vier Kernen (Last 11,6).

**Beobachtung:**

| Pane | Texte mit Enter unter Last | Text zuerst, Enter allein | Abstand |
| --- | --- | --- | --- |
| dieser Rechner, tmux | 12 | 12 | 0,18 bis 0,28 s |
| SSH mit tmux | 11 | 11 | 0,8 bis 1,2 s |
| SSH ohne tmux | 11 | 11 | 0,8 bis 1,3 s |

- Ein Agent, der vier Sekunden nicht liest: Das Enter bleibt aus, der Client hört es in Worten. Der Text steht dann in der Eingabe, und der nächste hängt sich an.
- Das Pane 100 bis 200 ms nach dem Text geschlossen (Strg+Umschalt+I): kein Enter. Angehaltener Agent, Kopie von `bash` namens `claude`, hier und über SSH: `sudo true` mit Enter fragt.
- Nach einem Neustart von Mimir mit einem Agenten in tmux: Eine Zeile mit Enter kommt an, für zwei Zeilen fragt Mimir.
- `RUNS_FILE` unter `dash`, `bash` und `busybox sh`: Programm, Skript hinter einem Link und eine tote Nummer richtig.
- Mimirs Hook fragt (`rm`): Enter und Text des Clients fragen; nach dem eigenen Enter des Nutzers geht das nächste wieder durch. Eine Frage des Agenten selbst hält nichts auf.

**Entscheidung:** 700 ms und 120 ms bleiben. Nicht probiert: eine langsame Leitung, ein echter Host, ein echter Agent mit Anmeldung, eine Verbindung, die mitten im Aufruf abreißt (nur im Test).

## Echtes Claude Code ohne Konto, und wann sein Dialog steht (1. Januar 2027)

**Aufbau.** Claude Code 2.1.358 (eine Kopie des Programms in einem eigenen Home) gegen eine nachgemachte Messages-Schnittstelle auf `127.0.0.1` (`target/m2/pipe-l12/hand/fakeapi.py`): Auf "RUN …" antwortet sie mit einem Aufruf von `Bash`. Kein Konto, kein Schlüssel, nichts geht nach außen. Mimir im Testmodus unter einem unsichtbaren X11, Hooks über die Seite "Hooks" eingerichtet, ein KI-Client über `mimir mcp`. Dasselbe auf einem Test-`sshd`, dessen Weg jedes Stück 0,3 s aufhält.

**Beobachtet.**

- Text und Enter eines Clients kommen an, hier und auf dem Host mit tmux. Über den langsamen Weg dauert ein Aufruf etwa zwölf Sekunden.
- Den eigenen Dialog des Agenten ("Do you want to create new.txt?") beantwortet das Enter eines Clients ohne Frage.
- Claude Code startet in einem Verzeichnis mit Zeilenvorschub im Namen und nennt es so in `cwd`. Der Hook fragt dann, ohne dass Mimir von einer Prüfung hört; im Protokoll steht nur sein letztes Wort.
- **Der Dialog steht, während der Hook `PermissionRequest` noch läuft.** Mit einem Hook, der sechs Sekunden wartet, war er nach einer Sekunde zu sehen. Auf dem Host lagen zwischen `PreToolUse` und `PermissionRequest` im Protokoll 1,1 s.
- Kein Enter eines Clients beantwortete eine Frage von Mimirs Hook: Verzeichnis mit Zeilenvorschub, Aufruf über 64 KiB, angehaltenes Mimir (`mimir_late`), Ersetzen des Hooks selbst, Host ohne gehörte Prüfung. **Eine Ausnahme**, in der Spezifikation genannt: Wird der Hook getötet, nachdem der Kern "keine Entscheidung" gezählt hat, geht das Enter durch.
- "Stufe des Panes senken", "Stufe des Clients senken", "Client entfernen" und "Trennen", geklickt, als der Text schon auf dem Schirm des Hosts stand: In allen vier Fällen kam kein Enter an, der zweite Eintrag im Protokoll sagt "abgelehnt".

**Kosten der Zeile, mit der der Hook sein letztes Wort sagt.** Je 60 Aufrufe in einem Pane, abwechselnd, Testbau, Hook vorher gegen nachher: `rm -rf x` (fragt) Median 13,8 gegen 17,0 ms, 90 % unter 22 und 28 ms. `ls` (keine Zeile) 11,7 gegen 13,5 ms, 90 % unter 28 und 26 ms, also etwa die Streuung der Messung.

**Entscheidung.** Auf Hosts mit prüfenden Hooks hält der Beginn eines geprüften Aufrufs das Enter eines Clients (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas").

## Welches Ereignis belegt, dass kein Dialog steht? (1. Januar 2027)

**Frage.** Mimir weiß manchmal nicht, ob in einem Pane eine Frage seines Hooks steht. Womit endet das? Die Prüfung von `43d38de9..c481c9e0` nannte `Stop` und die Meldung `idle_prompt` als unsicher und schlug den nächsten Prompt vor.

**Aufbau.** Claude Code 2.1.358 ohne Konto in einem eigenen Home und einem eigenen tmux, gegen die nachgemachte Schnittstelle aus dem Abschnitt davor; sie startet jetzt auch Unteragenten im Hintergrund ("AGENT …", `target/m2/pipe-l13/hand/fakeapi.py`). Ein Hook auf jedem Ereignis schreibt mit, was Claude Code sagt (`hooklog.py`, `cc.sh`). `messageIdleNotifThresholdMs` steht auf 5 Sekunden.

**Beobachtet.**

| Lage | Was Claude Code schickt |
| --- | --- |
| Der Dialog eines Unteragenten steht, der Zug des Agenten endet | `Stop`, während der Dialog steht |
| Derselbe Dialog steht, ein **zweiter** Unteragent wird fertig | `SubagentStop`, dann **`UserPromptSubmit`** (sein Inhalt ist `<task-notification>…`) und `Stop`, ohne dass jemand etwas getippt hat |
| Derselbe Dialog steht zwei Minuten | kein `idle_prompt`; einmal `permission_prompt` nach 6 s |
| Der Dialog des Agenten selbst wird mit Esc beendet | nichts, bis zum nächsten Prompt |
| "No" im Dialog eines Unteragenten | `SubagentStop`, `UserPromptSubmit`, `Stop` |
| Unteragenten mit Strg+X Strg+K beendet | kein `SubagentStop`; `UserPromptSubmit`, `Stop` |
| `/clear`, während ein Unteragent läuft | `SessionEnd`, `SessionStart`; der Unteragent läuft weiter, sein Dialog kommt unter der **neuen** Sitzung |
| jedes `PermissionRequest` | keine `tool_use_id`; die des Unteragenten steht als `agent_id` dabei |

**Folge, im gebauten Programm gesehen.** Zwei Unteragenten im Hintergrund, der eine ruft `rm -rf y1`, Mimirs Hook fragt, der andere wird nach 18 s fertig; ein KI-Client schickt alle paar Sekunden Enter. Mit `c481c9e0` **löschte das Enter des Clients `y1`**, ohne dass Mimir jemanden fragte und ohne verlorene Zeile: Der Vermerk über die Frage endete mit dem `UserPromptSubmit`, das Claude Code sich selbst schickt. Mit der neuen Regel wartete jedes der Enter auf den Nutzer, hier und auf dem Test-Host; `y1` blieb.

**Ein Hook des Nutzers, der 12 s braucht, auf dem Test-Host.** Verzeichnis mit Zeilenvorschub im Namen, der prüfende Hook fragt also, ohne Mimir zu erreichen: Zwischen `PreToolUse` und `PermissionRequest` lagen 12,1 s. 107 Enter eines Clients in 24 s, keines ging durch.

**Kosten des letzten Worts, auch wo der Hook nichts fragt.** Je 60 Aufrufe in einem Pane, abwechselnd, Testbau, Hook vorher gegen nachher, Rechner in Ruhe: `ls` (fragt nicht, sagt es jetzt) Median 11,9 gegen 15,6 ms, 90 % unter 20 und 54 ms; `rm -rf x` (fragt, sagte es schon) 17,2 gegen 17,2 ms. Also rund 4 ms je geprüftem Aufruf; die 90 % streuen auf diesem Rechner von Lauf zu Lauf stärker als das.

**Entscheidung.** Die Unsicherheit endet nur mit einem `UserPromptSubmit`, das auf ein Enter des Nutzers (oder eines mit seinem Ja) folgt (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas").

## Ein Prompt belegt nichts: was wirklich zeigt, dass kein Dialog steht (1. Januar 2027)

**Anlass.** Die Prüfung von `c481c9e0..9d07e04f` fand, dass die Antwort auf einen Dialog und ein selbst geschickter Prompt zusammen die Unsicherheit beenden. Beim Nachmessen fiel die Annahme darunter.

**Aufbau.** Wie im Abschnitt davor (Claude Code 2.1.358 ohne Konto, eigenes Home, nachgemachte Schnittstelle); der Hook schreibt jetzt auch mit, womit ein Prompt beginnt und was `Stop` über den Hintergrund sagt (`target/m2/pipe-l14/hand/`, `hooklog.py`, `hookraw.py`; Mitschriften `measured-events.log`, `measured-raw.log`). `messageIdleNotifThresholdMs` auf 5 Sekunden.

**Beobachtet.**

| Lage | Was geschieht |
| --- | --- |
| Der Dialog eines Unteragenten steht, du tippst eine Zeile und drückst Enter | Die Zeile geht in die Eingabe ("Send or clear your message to answer"), **`UserPromptSubmit` kommt, der Dialog bleibt stehen** |
| Dasselbe am Dialog des Agenten selbst | ebenso: `UserPromptSubmit`, der Dialog bleibt stehen |
| `Stop`, während ein Unteragent läuft oder fragt | nennt ihn in `background_tasks` (`"type": "subagent"`, `"status": "running"`) |
| `Stop` nach `/clear` mit einem Unteragenten aus der Sitzung davor | nennt ihn auch |
| `Stop`, nachdem der letzte fertig, abgelehnt oder mit Strg+X Strg+K beendet ist | `background_tasks: []` |
| Eine Shell läuft im Hintergrund | `"type": "shell"` in der Liste; `idle_prompt` kommt |
| `idle_prompt` bei offenem Dialog | kam nicht (75 s, 140 s) |
| `idle_prompt`, während ein Unteragent ohne Dialog arbeitet | kam nicht (40 s), erst 5 s nach dem nächsten `Stop` |
| Ein Prompt, getippt, während der Agent arbeitet | `UserPromptSubmit` sofort, nicht erst, wenn er an der Reihe ist |
| Prompts, die Claude Code sich selbst schickt | Unteragent fertig, abgelehnt oder beendet, Shell im Hintergrund fertig: beginnt mit `<task-notification>`. **Ein geplanter Prompt (`ScheduleWakeup`): gewöhnlicher Text, nicht zu unterscheiden** |
| Zwei Dialoge | der ältere zuerst ("1 of 2"); `PermissionRequest` kommt, sobald einer in der Reihe steht, nicht erst, wenn er zu sehen ist |
| Ein `PreToolUse`-Hook, der 25 s wartet | "running PreToolUse hook · 7s"; Tippen geht, Esc bricht ab, der Befehl läuft nicht |

**Folge.** Mit `9d07e04f` genügte ein einziger Dialog von Mimirs Hook und eine Zeile, die du daneben tippst: Das nächste Enter eines Clients war das Ja. Weder dein Prompt noch dein Enter sagt etwas über einen Dialog.

**Entscheidung.** Die Unsicherheit und eine bekannte Frage enden, wenn der Agent nach deinem Prompt zur Ruhe kommt: `Stop` ohne laufende Aufgaben außer Shells, oder `idle_prompt` (`docs/SPEC.md`, "Der Agent fragt gerade selbst etwas"). Der Prompt bleibt als zweite Bedingung, weil ein Programm im Pane Ereignisse fälschen kann, dein Enter aber nicht.

## Dieselbe Sitzung in zwei Prozessen, Ziffern im Dialog, Hooks während des Laufs (1. Januar 2027)

**Anlass.** Die Liste "zu probieren" der Prüfung von `9d07e04f..0f95595d`.

**Aufbau.** Wie im Abschnitt davor (Claude Code 2.1.358 ohne Konto, eigenes Home, eigener tmux-Server, nachgemachte Schnittstelle; `target/m2/pipe-l15/hand/`, Mitschriften `measured-events.log`, `measured-raw.log`).

| Lage | Was geschieht |
| --- | --- |
| `claude -p --resume <Kennung> hi` in einem zweiten Fenster | **dieselbe `session_id`**: `SessionStart` (`resume`), `UserPromptSubmit`, `Stop` mit leerer Liste, `SessionEnd` |
| Ziffer einer Wahl im Dialog | wählt sofort, ohne Enter |
| Ziffer, die es nicht gibt (9 bei vier Wahlen) | setzt nur die Marke (hier auf 4), der Dialog bleibt |
| "Nein" mit seiner Ziffer | der Dialog schließt, **kein Ereignis**; das nächste ist der `UserPromptSubmit` deines nächsten Prompts |
| Einträge aus `settings.json` genommen, während Claude Code läuft | **ab sofort kein Ereignis mehr**; wieder eingetragen: sofort wieder welche |
| `/resume <andere Sitzung>` neben dem Dialog eines Unteragenten | `SessionEnd`, `SessionStart`; der Dialog steht weiter, und `Stop` der nächsten Sitzung nennt den Unteragenten |
| `/rewind` neben einem solchen Dialog | einmal öffnete sich die Auswahl, und der Dialog stand danach noch; zweimal beantwortete das Enter hinter `/rewind` den Dialog selbst. Ein Zurückspulen, während der Dialog steht, gelang nicht |
| `Stop` neben einem Monitor | `"type": "monitor"`, zählt nicht als Ruhe; `idle_prompt` kommt nach der Frist trotzdem |
| `Stop` neben einem Workflow | `"type": "workflow"`; nach seinem Ende leer, danach `idle_prompt` |

Nicht geprüft: ein Mitglied eines Teams als Hintergrundaufgabe.

**Entscheidung.** Die Ruhe zählt nur von dem Prozess, der den Prompt des Nutzers bekam. Eine Ziffer beendet keine Frage, lässt aber das nächste Enter wieder als Prompt zählen. Die Ausnahme "kein meldender Hook" gilt nicht, wo sich eine Datei seit dem Start des Agenten geändert hat.

**Im gebauten Programm** (Testbau, ein Client mit Schlüssel, der eine Schalter an, ein echtes Claude Code im Pane; `m1c.txt`, `l5.txt`, `k.txt`, `l1.sh`, `l7.txt`, `own.txt` in `target/m2/pipe-l15/hand/`), jeweils `0f95595d` gegen den Zweig `l30-tip`:

| Versuch | vorher | jetzt |
| --- | --- | --- |
| Zwei prüfende Einträge, einer fragt nach `rm`, der andere sagt "ich frage nichts"; ein zweiter Unteragent läuft, der Nutzer tippt eine Zeile neben den Dialog | das Enter des Clients bestätigte, **das Verzeichnis war weg** | jedes Enter wartet |
| Der zweite Hook wird nach dem Urteil des Kerns beendet, die Hülle um ihn fragt | bestätigt | wartet |
| `claude -p --resume <Kennung>` in einem zweiten Fenster, das vor das erste getauscht wurde | bestätigt | wartet |
| Dasselbe ohne Tausch | die Zeilen werden abgewiesen (nur das erste Fenster gilt als das Pane) | ebenso |
| Zwei Dialoge, Einträge herausgenommen, Mimir neu gestartet, der Nutzer beantwortet den ersten mit Enter | das nächste Enter bestätigte den zweiten | wartet |
| "Nein" mit der Ziffer, dann ein Prompt des Nutzers | nicht gemessen | danach geht das Enter des Clients ohne Frage |
| Ein Hook, ein eigener Dialog des Agenten (`mkdir`), auch der eines Unteragenten | | geht ohne Frage, wie gewollt |

## Ein Hook, der lange wartet, und einer, der nie startet (1. Januar 2027)

**Anlass.** "Mimir fragt im eigenen Fenster" in `docs/SPEC.md`; die Liste "zu probieren" der Prüfungen von `w-ask` und von `0f95595d..bd596304`.

**Aufbau.** Wie im Abschnitt davor: Claude Code 2.1.358 ohne Konto, eigenes Home, eigener tmux-Server, nachgemachte Schnittstelle. Die Fragen an Claude Code allein mit `target/m2/pipe-l16/hand/allowdeny.sh` (`claude -p`, ein Hook aus `--settings`).

| Frage | Gesehen |
| --- | --- |
| Wie lange darf ein Hook von `PreToolUse` warten? | So lange, wie sein Eintrag sagt. 325 Sekunden bei `"timeout": 330`: Der Aufruf wartet, das `allow` danach gilt (326 s). Im Terminal steht so lange "running PreToolUse hooks… 1/2 · 9s" |
| Und darüber hinaus? | Bei 345 Sekunden Arbeit und einem Zeitlimit von 330 beendet Claude Code den Hook nach 330 Sekunden, **und der Aufruf läuft** (331 s, `bypassPermissions`) |
| Esc während des Wartens | Der Prüfer ist nach weniger als einer Sekunde fort, der Aufruf läuft nicht, die Frage verlässt das Fenster (`hook_held_no_gone`) |
| `allow` des Hooks ohne weitere Regel, Modus `default` | Der Aufruf läuft ohne Rückfrage |
| `allow` des Hooks und `permissions.deny` für denselben Aufruf | Er läuft **nicht**, in `default` und in `bypassPermissions` |
| `allow` des Hooks und `permissions.ask` | Er läuft nicht von selbst: Claude Code fragt weiter (in `-p`: abgelehnt) |
| Änderung an `settings.json` | gilt nach wenigen Sekunden, nicht sofort |
| Das Programm eines prüfenden Eintrags fehlt (Hülle von vorher) | Der Dialog kommt trotzdem; fehlt damit auch der meldende Hook, zeigt Claude Code "hook failed" und fragt ebenso |

**Entscheidung.** 300 Sekunden für die Antwort, 315 für die Hülle, 330 im Eintrag bleiben: Die Hülle muss vor Claude Code fertig sein, denn danach läuft der Aufruf.

**Im gebauten Programm** (Testbau, ein Client mit Schlüssel, der eine Schalter an; `target/m2/pipe-l16/hand/`):

| Versuch | Ergebnis |
| --- | --- |
| Zwei Einträge von vorher, das Programm des einen fehlt, ein eigener Dialog des Agenten; Enter eines Clients | `bd596304`: bestätigt. Jetzt: wartet auf den Nutzer. Ebenso, wenn das Programm da ist und sofort endet |
| Ein Eintrag von vorher, sein Programm fehlt, `rm`; Enter eines Clients | `bd596304`: bestätigt. Jetzt: wartet |
| Dasselbe, und das Programm ist wieder da, während der Dialog noch steht | wartet; nach einem Prompt des Nutzers und der Ruhe des Agenten geht Text wieder ohne Frage |
| Dasselbe mit dem Eintrag von heute | Claude Code bekommt `deny` (`checker_failed`) |
| Gehaltenes `rm` in einem Pane ohne tmux: Ja, Nein, ausgeblendet bis zum Ende der Zeit | läuft ohne Frage im Terminal; abgelehnt mit Grund; nach genau 300 Sekunden abgelehnt |
| Antwort über `held_call` aus einem anderen Pane | Ja gilt (`hook_held_yes_client`) |
| `held_call` für `rm -rf ../zz` (dir vorbehalten) | Ja abgelehnt, Nein gilt |
| `held_call` aus dem eigenen Pane; von einem Client außerhalb; mit Schalter aus; in ein isoliertes Pane | jedes abgelehnt; im isolierten Pane steht die Frage für den Nutzer, und sein Ja gilt |
| Der Socket der Hooks durch einen ersetzt, der immer "yes" sagt | der Hook fragt im Terminal, kein `allow` |
| Pane mit tmux und SSH-Host: Ja im Fenster, und Ja über `held_call` | eine Frage im Fenster; der Kern drückt Enter (`hook_key_sent`), der Befehl läuft |
| Dort zwei Dialoge des Prüfers zugleich | keine Taste (galt nicht für einen Dialog, nach dem Mimirs Hook nicht gefragt hatte: nächster Abschnitt) |
| Tippen in ein anderes Pane, während eine Frage steht | geht durch |
| Der Agent startet mit seiner Shell `claude -p "… rm …"`; danach Text eines Clients | geht ohne Frage |

**Dabei gefunden und behoben:** Die Leiste sagte in Panes mit tmux, der Aufruf werde angehalten und ohne Antwort abgelehnt; beides stimmt dort nicht. Ein Klick auf "Ausblenden" nahm dem Pane die Tastatur. In einem schmalen Fenster lag "Anzeigen" außerhalb. Kam ein zweiter Dialog dazu, sagte die erste Frage weiter, Mimir drücke die Taste.

**Nicht geprüft:** ein echtes Konto; ein Pane, das Mimir unter `/run/user` nachweist (im Versuch nennt der Eintrag das Verzeichnis, ein Schalter des Testbaus); `--permission-mode auto` mit einem echten Modell.

## Die Taste des Kerns: wessen Dialog steht vorn? (1. Januar 2027)

**Frage.** Die Prüfung von `bd596304..f0f1eb83` las im Code, dass das Ja zu einem Aufruf in einem fremden Dialog (H1) oder hinter einer angefangenen Zeile (M1) landen kann. Stimmt das, und hält die Änderung?

**Aufbau.** Testbau, unsichtbarer X11-Server, privates Heimatverzeichnis, echtes Claude Code 2.1.358 gegen eine nachgebaute API; ein Pane mit tmux auf diesem Rechner und eines auf dem SSH-Server des Tests, Hooks über die Seite "Hooks" eingerichtet. Werkzeuge: `target/m2/pipe-l16/hand/` (`h1.txt`, `m1.txt`).

| Versuch | `f0f1eb83` | jetzt, hier | jetzt, SSH-Host |
| --- | --- | --- | --- |
| Ein Unteragent fragt von sich aus nach `mkdir own1`, ein zweiter will `rm -rf`; Ja im Fenster zum `rm` | **Enter ging in den `mkdir`-Dialog, er lief** | keine Taste, beide Dialoge stehen, die Antwort ist im Protokoll | ebenso |
| Dialog zu `rm`, "half a line" getippt ohne Enter; Ja im Fenster | **die Zeile ging als Prompt ab**, das Protokoll sagte `hook_key_sent` | keine Taste, die Zeile steht; das Fenster sagt "dort selbst" | keine Taste |
| Ein Dialog, nichts getippt; Ja | Taste, läuft | Taste, läuft | Taste, läuft |
| Dasselbe; Nein | nicht versucht | nicht versucht | Escape, läuft nicht |
| Dasselbe; Ja eines Clients über `held_call` | Taste, läuft | nicht noch einmal versucht | Taste, läuft |
| Danach von Hand beantwortet, nächster Prompt mit einem Dialog; Ja | nicht versucht | Taste, läuft | nicht versucht |

**Dabei gefunden und behoben:** (1) Die Frage im Fenster sagte nach dem Tippen weiter, Mimir drücke die Taste: Niemand sah nach einer Eingabe neu hin. (2) Ein Dialog, den du mit Esc schließt, hat bei Claude Code kein Ereignis; sein Aufruf bleibt offen, bis der Agent nach einem Prompt ruht. Ein Enter, das einen Dialog beantwortet, verdrängte aber, wer beim Prompt vorn saß, und so kam kein solcher Lauf je zur Ruhe: Die Taste blieb aus. Der Kern behält jetzt das Enter des Prompts neben dem letzten.

**Entscheidung.** `docs/SPEC.md`, "Wer am Socket antwortet", Punkt 4. Claude Code nennt in `PermissionRequest` keinen Aufruf; bewiesen ist nur der Fall, in dem nichts anderes offen ist.

**Nicht geprüft von Hand:** M2 bis M4 und L1 bis L6 (nur Tests); ein echtes Konto; ein zweites Fenster derselben tmux-Sitzung vorn (nur Test).
