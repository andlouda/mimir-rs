# Mimir: Handbuch

Stand: MVP, Version 0.1.0.

Mimir ist ein Terminal für Linux, gebaut für die Arbeit mit Claude Code auf SSH-Hosts und auf dem eigenen Rechner. Dieses Handbuch erklärt die Bedienung nach Aufgaben. Was Mimir schützt und was nicht, steht in [`SICHERHEIT.md`](SICHERHEIT.md).

Die Oberfläche gibt es auf Deutsch und Englisch. Hier stehen die deutschen Namen.

## Installieren

Mimir wird aus dem Quelltext gebaut und für einen Nutzer in dessen Home-Verzeichnis installiert, ohne root. Fertige Pakete gibt es nicht.

Du brauchst Debian 12, Rust über rustup und die Pakete aus `ci/debian12-packages.txt`. Entwickelt und getestet ist Mimir auf aarch64 (Raspberry Pi 5). Auf x86-64 wurde es noch nie gebaut.

```sh
sudo apt install $(cat ci/debian12-packages.txt)
cargo fetch --locked     # braucht einmal das Netz
ci/check.sh              # prüft: Format, clippy, alle Tests
ci/build-release.sh      # baut die Programme aus genau diesem Commit
ci/install-local.sh      # installiert nach ~/.local/bin
```

Installiert wird nur ein Stand ohne offene Änderungen, dessen Prüfung vollständig grün war. Aktualisieren, prüfen, zurücksetzen und entfernen erklärt [`INSTALL.md`](INSTALL.md).

## Erster Start

Starte Mimir aus dem Menü deines Desktops oder aus einem Terminal darin. Ohne grafische Sitzung läuft Mimir nicht.

Du musst nichts einrichten. Es gibt noch keinen Tresor, keine SSH-Profile, und KI-Clients haben keinen Zugang.

Das Fenster hat links die **Sidebar** und in der Mitte die **Panes**. Unten in der Sidebar stehen die Seiten: Übersicht, Sitzungen, SSH, Tresor, KI, Hooks, Protokoll, Einstellungen. Eine Seite nimmt den Platz der Panes ein. Die Programme laufen dahinter weiter. Esc oder ein Klick auf ein Pane führt zurück.

Auf der Seite **Einstellungen** wählst du die Schriftgröße (12 bis 20). Dort stehen auch alle Tastenkürzel.

Zum Start gibt es diese Schalter:

```sh
mimir --instance NAME        # ein zweites Mimir mit eigenen Daten
mimir --render software      # Zeichnen ohne Grafikeinheit (auch: gpu, auto)
mimir --help
```

## Panes und Sitzungen

Ein Pane ist ein Terminal.

| Aufgabe | Taste |
| --- | --- |
| Pane rechts daneben öffnen | Strg+Umschalt+D |
| Pane darunter öffnen | Strg+Umschalt+E |
| Pane schließen (sein Programm endet) | Strg+Umschalt+W |
| Pane minimieren (sein Programm läuft weiter) | Strg+Umschalt+M |
| Zuletzt minimiertes Pane zurückholen | Strg+Umschalt+O |
| Pane auf das ganze Fenster und zurück | Strg+Umschalt+Z |
| Pane benennen | Strg+Umschalt+R |
| Zwischen Panes wechseln | Strg+Umschalt+Pfeiltasten |
| Pane mit dieser Ziffer in der Sidebar | Strg+Umschalt+1 bis 9 |
| Sidebar zeigen oder verbergen | Strg+Umschalt+B |
| Agent-Panel zeigen oder verbergen | Strg+Umschalt+P |
| Im Verlauf suchen | Strg+Umschalt+F |
| Die oberste Meldung schließen, eine Rückfrage ausblenden | Strg+Umschalt+J |
| Ausgeblendete Rückfragen wieder zeigen | Strg+Umschalt+Alt+J |

Jede Meldung hat einen Knopf **Schließen**. Schließen ändert nichts an dem, was sie sagt. Geschlossene Meldungen stehen bis zum Ende von Mimir auf der Seite **Einstellungen**.

Läuft in einem Pane noch ein Programm, fragt Mimir vor dem Schließen: **Schließen**, **Trennen** oder **Abbrechen**. Trennen beendet nichts. Die Sitzung steht danach in der Sidebar als "ohne Pane". Du kannst sie wieder öffnen oder beenden.

In der Sidebar kannst du **Ordner** anlegen und Panes hineinziehen. Ein Ordner sortiert nur. Entfernst du ihn, bleiben seine Panes offen.

### Worin Panes laufen

Du kannst neue Panes auf diesem Rechner in einer **Box** laufen lassen. Ab Werk ist das aus; ein Pane, das ein KI-Client öffnet, bekommt immer eine, wo der Rechner sie baut. Ein Programm in einer Box erreicht weder tmux noch das Terminal noch die Prozesse eines anderen Panes. Auf der Seite **Einstellungen** unter "Worin Panes laufen" stellst du das um, öffnest ein einzelnes Pane ohne Box und siehst, welche Panes ohne Box laufen und warum. Auf SSH-Hosts gibt es noch keine Boxen.

In einer Box ist anders:

