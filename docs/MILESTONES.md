# Meilensteine

Immer nur ein Meilenstein gleichzeitig. Ein Meilenstein ist fertig, wenn sein Kriterium nachweislich erfüllt ist, nicht wenn der Code geschrieben ist. Einzelheiten zu jeder Funktion stehen in `SPEC.md`.

## Meilenstein 0: Technik-Proben

**Fertig, wenn:** zu jeder Probe eine Entscheidung in `PROBE-RESULTS.md` steht.

- [x] Probe 1: GPUI auf dem Raspberry Pi (Ergebnis: Software-Rendering nötig)
- [x] Probe 2: Terminal-Element auf GPUI mit eigener Auswahl (Ergebnis: lösbar, Abnahmetest 1 und 2 bestehen im Prototyp unter X11 und Wayland)
- [x] Probe 3: Textauswahl über Markdown (Ergebnis: mit GPUIs Textelement und eigenem Dokumentmodell lösbar, Abnahmetest 3 besteht im Prototyp)
- [x] Probe 4: Zwischenablage unter Wayland und X11 (Text, Primary Selection, Bild) (Ergebnis: Text und Bild lesen gehen; Bild schreiben kann GPUI nicht und braucht Mimir nicht)
- [x] Probe 5: tmux-Steuermodus mit Claude Code (Ergebnis: Steuermodus, kein Rückfall nötig)
- [x] Probe 6: Hook-Verhalten im Automodus (Ergebnis: nach Dokumentenlage blockiert der Hook in jedem Modus, mit `onFailure: "block"` auch bei Ausfall; der Versuch am echten Claude Code ist die erste Aufgabe von Meilenstein 4)
- [x] Probe 7: `#[gpui::test]` ohne Fenster (Ergebnis: läuft ohne Bildschirm-Server)
- [x] Cargo-Workspace nach dem Aufbau in `CLAUDE.md` anlegen
- [ ] Automatische Builds und Tests für aarch64 und x86-64
- [x] Versionen aller Bausteine festlegen und pinnen (siehe `VERSIONS.md` und `rust-toolchain.toml`)
- [ ] Fehlerbericht zum V3D-Scrollfehler an das GPUI-Projekt

Scheitern Probe 2 oder 3 endgültig, wechselt die Oberfläche auf die Notlösung Tauri. Das ist dann zuerst eine Änderung an `SPEC.md`.

## Meilenstein 1: Terminal-Kern

**Fertig, wenn:** Abnahmetests 1, 2 und 5 lokal bestehen, unter Wayland und X11, mit und ohne tmux.

