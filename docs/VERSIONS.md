# Versionen der Bausteine

Stand: 19. Dezember 2026. Jede Version ist exakt gepinnt (`=x.y.z`). Eine Crate kommt erst dann in `[workspace.dependencies]`, wenn eine Crate des Workspace sie benutzt, weil Cargo 1.100 ungenutzte Einträge als Warnung meldet. Bis dahin gilt diese Liste. `Cargo.lock` bleibt im Repository und hält alles, was mittelbar dazukommt; die CI baut mit `--locked`.

Eine Version zu heben ist eine eigene, bewusste Änderung: hier, in `Cargo.toml` und bei Rust in `rust-toolchain.toml`.

## In Gebrauch

| Baustein | Crate | Version | Bemerkung |
| --- | --- | --- | --- |
| Rust | Toolchain | 1.100.1 | In `rust-toolchain.toml`. GPUI nennt keine Mindestversion und folgt dem jeweils neuesten stabilen Rust. |
| Oberfläche | `gpui` | 0.3.0 | Vor Version 1.0. |
| Oberfläche, Linux-Backend | `gpui_platform` | 0.3.0 | Features `font-kit`, `wayland`, `x11`. Bisher nur in `probe/`; das Programm braucht es für `application()`. |
| Terminal-Zustand | `alacritty_terminal` | 0.26.0 | Nutzt `vte` 0.15.0 (Zeichenverlust bei geteilten Zeichen, in `Terminal::feed` abgefangen, siehe Probe 5). Verträgt kein Gitter mit einer Spalte; `Terminal` hält mindestens zwei (siehe Probe 2, Nachtrag). |
| Markdown zerlegen | `pulldown-cmark` | 0.13.6 | Ohne Standard-Features, also nur der Parser. |
| Laufzeit | `tokio` | 1.54.2 | Nur die benötigten Features. |
| PTY für lokale Panes | `pty-process` | 0.5.4 | Feature `async`. Hält den `unsafe`-Teil des Prozessstarts in der Crate; der Workspace verbietet `unsafe`. |
| Systemaufrufe ohne `unsafe` | `rustix` | 1.1.6 | Feature `termios`, für den UTF-8-Modus des Terminals; Feature `fs` (seit 22. Dezember 2026) für `mknodat`, die benannte Pipe, über die `ssh` sein Log einer Anmeldung an Mimir gibt (`crates/mimir-core/src/other_keys.rs`), ohne neuen Baustein; Feature `rand` (seit 27. Dezember 2026) für `getrandom(2)`, die eine Quelle der Zufallsbytes des Tresors. Dieselbe Version bringt `pty-process` ohnehin mit. Im Crate `mimir-box` zusätzlich (seit 30. Dezember 2026) `event`, `mount`, `pipe`, `pty` und `thread` für die Box eines Panes, und (seit 31. Dezember 2026) `net` für die Hand in der Box: ein Paar verbundener Sockets und Nachrichten mit Deskriptoren und Absender daneben, ohne eigenen `unsafe`-Code. |
| Signale der Box eines Panes | `libc` | 0.2.191 | Seit 30. Dezember 2026, nur im Crate `mimir-box`: für `signalfd` und `sigprocmask` (mit `sigemptyset` und `sigaddset`), die `rustix` nicht öffentlich anbietet, seit 31. Dezember 2026 auch `pthread_sigmask` mit `sigfillset` für den Thread der Hand in der Box, und für die Wache am Ort des Zugriffs (seccomp-Filter mit Rückfrage, Aufrufe an Sockets mit Adressen als Bytes). Jeder `unsafe`-Aufruf steht in `src/sys.rs`. Die Version stand schon in `Cargo.lock`. |
| Gesperrter Speicher für den Tresorschlüssel | `memmap2` | 0.9.12 | Eine Speicherseite, die nicht ausgelagert wird und in keinem Speicherabbild steht (`map_anon`, `lock`, `advise`), ohne `unsafe` in Mimir. Über die Bibliotheken des Fensters (`fontdb`, `xkbcommon`) ohnehin im Programm. |
| Fehlerbehandlung | `thiserror` | 2.0.21 | In Bibliotheken. |
| Nachrichten und Dateien | `serde`, `serde_json` | 1.0.230, 1.0.157 | `serde` mit `derive`. |
| Tests | `tempfile` | 3.27.0 | Nur als Dev-Abhängigkeit. |
| Übersetzungen | `rust-i18n` | 4.2.4 | YAML-Dateien je Sprache in `crates/mimir-ui/locales/`, beim Bauen eingebunden. |
| SSH-Schlüssel im Tresor | `ed25519-dalek` | 3.0.0 | Seit 21. Dezember 2026 (`docs/SPEC.md`, "SSH-Schlüssel"). Ohne Standard-Features, mit `fast` (vorberechnete Tabellen) und `zeroize` (der geheime Schlüssel wird beim Freigeben überschrieben). Weder `std` noch `alloc` nötig: Mimir nutzt nur `SigningKey::from_bytes`, `sign` und `VerifyingKey`. Kein `rand_core`: Die 32 Bytes kommen wie beim Tresor aus `/dev/urandom`. Grund: die geprüfte, verbreitete Ed25519-Umsetzung in reinem Rust, ohne `unsafe` im Workspace; löst offline auf (`curve25519-dalek` 5, `sha2` 0.11 sind schon im Baum). |
| Fingerabdruck der SSH-Schlüssel | `sha2` | 0.11.3 | Seit 21. Dezember 2026, ohne Standard-Features. SHA-256 über den Schlüssel-Blob, wie `ssh-keygen -l` ihn zeigt. Dieselbe Version wie für das Selbst-Update vorgesehen und wie `ed25519-dalek` sie mitbringt. |
| Siegel über Rechte-Einträge | `subtle` | 2.6.1 | Seit 22. Dezember 2026 (`docs/SPEC.md`, "Siegel über Einträge, die Rechte geben oder etwas verbergen"). Ohne Standard-Features. Vergleicht ein Siegel mit dem im Siegelverzeichnis in fester Zeit (`ConstantTimeEq`). Grund: die verbreitete Umsetzung, schon im Baum über `ed25519-dalek`; löst offline auf. |
| Base64 der SSH-Schlüssel | `base64` | 0.22.1 | Seit 21. Dezember 2026, nur `alloc`. Strenges Lesen (kanonisches Auffüllen) der Zeile eines öffentlichen Schlüssels und der Fingerabdruck ohne `=`. War schon im `Cargo.lock`. |
| Gehashte Namen in `known_hosts` vergleichen | `sha1_smol` | 1.0.1 | Seit 22. Dezember 2026, ohne Features. Nur für den Vergleich gehashter Namen beim Import der bekannten Hosts der Go-Version (HMAC-SHA1, wie OpenSSH die Namen hasht; `docs/BLOCKED.md`, "Gehashte Einträge in `known_hosts` importieren?"), nie für ein Geheimnis oder eine Signatur. Ohne Abhängigkeiten, war schon im `Cargo.lock`. |
| Verschlüsselte Sitzung mit dem System-Schlüsselbund | `aes`, `cbc`, `num-bigint` | 0.9.4, 0.2.1, 0.4.8 | Seit 24. Dezember 2026 (`docs/SPEC.md`, "Der System-Schlüsselbund als zweite Quelle"), nur mit dem Feature `system-keyring` von `mimir-core`. AES-128-CBC mit PKCS#7 (`cbc` mit `alloc`, `block-padding`, `zeroize`; `aes` mit `zeroize`) und die modulare Potenz des Schlüsselaustauschs (`num-bigint` nur mit `std`). Alle drei standen schon im `Cargo.lock` (über `ctap-hid-fido2` und `oo7`), in diesen Versionen. Nicht gebaut geprüft: siehe `docs/BLOCKED.md`, "System-Schlüsselbund: eigener Client über zbus". |
| System-Schlüsselbund (Secret Service) | `zbus` | 6.7.0 | Dieselbe gepinnte Version wie für logind, ohne tokio-Feature. Mimirs eigener Client, keine Crate dafür. |

