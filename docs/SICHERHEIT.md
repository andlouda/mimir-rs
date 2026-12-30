# Mimir: Sicherheit

Für alle, die Mimir betreiben. Stand: MVP, Version 0.1.0. Verbindlich sind die Regeln in [`SPEC.md`](SPEC.md); die Bedienung steht in [`HANDBUCH.md`](HANDBUCH.md).

Mimir ist neu. Eine unabhängige Prüfung von außen hat es nicht gegeben.

## Wovor Mimir schützt

- **Eine KI, die mehr tut, als du erlaubt hast.** Jeder Aufruf über Mimir wird im Kern gegen die eingeschaltete Stufe geprüft und protokolliert; eine Flut abgelehnter Aufrufe fasst Mimir zusammen. Was in einem Pane steht, ist für eine KI Inhalt und kein Auftrag. Diese Kennzeichnung bittet ein Modell nur; was hält, sind die Stufen und deine Bestätigung.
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
| Schlüssel der KI-Clients | `~/.config/mimir-rs/client-keys/` | nein; nur für dich lesbar |
| Passwörter eines Profils mit Schlüsselbund (nur in einem Programm, das mit `system-keyring` gebaut ist; der übliche Build hat ihn nicht) | Schlüsselbund deines Desktops | nach dessen Regeln |
| Aufzeichnung der Agenten | `~/.local/share/mimir-rs-record/` | nur, was aufgezeichnet wird, seit es einen Tresor gibt |
| Was die Grenzen der Aufzeichnung weggelassen haben | `~/.local/share/mimir-rs-record.limits.json` | nein; nur Zahlen und Zeiten |
| Protokoll, Aufteilung des Fensters | `~/.local/state/mimir-rs/` | nein |

Welche Geheimnisse der Tresor hält, lässt sich ohne Schlüssel sehen (Profil, nie das Geheimnis), und löschen lässt sich eines ohne Schlüssel.

**Auf SSH-Hosts** entstehen tmux-Sitzungen (im Profil ab Werk an, abschaltbar) und, nur wenn du es einschaltest oder tust, Hooks (`~/.mimir-rs`, Einträge in `~/.claude/settings.json`, daneben eine Sicherung und eine Notiz) und Dateien, die du einfügst (`~/.cache/mimir/paste/`). Eine Verbindung ohne tmux, ohne Hooks und ohne Dateien geht immer.

Terminal-Ausgabe und Getipptes speichert Mimir nicht auf der Platte. Ausnahme: Prompts und Antworten eines Agenten, wenn du ihre Aufzeichnung einschaltest. tmux hält den Verlauf seiner Sitzungen im Speicher seines Rechners.

## Was den Rechner nie verlässt und wohin Mimir verbindet

Mimir hat kein Konto, keinen Server und keine Telemetrie, und es lädt keine Updates. Es verbindet sich:

- mit den SSH-Hosts, die du wählst, über `ssh`; `ssh` fragt deinen SSH-Agenten;
- auf diesem Rechner mit dem Anzeigeserver, dem Benachrichtigungsdienst, logind, dem Bildschirmschoner des Desktops (Mimir hört nur, ob er den Bildschirm sperrt), der Schnittstelle für Bedienungshilfen und, wenn du einen benutzt, dem Hardware-Schlüssel; in einem Programm, das mit `system-keyring` gebaut ist, auch mit dem Schlüsselbund deines Desktops.

KI-Clients, Hooks und `ssh` erreichen Mimir über eigene Sockets, die nur dein Nutzer öffnen kann. Was die Fensterbibliothek (GPUI) darüber hinaus auf dem Sitzungsbus anfragt, etwa über das Desktop-Portal, haben wir nicht vollständig geprüft.

Ein Link öffnet sich in deinem Browser, wenn du ihn anklickst oder eine KI es darf.

Den Rechner nie verlassen der Schlüssel des Tresors, das Master-Passwort und der geheime Teil der Schlüssel von Mimir. Ein gespeichertes Passwort geht nur an `ssh`, für seinen Host. Ein Export enthält Passwörter und Passphrasen nur verschlüsselt, in einer Datei, die du wählst.

**Was eine KI liest, kann den Rechner verlassen:** Ein Agent, dem du Zugang gibst, sendet das Gelesene an seinen Anbieter. Eine Maskierung von Geheimnissen gibt es im MVP nicht. Mimir ersetzt nur erkannte Blöcke privater Schlüssel.

## Was ein KI-Client darf und nicht darf

Der Zugang ist ab Werk aus und nach jedem Start wieder aus.

| Stufe | Darf | Ab Werk | Fragt dich |
| --- | --- | --- | --- |
| 1 Lesen | Panes auflisten und lesen, sehen, wer wartet, Aufzeichnung nicht isolierter Panes lesen | an | nein |
| 2 Navigieren | Panes öffnen, anordnen, nach vorn holen; Links im Browser öffnen; die Tastatur nimmt er dir nicht | an | nur bei Links zu nicht erlaubten Hosts und bei fremden Port-Weiterleitungen |
| 3 Schreiben | Text ohne Enter in ein Pane setzen | aus | wenn die Shell nicht nachweislich wartet |
| 4 Ausführen | Befehle und Enter senden, Panes schließen, SSH-Profile verbinden, Ports weiterleiten, Sitzungen beenden | aus | ja, außer du hast es vorher erlaubt |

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