- [x] Lokale Panes über PTY (Kern mit eigenem Gitter je Pane; als zweite Art von Pane die tmux-Sitzung im Steuermodus, Standard für lokale Panes, Einstellung `persistence`)
- [x] Terminal-Gitter und Verlauf in `mimir-term`, ohne Fenster testbar
- [x] Auswahl: weiche Umbrüche als eine Zeile, Leerzeichen am Zeilenende entfernen, Weiterziehen in den Verlauf
- [x] Kopieren beim Markieren, Strg+Shift+C, Rechtsklick, Primary Selection
- [x] Einfügen immer geklammert (Strg+Shift+V, Rechtsklick, Mittelklick) (über die Einfügeregeln des Kerns; mehrzeiliger Text ohne Klammer-Unterstützung erst nach Rückfrage)
- [x] "Ausgabe des letzten Befehls kopieren", "Als eine Zeile kopieren" (beide im Rechtsklick-Menü)
- [x] Splits als Baum, per Drag umsortieren (Pane am Kopf auf ein anderes ziehen; dazu Trenner ziehen und Fokus mit Strg+Shift+Pfeil)
- [x] Suche im Verlauf (Strg+Shift+F: Feld oben rechts im Pane, Treffer markiert, Eingabe und Pfeiltasten springen, Esc schließt)
- [x] Sidebar mit Logo, ziehbarer Breite und Ausblenden; Ziffern, Strg+Shift+Ziffer und Alt+Ziffer (vorgezogen am 19. Dezember 2026 auf Wunsch des Nutzers; die Agentendaten folgen in Meilenstein 3)
- [x] Panes minimieren und zurückholen; ein Pane auf das ganze Fenster; Knöpfe in der Kopfzeile (vorgezogen aus Meilenstein 6)
- [ ] Eingabe ohne spürbare Verzögerung: Ziel aus der Spezifikation mit `e2e/latency.sh` nachgewiesen
- [x] Steuerschnittstelle als Funktion des Programms: Stufen 1 bis 4 im Kern geprüft, Merkmal "isoliert" je Pane, Audit-Log (nur Metadaten), Schalter auf der KI-Seite (vorgezogen aus Meilenstein 5, Vorgabe vom 19. Dezember 2026; `crates/mimir-core/tests/access.rs`, `audit.rs`, `access_server.rs`, `crates/mimir-ui/tests/access.rs`, `ai_page.rs`, `workspace.rs`; am gebauten Programm geprüft mit `target/m2/ai-app-run.sh`)
- [x] `mimir mcp`: MCP-Server über Standard-Ein- und -Ausgabe, verbunden mit dem laufenden Mimir; Werkzeuge für alles, was es bis dahin gibt (Panes auflisten, lesen, öffnen, teilen, minimieren, zurückholen, ganzes Fenster, schließen, Text einfügen, Eingabetaste); Leitfaden in den Server-Hinweisen (am gebauten Programm mit einem MCP-Client geprüft: `target/m2/ai-app-run.sh`; Werkzeuge für SSH-Profile fehlen noch und stehen im nächsten Punkt)
- [ ] Test: Jede auslösbare Funktion hat ein Werkzeug oder steht mit Grund auf der Ausnahmeliste
- [ ] Offenlegung auf der Einstellungsseite: welche Dateien und Sockets Mimir anlegt, mit Pfad und Art des Inhalts; Test, dass Terminal-Inhalt in keiner davon und in keiner Meldung des Programms steht
- [x] Seite "Protokoll" mit eigenem Eintrag in der Sidebar: das Audit-Log vollständig, wo es liegt, was nie darin steht (Wunsch des Nutzers vom 19. Dezember 2026; vorgezogen aus Meilenstein 6 "Audit-Log-Ansicht"; `crates/mimir-ui/tests/audit_page.rs`, `workspace.rs`, `sidebar.rs`; am gebauten Programm angesehen)
- [x] Einsicht in die KI-Zugriffe (Vorgabe "transparent" vom 19. Dezember 2026, vor dem ersten Build mit KI-Zugang): KI-Seite zeigt verbundene Clients und die letzten Einträge des Audit-Logs; im Fenster sichtbar, solange ein Client verbunden ist (Zeile "KI" der Sidebar nennt die Zahl); das Fenster sagt, in welchem Pane ein Client geschrieben, Enter gesendet oder geschlossen hat (als Meldung des Fensters; eine Anzeige am Pane selbst fehlt noch)
- [x] Anordnung der Panes, minimierte Panes und Breite der Sidebar überstehen einen Neustart von Mimir (`layout.json` im Zustandsverzeichnis; die Panes sind darin nach ihrer tmux-Sitzung benannt, bis es die Sitzungsliste als Einträge gibt)
- [x] Host-Schnittstelle in `mimir-core` definieren; lokale Implementierung (PTY und Mimirs eigenes tmux) dahinter (Nachtrag vom 19. Dezember 2026; `crates/mimir-core/tests/host.rs`)
- [ ] Speicherung als einzelne Einträge mit ID, Änderungszeit, Geräte-Kennung und Löschvermerk; Sitzungsliste getrennt von der Split-Geometrie (Nachtrag vom 19. Dezember 2026)
- [x] Einstellung und Startschalter für den Zeichenweg (GPU oder Software) (`rendering` in `settings.json`, Schalter `--render`; auf der Pi-GPU wählt `auto` Software-Rendering)
- [x] Steuerschnittstelle im Testmodus: Pane öffnen, Text senden, Inhalt lesen, Zwischenablage abfragen (Schalter `--test-socket`, Unix-Socket nur für den eigenen Nutzer, eine JSON-Zeile je Anfrage)
- [x] Gesamt-App-Test unter unsichtbarem Bildschirm-Server (`e2e/run.sh`: Abnahmetests 1, 2 und 5 unter X11 und Wayland; jeweils ohne und mit tmux, dazu: Die Sitzung überlebt das Beenden und ist nach dem Neustart wieder da.)

## Meilenstein 2: SSH

**Fertig, wenn:** Abnahmetests 1 bis 5 über SSH bestehen und eine Sitzung App-Neustart und Verbindungsabbruch übersteht.

