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

## Noch ausstehende Proben

| Nr. | Frage | Fertig, wenn |
| --- | --- | --- |
| 2 | Terminal-Element auf GPUI mit eigener Auswahl über weiche Umbrüche und in den Verlauf hinein | Abnahmetest 1 und 2 aus der Spezifikation bestehen in einem Prototyp |
| 3 | Textauswahl und Kopieren über formatierten Markdown-Text (Agent-Panel) | ein Codeblock lässt sich mit der Maus auswählen und byte-gleich kopieren |
| 4 | Zwischenablage unter Wayland und X11, inklusive Primary Selection und Bildern | Text und ein PNG lassen sich in beiden Umgebungen lesen und schreiben |
| 5 | tmux-Steuermodus mit Claude Code im Pane | Ausgabe kommt vollständig in Mimirs eigenes Gitter; Entscheidung Steuermodus oder Rückfall |
| 6 | Claude-Code-Hook vor Tool-Aufrufen im Automodus | belegt, ob eine Ablehnung auch bei abgeschalteter Rechteprüfung blockiert, und wie lange der Hook warten darf |
| 7 | `#[gpui::test]` ohne Fenster auf dem Pi | ein UI-Test läuft in `cargo test` ohne Bildschirm-Server |
