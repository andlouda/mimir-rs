# Abgleich: Funktionen der Go-Version und Stand im Neubau

Arbeitsliste für den Abgleich der Go-Version (v0.8.47) mit dem Neubau. Sie wird bei jedem Durchgang erneuert. Verbindlich bleiben `SPEC.md` (was gebaut wird) und `MILESTONES.md` (in welcher Reihenfolge); diese Liste zeigt nur, wo der Neubau gegenüber der Go-Version steht.

**Stand:** 21. Dezember 2026, nach Commit `95c7936`. Erstellt durch Lesen von Code, Tests und Dokumenten (`MILESTONES.md` mit den Absätzen "Wirklich offen" vom 20. Dezember, `SPEC.md`, `PROGRESS.md`, `BLOCKED.md`, `git log`); nichts davon wurde ausgeführt. Jeder genannte Test wurde im Quelltext nachgesehen, nicht laufen gelassen. Die Go-Version liegt nicht vor; was sie hatte, stammt aus `GO-REFERENCE.md` und den früheren Fassungen dieser Liste.

Begriffe: **gebaut** heißt Code und mindestens ein Test (Pfad `crates/…`, Schreibweise `Datei::Test`). **teilweise** nennt, was da ist und was fehlt. **fehlt** heißt weder Code noch Test. **bewusst weggelassen** nennt den Grund.

## Nächste Hauptfunktionen ohne Entscheidung des Nutzers

**Nachtrag am Abend des 21. Dezember 2026 (nach Commit `e70d5dc`):** Gebaut sind seitdem Nr. 2 (Rückfrage beim Schließen, "Pane trennen", lokale Sitzungen ohne Pane in der Sidebar), Nr. 5 (OSC 52 von Ende zu Ende), aus Nr. 7 der laufende Tool-Aufruf mit Dauer, Branch oder Worktree je Zeile und die MR- und Issue-Verweise im Pane und im Panel, Nr. 8 ohne den Paritätstest (`read_inbox`, `show_inbox`, `show_agent_panel`, `hide_agent_panel`, `set_text_size`, `detach_pane`, Namen in `list_panes`) und Nr. 10 (tmux-Installation tippt nach dem Ja). Die Tabellen unten sind noch auf dem Stand vom Morgen; Einzelheiten und Tests stehen in `PROGRESS.md`.

Offen, ohne dass der Nutzer etwas entscheiden muss und ohne echtes Konto (alles lässt sich gegen den Testserver auf `127.0.0.1`, mit temporärem `HOME` und Beispieldaten bauen und prüfen):

1. **Host-Schlüssel in Mimirs Worten** und Import von `known_hosts` der Go-Version (gehashte Einträge: entschieden am 19.12.2026, `BLOCKED.md`).
2. **Rückfrage beim Schließen** eines Panes mit laufendem Programm (der Kern kann schon sagen, ob die Shell am Prompt wartet) und **"Pane trennen"**.
3. **Lokale Panes nach einem Neustart des Rechners** am alten Platz im alten Verzeichnis; Arbeitsverzeichnis je Pane verfolgen; Sitzungsliste und Split-Geometrie als getrennte Einträge.
4. **Port-Weiterleitung** (lokal und entfernt) im Kern.
5. **OSC 52 je Profil** von Ende zu Ende (Gitter und Schalter sind da, der Kern wirft das Ereignis weg).
6. **Vault-Export und -Import** als portable verschlüsselte Datei.
7. **Agenten, Rest von Meilenstein 3:** laufender Tool-Aufruf mit Dauer; Branch oder Worktree je Zeile der Sidebar; Reiter "Zustand" im Agent-Panel (Titel, Token, Verweise); MR- und Issue-Verweise im Pane und im Panel anklickbar; Lastanzeige im Pane-Kopf; OpenCode-Daten lokal.
8. **Werkzeuge der Steuerschnittstelle**, die zu gebauten Funktionen fehlen: "Inbox lesen", Agent-Panel zeigen, Schriftgröße; dazu der Paritätstest "jede auslösbare Funktion hat ein Werkzeug oder steht auf der Ausnahmeliste".
9. **`mimir-hook` und die Regeldatei der Einmal-Freigabe**, Zeitleiste (Hook-Ereignisse, Telemetrie-Empfänger, `/proc`-Beobachtung, Schwärzung), Sitzungs-Browser und Kostenübersicht, alles mit temporärem `HOME`. Als wirksam gilt die Einmal-Freigabe erst nach dem Versuch aus Probe 6 (siehe unten).
10. **tmux-Installation ausführen** auf einem Host ohne Sitzung: Der Vorschlag (Kennung in der Umgebung der Shell) steht in `BLOCKED.md`, "tmux fehlt", Punkt 5; eine Entscheidung des Nutzers braucht er nicht.
11. **Kleinere SSH-Zeilen:** Fehlertexte mit Handlungsanweisung; zu Sitzungen ohne Pane Befehl, Verzeichnis und Alter; Anordnung und Namen auf dem Host (`@mimir-pane`); am Pane sichtbar, ob eigene Shell-Einstellungen gelten.
12. **Meilenstein 5 und 6:** Kern als eigener Prozess, eingebaute KI (gegen einen nachgebauten Endpunkt prüfbar), maskierte Brücke, Notizen, Ordner, Hintergrundbilder, verschlüsselter Mitschnitt, Selbst-Update.

## Wartet auf den Nutzer

- **Anmeldung mit gespeichertem Passwort** (Weg 2): `russh` wie festgelegt oder System-OpenSSH mit Passwort-Helfer (`mimir askpass`). Frage in `BLOCKED.md`, "Anmeldung mit gespeichertem Passwort"; Empfehlung dort: Passwort-Helfer. Davon hängt auch die Anmeldung am Jump Host mit abgelegtem Passwort ab.
- **Versuch aus Probe 6 mit seiner Claude-Anmeldung** ("Ausgeführt" oder "Agent darf", `BLOCKED.md`). Bis dahin gilt die Einmal-Freigabe nicht als wirksam; mit derselben Zustimmung ließe sich der Rest von Probe 5 klären.
- **Alles, was seine echte Claude-Anmeldung braucht:** Prüfung gegen eine echte Sitzungsdatei, Claude Code im angemeldeten Zustand im tmux-Steuermodus.
- **Hooks in seinem echten `~/.claude`** und auf seinen Hosts eintragen (nur nach Erlaubnis; die Loop-Grenze verbietet `~/.claude`).
- **System-Schlüsselbund als Quelle für Geheimnisse:** Die Loop-Grenze verbietet Schlüsselbunde; Bau und Versuch brauchen sein Ja.
- **Pane-Namen für KI-Clients** lesen und setzen (Frage in `BLOCKED.md`, "Schriftgröße, Links mit Ziel, Pane-Namen"); bis zur Antwort tut ein Client keins von beiden.
- **Hardware-Schlüssel:** PIN und Berührung (gebaut) oder Berührung allein oder PIN im Browser (Frage in `BLOCKED.md`). Gebaut bleibt die strengere Form.
- Außerhalb des Abgleichs: Remote für automatische Builds, Fehlerberichte (V3D, tmux).

## Hauptfunktionen der Go-Version

Zählung: 26 gebaut, 8 teilweise, 18 fehlen, 10 bewusst weggelassen (62 Zeilen). Funktionen, die nur der Neubau hat, stehen weiter unten und zählen hier nicht.

### Terminal und Copy/Paste

