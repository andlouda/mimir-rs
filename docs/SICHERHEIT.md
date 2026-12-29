# Mimir: Sicherheit

Für alle, die Mimir betreiben. Stand: MVP, Version 0.1.0. Verbindlich sind die Regeln in [`SPEC.md`](SPEC.md); die Bedienung steht in [`HANDBUCH.md`](HANDBUCH.md).

Mimir ist neu. Eine unabhängige Prüfung von außen hat es nicht gegeben.

## Wovor Mimir schützt

- **Eine KI, die mehr tut, als du erlaubt hast.** Jeder Aufruf über Mimir wird im Kern gegen die eingeschaltete Stufe geprüft und protokolliert. Was in einem Pane steht, ist für eine KI Inhalt und kein Auftrag. Diese Kennzeichnung bittet ein Modell nur; was hält, sind die Stufen und deine Bestätigung.
- **Eine KI, die in ein Pane sieht, das sie nichts angeht.** Dafür gibt es isolierte Panes.
- **Jemand, der die Dateien deines Tresors kopiert.** Ohne Master-Passwort oder Hardware-Schlüssel kann er die Geheimnisse nicht lesen. Gegen Raten hilft nur ein langes Master-Passwort.
- **Ein gespeichertes Passwort an den falschen Host.** Mimir gibt es nur heraus, wenn `ssh` den Host-Schlüssel wirklich prüft und genau danach fragt, und nur einmal je Verbindungsaufbau.
- **Überraschungen beim Einfügen.** Eingefügter Text wird nicht von selbst abgeschickt.

## Wovor Mimir nicht schützt

- **root** auf diesem Rechner oder auf dem Host.
- **Ein Programm mit den Rechten deines Kontos.** Ein Terminal kann diese Grenze nicht schließen. Ein solches Programm kann zum Beispiel:
  - die Programmdatei unter `~/.local/bin` ersetzen oder beim Start von Mimir fremden Code laden lassen;
  - in Mimirs Datenverzeichnis schreiben. **Ohne Tresor** kann es sich damit Regeln oder den Entwicklermodus geben, ohne dass du gefragt wirst. Erst ein Tresor schützt diese Einträge;
  - Tastendrücke und Klicks erzeugen (unter X11 und manchen Wayland-Compositoren) und so eine Frage an dich selbst beantworten. Mimir kann das nicht von deiner Hand unterscheiden;
  - die Schlüsseldatei eines KI-Clients lesen und sich damit als dieser Client verbinden, höchstens mit dessen Stufe. Ohne einen Schlüssel kommt es nicht herein;
  - die Dateien des Protokolls ändern. Das Protokoll ist kein fälschungssicherer Nachweis.
- **Das gilt auch für einen Agenten**, den du in einem Pane startest. Er läuft mit deinen Rechten.
- **Was ein Agent selbst liest und an seinen Anbieter sendet.** Claude Code und OpenCode haben ihre eigenen Verbindungen. Mimir sieht und filtert sie nicht.
- **Befehle, die ihr Ziel verbergen.** Die Listen gefährlicher Befehle und die Sperre für SSH-Dateien prüfen Text. Wer einen Namen hinter Variablen oder Skripten versteckt, kommt vorbei. Echte Grenzen setzen die Berechtigungen und die Sandbox von Claude Code.
- **Den prüfenden Hook entfernen.** Wer die Rechte des Agenten hat, kann ihn abschalten. Seine Wirkung in einem echten Claude Code ist außerdem noch nicht erprobt.
- **Alte Kopien des Tresors.** Eine frühere Kopie öffnet sich weiter mit den Zugängen von damals. Legt jemand einen alten Stand zurück, erkennt Mimir das nicht. War ein Zugang in fremden Händen, ändere die gespeicherten Passwörter selbst.
- **Verlust aller Zugänge.** Es gibt keine Hintertür und im MVP keine Sicherung des ganzen Tresors. Das letzte Master-Passwort lässt sich deshalb nur entfernen, wenn mindestens zwei Hardware-Schlüssel bleiben, die sich beim Hinzufügen als verschiedene Geräte gezeigt haben. Mit einem übrigen Schlüssel kannst du ein neues Master-Passwort setzen oder einen neuen Schlüssel hinzufügen.
- **Jemand, der einen deiner Schlüssel und seine PIN hat.** Er kann den Tresor öffnen, ein eigenes Master-Passwort setzen oder einen Schlüssel hinzufügen. Deshalb steht jede dieser Handlungen im Protokoll, und die Seite "Tresor" nennt jeden Zugang. Fehlt dir ein Schlüssel, entferne seinen Zugang und sieh nach, ob einer dabei ist, den du nicht kennst.
- **Jemand, der an deinem offenen Tresor sitzt und einen Zugang hat.** Er kann mit "Nur behalten, was da ist" alle anderen Zugänge entfernen und dich aussperren. Lesen und exportieren konnte er schon vorher alles, und löschen auch; mehr Geheimnisse bekommt er dadurch nicht. Die Seite nennt jeden Zugang, der geht, und das Protokoll hält die Handlung und jeden entfernten Zugang fest. Gegen das Aussperren hilft ein Export an einem anderen Ort.
- **Ein Hardware-Schlüssel, der über sich selbst lügt.** Mimir erkennt dasselbe Gerät daran, dass es für seinen Zugang antwortet. Ein manipuliertes Gerät kann das verschweigen. Zwei Geräte aus demselben Seed hält Mimir für eines und lehnt das zweite ab; ein zurückgesetztes hält es für ein neues.

