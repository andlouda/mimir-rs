# Mimir installieren

Mimir wird für einen Nutzer installiert, in dessen Home-Verzeichnis, ohne root und ohne `sudo`. Die Regeln dazu stehen in `docs/SPEC.md`, "Installation je Nutzer".

## Installieren und aktualisieren

Im Repository, nacheinander, ohne einen zweiten `cargo`-Lauf daneben:

```sh
ci/check.sh           # prüft diesen Stand: Format, clippy, alle Tests
git commit ...        # falls es Änderungen gab; der geprüfte Stand muss der des Commits sein
ci/build-release.sh   # baut die Programme aus genau diesem Commit
ci/install-local.sh   # installiert sie
```

Derselbe Befehl bringt eine vorhandene Installation auf den neuen Stand. Am Ende nennt es den Commit und die SHA-256-Prüfsumme jeder Datei. Ein Mimir, das gerade läuft, wird nicht gestört: Es läuft mit seiner Version weiter, bis du es neu startest.

Das Skript lehnt ab, wenn

- das Arbeitsverzeichnis Änderungen hat, die in keinem Commit stehen,
- es für diesen Stand keinen grünen Prüflauf gibt (`target/check-ok`, die letzten zwanzig), oder bei ihm Tests ausfielen, weil ein Programm fehlt (`ci/check.sh` nennt es),
- die Programme nicht aus diesem Commit gebaut wurden (`target/release/mimir-build.txt`),
- an der Stelle einer Datei schon eine fremde Datei oder ein Link liegt, oder ein Verzeichnis auf dem Weg ein Link ist oder nicht dir gehört,
- in ein Verzeichnis auf dem Weg (vom Home bis zur Datei) auch andere schreiben dürfen, die Gruppe eingeschlossen. Wer das darf, könnte das Programm austauschen. Die Meldung nennt die Zeile, die es behebt, zum Beispiel `chmod go-w -- '/home/du/.local/bin'`. Danach noch einmal starten.

Steht `~/.local/bin` nicht in `PATH`, sagt es das. Unter Debian nimmt `~/.profile` das Verzeichnis bei der nächsten Anmeldung auf, sobald es da ist.

## Prüfen

```sh
ci/install-local.sh --verify
```

Braucht wie `--rollback` und `--uninstall` ein Mimir, das die Arbeit macht: das hier gebaute oder das installierte, wenn es unverändert ist. Gibt es keines von beiden, sagt das Skript: `Erst: ci/build-release.sh`.

Vergleicht jede installierte Datei mit dem Manifest: Inhalt, Rechte, Eigentümer und Art. Jeder Unterschied steht in einer Zeile mit `ANDERS`, und das Skript endet dann mit 1. Dasselbe zeigt Mimir auf der Seite Einstellungen unter "Installiertes Programm"; dort steht auch, ob das laufende Programm das installierte ist.

Die Prüfung zeigt, ob sich etwas verändert hat. Gegen jemanden, der als du auf diesem Rechner schreiben darf, ist sie kein Beweis: Er könnte auch das Manifest ändern.

## Zurück zur vorigen Version

```sh
ci/install-local.sh --rollback
```

Es gibt höchstens eine Kopie der vorigen Version. Ein zweites `--rollback` wechselt wieder nach vorn, außer das Skript hat gewarnt, dass es die Version davor nicht aufgehoben hat. Mimirs Daten wechseln nicht mit.

## Entfernen

Hast du auf der Seite Hooks Hooks für Claude Code eingerichtet, entferne sie zuerst dort. Ihre Einträge nennen `~/.local/bin/mimir-hook`; fehlt das Programm, fragt Claude Code bei jedem geprüften Aufruf nach.

```sh
ci/install-local.sh --uninstall
```

Entfernt genau die Dateien des Manifests, dazu leere Verzeichnisse, die das Skript selbst angelegt hat. Eine Datei, die seit der Installation verändert wurde, wird genannt und bleibt; mit `--force` geht auch sie. Mimirs Daten bleiben.

```sh
ci/install-local.sh --uninstall --with-data
```

