-- WhatsApp gives this time in milliseconds, and it was stored as it came.
UPDATE stickers SET last_used = last_used / 1000 WHERE last_used > 100000000000;
