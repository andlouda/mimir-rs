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

**Wirklich offen (geprüft am 20. Dezember 2026 an Code und Tests):** Nachweis der Eingabeverzögerung unter voller Last mit tmux; Paritätstest "jede Funktion hat ein Werkzeug" samt Ausnahmeliste; Test, dass kein Terminal-Inhalt in Dateien und Meldungen steht; lokale Sitzungen und Split-Geometrie als getrennte Einträge.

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
- [x] Maus beim Programm: Klicks, Rad und Bewegungen erreichen ein Programm, das die Maus verlangt hat; Shift+Ziehen markiert; der Pane-Kopf sagt es (ergänzt am 20. Dezember 2026, `docs/SPEC.md`, "Maus beim Agenten"; `crates/mimir-ui/tests/terminal_mouse.rs::a_click_reaches_the_program_in_sgr_and_selects_nothing`, `::shift_and_a_drag_selects_and_reports_nothing`, `crates/mimir-ui/tests/workspace.rs::the_header_says_while_the_program_has_the_mouse_and_clicks_reach_the_core`, `crates/mimir-core/tests/mouse_input.rs::a_click_reaches_a_program_in_a_tmux_session_unchanged`. Nicht am gebauten Programm mit echtem vim, tmux oder Claude Code angesehen)
- [ ] Eingabe ohne spürbare Verzögerung: Ziel aus der Spezifikation mit `e2e/latency.sh` nachgewiesen
- [x] Steuerschnittstelle als Funktion des Programms: Stufen 1 bis 4 im Kern geprüft, Merkmal "isoliert" je Pane, Audit-Log (nur Metadaten), Schalter auf der KI-Seite (vorgezogen aus Meilenstein 5, Vorgabe vom 19. Dezember 2026; `crates/mimir-core/tests/access.rs`, `audit.rs`, `access_server.rs`, `crates/mimir-ui/tests/access.rs`, `ai_page.rs`, `workspace.rs`; am gebauten Programm geprüft mit `target/m2/ai-app-run.sh`)
- [x] `mimir mcp`: MCP-Server über Standard-Ein- und -Ausgabe, verbunden mit dem laufenden Mimir; Werkzeuge für alles, was es bis dahin gibt (Panes auflisten, lesen, öffnen, teilen, minimieren, zurückholen, ganzes Fenster, schließen, Text einfügen, Eingabetaste); Leitfaden in den Server-Hinweisen (am gebauten Programm mit einem MCP-Client geprüft: `target/m2/ai-app-run.sh`; Werkzeuge für SSH-Profile fehlen noch und stehen im nächsten Punkt)
- [ ] Test: Jede auslösbare Funktion hat ein Werkzeug oder steht mit Grund auf der Ausnahmeliste (offen: Es gibt weder den Test noch die Ausnahmeliste im Code; `crates/mimir-core/tests/mcp.rs::the_tools_listed_are_exactly_those_of_the_control_interface` prüft nur, dass MCP und Steuerschnittstelle dieselben Werkzeuge haben)
- [ ] Offenlegung auf der Einstellungsseite: welche Dateien und Sockets Mimir anlegt, mit Pfad und Art des Inhalts; Test, dass Terminal-Inhalt in keiner davon und in keiner Meldung des Programms steht (Stand 20. Dezember 2026: Die Liste steht auf der Seite, `crates/mimir-ui/tests/settings_page.rs::the_page_lists_every_place_where_mimir_keeps_something`, `::every_place_says_in_both_languages_what_is_kept_there`. Offen: der Test, dass kein Terminal-Inhalt in einer Datei oder Meldung steht, und ein Test, dass die Liste vollständig ist)
- [x] Seite "Protokoll" mit eigenem Eintrag in der Sidebar: das Audit-Log vollständig, wo es liegt, was nie darin steht (Wunsch des Nutzers vom 19. Dezember 2026; vorgezogen aus Meilenstein 6 "Audit-Log-Ansicht"; `crates/mimir-ui/tests/audit_page.rs`, `workspace.rs`, `sidebar.rs`; am gebauten Programm angesehen)
- [x] Einsicht in die KI-Zugriffe (Vorgabe "transparent" vom 19. Dezember 2026, vor dem ersten Build mit KI-Zugang): KI-Seite zeigt verbundene Clients und die letzten Einträge des Audit-Logs; im Fenster sichtbar, solange ein Client verbunden ist (Zeile "KI" der Sidebar nennt die Zahl); das Fenster sagt, in welchem Pane ein Client geschrieben, Enter gesendet oder geschlossen hat (als Meldung des Fensters; eine Anzeige am Pane selbst fehlt noch)
- [x] Anordnung der Panes, minimierte Panes und Breite der Sidebar überstehen einen Neustart von Mimir (`layout.json` im Zustandsverzeichnis; die Panes sind darin nach ihrer tmux-Sitzung benannt, bis es die Sitzungsliste als Einträge gibt)
- [x] Host-Schnittstelle in `mimir-core` definieren; lokale Implementierung (PTY und Mimirs eigenes tmux) dahinter (Nachtrag vom 19. Dezember 2026; `crates/mimir-core/tests/host.rs`)
- [ ] Speicherung als einzelne Einträge mit ID, Änderungszeit, Geräte-Kennung und Löschvermerk; Sitzungsliste getrennt von der Split-Geometrie (Nachtrag vom 19. Dezember 2026) (Stand 20. Dezember 2026: Der Speicher für Einträge ist gebaut und geprüft, `crates/mimir-core/tests/store.rs::an_entry_is_one_file_with_exactly_the_five_fields`, `::deleting_leaves_a_mark_with_the_time_and_the_device_and_drops_the_value`, und wird für SSH-Profile, Sitzungen auf Hosts und erlaubte Adressen benutzt. Offen: Lokale Sitzungen und die Split-Geometrie stehen noch gemeinsam in `layout.json`; Einstellungen und Freigaberegeln sind noch keine Einträge)
- [x] Einstellung und Startschalter für den Zeichenweg (GPU oder Software) (`rendering` in `settings.json`, Schalter `--render`; auf der Pi-GPU wählt `auto` Software-Rendering)
- [x] Steuerschnittstelle im Testmodus: Pane öffnen, Text senden, Inhalt lesen, Zwischenablage abfragen (Schalter `--test-socket`, Unix-Socket nur für den eigenen Nutzer, eine JSON-Zeile je Anfrage)
- [x] Gesamt-App-Test unter unsichtbarem Bildschirm-Server (`e2e/run.sh`: Abnahmetests 1, 2 und 5 unter X11 und Wayland; jeweils ohne und mit tmux, dazu: Die Sitzung überlebt das Beenden und ist nach dem Neustart wieder da.)

