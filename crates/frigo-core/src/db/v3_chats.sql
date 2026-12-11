-- When the chat was pinned (Unix seconds); 0: not pinned.
ALTER TABLE chats ADD COLUMN pinned_ts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chats ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
-- A group the user is no longer in.
ALTER TABLE chats ADD COLUMN left_group INTEGER NOT NULL DEFAULT 0;

-- Profile pictures of people and groups.
CREATE TABLE pictures (
    jid        TEXT PRIMARY KEY,
    picture_id TEXT,            -- WhatsApp's id of the picture; NULL: none, or not visible to the user
    path       TEXT,
    checked_ts INTEGER NOT NULL -- Unix seconds; 0: ask again
) WITHOUT ROWID;
