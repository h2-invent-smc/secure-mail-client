<p align="center"><img src="docs/bilder/header.png" alt="Secure Mailclient: E-Mail, Kalender und Kontakte für macOS, Windows und Linux, auf dem Gerät nichts im Klartext" width="100%"></p>

# Secure Mailclient

Ein Desktop-Client für macOS, Windows und Linux für E-Mail (IMAP/SMTP), Kalender (CalDAV) und Kontakte (CardDAV). Alle Daten liegen auf dem Gerät ausschließlich verschlüsselt.

> **Status:** frühe Entwicklung (Stufe 1, Prototyp). Nicht für echte Daten verwenden.

Alle Bilder zeigen die App mit synthetischen Beispieldaten (Adressen unter `example.org`, `example.com`, `example.net`).

## Funktionen im Überblick

### Navigation: Status und Neues auf einen Blick

![Navigation als Liste oben in der Seitenleiste: Mail, Kalender, Kontakte, Telefon und Chat mit grünen Punkten und blauen Zahlen](docs/bilder/navigation-liste.png)

- **Leiste ganz links** (Standard, siehe die folgenden Bilder) oder **Liste in der Seitenleiste** (oben), wählbar unter Einstellungen → Darstellung.
- **Blaue Zahl:** ungelesene Nachrichten in den Posteingängen, verpasste Anrufe seit dem letzten Ansehen der Anrufliste, ungelesene Chat-Nachrichten.
- **Punkt:** Zustand der Verbindung, bei Mail zum Relay (nur wenn einer eingestellt ist), sonst zum Telefonanbieter und zum Matrix-Server.

### Mail: alle Konten in einer Ansicht

![Navigation als Leiste ganz links, gemeinsamer Posteingang mit zwei Konten, geöffnete verschlüsselte und signierte Nachricht](docs/bilder/posteingang-hell.png)

- **Gemeinsamer Posteingang** mit Kontofarben und Filter je Konto, Favoriten, Labels und markierten Nachrichten.
- **Verschlüsselte Nachrichten** zeigen in der Liste nie eine Vorschau. Geöffnet stehen Verschlüsselung und Signatur als Status außerhalb des Inhalts („Verschlüsselt (OpenPGP). Betreff geschützt.“, „Gültig signiert von …“).
- **Drei Spalten** wie gewohnt: Ordner, Liste, Lesebereich. Liste verstellbar, Lesebereich einklappbar, alles per Tastatur bedienbar.

### HTML nur abgeschottet, Links erst nach Bestätigung

![HTML-Ansicht im abgeschotteten Rahmen, darüber die Linkliste mit Bestätigung](docs/bilder/html-ansicht.png)

Standard ist reiner Text. Die HTML-Fassung wählst du je Nachricht. Der Kern bereinigt sie und zeigt sie in einem Rahmen ohne Skripte, Formulare und Netzzugriff. Fremde Bilder lädt er nur auf Wunsch. Links sind im Inhalt nicht anklickbar: Ihre Ziele stehen nummeriert darüber und öffnen sich erst nach Bestätigung im Systembrowser.

### Schreiben mit OpenPGP

![Antwort auf eine verschlüsselte Nachricht: Empfänger als Chips, Status „Verschlüsselt“, Schlüssel der Empfänger](docs/bilder/verfassen.png)

- **Automatisch verschlüsseln**, wenn alle Empfänger (auch Bcc) einen gültigen Schlüssel haben. Der Status steht neben dem Betreff, die Schlüssel der Empfänger unter dem Text.
- **Antworten auf verschlüsselte Nachrichten** gehen nur verschlüsselt hinaus.
- **Empfänger als Chips**, per Ziehen oder Menü zwischen An, Cc und Bcc verschiebbar. Ein Klick ins Feld lässt vorhandene Adressen als Chips stehen, getippt wird immer dahinter. Absender und Alias wählbar, HTML-Editor oder „Nur Text“, Anhänge per Systemdialog oder Ziehen.
- **Entwürfe** liegen im Tresor; Entwürfe aus dem Entwurfsordner des Servers lassen sich ebenfalls bearbeiten.

### Ordnen per Kontextmenü und Ziehen

![Kontextmenü einer Nachricht: „In Ordner verschieben“ mit den Ordnern beider Konten, Ziel „Rechnungen“ im Konto „Privat“](docs/bilder/kontextmenue.png)