## Festgelegt, noch nicht eingetragen

| Baustein | Crate | Version | Ab | Bemerkung |
| --- | --- | --- | --- | --- |
| Fehlerbehandlung in Programmen | `anyhow` | 1.0.105 | M1 | In Programmen und Tests. |
| Diagnose-Ausgaben | `log` | 0.4.35 | M1 | GPUI und `alacritty_terminal` schreiben ebenfalls über `log`. |
| Link-Erkennung, Schwärzung | `regex` | 1.13.2 | M1 |  |
| ~~SSH, eingebaut~~ | ~~`russh`~~ | ~~0.66.2~~ | – | **Wird nicht verwendet** (Entscheidung des Eigentümers vom 21. Dezember 2026: "openssh mit hilf"). Profile mit gespeichertem Passwort melden sich über das System-OpenSSH mit Mimir als Passwort-Helfer an (`docs/SPEC.md`, "Gespeichertes Passwort oder Passphrase"; `docs/BLOCKED.md`). Kommt nicht nach `[workspace.dependencies]`. |
| System-Schlüsselbund | `oo7` | 0.7.3 | M2 | Features `async-std` und `native_crypto`, genau wie GPUI sie einschaltet. Mit `tokio` daneben bricht der Build ab (`compile_error!` in der Crate). |
| Master-Passwort | `argon2` | 0.6.0 | M2 | Argon2id. |
| Verschlüsselung der Vault-Datei | `chacha20poly1305` | 0.11.0 | M2 | XChaCha20-Poly1305. |
| Geheimnisse im Speicher | `zeroize` | 1.9.2 | M2 |  |
| Zufallszahlen | `getrandom` | 0.4.4 | M2 | Für Salz, Nonce und Schlüssel. |
| Datenbank (nicht eingebaut, spätere Option laut SPEC) | `rusqlite` | 0.44.0 | später | Feature `bundled` ist Pflicht: Debian 12 hat SQLite 3.40.1, ohne `bundled` verlangt die Crate 3.45.3 oder neuer. |
| Zeitstempel | `jiff` | 1.1.1 | M3 | Zeitleiste und Sitzungs-Browser. |
| Desktop-Meldung | `notify-rust` | 4.19.0 | M3 | Standard-Feature `z` (reines Rust). |
| Prozess- und Netzbeobachtung | `procfs` | 0.18.0 | M4 | Ohne Standard-Features. |
| Rahmen auf dem Unix-Socket | `tokio-util` | 0.7.20 | M5 | Feature `codec`. |
| API-Aufrufe der KI, Selbst-Update | `reqwest` | 0.13.5 | M5 | Mit `rustls`, ohne OpenSSL. |
| SHA256 für das Selbst-Update | `sha2` | 0.11.3 | M6 | Seit 21. Dezember 2026 schon in `[workspace.dependencies]` (Fingerabdruck der SSH-Schlüssel); das Selbst-Update nimmt denselben Eintrag. |

