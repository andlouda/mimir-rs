# Bauplan: Einstellungsvorlagen (Block P1)

Für den Leiter mit Compiler. Was gelten soll, steht in `docs/SPEC.md`: "Einstellungsvorlagen" und "Die Grundhaltung dieses Rechners im Register". Stand der Grundlage: `9ffe440b`, 27. Dezember 2026. Die Schritte des Registers heißen hier R1 bis R13 (Bauplan des Registers, `target/m2/restrict/BUILD-PLAN.md`, nicht im Repository); R1 bis R5 sind auf `main`.

## Regeln für jeden Schritt

- Ein Schritt ist ein Paket mit einem vollen Lauf von `ci/check.sh`. `main` ist danach grün.
- Die Tests kommen zuerst und scheitern aus dem genannten Grund.
- Jede Reihenfolge von Klicks endet im Test mit einem echten Neustart (`restart_whole()` aus `tests/takings/mod.rs`): neue `Seals` über denselben `MemorySeals`, neuer `Store` über demselben Verzeichnis, neues `Gate`.
- Kein neuer Code in `access.rs`, `seal.rs`, `main.rs` und `workspace.rs` außer Aufrufen. Keine Datei und keine Funktion über 800 Zeilen.
- **Gegenprobe** heißt: die genannte Zeile vorübergehend ändern, den genannten Test scheitern sehen, zurücknehmen. Das Ergebnis steht in der Commit-Nachricht.
- V1, V2, V3 und V5 berühren, was Rechte entscheidet: vor der Übernahme eine Durchsicht nur mit Leserechten (Opus).

## Übersicht

| Schritt | Inhalt | Braucht |
| --- | --- | --- |
| V0 | Reines Modell und Texte (geschrieben, nicht übersetzt) | – |
| V1 | Register: der Eintrag für den Rechner, rein und auf der Platte | R5, R5c |
| V2 | Tor: ausgeschaltete Stufen überstehen den Start | V1 |
| V3 | Tor: Freigaben ruhen | V1, R6 |
| V4 | Ein Ticket für eine Liste | V2, V3 |
| V5 | Anwenden im Kern | V0, V4, R8, R11 |
| V6 | Gewählte Vorlage und Zustand nach dem Start | V5 |
| V7 | Eigene Vorlagen | V6 |
| V8 | Seite: Überblick und "Was gilt" | U1, V6 |
| V9 | Seite: wählen, vergleichen, bestätigen, eigene | V7, V8, R12 |
| V10 | Testplan | V9 |

K1 (Schlüssel je KI-Client) ist keine Voraussetzung. Wird es zuerst gebaut, fasst V2 die Prüfung der Stufe nur einmal an.

---

### Stand auf `w-p1b` (27. Dezember 2026, geschrieben ohne Compiler)

| Schritt | Stand |
| --- | --- |
| V0 | auf `0e331409` gebracht |
| V1, V2, V3 | warten: Die Angaben im Register gibt es nicht |
| V4 | geschrieben, ohne `StandingCounts` (kommt mit V3). Statt `Widening::Several` trägt das Ticket die Liste (`ask_to_widen_all`, `confirm_widenings`): So bleibt jede Erweiterung für sich, und eine Verschachtelung lässt sich nicht schreiben |
| V5 | wartet auf V1 bis V3, R8, R11. Das Lesen dessen, was gilt (`Gate::posture`), ist geschrieben |
| V6 | Kern geschrieben (`chosen_preset`, `note_chosen_preset`); V5 ruft das Schreiben auf |
| V7 | Kern geschrieben; Speichern und Umbenennen haben noch keinen Knopf |
| V8 | geschrieben, noch nicht angesehen |
| V9 | nur der Vergleich, ohne "Anwenden"; der Rest wartet auf V5 und R12 |
| V10 | wartet auf V9 |

### Stand auf `w-p1c` (27. Dezember 2026, geschrieben ohne Compiler)