- [ ] SSH-Profile (Datei), Import von `ssh_profiles.json` und `known_hosts` der Go-Version
- [x] SSH-Profile anlegen und bearbeiten als ganze Seite im Platz der Panes, nicht als Dialog (Wunsch des Nutzers vom 19. Dezember 2026; SSH war die meistgenutzte Funktion der Go-Version); Eintrag "SSH" in der Sidebar über "KI" (`crates/mimir-ui/tests/ssh_page.rs`, `workspace.rs`; am gebauten Programm mit echten Tasten geprüft, `target/m2/ssh-app-run.sh`)
- [ ] Alle SSH-Funktionen der Go-Version nach der Liste in `docs/GO-ABGLEICH.md` (Abschnitt "SSH: vollständige Liste"); jede Zeile dort ist abgehakt oder begründet anders gelöst
- [x] Weg 1: System-OpenSSH im PTY, ControlMaster als Seitenkanal (`crates/mimir-core/tests/ssh.rs` gegen einen privaten `sshd`; Probe 9. Der Seitenkanal ist im Kern gebaut und geprüft; Upload und Lesen sind noch an keine Funktion des Fensters angeschlossen)
- [ ] Weg 2: eingebaute Bibliothek für Profile mit gespeichertem Passwort, Host-Schlüssel-Bestätigung
- [ ] Jump Hosts, lokale und entfernte Port-Weiterleitung (Kern; Oberfläche in Meilenstein 6)
- [x] Persistenz-Modus je Profil: tmux (Standard) oder nackt (`crates/mimir-core/tests/ssh.rs`; am gebauten Programm geprüft. Dass ein Pane ohne Sitzung das am Pane selbst sagt, steht noch aus und ist in `docs/GO-ABGLEICH.md` offen)
- [x] SSH nackt und SSH mit tmux als Implementierungen der Host-Schnittstelle; Fähigkeiten abfragbar (Nachtrag vom 19. Dezember 2026; eine Implementierung `SshHost`, die mit und ohne Sitzung öffnet; "kann wieder aufnehmen" heißt tmux ab 3.2 auf dem Host; `crates/mimir-core/tests/ssh.rs`)
- [ ] Schnittstelle für Geheimnisse mit den Quellen Schlüsselbund und Vault-Datei; Quelle je Profil (Nachtrag vom 19. Dezember 2026)
- [ ] Lokale Panes nach einem Neustart des Rechners: gemerkte Panes am alten Platz im alten Verzeichnis neu öffnen, deutlich als neu gekennzeichnet; Arbeitsverzeichnis je Pane verfolgen (lokal und über tmux)
- [ ] Keine verlorenen Sitzungen: Sitzungen ohne Pane je Host in der Sidebar, öffnen oder beenden; Rückfrage beim Schließen eines Panes mit laufendem Programm; Pane trennen (lokal und über SSH)
- [ ] tmux fehlt: erkennen, Paketbefehl anzeigen, nur nach Bestätigung ausführen
- [ ] Verlauf mit tmux nach dem Ergebnis von Probe 5
- [ ] Shell-Einstellungen ohne Dateien (bash)
- [ ] Bild aus der Zwischenablage auf den Host hochladen, Pfad einfügen, Fortschritt und Fehler sichtbar
- [ ] Datei per Drag auf den Host hochladen, auch Screenshots und andere Bilder (Wunsch des Nutzers vom 19. Dezember 2026; geht ohne Zwischenablage)
- [ ] OSC 52: Schreiben je Profil schaltbar (Standard aus), Lesen nie
- [ ] Secrets: Schlüsselbund, verschlüsselte Datei (Argon2id), FIDO2, Export und Import
- [ ] Wiederverbinden nach Abbruch

## Meilenstein 3: Agenten sehen

**Fertig, wenn:** Abnahmetests 3 und 6 bestehen und ein wartender Agent auf einem SSH-Host binnen 3 Sekunden in der Inbox erscheint.

