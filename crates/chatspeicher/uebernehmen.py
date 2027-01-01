#!/usr/bin/env python3
"""Übernimmt die Speicherlogik aus `matrix-sdk-sqlite` in diese Crate.

Aufruf: python3 -I uebernehmen.py <Ordner von matrix-sdk-sqlite>

Das Skript schreibt nur `src/{crypto,state,event_cache,media}_store.rs`.
Öffnen, Verbindungen, Migrationen und Verkleinern der Datenbank entfallen: Das
übernimmt der Tresor (`src/db.rs`). Jede Tabelle erhält einen Namen je
Speicher, weil alle in derselben Datenbank liegen. Passt eine Stelle nicht
mehr zur neuen Fassung, bricht das Skript ab. Siehe UPSTREAM.md.
"""
import pathlib
import re
import sqlite3
import sys

SRC = pathlib.Path(sys.argv[1]) / "src"
OUT = pathlib.Path(__file__).resolve().parent / "src"

STORES = {
    "crypto": (
        "SqliteCryptoStore",
        "kv session inbound_group_session outbound_group_session device identity tracked_user"
        " olm_hash key_requests room_settings direct_withheld_info lease_locks"
        " received_room_key_bundle room_key_backups_fully_downloaded rooms_pending_key_bundle"
        " secrets_inbox",
    ),
    "state": (
        "SqliteStateStore",
        "kv kv_blob state_event global_account_data room_account_data member profile receipt"
        " display_name room_info send_queue_events dependent_send_queue_events"
        " thread_subscriptions global_profiles unavailable_global_profiles",
    ),
    "event_cache": (
        "SqliteEventCacheStore",
        "kv lease_locks linked_chunks gap_chunks events threads event_chunks",
    ),
    "media": ("SqliteMediaStore", "kv media lease_locks"),
}


# Das SDK verwirft die Meldung über den ersten Abschnitt eines gerade geöffneten
# Threads, wenn vor dessen erster Nachricht ein Schlüssel eintrifft
# (`ThreadEventCache::replace_in_memory_utds`). Ohne ihn scheitert jedes
# weitere Schreiben, und der Thread zeigt bis zum Neustart nichts Neues.
# Entfällt, sobald das SDK den Abschnitt selbst meldet.
FIRST_CHUNK = """
/// Legt den ersten, leeren Abschnitt an, wenn `updates` auf ihm aufbaut und vom
/// Verlauf noch nichts gespeichert ist: Das SDK lässt ihn unter Umständen aus.
fn restore_first_chunk(
    txn: &Transaction<'_>,
    linked_chunk_id: &Key,
    updates: &[Update<Event, Gap>],
) -> rusqlite::Result<()> {
    let base = match updates.first() {
        Some(Update::NewItemsChunk { previous, .. } | Update::NewGapChunk { previous, .. }) => {
            *previous
        }
        Some(Update::PushItems { at, .. }) => Some(at.chunk_identifier()),
        _ => None,
    };
    if base.is_none_or(|id| id.index() != 0) {
        return Ok(());
    }
    let stored: bool = txn.query_row(
        "SELECT EXISTS(SELECT 1 FROM chat_event_cache_linked_chunks WHERE linked_chunk_id = ?)",
        (linked_chunk_id,),
        |row| row.get(0),
    )?;
    if stored {
        return Ok(());
    }
    insert_chunk(txn, linked_chunk_id, None, 0, None, CHUNK_TYPE_EVENT_TYPE_STRING)
}
"""


def rename(sql, prefix, tables):
    names = "|".join(sorted(tables.split(), key=len, reverse=True))
    out = re.sub(
        rf'\b(FROM|INTO|UPDATE|JOIN|TABLE|ON|REFERENCES)(\s+"?)({names})\b(?!\.)',
        rf"\1\2chat_{prefix}_\3",
        sql,
    )
    # Zweite Tabelle nach Komma: `FROM a x, b`.
    out = re.sub(rf"(\bFROM\s+\w+(?:\s+\w+)?,\s*)({names})\b", rf"\1chat_{prefix}_\2", out)
    # Spalten mit Tabellennamen davor, z. B. `events.content`.
    return re.sub(rf"(?<![\w.:&\"])({names})\.(?=[a-z_]+\b(?!\())", rf"chat_{prefix}_\1.", out)