| Schritt | Stand |
| --- | --- |
| V1 | das Register hat die Angaben (`w-r-steps`); hier zusammengeführt |
| V2 | geschrieben: `access/machine.rs`, Tests in `machine_levels.rs` |
| V3 | geschrieben: ein Blick vor `permission_for`, einer in `opening_of`, einer direkt vor dem Ausführen; Tests in `standing_held.rs` |
| V4 | dazu `Widening::StandingCounts` mit der ganzen Liste statt einer Prüfsumme (`access/standing.rs`) |
| V5 | geschrieben: `access/apply_preset.rs` (nicht `access/presets.rs`), Tests in `presets_applied.rs` |
| V6 | dazu das Ende im Protokoll (`log_ended_preset`) |
| V7 | Knöpfe für Speichern, Umbenennen und Löschen |
| V8 | die Seite "KI" sagt, dass Freigaben ruhen; noch nicht angesehen |
| V9 | geschrieben: `workspace/presets.rs`, `preset_changes.rs`; noch nicht angesehen. Es fehlt der Weg zu den zwei Schritten nach dem Anwenden ("einfache Befehle" je Pane, "nur sperren") |
| V10 | Fälle 8.27 bis 8.34 im Testplan |

Offen im Register (Schritt 12): die Seite zeigt noch nicht, dass eine Angabe nur neben dem Tresor steht oder nur in diesem Lauf gilt.

**Für V5:** Eine Änderung des Entwicklermodus, die "nach jedem Start aus" sagt, zählt im Tor als Wegnehmen (`UserChange::takes`) und macht damit das Ja für alles ungültig, was danach kommt. Die Öffnungen einer Liste brauchen deshalb einen gemeinsamen Zug im Tor, nicht mehrere `begin_ticketed` nacheinander.

## V0. Modell und Texte

Geschrieben: `crates/mimir-core/src/presets.rs`, `presets/plan.rs`, `presets/apply.rs`, `crates/mimir-core/tests/presets.rs`, die Texte `preset.*` in beiden Sprachen. Ohne Compiler entstanden: erst `cargo fmt`, dann `clippy` und die Tests. Niemand ruft das Modell auf, also ändert sich nichts am Programm.

**Tests** (alle in `tests/presets.rs`):

- `the_four_presets_say_what_the_spec_says`, `each_preset_opens_at_least_what_the_one_before_it_opens`
- `the_click_alone_never_opens_anything`, `after_the_yes_the_preset_holds_and_applying_it_again_changes_nothing` (über 4608 Zustände mal vier Vorlagen)
- `production_holds_with_one_click_while_nothing_can_be_opened`, `what_cannot_be_said_is_restricted_and_opens_only_with_a_yes`
- `a_yes_to_another_list_opens_nothing`, `a_switch_turned_on_under_the_mode_while_the_question_stands_voids_the_yes`
- `an_opening_that_fails_takes_the_others_back`, `what_cannot_be_taken_back_is_said`, `nothing_opens_beside_a_restriction_that_does_not_last`
- `saving_what_holds_gives_a_preset_that_holds`, `an_own_preset_is_read_whole_or_not_at_all`, `the_active_preset_is_named_by_its_id_alone` und die übrigen der Datei
- `locales.rs`: gleiche Schlüssel und Platzhalter in beiden Sprachen

**Gegenproben:**

- `plan_levels`: `LevelOff` nur bei `Change::Stricter` → `a_level_goes_off_for_the_machine_also_where_it_is_off_here` scheitert.
- `narrow`: die Prüfung `!all_kept` weg → `nothing_opens_beside_a_restriction_that_does_not_last` scheitert.
- `open`: den Vergleich mit `yes.opens` weg → `a_yes_to_another_list_opens_nothing` scheitert.
- `open`: die Schleife, die zurücknimmt, weg → `an_opening_that_fails_takes_the_others_back` scheitert.

## V1. Der Eintrag im Register

Hängt an R5 (auf `main`) und an R5c (die Befunde M1 bis M3 zu `seal/limits.rs` und `seal/beside.rs`): vorher nicht anfangen, sonst wird an denselben Zeilen gebaut.

**Änderung** (`limits.rs`, `limits/register.rs`, `seal/beside.rs`):

- `Limits` bekommt `machine: Machine { levels_off, standing }`. Neue Wörter `Take::MachineLevelOff(Level)`, `Take::StandingHeld`, `Give::MachineLevel(Level)`, `Give::StandingCounts`. Lesen: `machine_levels(Option<&Limits>, notes) -> Levels` und `standing(..)`; `None` ist das Strengste. `Standing` kommt aus `presets.rs`.
- Je Angabe ein Zähler der Wegnahmen, der nie zurückgeht; er steht neben `takes`, nicht an dessen Stelle.
- `rebuilt` ohne `machine` heißt verloren (Strengstes); ohne `rebuilt` heißt es "von vorher".
- Drei Stellen kennen heute nur Sitzungen und müssen den Eintrag mitnehmen: `Take::AsWell`/`restrict_as_well`, `restricts_sessions` und `only`. `Word::is_about_sessions` hält alles für eine Sitzung, was weder Hook noch Sperrliste ist; der Name stimmt danach nicht mehr.
- Aufnahme beim Öffnen: nur, was dieser Lauf selbst geklickt hat. Der Rest bleibt daneben.

