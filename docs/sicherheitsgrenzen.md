# Sicherheitsgrenzen

Stand: 2026-12-20 (Issues #175–#184, Security-Reviews vom 2026-12-20). Hier steht, was der Client
schützt, was nicht und warum.

## Sperre und Sitzungen (#175, #178, #182, #183)

- Eine Sperre hat Vorrang vor einer laufenden Entsperrung. Jede Sperre erhöht im Tresor eine
  Sperrgeneration. Eine Entsperrung übernimmt ihre Datenbankverbindung nur, wenn seit ihrem Start
  nicht gesperrt wurde; sonst schließt sie die Verbindung wieder. Ruhezustand und Systemsperre
  während einer laufenden Entsperrung führen zur Sperre.
- Klartext, der außerhalb der Datenbank entsteht (Entschlüsselung, Antwort- und
  Weiterleitungsvorlagen, Anhänge), wird nur an dieselbe Sitzung zurückgegeben. Nach einer Sperre
  gilt eine alte Sitzung nie wieder, auch nicht nach erneutem Entsperren.
- Systemmeldungen mit Absender, Betreff oder Termintitel prüft der Kern unter dem
  Verbindungs-Mutex des Tresors (`Vault::while_session`). Eine Sperre kann nicht zwischen Prüfung
  und Anzeige fallen.
- Der Zugangsdaten-Zwischenspeicher ist an Entsperr-Epochen gebunden. Gesperrt liest er nicht aus
  dem Schlüsselbund. Ausnahmen sind die gesperrte Mail-Benachrichtigung (AGENTS.md §8), das
  Telefon und der Chat (siehe unten).

## Datenschlüssel und Kopfdatei (#176)

- Beim normalen Passwortwechsel ohne Erneuerung wird der Datenschlüssel (DEK) nur neu verpackt. Eine
  alte Kopie von `tresor.json` öffnet dann mit dem alten Passwort weiterhin die aktuelle Datenbank.
- „Datenschlüssel erneuern“ (beim Passwortwechsel und beim Entfernen eines Tokens standardmäßig an,
  zusätzlich unter Einstellungen → Sicherheit) erzeugt einen neuen DEK und verschlüsselt die
  Datenbank mit SQLCipher `PRAGMA rekey` neu. Dabei werden alle Hardware-Token entfernt. Danach
  öffnen alte Kopfdateien, alte Passwörter und frühere Token-Antworten die aktuelle Datenbank nicht
  mehr.
- Der Ablauf ist absturzsicher. Zuerst wird die nächste Kopfdatei als `tresor.json.rotation`
  geschrieben. Dann wird neu verschlüsselt (atomar), die Generation in der Datenbank gesetzt und die
  Datei umbenannt. Das nächste Entsperren mit dem Master-Passwort vollendet oder verwirft einen
  unterbrochenen Vorgang. Klartext entsteht dabei nicht.
- Der Chat liegt in einer eigenen Datenbank (`chat.db`). Ihr zufälliger Schlüssel steht nur in der
  Hauptdatenbank und wird mit erneuert (`docs/chat.md`).
- Kopfdatei Fassung 2: Generation und Faktor-Kennungen gehören zu den authentifizierten Daten. Eine
  Kopfdatei mit kleinerer Generation als die Datenbank wird abgelehnt.
- Grenze: Ältere vollständige Sicherungen des Tresor-Ordners öffnen weiterhin ihren damaligen Stand
  mit den damaligen Zugangsdaten. Gegen das Zurückspielen eines vollständigen alten Ordners hilft nur
  ein externer, vertrauenswürdiger Speicher, den es nicht gibt.

## Hardware-Token (#177)

- Der Token ist ein Besitzfaktor wie ein Schlüssel. Er ist keine Zwei-Faktor-Anmeldung, und das
  Master-Passwort bleibt immer gültig.
- Rollierende Challenge: Nach jedem Entsperren mit dem Token erzeugt der Tresor eine neue Challenge,
  lässt sie beantworten und verpackt den DEK damit neu. Dafür ist eine zweite Berührung nötig; unter
  Windows erscheint ein zweites Systemfenster.
  - Die Bibliothek `ctap-hid-fido2` fragt je Abfrage nur ein Salt ab, daher zwei Abfragen.
  - Eine früher aufgezeichnete Antwort öffnet die aktuelle Kopfdatei dann nicht mehr.
  - Scheitert die zweite Abfrage, bleibt die bisherige Challenge gültig.
- Grenze: Eine alte Kopie der Kopfdatei zusammen mit der damaligen Antwort öffnet die Datenbank,
  solange der DEK nicht erneuert wurde. Bei Verlust oder Verdacht deshalb „Datenschlüssel
  erneuern“.

## Argon2-Grenzen (#180)

Werte aus Kopfdateien und Sicherungen werden vor jeder Speicherreservierung geprüft.

| Wert | Untergrenze | Obergrenze |
| --- | --- | --- |
| Speicher | 64 MiB | 1 GiB |
| Durchläufe t | 3 | 12 |
| Parallelität p | 1 | 16 |
| Speicher × Durchläufe | – | 3 GiB (16-fache Vorgabe) |

Vorgabe für neue Tresore unverändert: 64 MiB, t = 3, p = 4. Die Ableitung läuft nie im UI-Thread.

Messung (Release-Build, 2 Kerne Intel Xeon 2,3 GHz, Testumgebung,
`cargo test -p tresor --release --test kdf_grenzen180 -- --ignored --nocapture`):

| Parameter | Dauer |
| --- | --- |
| Vorgabe 64 MiB, t = 3, p = 4 | 0,14 s |
| 1 GiB, t = 3, p = 4 (Grenze Speicher) | 3,17 s |
| 256 MiB, t = 12, p = 4 (Grenze Aufwand) | 2,46 s |

Offen vor dem Pilot: dieselbe Messung auf den schwächsten Zielgeräten. Die Obergrenzen werden danach
bestätigt oder gesenkt.

`PRAGMA cipher_memory_security = ON` wird vor dem ersten `PRAGMA key` gesetzt und geprüft (Wert 1),
sonst öffnet der Tresor nicht. Laut SQLCipher gilt die Einstellung für den ganzen Prozess und muss
früh gesetzt werden.

## Klartextgrenzen (#181)

- Private OpenPGP-Schlüssel liegen nach dem Import ohne eigene Passphrase in der SQLCipher-Datenbank.
  Wer die entsperrte Datenbank kontrolliert, kann sie verwenden. Der Export verschlüsselt private
  Teile wieder mit einer Passphrase.
- `sperr-hinweise.json` (AGENTS.md §8) und im Standardprogramm geöffnete Anhänge (Ordner
  `geoeffnet`, wird bei Sperre, Beenden und Start geleert) liegen außerhalb des Tresors.
- Exporte (#179): Die Zieldatei wird ohne Folgen eines symbolischen Links geöffnet (`O_NOFOLLOW`
  bzw. `FILE_FLAG_OPEN_REPARSE_POINT`). Art, harte Links und Rechte werden am Deskriptor geprüft;
  unter Unix ist sie 0600 vor dem Schreiben, auch bei vorhandener Datei. Nach einer Sperre während
  des Schreibens wird die Datei entfernt. Grenze: Symbolische Links in übergeordneten Ordnern werden
  gefolgt; den Ordner wählt der Nutzer selbst.

## Zurücksetzen (#181)

„Master-Passwort vergessen“ löscht Kopfdatei, beide Datenbanken und Begleitdateien (WAL, SHM, Journal,
Zwischenstände). Sicheres Überschreiben ist nicht garantiert. Auf SSDs (Wear-Leveling) und
Dateisystemen, die beim Schreiben kopieren (APFS, Btrfs, ZFS), können verschlüsselte Reste bleiben.
Diese lassen sich mit dem bisherigen Master-Passwort unter Umständen noch öffnen. Empfehlung:
Festplattenverschlüsselung des Systems (FileVault, BitLocker, LUKS) und geschützter Gerätezugang.

## Telefon

- SIP und Ton laufen direkt zum Anbieter, auch bei eingeschaltetem Relay (Entscheidung des Inhabers).
  Standard für neue Zugänge ist TLS für SIP; TCP und UDP ohne Verschlüsselung sind wählbar, ebenso SRTP
  für den Ton. Ältere Zugänge und `smc-config.v6` bleiben bei UDP. Beides reicht bis zum Anbieter, nicht bis zur Gegenstelle.
- Gewählte Verschlüsselung wird nie weggelassen: ohne gültiges Zertifikat keine Anmeldung, ohne SRTP
  kein Gespräch. Der Eintrag im Schlüsselbund ist an TLS und SRTP gebunden; eine geänderte
  `telefon.json` führt nicht zu einer unverschlüsselten Anmeldung.
- Gesperrt klingeln Anrufe und lassen sich annehmen. Zu sehen ist die Nummer, nie ein Name. Dafür
  liest der Kern gesperrt das SIP-Passwort aus dem Schlüsselbund; Server und Benutzername liegen
  außerhalb des Tresors in `telefon.json`. Abschaltbar.
- Eine Meldung, die entsperrt mit Namen erschien, kann nach dem Sperren noch in der
  Mitteilungszentrale des Systems stehen.
- Rufnummern aus E-Mails und `tel:`-Links sind fremde Eingaben: Der Kern prüft sie, verwirft
  Steuercodes (`*`, `#`), und die App zeigt immer die Nummer, die gewählt wird. Links aus anderen
  Programmen füllen nur das Wählfeld. Kostenpflichtige Nummern erkennt die App nicht.
- Ende-zu-Ende geht nur zwischen zwei Secure Mail Clients und nur auf Wunsch (im Gespräch oder je
  Kontakt). Gegen einen Server, der sich aktiv dazwischenschaltet, schützt erst der Vergleich des
  Codes; bis dahin läuft der Ton verschlüsselt, aber sichtbar ungeprüft. Ein Server kann den Aufbau
  verhindern; dann bleibt das Mikrofon aus, bis der Nutzer entscheidet. Verbindungsdaten sieht er
  weiter.
- Ob ein Anrufer den Schalter am Kontakt hat, erkennt die App an der Nummer vom Anbieter. Gesperrt
  oder nach einem Fehler steht es nicht fest; dann bleibt das Mikrofon aus, bis es feststeht oder
  der Nutzer ausdrücklich ohne Ende-zu-Ende spricht. Angaben außerhalb des Tresors ändern daran
  nichts.
- Der Schlüsseltausch der Telefonie verbindet X25519 mit ML-KEM-768. Das schützt aufgezeichnete
  Gespräche vor späteren Quantencomputern. Der Vergleichscode selbst beruht weiter auf X25519, und
  TLS, SRTP, OpenPGP und der Matrix-Chat haben diesen Schutz nicht.
- Der Ablauf des Schlüsselaustauschs (`crates/telefon/src/e2e.rs`) ist nicht extern geprüft.
- Einzelheiten: [telefon.md](telefon.md).

## Chat (#215)

- Der Chat verbindet sich im Standard direkt mit dem Homeserver, auch bei eingeschaltetem Relay (Entscheidung des
  Inhabers). Der Homeserver sieht die IP-Adresse des Geräts. Auf Wunsch läuft er nur über den Relay;
  fehlt dieser, verbindet er sich nicht, auch nicht direkt. Ausgenommen ist die Anmeldung im Browser.
- Ein Termin aus einer Nachricht legt deren Text auf dem Kalenderserver ab, eine Meetling-Konferenz
  Link und Einwahl im Raum. Beides geschieht erst nach einem weiteren Klick.
- Eine Sperre beendet auch, was das Matrix-SDK nach der Anmeldung im Hintergrund einrichtet
  (Geräteschlüssel, Sicherung). Nur eine schon abgeschickte Anfrage kommt beim Server noch an.
- Beim älteren SSO kommt ein Einmal-Token über `http://127.0.0.1` zurück. Anders als bei OAuth 2.0 (PKCE)
  schützt es kein zweites Geheimnis: Ein Programm desselben Nutzers, das die Rückkehr im Browser mitliest,
  könnte es zuerst einlösen. Die App nimmt es nur mit ihrem zufälligen `state` an und löst es sofort ein.
- Gesperrt bleibt er verbunden (abschaltbar) und prüft jede Minute, ob die Sitzung noch gilt. Für
  Mitteilungen fragt er dabei die letzten drei Einträge von `/notifications` ab (getrennt
  abschaltbar). Die Antwort kann Text aus unverschlüsselten Räumen enthalten; ausgewertet werden nur
  Zeit und Gelesen-Status, gespeichert und angezeigt wird davon nichts. Schlüssel ruft er nicht ab.
  Dafür liest der Kern gesperrt das Token aus dem Schlüsselbund;
  Homeserver, Matrix-Adresse und Gerätekennung liegen außerhalb des Tresors in `chat.json`.
- Das Token ist im Schlüsselbund an Homeserver, Nutzer und Gerät gebunden. Eine geänderte `chat.json`
  schickt es an keinen anderen Server.
- Remote-Wipe und Zurücksetzen löschen Token und Daten nur auf dem Gerät. Die Sitzung beim Homeserver
  endet erst, wenn sie dort beendet wird.
- Profilbilder, Bilder und PDF sind fremde Dateien. Ein eigener Prozess ohne Schlüssel wandelt sie um und gibt nur
  Bildpunkte zurück. Er läuft mit den Rechten des Nutzers: Eine Lücke im Bild- oder PDF-Decoder bliebe aus dem
  Speicher der App heraus, nicht aber aus dem Nutzerkonto. Eine Sandbox des Betriebssystems und eine Grenze für seinen
  Arbeitsspeicher fehlen; nach Zeitablauf wird er beendet.
- Bilder und PDF lädt die App ohne Nachfrage vom eigenen Homeserver, sobald sie sichtbar werden. Die
  Größe nennt der Absender und zählt nicht: Der Kern bricht das Laden an seiner Grenze ab (von selbst
  20 MB, große Ansicht 52 MB, Speichern 200 MB). Bis dahin liegt die Datei im Arbeitsspeicher; aus dem
  Tresor liest er Größeres gar nicht erst.
- Die Art einer Datei erkennt der Kern an den ersten 16 Bytes, nicht an Name oder Angaben des
  Absenders. Er lädt sie, sobald die Nachricht sichtbar wird; der Homeserver sieht das. Bei
  verschlüsselten Dateien ist die Prüfsumme dann noch ungeprüft. Sie zählt beim Laden der ganzen Datei.
- Reaktionen gehen auch in verschlüsselten Räumen unverschlüsselt an den Homeserver; er sieht, wer wie
  auf welche Nachricht reagiert. Auch das Tippen sieht er.
- Name, Thema, Mitglieder, Rollen und angeheftete Kennungen eines Raums sieht der Homeserver immer,
  auch in verschlüsselten Räumen. Stichwörter und Mitteilungen je Raum liegen unverschlüsselt im
  Matrix-Konto.
- Welche Räume zu einem Space gehören und welche Nachrichten einen Thread bilden, sieht der
  Homeserver ebenfalls.
- Suchbegriffe für öffentliche Räume gehen an den Homeserver, der sie auf Wunsch an einen anderen
  Server weitergibt. Namen und Themen der Treffer sind fremder Text und werden nicht geprüft.
- Rechte prüft der Homeserver. Die App blendet nur Knöpfe aus, die er ablehnen würde.
- Bearbeiten und Löschen wirken auf dem Homeserver und in den Apps der anderen. Wer die alte Fassung
  schon gespeichert hat, kann sie behalten.
- Gesendete Fotos behalten ihre Metadaten, auch den Aufnahmeort.
- Gespeicherte Dateien sind ungeprüft und liegen unverschlüsselt außerhalb des Tresors.
- Name und Profilbild sind frei wählbar und belegen keine Identität. Eindeutig ist die Matrix-Adresse.
- Entsperrt zeigt das System in Mitteilungen Absender, Raum und Textanfang auch aus verschlüsselten
  Räumen. Der Text liegt dann in der Mitteilungszentrale des Systems, außerhalb des Tresors.
- Die Sicherung der Nachrichtenschlüssel liegt verschlüsselt beim Homeserver. Wer sich am Konto
  anmeldet und den Wiederherstellungsschlüssel hat, liest alle gesicherten Nachrichten.
- Eine nicht bestätigte Person ist nur an ihrer ersten gesehenen Identität erkennbar. Ein Homeserver,
  der von Anfang an täuscht, fällt erst beim Vergleich der Symbole auf.
- Der Suchindex enthält den Klartext aller geladenen Nachrichten. Er liegt wie sie nur in `chat.db`
  und folgt der Sperre. Suchbegriffe verlassen das Gerät nicht; beim Sprung zu einer Fundstelle
  erfährt der Homeserver, welche Nachricht geöffnet wird.
- Eine Meldung schickt die Begründung und die Kennung der Nachricht an den Homeserver, nicht den
  entschlüsselten Text.
- Einzelheiten: [chat.md](chat.md).

## Relay (#184, Relay #28/#29)

- Vertrauensmodell (F-01, Entscheidung 2026-12-20): `smc-config.v4` schützt gespeicherte Configs
  gegen passive Leser der Relay-Festplatte. Ein aktiv betriebener Relay oder ein TLS-Endpunkt, der den
  Client-Verkehr terminiert, sieht das Bearer-Token. Er kann Configs entschlüsseln, ersetzen und
  Wipe-Anweisungen versiegeln; er ist voll vertrauenswürdig.
- Der Client nimmt vom Relay nur `smc-config.v4` an; Klartext (v1/v2/v3) lehnt er ab.
- Remote-Wipe:
  - nur versiegelt, mit Einmal-Kennung, je Kennung höchstens einmal (Protokoll
    `fernloeschung.json`);
  - den Umfang legt allein der Relay fest; die App führt ihn vollständig aus, eine lokale
    Begrenzung gibt es nicht (Entscheidung 2026-12-20, #186);
  - „vollständig gelöscht“ wird nur bei Erfolg gemeldet.

## Verschieben zwischen Konten (#203)

- IMAP kennt kein Verschieben über Kontogrenzen. Die App lädt das Original, legt es im Zielordner ab
  und entfernt es erst nach der Bestätigung des Zielservers. Danach liegt der Inhalt beim Anbieter des
  Zielkontos.
- Bricht der Vorgang dazwischen ab (Netz, Sperre), bleibt das Original. Im Zielordner kann dann schon
  eine Kopie liegen, die beim erneuten Verschieben doppelt erscheint. Die App sucht bewusst nicht nach
  vorhandenen Kopien: Zeigen zwei Konten auf dasselbe Postfach, wäre der Treffer das Original.
- Verschlüsselte Nachrichten bleiben verschlüsselt. Lesbar sind sie nur, wenn im Zielkonto der passende
  private Schlüssel hinterlegt ist; darauf weist eine Rückfrage hin.
- Nachrichten über 25 MiB werden nicht verschoben.

## Makros

- Ein Makro läuft nur, wenn der Nutzer es an ausgewählten Nachrichten auslöst, nie beim Abgleich. Text und
  Empfänger einer Weiterleitung stehen im Makro (im Tresor). Der Inhalt einer Nachricht löst nichts aus; er bestimmt
  nur die Antwortadresse, wie bei jeder Antwort.
- Vor jedem Versand fragt die Oberfläche nach. Höchstens 100 Nachrichten auf einmal; der Kern nimmt je Aufruf
  höchstens 20 an.
- Reihenfolge im Kern: markieren, senden, verschieben. Alle E-Mails zu einer Nachricht werden zuerst gebaut und
  gemeinsam in den Postausgang gelegt. Fehlt ein nötiger Schlüssel, geht keine davon hinaus. Verschlüsselte
  Originale werden nur verschlüsselt beantwortet oder weitergeleitet.
- Nach einer Sperre läuft ein Makro nicht weiter, auch nicht nach erneutem Entsperren.
- Grenze: Nach einem Fehler beim Verschieben sind die E-Mails schon gesendet. Die Meldung sagt das; ein zweiter
  Versuch würde erneut senden.

## Sicherung

- Enthalten sind auch Regeln und Makros mit ihren Texten und Adressen sowie die Anrufliste. Wer Datei und
  Wiederherstellungsgeheimnis hat, liest sie.
- Nicht enthalten: Konten (nur die Adresse zur Zuordnung, Signatur und Ordnernamen), Kalender,
  Entwürfe, Relay, Passwörter, Token, das Wiederherstellungsgeheimnis und die Anmeldungen bei Telefon, Chat und Meetling.
  Einfache Einstellungen kommen nur über eine feste Liste hinein und heraus (`PLAIN` in
  `crates/mailkern/src/backup.rs`).
- Entwürfe auf diesem Gerät, Termine im Kalender auf diesem Gerät und Kalender- oder Kontaktänderungen,
  die noch nicht beim Server sind, gehen bei einer Neuinstallation verloren. Nach dem Sichern nennt die
  App die Zahl der Entwürfe und Termine.
- Private Schlüssel kommen erst zurück, wenn das Konto mit derselben Adresse wieder eingerichtet ist.
- Regeln und Makros durchlaufen beim Wiederherstellen dieselbe Prüfung wie beim Speichern. Der erste
  Abgleich danach gilt als erster: Regeln laufen nicht über vorhandene Nachrichten.
- „Verschlüsselte Nachrichten durchsuchbar machen“ wird nur übernommen, solange keine Nachrichten da sind.
- Erscheinungsbild, Mitteilungen und Update-Suche liegen außerhalb des Tresors und werden nach den
  Tresordaten geschrieben. Scheitert das, nennt die App den Teil; die Tresordaten bleiben übernommen.
