# Matrix-Chat

Stand: Anmeldung und Verbindung (Schritt 2 von #215). Räume und Nachrichten folgen.

![Einstellungen, Reiter Chat: Schalter „Chat anzeigen“, angemeldetes Matrix-Konto mit grünem Punkt „Chat verbunden“ und Schalter „Verbunden bleiben“ für den gesperrten Zustand](bilder/chat-einstellungen.png)

## Einrichten

1. Einstellungen → Chat → „Chat anzeigen“. Standard ist aus: kein Reiter, keine Verbindung.
2. Matrix-Adresse (`@name:example.org`) oder Server eingeben. Die App sucht den Homeserver über `/.well-known/matrix/client`.
3. Bietet der Server OAuth 2.0 an, öffnet sich der Browser; sonst fragt die App Benutzername und Passwort ab. Server, die nur das ältere SSO anbieten, gehen nicht.

Es gibt ein Konto. Abmelden beendet die Sitzung beim Server und löscht alle Chat-Daten auf dem Gerät. Ausschalten trennt nur die Verbindung. Ist die Sitzung abgelaufen, meldet man sich mit demselben Konto neu an und behält die Daten; hat der Server das Gerät gelöscht, beginnt der Chat neu.

## Status

Punkt am Reiter, links unten im Chat, in den Einstellungen und auf dem Sperrbildschirm: grün verbunden, gelb wird verbunden, rot getrennt. Bei ungültigem Zertifikat oder abgelaufener Anmeldung steht der Grund dabei, auf dem Sperrbildschirm nie.

## Gesperrter Zustand

- Der Chat bleibt verbunden: Die App fragt den Homeserver jede Minute, ob die Sitzung noch gilt (`/account/whoami`), und erneuert bei Bedarf das Token. Nachrichten und Schlüssel ruft sie nicht ab.
- Dafür liegen Homeserver, Matrix-Adresse und Gerätekennung unverschlüsselt in `chat.json` im Konfigurationsordner, Token nie.
- Abschaltbar unter Einstellungen → Chat → „Verbunden bleiben“. Dann entfernt die App das Konto aus `chat.json` und trennt beim Sperren.
- Hinweise auf neue Nachrichten gibt es gesperrt noch nicht.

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
- **Verbindung:** nur HTTPS nach `docs/tls-profil.md`, ohne Weiterleitungen, direkt zum Homeserver und nicht über den Relay. Der Homeserver sieht die IP-Adresse des Geräts.
- **Verschlüsselung:** `matrix-sdk-crypto`. Nur Geräte, die ihr Besitzer bestätigt hat, erhalten Nachrichtenschlüssel.

## Aufbau

- `crates/chatkern`: Anmeldung, Verbindung und Sitzung
- `src-tauri/src/chat.rs`: Schalter, `chat.json`, Sperre und Status
- `crates/chatspeicher`: Speicher des SDK im Tresor; Herkunft und Pflege in `UPSTREAM.md`

## Test mit Homeserver

`cargo test` prüft Speicher, Sperre und TLS ohne fremden Server. Der Test mit zwei Nutzern und verschlüsselten Nachrichten braucht einen lokalen Homeserver mit offener Registrierung, z. B. Synapse:

```
SMC_MATRIX_TEST=127.0.0.1:8008 cargo test -p chatkern -- --ignored
```
