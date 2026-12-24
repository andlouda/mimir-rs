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

Es gibt genau eine Kopie der vorigen Version. Ein zweites `--rollback` wechselt wieder nach vorn. Mimirs Daten wechseln nicht mit.

## Entfernen

Hast du auf der Seite Hooks Hooks für Claude Code eingerichtet, entferne sie zuerst dort. Ihre Einträge nennen `~/.local/bin/mimir-hook`; fehlt das Programm, fragt Claude Code bei jedem geprüften Aufruf nach.

```sh
ci/install-local.sh --uninstall
```

Entfernt genau die Dateien des Manifests, dazu leere Verzeichnisse, die das Skript selbst angelegt hat. Eine Datei, die seit der Installation verändert wurde, wird genannt und bleibt; mit `--force` geht auch sie. Mimirs Daten bleiben.

```sh
ci/install-local.sh --uninstall --with-data
```

Löscht zusätzlich die Daten der produktiven Instanz, **samt Tresor und allen Geheimnissen darin**. Das Skript zeigt vorher die Verzeichnisse, verlangt an einem Terminal das Wort `LOESCHEN` und lehnt ab, solange Mimir oder eine seiner SSH-Verbindungen läuft. Lässt sich das nicht feststellen (nach `su` oder in manchen SSH-Sitzungen fehlt `XDG_RUNTIME_DIR`), löscht es nichts; melde dich dann als dieser Nutzer richtig an. Die Daten einer Entwicklungsinstanz fasst es nie an.

Nicht gelöscht wird, was Mimir im **Schlüsselbund des Systems** abgelegt hat (nur, wenn du ihn als Quelle für Geheimnisse gewählt hast). Diese Einträge tragen das Merkmal `application=mimir`. Du siehst sie im Programm für den Schlüsselbund (GNOME: "Passwörter und Verschlüsselung", KDE: KWallet) und kannst sie dort löschen, oder mit `secret-tool`:

```sh
secret-tool search --all application mimir   # ansehen; zeigt auch die Geheimnisse
secret-tool clear application mimir          # löschen
```

## Wo alles liegt

Die Vorgaben gelten, wenn die XDG-Variable fehlt oder keinen absoluten Pfad nennt.

| Was | Wo |
| --- | --- |
| Programme `mimir`, `mimir-hook` | `~/.local/bin/` |
| Programmeintrag | `$XDG_DATA_HOME/applications/io.github.andlouda.Mimir.desktop` (Vorgabe `~/.local/share`) |
| Symbol | `$XDG_DATA_HOME/icons/hicolor/scalable/apps/io.github.andlouda.Mimir.svg` |
| Beschreibung (AppStream) | `$XDG_DATA_HOME/metainfo/io.github.andlouda.Mimir.metainfo.xml` |
| Manifest, vorige Version, Sperre | `$XDG_DATA_HOME/mimir-rs-install/` |
| Mimirs Daten | `$XDG_DATA_HOME/mimir-rs/`, `mimir-rs-vault/`, `mimir-rs-record/` |
| frühere Einstellungsdatei | `$XDG_CONFIG_HOME/mimir-rs/` (Vorgabe `~/.config`) |
| Protokoll und Geometrie des Fensters | `$XDG_STATE_HOME/mimir-rs/` (Vorgabe `~/.local/state`) |
| Sockets, nur solange Mimir läuft | `$XDG_RUNTIME_DIR/mimir-rs/` |

## Wenn etwas schiefgeht

- **Der Lauf wurde unterbrochen**, auch durch einen Stromausfall: Starte denselben Befehl noch einmal. Das Skript stellt zuerst den alten Stand her.
- **"… wurde seit der Installation verändert":** Sieh dir die Datei an. Mit `--force` ersetzt das Skript sie; eine Kopie der bisherigen Version hebt es in diesem Fall nicht auf.
- **"In … dürfen auch andere schreiben":** Führe die Zeile mit `chmod` aus, die dabeisteht. Sie nimmt nur anderen das Schreiben; deine Rechte bleiben.
- **"Für … ist kein Platz mehr":** Der alte Stand ist noch da. Schaffe Platz und starte noch einmal.
- **"Das Manifest … ist beschädigt"** oder **"…/transaction/journal ist beschädigt":** Verschiebe `$XDG_DATA_HOME/mimir-rs-install/` an einen anderen Ort und räume die fünf Dateien aus der Tabelle selbst weg, dann installiere neu. Mimirs Daten sind davon nicht berührt.

## Was es mit Absicht nicht gibt

- keine Installation für alle Nutzer, kein root, kein `sudo`. Die Grenze davon, ehrlich gesagt (Prüfung vom 25. Dezember 2026, T5): Eine Programmdatei in deinem Home-Verzeichnis kann jedes Programm deines Kontos ersetzen, und `--verify` merkt nur, was sich seit der Installation geändert hat, wenn du es aufrufst. Die Einstellungsseite zeigt unter "Womit dieser Lauf gestartet wurde", wem die laufende Programmdatei gehört. Eine Installation, die root gehört, schließt diesen Weg (nicht aber `LD_PRELOAD` und Ähnliches, siehe dort); Mimir bietet sie nicht an
- keinen Autostart und keinen Dienst
- kein Herunterladen: Das Skript nimmt nur, was auf diesem Rechner geprüft und gebaut wurde
- keine Änderung an `PATH`, an der Shell oder an den Einstellungen von Claude Code
- keine neuen Zwischenspeicher des Desktops: `update-desktop-database` und `gtk-update-icon-cache` laufen nur, wo es deren Datei schon gibt
