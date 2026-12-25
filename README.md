# Mimir (Rust)

*Deutsch zuerst, [English below](#english).*

Mimir ist ein Terminal für Linux, gebaut für die Arbeit mit Coding-Agenten (Claude Code, OpenCode) auf dem eigenen Rechner und auf SSH-Hosts. Stand: Version 0.1.0, vor der ersten Veröffentlichung. Es gibt noch keine fertigen Pakete; gebaut wird aus diesem Repository.

## Was das Programm heute tut

- Terminal-Panes in einem Fenster, lokal und über SSH (System-OpenSSH), auf Wunsch in tmux gehalten, sodass ein Programm weiterläuft, wenn Mimir endet.
- Kopieren und Einfügen mit festen, getesteten Regeln, auch über SSH und in tmux.
- Übersicht über die Agenten in den Panes: was jeder tut und welcher auf eine Antwort wartet. Quellen sind die Sitzungsdateien der Agenten und, wenn eingerichtet, Hooks von Claude Code.
- SSH-Profile, bekannte Hosts und Sprunghosts auf eigenen Seiten.
- Ein Tresor für Passwörter und SSH-Schlüssel (Argon2id, XChaCha20-Poly1305), zu öffnen mit Master-Passwort oder FIDO2-Schlüssel.
- Eine Steuerschnittstelle für eine KI (`mimir mcp`) mit Rechtestufen, isolierten Panes und einem Protokoll jeder Aktion.
- Seiten, die zeigen, was Mimir speichert, was es auf Hosts eingerichtet hat und was über die Steuerschnittstelle getan wurde.

Alles arbeitet ohne Konto und ohne zusätzlichen Dienst. Was mit Absicht fehlt, steht in `docs/SPEC.md`, Abschnitt "Umfang".

## Plattformen

Linux mit glibc, Wayland oder X11, auf aarch64 (entwickelt auf einem Raspberry Pi 5 mit Debian 12) und x86-64. Kein Windows, kein macOS, kein WSL.

## Bauen, prüfen, installieren

Voraussetzungen und alle Schritte stehen in [`docs/INSTALL.md`](docs/INSTALL.md). Kurz:

```sh
ci/check.sh           # Format, clippy, alle Tests
ci/build-release.sh   # die Programme aus genau diesem Commit
ci/install-local.sh   # Installation für den eigenen Nutzer, ohne root
```

## Aufbau

| Ort | Inhalt |
| --- | --- |
| `crates/mimir-core` | Sitzungen, PTY, SSH, Tresor, Rechte; ohne Oberfläche |
| `crates/mimir-term` | Terminal-Gitter, Auswahl, Kopierregeln |
| `crates/mimir-ui` | Oberfläche (GPUI) und das Programm `mimir` |
| `crates/mimir-agents` | Erkennung und Datenquellen der Agenten |
| `crates/mimir-judge` | Beurteilung von Befehlen für die Hooks |
| `crates/mimir-hook` | das Programm `mimir-hook`, das Claude Code als Hook aufruft |
| `crates/mimir-proto` | Nachrichten der Steuerschnittstelle |
| `docs/` | Spezifikation (`SPEC.md`), Installation, Versionen der Bausteine |
| `ci/` | Prüfung, Release-Build, Installation |
| `e2e/`, `dev/` | Tests der ganzen App und ein Test-Host im Container |
| `probe/` | frühe Technik-Proben; nicht Teil des Programms und nicht Teil der Auslieferung |

`CLAUDE.md`, `docs/LOOP-PROMPT.md`, `docs/BLOCKED.md`, `docs/PROGRESS.md` und `loop.sh` sind Arbeitsunterlagen der Entwicklung mit Claude Code. `loop.sh` startet einen Agenten ohne Rückfragen und gehört nur in eine Umgebung ohne Zugang zu Produktivsystemen.

## Lizenz und Bestandteile

**Die Lizenz von Mimir ist noch nicht gewählt: Die Entscheidung des Eigentümers ist offen.** Der Eintrag `license = "MIT"` in `Cargo.toml` und in der AppStream-Datei stammt von vor dieser Entscheidung; einen Lizenztext gibt es in diesem Repository noch nicht (`NOTICE`).

Woraus das Programm gebaut ist, mit Version und Lizenz jedes Pakets, steht in [`THIRD-PARTY.md`](THIRD-PARTY.md) und im Programm auf der Seite Einstellungen; `mimir --third-party` gibt dieselbe Liste aus. Die Lizenztexte dieser Pakete schreibt `ci/build-release.sh` neben die Programme (`target/release/mimir-third-party-licenses.txt`).

---

## English

Mimir is a terminal for Linux, made for working with coding agents (Claude Code, OpenCode) on this machine and on SSH hosts. State: version 0.1.0, before the first release. There are no packages yet; it is built from this repository.

### What the program does today

- Terminal panes in one window, local and over SSH (the system's OpenSSH), kept in tmux if wanted, so that a program goes on when Mimir ends.
- Copy and paste by fixed, tested rules, also over SSH and inside tmux.
- An overview of the agents in the panes: what each one does and which one waits for an answer. The sources are the agents' session files and, where set up, hooks of Claude Code.
- SSH profiles, known hosts and jump hosts on pages of their own.
- A vault for passwords and SSH keys (Argon2id, XChaCha20-Poly1305), opened by a master password or a FIDO2 key.
- A control interface for an AI (`mimir mcp`) with levels of rights, isolated panes and a log of every action.
- Pages that show what Mimir stores, what it set up on hosts and what was done through the control interface.

Everything works without an account and without an additional service. What is left out on purpose is listed in `docs/SPEC.md`, section "Umfang" (the documents under `docs/` are German).

### Platforms

Linux with glibc, Wayland or X11, on aarch64 (developed on a Raspberry Pi 5 with Debian 12) and x86-64. No Windows, no macOS, no WSL.

### Build, check, install

Requirements and all steps are in [`docs/INSTALL.md`](docs/INSTALL.md) (German). In short:

```sh
ci/check.sh           # format, clippy, all tests
ci/build-release.sh   # the programs of exactly this commit
ci/install-local.sh   # installs for the current user, without root
```

### Licence and parts

**The licence of Mimir is not chosen yet: the owner's decision is open.** The entry `license = "MIT"` in `Cargo.toml` and in the AppStream file is from before that decision; there is no licence text in this repository yet (`NOTICE`).

What the program is built from, with the version and licence of every package, is in [`THIRD-PARTY.md`](THIRD-PARTY.md) and in the program on the settings page; `mimir --third-party` prints the same list. `ci/build-release.sh` writes the licence texts of these packages beside the programs (`target/release/mimir-third-party-licenses.txt`).