- `sudo`, `su` und andere Programme mit eigenen Rechten wirken nicht. Brauchst du sie, öffne ein Pane ohne Box.
- `ps` und `kill` sehen nur dieses Pane.
- `/tmp` gehört diesem Pane allein und wird mit ihm gelöscht. Was ein anderes Pane sehen soll, legst du ins Heimatverzeichnis.
- Es gibt keinen Sitzungsbus (Helfer für den Schlüsselbund, `systemctl --user`), keinen Systembus (`systemctl`, `nmcli`, `loginctl`) und keine Programme mit Fenster.
- Von den Geräten in `/dev` sind nur die da, die jedes Programm braucht. Hardware-Schlüssel, Chipkarten, serielle Leitungen (`ttyUSB`, `ttyACM`), USB-Geräte, Kameras, `/dev/kvm` und `/dev/fuse` gibt es nicht. Wer ein Gerät flashen oder eine serielle Konsole öffnen will, nimmt ein Pane ohne Box.
- **Eine Wache prüft, was ein Programm erreicht, in dem Moment, in dem es sich verbindet.** Auf diesem Rechner erreicht es nur, was in seinem eigenen Pane lauscht: Ein Server in einem anderen Pane ist über `localhost` nicht erreichbar (starte Server und Aufruf im selben Pane, oder nimm ein Pane ohne Box). Ein Socket von außerhalb ist nicht erreichbar, mit oder ohne Dateinamen und unter welchem Namen er auch liegt: kein X11, kein Sitzungsbus, kein Steuersocket eines `ssh` von außerhalb. Die Agenten von `ssh` und GnuPG bleiben, auch wenn ihr Socket im Heimatverzeichnis liegt. Verbindungen zu anderen Rechnern gehen wie sonst. Ein Sandkasten, der sich in der Box ein eigenes Netz anlegt, behält darin sein eigenes `localhost`.
- **Ein Server in einer Box ist von außen erreichbar**, damit dein Browser ihn findet: für jedes Programm dieses Rechners, und an `0.0.0.0` auch aus dem Netz. Binde ihn an `127.0.0.1`, wenn das Netz ihn nicht sehen soll. An einem Port, an dem schon ein Programm außerhalb des Panes lauscht, heißt es "Adresse belegt", auch an einer anderen Adresse. Ein freier Port gehört dem, der zuerst kommt, auch einem Programm in einer Box.
- **Ein Socket mit Dateinamen, an dem ein Programm desselben Panes lauscht, gehört nach `/tmp`** (dort legt ihn auch `tmux` an): Da ist er immer erreichbar. Anderswo, etwa im Projektverzeichnis, braucht es einen Kernel ab 6.5 (Debian 12 hat ab Werk einen älteren) und das Programm, das zu lauschen begann, muss noch laufen; `ssh` mit `ControlPersist` verbindet deshalb neu, statt die stehende Verbindung zu nutzen. Außerdem sieht der Server dort beim ersten Mal eine Verbindung mehr, die sofort endet.
- UDP zu einem Server im selben Pane geht nur mit einer Adresse an jeder Nachricht. Programme, die ihren UDP-Socket verbinden (`dig @127.0.0.1 -p …`), bekommen einen Fehler. Multicast (mDNS) und das Binden an ein Netzgerät (`curl --interface eth0`) gibt es nicht. Antwortet ein DNS- oder QUIC-Server in der Box nicht, binde ihn an `127.0.0.1` statt an alle Adressen.
- `io_uring`, 32-Bit-Programme, SCTP und MPTCP gibt es in einer Box nicht. Ein Programm, das mit `sendmsg` sehr viel sendet, wird langsamer.
- Deine weiteren Gruppen zeigt `id` als `nogroup`, und `newgrp` wirkt nicht. Docker geht in einer Box nicht, und Programme, die ihre Gruppe prüfen (`dialout`, `kvm`), sehen sie nicht.
- Steht im Pane "Die Box dieses Panes ist zu Ende …", hat die Wache aufgehört zu arbeiten; ohne sie läuft keine Box weiter. Öffne das Pane neu. Antwortet ein Laufwerk nicht (NFS, sshfs), scheitert eine Verbindung zu einem Socket darauf nach zehn Sekunden; alles andere im Pane geht weiter.
- `mimir mcp` wird in einem Pane mit Box abgewiesen, obwohl der Schlüssel stimmt? Mimir glaubt einer Verbindung aus einer Box nur, wenn es das Pane selbst mit Box gestartet hat oder sein tmux-Server das sagt. Öffne das Pane aus Mimir heraus neu. Sagt das Pane beim Start "Mimir kann nicht feststellen, dass sie seine ist", steht zwischen dem Terminal und der Box mehr als ein Programm: Dann hilft ebenfalls, es aus Mimir zu öffnen.
- Nach einem Wechsel des Netzes (WLAN, VPN) kann ein offenes Pane mit Box Namen noch bei den alten Servern nachschlagen, wenn `/etc/resolv.conf` auf eine Datei in `/run` zeigt. Öffne es dann neu. Mit systemd-resolved passiert das nicht.
- **Endet das Pane, endet alles, was darin gestartet wurde**, auch mit `nohup`. Einen Dienst, der weiterlaufen soll, startest du in einem Pane ohne Box.

Was eine Box nicht hält, steht auf derselben Seite. Das Wichtigste: Dein Heimatverzeichnis teilen sich alle Panes. Eine Datei, die ein Programm dort schreibt und die du später ausführst, läuft dann ohne Box, auch `~/.bashrc`.

Kommt eine Box aus einem anderen Grund nicht zustande als dem, dass der Rechner keine baut, öffnet das Pane nicht, und Mimir sagt warum: mit dem Schritt, dem Fehler des Systems und dem Ort, an dem es scheiterte. **Liegt dein Heimatverzeichnis auf Btrfs in einem Subvolume, das dir selbst gehört,** öffnet kein Pane mit Box: Ein Schnappschuss führte an ihr vorbei. **Nach einem Update** schließt du zuerst die älteren Panes und startest dann Mimir neu. **Führt ein Link zu Mimirs Verzeichnissen** (etwa `~/.local/share`), den du ändern kannst, öffnet kein Pane mit Box: Mach ein echtes Verzeichnis daraus, oder lass `XDG_DATA_HOME` oder `XDG_CONFIG_HOME` auf den echten Ort zeigen. Liegt `mimir` in `~/.local/bin`, kann ein Programm ohne Box es dort ersetzen; sicherer ist `/usr/local/bin`.

### Die Agenten im Blick

Zustand, Antworten und Meldungen gibt es für Claude Code. OpenCode erkennt Mimir bisher nur.

