-- To-dos shared between the user's PCs: an id both know, and what was last posted to the sync group.
ALTER TABLE todos ADD COLUMN uid TEXT;
ALTER TABLE todos ADD COLUMN posted INTEGER;
UPDATE todos SET uid = lower(hex(randomblob(8)));
CREATE UNIQUE INDEX todos_by_uid ON todos (uid);
