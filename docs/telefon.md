# Telefon (SIP)

Die App ist ein SIP-Telefon für einen Zugang beim eigenen Anbieter oder an der eigenen Anlage.

## Einrichten

1. Einstellungen → Telefon: Server, Benutzername oder Rufnummer und Passwort eintragen. Weicht der Benutzername der Anmeldung oder die SIP-Domain ab, stehen die Felder unter „Weitere Angaben“.
   - **Verbindung:** TLS (Standard, Port 5061), TCP oder UDP (beide 5060). Welche der Anbieter bietet und unter welchem Servernamen, steht in seiner Anleitung. Vor der Einführung von TLS eingerichtete Zugänge bleiben bei UDP, bis du sie umstellst.
   - **Gespräche verschlüsseln (SRTP):** nur mit TLS. Manche Anbieter verlangen mit TLS auch SRTP; ohne scheitern dann die Anrufe.
   - Nach einem Wechsel von Server, Port oder zwischen TLS und einer anderen Verbindung ist das Passwort neu einzugeben.
2. Mikrofon, Lautsprecher und Gerät für den Klingelton wählen. Ohne Auswahl gilt das Standardgerät des Systems.
3. Links unten im Telefon, in Einstellungen → Telefon und auf dem Sperrbildschirm steht der Zustand. Der Reiter Telefon zeigt in jedem Bereich denselben Punkt:
   - grüner Punkt „SIP verbunden“: Der Anbieter hat die Anmeldung bestätigt.
   - gelber Punkt „SIP verbindet …“: Die Anmeldung läuft.
   - roter Punkt „SIP getrennt“: mit Grund, im Telefon direkt darüber. Nach einer Störung versucht es die App weiter; der Kreispfeil daneben („Erneut versuchen“) startet sofort.
   - grauer Punkt „Kein SIP-Zugang“: Es ist kein Zugang eingerichtet.

   Die App prüft die Anmeldung mindestens jede Minute. Antwortet der Server nicht mehr, wird der Punkt nach höchstens etwa anderthalb Minuten rot, bei einem Netzwechsel nach etwa zehn Sekunden gelb.

## Telefon ausblenden

Einstellungen → Telefon → „Telefon anzeigen“. Standard ist an. Ausgeschaltet:

- fehlen der Reiter Telefon und der Status, auch auf dem Sperrbildschirm,
- meldet sich die App beim Anbieter ab; es kommen keine Anrufe an, auch nicht gesperrt,
- wählen `tel:`-Links und Nummern in E-Mails nicht; ein Hinweis nennt den Grund,
- bleiben Zugang, Passwort und Anrufliste gespeichert. In `telefon.json` steht dann kein Zugang mehr.

## Telefonieren

- Nummer wählen oder einen Namen aus den Kontakten suchen. Auch in der Kontaktansicht lässt sich eine Nummer anrufen.
- Bei einem eingehenden Anruf klingelt die App und zeigt eine Mitteilung des Systems. Den Namen findet sie über die Nummer in den Kontakten; `030 …`, `0049 30 …` und `+49 30 …` gelten als gleich. Nummern mit führender `0` zählen als deutsche Nummern.
- Nummer speichern: In der Anrufliste steht neben jeder Nummer ohne Kontakt ein Knopf „Kontakt speichern“, bei gewählten wie bei eingegangenen Anrufen. Zur Wahl stehen ein neuer Kontakt oder ein vorhandener, dem die Nummer hinzugefügt wird. Adressbuch und Art der Nummer sind wählbar. Danach zeigt die Anrufliste den Namen.
  - Der vom Anbieter mitgeschickte Name ist als Vorschlag eingetragen. Der Anrufer kann ihn frei wählen, also vor dem Speichern prüfen.
  - Liegt das Adressbuch auf einem Server, wird der Kontakt dort gespeichert.
- Im Gespräch: stummschalten, Tasten senden, auflegen.
- Es gibt ein Gespräch zur Zeit. Weitere Anrufer hören besetzt und stehen als verpasst in der Anrufliste.
- Headset benutzen: Die App unterdrückt kein Echo.

