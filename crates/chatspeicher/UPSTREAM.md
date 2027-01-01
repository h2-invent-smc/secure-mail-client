# Herkunft und Pflege

Die Speicherlogik stammt aus [`matrix-sdk-sqlite`](https://crates.io/crates/matrix-sdk-sqlite) 0.21.0 (The Matrix.org Foundation C.I.C., Apache-2.0, siehe `LICENSE-APACHE`). Grund für die eigene Fassung: Alle Chat-Daten sollen im Tresor liegen und seiner Sperre folgen (Entscheidung des Inhabers, #215).

## Was geändert ist

| Upstream | Hier |
| --- | --- |
| vier Datenbankdateien mit je mehreren Verbindungen | eine Datei `chat.db` mit einer Verbindung, verwaltet vom Tresor (`src/db.rs`, `crates/tresor/src/chat.rs`) |
| Verschlüsselung einzelner Werte | entfällt, SQLCipher verschlüsselt die ganze Datenbank samt Zeitstempeln |
| Tabellen `kv`, `events`, … | `chat_<speicher>_kv`, `chat_<speicher>_events`, … |
| eigene Migrationen | Migrationen in `crates/tresor/src/chat.rs`, Schema in `chat_schema.sql` |
| Verkleinern der Dateien | entfällt, der Tresor verwaltet seine Datei |
| Protokollierung von Argumenten, Raum- und Nachrichtenkennungen | entfernt |
| Schreiben scheitert, wenn das SDK den ersten Abschnitt eines Verlaufs nicht meldet | er wird ergänzt (`restore_first_chunk`), siehe `uebernehmen.py` |

Das Verschlüsselungsprotokoll selbst (Olm, Megolm) liegt unverändert in `matrix-sdk-crypto` und `vodozemac`. Dieser Crate speichert nur, was sie liefern.

`src/{crypto,state,event_cache,media}_store.rs` erzeugt `uebernehmen.py`. Diese Dateien nicht von Hand ändern. `src/search.rs` ist eigener Code.

Suche und Speichergrenze lesen und ändern die Tabellen `chat_event_cache_*` direkt (`src/search.rs`, Trigger in `crates/tresor/src/chat_search.sql`). Ändert upstream deren Aufbau oder die Reihenfolge beim Füllen einer Lücke (`replace_gap_at`), beides anpassen; `tests/suche.rs` prüft das gegen den Verlauf des SDK.

## Neue SDK-Version

Die SDK-Fassungen sind in `Cargo.toml` genau festgelegt. Alle Schritte gehören in einen Pull Request:

1. Fassung in `crates/chatspeicher/Cargo.toml` und `crates/chatkern/Cargo.toml` anheben, `cargo fetch`.
2. Neue Dateien unter `migrations/` und neue Schritte in `run_migrations` von `matrix-sdk-sqlite` durchsehen. Schemaänderungen als weitere Migration in `crates/tresor/src/chat.rs` anfügen, mit den Tabellennamen von hier. Umrechnungen vorhandener Daten übernehmen.
3. `python3 -I crates/chatspeicher/uebernehmen.py <Ordner von matrix-sdk-sqlite>`, dann `cargo fmt -p chatspeicher`. Das Skript bricht ab, wenn eine Stelle nicht mehr passt, und prüft jede SQL-Anweisung gegen `chat_schema.sql`. Spätere Migrationen dort ergänzen.
4. `src/utils.rs` und `src/error.rs` mit upstream vergleichen.
5. `cargo test -p chatspeicher` (Prüfreihe des SDK) und den Test mit Homeserver aus `docs/chat.md`.

Sicherheitsmeldungen zu `matrix-sdk-sqlite` betreffen auch diesen Crate; `cargo audit` erkennt sie hier nicht. Bei jeder Meldung zum Matrix-SDK prüfen.
