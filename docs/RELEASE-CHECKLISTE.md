# Checkliste für die MVP-Veröffentlichung

Schritte, die ein Mensch macht, in dieser Reihenfolge. Jeder `cargo`-Lauf allein, nie zwei nebeneinander (auf dem Pi siehe `CLAUDE.md`, "Last auf dem Pi"). Was nicht gelingt, wird mit Datum und Ausgabe in `docs/PROBE-RESULTS.md` festgehalten; ein offener Punkt wird nicht als erledigt abgehakt.

Mit **noch nie getan** markierte Punkte sind bisher an keiner echten Stelle gelaufen (oder es gibt dafür keinen Nachweis im Repository).

## 1. Stand festlegen und prüfen (Pi, aarch64)

- [ ] Arbeitsverzeichnis sauber, richtiger Zweig: `git status --porcelain` (keine Ausgabe), `git log --oneline -1`
- [ ] Prüflauf, ganz (nicht `partial`): `MIMIR_REQUIRE_ALL=1 ci/check.sh`
- [ ] Liste der Bausteine passt zu `Cargo.lock`: `ci/third-party.sh --check`
- [ ] Ganze Anwendung unter X11 und Wayland (etwa eine Viertelstunde, nichts daneben): `cargo build --locked --offline -p mimir-ui --bin mimir && ci/e2e.sh all`
- [ ] Release bauen: `ci/build-release.sh`. Danach liegen in `target/release/`: `mimir`, `mimir-hook`, `mimir-build.txt`, `mimir-third-party-licenses.txt`

## 2. Lieferkette (**cargo deny: Lauf für diese Version nachweisen**)

`cargo-deny` 0.20.2, Regeln in `deny.toml`, Hintergrund in `docs/VERSIONS.md`, "Prüfung der Lieferkette".

- [ ] Ohne Netz: `cargo deny --locked --offline check sources licenses bans`
- [ ] Mit Netz (holt die RustSec-Datenbank): `cargo deny --locked check advisories`
- [ ] Offene Entscheidung zur Lizenz MPL-2.0 (`option-ext`) und zur Wahl bei `hidapi` getroffen (`docs/BLOCKED.md`, "Lizenzen der Bausteine")

## 3. x86-64 mit Debian 12 (**noch nie getan**)

Auf einem x86-64-Rechner mit Debian 12, mit demselben Commit:

- [ ] Pakete: `sudo apt install $(grep -v '^#' ci/debian12-packages.txt)`
- [ ] Rust über rustup (die Version nennt `rust-toolchain.toml`), dann einmal mit Netz: `cargo fetch --locked`
- [ ] `MIMIR_REQUIRE_ALL=1 ci/check.sh`
- [ ] `ci/build-release.sh`
- [ ] `ci/install-local.sh && ci/install-local.sh --verify`
- [ ] `ci/e2e.sh all` (braucht zusätzlich Xvfb, `xdpyinfo`, `scrot`, `labwc`, `grim`)
- [ ] Das installierte `mimir` starten, eine lokale und eine SSH-Sitzung öffnen, kopieren und einfügen. Ohne Schalter: Zeigt die Grafikkarte Fehler, `--render software`
- [ ] `ssh -V` ist mindestens 8.4 (für den Passwort-Helfer)

Ersatzweise für den Prüflauf allein, im Container: `ci/run-in-container.sh`. Der Ablauf in `.github/workflows/ci.yml` ist ebenfalls noch nie gelaufen.

## 4. Probe gegen ein echtes Claude Code (**noch nie getan**)

Verbraucht Kontingent des eigenen Abos; in einem eigenen Terminal selbst starten, nicht aus einer Claude-Code-Sitzung. Was der Versuch tut, wohin er schreibt und wie aufgeräumt wird: `docs/BLOCKED.md`, "Probe 6".

```sh
cd probe/hook-probe
export PROBE6_DIR="$(mktemp -d /tmp/mimir-probe6.XXXXXX)"
./probe6.sh setup
./probe6.sh selftest
./probe6.sh core                               # Trockenlauf
PROBE6_APPROVED_BY_USER=yes ./probe6.sh core
./probe6.sh summary
```