**Tests** (`tests/limits_machine.rs`; `limits_model.rs` würfelt die neuen Wörter mit):

- `a_take_never_allows_more`, `takes_commute`, `a_give_changes_only_what_it_names` (bestehende, erweitert)
- `a_register_from_before_has_nothing_off`, `after_a_loss_only_level_one_is_left_and_approvals_rest`
- `the_beside_register_keeps_the_machine_and_the_vault_takes_it_in`, `a_planted_machine_entry_holds_beside_and_never_gets_into_the_vault`
- `the_end_of_a_vault_takes_the_machine_along`, `a_second_window_with_an_old_copy_drops_nothing` (erweitert)
- `the_count_of_a_level_never_goes_back`

**Gegenprobe:** in `restrict_as_well` den Rechner auslassen → `the_beside_register_keeps_the_machine_...` und `takes_commute` scheitern.

## V2. Stufen überstehen den Start

**Änderung** (neue Datei `access/machine.rs`, Aufrufe in `access.rs`): Die eine Prüfung der Stufe fragt Lauf, Register, daneben, Pane, Profil (und Client nach K1) und nimmt das Strengste. `set_settings_in_turn` macht aus jedem Ausschalten einer Stufe ein `Take`, aus einem Einschalten mit Ticket ein `Give` und merkt sich den Zähler. `settings()` sagt, was in Kraft ist. Wort `machine_level_off` in `USER_ACTIONS` (die Länge der Liste mitziehen) und seine Texte.

**Tests** (`tests/machine_levels.rs`):

- `a_level_switched_off_is_off_after_a_restart` (Tresor offen, gesperrt, keiner)
- `the_register_never_switches_a_level_on`: Stufe 3 und 4 nach dem Neustart aus, gleich was das Register sagt
- `a_level_given_in_one_window_does_not_come_back_in_another`: A hat Stufe 4 an, B nimmt sie weg und gibt sie wieder; in A ist sie aus. Einmal mit einem Aufruf in A dazwischen, einmal ohne
- `an_unreadable_register_leaves_level_one_for_every_tool`: über alle Werkzeuge des Protokolls, auch die ohne Pane
- `with_the_vault_locked_since_the_start_nothing_above_level_one_runs`
- `a_level_off_that_cannot_be_logged_is_off`

**Gegenproben:** den Zähler nicht vergleichen → der Test mit den zwei Fenstern scheitert ohne Aufruf dazwischen. Das Register nur für Werkzeuge mit Pane fragen → der Test über alle Werkzeuge scheitert.

**Achtung:** Bestehende Tests, die mit gesperrtem Tresor starten und Stufe 2 erwarten, ändern sich. Jeden einzeln nennen, keinen still anpassen.

## V3. Freigaben ruhen

Hängt an R6: Vorher stehen die Sets eines Panes an zwei Stellen, und "ruhen" müsste beide kennen.

**Änderung** (`access/machine.rs`): Ein einziger Blick auf `standing` vor `permission_for` (nach dem Teil des Entwicklermodus) und in `opening_of` für Hosts von Links. `offer_for` bekommt ihn auch: nur "einmal" und "nein". Eine andere Antwort gilt einmal. `Widening::StandingCounts` mit einer Prüfsumme über alles, was zurückkommt (Regeln, Sets samt Inhalt, Schalter, Erlaubnisse für Panes). Wörter `standing_held`, `standing_counts_confirmed`.

**Tests** (`tests/standing_held.rs`):