Rechtsklick, Kontextmenü-Taste oder Umschalt+F10: gelesen/ungelesen, markieren, in einen Ordner verschieben, löschen, auch für eine Mehrfachauswahl. Nachrichten lassen sich außerdem auf einen Ordner der Seitenleiste ziehen. Beides geht auch in Ordner eines anderen Kontos; das Untermenü ist nach Konten gegliedert. Regeln sortieren neue Nachrichten automatisch.

### Makros: mehrere Schritte mit einem Klick

![Zwei ausgewählte Rechnungen, Kontextmenü „Makro anwenden (2)“ mit den Makros „Rechnung erledigen“, „Später lesen“ und „Werbung“](docs/bilder/makro-anwenden.png)

![Einstellungen, Reiter Regeln & Makros: Makro „Rechnung erledigen“ mit den Schritten Antwort senden, Weiterleiten, Label setzen und In Ordner verschieben](docs/bilder/makros.png)

- **Schritte:** gelesen oder ungelesen, markieren, Label setzen, Antwort senden, weiterleiten, in einen Ordner verschieben (auch in ein anderes Konto), als Spam. Anlegen unter Einstellungen → Regeln & Makros.
- **Anwenden** auf eine oder mehrere Nachrichten: Kontextmenü, Blitz über der Nachricht oder Auswahlleiste. Anders als Regeln laufen Makros nie von selbst.
- **Vor dem Senden fragt die App nach** und nennt die Zahl der E-Mails. Makros mit Versand gehen für höchstens 100 Nachrichten auf einmal.
- **Verschoben wird zuletzt** und nur, wenn der Server die E-Mails angenommen hat. Antworten und Weiterleitungen verschlüsselter Nachrichten gehen nur verschlüsselt hinaus.

### Kalender und Kontakte

<table>
<tr>
<td width="50%"><img src="docs/bilder/kalender.png" alt="Wochenansicht des Kalenders mit drei Kalendern"></td>
<td width="50%"><img src="docs/bilder/termin.png" alt="Termin mit Ort, Erinnerung und Teilnehmerstatus"></td>
</tr>
<tr>
<td colspan="2"><img src="docs/bilder/kontakte.png" alt="Kontaktliste und Kontakt mit OpenPGP-Schlüssel"></td>
</tr>
</table>

- **Eigene CalDAV/CardDAV-Konten**, unabhängig von den Mailkonten. Monats-, Wochen- und Tagesansicht, Farben je Kalender, Erinnerungen.
- **Meetling-Konferenzen** direkt im Termin erstellen; Link und Einwahl stehen in der Notiz ([docs/meetling.md](docs/meetling.md)).
- **Ohne Verbindung** werden Änderungen im Tresor vorgemerkt und später gesendet. Änderungen vom Server werden je Feld zusammengeführt; nur echte Widersprüche zeigen beide Fassungen.
- **Einladungen** (`.ics`) zusagen, vorbehaltlich zusagen oder absagen; die Antwort geht nur an den Organisator.
- **Kontakte** mit OpenPGP-Schlüssel (vCard `KEY`), übernehmbar in den Schlüsselbund.

### Telefon

![Reiter Telefon mit Anrufliste, Schnellfilter „Verpasst“, eingehendem Anruf und Wähltasten, links unten grüner Punkt „SIP verbunden“](docs/bilder/telefon.png)

![Nummer aus der Anrufliste als Kontakt speichern: neuer Kontakt oder zu vorhandenem hinzufügen, mit Art der Nummer und Adressbuch](docs/bilder/nummer-speichern.png)

![E-Mail mit zwei Telefonnummern in der Signatur, darüber je ein Knopf zum Anrufen](docs/bilder/nummer-in-mail.png)

![Verschlüsseltes Gespräch mit Vergleichscode und den Knöpfen „Code ist gleich“ und „Code weicht ab“, dahinter ein Kontakt mit dem Schalter „Anrufe nur Ende-zu-Ende verschlüsselt“](docs/bilder/telefon-ende-zu-ende.png)

![Einstellungen, Reiter Telefon: Schalter „Telefon anzeigen“, darunter der SIP-Zugang über TLS mit verschlüsselten Gesprächen und grünem Punkt „SIP verbunden“](docs/bilder/telefon-einstellungen.png)