Löscht zusätzlich die Daten der produktiven Instanz, **samt Tresor und allen Geheimnissen darin**. Das Skript zeigt vorher die Verzeichnisse, verlangt an einem Terminal das Wort `LOESCHEN` und lehnt ab, solange Mimir, eine seiner SSH-Verbindungen **oder Mimirs eigener tmux-Server** läuft. Der tmux-Server läuft mit den Programmen der Panes weiter, wenn das Fenster schließt (das ist die Vorgabe); das Skript nennt dann seinen Socket und die Zeile, die ihn beendet (`tmux -S <Socket> kill-server`, das beendet auch die Programme darin). Lässt sich das nicht feststellen (nach `su` oder in manchen SSH-Sitzungen fehlt `XDG_RUNTIME_DIR`), löscht es nichts; melde dich dann als dieser Nutzer richtig an. Die Daten einer Entwicklungsinstanz fasst es nie an.

Nicht gelöscht wird, was Mimir im **Schlüsselbund des Systems** abgelegt hat (nur, wenn du ihn als Quelle für Geheimnisse gewählt hast). Den Schlüsselbund des Systems gibt es nur in einem Programm, das mit `system-keyring` gebaut ist; der übliche Build (`ci/build-release.sh`) hat ihn nicht und legt dort nichts ab. Diese Einträge tragen das Merkmal `application=mimir`. Du siehst sie im Programm für den Schlüsselbund (GNOME: "Passwörter und Verschlüsselung", KDE: KWallet) und kannst sie dort löschen, oder mit `secret-tool`:

```sh
secret-tool search --all application mimir   # ansehen; zeigt auch die Geheimnisse
secret-tool clear application mimir          # löschen
```

### Was bleibt

Keine Deinstallation, auch nicht `--with-data`, entfernt das Folgende. Das Skript nennt diese Liste, bis auf den Eintrag von `claude mcp add`, bevor es etwas löscht. Einiges davon entfernt nur Mimir selbst sauber: **Tu es auf der Seite Hooks, solange Mimir noch installiert ist und seine Profile noch hat.**

| Was bleibt | Wo | So entfernst du es |
| --- | --- | --- |
| Mimirs eigener tmux-Server mit den Programmen seiner Panes (auch Agenten); sie laufen weiter, wenn das Fenster schließt | Socket `$TMUX_TMPDIR/tmux-<UID>/mimir`, sonst `/tmp/tmux-<UID>/mimir` | Ansehen: `tmux -L mimir ls`. Alle beenden: `tmux -L mimir kill-server`. Ohne `--with-data` läuft er nach der Deinstallation weiter; mit `--with-data` muss er vorher beendet sein. |
| Mimirs Hooks für Claude Code auf diesem Rechner und die Kopie der Datei von vorher | `~/.claude/settings.json`, `~/.claude/settings.json.mimir-backup` | Vorher auf der Seite Hooks entfernen. Von Hand: aus `settings.json` die Einträge löschen, die `mimir-hook` nennen, und unter `permissions.deny` die Regeln für SSH- und Schlüsseldateien, die nicht deine sind; die Kopie selbst löschen, wenn du sie nicht mehr brauchst. Bleiben die Einträge ohne das Programm, fragt Claude Code bei jedem geprüften Aufruf nach. |
| Auf jedem SSH-Host: Mimirs Verzeichnis mit den Sockets der Hooks | `~/.mimir-rs` auf dem Host | Vorher auf der Seite Hooks des Hosts entfernen. Von Hand auf dem Host: `rm -rf ~/.mimir-rs` |
| Auf jedem SSH-Host: Mimirs Hooks für Claude Code, seine Regeln zum Ablehnen, die Kopie von vorher und die Notiz über die Regeln | `~/.claude/settings.json`, `~/.claude/settings.json.mimir-backup`, `~/.claude/settings.json.mimir-rules` auf dem Host | Vorher auf der Seite Hooks des Hosts entfernen. Von Hand: aus `settings.json` die Einträge löschen, die `.mimir-rs` enthalten, und unter `permissions.deny` die Regeln für SSH- und Schlüsseldateien, die nicht deine sind. |
| Auf jedem SSH-Host: tmux-Sitzungen, die Mimir angelegt hat, mit ihren Programmen | tmux-Server `mimir` des Hosts, Sitzungen `mimir-…` | Ansehen: `tmux -L mimir ls`. Eine beenden: `tmux -L mimir kill-session -t <Name>`. Alle: `tmux -L mimir kill-server` |
| Auf jedem SSH-Host: Bilder und Dateien, die du eingefügt hast (Mimir löscht beim nächsten Hochladen, was älter als sieben Tage ist) | `~/.cache/mimir/paste` auf dem Host | `rm -rf ~/.cache/mimir/paste` |
| Einträge im Schlüsselbund des Systems (nur von einem Programm, das mit `system-keyring` gebaut ist, und nur, wenn du ihn als Quelle gewählt hast) | Merkmal `application=mimir` | siehe oben: `secret-tool clear application mimir` |
| Leere Verzeichnisse der Sockets | `$XDG_RUNTIME_DIR/mimir-rs/`; bei einer Anmeldung ohne diese Variable `/tmp/mimir-rs-<UID>` | verschwinden mit der Abmeldung, das unter `/tmp`, wenn dein System `/tmp` leert |
| Die Daten von Instanzen mit Namen (Entwicklung) | `mimir-rs-<Name>…` unter den XDG-Verzeichnissen | mit Absicht nie; von Hand löschen |
| Auf den Hosts: die Zeilen deiner SSH-Schlüssel | `~/.ssh/authorized_keys` auf dem Host | von Hand; Mimir sagt das beim Löschen eines Schlüssels |
| Der Eintrag von `claude mcp add mimir` | Einstellungen von Claude Code | `claude mcp remove mimir` |

