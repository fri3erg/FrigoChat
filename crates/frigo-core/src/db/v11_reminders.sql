-- The due time a reminder was sent for: a new due time is reminded again.
ALTER TABLE todos ADD COLUMN reminded TEXT;
