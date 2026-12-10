-- Names of people and groups. Kept apart from chats: group members may have no chat of their own.
CREATE TABLE contacts (
    jid   TEXT PRIMARY KEY,
    name  TEXT NOT NULL,
    saved INTEGER NOT NULL -- 1: from the address book, or a group's subject; 0: chosen by the person
) WITHOUT ROWID;

-- Messages up to this time (Unix seconds) have been read, here or on the phone.
ALTER TABLE chats ADD COLUMN read_ts INTEGER NOT NULL DEFAULT 0;