- Mimir gibt ein isoliertes Pane keinem KI-Client: kein Lesen, kein Tippen, keine Aufzeichnung davon. Clients erfahren nur die Anzahl. Ein Client, der in einem isolierten Pane läuft, wird abgewiesen, solange er sich nicht absichtlich daraus löst.
- Desktop-Meldungen nennen nichts daraus.
- Panes eines Server-Profils beginnen isoliert.
- Isolieren wirkt sofort, Aufheben braucht deine Bestätigung. Danach bleibt das bis dahin Angezeigte für Clients verborgen.
- Mimir merkt sich über einen Neustart hinweg, welche tmux-Sitzungen isoliert waren. Steigst du wieder in eine ein, bleibt alles bis dahin für Clients verborgen, auch wenn du die Isolation aufgehoben hattest.
- **Grenze:** Dieser Vermerk trägt noch kein eigenes Siegel. Ein Programm mit deinen Dateirechten kann ihn ändern. Deshalb beginnt mit einem Tresor nach jedem Start von Mimir jede Sitzung, die schon da war, isoliert, auch wenn du die Isolation vorher aufgehoben hattest; dein Aufheben gilt bis zum Ende dieses Laufs. Ein KI-Client, der in einer solchen Sitzung läuft, wird bis dahin abgewiesen. Ohne Tresor beginnt eine Sitzung nach einem Absturz von Mimir einmal isoliert; hebst du das auf, bleibt es dabei.
- **Grenze:** Ein Programm, das im Pane selbst läuft, ist davon nicht betroffen.
- **Grenze:** Ein Befehl in einem Pane ohne Box ist ein Programm mit deinen Rechten, gleich wer ihn gestartet hat. Aus einem Pane mit Box sind die folgenden Wege zu; was auch eine Box nicht hält, steht auf der Seite **Einstellungen**. Ohne Box kann er ein isoliertes Pane erreichen: über tmux (lesen samt Verlauf, tippen, mitschneiden), über sein Terminal oder über seine Prozesse. Mimir fragt bei jedem solchen Befehl, den es sieht (Hook, `run_command`, getippte Zeile) und erkennt, auch in Code auf der Zeile (`python3 -c …`). Es ist ein Netz, keine Mauer: Eine Skriptdatei oder ein zusammengesetztes Wort erkennt es nicht. Wo kein Hook prüft (Hooks aus, ein Agent, den Mimir nicht prüft, ein autonomer Host), fragt niemand.
- **Was eine Mauer ist:** ein anderer Nutzer, ein anderer Host oder ein Container.
- Die Seite "KI" zeigt, was dieser Rechner dazu erlaubt: ob ein Programm den Speicher eines anderen lesen und ob es in sein eigenes Terminal tippen kann.
- Die Aufzeichnung der Agenten läuft auch in isolierten Panes, für dich.

## Das Protokoll

Die Seite **Protokoll** zeigt jeden Aufruf eines KI-Clients mit Client, Werkzeug, Pane, Stufe und Ergebnis, auch abgelehnte. Bei zu vielen abgelehnten Aufrufen fasst Mimir zusammen. Es steht auch darin, wie ein Ja kam (Taste oder Klick), und was du an Zugang und Hooks geändert hast.

Nie darin: was ein Client getippt oder ausgeführt hat, Terminal-Inhalt, Geheimnisse. Von einem Link, den ein Client öffnen wollte, stehen nur Schema, Host und Port darin und ob ein Pfad oder eine Abfrage dabei war. Wird es zu groß, fallen die ältesten Einträge weg.

Sieh es an, wenn ein Agent Zugang hatte. Ein Ja zu einer Zeit, in der du nicht am Rechner warst, ist ein Warnzeichen.

## Bekannte Lücken dieses Stands

- **Zwei Mimir-Fenster zugleich.** Ein Nein gewinnt in den geprüften Fällen gegen ein älteres Ja, auch wenn Mimir mitten in diesem Ja beendet wird und wenn ein anderes Programm Mimirs Dateien festhält. Die Tests spielen das Ende eines Laufs nach, keinen Stromausfall. Sagst du ein Nein, während ein anderes Programm die Dateien festhält, liegt es in einer eigenen Datei; löscht ein Programm mit deinen Rechten die, bevor Mimir sie übernommen hat, und läuft dabei kein Mimir, fällt das nicht auf.
- **Frühere Sitzungen.** Wann eine Sitzung begann, schreibt der Agent selbst in ihre Datei. Trägt er eine falsche, spätere Zeit ein, kann Mimir sie ohne Isolation fortsetzen. Wo das Dateisystem sagt, wann eine Datei angelegt wurde, braucht er dafür eine neue Datei; eine Kopie genügt. Mit einem Tresor kommt jede isoliert zurück.
- **Viele Verbindungen auf einmal.** Mimir prüft höchstens 16 neue Verbindungen von KI-Clients zugleich. Ein Programm, das viele Prozesse startet, kann deinen Client dabei verdrängen.
- **Der Vermerk über isolierte Sitzungen** trägt kein Siegel; siehe "Isolierte Panes".
- **Hardware-Schlüssel.** Die Tests laufen mit einem Ersatz. Mit einem echten Schlüssel ist die jetzige Fassung des Tresors nicht erprobt.
- **Eingabemethoden** (zum Beispiel fcitx5) sind nur in Tests geprüft, nicht mit einem echten Programm.
- **x86-64** ist ungetestet: Dort wurde Mimir noch nie gebaut.