def rename_strings(code, prefix, tables):
    """Nur Zeichenketten anfassen, die SQL enthalten."""
    pat = re.compile(r'r#"(.*?)"#|"((?:[^"\\]|\\.)*)"', re.S)

    def one(m):
        s = m.group(0)
        if not re.search(r"\b(SELECT|INSERT|UPDATE|DELETE|FROM|JOIN|WHERE)\b", s):
            return s
        return rename(s, prefix, tables)

    # Kommentare auslassen: Anführungszeichen darin verschieben sonst alles.
    parts = re.split(r"(^\s*//.*$)", code, flags=re.M)
    joined, holes = "", []
    for i, p in enumerate(parts):
        if i % 2:
            holes.append(p)
            joined += f"\x00{len(holes) - 1}\x00"
        else:
            joined += p
    joined = pat.sub(one, joined)
    return re.sub(r"\x00(\d+)\x00", lambda m: holes[int(m.group(1))], joined)


def cut_item(lines, pattern):
    """Entfernt eine Funktion samt Kommentaren und Attributen davor."""
    hits = [i for i, l in enumerate(lines) if re.match(pattern, l)]
    if len(hits) != 1:
        sys.exit(f"{pattern}: {len(hits)} Treffer")
    start = end = hits[0]
    indent = re.match(r"\s*", lines[start]).group(0)
    while lines[end] != indent + "}":
        end += 1
    while start > 0 and re.match(r"\s*(//|#\[)", lines[start - 1]):
        start -= 1
    if end + 1 < len(lines) and lines[end + 1] == "":
        end += 1
    del lines[start : end + 1]


def check_sql(code, name):
    """Übersetzt jede SQL-Anweisung gegen das Schema des Tresors."""
    db = sqlite3.connect(":memory:")
    db.executescript((OUT.parent.parent / "tresor/src/chat_schema.sql").read_text())
    plain = re.sub(r"^\s*//.*$", "", code, flags=re.M)
    count = 0
    for m in re.finditer(r'r#"(.*?)"#|"((?:[^"\\]|\\.)*)"', plain, re.S):
        sql = m.group(1) or re.sub(r"\\\n\s*", "", m.group(2) or "").replace('\\"', '"')
        if not re.match(r"\s*(SELECT|INSERT|UPDATE|DELETE|WITH|REPLACE)\b\s", sql):
            continue
        sql = sql.replace("{table}", "chat_state_global_profiles")
        sql = re.sub(r"\{[^}]*\}", "?", sql)
        try:
            db.execute("EXPLAIN " + sql, [None] * 99)
        except sqlite3.ProgrammingError:
            pass  # nur die Zahl der Parameter passt nicht
        except sqlite3.OperationalError as e:
            sys.exit(f"{name}: {e}\n{sql}")
        count += 1
    print(f"{name}: {count} SQL-Anweisungen geprüft")


def swap(code, old, new):
    if code.count(old) != 1:
        sys.exit(f"{code.count(old)} Treffer: {old[:60]}")
    return code.replace(old, new)