## Was wo gespeichert wird

Alles liegt auf deinem Rechner, in Verzeichnissen nur für deinen Nutzer. Die Seite **Einstellungen** nennt jede Datei.

| Was | Wo (Vorgabe) | Verschlüsselt |
| --- | --- | --- |
| Profile, Regeln, Namen, Ordner, Sitzungsliste | `~/.local/share/mimir-rs/` | nein; enthält keine Geheimnisse |
| Passwörter, Passphrasen, Schlüssel | `~/.local/share/mimir-rs-vault/` | ja (Argon2id, XChaCha20-Poly1305) |
| Passwörter eines Profils mit Schlüsselbund | Schlüsselbund deines Desktops | nach dessen Regeln |
| Aufzeichnung der Agenten | `~/.local/share/mimir-rs-record/` | nur, wenn es einen Tresor gibt |
| Protokoll, Aufteilung des Fensters | `~/.local/state/mimir-rs/` | nein |

Welche Geheimnisse der Tresor hält, lässt sich ohne Schlüssel sehen (Profil, nie das Geheimnis), und löschen lässt sich eines ohne Schlüssel.

**Auf SSH-Hosts** entsteht nur etwas, wenn du es einschaltest: tmux-Sitzungen, Hooks (`~/.mimir-rs`, Einträge in `~/.claude/settings.json` und eine Sicherung davon) und Dateien, die du einfügst (`~/.cache/mimir/paste/`). Eine Verbindung ohne tmux, ohne Hooks und ohne Dateien geht immer.

Terminal-Ausgabe und Getipptes speichert Mimir nicht auf der Platte. tmux hält den Verlauf seiner Sitzungen im Speicher seines Rechners.

## Was den Rechner nie verlässt und wohin Mimir verbindet

Mimir hat kein Konto, keinen Server und keine Telemetrie, und es lädt keine Updates. Es verbindet sich:

- mit den SSH-Hosts, die du wählst, über `ssh`;
- auf diesem Rechner mit dem Benachrichtigungsdienst, mit logind und mit dem Schlüsselbund deines Desktops.

Ein Link öffnet sich in deinem Browser, wenn du ihn anklickst oder eine KI es darf.

Den Rechner nie verlassen der Schlüssel des Tresors, das Master-Passwort und der geheime Teil der Schlüssel von Mimir. Ein gespeichertes Passwort geht nur an `ssh`, für seinen Host. Ein Export enthält Passwörter und Passphrasen nur verschlüsselt, in einer Datei, die du wählst.

**Was eine KI liest, kann den Rechner verlassen:** Ein Agent, dem du Zugang gibst, sendet das Gelesene an seinen Anbieter. Eine Maskierung von Geheimnissen gibt es im MVP nicht. Mimir ersetzt nur erkannte Blöcke privater Schlüssel.

## Was ein KI-Client darf und nicht darf

Der Zugang ist ab Werk aus und nach jedem Start wieder aus.