Die Einträge mit ihren Feature-Listen, so wie sie geprüft wurden. Sie wandern beim ersten Gebrauch nach `[workspace.dependencies]`:

```toml
anyhow = "=1.0.105"
log = "=0.4.35"
regex = "=1.13.2"
oo7 = { version = "=0.7.3", default-features = false, features = ["async-std", "native_crypto"] }
argon2 = { version = "=0.6.0", default-features = false, features = ["alloc", "zeroize"] }
chacha20poly1305 = { version = "=0.11.0", features = ["zeroize"] }
zeroize = { version = "=1.9.2", features = ["derive"] }
getrandom = "=0.4.4"
rusqlite = { version = "=0.44.0", features = ["bundled"] }
jiff = "=1.1.1"
notify-rust = "=4.19.0"
procfs = { version = "=0.18.0", default-features = false }
tokio-util = { version = "=0.7.20", features = ["codec"] }
reqwest = { version = "=0.13.5", default-features = false, features = ["rustls", "json", "stream"] }
sha2 = "=0.11.3"
```

## Geprüft am 19. Dezember 2026

- **Aktualität:** Jede Version oben ist die neueste auf crates.io (`cargo info`, `cargo search`).
- **Auflösen und Bauen auf dem Pi:** Eine Wegwerf-Crate mit allen Crates aus "Festgelegt" und `pulldown-cmark` löst auf (417 Pakete), und `cargo check` läuft in 2 Minuten 23 Sekunden ohne Fehler durch. `cargo check` führt alle Build-Skripte aus, also auch den C-Code von `aws-lc-sys` und das mitgelieferte SQLite; es linkt kein fertiges Programm.
- **Systempakete:** Im Abhängigkeitsbaum stehen weder `openssl-sys` noch `libudev-sys` noch `libdbus-sys`. `libsqlite3-dev`, `libdbus-1-dev` und `libudev-dev` sind auf dem Pi nicht installiert und werden nicht gebraucht. `libssl-dev` aus der Paketliste in `CLAUDE.md` braucht dieser Satz ebenfalls nicht.
- **Schlüsselbund und GPUI:** `gpui_platform_linux` 0.3.0 schaltet `oo7` mit `async-std` und `native_crypto` ein; `oo7` 0.7.3 verweigert den Build, wenn `tokio` und `async-std` zugleich aktiv sind (beides im Quelltext gelesen). Weil Cargo Features im Workspace zusammenführt, darf keine Crate `oo7`, `zbus`, `notify-rust` oder `secret-service` mit einem tokio-Feature einschalten.