- **SIP-Telefon** für den eigenen Anbieter: anrufen, annehmen, stummschalten, Tasten senden. Nummern und Namen kommen aus den Kontakten.
- **Eingehende Anrufe** klingeln und erscheinen als Mitteilung, auch bei gesperrter App. Gesperrt steht dort nur die Nummer, nie der Name des Kontakts.
- **Verpasste Anrufe:** Der Schnellfilter „Verpasst“ blendet alle anderen Anrufe aus.
- **Nummern speichern:** Unbekannte Nummern aus der Anrufliste, gewählte wie eingegangene, lassen sich als neuer Kontakt oder bei einem vorhandenen Kontakt speichern.
- **Nummern aus E-Mails anrufen:** `tel:`-Links und Nummern nach „Tel.“, „Telefon“ oder „Mobil“ stehen als Knopf über der Nachricht; ein Klick ruft an.
- **Programm für `tel:`-Links:** Klicks auf Telefonnummern in anderen Programmen und im Browser öffnen das Wählfeld mit der Nummer. Gewählt wird erst mit „Anrufen“.
- **Status auf einen Blick:** Am Reiter Telefon, links unten im Telefon, in den Einstellungen und auf dem Sperrbildschirm zeigt ein Punkt den Zustand: grün verbunden, gelb wird verbunden, rot getrennt mit Grund. Der Relay-Status steht als Punkt am Bereich Mail, in der Fußzeile von Mail, Kalender und Kontakten sowie auf dem Sperrbildschirm.
- **Telefon ausblenden:** Wer es nicht braucht, schaltet es in den Einstellungen ab. Dann fehlt der Reiter, und die App meldet sich nicht beim Anbieter an. Auch der Relay kann das vorgeben.
- **Verschlüsselt, wenn der Anbieter es kann:** Verbindung über TLS (Standard), wahlweise TCP oder UDP, mit TLS auf Wunsch auch das Gespräch (SRTP). Ohne TLS und SRTP ist beides auf dem Weg zum Anbieter mitlesbar.
- **Ende-zu-Ende verschlüsselt sprechen:** zwischen zwei Secure Mail Clients, unabhängig vom Anbieter. Im Gespräch per Knopf oder für einen Kontakt dauerhaft einschalten. Beide vergleichen einen kurzen Code und bestätigen ihn; weicht er ab, geht das Mikrofon aus. Kommt die Verschlüsselung nicht zustande, wird nie von selbst unverschlüsselt weitergesprochen. Der Schlüsseltausch ist zusätzlich mit ML-KEM-768 gegen spätere Quantencomputer geschützt.
- **Direkt zum Anbieter**, nicht durch den Relay. Mikrofon, Lautsprecher und Klingelton sind wählbar. Der Relay kann den Zugang samt Verschlüsselung vorgeben ([docs/telefon.md](docs/telefon.md)).

### Chat (im Aufbau)

![Bereich Chat: links oben „Neuer Chat“, daneben Suche über die ganze Breite der Raumliste mit Profilbildern, Vorschau und Zählern, rechts der Verlauf des Raums „Team Matrix“ mit Nachrichten, Reaktionen und der Tippanzeige „Ben Schulz schreibt“](docs/bilder/chat.png)

