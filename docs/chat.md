# Matrix-Chat

![Bereich Chat: links Raumliste mit Profilbildern, Vorschau und Zählern, rechts der Verlauf des Raums „Team Matrix“ mit Nachrichten, Reaktionen und den Knöpfen neben einer Nachricht](bilder/chat.png)

![Einstellungen, Reiter Chat: Sicherheit des Geräts, Schalter „Über den Relay verbinden“ und „Verbunden bleiben“ für den gesperrten Zustand](bilder/chat-einstellungen.png)

## Einrichten

1. Einstellungen → Chat → „Chat anzeigen“. Standard ist aus: kein Reiter, keine Verbindung.
2. Matrix-Adresse (`@name:example.org`) oder Server eingeben. Die App sucht den Homeserver über `/.well-known/matrix/client`.
3. Je nach Server:
   - OAuth 2.0 oder nur SSO (z. B. Synapse mit Keycloak): Der Browser öffnet sich.
   - SSO und Passwort: Auswahl zwischen „Im Browser anmelden“ und Benutzername mit Passwort.
   - Nur Passwort: Benutzername und Passwort.

![Einstellungen, Reiter Chat: Anmeldung mit dem Knopf „Im Browser anmelden“ und darunter Benutzername und Passwort](bilder/chat-anmeldung.png)

Meldet die App, dass kein Matrix-Server zu finden ist, fehlt meist der Eintrag auf der Domain. Dann die Adresse des Homeservers eingeben, z. B. `matrix.example.org`, oder unter `https://example.org/.well-known/matrix/client` eintragen: `{"m.homeserver": {"base_url": "https://matrix.example.org"}}`.

Mit SSO lässt sich die digitale Identität nur in einer anderen App zurücksetzen, wenn der Server dafür kein Passwort zulässt.

Es gibt ein Konto. Abmelden beendet die Sitzung beim Server und löscht alle Chat-Daten auf dem Gerät. Ausschalten trennt nur die Verbindung. Ist die Sitzung abgelaufen, meldet man sich mit demselben Konto neu an und behält die Daten; hat der Server das Gerät gelöscht, beginnt der Chat neu.

## Räume

![Punkt „Favoriten“ unter „Alle Chats“ mit zwei Räumen und einem Direktchat, oben im geöffneten Raum der ausgefüllte Stern](bilder/chat-favoriten.png)

- Die Liste zeigt Einladungen zuerst, dann die Räume nach der letzten Nachricht, mit Profilbild, Schloss, Vorschau und Zahl der ungelesenen Nachrichten (`@`: du wurdest erwähnt). Filter: Ungelesen, Direkt, Gruppen, Erwähnungen und Name. Das Suchfeld durchsucht auch die Nachrichten.
- **Favoriten:** Der Stern oben im geöffneten Raum oder Direktchat nimmt ihn in „Favoriten“ auf, gleich unter „Alle Chats“, und wieder heraus. Die Markierung liegt unverschlüsselt im Matrix-Konto (`m.favourite`) und gilt auch in anderen Apps wie Element.
- Kann der Server Sliding Sync, kommen die neuesten Räume zuerst, sonst gleicht die App klassisch ab.
- Eine Einladung zeigt die Matrix-Adresse der Person, weil Namen frei wählbar sind. Verlauf und Profilbild lädt die App erst nach dem Annehmen. „Ablehnen und blockieren“ blendet die Person zugleich aus.

## Räume anlegen und verwalten

![Raum „Team Matrix“ mit geöffnetem Detailbereich: Thema, Mitteilungen, Sprung zu einem Datum, angeheftete Nachricht und Mitglieder mit Rollen](bilder/chat-details.png)

![Dialog „Neuer Chat“, Reiter „Neuer Raum“: Name, Thema, Einladungen und Schalter für „Öffentlich“ und „Ende-zu-Ende verschlüsselt“](bilder/chat-neu.png)