- Die **Leiste oben am Fenster** hat einen Tab für jedes Pane mit einem Agenten, in der Reihenfolge und mit den Ziffern der Sidebar. Ein Agent, der auf dich wartet, leuchtet als ganzer Tab; "○" arbeitet, "✓" ist fertig. Ein `?` dahinter heißt: aus der Sitzungsdatei gelesen, nicht von einem Hook gemeldet. "⊘" ist ein isoliertes Pane, "▲" eines, in dem eine KI Befehle ohne Frage ausführt. Ein Klick gibt dem Pane die Tastatur; Strg+Umschalt+Bild ab und Bild auf gehen zum nächsten und vorigen Tab. Reicht der Platz nicht, behält seinen Tab, wer wartet; die übrigen sind am Ende gezählt. Ein Tab schließt nichts.
- Links in dieser Leiste steht die **Ecke** mit Logo und "Mimir", so breit wie die Sidebar darunter. Ihr Knopf "◧" blendet die Sidebar aus (auch Strg+Umschalt+B); dann bleibt nur das Logo, und ein Klick darauf holt sie zurück. Solange die Sidebar ausgeblendet ist, hat jedes Pane einen Tab, nicht nur die Agenten, und wartet ein Agent, steht hinter dem Logo die Zahl der Wartenden: Ein Klick darauf öffnet die Inbox. Läuft ein Mimir mit eigenem Namen (`--instance`) oder im Testmodus, steht das als helles Schild in der Ecke.
- Die Sidebar sagt oben, wie viele Agenten auf dich warten. Ein Klick darauf öffnet die **Inbox**.
- Die Seite **Übersicht** zeigt alle Terminals oder alle Agenten als Tabelle.
- Das **Agent-Panel** zeigt die Antworten des Agenten im aktiven Pane. Links zeigen vor dem Öffnen, wohin sie führen. Code und die letzte Antwort lassen sich kopieren.
- Wartet ein Agent oder ist er fertig und sein Pane liegt nicht vorne, schickt Mimir eine Desktop-Meldung. Sie nennt den Agenten, den Host und die Nummer des Panes in der Sidebar, sonst nichts.

Den Zustand eines Agenten liest Mimir aus seiner Sitzungsdatei oder, besser, aus Hooks (siehe unten). Die Übersicht nennt die Quelle.

### Sitzungen von Claude Code fortsetzen

Die Seite **Sitzungen** (Strg+Umschalt+G) zeigt die Sitzungen, die gerade laufen, und die früheren von diesem Rechner und von verbundenen Hosts. **Fortsetzen** öffnet ein Pane, wartet auf die Shell und schickt genau die Zeile ab, die unter der Sitzung steht.

Die meisten früheren Sitzungen kommen isoliert zurück. Nur wenn Mimir beweisen kann, dass eine Sitzung nie in einem isolierten Pane lief, bleibt sie offen. Aufheben kannst du es wie bei jedem Pane. KI-Clients erfahren von früheren Sitzungen nichts.

## SSH-Profile

Die Seite **SSH** öffnest du mit Strg+Umschalt+S. **Neues Profil** legt eines an. **Verbinden** öffnet ein Pane auf dem Host, **Verbindung testen** prüft den Weg.

Mimir benutzt das `ssh` deines Systems. Deine `~/.ssh/config` gilt, bis auf einige Optionen, die Mimir selbst setzt. Du brauchst OpenSSH 8.5 oder neuer.

### Wofür das Profil ist

- **Agent-Host:** ein Rechner, auf dem Coding-Agenten laufen. Mimir sucht dort nach ihnen und bietet Hooks an.
- **Server:** ein Rechner zur Wartung. Seine Panes beginnen isoliert, Mimir sucht dort nicht von selbst nach Agenten, und kein KI-Client erreicht den Host.

### Anmeldung

Unter **Anmeldung** wählst du einen von vier Wegen:

- **OpenSSH wie eingestellt:** `ssh` meldet sich an, wie deine Einstellungen es sagen. Darunter wählst du **SSH-Agent**, **Schlüsseldatei** oder **Passwort**. Was `ssh` fragt, fragt es im Pane.
- **Gespeichertes Passwort oder Passphrase:** Mimir gibt es an `ssh`, wenn `ssh` genau danach fragt.
- **Hardware-Schlüssel** (empfohlen): ein SSH-Schlüssel auf deinem Stick. Du berührst ihn und gibst, wenn verlangt, die PIN ein.
- **Schlüssel im Tresor:** ein SSH-Schlüssel für alle ohne Hardware-Schlüssel.

Bei den Schlüsseln von Mimir gibt das Programm nur den öffentlichen Teil heraus. Du trägst ihn auf dem Host in `authorized_keys` ein.

Gespeichert wird ein Passwort oder eine Passphrase im **Tresor**. Er muss dafür offen sein. Ist er zu oder nicht eingerichtet, speichert Mimir das Profil, verwirft das Getippte und sagt es dir. Den Schlüsselbund des Systems gibt es nur in einem Programm, das mit `system-keyring` gebaut ist; der übliche Build hat ihn nicht. Dort wählst du im Profil **Passwörter im Schlüsselbund des Systems aufbewahren**. Der Schlüsselbund ist meist mit der Anmeldung offen; jedes deiner Programme kann ihn dann fragen.

Ein gespeichertes Geheimnis gibt Mimir nur heraus, wenn deine SSH-Einstellungen den Host-Schlüssel wirklich prüfen. Sonst sagt das Pane, welche Einstellung stört. Alles, was `ssh` sonst fragt (Host-Schlüssel, PIN), beantwortest du im Pane.

### Sprunghosts, Ports, Host-Schlüssel

- Unter **Sprunghosts** verbindest du über einen oder mehrere Zwischenhosts.
- Unter **Port-Weiterleitungen** leitest du Ports über eine stehende Verbindung weiter.
- **Bekannte Hosts** zeigt Mimirs eigene Liste und was deine Dateien für die Hosts deiner Profile sagen. Meldet ein Host einen anderen Schlüssel, verbindet `ssh` mit den üblichen Einstellungen nicht. Vergleiche den Fingerabdruck auf einem zweiten Weg (Konsole des Hosts oder Verwalter). Erst wenn er stimmt, entfernst du den alten Eintrag.