- [ ] Eine Ablehnung des Hooks blockiert in `auto` und `bypassPermissions`; Ergebnis mit Version in `docs/PROBE-RESULTS.md`. Sonst darf die Einmal-Freigabe nicht als wirksam ausgegeben werden
- [ ] Darstellung von Claude Code wie in tmux: `cargo test -p mimir-term --test tmux_control -- --ignored --nocapture`
- [ ] Im installierten Mimir mit dem angemeldeten Claude Code: Hooks auf der Seite Hooks einrichten, ein Agent arbeitet, wartet auf den Nutzer, wird gemeldet; Hooks wieder entfernen und `~/.claude/settings.json` mit dem Stand von vorher vergleichen
- [ ] Dasselbe einmal über SSH auf einem Host

## 5. Echter Hardware-Schlüssel (**vollständiger Durchgang noch nie getan**)

Mit einem Test-Datenstand, nicht mit dem Tresor, der in Gebrauch ist: `mimir --instance release-test`. Ein zweiter Schlüssel oder das Master-Passwort bleibt als Rückweg.

- [ ] Seite Tresor: Tresor anlegen, "Hardware-Schlüssel hinzufügen" (PIN, Berührungen)
- [ ] Sperren; nur mit dem Schlüssel öffnen. Ohne eingesteckten Schlüssel: klare Meldung, Tresor bleibt zu
- [ ] Master-Passwort ändern: Jeder verbleibende Schlüssel wird noch einmal verlangt
- [ ] SSH-Schlüssel auf dem Stick anlegen (im Pane fragt `ssh-keygen` nach Berührung und PIN), öffentlichen Teil auf einem Testhost eintragen, anmelden
- [ ] Stick im falschen Moment abziehen: nichts hängt, nichts öffnet sich
- [ ] Testdaten danach entfernen (`~/.local/share/mimir-rs-release-test*`, `~/.local/state/mimir-rs-release-test`, `~/.config/mimir-rs-release-test`; nur diese)

## 6. Echter Schlüsselbund (**noch nie getan**)

Der Schlüsselbund ist ab Werk aus (Feature `system-keyring`), bis diese Schritte gelungen sind.

- [ ] Gegen einen Wegwerf-`gnome-keyring` in einer Sandbox (braucht `bwrap`, `gnome-keyring`; vorher lesen, das Skript ist noch nie gelaufen): `e2e/keyring-gnome-manual.sh`
- [ ] Von Hand in der Desktop-Sitzung eines **Testnutzers**: gesperrter Schlüsselbund mit seiner eigenen Rückfrage, KWallet, KeePassXC mit gesperrter Datenbank. Build dafür: `cargo build --locked --offline -p mimir-ui --features system-keyring`
- [ ] Entscheidung: bleibt aus, oder `default` in `crates/mimir-ui/Cargo.toml` und `crates/mimir-core/Cargo.toml` erweitern (eigene Änderung, danach Abschnitte 1 bis 3 neu)

## 7. Installieren wie ein neuer Nutzer

Mit einem frischen Testnutzer:

- [ ] `ci/install-local.sh`, dann `ci/install-local.sh --verify`
- [ ] `ls ~/.local/share/doc/mimir/` zeigt `LICENSE`, `NOTICE`, `THIRD-PARTY-LICENSES`
- [ ] `ci/install-local.sh --uninstall`; danach liegt keine dieser Dateien mehr da
- [ ] Auf dem Rechner des Eigentümers, falls dort eine ältere Installation liegt: aktualisieren und `--verify`. Die vorige Version wird dabei einmalig nicht aufgehoben

## 8. Veröffentlichen (nur der Eigentümer)

- [ ] `README.md`, `LICENSE`, `NOTICE` gelesen; `docs/SPEC.md` nennt dieselbe Lizenz (Apache-2.0)
- [ ] Arbeitsunterlagen (`CLAUDE.md`, `docs/LOOP-PROMPT.md`, `docs/BLOCKED.md`, `loop.sh`) und die Versionsgeschichte vor der Veröffentlichung durchgesehen: keine Adressen, Namen von Rechnern oder Zugänge, die nicht hinaus sollen
- [ ] Version in `Cargo.toml` (`[workspace.package]`) richtig; Tag: `git tag -s v0.1.0 -m "Mimir 0.1.0"`
- [ ] Push und Veröffentlichung: `git push <remote> main v0.1.0`
- [ ] Wird ein gebautes Programm weitergegeben: immer zusammen mit `LICENSE`, `NOTICE` und `mimir-third-party-licenses.txt`; Prüfsummen aus `mimir-build.txt` nennen