## Ende-zu-Ende verschlüsseln

Zwischen zwei Secure Mail Clients lässt sich das Gespräch so verschlüsseln, dass weder Anbieter noch Anlage mithören. Server und Einstellungen müssen dafür nichts können.

- **Im Gespräch:** „Ende-zu-Ende verschlüsseln“ drücken. Die Gegenseite sieht die Anfrage und stimmt zu; bis dahin ändert sich für beide nichts. Lehnt sie ab, fragt die App sie in diesem Gespräch nicht noch einmal.
- **Bei einem Kontakt:** in der Kontaktansicht „Anrufe nur Ende-zu-Ende verschlüsselt“ einschalten. Das gilt für alle Nummern des Kontakts, ein- und ausgehend, ab dem nächsten Anruf. Dein Mikrofon bleibt aus, bis die Verschlüsselung steht. Haben beide den Schalter gesetzt, geht es ohne Rückfrage. Die Wahl liegt nur auf diesem Gerät im Tresor und gilt weiter, wenn das Adressbuch ausgeblendet oder abgeschaltet ist.
- **Code vergleichen:** Steht die Verschlüsselung, zeigen beide Apps denselben Code aus drei Zahlen und den Hinweis „Code noch nicht verglichen“. Lest ihn euch vor.
  - „Code ist gleich“: Erst jetzt steht „Code bestätigt“ da. Das gilt für dieses Gespräch.
  - „Code weicht ab“: Jemand hat sich dazwischengeschaltet. Dein Mikrofon geht aus und bleibt es, von der Gegenseite ist nichts mehr zu hören. Auflegen.
  - Vor dem Vergleich könnt ihr schon sprechen, auch bei Kontakten mit Schalter, denn anders lässt sich der Code nicht vorlesen. Sagt bis dahin nichts Vertrauliches: Der Schutz gilt dann nur gegen einen Server, der bloß mithört.