<table>
<tr>
<td width="50%"><img src="docs/bilder/chat-emojis.png" alt="Emoji-Auswahl über dem Eingabefeld mit Suche und Gruppen"></td>
<td width="50%"><img src="docs/bilder/chat-einstellungen.png" alt="Einstellungen, Reiter Chat: Sicherheit des Geräts, Schalter „Über den Relay verbinden“ und „Verbunden bleiben“ für den gesperrten Zustand"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/chat-markdown.png" alt="Formatierte Chat-Nachrichten mit Codeblock, Aufzählung und einem Link, dessen Adresse vor dem Öffnen bestätigt wird"></td>
<td width="50%"><img src="docs/bilder/chat-weiterleiten.png" alt="Dialog „Nachricht weiterleiten“ mit Chats, Kontakten und dem Hinweis auf ein nicht verschlüsseltes Ziel"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/chat-erwaehnung.png" alt="Liste der Mitglieder nach dem Tippen von „@“ im Eingabefeld, oben der Knopf „5 ungelesene Nachrichten“"></td>
<td width="50%"><img src="docs/bilder/chat-suche.png" alt="Suche nach „mailclient“: Treffer mit Absender, Raum und markierter Fundstelle, rechts der Verlauf an der gefundenen Stelle"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/chat-vergleich.png" alt="Dialog „Gerät bestätigen“ mit sieben Symbolen und den Antworten „Ja, sie sind gleich“ und „Nein, sie sind anders“"></td>
<td width="50%"><img src="docs/bilder/chat-sicherheit.png" alt="Einstellungen, Reiter Chat, Karte „Sicherheit“: Gerät noch nicht bestätigt, Vergleich, Schlüssel eingeben und Liste der Geräte"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/chat-dateien.png" alt="Verlauf mit Bild, erster Seite eines PDF und einer Datei zum Speichern, darunter zwei ausgewählte Dateien vor dem Senden"></td>
<td width="50%"><img src="docs/bilder/chat-pdf.png" alt="Große Ansicht eines PDF mit Knöpfen zum Blättern, Vergrößern und Speichern"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/chat-antworten.png" alt="Verlauf mit Reaktionen und der schnellen Auswahl von Emojis, darunter eine angefangene Antwort"></td>
<td width="50%"><img src="docs/bilder/chat-details.png" alt="Raum „Team Matrix“ mit geöffnetem Detailbereich: Thema, Mitteilungen, Sprung zu einem Datum, angeheftete Nachricht und Mitglieder mit Rollen"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/chat-neu.png" alt="Dialog „Neuer Chat“, Reiter „Neuer Raum“: Name, Thema, Einladungen und Schalter für „Öffentlich“ und „Ende-zu-Ende verschlüsselt“"></td>
<td width="50%"><img src="docs/bilder/chat-spaces.png" alt="Space „Mailclient“ mit seinen Räumen und zwei weiteren zum Beitreten, rechts der Verlauf mit „2 Antworten“ unter der ersten Nachricht eines Threads"></td>
</tr>
</table>

- **Matrix-Konto anmelden:** Adresse oder Server eingeben; je nach Server geht es im Browser oder mit Passwort weiter.
- **Räume und Direktnachrichten:** lesen, schreiben, Einladungen annehmen oder ablehnen, mit Profilbildern und Emojis (deutsche Suche). Eine Nachricht, die nicht hinausging, lässt sich erneut senden oder verwerfen.
- **Favoriten:** Räume und Direktchats mit Stern stehen unter einem eigenen Punkt gleich unter „Alle Chats“, auch in anderen Matrix-Apps.
- **Markdown:** Texte mit Markdown erscheinen formatiert. Ganze Nachrichten lassen sich als Markdown kopieren, Codeblöcke einzeln.
- **Weiterleiten und Kontakte:** Nachrichten gehen an andere Chats oder an Kontakte mit Matrix-Adresse. Personen aus dem Chat lassen sich im Adressbuch speichern.
- **Erwähnungen und Mitteilungen:** `@` schlägt Mitglieder vor. Neue Nachrichten meldet das System, wahlweise alle oder nach den Regeln des Matrix-Kontos, gesperrt nur als „Neue Chat-Nachricht“ ohne Absender und Inhalt.
- **Ungelesen und Entwürfe:** Ein Knopf springt zur ersten ungelesenen Nachricht. Angefangene Texte bleiben je Raum verschlüsselt gespeichert.
- **Alle Nachrichten durchsuchen:** auch verschlüsselte, nur auf dem Gerät, für 6 Monate, 12 Monate oder alles. Ein Klick springt zur Fundstelle.
- **Speichergrenze:** 1, 2, 5, 10 GB oder unbegrenzt. Älteres lädt beim Hochscrollen vom Server nach.
- **Melden und blockieren:** Nachrichten lassen sich an den Homeserver melden, Personen blockieren.
- **Links wie bei E-Mails:** Der Browser öffnet sich erst, nachdem die vollständige Adresse bestätigt ist.
- **Geräte und Personen bestätigen:** mit sieben Symbolen oder dem Wiederherstellungsschlüssel. Die App warnt, wenn sich die Identität einer Person ändert.
- **Bilder, PDF und Dateien:** Bilder und PDF erscheinen direkt im Verlauf und groß auf Klick, andere Dateien lassen sich speichern. Senden per Knopf, Ziehen oder Einfügen, bis zu zehn auf einmal.
- **Antworten und Reaktionen:** Nachrichten zitieren, mit Emojis reagieren, eigene bearbeiten oder für alle löschen. Drei bewegte Punkte zeigen, wer gerade schreibt.
- **Räume verwalten:** Räume anlegen, öffentliche finden, Mitglieder einladen und Rollen vergeben, Nachrichten anheften, zu einem Datum springen. Mitteilungen lassen sich je Raum einstellen, Strg/⌘ + K wechselt den Raum.
- **Spaces und Threads:** Spaces fassen Räume zusammen und filtern die Liste. Antworten lassen sich in einem Thread bündeln und stehen trotzdem im Raum.
- **Mit Meetling, Kalender und Kontakten verbunden:** eine Konferenz starten und den Raum einladen, aus einer Nachricht einen Termin machen, Kontakten mit Matrix-Adresse direkt schreiben.
- **Direkt oder über den Relay:** Der Chat verbindet sich direkt mit dem Matrix-Server, auf Wunsch nur über den Relay.
- **Standardmäßig aus:** Der Reiter Chat erscheint erst, wenn er in den Einstellungen oder durch den Relay eingeschaltet ist. Der Relay kann auch den Server vorgeben.
- **Status wie beim Telefon:** grün verbunden, gelb wird verbunden, rot getrennt. Auch gesperrt bleibt der Chat verbunden, speichert dann aber keine Nachrichten ([docs/chat.md](docs/chat.md)).