Profile aus der Go-Version von Mimir holst du mit **Aus dem alten Mimir übernehmen**. Passwörter kommen nicht mit.

## tmux und Wiederaufnehmen

Mit tmux läuft ein Programm weiter, wenn Mimir endet oder die Verbindung abbricht. Mimir braucht tmux 3.2 oder neuer. Es benutzt einen eigenen tmux-Server, getrennt von deinen Sitzungen.

- Lokale Panes laufen in tmux, wenn es installiert ist. Ohne tmux enden ihre Programme mit Mimir.
- Auf einem Host regelt das der Schalter **Sitzungen in tmux auf dem Host halten** im Profil; er ist ab Werk an. Fehlt tmux dort, bietet Mimir **Installieren**, **Ohne tmux weiter** oder **Befehl kopieren** an. Ohne dein Ja installiert es nichts.
- Ohne tmux läuft auf dem Host dauerhaft nur deine Shell. Mimir führt dort kurze Befehle aus und legt für das Pane nichts an.

Beim nächsten Start öffnet Mimir die gemerkten Sitzungen wieder. Heißt ein Pane "nicht erreichbar", drücke Enter darin, um die Sitzung wieder aufzunehmen. Nach einem Neustart des Rechners können lokale Programme nicht weiterlaufen. Mimir öffnet dann eine neue Shell im alten Verzeichnis und sagt "neu gestartet".

## Kopieren und Einfügen

Die Regeln sind fest.

**Kopieren**

- Markieren kopiert sofort. Strg+Umschalt+C und das Kontextmenü tun es auch.
- Ein Mittelklick fügt das Markierte ein.
- Eine Zeile, die nur wegen der Breite umbricht, wird als eine Zeile kopiert. Leerzeichen am Zeilenende und Rahmenzeichen von Agenten-Boxen fallen weg.
- Hat ein Programm den Text selbst umgebrochen, hilft **Als eine Zeile kopieren**.
- **Ausgabe des letzten Befehls kopieren** steht im Kontextmenü.
- Ziehst du über den Rand, läuft die Auswahl in den Verlauf weiter.
- Benutzt ein Programm die Maus, markierst du mit Umschalt+Ziehen. Die Kopfzeile des Panes sagt das.

**Einfügen**

- Strg+Umschalt+V, Rechtsklick und Mittelklick fügen ein. Von selbst wird nichts abgeschickt.
- Steuerzeichen, die aus dem Einfügen ausbrechen könnten, werden entfernt.
- Kann ein Programm Eingefügtes nicht erkennen und hat der Text mehrere Zeilen, fragt Mimir zuerst: Nach deinem Ja läuft jede Zeile einzeln.
- Ein Bild aus der Zwischenablage oder eine Datei, die du auf ein SSH-Pane ziehst, wird nach `~/.cache/mimir/paste/` auf den Host geladen. Der Pfad steht dann in der Eingabezeile. Beim nächsten Hochladen löscht Mimir dort seine Dateien, die älter als sieben Tage sind. Bei lokalen Panes wird nur der Pfad eingefügt.

**Links**

- Strg+Klick öffnet eine Adresse. Bei verstecktem Ziel zeigt Mimir unten im Pane, wohin der Link wirklich führt.
- Verweise wie `!243` oder `#17` öffnet Mimir über das Git-Remote des Verzeichnisses, soweit es den Anbieter kennt.

Ein Host darf in deine Zwischenablage nur schreiben, wenn du es im Profil einschaltest (**Der Host darf in meine Zwischenablage schreiben**, ab Werk aus). Lesen darf er sie nie.

## Tresor

Der Tresor verschlüsselt Passwörter, Passphrasen und Schlüssel. Du öffnest die Seite mit Strg+Umschalt+K. Mimir funktioniert auch ohne Tresor.

### Anlegen

Tippe das Master-Passwort zweimal (mindestens zwölf Zeichen) und wähle **Tresor einrichten**. Das Master-Passwort wird nirgends gespeichert und lässt sich nicht wiederherstellen.

### Zugänge

- **Master-Passwort.**
- **Hardware-Schlüssel:** ein FIDO2-Schlüssel am USB-Anschluss (auch "Passkey auf einem USB-Schlüssel"), mit PIN und Berührung. Passkeys im Browser oder auf dem Handy gehen im MVP nicht.

Jeder Zugang öffnet den Tresor für sich. Mit **Hardware-Schlüssel hinzufügen** legst du einen an.

**Empfehlung:** Richte zwei Hardware-Schlüssel ein, zwei verschiedene Geräte, an verschiedenen Orten.

Dasselbe Gerät lässt sich nicht zweimal eintragen: Beim Hinzufügen fragt Mimir den Schlüssel zuerst für jeden Hardware-Schlüssel, der schon ein Zugang ist. Er kann dabei jedes Mal eine Berührung verlangen. Danach folgen die Berührungen, mit denen er ein Zugang wird.

**Jeder Zugang berechtigt.** Mit dem Master-Passwort oder mit einem Hardware-Schlüssel, der schon ein Zugang ist, kannst du einen weiteren Schlüssel hinzufügen oder ein Master-Passwort setzen. Der Tresor muss dafür offen sein. Im Formular wählst du unter **Beweisen mit**, womit.

Einen Schlüssel mit einem anderen hinzufügen:

1. Wähle **Hardware-Schlüssel hinzufügen** und den Schlüssel, der schon ein Zugang ist. Gib seine PIN ein, wähle **Mit diesem Schlüssel beweisen** und berühre ihn.
2. Ziehe ihn ab und stecke den neuen an. Es darf nur ein Schlüssel angesteckt sein. Du hast etwa zwei Minuten und drei Versuche. Gib Name und PIN ein und wähle **Diesen Schlüssel hinzufügen**.

Ein Master-Passwort mit einem Schlüssel setzen: **Master-Passwort setzen** (wenn der Tresor keines hat) oder **Ändern** in seiner Zeile, dann der Schlüssel als Beweis. Hat der Tresor schon eines, muss vorher jeder Hardware-Schlüssel einmal antworten. Das Formular bietet das für jeden Schlüssel an und fragt erst danach nach dem Passwort; ebenso beim Entfernen eines Zugangs und bei der Übernahme ins neue Format.

