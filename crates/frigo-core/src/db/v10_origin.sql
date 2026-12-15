-- Where the user's own messages were written: 'phone', 'here' (this FrigoChat) or 'other' (another linked device).
-- NULL when not known, which never counts for the assistant.
ALTER TABLE messages ADD COLUMN origin TEXT;
-- The own-chat messages the assistant used, so the to-do check leaves them out: the requests, the answers inside a
-- conversation, and the confirmations.
CREATE TABLE assistant_messages (
    chat TEXT NOT NULL,
    id   TEXT NOT NULL,
    role TEXT NOT NULL,
    PRIMARY KEY (chat, id)
) WITHOUT ROWID;
