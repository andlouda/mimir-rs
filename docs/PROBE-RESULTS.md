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

### Noch offen

- Ob die Testumgebung echte Schriftmaße liefert (wichtig, um in Tests Pixel auf Zellen abzubilden), klärt Probe 2.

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
- Flusskontrolle (`%pause`, `pause-after`) bei langsamer SSH-Verbindung und sehr viel Ausgabe; Verhalten über SSH überhaupt (Meilenstein 2).

## Noch ausstehende Proben

| Nr. | Frage | Fertig, wenn |
| --- | --- | --- |
| 2 | Terminal-Element auf GPUI mit eigener Auswahl über weiche Umbrüche und in den Verlauf hinein | Abnahmetest 1 und 2 aus der Spezifikation bestehen in einem Prototyp |
| 3 | Textauswahl und Kopieren über formatierten Markdown-Text (Agent-Panel) | ein Codeblock lässt sich mit der Maus auswählen und byte-gleich kopieren |
| 4 | Zwischenablage unter Wayland und X11, inklusive Primary Selection und Bildern | Text und ein PNG lassen sich in beiden Umgebungen lesen und schreiben |
| 6 | Claude-Code-Hook vor Tool-Aufrufen im Automodus | belegt, ob eine Ablehnung auch bei abgeschalteter Rechteprüfung blockiert, und wie lange der Hook warten darf |