**Sind zwei Hardware-Schlüssel als verschiedene Geräte bekannt, empfiehlt Mimir, das Master-Passwort zu entfernen.** Von selbst entfernt Mimir nichts; du tust es in der Zeile des Master-Passworts. Vorher:

1. Lege einen Export an (**Tresor exportieren**).
2. Halte beide Schlüssel bereit; jeder muss einmal antworten.
3. Verwahre sie danach an verschiedenen Orten.

Danach öffnen nur noch die Schlüssel den Tresor. Sind alle verloren oder gesperrt, sind die Geheimnisse für immer verloren: **Schlüssel weg = Daten weg.** Ist noch einer übrig, setze gleich ein neues Master-Passwort oder füge einen neuen Schlüssel hinzu, und entferne dann den verlorenen.

**Master-Passwort vergessen, alle Schlüssel noch da:** Öffne den Tresor mit einem Schlüssel. Lass unter **Ein neuer Schlüssel für den Tresor** jeden Schlüssel einmal antworten. Wähle dann beim Master-Passwort **Ändern** und als Beweis einen Schlüssel.

**Schlüssel verloren, Master-Passwort bekannt:** Lass die übrigen Schlüssel antworten und wähle **Entfernen** in der Zeile des verlorenen.

**Beides zugleich**, oder mehrere Schlüssel verloren: **Nur behalten, was da ist.**

1. Öffne den Tresor mit einem Zugang, den du noch hast.
2. Lass unter **Ein neuer Schlüssel für den Tresor** jeden Schlüssel antworten, den du noch hast. Was nicht antwortet, wird entfernt.
3. Wähle **Nur behalten, was da ist** und den Beweis. Setze ein neues Master-Passwort, wenn nur ein Schlüssel bliebe; die Seite sagt, ob es nötig ist.
4. Lies, welche Zugänge entfernt werden, und bestätige. Das lässt sich nicht rückgängig machen.
5. Füge gleich einen zweiten Schlüssel hinzu, wenn du weniger als zwei hast.

Steht auf der Seite, dass Mimir von deinen Schlüsseln nicht weiß, ob sie verschiedene Geräte sind, wurden sie vor dieser Prüfung hinzugefügt. Entferne sie bis auf einen und füge sie wieder hinzu. Bis dahin bleibt das Master-Passwort.

**Es gibt im MVP keine Sicherung des ganzen Tresors.** **Tresor exportieren** schreibt nur die Passwörter und Passphrasen der SSH-Profile in eine verschlüsselte Datei. Schlüssel, Zugänge und Profile sind nicht darin. **Export importieren** liest so eine Datei und zeigt vorher, was sich ändert.

### Sperren

**Tresor verschließen** sperrt sofort. Von selbst sperrt er sich nach 30 Minuten ohne Benutzung (wählbar: 5, 15, 30, 60 Minuten oder nur bei Bildschirmsperre und Ruhezustand). Eine Anmeldung, die ein Geheimnis liest, ist keine Benutzung. Er sperrt auch bei Bildschirmsperre und Ruhezustand. Manche Sperrprogramme melden sich nicht; dann sperrt nur die Zeit. „Nur bei Bildschirmsperre und Ruhezustand“ gilt deshalb erst, wenn Mimir in diesem Lauf eine Bildschirmsperre gehört hat; bis dahin sperrt er sich auch nach 30 Minuten. Die Seite sagt, was in diesem Lauf bemerkt wird. Nach falschen Master-Passwörtern musst du immer länger warten.

### Löschen

**Tresor löschen** verlangt noch einmal einen Zugang und den Namen des Tresors. Alles darin ist dann weg, auch die Aufzeichnung der Agenten, die mit ihm versiegelt war. Ab dann wird sie unverschlüsselt geschrieben, und Einträge, die Rechte geben, warten nach jedem Start auf deine Bestätigung, bis es wieder einen Tresor gibt.

### Was der Tresor noch ändert

Mit einem Tresor gelten Regeln und andere Einträge, die Rechte geben, nur mit seinem Siegel. Ist er zu, gilt das Strenge: Regeln gelten nicht, Profile zählen als Server, manche Panes sind für KI-Clients verborgen. Nach dem Einrichten bestätigst du auf der Seite **KI**, was schon da war.

## KI-Zugriff

Ein Agent wie Claude Code kann das laufende Mimir benutzen, über den MCP-Server `mimir mcp`. Eine in Mimir eingebaute KI gibt es im MVP nicht.

### Einrichten

1. Öffne die Seite **KI**.
2. Lege unter **Clients mit Schlüssel** einen Client an: ein Name und die höchste Stufe, die er benutzen darf. Bestätige in der Leiste. Mimir schreibt seinen Schlüssel in eine Datei, die nur du lesen kannst. Richte den Tresor am besten vorher ein, denn danach legst du die Clients neu an.
3. Schalte **KI-Clients dürfen sich mit Mimir verbinden** ein und bestätige in der Leiste.
4. Kopiere den Befehl dieses Clients und führe ihn einmal in einem Terminal aus. Er sieht so aus:

```sh
claude mcp add mimir -- /home/du/.local/bin/mimir mcp --key-file /pfad/zum/schluessel
```

Ohne den Schlüssel eines Clients kommt niemand herein. Gib jedem Agenten einen eigenen: Du kannst ihn einzeln auf eine Stufe begrenzen und entfernen; das trennt ihn sofort. Solange dein Tresor gesperrt ist, meldet sich kein Client neu an. Gib den Schlüssel nie in ein Pane ein.

Der Zugang wird nicht gespeichert: Nach jedem Start ist er aus. Eine Stufe, die du ausschaltest, bleibt aus, bis du sie wieder einschaltest; mehr als ab Werk merkt sich Mimir nicht. Auf der Seite KI siehst du auch, wer verbunden ist, und kannst alle trennen.