- **Neuer Chat** (Stift oben in der ersten Spalte): eine Person anschreiben, einen Raum anlegen oder einem beitreten. Neue Räume sind verschlüsselt, wenn man es nicht abwählt, und nur mit Einladung zugänglich. Für einen öffentlichen Raum schlägt die App keine Verschlüsselung vor, weil ohnehin jeder mitlesen kann.
- **Beitreten** über Adresse (`#name:server`), Link (`matrix.to`, `matrix:`) oder Suche im Verzeichnis des eigenen oder eines anderen Servers. Ob ein öffentlicher Raum im Verzeichnis erscheint, entscheidet der Homeserver.
- **Schnell wechseln:** Strg/⌘ + K, dann tippen, Pfeiltasten und Enter.
- **Details** (Knopf oben rechts): Name und Thema, Mitglieder mit Rollen, Einladen, Entfernen, Ausschließen, angeheftete Nachrichten, Sprung zu einem Datum und Verlassen. Angeboten wird nur, was die eigene Rolle erlaubt; entscheiden muss der Homeserver. Vor dem Ausschließen, dem Vergeben der Admin-Rolle und dem Verlassen fragt die App nach.
- **Mitteilungen je Raum:** wie im Konto, alle, Erwähnungen und Stichwörter oder stumm. Stichwörter stehen unter Einstellungen → Chat. Beides liegt im Matrix-Konto und gilt auf allen Geräten.
- **Anheften** und fremde Nachrichten **löschen** kann, wem der Raum es erlaubt. Die Knöpfe stehen dann neben der Nachricht.

## Spaces

![Space „Mailclient“ mit seinen Räumen und zwei weiteren zum Beitreten, rechts der Verlauf mit „2 Antworten“ unter der ersten Nachricht eines Threads](bilder/chat-spaces.png)

- Ein Space fasst Räume zusammen. Er steht links unter „Spaces“; ein Klick zeigt nur seine Räume, auch die aus enthaltenen Spaces.
- „Weitere Räume im Space“ nennt Räume, in denen man noch nicht ist. Man tritt jedem einzeln bei.
- Anlegen: „Neuer Chat“ → „Neuer Raum“ → „Space“. Räume aufnehmen: Details des Raums → „Gehört zu“. Wer Mitglied des Raums ist, ändert sich dadurch nicht.

## Threads

![Geöffneter Thread: erste Nachricht, zwei Antworten und das Eingabefeld „Im Thread antworten“](bilder/chat-thread.png)

- „Im Thread antworten“ beginnt oder öffnet einen Thread. Seine Nachrichten stehen auch im Raum, gekennzeichnet mit „Aus einem Thread“. So übersieht man nichts.
- Als gelesen gelten sie erst im Raum. Angefangene Texte speichert die App nur für den Raum, nicht für Threads.

## Nachrichten