- `held_lets_nothing_through_unasked`: jede Art von Freigabe (Werkzeug, Befehlsanfang, Host, Set im Pane, Set des Profils, mitgeliefertes Set, einfache Befehle, "für dieses Pane") mal jedes Werkzeug des Protokolls
- `held_while_a_call_waits_stops_it`: ruhen zwischen Urteil und Ausführen
- `held_offers_once_and_no_and_keeps_nothing`: auch wenn das Fenster "immer" schickt
- `nothing_is_deleted_by_holding`: Bytes der Einträge vorher und nachher gleich
- `what_comes_back_is_what_was_listed`: ein Set zwischen Frage und Ja geändert → nichts gilt
- `an_allowance_for_a_pane_ends_in_the_other_window`
- `the_developer_mode_and_a_proven_prompt_are_no_standing_approvals`

**Gegenprobe:** den Blick in `opening_of` weglassen → der Test über alle Arten scheitert beim Host eines Links.

## V4. Ein Ticket für eine Liste

**Änderung** (`access/widening.rs`): `ask_to_widen` nimmt mehrere Erweiterungen unter einem Ticket (`Widening::Several(Vec<_>)`, nicht leer, keine doppelt, nicht verschachtelt). `confirm_widening` schreibt je Erweiterung eine Zeile und gewährt erst nach der letzten alle. `word`, `level` und `pane` gelten dann je Teil.

**Tests** (`tests/widening_several.rs`):

- `one_yes_grants_exactly_the_list`: eine Öffnung, die fehlt, wird abgelehnt, und keine andere ist verbraucht
- `a_log_that_fails_at_the_third_line_grants_nothing`
- `a_taking_in_between_voids_the_whole_list`, auch aus einem zweiten Fenster
- `a_list_is_confirmed_once`, `too_early_and_too_late_for_a_list`
- der bestehende Test, der die Quellen liest: weiter kein Weg ohne Ticket

**Gegenprobe:** nach jeder Zeile gewähren statt am Ende → der Test mit der dritten Zeile scheitert.

**Grenze, gewollt:** Scheitert die dritte Zeile, stehen zwei Zeilen "bestätigt" im Protokoll, aus denen nichts wurde. Das ist heute bei einer einzelnen Erweiterung ebenso: "bestätigt" sagt das Ja, nicht die Folge.

## V5. Anwenden

Hängt an R8 (der Modus des Hooks kommt aus dem Register) und R11 (`Sealed`, `Noted`, `ThisRunOnly` als Antwort eines Wegnehmens).

**Änderung** (neue Datei `access/presets.rs`): `Switches` für das echte Tor. Lesen aus **einem** Stand unter `kept_turn`, nicht aus mehreren. `take` auf den vorhandenen Wegen; `Taken::Kept` nur, wenn es einen Neustart übersteht (Register, daneben oder Eintrag). `give` nur mit Gewährung aus V4. Aufzeichnung und Zeit des Tresors gehen über den Kern der Sitzungen (`record_level::save`, `vault_lock::save_auto_lock`). Die beiden Schalter des Entwicklermodus gehen in einem Schreiben, denn bei gesperrtem Tresor schreibt schon der erste das Wenigste.

**Tests** (`tests/presets_applied.rs`):

- `production_from_every_state_in_one_click`, Tresor offen, gesperrt, keiner, Register unlesbar; danach Neustart: nichts ist offener
- `open_development_needs_every_grant`: je eine Gewährung weglassen
- `a_refused_opening_leaves_the_stricter_part`
- `a_disk_that_fills_up_midway_leaves_nothing_open`: `refuse_writes` nach dem n-ten Schreiben, für jedes n
- `a_kill_after_every_write_leaves_nothing_open`: Neustart nach jedem Schreiben; nie mehr in Kraft als vorher
- `the_log_has_a_line_for_every_change_and_one_for_the_preset`
- `switches_of_panes_on_hosts_end_with_the_developer_mode`: die Zahl im Vergleich stimmt

**Gegenprobe:** `Taken::Kept` auch für "nur in diesem Lauf" melden → der Test mit der vollen Platte scheitert für `off_at_start`.

## V6. Gewählte Vorlage und nach dem Start

**Änderung:** Eintrag `active_preset` (`ActiveValue`), geschrieben nach dem Wegnehmen in Schritt 2 des Anwendens. Beim Start `PresetId::after_start`, nur im Speicher. Die Orte auf der Seite "Einstellungen" (`mimir_ui::places`) nennen die neue Art, sonst scheitert `kept_places.rs`.

**Tests** (`tests/presets_after_start.rs`):