def convert(name):
    ty, tables = STORES[name]
    code = (SRC / f"{name}_store.rs").read_text()
    code = code[: code.index("#[cfg(test)]\nmod ")]
    lines = code.split("\n")
    cuts = [
        r"    pub async fn open\(",
        r"    pub async fn open_with_key\(",
        r"    pub async fn open_with_config\(",
        r"    (pub\(crate\) )?async fn open_with_pool\(",
        r"    async fn read\(",
        r"    (pub\(crate\) )?async fn write\(",
        r"    (pub )?async fn close\(",
        r"    (pub )?async fn reopen\(",
        r"    async fn get_size\(",
    ]
    if name == "state":
        cuts += [r"    async fn run_migrations\(", r"async fn init\("]
    else:
        cuts += [r"(pub\(crate\) )?async fn run_migrations\("]
    if name == "crypto":
        cuts += [r"    pub\(crate\) async fn create_raw\(", r"pub\(crate\) async fn initialize_store\("]
    else:
        cuts += [r"    pub async fn vacuum\(", r"    (pub )?async fn get_db_size\(", r"    async fn optimize\("]
    if name in ("event_cache", "media"):
        cuts += [r"    async fn pool_max_size\("]
        # close/reopen gibt es dort doppelt: im Typ und im Trait.
        for c in (r"    (pub )?async fn close\(", r"    (pub )?async fn reopen\("):
            cuts.remove(c)
        for word in ("close", "reopen"):
            while any(re.match(rf"    (pub )?async fn {word}\(", l) for l in lines):
                first = next(i for i, l in enumerate(lines) if re.match(rf"    (pub )?async fn {word}\(", l))
                lines[first] = lines[first].replace(f"fn {word}(", f"fn zz_{word}(")
                cut_item(lines, rf"    (pub )?async fn zz_{word}\(")
    for c in cuts:
        cut_item(lines, c)
    code = "\n".join(lines)

    # Felder: statt Verbindungsvorrat und Pfad nur der Zugang zum Tresor.
    code, n = re.subn(
        r"\n(?:    ///[^\n]*\n)+    connections: Arc<SqliteConnections>,\n"
        r"(?:\n(?:    ///[^\n]*\n)+    (?:db_path|pool_config|runtime_config): \w+,\n)+",
        "\n    /// Zugang zur Chat-Datenbank des Tresors.\n    db: Db,\n",
        code,
    )
    if n != 1:
        sys.exit(f"{name}: Felder nicht gefunden")

    if name in ("state", "event_cache", "media"):
        code = re.sub(r" *// [^\n]*vacuum[^\n]*\n(?: *// [^\n]*\n)*(?= *(?:if removed|conn\.incr))", "", code)
        code = re.sub(r" *// [^\n]*\n *// [^\n]*vacuum[^\n]*\n(?: *// [^\n]*\n)*(?= *(?:if removed|conn\.incr))", "", code)
    if name == "state":
        code = swap(code, "        conn.incremental_vacuum().await\n", "        Ok(())\n")
    if name == "media":
        code = swap(
            code,
            "        if removed {\n            conn.incremental_vacuum().await?;\n        }\n",
            "        let _ = removed;\n",
        )

    fields = {
        "crypto": "db: Db::new(vault, session),\n            static_account: Arc::new(RwLock::new(None)),\n"
        "            save_changes_lock: Default::default(),",
        "state": "db: Db::new(vault, session),",
        "event_cache": "encryption: Arc::new(Encryption {}),\n            db: Db::new(vault, session),",
        "media": "db,\n            media_service,",
    }[name]
    if name == "media":
        body = """        let db = Db::new(vault, session);
        let conn = db.read()?;
        let media_service = MediaService::new();
        let media_retention_policy = conn.get_serialized_kv(keys::MEDIA_RETENTION_POLICY).await?;
        let last_media_cleanup_time = conn.get_serialized_kv(keys::LAST_MEDIA_CLEANUP_TIME).await?;
        media_service.restore(media_retention_policy, last_media_cleanup_time);
"""
        sig = "pub async fn open(vault: Arc<Vault>, session: u64) -> Result<Self>"
        make = "Ok(Self {\n            " + fields + "\n        })"
    else:
        body, sig = "", "pub fn open(vault: Arc<Vault>, session: u64) -> Self"
        make = "Self {\n            " + fields + "\n        }"
    head = f"""impl {ty} {{
    /// Öffnet den Speicher im Tresor, gebunden an die Sitzung `session`:
    /// Nach einer Sperre lehnt er jeden Zugriff ab, auch wenn der Tresor
    /// inzwischen wieder entsperrt ist.
    {sig} {{
{body}        {make}
    }}

    async fn read(&self) -> Result<SqliteAsyncConn> {{
        self.db.read()
    }}

    {"pub(crate) " if name == "crypto" else ""}async fn write(&self) -> Result<OwnedMutexGuard<SqliteAsyncConn>> {{
        self.db.write().await
    }}
"""
    code = re.sub(rf"\nimpl {ty} \{{\n", lambda _: "\n" + head + "\n", code, count=1)

    # Schließen und Größe im Trait. Alle vier Speicher teilen sich eine Datei;
    # eine Größe je Speicher gibt es nicht.
    err = "" if name == "crypto" else ", Self::Error"
    tail = f"""
    async fn close(&self) -> Result<(){err}> {{
        self.db.close().await;
        Ok(())
    }}

    async fn reopen(&self) -> Result<(){err}> {{
        self.db.reopen();
        Ok(())
    }}

    async fn get_size(&self) -> Result<Option<usize>, Self::Error> {{
        Ok(None)
    }}
"""
    if name != "crypto":
        tail += """
    /// Der Tresor verwaltet seine Datei selbst; freie Seiten nutzt er weiter.
    async fn optimize(&self) -> Result<(), Self::Error> {
        Ok(())
    }
"""
    trait = {"crypto": "CryptoStore", "state": "StateStore", "event_cache": "EventCacheStore", "media": "MediaStore"}[name]
    m = re.search(rf"^impl {trait} for {ty} \{{$", code, re.M)
    end = code.index("\n}\n", m.end())
    code = code[:end].rstrip() + "\n" + tail.rstrip() + code[end:]

    # Eine zweite Verschlüsselung im verschlüsselten Tresor entfällt.
    code = re.sub(r"\n    store_cipher: Option<Arc<StoreCipher>>,\n", "\n", code)
    code = re.sub(r"struct Encryption \{\n    cipher: Option<StoreCipher>,\n\}", "struct Encryption {}", code)
    code = re.sub(
        r"    fn get_cypher\(&self\) -> Option<&StoreCipher> \{\n.*?\n    \}\n", "", code, flags=re.S
    )
    code = code.replace("use matrix_sdk_store_encryption::StoreCipher;\n", "")
    code = code.replace("use deadpool::managed::PoolConfig;\n", "")
    code = re.sub(
        r"use crate::\{\n.*?\n\};\n",
        lambda m: re.sub(
            r"    OpenStoreError, [^;]*?\n    connection::\{.*?\n    \},\n",
            "    db::{Connection as SqliteAsyncConn, Db},\n",
            m.group(0),
            flags=re.S,
        ),
        code,
        count=1,
        flags=re.S,
    )
    code = code.replace("use tracing::", "use tresor::Vault;\nuse tracing::", 1)
    code = re.sub(r"\n/// The database name\.\npub const DATABASE_NAME[^\n]*\n", "\n", code)
    code = re.sub(r"\nconst DATABASE_NAME[^\n]*\n", "\n", code)
    code = rename_strings(code, name, tables)
    if name == "state":
        for t in ("global_profiles", "unavailable_global_profiles"):
            code = swap(code, f'select_user_ids("{t}"', f'select_user_ids("chat_state_{t}"')
        code = re.sub(r"\n///[^\n]*\npub const DATABASE_NAME[^\n]*\n", "\n", code)
    if name == "crypto":
        code = re.sub(r"if let Some\(cipher\) = &self\.store_cipher \{\n.*?\n        \} else \{\n\s*(\w+)\n        \};", r"\1;", code, flags=re.S)
        code = code.replace("\n/// The database name.\n", "\n")
        code = re.sub(r"\nconst DATABASE_VERSION: u8 = \d+;\n", "", code)
        code = swap(code, "    fn get_static_account(", "    pub(crate) fn get_static_account(")
        code = swap(code, "Key::Plain(Vec::new())", "Key(Vec::new())")
    code = re.sub(r"    #\[cfg\(test\)\]\n    fn decode_thread_id\(.*?\n    \}\n\n", "", code, flags=re.S)
    code = code.replace("    /// Decode a thread ID (which is an [`EventId`]).\n", "")

    if name == "event_cache":
        code = code.replace('!(%event_id, "Trying', '!("Trying')
        code = swap(
            code,
            "            for update in updates {\n                match update {\n                    Update::NewItemsChunk",
            "            restore_first_chunk(txn, &hashed_linked_chunk_id, &updates)?;\n"
            "            for update in updates {\n                match update {\n                    Update::NewItemsChunk",
        )
        code = code.rstrip() + "\n" + FIRST_CHUNK
    if name == "state":
        code, n = re.subn(r"\n +\?room_id,(?=\n)", "", code)
        if n != 1:
            sys.exit("state: Protokollzeile nicht gefunden")
    # Protokollierung der Argumente (Raum- und Nachrichtenkennungen) entfällt.
    code = re.sub(r" *#\[instrument(?:\([^\]]*\))?\]\n", "", code)
    code = code.replace("#[cfg(not(tarpaulin_include))]\n", "")

    # Nicht mehr gebrauchte Importe.
    code = code.replace("    path::{Path, PathBuf},\n", "")
    code = code.replace(
        "use tokio::{\n    fs,\n    sync::{Mutex, OwnedMutexGuard},\n};\n",
        "use tokio::sync::{Mutex, OwnedMutexGuard};\n"
        if name == "crypto"
        else "use tokio::sync::OwnedMutexGuard;\n",
    )
    code = re.sub(r"SqliteKeyValueStoreAsyncConnExt,\s*SqliteKeyValueStoreConnExt,", "", code)
    for gone in {
        "crypto": ["GossippedSecret, ", "debug, ", "instrument, "],
        "state": [", SyncOrStrippedState", " migration_helpers::RoomInfoV1,", "            create::RoomCreateEventContent,\n", "instrument, "],
        "event_cache": ["debug, ", "instrument, "],
        "media": ["use tracing::{debug, instrument};\n"],
    }[name]:
        code = swap(code, gone, "")
    if name in ("crypto", "media"):
        code = code.replace("\n/// An SQLite-based", f'\nkey_value_table!("chat_{name}_kv");\n\n/// An SQLite-based', 1)
        code = code.replace("    utils::{\n", "    utils::{\n        key_value_table,", 1)
    check_sql(code, name)
    note = (
        "// Übernommen aus matrix-sdk-sqlite (Apache-2.0) und für den Tresor geändert,\n"
        "// siehe UPSTREAM.md. Erzeugt von uebernehmen.py.\n"
    )
    (OUT / f"{name}_store.rs").write_text(note + code.rstrip() + "\n")


if __name__ == "__main__":
    for n in STORES:
        convert(n)
