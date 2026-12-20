DROP TRIGGER said_comes;
DROP TRIGGER said_goes;
DROP TRIGGER said_changes;
DROP TABLE said_index;

CREATE TABLE ordinary_events (
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (thread, seq)
) STRICT;
INSERT INTO ordinary_events (thread, seq, body)
SELECT thread, seq, body FROM events ORDER BY thread, seq;
DROP TABLE events;
ALTER TABLE ordinary_events RENAME TO events;

CREATE TABLE said_without_words (
    id INTEGER PRIMARY KEY,
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    message TEXT,
    files TEXT,
    by TEXT NOT NULL
) STRICT;
INSERT INTO said_without_words (id, thread, seq, at_ms, message, files, by)
SELECT id, thread, seq, at_ms, message, files, by FROM said ORDER BY id;
DROP TABLE said;
ALTER TABLE said_without_words RENAME TO said;
CREATE INDEX said_by_thread ON said (thread, message);
CREATE INDEX said_by_file ON said (files, thread) WHERE files IS NOT NULL;

CREATE VIRTUAL TABLE said_index USING fts5 (
    words, content = '', contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER said_goes AFTER DELETE ON said BEGIN
    DELETE FROM said_index WHERE rowid = old.id;
END;

DELETE FROM settings WHERE key = 'threads-made-small';
