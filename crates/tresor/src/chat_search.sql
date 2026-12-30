-- Suche über den Chat (#215). Der Verlauf selbst liegt in
-- `chat_event_cache_events`; die Trigger merken jede Änderung vor, und
-- `crates/chatspeicher/src/search.rs` arbeitet sie in kleinen Schritten ab.
CREATE TABLE chat_search_queue (
    event_id BLOB PRIMARY KEY NOT NULL
)
WITHOUT ROWID;
CREATE TRIGGER chat_search_insert AFTER INSERT ON chat_event_cache_events BEGIN
    INSERT OR IGNORE INTO chat_search_queue VALUES (new.event_id);
END;
CREATE TRIGGER chat_search_update AFTER UPDATE ON chat_event_cache_events BEGIN
    INSERT OR IGNORE INTO chat_search_queue VALUES (new.event_id);
END;
CREATE TRIGGER chat_search_delete AFTER DELETE ON chat_event_cache_events BEGIN
    INSERT OR IGNORE INTO chat_search_queue VALUES (old.event_id);
END;
INSERT INTO chat_search_queue SELECT event_id FROM chat_event_cache_events;

CREATE TABLE chat_search_messages (
    id INTEGER PRIMARY KEY,
    event_id BLOB NOT NULL UNIQUE,
    room_id BLOB NOT NULL,
    sender TEXT NOT NULL,
    time INTEGER NOT NULL,
    -- Ohne Schlüssel nicht lesbar; `text` ist dann leer.
    unreadable INTEGER NOT NULL CHECK (unreadable IN (0, 1)),
    -- Die Bearbeitung, aus der `text` stammt.
    edit_id BLOB,
    text TEXT NOT NULL
);
CREATE INDEX chat_search_time ON chat_search_messages (time);
CREATE INDEX chat_search_edit ON chat_search_messages (edit_id) WHERE edit_id IS NOT NULL;
CREATE VIRTUAL TABLE chat_search_fts USING fts5(
    text,
    content = 'chat_search_messages', content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER chat_search_fts_insert AFTER INSERT ON chat_search_messages BEGIN
    INSERT INTO chat_search_fts (rowid, text) VALUES (new.id, new.text);
END;
CREATE TRIGGER chat_search_fts_delete AFTER DELETE ON chat_search_messages BEGIN
    INSERT INTO chat_search_fts (chat_search_fts, rowid, text) VALUES ('delete', old.id, old.text);
END;

-- Speichergrenze: Wo der Verlauf eine Lücke hatte, bleibt die Marke, mit der
-- der Homeserver alles davor liefert. Nur dort lässt sich Älteres entfernen
-- und später nachladen. Ein Block hinter einer Lücke entsteht nur, wenn sie
-- sich füllt; der Block, der bisher folgte (`next`), behält ihre Marke.
CREATE TABLE chat_search_tokens (
    linked_chunk_id BLOB NOT NULL,
    chunk_id INTEGER NOT NULL,
    prev_token BLOB NOT NULL,
    PRIMARY KEY (linked_chunk_id, chunk_id),
    FOREIGN KEY (linked_chunk_id, chunk_id)
        REFERENCES chat_event_cache_linked_chunks (linked_chunk_id, id) ON DELETE CASCADE
)
WITHOUT ROWID;
CREATE TRIGGER chat_search_token BEFORE INSERT ON chat_event_cache_linked_chunks
WHEN new.type = 'E' AND new.previous IS NOT NULL AND new.next IS NOT NULL
BEGIN
    INSERT OR REPLACE INTO chat_search_tokens
    SELECT new.linked_chunk_id, new.next, prev_token FROM chat_event_cache_gap_chunks
    WHERE linked_chunk_id = new.linked_chunk_id AND chunk_id = new.previous;
END;