| Funktion der Go-Version | Stand | Nachweis, Fehlendes oder Grund |
| --- | --- | --- |
| Terminal mit Verlauf; Kopieren beim Markieren, Strg+Shift+C, Primary Selection; weiche Umbrüche als eine Zeile | gebaut | `mimir-term/tests/copy_rules.rs::acceptance_1_wrapped_command_line_copies_as_one_line`, `mimir-ui/tests/terminal_selection.rs::ctrl_shift_c_copies_the_selection_again`; Gesamt-App-Test `e2e/run.sh` |
| Einfügen geklammert, Steuerzeichen entfernt, Rückfrage vor mehrzeiligem Einfügen | gebaut | `mimir-term/tests/paste.rs::a_program_with_bracketed_paste_gets_the_text_in_brackets`, `mimir-core/tests/core.rs::pasted_lines_wait_for_a_yes_when_the_program_has_no_brackets` |
| Rechtsklick-Menü | teilweise | Da: Kopieren, Einfügen, "Als eine Zeile kopieren", "Ausgabe des letzten Befehls kopieren", Adresse kopieren, "Pane benennen" (`mimir-ui/tests/terminal_menu.rs::the_output_of_the_last_command_is_copied_from_the_menu`). Fehlt: "Alles auswählen", tmux-Puffer kopieren (beide nicht im Plan) |
| Bild aus der Zwischenablage auf den Host | gebaut | `mimir-core/tests/ssh.rs::bytes_are_put_on_the_host_and_the_host_says_where_they_are`, `mimir-ui/tests/workspace.rs::a_picture_in_the_clipboard_is_pasted_into_a_pane_on_a_host_as_a_file_there`. Anders: mit sichtbarem Fortschritt und Fehler |
| Gezogene Dateien | gebaut | `mimir-core/tests/ssh.rs::a_dropped_file_is_put_on_the_host_of_the_pane_and_its_path_typed_in`, `mimir-ui/tests/workspace.rs::files_dropped_on_a_pane_on_a_host_are_put_on_that_host`. Anders: Auf ein SSH-Pane gezogen wird hochgeladen statt nur der lokale Pfad getippt. Echtes Ziehen aus einem Dateimanager im gebauten Programm steht aus |
| OSC 52 nur schreibend | teilweise | Das Gitter schreibt nur auf Wunsch und liest nie (`mimir-term/tests/replies.rs::a_clipboard_write_is_ignored_by_default`, `::a_clipboard_read_is_never_answered`), das Profil hat den Schalter. Fehlt: Der Kern wirft das Ereignis weg; kein Test von Ende zu Ende |
| Links im Terminal öffnen | gebaut | `mimir-ui/tests/terminal_links.rs::ctrl_and_a_click_on_any_row_of_a_wrapped_address_chooses_the_whole_address`; Links mit eigenem Ziel (OSC 8) seit 20.12.2026: `::ctrl_and_a_click_on_linked_words_chooses_their_target`, `::the_line_warns_when_the_words_name_another_address` |
| MR- und Issue-Verweise | teilweise | Der Kern bildet die Adresse aus dem Git-Remote, für KI-Clients mit `open_reference` (`mimir-core/tests/forge.rs::the_address_of_every_kind_on_every_forge`, `mimir-core/tests/open_links.rs::a_merge_request_is_opened_from_the_remote_of_the_pane_without_a_question`). Fehlt: `!243` und `#17` im Pane und im Agent-Panel erkennen und anklickbar machen |
| Suche im Verlauf | gebaut | `mimir-term/tests/search.rs::a_match_runs_across_a_soft_wrap`, `mimir-ui/tests/terminal_search.rs::the_search_key_opens_a_field_that_takes_the_keys` |
| Maus an Programme, die sie verlangen; Shift+Ziehen markiert | gebaut | `mimir-ui/tests/terminal_mouse.rs::a_click_reaches_the_program_in_sgr_and_selects_nothing`, `::shift_and_a_drag_selects_and_reports_nothing`, `mimir-core/tests/mouse_input.rs::a_click_reaches_a_program_in_a_tmux_session_unchanged`. Nicht mit echtem vim oder Claude Code angesehen |
| Schriftgröße ändern | gebaut | Anders: fünf Stufen (12 bis 20, Vorgabe 14) auf der Seite Einstellungen, gilt für die ganze Oberfläche; keine Tasten Strg+Plus/Minus/Null und kein Strg+Mausrad (Go: frei von 8 bis 28). `mimir-ui/tests/text_size.rs::a_click_on_a_step_applies_it_at_once_and_writes_the_settings_file`, `::every_step_lays_the_window_out_without_overlap`, `mimir-ui/tests/startup.rs::the_text_size_comes_in_five_steps_and_fourteen_is_the_default`. Werkzeug der Steuerschnittstelle fehlt |

### Fenster

| Funktion der Go-Version | Stand | Nachweis, Fehlendes oder Grund |
| --- | --- | --- |
| Splits, Teilen, Schließen, Ziehen, Fokus | gebaut | `mimir-ui/tests/split_tree.rs::a_pane_can_be_moved_to_the_side_of_another`, `mimir-ui/tests/workspace.rs::a_divider_between_stacked_panes_moves_up_and_down` |
| Minimieren und Zurückholen | gebaut | `mimir-ui/tests/workspace.rs::a_minimised_pane_leaves_the_arrangement_and_its_program_runs_on`. Anders: an den alten Platz |
| Terminal umbenennen, Name bleibt erhalten | gebaut | Strg+Shift+R oder Kontextmenü; der Name gehört zur Sitzung (Eintrag `pane_name`). `mimir-ui/tests/workspace.rs::the_rename_key_opens_a_field_in_the_header_and_enter_keeps_the_name`, `::a_name_comes_back_with_its_session_after_a_restart`, `mimir-ui/tests/terminal_menu.rs::the_menu_asks_the_owner_to_name_the_pane` |
| Sidebar mit Panes, Ziffern zum Springen | gebaut | `mimir-ui/tests/sidebar.rs::a_pane_with_a_digit_shows_it_at_the_start_of_its_line`, `mimir-ui/tests/workspace.rs::the_digit_behind_a_shifted_key_depends_on_the_keyboard_layout`. Anders: Breite ziehbar, ausblendbar |
| Ordner in der Sidebar | fehlt | Meilenstein 6 |
| Hintergrundbilder | fehlt | Meilenstein 6 |
| Deutsch und Englisch, Sprachwahl in der App | teilweise | Beide Sprachen da, gewählt über die Umgebung (`mimir-ui/tests/locales.rs::the_language_follows_the_environment`, `::german_and_english_have_the_same_keys_and_placeholders`). Fehlt: Wahl in der App |
| Einstellungsseite | gebaut | Als ganze Seite mit Tastenliste, Orten der Dateien und Schriftgröße: `mimir-ui/tests/settings_page.rs::the_page_has_a_row_for_every_shortcut_in_the_order_of_the_list`, `::the_page_lists_every_place_where_mimir_keeps_something` |

### Persistenz

| Funktion der Go-Version | Stand | Nachweis, Fehlendes oder Grund |
| --- | --- | --- |
| Lokale Sitzungen überstehen das Beenden von Mimir, Anordnung kommt zurück | gebaut | `mimir-core/tests/tmux.rs::detaching_leaves_the_program_running_and_a_second_spawn_goes_on_where_it_was`, `mimir-ui/tests/workspace.rs::a_saved_layout_puts_the_sessions_back_where_they_were`, `::a_lost_pane_of_this_machine_comes_back_to_its_session_too` |
| Lokale Panes nach einem Neustart des Rechners, Arbeitsverzeichnis je Pane | fehlt | Verschwundene lokale Sitzungen werden ausgelassen statt neu geöffnet; `layout.json` merkt kein Verzeichnis |

### SSH (Zusammenfassung; Einzelheiten in der vollständigen Liste)