- **Einmal scannen statt vergleichen:** siehe [Telefon-Schlüssel](#telefon-schlüssel-per-qr-code). Dann entfällt der Codevergleich.
- **Kein Ausweichen:** Kommt die Verschlüsselung nach einer Anfrage nicht zustande (30 s ohne Zustimmung, 8 s ohne Ergebnis oder ein gestörter Austausch), bleibt dein Mikrofon aus, bis du „Ohne Ende-zu-Ende sprechen“ drückst. Einmal verschlüsselt, wird das Gespräch nie wieder unverschlüsselt. Kommt kein gültiger Ton mehr an, steht „Verschlüsselung gestört“ da.
- **Tasten** sind gesperrt, solange dein Ton nicht lesbar hinausgehen darf. Tastentöne sind für die Anlage bestimmt, der Anbieter könnte sie mitlesen. Eine Ausnahme gibt es nicht.
- **Gesperrt angenommen:** Der Schalter am Kontakt liegt im Tresor, die App kann ihn gesperrt nicht lesen. Deshalb bleibt das Mikrofon bei jedem gesperrt angenommenen Anruf aus, bis du entsperrst oder „Ohne Ende-zu-Ende sprechen“ drückst. Dasselbe gilt nach einem Fehler beim Lesen. Zeigt sich beim Entsperren, dass der Kontakt den Schalter hat, geht das Mikrofon wieder aus, auch wenn du vorher ohne gesprochen hast.

Grenzen:

- Beide Seiten brauchen eine Version mit dieser Funktion. Vorabstände von 0.2.0 mit dem ersten Vergleichscode (Kennung `SMC-E2E1`) verstehen sich nicht mit neueren. Seit den Telefon-Schlüsseln ist es `SMC-E2E3`; mit Ständen davor (`SMC-E2E2`) kommt keine Verschlüsselung zustande. Zu gewöhnlichen Telefonen und ins Telefonnetz geht es nicht.
- Der Server darf den Ton nicht umwandeln. Beide Seiten müssen denselben Codec bekommen (G.711 A-law oder µ-law). Konferenzen, Ansagen und Haltemusik der Anlage sind nicht zu hören. Ob ein Anbieter den Ton unverändert weiterreicht, zeigt nur ein Versuch.
- Wandelt der Server um, kommt die Anfrage bei der Gegenseite gar nicht erst an.
- Wer wann mit wem wie lange telefoniert, sieht der Anbieter weiterhin.
- Welcher Kontakt anruft, erkennt die App nur an der Nummer, und die kommt vom Anbieter. Bei unterdrückter oder gefälschter Nummer greift der Schalter nicht.

Geprüft über Asterisk 20.6 mit zwei Telefonen (`cargo test -p telefon --test asterisk -- --ignored`; Mikrofon und Lautsprecher sind nachgebildet):

| Fall | `direct_media=no` | `direct_media=yes` |
|---|---|---|
| UDP, Anfrage im Gespräch, Zustimmung, Ton, Tasten gesperrt, Code bestätigt und abweichend | in Ordnung | in Ordnung |
| TLS mit SRTP, ebenso | in Ordnung | in Ordnung |
| TLS mit SRTP, gesperrt angenommen, Anrufer verlangt Verschlüsselung, danach Pflicht erkannt | in Ordnung | in Ordnung |
| TLS mit SRTP, gesperrt angenommen, Kontakt ohne Schalter: stumm bis zur Prüfung | in Ordnung | – |
| TLS mit SRTP, Anlage wandelt A-law in µ-law um: Fehlschlag, Mikrofon aus bis zur Entscheidung | in Ordnung | – |

| UDP, beide haben ihre Schlüssel gespeichert: von selbst bestätigt | in Ordnung | – |
| TLS mit SRTP, ebenso | – | in Ordnung |
| TLS mit SRTP, anderer Schlüssel als gespeichert: Mikrofon aus bis zur Entscheidung | in Ordnung | – |

Halten und Fortsetzen (re-INVITE) ist mit nachgebildeter Gegenstelle geprüft, weil die App selbst nicht halten kann. Offen: echte Geräte, easybell und eine unabhängige Prüfung des Schlüsselaustauschs.

Verfahren: Alles läuft in gewöhnlichen Tonpaketen. Eine unhörbare Kennung in digitaler Stille zeigt, dass die Gegenseite es kann. Stimmt sie zu, tauschen beide über eine Olm-Sitzung (`vodozemac`, wie im Matrix-Chat) je einen zufälligen Schlüssel aus; er gilt nur für dieses Gespräch und wird nie gespeichert. Den Code bildet das SAS-Verfahren von Matrix über alle Schlüssel des Austauschs. Vorher legt sich eine Seite auf ihren Schlüssel fest, und danach fließt nichts mehr ein, was sie noch wählen könnte, damit ein Angreifer nur einen Rateversuch bei 2³⁹ Möglichkeiten hat. Den Ton schützt SFrame (RFC 9605, AES-128-GCM) mit Schutz vor Wiederholung. SRTP bis zum Anbieter bleibt zusätzlich aktiv.

### Telefon-Schlüssel per QR-Code

![Kontakt mit gespeichertem Telefon-Schlüssel, darunter der eigene QR-Code](bilder/telefon-schluessel.png)

Jedes Gerät hat einen dauerhaften Schlüssel. Wer den des anderen gespeichert hat, erkennt ihn in jedem verschlüsselten Gespräch wieder.

1. Beide öffnen den Kontakt des anderen, Abschnitt „Telefon-Schlüssel“.
2. Der eine drückt „Meinen Code zeigen“, der andere „QR-Code scannen“.
3. Dann umgekehrt. Hat nur einer gescannt, wird nur bei ihm von selbst bestätigt; der andere vergleicht weiter den Code.

Den eigenen Code gibt es auch unter Einstellungen → Telefon. Ohne Kamera: „Als Text kopieren“ und beim anderen „Als Text einfügen“. Der Text ist kein Geheimnis, darf unterwegs aber nicht ausgetauscht werden; schickt ihn deshalb nur auf einem sicheren Weg, etwa in einer signierten E-Mail.

Im verschlüsselten Gespräch:

| Anzeige | Bedeutung |
|---|---|
| „Schlüssel bestätigt“ | Es ist das gespeicherte Gerät. Nichts zu vergleichen. |
| „Code noch nicht verglichen“ | Zum Kontakt ist kein Schlüssel gespeichert, oder deine App ist gesperrt. Code vergleichen wie bisher. |
| „Anderer Schlüssel als gespeichert“ | Neues Gerät, oder jemand hat sich dazwischengeschaltet. Dein Mikrofon ist aus, bis du „Trotzdem sprechen und Code vergleichen“ drückst. |
| „Gegenseite hat sich nicht ausgewiesen“ | Meist ist die App dort gesperrt. Ein Angreifer könnte den Schlüssel aber auch weglassen, deshalb ist dein Mikrofon ebenso aus. |

- Der Schlüssel prüft nur, wer am anderen Ende ist. Verschlüsselt wird weiterhin auf Knopfdruck oder mit dem Schalter am Kontakt.
- Je Kontakt lassen sich bis zu zehn Geräte speichern. Gespeichert wird nur auf diesem Gerät im Tresor, nicht im Adressbuch auf dem Server.
- Der eigene Schlüssel ist nicht in der Sicherungsdatei. Nach einer Neuinstallation müssen die Kontakte neu scannen und den alten Eintrag entfernen.
- Gesperrt kann sich die App nicht ausweisen, denn der Schlüssel liegt im Tresor. Nimmst du gesperrt an und verschlüsselst, vergleicht den Code.
- **Kamera:** Die App gibt sie nur frei, wenn du „QR-Code scannen“ drückst. Sie geht nach dem Fund, beim Abbrechen und spätestens nach zwei Minuten aus. Das Bild bleibt im Speicher und wird nicht aufgezeichnet. Unter Windows merkt sich der Webview die Freigabe für die Oberfläche der App. Unter Linux braucht es WebKitGTK mit Kamera-Unterstützung; sonst den Text einfügen.

Verfahren: Der Schlüssel ist ein Ed25519-Paar (`vodozemac`), der QR-Code enthält `smc-telefon:1:` und den öffentlichen Teil. Beim Schlüsselaustausch schickt jede Seite ihn mit einer Unterschrift, verschlüsselt in der Olm-Sitzung. Die Unterschrift gilt für Rolle, Kennungen, Olm-Sitzung und die ausgetauschten Schlüssel, also nur für dieses Gespräch.

## Nummern aus E-Mails und anderen Programmen

**In einer E-Mail** stehen gefundene Nummern als Knöpfe über der Nachricht; ein Klick ruft sofort an. Dafür muss ein SIP-Zugang eingerichtet sein. Erkannt werden:

- `tel:`-Links der HTML-Fassung, auch wenn die Nachricht als Text angezeigt wird,
- im angezeigten Text Nummern nach `tel:`, „Tel.“, „Telefon“, „Telefonnummer“, „Phone“, „Mobil“ oder „Handy“ in derselben Zeile, ab fünf Ziffern. Faxnummern und Zahlen ohne ein solches Wort nicht.

Es sind höchstens zehn je Nachricht. Bei verschlüsselten Nachrichten zählt nur der entschlüsselte Inhalt.

**Aus anderen Programmen und dem Browser:** Einstellungen → Telefon → „Als Telefonprogramm festlegen“ (Windows, Linux). Unter Windows wählt man die App danach in den Standard-Apps bei „TEL“. Unter macOS steht die Auswahl in „Telefon“ oder „FaceTime“ → Einstellungen → Allgemein; in manchen Versionen von macOS 26 fehlt sie. Ein Klick auf eine Nummer öffnet das Telefon mit der Nummer im Wählfeld. Ist die App gesperrt, wartet die Nummer bis zum Entsperren.

Schutz:

- Von außen wird nie automatisch gewählt, denn jede Webseite kann solche Links öffnen. Es braucht den Klick auf „Anrufen“.
- Angezeigt wird immer die Nummer, die gewählt wird, auch wenn der Linktext eine andere nennt. Ob sie kostenpflichtig ist, prüft die App nicht.
- Links mit `*` oder `#` werden verworfen. Solche Codes schalten bei manchen Anbietern z. B. eine Rufumleitung. Von Hand lassen sie sich weiter wählen.

## Gesperrt

- Anrufe klingeln weiter und lassen sich annehmen. Dein Mikrofon ist danach zuerst aus: entsperren oder „Ohne Ende-zu-Ende sprechen“ drücken ([Grund](#ende-zu-ende-verschlüsseln)). Zu sehen ist nur die Nummer, weder der Name aus den Kontakten noch der vom Anbieter mitgeschickte.
- Unter dem Master-Passwort steht, ob das Telefon verbunden ist, ohne Server und Benutzername. Den Kreispfeil „Erneut versuchen“ gibt es nur entsperrt.
- Darunter steht der Zustand des Relays, wenn einer eingeschaltet ist: verbunden, wird verbunden oder getrennt, ohne Adresse und ohne Grund. Ist ein Matrix-Konto angemeldet, folgt ebenso der Zustand des Chats.
- Wählen, Kontakte und Anrufliste gibt es nur entsperrt. Gesperrt geführte Anrufe kommen beim Entsperren in die Anrufliste; wird die App vorher beendet, fehlen sie dort.
- Dafür liegen Server, Benutzername und gewählte Tongeräte unverschlüsselt in `telefon.json` im Konfigurationsordner. Das Passwort bleibt im Schlüsselbund des Systems und wird für die Anmeldung auch gesperrt gelesen.
- Abschaltbar unter Einstellungen → Telefon. Dann meldet sich das Telefon beim Sperren ab, und der Punkt ist gesperrt rot. Nach einem Neustart der App steht dort bis zum Entsperren nichts.

## Verbindung und Schutz

- **Direkt:** Anmeldung und Gespräche laufen nie durch den Relay, auch wenn er eingeschaltet ist. Anbieter und Netz sehen die IP-Adresse des Geräts.
- **TLS** verschlüsselt Anmeldung und Rufnummern bis zum Anbieter. Zertifikat und Servername werden immer geprüft ([tls-profil.md](tls-profil.md)). Schlägt die Prüfung fehl, geht nichts hinaus, und der Status nennt den Grund.
- **SRTP** (RFC 3711, `AES_CM_128_HMAC_SHA1_80`) verschlüsselt das Gespräch bis zum Anbieter und schützt es vor Veränderung und Wiederholung. Jedes Gespräch hat einen neuen Schlüssel. Er steht im SIP (SDES, RFC 4568), deshalb gibt es SRTP nur mit TLS. Im Gespräch steht „bis zum Anbieter verschlüsselt“.
- **Nicht bis zur Gegenstelle:** Mit TLS und SRTP allein kann der Anbieter mithören; ob der weitere Weg verschlüsselt ist, weiß die App nicht. Dagegen hilft nur die [Ende-zu-Ende-Verschlüsselung](#ende-zu-ende-verschlüsseln).
- **Kein Ausweichen:** Die App wechselt nie von selbst auf eine unverschlüsselte Verbindung. Mit SRTP werden unverschlüsselte Anrufe abgelehnt; eingehende stehen als verpasst in der Anrufliste, ausgehende als fehlgeschlagen.
- **Ohne TLS und SRTP nicht verschlüsselt:** Über UDP oder TCP lassen sich SIP und Ton auf dem Weg zum Anbieter mitlesen: wer mit wem telefoniert und das Gespräch selbst. Das Passwort wird nicht übertragen, nur eine MD5-Antwort (Digest). Wer sie mitliest, kann schwache Passwörter erraten; deshalb ein langes, eigenes Passwort verwenden.
- **Reißt eine TCP- oder TLS-Verbindung ab**, baut die App sie neu auf. Ein laufendes Gespräch bleibt bestehen, denn der Ton läuft getrennt über UDP.
- **Nur der eingetragene Server:** SIP-Pakete von anderen Adressen werden verworfen, Anfragen gehen nur an ihn, Umleitungen und Weiterleitungen werden nicht befolgt. Ton wird nur von der vereinbarten Adresse angenommen.
- **Mikrofon** nur im Gespräch: Beim Klingeln ist es aus, stummgeschaltet wird Stille gesendet.
- **Falsches Passwort:** Nach einer Ablehnung versucht es die App nicht von selbst erneut, damit der Anbieter den Zugang nicht sperrt.
- **Speicherorte:** Zugang und Anrufliste (höchstens 200 Einträge) im Tresor, Passwort im Schlüsselbund. Beides ist nicht in der Sicherungsdatei.
- **Codecs:** G.711 (A-law, µ-law), Tasten nach RFC 4733.

Firewall: ausgehend der SIP-Port des Anbieters (meist 5060 über UDP oder TCP, bei TLS 5061 über TCP) und UDP zu den von ihm genannten RTP-Ports. Feste eingehende Ports braucht die App nicht. Hinter NAT muss der Anbieter den Ton an die Absenderadresse zurückschicken, wie es bei den meisten üblich ist; STUN gibt es nicht.

## Vorgabe durch den Relay

Der Betreiber des Relays kann den Zugang in der Client-Konfiguration mitliefern (`smc-config.v6`, [PROTOCOL.md](https://github.com/h2-invent-smc/secure-mail-relay/blob/main/PROTOCOL.md)):

```json
{
  "version": 6,
  "accounts": [],
  "dav": [],
  "sip": {
    "server": "sip.example.org",
    "port": 5060,
    "domain": "example.org",
    "username": "200",
    "auth_username": "erika200",
    "password": "…",
    "display_name": "Erika Beispiel"
  }
}
```

- Pflicht sind `server`, `username` und `password`. Version 6 enthält alles aus Version 5, also auch `meetling`.
- Verbindung und Verschlüsselung gibt es ab `smc-config.v7` (Version 6 plus zwei Felder in `sip`): `"transport": "tls" | "tcp" | "udp"` (Standard `"tls"`) und `"srtp": true` (nur mit `"tls"`). Ohne `port` gilt 5061, bei TCP und UDP 5060. Version 6 bedeutet immer UDP.
- Nach dem Anwenden ist der Zugang schreibgeschützt; das setzt der Kern durch. Ein selbst eingetragener Zugang wird ersetzt. Tongeräte und das Verhalten bei Sperre bleiben wählbar.
- Fehlt `sip` beim nächsten Anwenden, bleibt der Zugang erhalten und ist wieder bearbeitbar.
- Remote-Wipe „bereitgestellte Konten“ entfernt auch diesen Zugang.
- Ob das Telefon angezeigt wird, lässt sich ab `smc-config.v8` vorgeben (Version 7 plus zwei Felder auf oberster Ebene), unabhängig von `sip`:

  ```json
  "phone": { "enabled": false },
  "chat": { "enabled": true, "homeserver": "https://matrix.example.org" }
  ```

  - Der Schalter ist dann fest. Fehlt das Feld beim nächsten Anwenden oder werden die bereitgestellten Konten gelöscht, bleibt er, wie er ist, und ist wieder frei.
  - `chat` gilt für den Matrix-Chat, siehe [chat.md](chat.md).
- Ältere Clients lehnen Version 6, 7 bzw. 8 als Ganzes ab. Erst verteilen, wenn alle Clients aktuell sind.

## Grenzen

Kein Schlüsselaustausch über DTLS oder ZRTP, Ende-zu-Ende daher nur zwischen zwei Secure Mail Clients, keine Suche des Servers über DNS-SRV, kein STUN/ICE, kein Halten oder Vermitteln aus der App (Halten durch die Gegenseite geht), keine Notrufprüfung: Ob 110 und 112 gehen und welchen Standort sie melden, hängt vom Anbieter ab.

Für signierte macOS-Builds mit Hardened Runtime wird zusätzlich das Recht `com.apple.security.device.audio-input` nötig.