- Beim Öffnen lädt die App das Ende des Verlaufs, weiter oben jeweils 40 ältere Nachrichten.
- Als gelesen meldet sie einen Raum nur, wenn das Fenster vorn ist und das Ende des Verlaufs zu sehen ist.
- Die Linie „Neu“ steht über der ersten ungelesenen Nachricht und bleibt, bis man den Raum verlässt. Der Knopf „… ungelesene Nachrichten“ springt dorthin und lädt den Verlauf dafür bei Bedarf nach.
- Enter sendet, Umschalt + Enter beginnt eine neue Zeile. Angefangene Texte speichert die App je Raum verschlüsselt in `chat.db`; sie bleiben auch nach Sperre und Neustart erhalten.
- Ohne Verbindung wartet eine Nachricht und geht nach dem Verbinden hinaus. Scheitert sie endgültig, stehen Grund, „Erneut senden“ und „Verwerfen“ darunter.
- **Erwähnen:** `@` öffnet die Liste der Mitglieder. Erwähnt wird beim Senden, wer mit `@Name` oder `@name:server` im Text steht; `@room` erwähnt alle, wenn der Raum es erlaubt. Heißen mehrere Mitglieder gleich, zählt nur die Matrix-Adresse. In Code und Links wird niemand erwähnt.
- **Melden:** Eine Nachricht lässt sich mit Begründung an den eigenen Homeserver melden. Er erhält Kennung der Nachricht und Begründung, nicht den entschlüsselten Text.
- **Blockieren:** Nachrichten blockierter Personen blendet die App aus, Einladungen von ihnen auch. Die Liste liegt beim Matrix-Konto und gilt auf allen Geräten; aufheben unter Einstellungen → Chat.
- **Markdown:** Überschriften, Listen, Tabellen, Zitate, Code und Hervorhebungen gehen formatiert hinaus. HTML in eigenen Nachrichten bleibt Text.
- **Kopieren:** Eine Nachricht kommt als Markdown in die Zwischenablage, ein Codeblock unverändert. Kopiert wird, was zu sehen ist, nicht der mitgesendete Rohtext.
- **Weiterleiten:** an andere Räume, Direktchats und Kontakte mit Matrix-Adresse. Weitergegeben wird Text oder Datei ohne Absender und Zitat. Gibt es mit einem Kontakt noch keinen Direktchat, legt die App einen verschlüsselten an und lädt die Person ein. Vor einem unverschlüsselten Ziel warnt sie. Einen unverschlüsselten Direktchat nimmt sie für einen Kontakt nie von selbst. Solange das Gerät nicht bestätigt ist, lehnt sie das Weiterleiten in verschlüsselte Räume ab und lädt niemanden ein.
- **Kontakte:** Ein Klick auf Name oder Bild zeigt die Matrix-Adresse und speichert die Person im Adressbuch, neu oder bei einem vorhandenen Kontakt (vCard `IMPP:matrix:u/name:server`).
- In verschlüsselten Räumen braucht das Senden ein bestätigtes Gerät. Fehlt es, nennt die App diesen Grund ([Geräte bestätigen](#geräte-bestätigen-und-wiederherstellen)).

![Formatierte Chat-Nachrichten mit Codeblock, Aufzählung und einem Link, dessen Adresse vor dem Öffnen bestätigt wird](bilder/chat-markdown.png)

![Liste der Mitglieder nach dem Tippen von „@“ im Eingabefeld, oben der Knopf „5 ungelesene Nachrichten“](bilder/chat-erwaehnung.png)

![Dialog „Nachricht weiterleiten“ mit Chats, Kontakten und dem Hinweis auf ein nicht verschlüsseltes Ziel](bilder/chat-weiterleiten.png)

![Emoji-Auswahl über dem Eingabefeld mit Suche und Gruppen](bilder/chat-emojis.png)

Emojis zeichnet die Schrift des Systems. Die Auswahl sucht mit deutschen Namen; ihre Daten liegen in der App (`src/lib/emojis.de.json`, erzeugt mit `scripts/emojis.mjs` aus emojibase-data, MIT, `src/lib/emojis.LICENSE.txt`).

## Antworten, reagieren, bearbeiten
![Verlauf mit Reaktionen und der schnellen Auswahl von Emojis, darunter eine angefangene Antwort](bilder/chat-antworten.png)

Die Knöpfe erscheinen neben der Nachricht, wenn der Zeiger darauf steht oder sie den Fokus hat.

- **Antworten** zitiert die Nachricht und erwähnt ihren Absender. Ein Klick auf ein Zitat springt zur Nachricht; ist sie nicht geladen, holt die App die Stelle vom Server. Esc verwirft den Bezug.
- **Reagieren:** sechs Emojis direkt, alle anderen über „+“. Der Hinweis an einer Reaktion nennt die Personen, ein Klick setzt oder nimmt die eigene. Reaktionen, die gleich aussehen, aber verschieden geschrieben sind, stehen getrennt.
- **Bearbeiten:** eigene Texte und Bildunterschriften, auch mit Pfeil nach oben im leeren Eingabefeld. Andere sehen „bearbeitet“.
- **Löschen:** eigene Nachrichten nach Rückfrage, für alle. In der Moderation auch fremde.
- **Tippanzeige:** Die App zeigt mit drei bewegten Punkten, wer gerade schreibt (ruhig, wenn das System weniger Bewegung verlangt), und meldet das eigene Schreiben dem Raum, bis nach fünf Sekunden Pause, dem Senden oder Verlassen.

## Bilder, PDF und Dateien
![Verlauf mit Bild, erster Seite eines PDF und einer Datei zum Speichern, darunter zwei ausgewählte Dateien vor dem Senden](bilder/chat-dateien.png)

![Große Ansicht eines PDF mit Knöpfen zum Blättern, Vergrößern und Speichern](bilder/chat-pdf.png)

- **Bilder** (PNG, JPEG, GIF, WebP) und die erste Seite eines **PDF** stehen direkt im Verlauf. Ein Klick öffnet die große Ansicht: Seiten mit Pfeiltasten oder Bild auf/ab, Größe mit `+` und `-`, schließen mit Esc.
- Geladen wird, was in die Nähe des Fensters kommt. Dateien über 20 MB und solche ohne Angabe der Größe lädt erst ein Klick. Die große Ansicht nimmt höchstens 52 MB an, das Speichern 200 MB. Liefert der Server mehr als erlaubt, bricht das Laden an der Grenze ab. Das gilt auch für Dateien, die schon im Tresor liegen. Von animierten GIF erscheint nur das erste Bild.
- **Alles andere**, auch Video und Ton, erscheint mit Name und Größe zum Speichern.
- **Speichern** erst nach dem Hinweis, dass die Datei ungeprüft ist und die Kopie unverschlüsselt außerhalb des Tresors liegt. Ort wählt der Systemdialog.
- **Senden** über „+“, durch Ziehen in den Raum oder Einfügen eines Bilds. Bis zu zehn Dateien auf einmal, je höchstens 100 MB oder die Grenze des Homeservers. Der Text gehört zur ersten Datei.
- Bis zum Senden liegt die Auswahl nur im Arbeitsspeicher; beim Wechsel des Raums und beim Sperren verfällt sie.
- **Fotos gehen unverändert hinaus**, auch mit Aufnahmeort und Kameradaten, falls die Datei sie enthält.
- Ob eine Datei Bild oder PDF ist, entscheidet ihr Inhalt, nie Name oder Endung, beim Anzeigen wie beim Senden. Bei allgemeinen Dateien lädt die App dafür nur die ersten 16 Bytes. Lässt sich ein Bild nicht lesen, geht es als Datei hinaus.

## Meetling, Termine und Kontakte
![Dialog „Meetling-Konferenz starten“ über dem Raum „Team Matrix“ mit der Auswahl „Meetling-Server“ und den Knöpfen „Abbrechen“ und „Anlegen und einladen“](bilder/chat-konferenz.png)

- **Meetling-Konferenz:** Das Kamerasymbol im Kopf des Raums fragt, auf welchem Meetling-Server die Konferenz entstehen soll, legt sie an und schickt Link und Einwahl in den Raum. Bei mehreren Servern ist keiner vorgewählt. Der Bearbeitungslink für Moderatoren geht nie hinaus. Das Symbol erscheint nur mit einer Anmeldung bei [Meetling](meetling.md).
- **Termin aus einer Nachricht:** Das Kalendersymbol neben einer Nachricht öffnet einen neuen Termin. Titel ist die erste Zeile; Text, Absender und Raum stehen in der Notiz. Gespeichert wird erst auf Klick. Dann liegt der Text auf dem Kalenderserver, auch wenn der Raum verschlüsselt ist.
- **Direkt schreiben:** In Kontakten mit Matrix-Adresse öffnet das Chatsymbol den Direktchat. Gibt es keinen, legt die App einen verschlüsselten an und lädt die Person ein.

## Geräte bestätigen und wiederherstellen

![Dialog „Gerät bestätigen“ mit sieben Symbolen und den Antworten „Ja, sie sind gleich“ und „Nein, sie sind anders“](bilder/chat-vergleich.png)

![Einstellungen, Reiter Chat, Karte „Sicherheit“: Gerät noch nicht bestätigt, Vergleich, Schlüssel eingeben und Liste der Geräte](bilder/chat-sicherheit.png)

Alles steht unter Einstellungen → Chat → Sicherheit. Ein neu angemeldetes Gerät ist erst bestätigt nach einem dieser Wege:

1. **Mit anderem Gerät vergleichen:** Beide Geräte zeigen sieben Symbole. Sind sie gleich, auf beiden bestätigen. „Bestätigt“ meldet die App erst, wenn die Unterschrift des Kontos auf dem Server liegt; sonst nennt sie den Fehler.
2. **Schlüssel eingeben:** der Wiederherstellungsschlüssel aus dieser oder einer anderen Matrix-App.
3. **Beides fehlt:** Identität zurücksetzen, je nach Server mit Passwort oder Zustimmung im Browser. Nachrichten, deren Schlüssel nur in der Sicherung lagen, bleiben unlesbar, und Kontakte sehen einen Hinweis.

- **Alte Nachrichten:** Nach dem Bestätigen holt die App die Schlüssel für den ganzen Verlauf auf dem Gerät aus der Sicherung, auch für nicht geöffnete Räume. Das kann einige Minuten dauern. Unlesbar bleibt, wofür die Sicherung keinen Schlüssel hat. Ist das Gerät bestätigt, der Zugriff auf die Sicherung fehlt aber noch, steht das unter „Sicherheit“.
- **Wiederherstellung einrichten:** Die App legt eine verschlüsselte Sicherung der Nachrichtenschlüssel auf dem Homeserver an und zeigt den Schlüssel dazu einmal. Sie speichert ihn nicht. „Neuer Schlüssel“ macht den alten ungültig.
- Gibt es schon eine Sicherung, die dieses Gerät nicht kennt, überschreibt die App sie nicht, sondern verlangt deren Schlüssel.
- **Personen bestätigen:** Klick auf Name oder Bild, dann „Symbole vergleichen“. Der Vergleich gehört in ein Gespräch oder Telefonat, nicht in denselben Chat. Anfragen anderer nimmt die App nur aus Direktchats an.
- **Neue Identität:** Der Raum zeigt eine Warnung. War die Person bestätigt, gehen verschlüsselte Nachrichten erst wieder raus, wenn neu verglichen oder ausdrücklich ohne Vergleich fortgefahren wird.

## Suche

![Suche nach „mailclient“: Treffer mit Absender, Raum und markierter Fundstelle, darüber Zeitraum, Räume und Personen, rechts der Verlauf an der gefundenen Stelle](bilder/chat-suche.png)

- Ab zwei Zeichen zeigt die Raumliste darunter passende Nachrichten, neueste zuerst, höchstens 100. Alle Wörter müssen vorkommen, das letzte auch als Wortanfang. Groß- und Kleinschreibung und Akzente zählen nicht.
- **Zeitraum:** 6 Monate (Standard), 12 Monate oder alle Nachrichten, einstellbar in der Suche und unter Einstellungen → Chat. Weitere Filter: Raum und Absender.
- Gesucht wird nur auf dem Gerät. Der Homeserver erfährt den Suchbegriff nicht.
- Dafür lädt die App den Verlauf aller Räume für den Zeitraum im Hintergrund, Neueres zuerst; das lässt sich anhalten. Die Suche nennt immer, ab wann sie vollständig ist. Der gerade geöffnete Raum kommt zuletzt an die Reihe, langsamer und je Öffnen höchstens mit 10 000 Nachrichten. Seine Anzeige wächst dabei nicht; das Geladene erscheint beim Hochscrollen.
- Ein Klick öffnet den Raum an der Fundstelle. Diese Stelle liefert der Homeserver, dafür braucht es eine Verbindung.
- Bearbeitete Nachrichten erscheinen mit dem neuen Text, gelöschte und die blockierter Personen nicht. Dateinamen sind durchsuchbar, Inhalte von Dateien nicht.
- Ein kürzerer Zeitraum entfernt ältere Einträge aus dem Suchindex und gibt den Platz frei. Die Nachrichten bleiben, und ein längerer Zeitraum nimmt sie wieder auf.
- Fehlt der Schlüssel zu Nachrichten, nennt die Suche ihre Zahl.

## Speichergrenze

![Einstellungen, Reiter Chat: Zeitraum der Suche, Stand des Ladens und größter Speicherplatz](bilder/chat-speicher.png)

- 1, 2 (Standard), 5, 10 GB oder alle Nachrichten. Die Grenze gilt für die ganze Datei `chat.db`: Nachrichten, Suchindex, Bilder und Verwaltungsdaten.
- Ist sie überschritten, räumt die App beim Entsperren und beim Ändern der Einstellung auf, bis 90 % erreicht sind: zuerst Bilder und Dateien, dann die ältesten Nachrichten aller Räume und Threads. Dateien, die noch gesendet werden, bleiben. Dazwischen kann der Chat durch neue Nachrichten etwas darüber liegen.
- Schlüssel, Raumdaten und die neuesten Nachrichten je Raum bleiben immer. Auch damit kann die Grenze überschritten oder das Ziel von 90 % verfehlt sein; die Einstellungen zeigen dann einen Hinweis. Lässt sich der belegte Platz nicht messen, ändert die App die Einstellung nicht und meldet den Fehler.
- Entferntes lädt beim Hochscrollen vom Homeserver nach. Dafür merkt sich die App dessen Marken im Verlauf. Nimmt er eine alte Marke nicht mehr an, lädt der Raum an dieser Stelle nicht weiter.
- Das Laden für die Suche hält bei 90 % der Grenze an.

## Mitteilungen

- Die App meldet neue Nachrichten mit Absender, Raum und Textanfang. Einladungen und nicht lesbare Nachrichten meldet sie ohne Text.
- Unter Einstellungen → Mitteilungen → „Welche Nachrichten“ gilt als Standard „Alle Nachrichten“: Es zählt nur die Einstellung des Raums („Stumm“, „Erwähnungen und Stichwörter“). „Nach den Regeln des Matrix-Kontos“ richtet sich ganz nach den Push-Regeln; sind sie in einem anderen Matrix-Programm abgeschaltet, meldet die App dann nichts. Einladungen und der gesperrte Zustand folgen immer den Push-Regeln.
- Der Raum, der gerade im Vordergrund offen ist, meldet nichts. Beim Start holt die App alte Nachrichten nicht als Mitteilung nach.
- Abschaltbar unter Einstellungen → Mitteilungen → Chat, für den gesperrten Zustand getrennt.

## Status

Punkt am Reiter, links unten im Chat, in den Einstellungen und auf dem Sperrbildschirm: grün verbunden, gelb wird verbunden, rot getrennt. Bei ungültigem Zertifikat, abgelaufener Anmeldung oder gescheitertem Start, z. B. bei voller Festplatte, steht der Grund dabei, auf dem Sperrbildschirm nie.

## Gesperrter Zustand

- Der Chat bleibt verbunden: Die App fragt den Homeserver jede Minute, ob die Sitzung noch gilt (`/account/whoami`), und erneuert bei Bedarf das Token.
- Dafür liegen Homeserver, Matrix-Adresse und Gerätekennung unverschlüsselt in `chat.json` im Konfigurationsordner, Token nie.
- Abschaltbar unter Einstellungen → Chat → „Verbunden bleiben“. Dann entfernt die App das Konto aus `chat.json` und trennt beim Sperren.
- Für Mitteilungen fragt sie im selben Takt die letzten drei Einträge von `/notifications` ab. Daraus wertet sie nur Zeit und Gelesen-Status aus und zeigt „Neue Chat-Nachricht“ ohne Absender, Raum und Text. Die Antwort kann Nachrichten aus unverschlüsselten Räumen enthalten; die App speichert davon nichts. Schlüssel ruft sie nicht ab.
- Ist die Mitteilung für den gesperrten Zustand aus, entfällt diese Abfrage.

## Verbindung über den Relay

Standard ist die direkte Verbindung. Unter Einstellungen → Chat → „Über den Relay verbinden“ läuft der Chat durch den eingeschalteten Relay:

- Alles geht darüber: Serversuche, Anmeldung mit Passwort, Nachrichten, Dateien und die Prüfung im gesperrten Zustand. Der Homeserver sieht die IP-Adresse des Relays.
- Ist der Relay aus, gesperrt oder nicht erreichbar, gibt es keine Verbindung, auch keine direkte.
- Der Betreiber des Relays muss den Homeserver erlauben, bei abweichender Domain auch die der Matrix-Adresse.
- Die Anmeldung im Browser läuft nicht darüber: Der Browser verbindet sich direkt.

## Vorgabe durch den Relay

Ab `smc-config.v8` ([PROTOCOL.md](https://github.com/h2-invent-smc/secure-mail-relay/blob/main/PROTOCOL.md)):

```json
"chat": { "enabled": true, "homeserver": "https://matrix.example.org" }
```

- Der Schalter ist dann fest; das setzt der Kern durch.
- `homeserver` ist wahlfrei, nur `https://` und ohne Pfad. Er gilt für neue Anmeldungen. Ein Konto auf einem anderen Server bleibt bis zum Abmelden.
- Zugangsdaten liefert der Relay nicht mit. Fehlt `chat` beim nächsten Anwenden, bleibt der Schalter, wie er ist, und ist wieder frei.

## Schutzgrenzen

- **Speicher:** Nachrichten, Raumdaten, Medien und Chat-Schlüssel liegen in `chat.db` im Ordner des Tresors, verschlüsselt mit SQLCipher wie `daten.db`. Der Schlüssel ist zufällig und liegt nur in `daten.db`: Ohne entsperrten Tresor lässt sich der Chat nicht öffnen.
- **Getrennt von Mail:** Beide Dateien haben eine eigene Verbindung. Laden, Suchen und Speichern im Chat halten Mail nicht auf.
- **Sperre:** Jeder Zugriff auf Chat-Daten ist an die Chat-Sitzung gebunden, in der die Verbindung entstand. Nach einer Sperre wird nichts mehr gelesen oder gespeichert, auch nicht nach dem nächsten Entsperren. Was gesperrt eintrifft, holt die App danach beim Homeserver ab.
- **Neuer Datenschlüssel:** Der Chat erhält dabei ebenfalls einen neuen Schlüssel. Bricht es ab, liegen alter und neuer Schlüssel im Tresor, und das nächste Öffnen nimmt den passenden. Ein unlesbarer Chat verhindert die Erneuerung nicht.
- **Anmeldung im Browser:** Der Rückweg läuft über `127.0.0.1` mit PKCE und zufälligem `state` und wartet höchstens fünf Minuten. Die App sieht das Passwort nicht. Bei der Anmeldung mit Passwort geht es nur an den Homeserver und wird nicht gespeichert.
- **Token:** nur im Schlüsselbund, gebunden an Homeserver, Nutzer und Gerät.
- **Löschen:** Abmelden und Remote-Wipe löschen zuerst den Schlüssel, dann die Dateien. „Master-Passwort vergessen“ entfernt beide Datenbanken.
- **Verbindung:** nur HTTPS nach `docs/tls-profil.md`, ohne Weiterleitungen (bei der Serversuche höchstens drei), direkt zum Homeserver oder auf Wunsch nur über den Relay. Direkt sieht der Homeserver die IP-Adresse des Geräts.
- **Verschlüsselung:** `matrix-sdk-crypto`. Nur Geräte, die ihr Besitzer bestätigt hat, erhalten Nachrichtenschlüssel.
- **Wiederherstellungsschlüssel:** Er öffnet die Sicherung und die Identität. Die App hält ihn nur bis zum Bestätigen in der Anzeige und schreibt ihn weder in den Tresor noch in Protokolle. Kopiert liegt er in der Zwischenablage des Systems.
- **Vergleich:** Die Symbole entstehen aus einem Schlüsselaustausch beider Geräte (SAS). Der Homeserver kann sich nicht unbemerkt dazwischensetzen, wenn beide Seiten wirklich vergleichen. Als Erfolg zählt nur, wenn genau das erwartete Gerät oder die erwartete Person geprüft ist und die Unterschrift vom Server zurückkommt. Sperrt der Tresor, endet ein laufender Vergleich sofort; kein weiterer Schritt geht hinaus.
- **Fremder Text:** Der Kern übersetzt formatierte Nachrichten in eine feste Auswahl von Elementen. Die Oberfläche erhält nie HTML, keine Bilder aus Nachrichten und keine Steuerzeichen oder Zeichen, die die Schreibrichtung umkehren. Zu tief oder zu umfangreich geschachtelte Nachrichten erscheinen als einfacher Text.
- **Links:** nur `https` und `http` ohne Zugangsdaten, fremde Schriften im Servernamen als `xn--`. Die App zeigt die vollständige Adresse und öffnet sie erst nach Bestätigung im Browser.
- **Absturzschutz:** Das Matrix-SDK liest HTML rekursiv; eine einzige Nachricht könnte die App mit üblichem Stapel beenden. Die App gibt ihren Hintergrund-Threads deshalb 32 MiB.
- **Profilbilder:** Die App lädt sie nur vom eigenen Homeserver, höchstens 5 MB. Ein eigener Prozess ohne Schlüssel wandelt PNG, JPEG, GIF und WebP in 96 × 96 Bildpunkte um; die Oberfläche erhält nie die Datei. Bei Absturz, falscher Antwort oder nach fünf Sekunden stehen Initialen da. Der Prozess läuft mit den Rechten des Nutzers, nicht in einer Sandbox.
- **Bilder und PDF aus Nachrichten:** Ein zweiter Prozess gleicher Art wandelt sie in höchstens 2400 Bildpunkte je Seite um. PDF liest `hayro`, in Rust geschrieben; Skripte, Formulare, Links und eingebettete Dateien führt es nicht aus. Jeder dieser Prozesse darf höchstens 1 GB Arbeitsspeicher belegen und 20 Sekunden brauchen; sonst endet er, und es gibt kein Bild. Die Oberfläche erhält Bildpunkte, Namen und Größen, nie die Datei oder einen Pfad.
- **Warnungen:** Unverschlüsselte Nachrichten in verschlüsselten Räumen und nicht prüfbare Absender sind gekennzeichnet.

## Aufbau

- `crates/chatkern`: Anmeldung, Verbindung, Raumliste, Verlauf, Suche (`search.rs`), Mitteilungen (`alerts.rs`) und Formatierung (`format.rs`)
- `crates/chatkern/src/talk.rs`: Antworten, Reaktionen, Bearbeiten, Löschen, Tippanzeige
- `crates/chatkern/src/manage.rs`, `src-tauri/src/chat_manage.rs`: Räume anlegen, finden und verwalten, Mitteilungen je Raum
- `crates/chatkern/src/spaces.rs`: Spaces und ihre Räume
- `crates/chatkern/src/files.rs`, `src-tauri/src/chat_files.rs`: Dateien laden, speichern, senden
- `crates/chatkern/src/media.rs`: Laden vom Homeserver mit harter Grenze
- `crates/bild`: Bilder und PDF in einem eigenen Prozess umwandeln
- `src-tauri/src/chat.rs`: Schalter, `chat.json`, Sperre und Status
- `src-tauri/src/chat_rooms.rs`: Räume, Verlauf und Profilbilder für die Oberfläche
- `src-tauri/src/chat_search.rs`: Einstellungen und Stand der Suche
- `src-tauri/src/chat_trust.rs`: Vergleich, Wiederherstellung und Geräteliste; der Kern steht in `crates/chatkern/src/trust.rs`
- `crates/chatspeicher`: Speicher des SDK im Tresor, Suchindex (FTS5) und Speichergrenze (`search.rs`); Herkunft und Pflege in `UPSTREAM.md`

## Test mit Homeserver

`cargo test` prüft Speicher, Sperre und TLS ohne fremden Server. Die Tests mit mehreren Nutzern und Geräten brauchen einen lokalen Homeserver mit offener Registrierung, z. B. Synapse:

```
SMC_MATRIX_TEST=127.0.0.1:8008 cargo test -p chatkern -- --ignored
```
