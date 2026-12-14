-- Set on messages that were forwarded, by the user or to them.
ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0;