- [x] Erkennung von Claude Code und OpenCode im Pane, lokal und über SSH (über die Prozesse unter dem ersten Prozess des Panes; `crates/mimir-agents/tests/process.rs`, `crates/mimir-core/tests/agent.rs`, `tests/host.rs`, `tests/ssh.rs`; am gebauten Programm mit einem nachgestellten Claude Code lokal und über SSH gegen den Test-Host angesehen. OpenCode nur in den Tests. Auf einem Host ohne tmux-Sitzung wird nichts erkannt)
- [x] Sitzungsdateien von Claude Code lesen (lokal und über den Seitenkanal) (`crates/mimir-agents/tests/`, `crates/mimir-core/tests/agent.rs`, `tests/ssh.rs`; am gebauten Programm lokal und über SSH mit erfundenen Sitzungsdateien angesehen. Nicht gegen eine echte Sitzungsdatei geprüft: die des Nutzers fasst der Loop nicht an)
- [ ] OpenCode-Daten lokal; Weg über SSH klären (offener Punkt)
- [ ] Zustand je Agent: arbeitet, wartet, fertig; laufender Tool-Aufruf mit Dauer
- [ ] Sidebar nach Host und Git-Verzeichnis, Branch oder Worktree je Zeile
- [x] Agent-Panel: Antwort (formatiert, Codeblöcke mit Kopierknopf), Zustand (`crates/mimir-ui/tests/agent_panel.rs`, `tests/workspace.rs`; am gebauten Programm breit und schmal, Englisch und Deutsch, lokal und über SSH angesehen. Der Zustand steht in der Kopfzeile des Panels; der Reiter "Zustand" mit Titel, Token und Verweisen gehört zu den offenen Punkten darunter)
- [ ] Links über Zeilenumbrüche hinweg; MR- und Issue-Verweise über das Git-Remote auflösen
- [ ] "Letzte Agenten-Antwort kopieren" aus der Sitzungsdatei
- [ ] Inbox über alle Hosts
- [ ] Desktop-Meldung (nur Metadaten)
- [ ] Kleine Lastanzeige im Pane-Kopf

## Meilenstein 4: Agenten kontrollieren

**Fertig, wenn:** ein unbekannter Befehl im Automodus auf die Antwort des Nutzers wartet und die Zeitleisten-Datei mit dem Format der Go-Version lesbar ist.

- [ ] Versuch aus Probe 6 am installierten Claude Code (`probe/hook-probe/`, braucht die Zustimmung des Nutzers); vorher gilt die Einmal-Freigabe nicht als wirksam
- [ ] `mimir-hook` und Installation der Hooks, lokal und auf SSH-Hosts, nur nach Erlaubnis
- [ ] Rückkanal über SSH: zurückgeleiteter Socket, Rückfall Postfach-Verzeichnis
- [ ] Einmal-Freigabe: Regeldatei je Host, Inbox-Eintrag mit vier Antworten, Blockieren bei Zeitablauf oder fehlendem Mimir
- [ ] Zeitleiste: Hook-Ereignisse, Telemetrie-Empfänger (auch über SSH zurückgeleitet), Prozess- und Netzbeobachtung lokal, Schwärzung
- [ ] Zeitleisten-Reiter im Agent-Panel, Unteragenten eingerückt
- [ ] Sitzungs-Browser mit Volltextsuche und "Fortsetzen"
- [ ] Token- und Kostenübersicht mit änderbarer Preistabelle

## Meilenstein 5: Kern als Prozess und eingebaute KI

**Fertig, wenn:** die KI "wer wartet und warum?" korrekt beantwortet und ein Aufruf über der erlaubten Stufe abgelehnt und protokolliert wird.

- [ ] Kern als eigener Prozess hinter einem Unix-Socket; Oberfläche als Client
- [ ] Steuerschnittstelle vollständig, mit Rechte-Stufen 1 bis 4
- [ ] Anbieter: OpenAI-kompatibler Endpunkt und Claude-API; Verbindungstest
- [ ] Maskierte Brücke für ausgehende Aufrufe
- [ ] Terminal-Inhalt als Daten übergeben, nie als Anweisung
- [ ] Isolierte Panes: Der Kern lehnt jeden Zugriff der Steuerschnittstelle auf ein isoliertes Pane ab; Schalter nur im Fenster; Anzeige in Kopfzeile und Sidebar (das Merkmal im Kern kommt schon mit Meilenstein 2, damit nichts dagegen gebaut wird)
- [ ] Audit-Log jeder KI-Aktion
- [ ] Notizen-Panel mit "An Agent senden"

## Meilenstein 6: Abrundung

**Fertig, wenn:** die Rust-Version die Go-Version im Alltag ersetzt.

- [ ] Ordner in der Sidebar, Minimieren
- [ ] Hintergrundbilder je Pane
- [ ] Deutsch und Englisch
- [ ] Audit-Log-Ansicht
- [ ] Terminal-Mitschnitt mit einstellbarer Größe und Aufbewahrung, verschlüsselt; Verlauf eines neu gestarteten Panes daraus zeigen, getrennt vom neuen Inhalt
- [ ] Port-Weiterleitung in der Oberfläche
- [ ] Selbst-Update mit SHA256-Prüfung
- [ ] Release-Builds auf Debian 12 für aarch64 und x86-64