| Funktion der Go-Version | Stand | Nachweis, Fehlendes oder Grund |
| --- | --- | --- |
| SSH-Profile anlegen, bearbeiten, löschen | gebaut | Als ganze Seite: `mimir-core/tests/core_profiles.rs`, `mimir-ui/tests/ssh_page.rs`, `mimir-ui/tests/workspace.rs::connect_opens_a_pane_on_the_host_of_the_profile` |
| Übernahme von `ssh_profiles.json` und `known_hosts` | teilweise | Profile: `mimir-core/tests/core_profiles.rs::the_profiles_of_the_go_version_are_taken_over_once`, `mimir-ui/tests/workspace.rs::asking_for_the_profiles_of_the_old_mimir_takes_them_over_and_says_how_many`. Fehlt: `known_hosts` |
| Verbinden mit Schlüssel, Agent oder Hardware-Schlüssel | gebaut | System-OpenSSH im PTY mit geteilter Verbindung: `mimir-core/tests/ssh.rs::one_login_makes_a_connection_that_everything_else_shares`, `::the_core_opens_panes_on_the_host_of_a_profile_over_one_connection` |
| Anmeldung mit gespeichertem Passwort | fehlt | Wartet auf den Nutzer (`BLOCKED.md`). Das Passwort lässt sich im Tresor ablegen (`mimir-ui/tests/workspace.rs::a_password_typed_for_a_profile_goes_into_the_open_vault`), benutzt wird es noch nicht |
| Jump Host | gebaut | `mimir-core/tests/ssh.rs::a_profile_with_a_jump_host_reaches_its_host_through_it`, `::the_jump_host_and_the_target_are_asked_about_separately` |
| Host-Schlüssel bestätigen | teilweise | `ssh` fragt im Pane, ein geänderter Schlüssel stoppt (`mimir-core/tests/ssh.rs::an_unknown_host_is_asked_about_in_the_terminal_and_nowhere_else`, `::a_host_key_that_changed_stops_the_connection`). Fehlt: eigene Worte, Fingerabdruck und Wahl bei abweichendem Schlüssel |
| Wiederverbinden nach Abbruch | gebaut | Mit Enter im stehengebliebenen Pane: `mimir-ui/tests/workspace.rs::enter_in_a_pane_that_lost_its_session_takes_the_session_up_again`, `mimir-core/tests/ssh.rs::a_session_on_the_host_outlives_the_connection_and_is_taken_up_again` |
| tmux auf dem Host, Sitzungen ohne Pane | gebaut | `mimir-core/tests/ssh.rs::a_session_without_a_pane_gets_one_and_can_be_ended_by_its_name`, `mimir-ui/tests/sidebar.rs::sessions_without_a_pane_are_listed_under_their_host_after_its_panes`. Einzelnes offen, siehe Liste |
| Anordnung auf dem Host ablegen (`@mimir-pane`) | fehlt | Das Profilfeld "Anordnung auf dem Host merken" wird gespeichert und übernommen, aber nicht benutzt |
| Shell-Start je Profil | gebaut | Anders: ohne Datei auf dem Host. `mimir-core/tests/ssh.rs::a_profile_with_own_settings_gets_them_without_a_file_on_the_host`, `::a_profile_with_a_clean_shell_reads_none_of_the_settings_on_the_host` |
| Secrets-Vault (Argon2id, Schlüssel-Slots, FIDO2) | gebaut | Seite "Tresor", mehrere Zugänge, Hardware-Schlüssel mit PIN und Berührung: `mimir-core/tests/secrets.rs::a_hardware_key_is_a_way_of_its_own_that_opens_the_vault_alone`, `mimir-core/tests/core_secrets.rs::a_secret_of_a_profile_is_kept_in_the_vault_and_only_while_it_is_open`, `mimir-ui/tests/workspace.rs::the_page_vault_is_told_the_ways_into_the_vault_and_what_the_key_says`. Nicht an einem echten Schlüssel durch Tests geprüft |
| System-Schlüsselbund als Quelle | fehlt | Wartet auf den Nutzer (Loop-Grenze "keine Schlüsselbunde") |
| Vault-Export und -Import (ADR-0012) | fehlt | Steht in `SPEC.md`, "Secrets" |
| Verschlüsselte Datei der Go-Version übernehmen | bewusst weggelassen | `SPEC.md`, "Secrets": Passwörter werden einmal neu eingegeben |
| SFTP-Dateibrowser | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen"; Entscheidung des Nutzers vom 19.12.2026 |

### Agenten

| Funktion der Go-Version | Stand | Nachweis, Fehlendes oder Grund |
| --- | --- | --- |
| Erkennung von Claude Code und OpenCode im Pane | gebaut | `mimir-agents/tests/process.rs::the_agent_is_looked_for_below_the_first_process_of_the_pane_and_nowhere_else`, `mimir-agents/tests/registry.rs::the_programs_of_claude_code_and_of_opencode_are_agents`, über SSH `mimir-core/tests/agent_ssh.rs::an_agent_in_a_pane_on_a_host_is_found_over_the_connection_of_the_pane`. Nicht auf einem Host ohne tmux-Sitzung |
| Sitzungsdateien von Claude Code lesen | gebaut | `mimir-agents/tests/files.rs::the_session_changed_last_in_the_directory_of_a_project_is_read`, `mimir-agents/tests/claude.rs::the_current_session_is_the_file_that_was_changed_last`, `mimir-core/tests/agent.rs::the_agent_of_a_pane_is_reported_with_what_its_session_says`. Nicht gegen eine echte Sitzungsdatei geprüft. Aus Go noch nicht: Titel, Kosten, berührte Dateien, Aufgabenliste, zwei Sitzungen im selben Verzeichnis unterscheiden |
| OpenCode-Daten (SQLite) | fehlt | Lokal offen, über SSH offener Punkt der Spezifikation |
| Zustand je Agent, laufendes Tool mit Dauer | teilweise | Arbeitet, wartet, fertig: `mimir-agents/tests/state.rs::an_agent_that_asks_the_user_through_its_tool_is_waiting`. Fehlt: laufender Tool-Aufruf mit Dauer (die Sidebar könnte ihn zeigen, bekommt ihn nie) |
| Agenten-Liste in der Sidebar nach Host und Git-Verzeichnis | teilweise | Gruppen und Zustand je Zeile, Lampe zählt die Wartenden: `mimir-ui/tests/sidebar.rs::an_open_overview_lists_hosts_directories_and_agents_in_their_order`, `mimir-ui/tests/workspace.rs::the_sidebar_says_which_agent_runs_in_a_pane_and_what_it_does_and_its_lamp_counts_who_waits`. Fehlt: Branch oder Worktree je Zeile, Sortierung nach Dringlichkeit, Erlauben und Ablehnen in der Zeile (mit den Hooks) |
| Agent-Panel, Antwort | gebaut | Formatiert, Codeblöcke mit Kopieraktion, Links mit Ziel, folgt dem aktiven Pane: `mimir-ui/tests/agent_panel.rs::the_copy_action_puts_exactly_the_code_on_the_clipboard`, `::a_link_shows_where_it_really_leads_before_it_is_opened`, `mimir-ui/tests/workspace.rs::the_panel_shows_the_agent_of_the_active_pane_and_is_sent_only_what_is_new` |
| Agent-Panel, weitere Reiter (Zustand, Dateien mit Git-Status, Befehle, Prozesse; Panel an ein Pane heften) | fehlt | "Zustand" steht in `SPEC.md` und ist offen; Dateien und Befehle sind nicht im Plan; der Prozess-Reiter in voller Breite entfällt (`SPEC.md`, "Umfang") |
| Letzte Agenten-Antwort kopieren | gebaut | `mimir-ui/tests/agent_panel.rs::one_key_copies_the_last_answer_of_the_agent_as_text`. Nur im Panel, nicht im Kontextmenü des Panes |
| Desktop-Meldung | gebaut | Nur Metadaten, nicht für das vordere und nicht für isolierte Panes: `mimir-ui/tests/desktop_notice.rs::a_change_into_waiting_or_done_gets_a_notice`, `::the_pane_in_front_and_an_isolated_pane_get_none`. Eine echte Meldung auf einem Desktop ist nicht angesehen |
| Hooks, Freigabe-Meldungen, Postfach-Verzeichnis | fehlt | `mimir-hook` ist leer; Bau ohne Entscheidung möglich, Wirksamkeit und Eintrag beim Nutzer warten auf ihn |
| Zeitleiste mit Telemetrie, Prozessbeobachtung und Schwärzung | fehlt | Meilenstein 4 |
| Beendete Sitzungen auflisten (Sitzungs-Browser) | fehlt | Meilenstein 4 |
| Token und Kosten | fehlt | Meilenstein 4 |
| Lastanzeige | fehlt | Meilenstein 3 |
| Notizen je Sitzung, "An Agent senden" | fehlt | Meilenstein 5 |
| Projekte und Tasks (Agenten-Arbeitsbereich) | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen" |
| Codex, Gemini, Aider, Hermes | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen" |

