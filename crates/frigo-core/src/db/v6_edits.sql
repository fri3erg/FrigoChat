-- Set when the sender changed the text later.
ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;