### Stufen

| Stufe | Die KI darf | Ab Werk |
| --- | --- | --- |
| 1 Lesen | Panes auflisten und lesen, sehen, wer wartet | an |
| 2 Navigieren | Panes öffnen, anordnen, nach vorn holen, trennen; Links im Browser öffnen (gefragt, außer du hast den Host erlaubt) | an |
| 3 Schreiben | Text in ein Pane setzen, ohne Enter | aus |
| 4 Ausführen | Befehle und Enter senden, Panes schließen, verbinden, Ports weiterleiten, Sitzungen beenden | aus |

Die Stufen 1 und 2 gelten, sobald der Zugang an ist, außer du hast sie ausgeschaltet. Hast du einen Tresor, gilt nach dem Start höchstens Stufe 1, bis du ihn öffnest. Auf der Seite KI steht jedes Werkzeug unter seiner Stufe. Du kannst für ein einzelnes Pane eine niedrigere höchste Stufe setzen.

Die Stufen schaltest du nicht einzeln. **"KI darf arbeiten"** (Strg+Umschalt+T, Menü eines Panes, oben auf der Seite KI) fragt einmal, nennt alles, was dafür aus ist (den Zugang und jede Stufe), und schaltet es nach deinem Ja zusammen ein: alles oder nichts. Passt die Frage nicht ganz ins Fenster, blättere mit dem Mausrad bis zum Ende; erst dann erscheint das Ja. Dann ist jedes Pane offen, das du nicht geschlossen hast, auch eines, das ein KI-Client öffnet, und gefragt wirst du dort nur noch bei der festen Liste. Fragt ein Agent im Pane selbst etwas, kann eine KI mit Enter antworten; hält Mimirs prüfender Hook den Aufruf eines Agenten an, steht die Frage unten im Fenster, und auch eine KI aus einem anderen Pane darf dort antworten, nie für sich selbst und nie mit Ja zu dem, was dir vorbehalten ist (`/` oder `~` löschen, SSH-Schlüssel, der Tresor). Ausschalten nimmt alles zurück, was dieses Ja eingeschaltet hat, auch den Zugang. Soll eine KI **nur lesen**, lass den Schalter aus, wähle auf der Seite Einstellungen die Vorlage "Nur zusehen" und schalte unter "Details" den Zugang ein. Unter "Details zeigen" steht, welche Stufe an ist, seit wann und warum. "Alle Stufen ausschalten" steht auch dort und gilt sofort und ohne Frage, für alle vier Stufen, auch für Stufe 1, und in jedem Fenster von Mimir. Sie bleiben aus, auch nach einem Neustart, bis du sie wieder einschaltest. Nach jedem Start von Mimir sind "KI darf arbeiten" und die Stufen 3 und 4 aus.

Hast du einen Tresor, muss er offen sein, damit du eine Stufe wieder einschalten kannst, die du ausgeschaltet hast, auch Stufe 1. Hast du ihn seit dem Start noch nicht geöffnet, gilt das für jede Stufe über 1.

### Bestätigungen

Bei Aufrufen der Stufe 4 fragt Mimir unten im Fenster: wer, was, in welchem Pane. Auch manche Aufrufe darunter fragen, zum Beispiel Text in ein Pane, dessen Shell nicht nachweislich wartet.

- **Einmal erlauben** (Strg+Umschalt+Y) oder ablehnen (Strg+Umschalt+N).
- Je nach Werkzeug auch für dieses Pane oder immer erlauben.
- Ohne Antwort gilt nach 120 Sekunden Nein.
- Das Ja geht erst, wenn du den ganzen Text gesehen hast.
- **Ausblenden** (Strg+Umschalt+J) beantwortet nichts. Die Zeit läuft weiter; Strg+Umschalt+Alt+J holt die Frage zurück.
- Keine Frage nimmt dir die Tastatur: Du kannst in jedem Pane weiterschreiben.
- Der Client heißt so, wie du ihn genannt hast.

Für Befehle (`run_command`) gilt:

- Gefährliches wird gefragt, auch `rm` und, außer im Entwicklermodus mit SSH, `ssh`. Mimir erkennt es an einer Liste von Mustern, nicht alles.
- Befehle mit Verkettung oder Umleitung werden gefragt.
- Ein einfacher Befehl, den eine Regel deckt, läuft ohne Frage.
- Nennt ein Befehl SSH-Dateien oder private Schlüssel, wird er abgelehnt. Wer den Namen versteckt, kommt daran vorbei.

### Listen und Schalter

Auf der Seite KI stehen die gefährlichen Muster, die dauerhaften Erlaubnisse (mit **Entfernen**) und die **Freigabe-Sets**. Ein Set ist eine benannte Liste erlaubter Befehle, zum Beispiel "Review, nur lesen". Du schaltest es je Pane ein oder nennst es im SSH-Profil.

Der **Entwicklermodus** gibt ganze Arten von Handlungen frei, zurzeit SSH. Er ist ab Werk aus. Ist er an, sagt das Fenster es dauerhaft.

Den früheren Schalter **einfache Befehle ohne Frage** gibt es nicht mehr; was er tat, tut "KI darf arbeiten". War er in einem Pane noch an, gilt er dort weiter, bis du auf der Seite KI am Pane "Wieder fragen" wählst.

### Vorlagen

Auf der Seite **Einstellungen** wählst du mit einer Vorlage, was KI-Clients auf diesem Rechner dürfen und wie oft Mimir dich fragt:

- **Nur zusehen:** Eine KI liest, was du nicht isolierst.
- **Produktion: alles fragt:** Jede Handlung wartet auf dein Ja, auch was du früher erlaubt hast.
- **Alltag:** Befehle fragen, außer denen, die du schon erlaubt hast.
- **Offene Entwicklung:** wie „Alltag“, und das Verbinden mit deinen Hosts und ein schlichtes ssh dorthin fragen nicht mehr, bis zum nächsten Start.