## Meilenstein 2: SSH

**Fertig, wenn:** Abnahmetests 1 bis 5 über SSH bestehen und eine Sitzung App-Neustart und Verbindungsabbruch übersteht.

**Wirklich offen (geprüft am 20. Dezember 2026 an Code und Tests):** Import von `known_hosts`; Weg 2 (wartet auf die Entscheidung des Nutzers, `docs/BLOCKED.md`); Port-Weiterleitung; Schlüsselbund als Quelle für Geheimnisse, Export und Import; lokale Panes nach einem Neustart des Rechners; die offenen Zeilen in `docs/GO-ABGLEICH.md`. Abnahmetests 1 bis 5 über SSH laufen noch nicht im Gesamt-App-Test.

- [ ] SSH-Profile (Datei), Import von `ssh_profiles.json` und `known_hosts` der Go-Version (Stand 20. Dezember 2026: Profile als einzelne Einträge und der Import von `ssh_profiles.json` sind gebaut, `crates/mimir-core/tests/core_profiles.rs::the_profiles_of_the_go_version_are_taken_over_once`, `crates/mimir-ui/tests/workspace.rs::asking_for_the_profiles_of_the_old_mimir_takes_them_over_and_says_how_many`. Offen: Import von `known_hosts`)
- [x] SSH-Profile anlegen und bearbeiten als ganze Seite im Platz der Panes, nicht als Dialog (Wunsch des Nutzers vom 19. Dezember 2026; SSH war die meistgenutzte Funktion der Go-Version); Eintrag "SSH" in der Sidebar über "KI" (`crates/mimir-ui/tests/ssh_page.rs`, `workspace.rs`; am gebauten Programm mit echten Tasten geprüft, `target/m2/ssh-app-run.sh`)
- [ ] Alle SSH-Funktionen der Go-Version nach der Liste in `docs/GO-ABGLEICH.md` (Abschnitt "SSH: vollständige Liste"); jede Zeile dort ist abgehakt oder begründet anders gelöst
- [x] Weg 1: System-OpenSSH im PTY, ControlMaster als Seitenkanal (`crates/mimir-core/tests/ssh.rs` gegen einen privaten `sshd`; Probe 9. Der Seitenkanal ist im Kern gebaut und geprüft; das Fenster benutzt ihn für Bild- und Datei-Upload, siehe unten)
- [ ] Weg 2: eingebaute Bibliothek für Profile mit gespeichertem Passwort, Host-Schlüssel-Bestätigung
- [ ] Jump Hosts, lokale und entfernte Port-Weiterleitung (Kern; Oberfläche in Meilenstein 6) (Stand 20. Dezember 2026: Jump Host gebaut, `crates/mimir-core/tests/ssh.rs::a_profile_with_a_jump_host_reaches_its_host_through_it`. Offen: lokale und entfernte Port-Weiterleitung, weder Code noch Test)
- [x] Persistenz-Modus je Profil: tmux (Standard) oder nackt (`crates/mimir-core/tests/ssh.rs::on_a_host_without_tmux_the_pane_gets_a_shell_and_says_that_it_is_not_kept`; am gebauten Programm geprüft. Dass ein Pane ohne Sitzung das am Pane selbst sagt: `crates/mimir-ui/tests/workspace.rs::a_pane_says_that_it_has_no_session_once_its_host_has_said_so`)
- [x] SSH nackt und SSH mit tmux als Implementierungen der Host-Schnittstelle; Fähigkeiten abfragbar (Nachtrag vom 19. Dezember 2026; eine Implementierung `SshHost`, die mit und ohne Sitzung öffnet; "kann wieder aufnehmen" heißt tmux ab 3.2 auf dem Host; `crates/mimir-core/tests/ssh.rs`)
- [ ] Schnittstelle für Geheimnisse mit den Quellen Schlüsselbund und Vault-Datei; Quelle je Profil (Nachtrag vom 19. Dezember 2026) (Stand 20. Dezember 2026: Vault-Datei als Quelle gebaut, `crates/mimir-core/tests/core_secrets.rs::a_secret_of_a_profile_is_kept_in_the_vault_and_only_while_it_is_open`. Offen: die Quelle Schlüsselbund und ein Test, dass die Quelle je Profil gewählt wird)
- [ ] Lokale Panes nach einem Neustart des Rechners: gemerkte Panes am alten Platz im alten Verzeichnis neu öffnen, deutlich als neu gekennzeichnet; Arbeitsverzeichnis je Pane verfolgen (lokal und über tmux) (offen: Verschwundene lokale Sitzungen werden ausgelassen statt neu geöffnet; `layout.json` merkt kein Verzeichnis)
- [ ] Keine verlorenen Sitzungen: Sitzungen ohne Pane je Host in der Sidebar, öffnen oder beenden; Rückfrage beim Schließen eines Panes mit laufendem Programm; Pane trennen (lokal und über SSH) (Stand 20. Dezember 2026: Sitzungen ohne Pane stehen in der Sidebar und lassen sich öffnen und beenden, `crates/mimir-ui/tests/sidebar.rs::sessions_without_a_pane_are_listed_under_their_host_after_its_panes`, `crates/mimir-ui/tests/workspace.rs::choosing_a_session_without_a_pane_opens_a_pane_for_it_once`, `crates/mimir-core/tests/ssh.rs::a_session_without_a_pane_gets_one_and_can_be_ended_by_its_name`. Am 21. Dezember 2026 gebaut: Rückfrage beim Schließen im Pane (im Zweifel wird gefragt) und "Pane trennen" samt Werkzeug `detach_pane`, `crates/mimir-ui/tests/terminal_close.rs`, `crates/mimir-core/tests/core_tmux.rs::detaching_a_pane_leaves_its_session_running_and_listed`, `crates/mimir-core/tests/ssh.rs::a_pane_on_a_host_that_is_let_go_leaves_its_session_running_and_remembered`. Offen: lokale Sitzungen ohne Pane stehen nicht in der Sidebar, und die eines Hosts nur, solange von ihm ein Pane offen ist)
- [x] tmux fehlt: erkennen, Paketbefehl anzeigen, nur nach Bestätigung ausführen (21. Dezember 2026: Die Shell eines Panes ohne Sitzung trägt eine zufällige Kennung in ihrer Umgebung, an der der Host sie findet; `crates/mimir-core/tests/ssh.rs::the_yes_types_exactly_the_offered_command_into_the_pane` (nicht mehr ausgelassen), `::the_yes_types_nothing_where_it_cannot_be_told_that_the_shell_waits` (zwei Prozesse mit der Kennung), `::the_shell_of_a_pane_without_a_session_is_found_by_its_mark_however_it_starts`, `crates/mimir-core/src/pane_mark.rs`. Nicht an einem echten Host ohne tmux im gebauten Programm angesehen)
- [x] Verlauf mit tmux nach dem Ergebnis von Probe 5 (abgehakt am 20. Dezember 2026 nach Prüfung von Code und Tests: `crates/mimir-core/tests/tmux.rs::detaching_leaves_the_program_running_and_a_second_spawn_goes_on_where_it_was`, `::the_history_limit_is_the_given_one`, `crates/mimir-term/tests/tmux_control.rs::reattach_gets_no_history_until_it_is_captured`. Offen bleibt der Verlauf nach einer Breitenänderung, Zeile in `docs/GO-ABGLEICH.md`)
- [x] Shell-Einstellungen ohne Dateien (bash) (abgehakt am 20. Dezember 2026: `crates/mimir-core/tests/ssh.rs::a_profile_with_own_settings_gets_them_without_a_file_on_the_host`, `::a_profile_with_a_clean_shell_reads_none_of_the_settings_on_the_host`. Am Pane ist noch nicht zu sehen, ob eigene Einstellungen gelten)
- [x] Bild aus der Zwischenablage auf den Host hochladen, Pfad einfügen, Fortschritt und Fehler sichtbar (abgehakt am 20. Dezember 2026: `crates/mimir-core/tests/ssh.rs::bytes_are_put_on_the_host_and_the_host_says_where_they_are`, `crates/mimir-ui/tests/workspace.rs::a_picture_in_the_clipboard_is_pasted_into_a_pane_on_a_host_as_a_file_there`, `::while_a_file_is_on_its_way_the_pane_says_so`, `::an_upload_that_fails_is_said_with_its_reason`)
- [x] Datei per Drag auf den Host hochladen, auch Screenshots und andere Bilder (Wunsch des Nutzers vom 19. Dezember 2026; geht ohne Zwischenablage) (abgehakt am 20. Dezember 2026: `crates/mimir-core/tests/ssh.rs::a_dropped_file_is_put_on_the_host_of_the_pane_and_its_path_typed_in`, `crates/mimir-ui/tests/workspace.rs::files_dropped_on_a_pane_on_a_host_are_put_on_that_host`. Nur mit GPUI-Ereignissen geprüft; ein echtes Ziehen aus einem Dateimanager im gebauten Programm steht aus)
- [x] OSC 52: Schreiben je Profil schaltbar (Standard aus), Lesen nie (21. Dezember 2026 von Ende zu Ende: `crates/mimir-core/tests/ssh.rs::a_host_whose_profile_allows_it_writes_to_the_clipboard`, `::a_host_whose_profile_does_not_allow_it_writes_nothing`, `crates/mimir-ui/tests/workspace.rs::a_host_whose_profile_allows_it_writes_to_the_clipboard_and_the_window_says_so`, `crates/mimir-term/tests/replies.rs::a_clipboard_read_is_never_answered`. Nicht geprüft: Panes in einer tmux-Sitzung)
- [ ] Secrets: Schlüsselbund, verschlüsselte Datei (Argon2id), FIDO2, Export und Import (Stand 20. Dezember 2026: verschlüsselte Datei mit Argon2id und FIDO2 gebaut, `crates/mimir-core/tests/secrets.rs::a_hardware_key_is_a_way_of_its_own_that_opens_the_vault_alone`, `crates/mimir-ui/tests/vault_page.rs`. Offen: Schlüsselbund, Export, Import)
- [x] Wiederverbinden nach Abbruch (abgehakt am 20. Dezember 2026 nach Prüfung: so, wie `docs/SPEC.md` es festlegt, mit Enter im stehengebliebenen Pane; `crates/mimir-ui/tests/workspace.rs::enter_in_a_pane_that_lost_its_session_takes_the_session_up_again`, `::a_lost_pane_of_this_machine_comes_back_to_its_session_too`, `::enter_in_a_pane_whose_first_connection_failed_takes_nothing_up`, `crates/mimir-core/tests/ssh.rs::a_session_on_the_host_outlives_the_connection_and_is_taken_up_again`. Ein Wiederverbinden von selbst, sobald der Host wieder erreichbar ist, gibt es nicht; die Spezifikation verlangt es nicht)

