-- Tabellen des Matrix-Chats (0.2.0), Stand matrix-sdk-sqlite 0.21.0.
-- Schema aus matrix-sdk-sqlite (Apache-2.0), Tabellen je Speicher umbenannt.
-- Läuft einmal als erste Migration von `chat.db`; danach nicht mehr ändern, sondern
-- eine weitere Migration anfügen. Siehe crates/chatspeicher/UPSTREAM.md.

CREATE TABLE chat_crypto_kv (
    key TEXT PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE chat_crypto_session (
    session_id BLOB PRIMARY KEY NOT NULL,
    sender_key BLOB NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_inbound_group_session (
    session_id BLOB PRIMARY KEY NOT NULL,
    room_id BLOB NOT NULL,
    backed_up INTEGER NOT NULL,
    data BLOB NOT NULL,
    sender_key BLOB, sender_data_type INTEGER);
CREATE TABLE chat_crypto_outbound_group_session (
    room_id BLOB PRIMARY KEY NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_device (
    user_id BLOB NOT NULL,
    device_id BLOB NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (user_id, device_id)
);
CREATE TABLE chat_crypto_identity (
    user_id BLOB PRIMARY KEY NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_tracked_user (
    user_id BLOB PRIMARY KEY NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_olm_hash (
    data BLOB PRIMARY KEY NOT NULL
);
CREATE TABLE chat_crypto_key_requests (
    request_id BLOB PRIMARY KEY NOT NULL,
    sent_out INTEGER NOT NULL,
    data BLOB NOT NULL,
    info BLOB);
CREATE TABLE chat_crypto_room_settings(
    room_id BLOB PRIMARY KEY NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_direct_withheld_info (
    session_id BLOB PRIMARY KEY NOT NULL,
    room_id BLOB NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_lease_locks (
    key TEXT PRIMARY KEY NOT NULL,
    holder TEXT NOT NULL,
    expiration REAL NOT NULL,
    generation INTEGER NOT NULL DEFAULT 1);
CREATE TABLE chat_crypto_received_room_key_bundle
(
    room_id BLOB NOT NULL,
    sender_user_id BLOB NOT NULL,
    bundle_data BLOB NOT NULL
);
CREATE TABLE chat_crypto_room_key_backups_fully_downloaded (
    room_id BLOB PRIMARY KEY NOT NULL
);
CREATE TABLE chat_crypto_rooms_pending_key_bundle
(
    room_id BLOB PRIMARY KEY NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_crypto_secrets_inbox (
    secret_name BLOB NOT NULL,
    secret BLOB NOT NULL
);
CREATE INDEX chat_crypto_session_sender_key_idx
    ON chat_crypto_session (sender_key);
CREATE INDEX chat_crypto_inbound_group_session_room_id_idx
    ON chat_crypto_inbound_group_session (room_id);
CREATE INDEX chat_crypto_device_user_id
    ON chat_crypto_device (user_id);
CREATE INDEX chat_crypto_inbound_group_session_sender_key_sender_data_type_idx
    ON chat_crypto_inbound_group_session (sender_key, sender_data_type, session_id);
CREATE UNIQUE INDEX chat_crypto_received_room_key_bundle_room_id_user_id_idx
    ON chat_crypto_received_room_key_bundle (room_id, sender_user_id);
CREATE INDEX chat_crypto_direct_withheld_info_room_id_idx
    ON chat_crypto_direct_withheld_info (room_id);
CREATE UNIQUE INDEX chat_crypto_secrets_inbox_secret_name_secret_idx
    ON chat_crypto_secrets_inbox (secret_name, secret);
CREATE UNIQUE INDEX chat_crypto_key_request_info_idx
    ON chat_crypto_key_requests (info);
CREATE TABLE chat_state_kv (
    key TEXT PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE chat_state_kv_blob (
    key BLOB PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE chat_state_state_event (
    room_id BLOB NOT NULL,
    event_type BLOB NOT NULL,
    state_key BLOB NOT NULL,
    stripped BOOLEAN NOT NULL,
    event_id BLOB,
    data BLOB NOT NULL,
    PRIMARY KEY (room_id, event_type, state_key)
);
CREATE TABLE chat_state_global_account_data (
    event_type BLOB PRIMARY KEY NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_state_room_account_data (
    room_id BLOB NOT NULL,
    event_type BLOB NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (room_id, event_type)
);
CREATE TABLE chat_state_member (
    room_id BLOB NOT NULL,
    user_id BLOB NOT NULL,
    membership BLOB NOT NULL,
    stripped BOOLEAN NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (room_id, user_id)
);
CREATE TABLE chat_state_profile (
    room_id BLOB NOT NULL,
    user_id BLOB NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (room_id, user_id)
);
CREATE TABLE chat_state_receipt (
    room_id BLOB NOT NULL,
    user_id BLOB NOT NULL,
    receipt_type BLOB NOT NULL,
    thread BLOB NOT NULL,
    event_id BLOB NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (room_id, user_id, receipt_type, thread)
);
CREATE TABLE chat_state_display_name (
    room_id BLOB NOT NULL,
    name BLOB NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (room_id, name)
);
CREATE TABLE chat_state_room_info (
    room_id BLOB PRIMARY KEY NOT NULL,
    state BLOB NOT NULL,
    data BLOB NOT NULL
);
CREATE TABLE chat_state_send_queue_events (
    room_id BLOB NOT NULL,
    room_id_val BLOB NOT NULL,
    transaction_id BLOB NOT NULL,
    content BLOB NOT NULL,
    wedge_reason BLOB, priority INTEGER NOT NULL DEFAULT 0, created_at INTEGER DEFAULT NULL,
    PRIMARY KEY (room_id, transaction_id)
);
CREATE TABLE chat_state_dependent_send_queue_events (
    room_id BLOB NOT NULL,
    parent_transaction_id BLOB NOT NULL,
    own_transaction_id BLOB NOT NULL,
    parent_key BLOB NULL,
    content BLOB NOT NULL,
    created_at INTEGER DEFAULT NULL);
CREATE TABLE chat_state_thread_subscriptions (
    room_id BLOB NOT NULL,
    event_id BLOB NOT NULL,
    status TEXT NOT NULL, bump_stamp INTEGER,
    PRIMARY KEY (room_id, event_id)
);
CREATE TABLE chat_state_global_profiles (
    user_id BLOB PRIMARY KEY NOT NULL,
    profile_data BLOB NOT NULL
);
CREATE TABLE chat_state_unavailable_global_profiles (
    user_id BLOB PRIMARY KEY NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX chat_state_state_event_room_id_event_type_stripped_event_id
    ON chat_state_state_event (room_id, event_type, stripped, event_id);
CREATE INDEX chat_state_member_room_id_membership
    ON chat_state_member (room_id, membership);
CREATE INDEX chat_state_receipt_room_id_receipt_type_thread_id_event_id
    ON chat_state_receipt (room_id, receipt_type, thread, event_id);
CREATE INDEX chat_state_room_info_room_id_state
    ON chat_state_room_info (room_id, state);
CREATE TABLE chat_event_cache_kv (
    key TEXT PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE chat_event_cache_lease_locks (
    key TEXT PRIMARY KEY NOT NULL,
    holder TEXT NOT NULL,
    expiration REAL NOT NULL,
    generation INTEGER NOT NULL DEFAULT 1);
CREATE TABLE chat_event_cache_linked_chunks (
    linked_chunk_id BLOB NOT NULL,
    id INTEGER NOT NULL,
    previous INTEGER,
    next INTEGER,
    type TEXT CHECK(type IN ('E', 'G')) NOT NULL,
    PRIMARY KEY (linked_chunk_id, id)
)
WITHOUT ROWID;
CREATE TABLE chat_event_cache_gap_chunks (
    linked_chunk_id BLOB NOT NULL,
    chunk_id INTEGER NOT NULL,
    prev_token BLOB NOT NULL,
    PRIMARY KEY (linked_chunk_id, chunk_id),
    FOREIGN KEY (chunk_id, linked_chunk_id) REFERENCES chat_event_cache_linked_chunks(id, linked_chunk_id) ON DELETE CASCADE
)
WITHOUT ROWID;
CREATE TABLE chat_event_cache_events (
    room_id BLOB NOT NULL,
    event_id BLOB NOT NULL,
    event_type BLOB NOT NULL,
    session_id BLOB NULL,
    content BLOB NOT NULL,
    relates_to BLOB,
    rel_type BLOB, timestamp INTEGER, state_key BLOB NULL,
    PRIMARY KEY (event_id)
)
WITHOUT ROWID;
CREATE TABLE chat_event_cache_threads (
    linked_chunk_id BLOB NOT NULL,
    room_id BLOB NOT NULL,
    event_id BLOB NOT NULL,
    info BLOB NOT NULL,
    PRIMARY KEY (linked_chunk_id, room_id)
)
WITHOUT ROWID;
CREATE TABLE chat_event_cache_event_chunks (
    linked_chunk_id BLOB NOT NULL,
    chunk_id INTEGER NOT NULL,
    event_id BLOB NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY (linked_chunk_id, chunk_id, position),
    UNIQUE (linked_chunk_id, event_id),
    FOREIGN KEY (linked_chunk_id, chunk_id) REFERENCES chat_event_cache_linked_chunks(linked_chunk_id, id) ON DELETE CASCADE
)
WITHOUT ROWID;
CREATE INDEX chat_event_cache_relates_to_idx
    ON chat_event_cache_events (room_id, relates_to);
CREATE INDEX chat_event_cache_relates_to_rel_type_idx
    ON chat_event_cache_events (room_id, relates_to, rel_type);
CREATE INDEX chat_event_cache_event_type_index
    ON chat_event_cache_events (room_id, event_type, session_id);
CREATE INDEX chat_event_cache_event_chunks_event_id_idx ON chat_event_cache_event_chunks (event_id);
CREATE INDEX chat_event_cache_events_timestamp_idx
    ON chat_event_cache_events (room_id, timestamp);
CREATE INDEX chat_event_cache_events_state_key_timestamp_idx
    ON chat_event_cache_events (room_id, state_key, timestamp);
CREATE INDEX chat_event_cache_events_room_session_idx
    ON chat_event_cache_events (room_id, session_id);
CREATE TABLE chat_media_kv (
    key TEXT PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE chat_media_media (
    uri BLOB NOT NULL,
    format BLOB NOT NULL,
    data BLOB NOT NULL,
    last_access INTEGER NOT NULL,
    ignore_policy BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (uri, format)
);
CREATE TABLE chat_media_lease_locks (
    key TEXT PRIMARY KEY NOT NULL,
    holder TEXT NOT NULL,
    expiration REAL NOT NULL,
    generation INTEGER NOT NULL DEFAULT 1);
