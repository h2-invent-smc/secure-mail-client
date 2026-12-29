# Matrix-Chat

Stand: Grundlage (Schritt 1 von #215). Es gibt noch keine Oberfläche; Anmeldung und Räume folgen.

## Schutzgrenzen

- **Speicher:** Nachrichten, Raumdaten, Medien und Chat-Schlüssel liegen in `chat.db` im Ordner des Tresors, verschlüsselt mit SQLCipher wie `daten.db`. Der Schlüssel ist zufällig und liegt nur in `daten.db`: Ohne entsperrten Tresor lässt sich der Chat nicht öffnen.
- **Getrennt von Mail:** Beide Dateien haben eine eigene Verbindung. Laden, Suchen und Speichern im Chat halten Mail nicht auf.
- **Sperre:** Jeder Zugriff auf Chat-Daten ist an die Chat-Sitzung gebunden, in der die Verbindung entstand. Nach einer Sperre wird nichts mehr gelesen oder gespeichert, auch nicht nach dem nächsten Entsperren. Was gesperrt eintrifft, holt die App danach beim Homeserver ab.
- **Neuer Datenschlüssel:** Der Chat erhält dabei ebenfalls einen neuen Schlüssel. Bricht es ab, liegen alter und neuer Schlüssel im Tresor, und das nächste Öffnen nimmt den passenden. Ein unlesbarer Chat verhindert die Erneuerung nicht.
- **Löschen:** Abmelden und Remote-Wipe löschen zuerst den Schlüssel, dann die Dateien. „Master-Passwort vergessen“ entfernt beide Datenbanken.
- **Verbindung:** nur HTTPS nach `docs/tls-profil.md`, ohne Weiterleitungen, direkt zum Homeserver und nicht über den Relay. Der Homeserver sieht die IP-Adresse des Geräts.
- **Verschlüsselung:** `matrix-sdk-crypto`. Nur Geräte, die ihr Besitzer bestätigt hat, erhalten Nachrichtenschlüssel.

## Aufbau

- `crates/chatkern`: Verbindung und Sitzung
- `crates/chatspeicher`: Speicher des SDK im Tresor; Herkunft und Pflege in `UPSTREAM.md`

## Test mit Homeserver

`cargo test` prüft Speicher, Sperre und TLS ohne fremden Server. Der Test mit zwei Nutzern und verschlüsselten Nachrichten braucht einen lokalen Homeserver mit offener Registrierung, z. B. Synapse:

```
SMC_MATRIX_TEST=127.0.0.1:8008 cargo test -p chatkern -- --ignored
```
