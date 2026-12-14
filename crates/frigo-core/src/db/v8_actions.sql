-- Set on messages that were forwarded, by the user or to them.
ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0;
-- The message pinned at the top of a chat, for everybody in it, and until when.
ALTER TABLE chats ADD COLUMN pinned_message TEXT;
ALTER TABLE chats ADD COLUMN pinned_until INTEGER NOT NULL DEFAULT 0;
-- The latest vote of each person in each poll. `options` is a JSON list of the chosen options.
CREATE TABLE poll_votes (
    chat    TEXT NOT NULL,
    poll_id TEXT NOT NULL,
    voter   TEXT NOT NULL,
    from_me INTEGER NOT NULL,
    options TEXT NOT NULL,
    ts      INTEGER NOT NULL,
    PRIMARY KEY (chat, poll_id, voter)
) WITHOUT ROWID;