## Meilenstein 3: Agenten sehen

**Fertig, wenn:** Abnahmetests 3 und 6 bestehen und ein wartender Agent auf einem SSH-Host binnen 3 Sekunden in der Inbox erscheint.

**Wirklich offen (geprüft am 20. Dezember 2026 an Code und Tests):** OpenCode-Daten; MR- und Issue-Verweise im Pane und Panel; Lastanzeige im Pane-Kopf; die 3 Sekunden von Ende zu Ende über einen echten SSH-Host gemessen. (Werkzeug "Inbox lesen" gebaut am 21. Dezember 2026: `read_inbox`, `crates/mimir-ui/tests/workspace.rs::a_client_is_told_who_waits_in_the_order_of_the_inbox_and_nothing_more`.)

- [x] Erkennung von Claude Code und OpenCode im Pane, lokal und über SSH (über die Prozesse unter dem ersten Prozess des Panes; `crates/mimir-agents/tests/process.rs`, `crates/mimir-core/tests/agent.rs`, `tests/host.rs`, `tests/ssh.rs`; am gebauten Programm mit einem nachgestellten Claude Code lokal und über SSH gegen den Test-Host angesehen. OpenCode nur in den Tests. Seit 21. Dezember 2026 auch auf einem Host ohne tmux-Sitzung, über die Kennung der Shell: `crates/mimir-core/tests/hooks_ssh.rs::without_hooks_the_session_file_tells_of_a_pane_without_tmux`; im gebauten Programm ohne tmux nur mit Hooks angesehen, `e2e/ssh-hooks.sh`)
- [x] Sitzungsdateien von Claude Code lesen (lokal und über den Seitenkanal) (`crates/mimir-agents/tests/`, `crates/mimir-core/tests/agent.rs`, `tests/ssh.rs`; am gebauten Programm lokal und über SSH mit erfundenen Sitzungsdateien angesehen. Nicht gegen eine echte Sitzungsdatei geprüft: die des Nutzers fasst der Loop nicht an)
- [ ] OpenCode-Daten lokal; Weg über SSH klären (offener Punkt)
- [x] Zustand je Agent: arbeitet, wartet, fertig; laufender Tool-Aufruf mit Dauer (Stand 20. Dezember 2026: die drei Zustände sind gebaut, `crates/mimir-agents/tests/state.rs::an_agent_that_asks_the_user_through_its_tool_is_waiting`, `crates/mimir-ui/tests/workspace.rs::the_sidebar_says_which_agent_runs_in_a_pane_and_what_it_does_and_its_lamp_counts_who_waits`. Stand 21. Dezember 2026: der laufende Tool-Aufruf mit Dauer ist gebaut, `crates/mimir-agents/tests/state.rs::of_two_open_calls_the_newest_runs_until_it_has_its_result`, `crates/mimir-ui/tests/workspace.rs::the_sidebar_shows_the_tool_an_agent_runs_and_its_duration_moves_with_the_clock`; offen bleibt die wartende Freigabe, die erst mit den Hooks sichtbar wird)
- [ ] Sidebar nach Host und Git-Verzeichnis, Branch oder Worktree je Zeile (Stand 20. Dezember 2026: Gruppen nach Host und Verzeichnis, `crates/mimir-ui/tests/sidebar.rs::an_open_overview_lists_hosts_directories_and_agents_in_their_order`. Branch oder Worktree je Zeile gebaut am 21. Dezember 2026: `crates/mimir-ui/tests/workspace.rs::the_sidebar_shows_the_branch_or_worktree_of_a_pane_and_its_title_where_none_is_known`, `crates/mimir-core/tests/host.rs`, `crates/mimir-core/tests/ssh.rs::where_in_git_a_directory_on_the_host_is_is_asked_over_the_shared_connection`. Offen: Das Fenster legt die Panes noch nicht nach Verzeichnis in Gruppen, alle stehen unter einem leeren Verzeichnis ihres Hosts)
- [x] Agent-Panel: Antwort (formatiert, Codeblöcke mit Kopierknopf), Zustand (`crates/mimir-ui/tests/agent_panel.rs`, `tests/workspace.rs`; am gebauten Programm breit und schmal, Englisch und Deutsch, lokal und über SSH angesehen. Der Zustand steht in der Kopfzeile des Panels; der Reiter "Zustand" mit Titel, Token und Verweisen gehört zu den offenen Punkten darunter)
- [x] Links über Zeilenumbrüche hinweg (abgehakt am 20. Dezember 2026; die Zeile ist geteilt: `crates/mimir-term/tests/links.rs::an_address_the_terminal_broke_over_two_rows_is_one_address`, `crates/mimir-ui/tests/terminal_links.rs::ctrl_and_a_click_on_any_row_of_a_wrapped_address_chooses_the_whole_address`)
- [x] MR- und Issue-Verweise über das Git-Remote auflösen (Stand 20. Dezember 2026: Der Kern löst sie für KI-Werkzeuge auf, `crates/mimir-core/tests/forge.rs::the_address_of_every_kind_on_every_forge`. Gebaut am 21. Dezember 2026: `!243` und `#17` sind im Pane mit Strg und im Agent-Panel Links zur Adresse aus dem Remote, Regel in `docs/SPEC.md` unter "MR- und Issue-Verweise", Tests in `crates/mimir-term/tests/references.rs`, `crates/mimir-ui/tests/terminal_links.rs`, `tests/agent_panel.rs`, `tests/workspace.rs`. Offen: am gebauten Programm gegen einen echten GitLab-Host ansehen, Abnahmetest 6)
- [x] "Letzte Agenten-Antwort kopieren" aus der Sitzungsdatei (abgehakt am 20. Dezember 2026: `crates/mimir-ui/tests/agent_panel.rs::one_key_copies_the_last_answer_of_the_agent_as_text`; nur im Agent-Panel, nicht im Kontextmenü des Panes)
- [x] Inbox über alle Hosts (20. Dezember 2026: `crates/mimir-ui/tests/inbox.rs::an_agent_waiting_on_a_host_is_in_the_inbox_within_three_seconds`, `::the_lit_lamp_opens_the_inbox_with_the_keyboard_in_it`, `::a_click_on_an_entry_gives_its_pane_the_keyboard_and_shows_its_agent`, `::an_isolated_pane_shows_that_its_agent_waits_but_not_what_it_ran`. Die 3 Sekunden sind nur mit gefälschtem Kern geprüft, nicht von Ende zu Ende über einen echten SSH-Host; ein Werkzeug "Inbox lesen" fehlt noch)
- [x] Desktop-Meldung (nur Metadaten) (20. Dezember 2026: `crates/mimir-ui/tests/desktop_notice.rs::a_change_into_waiting_or_done_gets_a_notice`, `::the_pane_in_front_and_an_isolated_pane_get_none`, `crates/mimir-ui/tests/inbox.rs::a_notice_names_the_host_and_nothing_of_the_pane_or_the_directory`, `::the_active_pane_of_a_window_that_is_not_active_is_not_in_front`. In Tests geht keine Meldung hinaus; eine echte auf einem Desktop ist noch nicht angesehen)
- [ ] Kleine Lastanzeige im Pane-Kopf