Mimir zeigt vorher, was sich ändert. Strengeres gilt mit dem Klick. Was öffnet, braucht ein Ja zur ganzen Liste und, wenn du einen Tresor hast, den offenen Tresor. Den KI-Zugang schaltet keine Vorlage ein. Du kannst den aktuellen Stand als eigene Vorlage speichern.

### Geschlossene (isolierte) Panes

Im Kopf jedes Panes steht, ob es für KI **offen** oder **geschlossen** ist. Ein Klick auf "offen" schließt es sofort; ein Klick auf "geschlossen" fragt dich, bevor es wieder offen ist. Ein geschlossenes, also isoliertes Pane gibt Mimir keinem KI-Client: kein Lesen, kein Tippen, keine Aufzeichnung davon. Ein Client, der darin läuft, wird abgewiesen. Clients erfahren nur, wie viele isolierte Panes es gibt.

- Schließen: das Wort "offen" im Kopf des Panes, Strg+Umschalt+I oder "Für KI schließen" im Kontextmenü. Das wirkt sofort.
- Öffnen: dieselben drei Wege. Du bestätigst mit einem Klick in der Leiste.
- Panes eines Server-Profils beginnen isoliert.

Ein Agent, den du selbst in einem isolierten Pane startest, liest dort weiter, was er liest. Die Isolation betrifft nur den Weg über Mimir.

Ein Befehl in einem Pane ohne Box ist ein Programm von dir wie jedes andere. Er kann ein isoliertes Pane weiter erreichen: über tmux, über sein Terminal oder über seine Prozesse. Aus einem Pane mit Box sind diese Wege zu ("Worin Panes laufen"). Mimir fragt bei jedem solchen Befehl, den es sieht und erkennt, und nennt den Grund. Wo kein Hook prüft (Hooks aus, ein Agent, den Mimir nicht prüft, ein autonomer Host), fragt niemand. Muss ein Pane vor einem Agenten sicher sein, lass den Agenten unter einem anderen Nutzer, auf einem anderen Host oder in einem Container laufen. Was dieser Rechner dazu erlaubt, steht auf der Seite **KI** neben der Regel.

Hast du einen Tresor, beginnt nach jedem Start von Mimir jede tmux-Sitzung von früher isoliert. Ein KI-Client, der in einer solchen Sitzung läuft, wird abgewiesen, bis du sie geöffnet und ihre Isolation aufgehoben hast.

## Hooks

Hooks sind Befehle, die Claude Code bei Ereignissen aufruft. Mit Mimirs Hooks siehst du zuverlässiger, was ein Agent tut und wann er wartet. Hooks gibt es nur für Claude Code. Du richtest sie je Rechner und je SSH-Profil ein, nicht je Pane. Mimir ordnet jedes Ereignis dann selbst seinem Pane zu.

Drei Dinge lassen sich getrennt schalten:

- **Melden:** was der Agent tut. Ohne Texte aus der Sitzung.
- **Prüfen:** vor einem Werkzeugaufruf. Aufrufe, die SSH-Schlüssel oder Mimirs Verzeichnisse nennen, werden abgelehnt; bei `rm`, `ssh` und den gefährlichen Mustern, die Mimir kennt, wird gefragt. Mimir hält den Aufruf dafür an und fragt unten in seinem Fenster; der Agent wartet bis zu fünf Minuten auf deine Antwort, danach ist es ein Nein. In Panes mit tmux und auf SSH-Hosts steht dieselbe Frage auch im Terminal: Antwortest du im Fenster, drückt Mimir dort die Taste für dich. Das tut es nur, wenn es sicher ist, dass genau dieser Dialog vorn steht. Arbeiten mehrere Unteragenten zugleich, fragt der Agent noch etwas anderes oder hast du schon etwas in die Zeile getippt, sagt die Frage im Fenster, dass du im Terminal selbst antworten musst. Der Hook erlaubt nur, wozu du (oder eine zugelassene KI in einem anderen Pane) Ja gesagt hast. Richte ihn nach dem Update einmal neu ein, hier und auf jedem SSH-Host: Ein alter Eintrag fragt nur im Terminal.
- **Aufzeichnen:** was der Agent getan hat.

**Wichtig:** Ob ein Ablehnen oder Fragen des prüfenden Hooks in einem echten Claude Code so wirkt wie beschrieben, ist noch nicht erprobt. Verlass dich nur so weit darauf, wie du es selbst gesehen hast.

### Auf diesem Rechner

Die Seite **Hooks** zeigt zwei Dateien: deine `~/.claude/settings.json` und Mimirs eigene. **Empfohlene Hooks einrichten** schreibt in die gewählte Datei, **Empfohlene Hooks entfernen** nimmt genau diese Einträge wieder heraus. Mit Mimirs Datei startest du Claude Code über den gezeigten Befehl (`claude --settings …`); deine eigene Datei bleibt dann unberührt. Du kannst die Einträge auch einzeln ändern. Geschrieben wird nur, wenn du es auslöst.

### Über SSH

1. Schalte im Profil **Hooks dieses Hosts an Mimir melden** ein. Für das Prüfen zusätzlich **Hooks prüfen auch**.
2. Verbinde. Wähle **Auf dem Host einrichten**, oder **Einrichten** im Angebot, das im Pane erscheint.
3. Mimir zeigt, was es wohin schreibt. Erst **Ja, genau so schreiben** ändert etwas.

Auf dem Host braucht es `perl` oder `python3`. Mimir legt dort `~/.mimir-rs` an und ändert `~/.claude/settings.json`; die vorige Fassung bleibt als `settings.json.mimir-backup` und, wenn die Hooks prüfen, eine kleine Notiz `settings.json.mimir-rules`. **Entfernen** auf der Seite Hooks nimmt Mimirs Einträge wieder heraus.

Im Profil sagst du auch, ob die Agenten dort **selbständig (autonom)** arbeiten. Ist Mimir nicht erreichbar, fragt Claude Code auf einem persönlichen Host nach. Auf einem autonomen Host entscheiden die Regeln von Claude Code; nur SSH-Dateien, Mimirs Verzeichnisse und die Sperrliste bleiben gesperrt. Eigene **Sperrlisten** legst du auf der Seite Hooks an.

