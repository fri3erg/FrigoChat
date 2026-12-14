-- Set on messages that were forwarded, by the user or to them.
ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0;
-- The message pinned at the top of a chat, for everybody in it, and until when.
ALTER TABLE chats ADD COLUMN pinned_message TEXT;
ALTER TABLE chats ADD COLUMN pinned_until INTEGER NOT NULL DEFAULT 0;
