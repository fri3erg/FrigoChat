CREATE TABLE chats (
    jid          TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    is_group     INTEGER NOT NULL,
    unread       INTEGER NOT NULL DEFAULT 0,
    last_ts      INTEGER NOT NULL DEFAULT 0,
    last_preview TEXT NOT NULL DEFAULT '',
    muted        INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE INDEX chats_by_last_ts ON chats (last_ts DESC);

-- A message may arrive before its chat, so there is no foreign key to chats.
CREATE TABLE messages (
    chat        TEXT NOT NULL,
    id          TEXT NOT NULL,
    sender      TEXT NOT NULL,
    from_me     INTEGER NOT NULL,
    ts          INTEGER NOT NULL,
    kind        TEXT NOT NULL, -- JSON of model::MessageKind
    text        TEXT,
    quoted_id   TEXT,
    media_mime  TEXT,          -- NULL when the message has no media
    media_size  INTEGER,
    media_path  TEXT,
    media_state TEXT,
    status      INTEGER NOT NULL,
    PRIMARY KEY (chat, id)
);
CREATE INDEX messages_by_ts ON messages (chat, ts);

CREATE TABLE reactions (
    chat   TEXT NOT NULL,
    id     TEXT NOT NULL,
    sender TEXT NOT NULL,
    emoji  TEXT NOT NULL,
    PRIMARY KEY (chat, id, sender)
) WITHOUT ROWID;

-- What the WhatsApp adapter needs to act on a message later: the addresses exactly as received,
-- and for media the original message, encrypted because it holds the media key.
CREATE TABLE message_source (
    chat       TEXT NOT NULL,
    id         TEXT NOT NULL,
    raw_chat   TEXT NOT NULL,
    raw_sender TEXT NOT NULL,
    from_me    INTEGER NOT NULL,
    payload    BLOB,
    PRIMARY KEY (chat, id)
) WITHOUT ROWID;

CREATE TABLE kv (
    key   TEXT PRIMARY KEY,
    value BLOB NOT NULL
) WITHOUT ROWID;

CREATE VIRTUAL TABLE messages_fts USING fts5 (
    text,
    chat UNINDEXED,
    id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);