## Meilenstein 4: Agenten kontrollieren

**Fertig, wenn:** ein unbekannter Befehl im Automodus auf die Antwort des Nutzers wartet und die Zeitleisten-Datei mit dem Format der Go-Version lesbar ist.

- [ ] Versuch aus Probe 6 am installierten Claude Code (`probe/hook-probe/`, braucht die Zustimmung des Nutzers); vorher gilt die Einmal-Freigabe nicht als wirksam
- [ ] `mimir-hook` und Installation der Hooks, lokal und auf SSH-Hosts, nur nach Erlaubnis (Stand 21. Dezember 2026: die beobachtenden Hooks sind gebaut, lokal über `mimir-hook` und die Seite Hooks, auf SSH-Hosts mit Plan und Ja des Nutzers und genau wieder entfernbar; `crates/mimir-core/tests/hooks.rs`, `tests/hooks_ssh.rs`, `tests/hooks_ssh_status.rs`, `e2e/ssh-hooks.sh` mit 108 von 108 Prüfungen unter X11 und Wayland. Offen: die Hooks der Einmal-Freigabe mit `onFailure: "block"`, ein Lauf gegen ein echtes Claude Code)
- [ ] Rückkanal über SSH: zurückgeleiteter Socket, Rückfall Postfach-Verzeichnis (Stand 21. Dezember 2026: zurückgeleiteter Socket gebaut, einer je Profil und Gerät, mit Zustand je Host im Fenster; kein Postfach-Verzeichnis: Rückfall sind die Sitzungsdateien, siehe `docs/BLOCKED.md`, "Hooks über SSH, Paket D")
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