Mit `--with-data` gehen auch die Einträge, die sagen, auf welchen Hosts noch Sitzungen und Hooks von Mimir sind. Sieh dir das vorher in Mimir an (Seitenleiste und Seite Hooks); danach weiß es nur noch der Host.

## Wo alles liegt

Die Vorgaben gelten, wenn die XDG-Variable fehlt oder keinen absoluten Pfad nennt.

| Was | Wo |
| --- | --- |
| Programme `mimir`, `mimir-hook` | `~/.local/bin/` |
| Programmeintrag | `$XDG_DATA_HOME/applications/io.github.andlouda.Mimir.desktop` (Vorgabe `~/.local/share`) |
| Symbol | `$XDG_DATA_HOME/icons/hicolor/scalable/apps/io.github.andlouda.Mimir.svg` |
| Beschreibung (AppStream) | `$XDG_DATA_HOME/metainfo/io.github.andlouda.Mimir.metainfo.xml` |
| Lizenz, Urhebervermerk, Lizenztexte der Bausteine | `$XDG_DATA_HOME/doc/mimir/` (`LICENSE`, `NOTICE`, `THIRD-PARTY-LICENSES`) |
| Manifest, vorige Version, Sperre | `$XDG_DATA_HOME/mimir-rs-install/` |
| Mimirs Daten | `$XDG_DATA_HOME/mimir-rs/`, `mimir-rs-vault/`, `mimir-rs-record/`, `mimir-rs-record.limits.json` |
| Schlüssel der KI-Clients (`client-keys/`), frühere Einstellungsdatei | `$XDG_CONFIG_HOME/mimir-rs/` (Vorgabe `~/.config`) |
| Protokoll und Geometrie des Fensters | `$XDG_STATE_HOME/mimir-rs/` (Vorgabe `~/.local/state`) |
| Sockets, nur solange Mimir läuft | `$XDG_RUNTIME_DIR/mimir-rs/` |

## Wenn etwas schiefgeht

- **Der Lauf wurde unterbrochen**, auch durch einen Stromausfall: Starte denselben Befehl noch einmal. Das Skript stellt zuerst den alten Stand her.
- **"… wurde seit der Installation verändert":** Sieh dir die Datei an. Mit `--force` ersetzt das Skript sie; eine Kopie der bisherigen Version hebt es in diesem Fall nicht auf.
- **"In … dürfen auch andere schreiben":** Führe die Zeile mit `chmod` aus, die dabeisteht. Sie nimmt nur anderen das Schreiben; deine Rechte bleiben.
- **"Für … ist kein Platz mehr":** Der alte Stand ist noch da. Schaffe Platz und starte noch einmal.
- **"Das Manifest … ist beschädigt"** oder **"…/transaction/journal ist beschädigt":** Verschiebe `$XDG_DATA_HOME/mimir-rs-install/` an einen anderen Ort und räume die acht Dateien aus der Tabelle selbst weg, dann installiere neu. Mimirs Daten sind davon nicht berührt.