| Stufe | Darf | Ab Werk | Fragt dich |
| --- | --- | --- | --- |
| 1 Lesen | Panes auflisten und lesen, sehen, wer wartet, Aufzeichnung nicht isolierter Panes lesen | an | nein |
| 2 Navigieren | Panes öffnen, anordnen, nach vorn holen; die Tastatur nimmt er dir nicht | an | nein |
| 3 Schreiben | Text ohne Enter in ein Pane setzen | aus | wenn die Shell nicht nachweislich wartet |
| 4 Ausführen | Befehle und Enter senden, Panes schließen, SSH-Profile verbinden | aus | ja, außer du hast es vorher erlaubt |

Erlaubt ohne neue Frage ist nur, was du selbst erlaubt hast: eine Regel, ein Freigabe-Set, eine Erlaubnis für ein Pane, der Schalter für einfache Befehle oder der Entwicklermodus. Bestimmte Dinge fragen trotzdem, etwa Enter allein und, außerhalb des Entwicklermodus, Verbindungen zu anderen Rechnern.

Auf keiner Stufe kann ein KI-Client:

- den Tresor, ein Geheimnis oder ein Master-Passwort lesen oder ändern;
- den Zugang, eine Stufe oder den Entwicklermodus schalten;
- eine Isolation aufheben oder für dich bestätigen;
- Regeln oder Siegel lesen, anlegen oder bestätigen;
- Hooks einrichten, ändern oder entfernen;
- SSH-Profile anlegen oder ändern;
- ein Server-Profil erreichen;
- Befehle ausführen, die SSH-Verzeichnisse, private Schlüssel oder Mimirs Verzeichnisse nennen (soweit sich das am Text erkennen lässt).

Was dir mehr gibt (Zugang einschalten, Stufe einschalten, Isolation aufheben), bestätigst du mit einem Klick in einer Leiste.

## Isolierte Panes

- Für KI-Clients gibt es ein isoliertes Pane nicht. Sie erfahren nur die Anzahl.
- Desktop-Meldungen nennen nichts daraus.
- Panes eines Server-Profils beginnen isoliert.
- Isolieren wirkt sofort, Aufheben braucht deine Bestätigung. Danach bleibt das bis dahin Angezeigte für Clients verborgen.
- Mimir merkt sich über einen Neustart hinweg, welche tmux-Sitzungen isoliert waren. Steigst du wieder in eine ein, bleibt alles bis dahin für Clients verborgen, auch wenn du die Isolation aufgehoben hattest.
- **Grenze:** Dieser Vermerk trägt noch kein eigenes Siegel. Ein Programm mit deinen Dateirechten kann ihn ändern.
- **Grenze:** Ein Programm, das im Pane selbst läuft, ist davon nicht betroffen.
- Die Aufzeichnung der Agenten läuft auch in isolierten Panes, für dich.

## Das Protokoll

Die Seite **Protokoll** zeigt jeden Aufruf eines KI-Clients mit Client, Werkzeug, Pane, Stufe und Ergebnis, auch abgelehnte. Bei zu vielen abgelehnten Aufrufen fasst Mimir zusammen. Es steht auch darin, wie ein Ja kam (Taste oder Klick), und was du an Zugang und Hooks geändert hast.

Nie darin: der Text eines Aufrufs, Terminal-Inhalt, Geheimnisse.

Sieh es an, wenn ein Agent Zugang hatte. Ein Ja zu einer Zeit, in der du nicht am Rechner warst, ist ein Warnzeichen.

## Empfehlungen

1. Richte den Tresor ein, mit langem Master-Passwort und zwei verschiedenen Hardware-Schlüsseln.
2. Lege Wartungsrechner als **Server** an.
3. Schalte den KI-Zugang nur ein, wenn du ihn brauchst. Lass die Stufen 3 und 4 aus, wo Lesen reicht.
4. Isoliere Panes, in denen Geheimnisse stehen.
5. Lass Agenten, denen du nicht traust, auf einem eigenen Host oder unter einem eigenen Nutzer laufen, mit der Sandbox und den Berechtigungen ihres Herstellers.
6. Prüfe nach Änderungen die Installation mit `ci/install-local.sh --verify`. Gegen jemanden, der als du schreiben darf, ist auch das kein Beweis.

## Ein Sicherheitsproblem melden

Über das Issue-System des Projekts; Adresse folgt mit der Veröffentlichung.

Schreibe keine Passwörter, Schlüssel oder fremden Terminal-Inhalt in die Meldung.
