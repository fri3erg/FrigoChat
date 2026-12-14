-- The user's to-dos, kept from their own chat by the check.
CREATE TABLE todos (
    id          INTEGER PRIMARY KEY,
    text        TEXT NOT NULL,
    category    TEXT NOT NULL,
    due         TEXT,
    state       TEXT NOT NULL CHECK (state IN ('open', 'probably_done', 'done', 'dismissed')),
    evidence    TEXT,
    source_chat TEXT NOT NULL,
    source_id   TEXT NOT NULL,
    created     INTEGER NOT NULL,
    changed     INTEGER NOT NULL,
    UNIQUE (source_id, text)
);