## Womit das belegt ist

Jede Zeile nennt einen Test, der die Aussage prüft. Ein Test zeigt die Fälle, die er durchspielt, und nicht mehr.

| Aussage | Test |
| --- | --- |
| Der Zugang ist aus, bis du ihn einschaltest | `mimir-core/tests/access.rs::access_is_off_until_the_user_switches_it_on` |
| Ohne den Schlüssel eines Clients kommt niemand herein | `mimir-core/tests/client_keys.rs::without_the_key_of_a_client_nobody_is_let_in` |
| Ohne Eintrag im Protokoll wird kein Aufruf ausgeführt | `mimir-core/tests/access.rs::a_log_that_cannot_be_written_stops_the_call_before_the_window` |
| Ein isoliertes Pane wird auf jeder Stufe verweigert | `mimir-core/tests/access.rs::an_isolated_pane_is_refused_whatever_the_levels_are` |
| Nach einem Befehl, der ein anderes Terminal erreicht und den Mimir erkennt, wird gefragt | `mimir-judge/tests/shared_forms.rs::what_reaches_another_terminal_is_asked_about_every_time_and_is_never_simple` |
| Mit einem Tresor ist ein Agent aus einer Sitzung von früher kein Client, auch wenn ihr Vermerk entfernt wurde | `mimir-core/tests/peer_in_pane.rs::beside_a_vault_an_agent_that_rewrites_the_entry_of_its_session_is_no_client` |
| Nach dem Aufheben bleibt für Clients verborgen, was vorher zu sehen war | `mimir-core/tests/reading.rs::a_read_gives_nothing_of_the_time_before_the_isolation_was_lifted` |
| Aufheben braucht deine Bestätigung | `mimir-core/tests/widening.rs::an_isolation_is_lifted_only_with_a_confirmed_ticket_and_only_once` |
| Desktop-Meldungen nennen nichts aus einem isolierten Pane | `mimir-ui/tests/desktop_notice.rs::the_pane_in_front_and_an_isolated_pane_get_none` |
| Kein Client erreicht den Host eines Server-Profils | `mimir-core/tests/access.rs::no_tool_reaches_the_host_of_a_server_and_the_user_is_not_asked` |
| Kein Client hat ein Werkzeug für den Tresor | `mimir-proto/tests/wire_format.rs::an_ai_client_has_no_tool_that_touches_the_vault` |
| Kein Client hat ein Werkzeug für die Hooks | `mimir-core/tests/claude_hooks.rs::no_tool_of_the_control_interface_reads_or_changes_hooks` |
| Ein Befehl, der SSH-Dateien nennt, wird in jedem Modus ohne Frage abgelehnt | `mimir-core/tests/run_command.rs::a_command_that_names_ssh_files_is_refused_without_a_question_in_every_mode` |
| Ein gespeichertes Passwort geht nur an die Frage von `ssh` selbst, und nur einmal | `mimir-core/tests/askpass.rs::the_password_question_gets_the_secret_once_and_a_second_one_goes_to_the_pane`, `::every_other_question_is_not_the_password_question` |
| Es bleibt zurück, wo der Host-Schlüssel nicht wirklich geprüft wird | `mimir-core/src/ssh.rs::a_stored_secret_is_withheld_wherever_the_host_key_is_not_really_checked` |
| Mehrere eingefügte Zeilen warten auf ein Ja, wo das Programm sie nicht erkennt | `mimir-core/tests/core/input.rs::pasted_lines_wait_for_a_yes_when_the_program_has_no_brackets` |
| Ein Export enthält Geheimnisse nur verschlüsselt | `mimir-core/tests/vault_export/sealed_file.rs::an_export_is_sealed_under_its_own_passphrase_and_nothing_of_a_secret_stands_in_clear` |
| Prompts kommen ohne ihre Stufe nicht auf die Platte | `mimir-core/tests/record.rs::a_prompt_never_reaches_the_disk_below_the_level_of_prompts` |
| Die Dateien des Protokolls sind für andere Nutzer gesperrt | `mimir-core/tests/audit.rs::the_log_and_its_directory_are_the_users_alone` |
| Mit `LD_PRELOAD` und Ähnlichem gestartet bleibt der Tresor zu | `mimir-ui/tests/started_with.rs::a_start_with_a_library_to_load_shuts_the_vault_and_names_the_variable` |
| Mimir hat keine Telemetrie und lädt keine Updates | kein Test gefunden; in Mimirs eigenem Code steht kein Netzwerk-Client |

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