## Nicht geprüft

- Ein vollständiger Build mit Linken und alles auf x86-64. Das liefert die CI, sobald das Repository ein Remote hat.
- Ob `oo7` mit `async-std` aus dem tokio-Kern heraus sauber arbeitet. Das klärt ein Test in Meilenstein 2.
- Die Begründungen im nächsten Abschnitt stammen aus der Recherche vom 18. Dezember und sind nicht erneut nachgeprüft.

## Warum diese Crate und nicht eine andere

| Aufgabe | Gewählt | Verworfen | Grund |
| --- | --- | --- | --- |
| PTY | `pty-process` | `portable-pty` 0.9.0 | Liest und schreibt blockierend, letzte Version vom Februar 2025, bringt ein altes `nix` mit. |
| PTY | `pty-process` | PTY-Modul von `alacritty_terminal` | Hängt am eigenen Ereignis-Thread von Alacritty. Der Kern braucht die rohen Bytes für Mitschnitt und Clients. |
| PTY | `pty-process` | `rustix-openpty` 0.2.0 | Öffnet nur das PTY. Der Start des Kindes bräuchte eigenen `unsafe`-Code. |
| Datenbank | `rusqlite` | `sqlx` 0.9.1 | Viel größer, baut auf dem Pi deutlich länger, bringt hier keinen Vorteil. |
| Schlüsselbund | eigener Client über `zbus` (seit 24. Dezember 2026) | `oo7`, `keyring`, `secret-service` | `oo7` fällt still auf `plain` und in einer Sandbox auf eine Datei zurück und ist hier mit `async-std` gebaut; `secret-service` und `keyring` haben keine eigenen Fristen und entscheiden das Entsperren selbst. Mimir braucht vier Fehlerarten, Fristen für jeden Schritt und nie einen stillen Rückfall (`docs/BLOCKED.md`, "System-Schlüsselbund: eigener Client über zbus"). |
| SSH-Krypto | `aws-lc-rs` | `ring` | Mit `ring` gingen RSA-Schlüssel alter Hosts nicht. |

## Noch nicht festgelegt

| Aufgabe | Kandidaten | Wann | Stand |
| --- | --- | --- | --- |
| Panels und Andocken | `gpui-component` 1.0.0 oder eigener Code | M1 (Splits), M3 (Agent-Panel) | Version 1.0.0 verlangt genau `gpui = "=0.3.0"` von crates.io, also ohne Git-Abhängigkeit. Für Markdown mit Textauswahl wird sie nicht gebraucht (Probe 3). Ihre eingebauten Texte gibt es nicht auf Deutsch. |
| FIDO2 | `ctap-hid-fido2` 3.6.1 | M2 | In Gebrauch seit dem 20. Dezember 2026 (`mimir_core::usb_key`). Braucht über `hidapi` 2.6.7 beim Bauen `libudev-dev` (auf dem Pi installiert, in `ci/debian12-packages.txt` eingetragen). PIN-Protokoll 1; je Vorgang ein PIN-Token, also ein PIN-Versuch. Die Bibliothek meldet Ablehnungen als Text mit dem Statuscode von CTAP2; Mimir liest den Code. Sie kopiert die PIN beim Arbeiten und überschreibt die Kopien nicht. |
| Telemetrie-Empfänger (OTLP über HTTP) | `hyper` | M4 |  |
| Startschalter | ohne Crate, solange es wenige sind | M1 |  |
| Syntaxhervorhebung in Codeblöcken | offen | M3 | Die Spezifikation nennt sie nicht. Frage an den Nutzer in `BLOCKED.md`. |
| Bilder in die Zwischenablage schreiben | nicht nötig | | GPUI kann es nicht (Probe 4), die Spezifikation verlangt es nicht. |

