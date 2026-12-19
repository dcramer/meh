CREATE TABLE connector_calls (
    id INTEGER PRIMARY KEY,
    connector TEXT NOT NULL,
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    took_ms INTEGER NOT NULL,
    error TEXT
) STRICT;

CREATE INDEX newest_calls_of_a_connector ON connector_calls (connector, id);

CREATE INDEX connector_calls_of_a_thread ON connector_calls (thread);

CREATE TABLE connector_days (
    connector TEXT NOT NULL,
    day INTEGER NOT NULL,
    calls INTEGER NOT NULL,
    PRIMARY KEY (connector, day)
) STRICT, WITHOUT ROWID;

INSERT INTO connector_days (connector, day, calls)
SELECT its.key, CAST(days.key AS INTEGER), CAST(days.value AS INTEGER)
FROM
    settings,
    json_each(iif(json_valid(settings.value), settings.value, '{}'), '$.calls') AS its,
    json_each(iif(its.type = 'object', its.value, '{}')) AS days
WHERE settings.key = 'connectors' AND days.type = 'integer';

UPDATE settings SET value = json_remove(value, '$.calls')
WHERE key = 'connectors' AND json_valid(value);
