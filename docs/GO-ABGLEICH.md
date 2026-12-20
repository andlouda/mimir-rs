# Abgleich: Funktionen der Go-Version und Stand im Neubau

Arbeitsliste für den Abgleich der Go-Version (v0.8.47) mit dem Neubau. Sie wird bei jedem Durchgang erneuert. Verbindlich bleiben `SPEC.md` (was gebaut wird) und `MILESTONES.md` (in welcher Reihenfolge); diese Liste zeigt nur, wo der Neubau gegenüber der Go-Version steht.

**Stand:** 19. Dezember 2026, nach Commit `c487b07` und der Suche im Verlauf. Erstellt durch Lesen beider Quellbäume, nichts davon wurde ausgeführt. Pfade der Go-Version stehen in `GO-REFERENCE.md`.

## Fertig im Neubau

- Terminal mit Verlauf; Kopieren beim Markieren, Strg+Shift+C, Primary Selection; weiche Umbrüche als eine Zeile; "Als eine Zeile kopieren"; Auswahl in den Verlauf hinein.
- Neu gegenüber Go: "Ausgabe des letzten Befehls kopieren", Kopieren aus dem Rahmen eines Agenten ohne den Rahmen.
- Einfügen immer geklammert, Steuerzeichen entfernt, Rückfrage vor mehrzeiligem Einfügen; in tmux-Sitzungen fügt tmux ein.
- Splits als Baum, Teilen, Schließen, Trenner und Panes ziehen, Fokus mit Strg+Shift+Pfeil.
- Minimieren und Zurückholen an den alten Platz; ein Pane auf das ganze Fenster (in Go nicht vorhanden); Knöpfe in der Kopfzeile.
- Sidebar mit Logo, Liste der Panes, ziehbarer Breite, Ausblenden (Breite war in Go fest).
- Einstellungsseite mit Liste der Tastenkürzel, als ganze Seite.
- Lokale Panes in tmux-Sitzungen, die das Beenden von Mimir überstehen; Anordnung, minimierte Panes und Sidebar überstehen den Neustart.
- Suche im Verlauf (Strg+Shift+F).
- Wahl des Zeichenwegs (Software oder GPU); Messung der Eingabeverzögerung.

## Im Plan, noch nicht gebaut

Meilenstein 1, Rest:

- Strg+Shift+Ziffer zur n-ten Zeile der Sidebar, Ziffern in der Sidebar.
- Shift+Ziehen, wenn das Programm die Maus hat (die Meldungen an das Programm gibt es, die Verdrahtung in der Oberfläche ist nicht bestätigt).
- Breite Zeichen im Gitter zeichnen (offen notiert).
- Host-Schnittstelle im Kern; Speicherung als einzelne Einträge (Nachtrag).
- Offenlegung der gespeicherten Dateien auf der Einstellungsseite.

Meilenstein 2, SSH (in der Go-Version die meistgenutzte Funktion; nichts davon begonnen):

- Profile mit ganzer Seite zum Anlegen, Import von `ssh_profiles.json` und `known_hosts`.
- Verbindung über System-OpenSSH mit Seitenkanal, eingebaute Bibliothek für gespeicherte Passwörter; Jump Hosts; Port-Weiterleitung (neu).
- Host-Schlüssel bestätigen, Wiederverbinden nach Abbruch.
- tmux auf dem Host, Sitzungen ohne Pane anzeigen, öffnen und beenden; Pane trennen; Rückfrage beim Schließen.
- tmux-Installationsangebot, Shell-Einstellungen ohne Dateien, Bild- und Datei-Upload, OSC 52 je Profil.
- Secrets: Schlüsselbund, verschlüsselte Datei, FIDO2, Export und Import.
- Lokale Panes nach Neustart des Rechners; Arbeitsverzeichnis je Pane verfolgen.

Meilenstein 3 und 4, Agenten (begonnen am 20. Dezember 2026; `mimir-hook` ist leer):