## Was es mit Absicht nicht gibt

- keine Installation für alle Nutzer, kein root, kein `sudo`. Die Grenze davon, ehrlich gesagt (Prüfung vom 25. Dezember 2026, T5): Eine Programmdatei in deinem Home-Verzeichnis kann jedes Programm deines Kontos ersetzen, und `--verify` merkt nur, was sich seit der Installation geändert hat, wenn du es aufrufst. Die Einstellungsseite zeigt unter "Womit dieser Lauf gestartet wurde", wem die laufende Programmdatei gehört. Eine Installation, die root gehört, schließt diesen Weg (nicht aber `LD_PRELOAD` und Ähnliches, siehe dort); Mimir bietet sie nicht an
- keinen Autostart und keinen Dienst
- kein Herunterladen: Das Skript nimmt nur, was auf diesem Rechner geprüft und gebaut wurde
- keine Änderung an `PATH`, an der Shell oder an den Einstellungen von Claude Code
- keine neuen Zwischenspeicher des Desktops: `update-desktop-database` und `gtk-update-icon-cache` laufen nur, wo es deren Datei schon gibt

## Voraussetzungen zum Starten

Nachtrag vom 25. Dezember 2026 (Befunde S8, P9 und P10). Die Liste stammt aus dem gebauten Programm selbst (`readelf -d target/release/mimir`, Build auf Debian 12, aarch64), nicht aus der Erinnerung. Die Liste stammt von einem Build auf dem Raspberry Pi (aarch64); auf x86-64 kann sie abweichen.

**System:** Linux mit glibc ab 2.35 (höchste verlangte Symbolversion eines Builds auf Debian 12), Wayland oder X11, aarch64. x86-64 ist als zweite Plattform vorgesehen, aber **ungetestet**: Dort wurde Mimir noch nie gebaut oder gestartet. Ein Programm läuft nur auf der Architektur, auf der es gebaut wurde. Nicht unterstützt: musl (Alpine), Flatpak und Snap (Mimir startet die Programme des Systems: `ssh`, `tmux`, `ps`, `git`, `xdg-open`), Windows, macOS, WSL.

**Bibliotheken, ohne die das Programm nicht startet** (im Programm als benötigt eingetragen):

| Bibliothek | Paket unter Debian und Ubuntu | Wozu |
| --- | --- | --- |
| `libudev.so.1` | `libudev1` | Hardware-Schlüssel (FIDO2) am USB-Anschluss; entfällt in einem Build ohne `hardware-key`, siehe unten |
| `libxcb.so.1` | `libxcb1` | X11 |
| `libxkbcommon.so.0` | `libxkbcommon0` | Tastaturbelegung |
| `libxkbcommon-x11.so.0` | `libxkbcommon-x11-0` | Tastaturbelegung unter X11 |
| `libfreetype.so.6` | `libfreetype6` | Schrift |
| `libgcc_s.so.1`, `libm.so.6`, `libc.so.6` | `libgcc-s1`, `libc6` | Grundlage |

**Bibliotheken, die das Programm beim Start selbst nachlädt**, je nach Sitzung:

| Bibliothek | Paket unter Debian und Ubuntu | Wozu |
| --- | --- | --- |
| `libwayland-client.so.0`, `libwayland-egl.so.1` | `libwayland-client0`, `libwayland-egl1` | Wayland |
| `libvulkan.so.1` | `libvulkan1` | Zeichnen; dazu ein Vulkan-Treiber. Für Software-Rendering (auf dem Raspberry Pi die Vorgabe) `mesa-vulkan-drivers` |
| `libEGL.so.1` | `libegl1` | Zeichnen |

Dazu mindestens eine Schrift mit fester Zeichenbreite (zum Beispiel `fonts-dejavu-core`).