### KI und Sonstiges

| Funktion der Go-Version | Stand | Nachweis, Fehlendes oder Grund |
| --- | --- | --- |
| Eingebaute KI mit Anbietern und Verbindungstest | fehlt | Meilenstein 5. KI-Clients von außen (MCP) gibt es schon, siehe "Neu im Neubau" |
| Maskierung von Bezeichnern, Erkennung von IPs und Hostnamen | fehlt | Meilenstein 5 (maskierte Brücke); das DLP-Gateway ist "Später" |
| Selbst-Update | fehlt | Meilenstein 6 |
| Befehlsvorlagen, Workflows, Playbooks, Funktionskatalog | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen" |
| Befehlshistorie | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen" |
| .env-Betrachter | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen" |
| Aufnahme und GIF | bewusst weggelassen | `CLAUDE.md`: "Später" |
| Windows, macOS, WSL | bewusst weggelassen | `CLAUDE.md`, "Nicht bauen" |
| tmux-Modus "classic" | bewusst weggelassen | Probe 5: Steuermodus ohne Rückfall (`MILESTONES.md`, Meilenstein 0) |

## Im Plan, noch nicht gebaut

Nach Meilensteinen, geprüft gegen die Absätze "Wirklich offen" in `MILESTONES.md` und gegen Code und Tests vom 21. Dezember 2026.

Meilenstein 1:

- Nachweis der Eingabeverzögerung unter voller Last mit tmux (`e2e/latency.sh`).
- Paritätstest "jede auslösbare Funktion hat ein Werkzeug" samt Ausnahmeliste. Heute prüft `mimir-core/tests/mcp.rs::the_tools_listed_are_exactly_those_of_the_control_interface` nur, dass MCP und Steuerschnittstelle dieselben Werkzeuge haben.
- Test, dass kein Terminal-Inhalt in Dateien und Meldungen steht, und dass die Liste der Orte auf der Einstellungsseite vollständig ist.
- Lokale Sitzungen und Split-Geometrie als getrennte Einträge (heute gemeinsam in `layout.json`); Einstellungen sind noch keine Einträge.

Meilenstein 2, SSH:

- Import von `known_hosts`; Host-Schlüssel in Mimirs Worten.
- Weg 2 (wartet auf den Nutzer).
- Lokale und entfernte Port-Weiterleitung (weder Code noch Test).
- System-Schlüsselbund als Quelle (wartet auf den Nutzer); Wahl der Quelle je Profil mit Test; Vault-Export und -Import.
- Lokale Panes nach einem Neustart des Rechners; Arbeitsverzeichnis je Pane.
- Rückfrage beim Schließen; "Pane trennen".
- tmux-Installation ausführen: Erkennen, Anzeigen und Kopieren sind gebaut (`mimir-core/tests/tmux_offer.rs`, `mimir-ui/tests/workspace.rs::copying_puts_exactly_the_offered_command_on_the_clipboard_and_sends_nothing`); das Tippen lehnt der Kern ab, wo der Host nicht sagen kann, dass die Shell wartet (`mimir-core/tests/ssh.rs::the_yes_types_nothing_where_it_cannot_be_told_that_the_shell_waits`). Der Zieltest `::the_yes_types_exactly_the_offered_command_into_the_pane` steht mit `#[ignore]`.
- OSC 52 von Ende zu Ende.
- Abnahmetests 1 bis 5 über SSH im Gesamt-App-Test.
- Die offenen Zeilen der vollständigen SSH-Liste unten.

Meilenstein 3, Agenten sehen:

- OpenCode-Daten.
- Laufender Tool-Aufruf mit Dauer; Branch oder Worktree je Zeile der Sidebar.
- MR- und Issue-Verweise im Pane und im Panel.
- Lastanzeige im Pane-Kopf.
- Reiter "Zustand" im Agent-Panel.
- Die 3 Sekunden bis zur Inbox von Ende zu Ende über einen SSH-Host gemessen (heute nur mit gefälschtem Kern, `mimir-ui/tests/inbox.rs::an_agent_waiting_on_a_host_is_in_the_inbox_within_three_seconds`).
- Werkzeug "Inbox lesen" (und "Inbox zeigen", `BLOCKED.md`, "Inbox und Desktop-Meldung", Punkt 7).

Meilenstein 4, Agenten kontrollieren (nichts davon begonnen; `mimir-hook` ist leer):

- Versuch aus Probe 6 (wartet auf den Nutzer); `mimir-hook` und Installation der Hooks; Rückkanal über SSH; Einmal-Freigabe mit Regeldatei je Host und Inbox-Eintrag mit vier Antworten; Zeitleiste; Zeitleisten-Reiter; Sitzungs-Browser; Token- und Kostenübersicht.

Meilenstein 5 und 6:

- Kern als eigener Prozess; eingebaute KI mit Anbietern; maskierte Brücke; Notizen-Panel.
- Ordner, Hintergrundbilder, Sprachwahl in der App, verschlüsselter Mitschnitt, Port-Weiterleitung in der Oberfläche, Selbst-Update, Release-Builds.
- Schon vorgezogen und gebaut: Steuerschnittstelle mit Stufen, isolierte Panes, Audit-Log und Seite "Protokoll" (siehe "Neu im Neubau").

## SSH: vollständige Liste

Inventur vom 19. Dezember 2026: alle SSH-Funktionen von v0.8.47, aus dem Code der Go-Version gelesen (Felder, Abläufe, Dateiformate, Tests). Der Nutzer will sie vollständig wieder haben. Die Zeilen sind die Arbeitsliste für Meilenstein 2: `[ ]` offen, `[x]` gebaut und geprüft. "Anders" heißt: gleiche Wirkung auf dem Weg der Spezifikation. Erneuert am 21. Dezember 2026.

Entscheidungen des Nutzers vom 19. Dezember 2026: Der SFTP-Dateibrowser bleibt weg. Shell-Einstellungen kommen ohne Datei auf den Host. Screenshots und andere Bilder per Einfügen und per Ziehen auf ein SSH-Pane sind wichtig; in der Go-Version ging das über SSH nicht verlässlich.

Profile (Daten):