- Gebaut und im Fenster (lokal; über SSH gebaut und gegen den Testserver geprüft, aber noch nicht durch ein Pane angesehen): Erkennung des Agenten über die Prozesse unter dem ersten Prozess des Panes (`agents/process.go`, `agentsvc/agents.go`), Agent-Panel mit der Sitzung als formatiertem Text. `mimir-agents` liest die Sitzungsdateien von Claude Code (wo sie liegen, welche die laufende ist, Wortmeldungen, Zustand, letzte Antwort; nach `agents/claude.go`, `transcript.go`, `state.go`, `registry.go`). Aus Go noch nicht übernommen: Titel, Kosten, berührte Dateien, Aufgabenliste, zwei Sitzungen im selben Verzeichnis unterscheiden, Suche über alle Projekte.

- Laufendes Tool mit Dauer; Agenten-Liste in der Sidebar nach Git-Verzeichnis, sortiert nach Dringlichkeit; Inbox; Desktop-Meldung; Lastanzeige. (Erkennung und Zustand je Pane stehen seit dem 20. Dezember 2026 in der Sidebar, und ihre Lampe zählt die Wartenden; eine wartende Freigabe ist noch nicht zu sehen, die kommt mit den Hooks.)
- Agent-Panel: Antwort, Zustand, Zeitleiste (das Panel ist von einem Unteragenten geschrieben, aber noch nicht eingebunden).
- Links über Zeilenumbrüche, MR- und Issue-Verweise.
- Hooks und Einmal-Freigabe, Zeitleiste mit Telemetrie und Prozessbeobachtung, Sitzungs-Browser, Kosten.

Meilenstein 5 und 6:

- Kern als eigener Prozess, Steuerschnittstelle mit Stufen, eingebaute KI, maskierte Brücke, isolierte Panes, Notizen, Audit-Log.
- Ordner, Hintergrundbilder, verschlüsselter Mitschnitt, Selbst-Update, Sprachwahl.

## SSH: vollständige Liste

Inventur vom 19. Dezember 2026: alle SSH-Funktionen von v0.8.47, aus dem Code der Go-Version gelesen (Felder, Abläufe, Dateiformate, Tests). Der Nutzer will sie vollständig wieder haben. Die Zeilen sind die Arbeitsliste für Meilenstein 2: `[ ]` offen, `[x]` gebaut und geprüft. "Anders" heißt: gleiche Wirkung auf dem Weg der Spezifikation.

Entscheidungen des Nutzers vom 19. Dezember 2026: Der SFTP-Dateibrowser bleibt weg. Shell-Einstellungen kommen ohne Datei auf den Host. Screenshots und andere Bilder per Einfügen und per Ziehen auf ein SSH-Pane sind wichtig; in der Go-Version ging das über SSH nicht verlässlich.

Profile (Daten):

- [x] Felder: Name, Host, Port (Vorgabe 22, erlaubt 1 bis 65535), Benutzer, Anmeldeart (Passwort, Schlüssel, Agent oder Hardware-Schlüssel), Schlüsselpfad (mit `~`), tmux verwenden (Vorgabe ja), Agenten-Host, Anordnung auf dem Host merken, Shell-Start. (`crates/mimir-core/tests/ssh_profile.rs`, `crates/mimir-proto/tests/ssh_wire.rs`)
- [x] Jump Host, ein Sprung: Host, Port, Benutzer, eigene Anmeldeart, eigener Schlüsselpfad. Verbunden wird über ein eigenes `ssh` zum Jump Host (seit 20.12.2026, `crates/mimir-core/tests/ssh.rs`); die Anmeldung am Jump Host mit einem abgelegten Passwort hängt wie beim Ziel an der offenen Frage in `docs/BLOCKED.md`, bis dahin fragt `ssh` im Pane.
- [x] Prüfung: Host und Benutzer Pflicht; Jump Host Pflicht, wenn eingeschaltet; Längen (Name 200, Host 253, Benutzer 128, Pfad 1024); keine NUL-Zeichen; Leerzeichen am Rand fallen weg; unbekannte Anmeldeart wird nicht still zu "Passwort", sondern abgelehnt (anders als in der Go-Version, die sicherere Wahl).
- [x] Speicherung als einzelne Einträge (ein Profil je Datei, zufällige ID, Änderungszeit, Gerät, Löschvermerk). Geheimnisse stehen nie im Profil; das Profil nennt die Quelle seines Geheimnisses. (`crates/mimir-core/tests/store.rs`, `core_profiles.rs`)
- [x] Löschen eines Profils löscht seine Geheimnisse (Profil und Jump Host). (`crates/mimir-core/tests/core_secrets.rs`)
- [ ] Einmaliger Import von `ssh_profiles.json` (JSON-Liste mit den Schlüsseln `id`, `name`, `host`, `port`, `username`, `authMethod`, `keyPath`, `jumpHostEnabled`, `jumpHost`, `jumpPort`, `jumpUsername`, `jumpAuthMethod`, `jumpKeyPath`, `useTmux`, `agentHost`, `layoutOnHost`, `rcMode`, `rcSnippet`) und von `known_hosts` der Go-Version. Stand: Die Profile lassen sich seit dem 20.12.2026 auf der Seite SSH übernehmen ("Aus dem alten Mimir übernehmen"); `known_hosts` der Go-Version noch nicht.

