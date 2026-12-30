# Meetling-Konferenzen

Konferenzen einer Meetling-Installation (jitsi-admin) lassen sich in Kalenderterminen erstellen, wie im [Outlook-Add-in](https://github.com/H2-invent/outlook_plugin_meetling). Genutzt wird dessen Schnittstelle ([Doku](https://github.com/H2-invent/jitsi-admin/wiki/Outlook-Plugin-API-Doku)).

## Bedienung

1. Einstellungen → Meetling: Adresse der Installation eingeben und anmelden. Es öffnet sich ein eigenes Fenster mit der gewohnten Anmeldung, auch mit SSO und zweitem Faktor.
2. Termin anlegen oder bearbeiten und den Knopf „Meetling-Konferenz“ einschalten. Er ist standardmäßig aus; ohne ihn entsteht keine Konferenz. Darunter steht, auf welchem Server sie entsteht. Bei mehreren Servern ist keiner vorgewählt; ohne Wahl wird der Termin nicht gespeichert. Ohne Anmeldung steht dort „Bei Meetling anmelden“, die Eingaben im Termin bleiben dabei erhalten.
3. Termin speichern. Dabei entsteht die Konferenz: Teilnahmelink, Einwahl und Bearbeitungslink kommen in die Notiz, „Meetling Konferenz“ in den Ort, falls er leer ist. Eingeladene erhalten den Link mit der Einladung.
4. Teilnehmen: „Öffnen“ unter „Links in diesem Termin“ startet die Konferenz im Browser des Systems.

Wird der Termin später gelöscht, bleibt sie in Meetling bestehen; die Schnittstelle kennt kein Löschen.

## Schutzgrenzen

- **Anmeldefenster:** privater Modus, nur HTTPS, keine Downloads, keine weiteren Fenster, keine Rechte an der App (`capabilities/default.json` gilt nur für `main`). Der Titel nennt den Host der Seite. Übernommen wird nur die Antwort des exakten Anmelde-Endpunkts der eingegebenen Adresse. Nach fünf Minuten, beim Sperren und beim Schließen der Einstellungen bzw. des Termins schließt es sich.
- **Token:** im Schlüsselbund des Systems; ohne Schlüsselbund nur bis zur Sperre im Arbeitsspeicher. Die Oberfläche erhält es nicht. Ausnahme ist der Ersatzweg „Im Browser anmelden“: Dort fügt der Nutzer die Antwort selbst ein. Adresse und Anzeigename liegen im Tresor.
- **Daten an Meetling:** Token und Server-ID. Titel, Zeit, Notiz und Teilnehmer werden nicht übertragen.
- **Links ohne Rückfrage:** Im Termin öffnen Links zur eigenen Installation sofort. Dazu müssen HTTPS, Host und Port der angemeldeten Installation genau übereinstimmen. Alle anderen Links, auch zu fremden Meetling-Installationen, werden weiter bestätigt, in Mails immer.
- **Kein zweiter Versuch:** Bricht die Verbindung beim Anlegen ab, meldet die App, dass der Ausgang unklar ist, speichert den Termin nicht und schaltet den Knopf aus. Automatisch wiederholt wird nichts.
- **Abmelden:** nur auf diesem Gerät oder überall. „Überall“ widerruft das Token auf dem Server; es gilt je Nutzer, also auch für das Outlook-Add-in.

## Adresse vorgeben

Der Betreiber des Relays kann die Installation in der Client-Konfiguration vorgeben (`smc-config.v5`, [PROTOCOL.md](https://github.com/h2-invent-smc/secure-mail-relay/blob/main/PROTOCOL.md)):

```json
{"version": 5, "accounts": [], "dav": [], "meetling": {"url": "https://meet.example.org/"}}
```

- Nach dem Anwenden steht die Adresse fest. Das setzt der Kern durch, nicht nur die Oberfläche. Anmelden muss sich der Nutzer selbst.
- Eine Anmeldung bei einer anderen Installation wird vom Gerät entfernt.
- Fehlt `meetling` beim nächsten Anwenden, ist die Adresse wieder frei wählbar.
- Remote-Wipe „bereitgestellte Konten“ entfernt auch Vorgabe und Anmeldung.
- Ältere Clients lehnen Version 5 als Ganzes ab. Erst verteilen, wenn alle Clients aktuell sind.

## Mit Relay

API und Anmeldefenster laufen durch den Tunnel, nie direkt. Der Relay muss die Hosts der Meetling-Installation **und** der Anmeldung (SSO, eingebundene Skripte) in `allowed_hosts` erlauben.

Unter macOS lässt sich der Proxy eines einzelnen Fensters erst ab Version 14 setzen, und die nötige Bibliothek würde den Start auf älteren Versionen verhindern. Mit Relay bleibt dort deshalb nur „Im Browser anmelden“. Der Systembrowser nutzt den Relay nicht.