### Aufzeichnung der Agenten

Es gibt drei Stufen, je Profil und für diesen Rechner: **Aus**, **Was getan wurde** (Vorgabe bei der Einrichtung) und **Mit Prompts und Antworten**. Die dritte schaltest du selbst ein; solche Texte können Geheimnisse enthalten.

Den **Verlauf** öffnest du mit Strg+Umschalt+H. Ohne Tresor liegt er unverschlüsselt auf deinem Rechner, und jedes Programm unter deinem Nutzer kann ihn lesen. Mit Tresor ist verschlüsselt und nur bei offenem Tresor lesbar, was ab dann aufgezeichnet wird. Auch isolierte Panes werden aufgezeichnet; Mimir gibt das keiner KI. Einträge von einem Host sind nicht bewiesen. Was du in eine Shell tippst, wird nicht aufgezeichnet, Prompts an den Agenten nur in der dritten Stufe; die Ausgabe der Werkzeuge nie.

## Protokoll

Die Seite **Protokoll** (Strg+Umschalt+L) zeigt, was KI-Clients getan haben: Zeit, Client, Werkzeug, Pane, Stufe und Ergebnis. Dazu, was du an ihrem Zugang und an den Hooks geschaltet hast, und jede Handlung am Tresor. Du kannst filtern und suchen.

Nie darin steht, was ein Client getippt oder ausgeführt hat, und nichts, das ein Pane zeigt. Von einem Link, den ein Client öffnen wollte, steht nur darin, zu welchem Host er führt und ob ein Pfad oder eine Abfrage dabei war. Mimir schreibt keine Terminal-Ausgabe und keine Eingaben auf die Platte. Eine Ausnahme: Prompts und Antworten, wenn du ihre Aufzeichnung einschaltest.

## Einstellungen und was Mimir wo speichert

Die Seite **Einstellungen** nennt jede Datei und jedes Verzeichnis mit seinem Zweck. Sie zeigt auch die installierte Version, die verwendeten Pakete und womit dieser Lauf gestartet wurde.

| Was | Wo (Vorgabe) |
| --- | --- |
| Programme `mimir`, `mimir-hook` | `~/.local/bin/` |
| Profile, Regeln, Namen, Ordner, Sitzungsliste | `~/.local/share/mimir-rs/` |
| Tresor | `~/.local/share/mimir-rs-vault/` |
| Aufzeichnung der Agenten | `~/.local/share/mimir-rs-record/`, daneben `mimir-rs-record.limits.json` |
| Schlüssel der KI-Clients (unverschlüsselt, nur für dich lesbar) | `~/.config/mimir-rs/client-keys/` |
| Protokoll, Aufteilung des Fensters | `~/.local/state/mimir-rs/` |
| Sockets, solange Mimir läuft | `$XDG_RUNTIME_DIR/mimir-rs/` |

Einstellungen wie `rendering` (Zeichnen) und `persistence` (tmux) ändert man zurzeit in ihren Dateien von Hand; sie gelten ab dem nächsten Start.

**Fensterleiste** (Einstellung `window_bar`, auf der Seite Einstellungen zu wählen, gilt sofort): Wo das Fenstersystem es zulässt, zeichnet Mimir die Leiste des Fensters selbst; die Tabs der Agenten stehen dann an ihrer Stelle, am Ende Minimieren, Maximieren und Schließen. "Leiste des Systems" holt die Leiste des Betriebssystems zurück, die Tabs stehen dann darunter. Die Vorgabe "Automatisch" lässt unter Wayland die Leiste des Systems stehen, solange Mimir in Software zeichnet (zum Beispiel auf dem Raspberry Pi): Ohne sie müsste das Fenster bei jedem Tastendruck seinen ganzen Grund malen. Der Abschnitt sagt, was gerade gilt und warum.

## Fehlersuche

| Meldung oder Bild | Was tun |
| --- | --- |
| Mimir startet nicht, "Keine Anzeige" | Aus der Desktop-Sitzung starten. |
| Flackern oder stehende Zeilen beim Scrollen | `mimir --render software`; Paket `mesa-vulkan-drivers` installieren. |
| Spalten stehen nicht untereinander | Paket `fonts-dejavu-core` installieren. |
| Programme enden mit Mimir | tmux 3.2 oder neuer installieren. |
| `sudo` geht in einem Pane nicht | Das Pane läuft in einer Box. Seite **Einstellungen**, "Ein Pane ohne Box öffnen". Ab Werk laufen nur Panes in einer Box, die ein KI-Client geöffnet hat. |
| Pane "nicht erreichbar" | Enter drücken. |
| `ssh` fragt trotz gespeichertem Passwort im Pane | Ist der Tresor offen? Ist OpenSSH mindestens 8.5? Die Zeile über dem Pane nennt eine störende SSH-Einstellung. |
| Der Tresor bleibt in diesem Lauf zu | Mimir wurde mit `LD_PRELOAD`, `LD_AUDIT` oder `LD_LIBRARY_PATH` gestartet. Ohne diese Variable starten. |
| Mimir kann sein Datenverzeichnis nicht benutzen | Der Hinweis im Fenster nennt den Befehl, der es behebt; geschlossen steht er noch auf der Seite Einstellungen. Bis dahin gilt überall das Strengste, und vieles wird nicht gespeichert. |
| "Ein anderes Mimir läuft schon" | Das zweite Fenster merkt sich keine Sitzungen. Für ein eigenes zweites Mimir `--instance` benutzen. |
| Hooks an, aber keine Ereignisse | Seite Hooks ansehen; sie nennt den Grund. Oft verbietet der Server die Weiterleitung von Sockets. |
| Die Installation wird abgelehnt | Siehe [`INSTALL.md`](INSTALL.md), "Wenn etwas schiefgeht". |

Ein Sicherheitsproblem meldest du über das Issue-System des Projekts; Adresse folgt mit der Veröffentlichung. Siehe [`SICHERHEIT.md`](SICHERHEIT.md).