- [x] Felder: Name, Host, Port (Vorgabe 22, erlaubt 1 bis 65535), Benutzer, Anmeldeart (Passwort, Schlüssel, Agent oder Hardware-Schlüssel), Schlüsselpfad (mit `~`), tmux verwenden (Vorgabe ja), Agenten-Host, Anordnung auf dem Host merken, Shell-Start. (`crates/mimir-core/tests/ssh_profile.rs::every_port_from_1_to_65535_passes`, `crates/mimir-proto/tests/ssh_wire.rs`)
- [x] Jump Host, ein Sprung: Host, Port, Benutzer, eigene Anmeldeart, eigener Schlüsselpfad. Verbunden wird über ein eigenes `ssh` zum Jump Host (`crates/mimir-core/tests/ssh.rs::a_profile_with_a_jump_host_reaches_its_host_through_it`); die Anmeldung am Jump Host mit einem abgelegten Passwort hängt wie beim Ziel an der offenen Frage in `docs/BLOCKED.md`, bis dahin fragt `ssh` im Pane.
- [x] Prüfung: Host und Benutzer Pflicht; Jump Host Pflicht, wenn eingeschaltet; Längen (Name 200, Host 253, Benutzer 128, Pfad 1024); keine NUL-Zeichen; Leerzeichen am Rand fallen weg; unbekannte Anmeldeart wird nicht still zu "Passwort", sondern abgelehnt (anders als in der Go-Version, die sicherere Wahl). (`crates/mimir-core/tests/ssh_profile.rs::everything_that_is_wrong_is_reported_at_once_in_the_order_of_the_fields`, `::an_unknown_way_to_log_in_is_skipped_and_never_becomes_a_login_with_a_password`)
- [x] Speicherung als einzelne Einträge (ein Profil je Datei, zufällige ID, Änderungszeit, Gerät, Löschvermerk). Geheimnisse stehen nie im Profil; das Profil nennt die Quelle seines Geheimnisses. (`crates/mimir-core/tests/store.rs::an_entry_is_one_file_with_exactly_the_five_fields`, `crates/mimir-core/tests/core_profiles.rs`)
- [x] Löschen eines Profils löscht seine Geheimnisse (Profil und Jump Host). (`crates/mimir-core/tests/core_secrets.rs::a_secret_belongs_to_a_profile_that_is_there_and_goes_with_it`)
- [ ] Einmaliger Import von `ssh_profiles.json` (JSON-Liste mit den Schlüsseln `id`, `name`, `host`, `port`, `username`, `authMethod`, `keyPath`, `jumpHostEnabled`, `jumpHost`, `jumpPort`, `jumpUsername`, `jumpAuthMethod`, `jumpKeyPath`, `useTmux`, `agentHost`, `layoutOnHost`, `rcMode`, `rcSnippet`) und von `known_hosts` der Go-Version. Stand: Die Profile werden auf der Seite SSH übernommen ("Aus dem alten Mimir übernehmen"), die Datei bleibt unverändert, kein übernommenes Profil darf in die Zwischenablage schreiben (`crates/mimir-core/tests/core_profiles.rs::the_profiles_of_the_go_version_are_taken_over_once`, `crates/mimir-core/tests/ssh_profile.rs::no_imported_profile_lets_the_host_write_to_the_clipboard`, `crates/mimir-ui/tests/ssh_page.rs::the_profiles_of_the_old_mimir_can_be_asked_for_from_the_empty_list`). Offen: `known_hosts` der Go-Version.

Seite "SSH" (Eintrag in der Sidebar über "KI"):

- [x] Liste der Profile: Name, `benutzer@host:port`, bei Jump Host "über …"; Verbinden, Bearbeiten, Löschen (mit Rückfrage; die Go-Version löschte ohne), Neues Profil; Text für die leere Liste. Als Tabelle mit Anmeldeart und Sitzung. (`crates/mimir-ui/tests/ssh_page.rs`, `crates/mimir-ui/tests/workspace.rs::connect_opens_a_pane_on_the_host_of_the_profile`)
- [x] Editor als ganze Seite, Felder in der Reihenfolge der Go-Version: Name, Host, Port, Benutzer, Anmeldeart, dann je nach Art Passwort oder Hinweis zum Agenten oder Schlüsselpfad mit Auswahl und Passphrase; Jump Host mit seinen Feldern; tmux, Agenten-Host, Anordnung auf dem Host (nur mit tmux); Shell-Start; Speichern und Abbrechen. Ein getipptes Passwort oder eine Passphrase geht in den offenen Tresor; ist er zu, wird das Profil gespeichert, das Getippte verworfen, und das Fenster sagt es (`crates/mimir-ui/tests/workspace.rs::a_password_typed_for_a_profile_goes_into_the_open_vault`, `::with_the_vault_closed_a_typed_password_is_not_kept_and_the_window_says_so`). Zum Anmelden benutzt wird es erst mit Weg 2.
- [x] Schlüssel auswählen: private Schlüssel aus `~/.ssh` auflisten (ohne `.pub`, `known_hosts`, `config`, `authorized_keys`), mit Art (ed25519, ecdsa, rsa); der Pfad lässt sich auch eintippen.
- [x] Ein Geheimnis wird nur gespeichert, wenn das Feld gefüllt ist; ein gespeichertes lässt sich ausdrücklich löschen (fehlte in der Go-Version). (`crates/mimir-ui/tests/workspace.rs::a_profile_saved_without_a_typed_secret_asks_the_vault_for_nothing`, `::a_kept_secret_is_named_at_its_profile_and_forgotten_when_the_user_says_so`)
- [x] Das Geheimnis hängt an der ID des gespeicherten Profils (die Go-Version suchte das neue Profil über Name und Host und konnte das Passwort beim falschen ablegen). (`crates/mimir-ui/tests/workspace.rs`)
- [x] Hinweis, wenn Geheimnisse in der verschlüsselten Datei statt im Schlüsselbund liegen. (`crates/mimir-ui/tests/workspace.rs`)
- [x] Sidebar: Profile ohne offenes Pane stehen nach den Hosts, ein Klick oder Enter verbindet; Zahl der Sitzungen ohne Pane je Host. (`crates/mimir-ui/tests/sidebar.rs::profiles_without_a_pane_are_listed_after_the_hosts_in_the_order_given`, `crates/mimir-ui/tests/workspace.rs::the_sidebar_lists_the_profiles_without_a_pane_and_choosing_one_connects`) Offen bleibt: Sitzungen ohne Pane eines Hosts, zu dem gerade kein Pane offen ist, sieht man erst nach dem Verbinden.
- [ ] Neu gegenüber der Go-Version: Verbindung testen, Profil duplizieren. (Weder Code noch Test.)

Verbinden:

- [ ] Weg 1, System-OpenSSH im PTY (Schlüssel, Agent, Hardware-Schlüssel, `~/.ssh/config`); Passphrase und Host-Schlüssel fragt `ssh` im Pane ab. Weg 2, eingebaute Bibliothek, für Profile mit gespeichertem Passwort. Stand: Weg 1 ist gebaut und geprüft (`crates/mimir-core/tests/ssh.rs::one_login_makes_a_connection_that_everything_else_shares`); Weg 2 wartet auf die Entscheidung des Nutzers (`docs/BLOCKED.md`).
- [x] Zeitgrenzen wie in der Go-Version: Verbindungsaufbau 10 s, Lebenszeichen alle 15 s (minimiert alle 30 s), ohne Antwort nach 10 s gilt die Verbindung als abgebrochen. Im Neubau über `ssh` selbst: `ConnectTimeout=10`, `ServerAliveInterval=15`, `ServerAliveCountMax=2`, also Abbruch nach 30 s ohne Antwort (die Go-Version: 10 s); für minimierte Panes gilt dasselbe wie für sichtbare. (Befehlszeile geprüft im Test in `crates/mimir-core/src/ssh.rs`)
- [x] Terminal `xterm-256color`; Anmeldung und tmux-Erkennung über eine Verbindung. Anders als in der Go-Version meldet sich Mimir je Host einmal an und alle Panes teilen die Verbindung; ab dem neunten Pane kommt eine weitere Verbindung dazu, weil ein SSH-Server nur zehn Sitzungen je Verbindung erlaubt (Probe 11, `crates/mimir-core/tests/ssh.rs::a_host_carries_more_panes_than_its_server_allows_sessions_on_one_connection`). Agent-Weiterleitung und Kompression schaltet Mimir nicht eigens ab; es gilt, was `ssh` und die Konfiguration des Nutzers sagen (anders, bewusst).
- [x] Ein geteiltes SSH-Pane öffnet ein weiteres Pane desselben Profils mit eigener Sitzung. Anders als in der Go-Version ohne neue Anmeldung: Die Verbindung wird geteilt. (`crates/mimir-core/tests/ssh.rs::the_core_opens_panes_on_the_host_of_a_profile_over_one_connection`)
- [ ] Fehlertexte, die sagen, was zu tun ist: Anmeldung abgelehnt, Host nicht erreichbar, Schlüsseldatei nicht lesbar, Hardware-Schlüssel braucht den Agenten, kein Agent erreichbar, Agent ohne Schlüssel. Ohne doppelte Vorsätze wie in der Go-Version. Stand: Das Pane bleibt stehen und zeigt die Worte von `ssh` (`crates/mimir-core/tests/ssh.rs::a_key_the_host_does_not_know_ends_the_connecting_with_ssh_s_words`); eigene Texte gibt es nicht.
- [x] Grenze gegen Massenstarts (Go: 40 Verbindungen in 10 s). Anders gelöst, keine Zählgrenze: Panes eines Hosts gehen einzeln nacheinander auf ihren Weg und teilen Verbindungen (höchstens eine neue Anmeldung je acht Panes, Probe 11; `crates/mimir-core/tests/ssh.rs::panes_that_are_opened_at_the_same_moment_share_connections_too`). Eine Grenze über alle Hosts gibt es nicht.