### Tresor, Sperre und Schlüssel

<table>
<tr>
<td width="50%"><img src="docs/bilder/entsperren.png" alt="Sperrbildschirm mit Master-Passwort, Hardware-Token und den grünen Punkten „SIP verbunden“, „Relay verbunden“ und „Chat verbunden“"></td>
<td width="50%"><img src="docs/bilder/schluessel.png" alt="Einstellungen, Reiter Schlüssel: eigene Schlüssel je Konto und Schlüssel von Kontakten"></td>
</tr>
<tr>
<td width="50%"><img src="docs/bilder/einstellungen-sicherheit.png" alt="Einstellungen, Reiter Sicherheit"></td>
<td width="50%"><img src="docs/bilder/posteingang-dunkel.png" alt="Gemeinsamer Posteingang im dunklen Erscheinungsbild"></td>
</tr>
</table>

- **Entsperren** mit Master-Passwort oder zusätzlich mit FIDO2-Token (mit PIN).
- **Schlüssel** je Konto erzeugen, importieren, exportieren (privat nur mit Passphrase) und veröffentlichen; Autocrypt-Angebote werden erst nach Prüfung übernommen.
- **Hell und dunkel**, folgt auf Wunsch dem System.

### Sicherung und Neuinstallation

![Einstellungen, Reiter Sicherheit, Karte „Sicherung“: Umfang, was nicht enthalten ist, und die Meldung nach dem Wiederherstellen mit Labels, Regeln und Makros](docs/bilder/sicherung.png)

Unter **Einstellungen → Sicherheit → Sicherung** erstellst du eine verschlüsselte Datei für eine Neuinstallation.

- **Enthalten:** Regeln, Makros, Labels, Favoriten, Kontofarben und Signaturen, Darstellung, Mitteilungen und weitere Einstellungen, private Schlüssel, Postausgang, Adressbuch auf dem Gerät und Anrufliste.
- **Nicht enthalten:** Konten, Kalender (auch der auf dem Gerät), Entwürfe, Relay, Passwörter sowie die Anmeldungen bei Telefon, Chat und Meetling.
- **Wiederherstellen:** Erst die Konten einrichten, selbst oder über den Relay, dann die Sicherung öffnen. Zugeordnet wird über die E-Mail-Adresse. Fehlt noch ein Konto, nennt die App es; nach dem Einrichten stellst du die Sicherung einfach noch einmal wieder her. Vorhandenes wird nie überschrieben.

## Grundsätze

