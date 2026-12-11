-- Keeps the search index in step with the messages: their text and the names of files.
-- Placeholders ("Photo") are made when shown, so they are never found.
CREATE VIEW searchable AS
    SELECT rowid AS id, trim(coalesce(text, '') || ' ' || coalesce(json_extract(kind, '$.file_name'), '')) AS words
    FROM messages;

CREATE TRIGGER messages_found AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts (rowid, text, chat, id)
    SELECT new.rowid, words, new.chat, new.id FROM searchable WHERE id = new.rowid AND words <> '';
END;
CREATE TRIGGER messages_changed AFTER UPDATE OF text, kind ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.rowid;
    INSERT INTO messages_fts (rowid, text, chat, id)
    SELECT new.rowid, words, new.chat, new.id FROM searchable WHERE id = new.rowid AND words <> '';
END;
CREATE TRIGGER messages_gone AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.rowid;
END;

INSERT INTO messages_fts (rowid, text, chat, id)
SELECT s.id, s.words, m.chat, m.id FROM searchable s JOIN messages m ON m.rowid = s.id WHERE s.words <> '';
