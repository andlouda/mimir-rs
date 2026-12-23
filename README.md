# Mimir (Rust)

Linux-Terminal für Coding-Agenten auf SSH-Hosts. Neubau in Rust; Vorgänger ist die Go-Version unter `andlouda/mimir` (v0.8.47).

Dieses Paket enthält noch keinen Anwendungscode, sondern alles, was für den Start nötig ist.

## Inhalt

| Datei | Zweck |
| --- | --- |
| `CLAUDE.md` | Kontext und Regeln für Claude Code; wird automatisch gelesen |
| `docs/SPEC.md` | Spezifikation: Umfang, Architektur, Copy/Paste, SSH, Agenten, KI |
| `docs/MILESTONES.md` | Meilensteine 0 bis 6 mit Aufgaben und Abnahmekriterien |
| `docs/PROBE-RESULTS.md` | gemessene Ergebnisse der GPUI-Probe auf dem Raspberry Pi und die noch offenen Proben |
| `docs/GO-REFERENCE.md` | wo in der Go-Version die Logik steht, die sich zu portieren lohnt |
| `docs/INSTALL.md` | Mimir für den eigenen Nutzer installieren, prüfen, zurückwechseln und entfernen |
| `probe/` | das GPUI-Testprogramm vom 18. Dezember 2026 |
| `docs/LOOP-PROMPT.md` | Arbeitsauftrag für einen selbstständigen Durchlauf von Claude Code |
| `loop.sh` | startet Claude Code wiederholt mit diesem Auftrag, bis eine Frage offen ist oder alles erledigt ist |

## Start

```sh
unzip mimir-rs.zip && cd mimir-rs
git init
claude
```

Ein sinnvoller erster Auftrag an Claude Code:

> Lies CLAUDE.md, docs/SPEC.md, docs/MILESTONES.md und docs/PROBE-RESULTS.md. Lege den Cargo-Workspace aus CLAUDE.md an und beginne mit Probe 2 aus Meilenstein 0. Baue nichts, was nicht in der Spezifikation steht.

## Probe starten (auf dem Raspberry Pi)

```sh
cd probe
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.aarch64.json cargo run --release
```

Ohne die Variable zeichnet GPUI über die Pi-GPU und zeigt beim Scrollen Darstellungsfehler; siehe `docs/PROBE-RESULTS.md`.

## Selbstständige Schleife

```sh
git init && git add -A && git commit -m "Initial project documents"
./loop.sh 20
```

Die Schleife hält an, wenn Claude Code eine Antwort braucht (`docs/BLOCKED.md`), ein Meilenstein zur Abnahme bereitsteht, ein Fehler auftritt oder die Zahl der Durchläufe erreicht ist. Anhalten von Hand: Strg+C oder eine Datei namens `STOP` anlegen.

Vor dem ersten Start die Hinweise zur Umgebung lesen: Die Schleife läuft ohne Rückfragen. Sie gehört in eine Umgebung ohne Zugang zu Produktivsystemen und ohne private Schlüssel.