Host-Schlüssel (Weg 2):

- [ ] Eigene `known_hosts` im OpenSSH-Format (`host` oder `[host]:port`), atomar geschrieben; Ergebnis bekannt, unbekannt oder abweichend; im Zweifel ablehnen. Aus der Praxis (20. Dezember 2026, Test-Host des Nutzers): Steht für Host und Port schon ein anderer Schlüssel in der Liste, zeigt das Pane heute nur die rohe Warnung von `ssh` ("REMOTE HOST IDENTIFICATION HAS CHANGED"). Mimir soll in eigenen Worten sagen, was los ist (der Schlüssel des Hosts ist ein anderer als der gemerkte), den Fingerabdruck zeigen und die Wahl lassen; ablehnen bleibt die Vorgabe. Stand: ablehnen geht (`crates/mimir-core/tests/ssh.rs::a_host_key_that_changed_stops_the_connection`), eigene Worte und Wahl fehlen.
- [ ] Bestätigung im Pane der Verbindung: Host, Schlüsselart, Fingerabdruck (SHA256); "Vertrauen und verbinden" oder "Ablehnen"; bei abweichendem Schlüssel eine deutliche Warnung und kein Annehmen mit einem Tastendruck. Stand: Die Frage stellt `ssh` im Pane (`::an_unknown_host_is_asked_about_in_the_terminal_and_nowhere_else`).
- [x] Jump Host und Ziel werden getrennt geprüft: jeder mit seinem Host-Schlüssel, jeder im Pane gefragt; ein Ja für den Jump Host ist kein Ja für das Ziel. (`crates/mimir-core/tests/ssh.rs::the_jump_host_and_the_target_are_asked_about_separately`)

Geheimnisse:

- [ ] Kennungen je Profil und je Jump Host; Quelle System-Schlüsselbund, sonst verschlüsselte Datei (Argon2id, AES-GCM, je Eintrag an seine Kennung gebunden, FIDO2-Slot); gesperrt heißt: kein Zugriff, klare Meldung. Stand: Die verschlüsselte Datei ist gebaut, mit mehreren Zugängen (Master-Passwort, Hardware-Schlüssel mit PIN und Berührung; nie an einem einzigen Schlüssel allein) (`crates/mimir-core/tests/secrets.rs::a_hardware_key_is_a_way_of_its_own_that_opens_the_vault_alone`, `crates/mimir-core/tests/core_secrets.rs::a_secret_of_a_profile_is_kept_in_the_vault_and_only_while_it_is_open`, `crates/mimir-core/tests/hardware_key.rs`). Offen: Schlüsselbund (wartet auf den Nutzer) und ein Test, dass die Quelle je Profil gewählt wird.
- [x] Einrichten und Entsperren als Seite (Seite "Tresor", Strg+Shift+K); Hauptpasswort mindestens 12 Zeichen; Zugänge hinzufügen und entfernen; Tresor löschen nur mit Beweis und Namen. (`crates/mimir-ui/tests/vault_page.rs`, `crates/mimir-ui/tests/workspace.rs::the_key_for_the_vault_opens_it_and_escape_goes_back_to_the_pane`, `::the_vault_is_deleted_only_with_a_proof_and_its_name`)
- entfällt: Import der verschlüsselten Datei der Go-Version (Format 2). Laut `docs/SPEC.md`, "Secrets", nicht vorgesehen: Passwörter werden einmal neu eingegeben.

Abbruch und Wiederverbinden:

- [x] Bricht die Verbindung ab, bleibt das Pane mit seinem Inhalt; es heißt "nicht erreichbar", nennt den Grund, und Mimir sagt, dass Enter in diesem Pane die Sitzung wieder aufnimmt. Anders als in der Go-Version tritt ein neues Pane an die Stelle des alten; scheitert der Weg zurück, steht der Fehler von `ssh` darin, und Enter versucht es wieder. (`crates/mimir-ui/tests/workspace.rs::a_pane_that_lost_the_way_to_its_session_stays_and_says_so`)
- [x] Wiederverbinden nimmt dieselbe tmux-Sitzung wieder auf (auch für lokale Sitzungen, deren tmux-Client verloren ging). (`crates/mimir-ui/tests/workspace.rs::enter_in_a_pane_that_lost_its_session_takes_the_session_up_again`, `::a_lost_pane_of_this_machine_comes_back_to_its_session_too`)
- [x] Beim Wiederverbinden wird der Jump Host neu aufgebaut; der Seitenkanal baut nie einen eigenen Sprung. (`crates/mimir-core/tests/ssh.rs::without_the_shared_connection_nothing_goes_through_the_jump_host`)
- [x] Nach einem Neustart von Mimir kommen SSH-Panes mit ihrer Sitzung zurück; Sitzungen, deren Profil es nicht mehr gibt, werden nicht geöffnet, und Mimir sagt, wie viele das sind. (`crates/mimir-core/tests/ssh.rs::a_session_on_a_host_is_remembered_and_taken_up_by_the_next_run`)
- [x] Ein Pane ohne Verbindung schließen: Hinweis, dass die Sitzung auf dem Host weiterläuft, mit ihrem Namen und dem Host, und wie man wieder zu ihr kommt. (`crates/mimir-ui/tests/workspace.rs::closing_a_pane_that_lost_its_session_says_that_the_session_runs_on`)

tmux auf dem Host:

- [x] Erkennen, ob tmux da ist (mit Version, verlangt ist 3.2); ohne tmux läuft das Pane mit einer Shell ohne Sitzung weiter, und Mimir sagt das mit dem Namen des Hosts. (`crates/mimir-core/tests/ssh.rs::on_a_host_without_tmux_the_pane_gets_a_shell_and_says_that_it_is_not_kept`)
- [x] Am Pane selbst sichtbar, ob es in einer Sitzung gehalten wird: Ein Pane auf einem Host ohne Sitzung heißt in Kopfzeile und Sidebar "ohne Sitzung" (in der Go-Version "tx" und "no tx"; im Neubau sagt nur der Fall etwas, auf den man sich nicht verlassen darf). (`crates/mimir-ui/tests/workspace.rs::a_pane_says_that_it_has_no_session_once_its_host_has_said_so`)
- [x] Sitzungsnamen nach festem Muster je Profil (`mimir-<Profil>-<zufällig>`), beendet wird immer mit genauem Ziel (`=name`). Anders als in der Go-Version liegen Mimirs Sitzungen auf einem eigenen tmux-Server des Hosts (`tmux -L mimir`): Die Sitzungen des Nutzers sind dort gar nicht, also auch nicht zu verwechseln. (`crates/mimir-core/tests/ssh.rs::a_pane_of_a_profile_with_tmux_runs_in_a_session_that_outlives_the_core`)
- [x] Pane schließen beendet die Sitzung; Mimir beenden, Abbruch und Minimieren lassen sie laufen. (`crates/mimir-core/tests/ssh.rs::closing_a_pane_ends_its_session_on_the_host`)
- [x] Nach einem Neustart von Mimir sind die Panes der Hosts wieder da, am alten Platz und in ihrer Sitzung (im Neubau merkt sich der Kern jede Sitzung als einzelnen Eintrag). Eine Sitzung, die der Host inzwischen verloren hat, kommt als "neu gestartet" zurück. (`crates/mimir-core/tests/ssh.rs::a_remembered_session_that_is_gone_starts_anew_and_says_so`)
- [x] Sitzungen ohne Pane je Host in der Sidebar: öffnen, beenden mit zweitem Schritt. Anders als in der Go-Version stehen dort nur Mimirs eigene Sitzungen des Profils (eigener tmux-Server), keine fremden. (`crates/mimir-ui/tests/sidebar.rs::sessions_without_a_pane_are_listed_under_their_host_after_its_panes`, `crates/mimir-ui/tests/workspace.rs::choosing_a_session_without_a_pane_opens_a_pane_for_it_once`)
- [ ] Zu einer Sitzung ohne Pane auch Befehl, Verzeichnis und Alter zeigen; "anderswo verbunden" erkennen; alle ohne Pane auf einmal öffnen; Hosts ohne offenes Pane.
- [ ] Verlauf nach einer Breitenänderung: im Neubau durch den Steuermodus von tmux gelöst (anders); der Fall nach einer Breitenänderung ist nicht eigens geprüft. Der Verlauf beim Wiederanhängen ist geprüft (`crates/mimir-term/tests/tmux_control.rs::reattach_gets_no_history_until_it_is_captured`).
- [ ] Anordnung und Namen der Panes auf dem Host merken (tmux-Option `@mimir-pane`, streng geprüft: höchstens 1500 Bytes, Name 80 Zeichen, Tiefe 24), wenn im Profil eingeschaltet. Stand: Das Profilfeld wird gespeichert und übernommen, aber nicht benutzt. Namen der Panes merkt sich Mimir seit dem 20.12.2026 lokal als Einträge (`crates/mimir-ui/tests/workspace.rs::a_name_comes_back_with_its_session_after_a_restart`), nicht auf dem Host.

Shell:

- [x] Shell-Start je Profil: Vorgabe des Hosts; saubere Shell ohne die Dateien des Hosts (`bash --noprofile --rcfile /dev/null`, `zsh -f`); eigene Einstellungen ohne Datei auf dem Host (bash, höchstens 64 KiB). Das Hochladen einer Shell-Datei nach `~/.cache/mimir/shell/` entfällt. (`crates/mimir-core/tests/ssh.rs::a_profile_with_own_settings_gets_them_without_a_file_on_the_host`, `::a_profile_with_a_clean_shell_reads_none_of_the_settings_on_the_host`, Probe 12)
- [ ] Sichtbar am Pane, ob eigene Einstellungen gelten; Hinweis, dass sie für eine wieder aufgenommene Sitzung nicht neu gelten.

Bilder und Dateien:

- [x] Bild aus der Zwischenablage in ein SSH-Pane: Upload über die bestehende Verbindung nach `~/.cache/mimir/paste/` (Verzeichnis 0700, Datei 0600, Name mit Zeit und Zufall, höchstens 32 MB, nur bekannte Bildarten), der Pfad wird eingefügt; Dateien älter als 7 Tage werden dabei aufgeräumt; Fortschritt und Fehler am Pane. (`crates/mimir-core/tests/ssh.rs::bytes_are_put_on_the_host_and_the_host_says_where_they_are`, `::old_uploads_are_swept_and_nothing_else_is_touched`, `crates/mimir-ui/tests/workspace.rs::a_picture_in_the_clipboard_is_pasted_into_a_pane_on_a_host_as_a_file_there`; im gebauten Programm ist das Einfügen eines Bildes noch nicht ausprobiert)
- [x] Datei oder Bild auf ein SSH-Pane ziehen: derselbe Upload (die Go-Version fügte nur den lokalen Pfad ein, der auf dem Host nichts nützt). (`crates/mimir-ui/tests/workspace.rs::files_dropped_on_a_pane_on_a_host_are_put_on_that_host`) Geprüft mit den Ereignissen von GPUI; echtes Ziehen aus einem Dateimanager im gebauten Programm steht aus.
- entfällt: SFTP-Dateibrowser, Import von Notizen über SSH (Notizen sind nicht im Plan).

Sonstiges:

- [ ] OSC 52: Schreiben je Profil schaltbar, Lesen nie. Stand: Gitter und Schalter im Profil sind da (`crates/mimir-term/tests/replies.rs::a_clipboard_write_is_ignored_by_default`); der Kern wirft das Ereignis weg, kein Test von Ende zu Ende.
- [x] Agenten-Host: Erkennung von Agenten auf dem Host nur, wenn im Profil eingeschaltet. (`crates/mimir-core/tests/agent_ssh.rs::a_host_whose_profile_does_not_ask_for_it_is_not_asked_about_agents`, `::an_agent_in_a_pane_on_a_host_is_found_over_the_connection_of_the_pane`) Gilt für die dauernde Frage nach dem Zustand; das Agent-Panel fragt auf Blick des Nutzers.
- [ ] Arbeitsverzeichnis eines SSH-Panes verfolgen.
- neu im Neubau: Port-Weiterleitung (offen); Installationsangebot für tmux (teilweise, siehe "Im Plan"); Werkzeuge für KI-Clients: Profile auflisten (Stufe 1), verbinden (Stufe 4, Rückfrage jedes Mal), Sitzungen ohne Pane auflisten, öffnen, beenden (`crates/mimir-core/tests/access.rs::a_connection_to_a_host_is_made_only_with_the_users_yes_and_returns_the_new_pane`, `::a_session_is_opened_or_ended_only_with_the_users_yes`).

## In der Go-Version vorhanden, im Plan nicht erwähnt

Funktionen, die ein Nutzer der Go-Version vermissen könnte. Sie werden nicht gebaut, solange sie nicht in `SPEC.md` stehen; die Entscheidung liegt beim Nutzer. Geprüft an den Tastenbelegungen in `crates/mimir-ui/src/workspace.rs` und den übrigen Ansichten.

- Schriftgröße: **gebaut, anders** (siehe Tabelle). Was fehlt: Strg mit Plus, Minus, Null und Strg mit Mausrad; freie Größe von 8 bis 28 (bewusst nur fünf geprüfte Stufen, `BLOCKED.md`).
- Terminal umbenennen: **gebaut** (Strg+Shift+R, Kontextmenü; siehe Tabelle).
- Neues Terminal mit Strg+Shift+T und Wahl der Art (bash, zsh, ssh): fehlt. Neue lokale Panes entstehen durch Teilen (Strg+Shift+D, E), SSH-Panes über die Sidebar oder die Seite SSH.
- Strg+Tab und Strg+Shift+Tab wechseln durch die Panes: fehlt (Fokus mit Strg+Shift+Pfeil, Ziffern).
- Strg+Einfg kopiert: fehlt im Terminal (Shift+Einfg fügt nur in Textfeldern ein).
- "Alles auswählen" im Rechtsklick-Menü; tmux-Puffer kopieren: fehlt.
- Sitzungen von Agenten benennen, mit Notiz versehen, archivieren; alte Sitzungsdateien löschen: fehlt.
- Agent-Panel: Reiter Dateien (mit Git-Status), Befehle (mit Exit-Code), Prozesse; Panel an ein Pane heften: fehlt. Frühere Antworten sind da: Das Panel zeigt die ganze Sitzung, ältere Wortmeldungen darüber.
- Spiegel des Agenten-Bildschirms (nur lesen): fehlt.
- Claude nach dem Verbreitern neu zeichnen lassen (Neustart mit `--resume`): fehlt.
- Schalter für die Agenten-Erkennung: für SSH-Hosts **gebaut** als Profilfeld "Agenten auf diesem Host suchen" (siehe SSH-Liste); für diesen Rechner gibt es keinen Schalter.
- Anordnung auf dem Host ablegen (als tmux-Option): steht in der SSH-Liste, offen.
- Notizen von einem entfernten Host einlesen: fehlt.
- Prompt der Shell (Mimirs kurzer Prompt oder der eigene): fehlt; eigene Shell-Einstellungen je Profil können ihn setzen.
- Diagnosekarte mit Laufzeitwerten: fehlt. Sprachwahl in der App: steht in Meilenstein 6.
- Token für den Telemetrie-Empfänger erneuern, kopierbare Umgebungsblöcke: fehlt (der Empfänger selbst ist Meilenstein 4).