- `open_development_is_everyday_after_a_restart`, und der Entwicklermodus ist aus
- `a_second_window_does_not_end_open_development_in_the_first`
- `production_waits_for_level_four_and_everyday_for_three_and_four`
- `a_planted_name_changes_nothing_but_the_name`: jede Kennung untergeschoben; `settings()` und das Urteil über jedes Werkzeug bleiben gleich
- `a_label_that_does_not_read_is_no_preset`

**Gegenprobe:** beim Start den Eintrag umschreiben → der Test mit dem zweiten Fenster scheitert.

## V7. Eigene Vorlagen

**Änderung:** Art `settings_preset` in `seal.rs` als Art, die ein Recht gibt, mit Prüfsumme ohne Tresor; `SealedKind::Preset` für "Bestätigen" und "Löschen"; Speichern, Umbenennen, Löschen; Wörter `preset_saved`, `preset_removed`, `preset_confirmed`; `is_allowed_by` nimmt `preset:<id>` an, geprüft mit `PresetId::read_named`.

**Tests** (`tests/presets_own.rs`):

- `without_its_seal_a_preset_cannot_be_applied_not_even_its_stricter_part`: ohne Siegel, geändert, von einem anderen Gerät, Siegel einer anderen Kennung
- `confirming_applies_nothing`
- `a_damaged_preset_is_listed_and_only_deleted`
- `saved_and_applied_again_is_the_same`, nach einem Neustart
- `a_deleted_preset_leaves_its_mark_and_a_copy_put_back_gives_nothing`
- `the_seventeenth_is_refused`, `with_the_vault_locked_nothing_is_saved`
- `no_name_and_no_note_gets_into_the_log`
- `kept_places.rs`: der neue Ort

**Gegenprobe:** die Frage nach dem Siegel erst vor den Öffnungen stellen statt vor dem Anwenden → der erste Test scheitert.

## V8. Seite: Überblick

Hängt an U1 (gemeinsames Seitenlayout). Oben auf "Einstellungen": gewählte Vorlage, Abweichungen, "Was gilt" in sechs Zeilen, was keine Vorlage regelt, als Zahlen mit Weg zur Seite. Die Seite "KI" bekommt eine Zeile, die dorthin führt, und zeigt ruhende Freigaben als ruhend. Mit dem Skill `frontend-design` gestalten und im gebauten Programm in drei Breiten ansehen.

**Tests** (`mimir-ui/tests/presets_page.rs`): `every_row_says_what_holds_and_where_to_go`, `looser_and_stricter_are_told_apart_without_colour`, `resting_approvals_say_so`, Geometrie je Breite aus U1 (Abstand zwischen zwei Zeilen größer als null, keine Zeile breiter als die Grenze).

## V9. Seite: wählen und bestätigen

Vergleich, "Anwenden", Leiste mit Liste, eigene Vorlagen, Ergebnis mit den zwei Schritten weiter. Einträge in `triggers.rs` unter `Reason::ClientRights`.

**Tests:**

- `applying_shows_the_comparison_first`: ohne Klick auf "Anwenden" ändert sich nichts
- `the_yes_counts_only_once_the_last_line_was_seen`, `enter_never_opens`, `a_question_of_a_client_holds_the_yes_back`
- `a_comparison_that_is_out_of_date_is_shown_anew`
- `parity.rs`: alle neuen Auslöser als Ausnahme
- `workspace_tool_sweep.rs`: kein Werkzeug und keine Antwort nennt eine Vorlage

**Gegenprobe:** die Bedingung "letzte Zeile gesehen" weglassen → der zweite Test scheitert bei niedrigem Fenster.

## V10. Testplan

Zeilen für `docs/TESTPLAN.md`: jede Vorlage aus dem Auslieferungszustand, von "Offene Entwicklung" zurück mit gesperrtem Tresor, Neustart aus jeder, zwei Fenster, eigene Vorlage speichern, löschen, von einem anderen Rechner kopieren.

---

## Achtung

- **Nichts davon halb ausliefern.** Ohne V3 ist "Produktion: alles fragt" gelogen. Bis V5 lässt sich deshalb keine Vorlage anwenden; das Fenster vergleicht nur und sagt das dazu.
- **Älteres Mimir:** liest das Register nach V1 als unlesbar und hält alles auf dem Strengsten. Gehört in die Hinweise zur Veröffentlichung.
- **Parallele Blöcke:** K1 und V2 ändern dieselbe Prüfung der Stufe, U1 und V8 dieselbe Seite. Nacheinander übernehmen.
