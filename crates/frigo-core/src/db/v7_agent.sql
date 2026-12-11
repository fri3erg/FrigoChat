-- What the assistant did. Never what was written, nor the names of files.
CREATE TABLE agent_log (
    id     INTEGER PRIMARY KEY,
    ts     INTEGER NOT NULL,
    caller TEXT NOT NULL, -- who asked: 'pc' is Claude used by the user on this PC
    action TEXT NOT NULL,
    chat   TEXT,
    detail TEXT NOT NULL, -- how much, such as "20 messages"
    result TEXT NOT NULL
);
CREATE INDEX agent_log_by_ts ON agent_log (ts);