Seite "SSH" (Eintrag in der Sidebar über "KI"):

- [x] Liste der Profile: Name, `benutzer@host:port`, bei Jump Host "über …"; Verbinden, Bearbeiten, Löschen (mit Rückfrage; die Go-Version löschte ohne), Neues Profil; Text für die leere Liste. (`crates/mimir-ui/tests/ssh_page.rs`; seit dem 20.12.2026 als Tabelle mit Anmeldeart und Sitzung)
- [x] Editor als ganze Seite, Felder in der Reihenfolge der Go-Version: Name, Host, Port, Benutzer, Anmeldeart, dann je nach Art Passwort oder Hinweis zum Agenten oder Schlüsselpfad mit Auswahl und Passphrase; Jump Host mit seinen Feldern; tmux, Agenten-Host, Anordnung auf dem Host (nur mit tmux); Shell-Start; Speichern und Abbrechen. Passwort und Passphrase lassen sich eintippen, werden aber noch nicht gespeichert (siehe "Geheimnisse").
- [x] Schlüssel auswählen: private Schlüssel aus `~/.ssh` auflisten (ohne `.pub`, `known_hosts`, `config`, `authorized_keys`), mit Art (ed25519, ecdsa, rsa); der Pfad lässt sich auch eintippen.
- [x] Ein Geheimnis wird nur gespeichert, wenn das Feld gefüllt ist; ein gespeichertes lässt sich ausdrücklich löschen (fehlte in der Go-Version). (`crates/mimir-ui/tests/workspace.rs`)
- [x] Das Geheimnis hängt an der ID des gespeicherten Profils (die Go-Version suchte das neue Profil über Name und Host und konnte das Passwort beim falschen ablegen). (`crates/mimir-ui/tests/workspace.rs`)
- [x] Hinweis, wenn Geheimnisse in der verschlüsselten Datei statt im Schlüsselbund liegen. (`crates/mimir-ui/tests/workspace.rs`)
- [x] Sidebar: Profile ohne offenes Pane stehen nach den Hosts, ein Klick oder Enter verbindet; Zahl der Sitzungen ohne Pane je Host. (`crates/mimir-ui/tests/sidebar.rs`, `crates/mimir-ui/tests/workspace.rs`) Offen bleibt: Sitzungen ohne Pane eines Hosts, zu dem gerade kein Pane offen ist, sieht man erst nach dem Verbinden.
- [ ] Neu gegenüber der Go-Version: Verbindung testen, Profil duplizieren.

Verbinden:

- [ ] Weg 1, System-OpenSSH im PTY (Schlüssel, Agent, Hardware-Schlüssel, `~/.ssh/config`); Passphrase und Host-Schlüssel fragt `ssh` im Pane ab. Weg 2, eingebaute Bibliothek, für Profile mit gespeichertem Passwort. Stand: Weg 1 ist gebaut und geprüft; Weg 2 fehlt.
- [x] Zeitgrenzen wie in der Go-Version: Verbindungsaufbau 10 s, Lebenszeichen alle 15 s (minimiert alle 30 s), ohne Antwort nach 10 s gilt die Verbindung als abgebrochen. Im Neubau über `ssh` selbst: `ConnectTimeout=10`, `ServerAliveInterval=15`, `ServerAliveCountMax=2`, also Abbruch nach 30 s ohne Antwort (die Go-Version: 10 s); für minimierte Panes gilt dasselbe wie für sichtbare.
- [ ] Terminal `xterm-256color`; eine Anmeldung je Pane (tmux-Erkennung über dieselbe Verbindung); keine Agent-Weiterleitung, keine Kompression. Stand: `xterm-256color` ja. Anders als in der Go-Version meldet sich Mimir je Host einmal an und alle Panes teilen die Verbindung; ab dem neunten Pane kommt eine weitere Verbindung dazu, weil ein SSH-Server nur zehn Sitzungen je Verbindung erlaubt (Probe 11). Agent-Weiterleitung und Kompression schaltet Mimir nicht eigens ab; es gilt, was `ssh` und die Konfiguration des Nutzers sagen.
- [x] Ein geteiltes SSH-Pane öffnet ein weiteres Pane desselben Profils mit eigener Sitzung. Anders als in der Go-Version ohne neue Anmeldung: Die Verbindung wird geteilt.
- [ ] Fehlertexte, die sagen, was zu tun ist: Anmeldung abgelehnt, Host nicht erreichbar, Schlüsseldatei nicht lesbar, Hardware-Schlüssel braucht den Agenten, kein Agent erreichbar, Agent ohne Schlüssel. Ohne doppelte Vorsätze wie in der Go-Version.
- [ ] Grenze gegen Massenstarts (Go: 40 Verbindungen in 10 s). Stand 20.12.2026: anders gelöst, keine Zählgrenze. Panes eines Hosts gehen einzeln nacheinander auf ihren Weg und teilen Verbindungen (höchstens eine neue Anmeldung je acht Panes, Probe 11); eine Grenze über alle Hosts gibt es nicht.

Host-Schlüssel (Weg 2):

- [ ] Eigene `known_hosts` im OpenSSH-Format (`host` oder `[host]:port`), atomar geschrieben; Ergebnis bekannt, unbekannt oder abweichend; im Zweifel ablehnen. Aus der Praxis (20. Dezember 2026, Test-Host des Nutzers): Steht für Host und Port schon ein anderer Schlüssel in der Liste, zeigt das Pane heute nur die rohe Warnung von `ssh` ("REMOTE HOST IDENTIFICATION HAS CHANGED"). Mimir soll in eigenen Worten sagen, was los ist (der Schlüssel des Hosts ist ein anderer als der gemerkte), den Fingerabdruck zeigen und die Wahl lassen; ablehnen bleibt die Vorgabe.
- [ ] Bestätigung im Pane der Verbindung: Host, Schlüsselart, Fingerabdruck (SHA256); "Vertrauen und verbinden" oder "Ablehnen"; bei abweichendem Schlüssel eine deutliche Warnung und kein Annehmen mit einem Tastendruck.
- [x] Jump Host und Ziel werden getrennt geprüft: jeder mit seinem Host-Schlüssel, jeder im Pane gefragt; ein Ja für den Jump Host ist kein Ja für das Ziel. (`crates/mimir-core/tests/ssh.rs`)

Geheimnisse:

- [ ] Kennungen je Profil und je Jump Host; Quelle System-Schlüsselbund, sonst verschlüsselte Datei (Argon2id, AES-GCM, je Eintrag an seine Kennung gebunden, FIDO2-Slot); gesperrt heißt: kein Zugriff, klare Meldung.
- [x] Einrichten und Entsperren als Seite (Seite "Tresor", Strg+Shift+K); Hauptpasswort mindestens 12 Zeichen. (`crates/mimir-ui/tests/vault_page.rs`, `crates/mimir-ui/tests/workspace.rs`)
- [ ] Import der verschlüsselten Datei der Go-Version (Format 2), wenn der Nutzer es will. (Laut `docs/SPEC.md` nicht vorgesehen: Passwörter werden einmal neu eingegeben.)

Abbruch und Wiederverbinden:

- [x] Bricht die Verbindung ab, bleibt das Pane mit seinem Inhalt; es heißt "nicht erreichbar", nennt den Grund, und Mimir sagt, dass Enter in diesem Pane die Sitzung wieder aufnimmt. Anders als in der Go-Version tritt ein neues Pane an die Stelle des alten; scheitert der Weg zurück, steht der Fehler von `ssh` darin, und Enter versucht es wieder.
- [x] Wiederverbinden nimmt dieselbe tmux-Sitzung wieder auf (auch für lokale Sitzungen, deren tmux-Client verloren ging).
- [x] Beim Wiederverbinden wird der Jump Host neu aufgebaut; der Seitenkanal baut nie einen eigenen Sprung. (`crates/mimir-core/tests/ssh.rs`)
- [x] Nach einem Neustart von Mimir kommen SSH-Panes mit ihrer Sitzung zurück; Sitzungen, deren Profil es nicht mehr gibt, werden nicht geöffnet, und Mimir sagt, wie viele das sind.
- [x] Ein Pane ohne Verbindung schließen: Hinweis, dass die Sitzung auf dem Host weiterläuft, mit ihrem Namen und dem Host, und wie man wieder zu ihr kommt. (`crates/mimir-ui/tests/workspace.rs`)

tmux auf dem Host:

- [x] Erkennen, ob tmux da ist (mit Version, verlangt ist 3.2); ohne tmux läuft das Pane mit einer Shell ohne Sitzung weiter, und Mimir sagt das mit dem Namen des Hosts.
- [x] Am Pane selbst sichtbar, ob es in einer Sitzung gehalten wird: Ein Pane auf einem Host ohne Sitzung heißt in Kopfzeile und Sidebar "ohne Sitzung" (in der Go-Version "tx" und "no tx"; im Neubau sagt nur der Fall etwas, auf den man sich nicht verlassen darf).
- [x] Sitzungsnamen nach festem Muster je Profil (`mimir-<Profil>-<zufällig>`), beendet wird immer mit genauem Ziel (`=name`). Anders als in der Go-Version liegen Mimirs Sitzungen auf einem eigenen tmux-Server des Hosts (`tmux -L mimir`): Die Sitzungen des Nutzers sind dort gar nicht, also auch nicht zu verwechseln.
- [x] Pane schließen beendet die Sitzung; Mimir beenden, Abbruch und Minimieren lassen sie laufen.
- [x] Nach einem Neustart von Mimir sind die Panes der Hosts wieder da, am alten Platz und in ihrer Sitzung (in der Go-Version über die Sitzungsliste des Fensters; im Neubau merkt sich der Kern jede Sitzung als einzelnen Eintrag). Eine Sitzung, die der Host inzwischen verloren hat, kommt als "neu gestartet" zurück.
- [x] Sitzungen ohne Pane je Host in der Sidebar: öffnen, beenden mit zweitem Schritt. Anders als in der Go-Version stehen dort nur Mimirs eigene Sitzungen des Profils (eigener tmux-Server), keine fremden.
- [ ] Zu einer Sitzung ohne Pane auch Befehl, Verzeichnis und Alter zeigen; "anderswo verbunden" erkennen; alle ohne Pane auf einmal öffnen; Hosts ohne offenes Pane.
- [ ] Verlauf nach einer Breitenänderung: im Neubau durch den Steuermodus von tmux gelöst (anders).
- [ ] Anordnung und Namen der Panes auf dem Host merken (tmux-Option `@mimir-pane`, streng geprüft: höchstens 1500 Bytes, Name 80 Zeichen, Tiefe 24), wenn im Profil eingeschaltet.

Shell:

- [x] Shell-Start je Profil: Vorgabe des Hosts; saubere Shell ohne die Dateien des Hosts (`bash --noprofile --rcfile /dev/null`, `zsh -f`); eigene Einstellungen ohne Datei auf dem Host (bash, höchstens 64 KiB). Das Hochladen einer Shell-Datei nach `~/.cache/mimir/shell/` entfällt. Gebaut am 20.12.2026, alle drei (`crates/mimir-core/tests/ssh.rs`, Probe 12).
- [ ] Sichtbar am Pane, ob eigene Einstellungen gelten; Hinweis, dass sie für eine wieder aufgenommene Sitzung nicht neu gelten.

Bilder und Dateien:

- [x] Bild aus der Zwischenablage in ein SSH-Pane: Upload über die bestehende Verbindung nach `~/.cache/mimir/paste/` (Verzeichnis 0700, Datei 0600, Name mit Zeit und Zufall, höchstens 32 MB, nur bekannte Bildarten), der Pfad wird eingefügt; Dateien älter als 7 Tage werden dabei aufgeräumt; Fortschritt und Fehler am Pane. (`crates/mimir-core/tests/ssh.rs`, `crates/mimir-ui/tests/workspace.rs`; im gebauten Programm ist das Einfügen eines Bildes noch nicht ausprobiert)
- [x] Datei oder Bild auf ein SSH-Pane ziehen: derselbe Upload (die Go-Version fügte nur den lokalen Pfad ein, der auf dem Host nichts nützt). Geprüft mit den Ereignissen von GPUI; echtes Ziehen aus einem Dateimanager im gebauten Programm steht aus.
- entfällt: SFTP-Dateibrowser, Import von Notizen über SSH (Notizen sind nicht im Plan).

Sonstiges:

- [ ] OSC 52: Schreiben je Profil schaltbar, Lesen nie.
- [ ] Agenten-Host: Erkennung von Agenten auf dem Host nur, wenn im Profil eingeschaltet (Meilenstein 3).
- [ ] Arbeitsverzeichnis eines SSH-Panes verfolgen.
- neu im Neubau: Port-Weiterleitung, Installationsangebot für tmux.

## In der Go-Version vorhanden, im Plan nicht erwähnt

Das sind Funktionen, die ein Nutzer der Go-Version vermissen könnte. Sie werden nicht gebaut, solange sie nicht in `SPEC.md` stehen; die Entscheidung liegt beim Nutzer.

- Schriftgröße ändern: Strg mit Plus, Minus, Null und Strg mit Mausrad (Vorgabe 13, Bereich 8 bis 28).
- Neues Terminal mit Strg+Shift+T und Wahl der Art (bash, zsh, ssh).
- Strg+Tab und Strg+Shift+Tab wechseln durch die Panes; Strg+Einfg kopiert.
- "Alles auswählen" im Rechtsklick-Menü; tmux-Puffer kopieren.
- Terminal umbenennen (Klick auf den Namen in der Kopfzeile), Name bleibt erhalten.
- Sitzungen von Agenten benennen, mit Notiz versehen, archivieren; alte Sitzungsdateien löschen.
- Agent-Panel: Reiter Dateien (mit Git-Status), Befehle (mit Exit-Code), Prozesse, Verlauf früherer Antworten; Panel an ein Pane heften.
- Spiegel des Agenten-Bildschirms (nur lesen).
- Claude nach dem Verbreitern neu zeichnen lassen (Neustart mit `--resume`).
- Schalter für die Agenten-Erkennung; je SSH-Profil die Angabe "Agenten-Host".
- Anordnung auf dem Host ablegen (als tmux-Option), damit Panes wiederkommen, wenn die lokale Datei fehlt.
- Notizen von einem entfernten Host einlesen.
- Prompt der Shell: Mimirs kurzer Prompt oder der eigene.
- Diagnosekarte mit Laufzeitwerten; Sprachwahl in der App.
- Token für den Telemetrie-Empfänger erneuern, kopierbare Umgebungsblöcke.

## In der Go-Version vorhanden, bewusst nicht gebaut

Befehlsvorlagen, Workflows, Playbooks, Funktionskatalog; Befehlshistorie; .env-Betrachter; SFTP-Dateibrowser; RC-Upload-Modi; Agenten-Arbeitsbereich mit Projekten und Tasks; Codex, Gemini, Aider, Hermes; Windows, macOS, WSL; tmux-Modus "classic". Aufnahme und GIF sind "Später".

## Neu im Neubau, in der Go-Version nicht vorhanden

Einmal-Freigabe mit sperrendem Hook; Inbox über alle Hosts; Lampe in der Sidebar; System-OpenSSH mit Seitenkanal; Port-Weiterleitung; Installationsangebot für tmux; Shell-Einstellungen ohne Datei auf dem Host; Datei-Upload per Ziehen; OSC 52 je Profil; Vault-Export; Sitzungen ohne Pane in der Sidebar; Sitzungs-Browser mit Volltextsuche; Kostenübersicht; Kern als eigener Prozess; Steuerschnittstelle mit Stufen; isolierte Panes; verschlüsselter Mitschnitt; Host-Schnittstelle und Speicherung als einzelne Einträge.