## Prüfung der Lieferkette

Nachtrag vom 25. Dezember 2026 (Befunde S4 und S6 der Prüfung "supply-release"). Jede direkte Abhängigkeit ist mit `=` gepinnt; von selbst bewegt sich nichts, und von selbst erfährt auch niemand von einer Schwachstelle. Dafür gibt es zwei Prüfungen.

**Bei jedem Prüflauf und vor jedem Vermerk eines Release-Builds, ohne Netz** (`ci/check.sh` ruft `ci/third-party.sh --check` am Anfang und am Ende, `ci/build-release.sh` nach dem Bauen):

- `THIRD-PARTY.md` ist genau die Liste der Pakete eines Builds für Linux: Ein neues Paket oder eine neue Version fällt auf.
- Jedes Paket kommt von crates.io; eine Git-Quelle oder ein anderes Register lässt die Prüfung scheitern.
- Keine Lizenz außerhalb von `ci/licences-allowed.txt`, ohne Ausnahme. Diese Datei ist die Liste, die zählt.
- Ein Paket des Builds, dessen Quelle nicht geholt ist, lässt die Prüfung scheitern: Seine Lizenz hat niemand gelesen. Dann einmal mit Netz `cargo fetch --locked`.

**Vor jeder Weitergabe eines gebauten Programms, nach jeder Änderung an `Cargo.lock` und sonst einmal im Monat, mit Netz** (`deny.toml`, Werkzeug `cargo-deny`, auf dem Entwicklungsrechner installiert in Version 0.20.2):

```sh
cargo deny --locked --offline check sources licenses bans   # ohne Netz
cargo deny --locked check advisories                        # holt die Advisory-Datenbank (RustSec)
```

Der zweite Befehl ist der einzige Schritt, der das Netz braucht, und steht deshalb nicht in `ci/check.sh`: Der Prüflauf eines Commits muss ohne Netz dasselbe Ergebnis liefern. Wie jeder `cargo`-Lauf auf dem Entwicklungsrechner: nicht neben einem anderen.

- Meldet `advisories` etwas, wird es angesehen. Trifft es zu: Version heben (eigene Änderung, siehe unten). Trifft es nicht zu: Eintrag unter `ignore` in `deny.toml` mit Grund und Datum.
- `bans` lässt nur die Doppelungen zu, die `deny.toml` unter `skip` nennt (Stand von `Cargo.lock` am 25. Dezember 2026, darunter `zbus` 5 neben 6, `getrandom`, `rand`, `syn`). Eine neue Doppelung ist eine Entscheidung.
- Die Lizenzliste in `deny.toml` ist eine Kopie von `ci/licences-allowed.txt` und wird von Hand nachgezogen; weichen sie ab, gilt `ci/licences-allowed.txt`.

`deny.toml` ist geschrieben, aber noch nicht gelaufen (der Schreiber durfte kein `cargo` starten). Der erste Lauf kann Einträge verlangen, zum Beispiel eine Doppelung, die es nur mit allen Features gibt.

**Regel für jede Änderung einer Version:** Der Commit, der `Cargo.lock` ändert, zeigt in seiner Nachricht, was dazukam: neue Pakete, neue Build-Skripte (`build.rs`) und neue Prozedur-Makros. Diese laufen beim Bauen mit den Rechten dessen, der baut. `git diff Cargo.lock` nennt die Pakete; ob eines ein Build-Skript hat, steht in seinem `Cargo.toml` unter `~/.cargo/registry/src`.

Offen (Entscheidung des Eigentümers, `docs/BLOCKED.md`): Der Release-Build läuft mit leerer Umgebung, aber mit dem echten Home. Ein Build-Skript eines fremden Pakets kann darin lesen und schreiben. Abhilfe wäre ein Build ohne Home und ohne Netz (bubblewrap oder der Container aus `ci/run-in-container.sh`).