## In der Go-Version vorhanden, bewusst nicht gebaut

Befehlsvorlagen, Workflows, Playbooks, Funktionskatalog; Befehlshistorie; .env-Betrachter; SFTP-Dateibrowser; RC-Upload-Modi; Agenten-Arbeitsbereich mit Projekten und Tasks; Codex, Gemini, Aider, Hermes; Windows, macOS, WSL (alle `CLAUDE.md`, "Nicht bauen", und `SPEC.md`, "Umfang"). tmux-Modus "classic" (Probe 5). Import der verschlüsselten Datei der Go-Version (`SPEC.md`, "Secrets"). Aufnahme und GIF sind "Später".

## Neu im Neubau, in der Go-Version nicht vorhanden

Gebaut (mit Test):

- Steuerschnittstelle mit Stufen 1 bis 4 im Kern, `mimir mcp`, Audit-Log nur mit Metadaten: `crates/mimir-core/tests/access.rs`, `crates/mimir-core/tests/mcp.rs::the_tools_listed_are_exactly_those_of_the_control_interface`, `crates/mimir-core/tests/audit.rs`.
- Isolierte Panes: Ein Client erreicht sie nicht und erfährt nicht, dass es sie gibt (`crates/mimir-core/tests/run_command.rs::an_isolated_pane_is_refused_as_a_missing_one_before_the_command_is_judged`, `crates/mimir-core/tests/access.rs::a_key_in_an_isolated_pane_and_in_a_missing_pane_is_refused_in_the_same_words`).
- Werkzeuge seit dem 20.12.2026: `send_key` (Taste, die etwas auslöst, nur nach Ja: `crates/mimir-core/tests/access.rs::a_key_that_triggers_something_is_sent_only_on_the_users_yes`); `open_reference` und `open_link` (`crates/mimir-core/tests/open_links.rs::a_merge_request_is_opened_from_the_remote_of_the_pane_without_a_question`, `::an_unknown_host_asks_with_the_whole_address_and_opens_only_on_yes`, `::the_sixth_address_in_a_minute_is_refused_and_one_a_minute_later_is_not`); `run_command` mit Prüfung des Befehls (`crates/mimir-core/tests/run_command.rs::a_simple_command_is_asked_then_written_with_enter_as_it_was_given`, `::rm_and_ssh_always_ask_with_a_warning_and_offer_only_once_and_no`, `crates/mimir-core/tests/command.rs::chains_pipes_redirections_substitutions_and_line_breaks_are_compound`); `read_agent` nennt nur Agent und Verzeichnis, nichts aus der Sitzung (`crates/mimir-core/tests/access.rs::which_agent_runs_in_a_pane_is_told_without_asking_the_user`, `crates/mimir-proto/tests/control_wire.rs::an_answer_about_an_agent_has_no_place_for_anything_out_of_its_session`); Werkzeuge für SSH-Profile und Sitzungen ohne Pane (siehe SSH-Liste).
- Erlaubnisse, die bleiben: "für dieses Pane" und "immer" als Regel, als Eintrag mit ID, Zeit und Gerät (`crates/mimir-core/tests/open_links.rs::always_is_a_rule_for_every_pane_that_is_not_isolated_and_it_stays`, `::for_this_pane_ends_with_the_pane_and_with_the_core`, `::an_allowed_host_is_an_entry_with_id_time_and_device_and_removing_leaves_a_mark`, `crates/mimir-core/tests/run_command.rs::commands_that_begin_so_can_be_allowed_always_and_that_ends_when_removed`); die Seite KI zeigt Regeln und gefährliche Muster (`crates/mimir-ui/tests/ai_page.rs::the_page_lists_the_dangerous_commands_and_the_rules_for_commands`).
- Kein Zugriff auf SSH-Dateien: abgelehnt ohne Rückfrage, durch nichts zu erlauben (`crates/mimir-core/tests/run_command.rs::a_command_that_names_ssh_files_is_refused_without_a_question_in_every_mode`, `crates/mimir-core/tests/command.rs::every_command_that_names_ssh_files_is_refused`); private Schlüssel in `read_pane` ausgeblendet (`crates/mimir-core/tests/run_command.rs::read_pane_hands_out_no_private_key_even_one_the_user_showed`).
- Entwicklermodus mit Schalter SSH (`crates/mimir-core/tests/run_command.rs::the_developer_mode_with_ssh_lets_only_what_reaches_another_machine_through`, `::the_developer_mode_is_kept_logged_and_off_after_a_start_if_wished`, `crates/mimir-ui/tests/ai_page.rs::the_developer_mode_is_switched_on_the_page_and_its_switch_ssh_shows_only_while_on`).
- Seite "Protokoll" mit dem ganzen Audit-Log (`crates/mimir-ui/tests/audit_page.rs::the_newest_entry_stands_first_and_each_day_has_its_line`, `::the_filter_leaves_only_refused_entries_or_only_those_carried_out`).
- Inbox über alle Hosts und Lampe in der Sidebar (`crates/mimir-ui/tests/inbox.rs::the_inbox_lists_the_longest_wait_first`, `::an_isolated_pane_shows_that_its_agent_waits_but_not_what_it_ran`, `crates/mimir-ui/tests/sidebar.rs::the_lamp_is_lit_while_an_agent_waits_and_a_click_asks_for_the_inbox`).
- System-OpenSSH mit Seitenkanal und geteilten Verbindungen; Sitzungen auf einem eigenen tmux-Server; Sitzungen ohne Pane in der Sidebar; Shell-Einstellungen ohne Datei auf dem Host; Datei-Upload per Ziehen (siehe SSH-Liste).
- Ein Pane auf das ganze Fenster (`crates/mimir-ui/tests/workspace.rs::a_zoomed_pane_takes_the_room_of_all_panes`); "Ausgabe des letzten Befehls kopieren" und Kopieren ohne den Rahmen einer Agenten-Box (`crates/mimir-term/tests/copy_transforms.rs::a_box_on_the_screen_is_copied_without_its_frame`).
- Host-Schnittstelle und Speicherung als einzelne Einträge (`crates/mimir-core/tests/host.rs`, `crates/mimir-core/tests/store.rs::deleting_leaves_a_mark_with_the_time_and_the_device_and_drops_the_value`; Rest offen, siehe Meilenstein 1).

Teilweise: Installationsangebot für tmux (Anzeigen und Kopieren, nicht Ausführen); OSC 52 je Profil.

Noch nicht gebaut: Einmal-Freigabe mit sperrendem Hook; Port-Weiterleitung; Vault-Export; Sitzungs-Browser mit Volltextsuche; Kostenübersicht; Kern als eigener Prozess; verschlüsselter Mitschnitt.