`mimir-hook` braucht nur `libc6` und `libgcc-s1`.

**Programme:**

| Programm | Mindestens | Wozu |
| --- | --- | --- |
| OpenSSH-Client (`ssh`, `ssh-keygen`) | **8.5** | Alles über SSH. Mit 8.4 übergibt `ssh` Mimir nicht den Schlüssel, den ein Host geschickt hat (`KnownHostsCommand`; die Seite zu einem geänderten Host-Schlüssel hat dann keinen Fingerabdruck von `ssh` selbst). Vor 8.4 fragt `ssh` Mimir außerdem nie nach einem gespeicherten Passwort oder einer Passphrase (`SSH_ASKPASS_REQUIRE`) und fragt stattdessen im Pane. Debian 12 hat 9.2; RHEL, Alma und Rocky 8 (8.0) und Ubuntu 20.04 (8.2) sind zu alt. |
| `tmux` | freiwillig | Hält die Programme lokaler Panes am Leben, wenn Mimir endet. Entwickelt und getestet mit 3.3a. Ohne tmux enden sie mit Mimir. |
| `ps`, `git`, `xdg-open` | freiwillig | Agenten erkennen, Zweig eines Verzeichnisses zeigen, Links öffnen |

Mimir fragt das `ssh` dieses Rechners beim Start und beim Öffnen eines Panes auf einem Host nach seiner Version (`ssh -V`; es liest dabei keine Einstellungen und baut keine Verbindung auf). Ist sie älter als 8.5, steht beim Start im Fenster, was damit nicht geht. Gegen OpenSSH 10 (Debian 13) ist noch nichts gelaufen.

**Zum Bauen** kommen die Pakete aus `ci/debian12-packages.txt` dazu, und für den Prüflauf vor der ersten Installation die Programme, die die Tests brauchen: `ci/check.sh` nennt beim Start jedes, das fehlt. Fehlt ein nötiges, zählt der Prüflauf als unvollständig, und `ci/install-local.sh` installiert seinen Stand nicht. Fehlt nur eine der Login-Shells (zsh, fish, csh, tcsh, ksh, mksh), gilt er; der Bauvermerk nennt sie. Meldet der Prüflauf als Erstes, dass die Quelle eines Pakets nicht geholt ist, hilft `cargo fetch --locked` (braucht das Netz).

## Programme aus einem anderen Verzeichnis (`--from`)

```sh
ci/install-local.sh --from VERZEICHNIS
```

Nimmt `mimir` und `mimir-hook` aus `VERZEICHNIS` statt aus `target/release`. Es müssen Kopien der Programme sein, die `ci/build-release.sh` in diesem Arbeitsverzeichnis gebaut hat: Commit und Prüfsummen liest das Skript immer aus `target/release/mimir-build.txt` hier, nie aus einer Datei in `VERZEICHNIS`. Wer Programme in ein Verzeichnis legt, kann auch einen Vermerk danebenlegen; so ein Vermerk bürgt für nichts (Befund S8). Programme, die woanders gebaut wurden, installiert das Skript deshalb nicht. Alle anderen Bedingungen (sauberes Arbeitsverzeichnis, grüner Prüflauf für den Commit) gelten unverändert.

## Was auf SSH-Hosts bleibt

`--uninstall` arbeitet nur auf diesem Rechner. Was Mimir auf einem SSH-Host angelegt hat, erreicht es nicht; tmux ist im Profil ab Werk an, Hooks und Dateien entstehen nur durch dich, und SSH ohne tmux, ohne Hooks und ohne Dateien auf dem Host geht immer. Räume vor dem Entfernen auf, solange Mimir noch da ist:

| Was | Wo auf dem Host | Wie es wegkommt |
| --- | --- | --- |
| Hooks für Claude Code (nur, wenn du sie für das Profil eingerichtet hast) | Mimirs Einträge im Teil `hooks` von `~/.claude/settings.json` | Seite Hooks, beim Host "Entfernen": nimmt genau Mimirs Einträge wieder heraus |
| Sicherung der Einstellungsdatei von vor dem Einrichten | `~/.claude/settings.json.mimir-backup` | bleibt mit Absicht; von Hand löschen, wenn du sie nicht mehr brauchst |
| Notiz über die Regeln zum Ablehnen (nur bei prüfenden Hooks) | `~/.claude/settings.json.mimir-rules` | "Entfernen" auf der Seite Hooks nimmt sie mit; sonst von Hand löschen |
| Verzeichnis für die Sockets der Hooks | `~/.mimir-rs/` (Rechte 0700) | "Entfernen" auf der Seite Hooks nimmt den Socket dieses Geräts und das Verzeichnis, wenn es danach leer ist; sonst `rm -r ~/.mimir-rs` auf dem Host |
| Bilder und Dateien, die du eingefügt hast (Mimir löscht beim nächsten Hochladen, was älter als sieben Tage ist) | `~/.cache/mimir/paste/` | von Hand: `rm -r ~/.cache/mimir` auf dem Host |
| Programme, die in tmux weiterlaufen (nur bei Profilen mit tmux) | Sitzungen des tmux-Servers `mimir` (`tmux -L mimir ls`) | in Mimir beenden, oder auf dem Host `tmux -L mimir kill-server` |

Eine Instanz mit Namen (`--instance NAME`) hängt ihren Namen an: `~/.mimir-rs-NAME/`, `~/.cache/mimir-NAME/paste/`, `tmux -L mimir-NAME`.

Auf diesem Rechner bleiben nach `--uninstall` ohne `--with-data` Mimirs Daten (Tabelle "Wo alles liegt"), die Einträge im Schlüsselbund (oben) und die Hooks in deiner eigenen `~/.claude/settings.json`, wenn du sie nicht vorher auf der Seite Hooks entfernt hast.

## Ohne Hardware-Schlüssel bauen

Die Unterstützung für FIDO2-Schlüssel ist ab Werk dabei (Feature `hardware-key`). Sie ist der Teil mit dem meisten fremden Code: eine zweite Kryptobibliothek, ein Zertifikatsparser und der C-Code von HIDAPI, durch den das Programm `libudev` zum Starten braucht (Befund S5). Wer nie einen Hardware-Schlüssel benutzt, kann ohne sie bauen:

```sh
cargo build --release --locked --offline -p mimir-ui -p mimir-hook --no-default-features
```

Der Tresor öffnet dann mit dem Master-Passwort; seine Seite sagt, dass dieses Mimir ohne Hardware-Schlüssel gebaut ist. `ci/build-release.sh` baut immer mit dem Feature, und `ci/install-local.sh` installiert nur, was `ci/build-release.sh` gebaut hat: Ein Build ohne das Feature ist heute etwas für eigene Pakete, nicht für die Installation aus diesem Repository. `ci/check.sh` übersetzt beide Fassungen.

## Ein gebautes Programm weitergeben

Bevor ein Programm diesen Rechner verlässt:

- **Kein Pfad des Rechners im Programm.** `ci/build-release.sh` lässt `rustc` Home, Arbeitsverzeichnis und die Verzeichnisse von cargo und rustup durch neutrale Namen ersetzen (`/home/builder`, `/src/mimir`, `/cargo`, `/rustup`) und vergibt keinen Vermerk, wenn eines davon trotzdem im Programm steht. Ein Programm, das vor dem 25. Dezember 2026 gebaut wurde, enthält den Pfad noch; `ci/install-local.sh --verify` sagt es.
- **Die Lizenztexte gehören dazu.** `THIRD-PARTY.md` nennt jedes Paket eines Builds für Linux mit Version und Lizenz; die Liste steckt auch im Programm (Seite Einstellungen, `mimir --third-party`). Die Texte selbst legt `ci/build-release.sh` neben die Programme: `target/release/mimir-third-party-licenses.txt`, mit Prüfsumme im Vermerk. Diese Datei geht mit jedem Programm mit. Das Installationsskript legt sie unter `$XDG_DATA_HOME/doc/mimir/` ab.
- **Advisories prüfen**, mit Netz: `docs/VERSIONS.md`, "Prüfung der Lieferkette".
- Mimir selbst steht unter `Apache-2.0`: `LICENSE` und `NOTICE` gehen mit jedem Programm mit.