- **Nichts im Klartext auf der Platte.** Mails, Termine, Kontakte, Suchindex und PGP-Schlüssel liegen in einer SQLCipher-Datenbank (AES-256).
- **Tresor mit Master-Passwort.** Ein zufälliger Datenschlüssel wird mit einem per Argon2id abgeleiteten Schlüssel verschlüsselt (64 MiB, 3 Durchläufe, 4 Bahnen, 128-Bit-Salt).
- **Automatische Sperre** nach 15 Minuten Inaktivität (einstellbar) und beim Sperren des Systems. Der Schlüssel wird dabei aus dem Speicher gelöscht.
- **Nur verschlüsselte Verbindungen** (TLS, STARTTLS vor der Anmeldung). Ungültige Zertifikate brechen ab. Einzige Ausnahme ist das Telefon, solange dort nicht TLS und SRTP gewählt sind.
- **OpenPGP** (PGP/MIME) für Nachrichten; widerrufene oder abgelaufene Schlüssel werden nicht verwendet.
- **Mail-Anzeige** standardmäßig als reiner Text; HTML nur auf Wunsch, bereinigt und abgeschottet (siehe oben).
- **Lokale Suche** über Betreff, Absender, Empfänger und Text, im Ordner, im Konto oder über alle Konten. Verschlüsselte Nachrichten sind nur über Absender und Empfänger auffindbar, außer du schaltest ihre Durchsuchbarkeit bewusst ein. Die Suche auf dem Server nennt vorher das Zielkonto.
- **Mitteilungen** bei neuen Mails (sofort per IMAP IDLE) und Terminerinnerungen; gesperrt nur mit Konto- bzw. Kalendername.
- **Relay (optional):** Alle Verbindungen außer dem Telefon können über einen eigenen [secure-mail-relay](https://github.com/h2-invent-smc/secure-mail-relay) laufen. Die TLS-Verbindung endet erst am Zielserver; der Relay sieht keine Inhalte. Er kann Konten verschlüsselt ausliefern und ein Remote-Wipe anweisen.
- **Sicherung** in einer separat verschlüsselten Datei mit eigenem Wiederherstellungsgeheimnis ([Umfang](#sicherung-und-neuinstallation)).
- **Oberfläche** nach den Vorgaben in `AGENTS.md` Abschnitt 12.

## Technik

| Baustein | Wahl |
| --- | --- |
| App-Rahmen | Tauri 2 |
| Kern | Rust |
| Oberfläche | Svelte mit TypeScript, Deutsch |
| Datenbank | SQLCipher über rusqlite |
| Schlüsselableitung | Argon2id |
| OpenPGP | Sequoia |
| HTML-Bereinigung | ammonia |
| Telefon | rsipstack (SIP), webrtc-srtp (SRTP), sframe, vodozemac und libcrux-ml-kem (Ende-zu-Ende, Post-Quanten), cpal (Ton) |
| Chat (im Aufbau) | matrix-sdk (Matrix, Ende-zu-Ende-Verschlüsselung) |

## Aufbau

```
crates/tresor/   Rust-Bibliothek: Schlüsselableitung, Datenbank, Sperrlogik
crates/mailkern/ Mail-, Kalender- und Kontaktkern: IMAP/SMTP, DAV, OpenPGP, Suche, Regeln, Relay
crates/testserver/  Nachgestellte Mail- und DAV-Server für Tests (eigene Test-CA je Lauf)
crates/hwtoken/  Hardware-Token (FIDO2 hmac-secret mit PIN) als Entsperr-Faktor; USB/HID bzw. Windows-WebAuthn-API
crates/telefon/  SIP-Telefon: Anmeldung, Anrufe, RTP, Ton
crates/chatkern/ Matrix-Chat (im Aufbau): Verbindung, Räume und Verlauf, siehe docs/chat.md
crates/chatspeicher/  Speicher des Matrix-SDK im Tresor
crates/bild/     Wandelt fremde Bilder in einem eigenen Prozess um
crates/systemsperre/  Erkennung der Systemsperre (Linux, macOS, Windows)
src-tauri/       Tauri-App (Rust)
src/             Oberfläche (Svelte, TypeScript)
```

## Bauen und testen

Voraussetzungen: Rust (stable), Node.js 22, unter Linux zusätzlich die [Tauri-Systempakete](https://v2.tauri.app/start/prerequisites/) sowie `libudev-dev` (FIDO2-Token über USB) und `libasound2-dev` (Ton).

```sh
npm ci
npm run check          # TypeScript/Svelte prüfen
cargo test --workspace # Rust-Tests inkl. Negativtests
npm run tauri dev      # App starten
npm run tauri build    # Installer bauen (unsigniert)
```

## Testbuilds installieren

Die Builds sind unsigniert (Signatur erst ab Pilot). Download unter „Releases“ oder „Actions“ → Lauf → „Artifacts“.

- **macOS** (Intel und Apple Silicon): `Secure-Mailclient-macOS-universal.tar.gz` entpacken (Doppelklick), dann im Terminal die Quarantäne-Markierung entfernen und per Rechtsklick → „Öffnen“ starten:
  ```sh
  xattr -dr com.apple.quarantine "Secure Mailclient.app"
  ```
- **Windows:** `*-setup.exe` ausführen; SmartScreen warnt, „Weitere Informationen“ → „Trotzdem ausführen“.
- **Linux** – drei Wege:
  - **.deb (mit root):** `sudo apt install ./<datei>.deb`
  - **AppImage (ohne root):** `chmod +x Secure-Mailclient-*.AppImage`, dann starten. Fehlt FUSE (Meldung „dlopen(): error loading libfuse.so.2“), so starten: `./Secure-Mailclient-*.AppImage --appimage-extract-and-run`
  - **tar.gz (ohne root, mit Startmenü-Eintrag):** entpacken, dann `./install.sh` im entpackten Ordner. Installiert nach `~/.local/bin`, `~/.local/share/applications` und `~/.local/share/icons`. Erneutes Ausführen aktualisiert. Entfernen: `./install.sh --uninstall` (Einstellungen und Tresor bleiben).

  AppImage und tar.gz brauchen WebKitGTK 4.1 und ALSA auf dem System (Debian/Ubuntu: `libwebkit2gtk-4.1-0`, `libasound2t64`, vor Ubuntu 24.04 `libasound2`).

### Automatische Aktualisierung

Beim Start sucht die App einmal auf GitHub nach einem neueren Release, lädt die passende Datei im Hintergrund und prüft sie per SHA-256 gegen den Release-Text. Installiert wird beim nächsten Start (Einstellungen → Sicherheit → Aktualisierung: „Jetzt neu starten“ oder später). Abschaltbar unter Einstellungen → Sicherheit. macOS, Windows, AppImage und tar.gz installieren selbst; ein `.deb` braucht root und wird nur geladen („Paket öffnen“). Details und Variantenvergleich: [docs/aktualisierung.md](docs/aktualisierung.md).

### Hardware-Token (FIDO2)

Einstellungen → Sicherheit → Hardware-Token. Nötig: FIDO2-Token mit `hmac-secret` (z. B. Token2, YubiKey 5, Nitrokey 3) und eine auf dem Token gesetzte PIN. Das Master-Passwort bleibt immer gültig.

- **Linux:** Zugriff auf `/dev/hidraw*` für den angemeldeten Nutzer; die meisten Distributionen bringen passende udev-Regeln mit (systemd `60-fido-id.rules`, Paket `libfido2-1` bzw. `libu2f-udev`).
- **Windows:** über die Windows-WebAuthn-API, ohne Administratorrechte, ab Windows 11 22H2. Windows zeigt eigene Fenster für Token-Auswahl, PIN und Berührung.
- Derselbe Token funktioniert auf allen Systemen (Salt nach WebAuthn-PRF).

## Releases

Versionen vergibt der Workflow `release.yml` mit [H2-invent/action-compute-tag](https://github.com/H2-invent/action-compute-tag) (kein Upmerge):

- **Pull Request gegen `main`:** Vorschau-Version `<letzter Tag>-<run_id>` in der Zusammenfassung des Laufs; kein Tag, kein Release.
- **Merge nach `main`:** nächste Patch-Version (aus `release/X.Y`: `X.Y.0`). Gebaut werden `.deb`, AppImage, tar.gz, Windows-Setup und macOS-tar.gz; danach Tag `X.Y.Z` und GitHub-Release (Vorabversion, unsigniert) mit SHA-256-Prüfsummen.
- **Manuell** („Actions“ → „Release“ → „Run workflow“ auf `main`): Vorschau-Build aller Dateien als Artefakte, ohne Tag.

Die App-Version setzt der Build; `tauri.conf.json` bleibt `0.0.0`. Erster Tag: `0.1.0`.

## Mitarbeit

Änderungen laufen über Branches und Pull Requests; `main` ist geschützt. Regeln für KI-Assistenten stehen in [AGENTS.md](AGENTS.md).

## Lizenz

GPL-3.0, siehe [LICENSE](LICENSE).

## Bilder in dieser README

Die Bilder liegen in [`docs/bilder/`](docs/bilder/). Die Screenshots entstehen im Browser über die Oberfläche (`vite`) mit einem nachgestellten Rust-Kern und ausschließlich synthetischen Daten; sie zeigen keine echten Konten. Neue oder sichtbar geänderte Funktionen bringen ihr Bild im selben Pull Request mit ([AGENTS.md](AGENTS.md), Abschnitt 5).
