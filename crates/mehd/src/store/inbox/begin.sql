CREATE TABLE inbox (
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    place INTEGER NOT NULL,
    body TEXT,
    state TEXT NOT NULL,
    starts INTEGER NOT NULL,
    doubtful INTEGER NOT NULL,
    handover TEXT,
    heard_as INTEGER,
    event INTEGER,
    PRIMARY KEY (thread, id)
) STRICT, WITHOUT ROWID;
CREATE INDEX inbox_open ON inbox (thread, place) WHERE state IN ('waiting', 'handed');
CREATE TABLE outbox (
    n INTEGER PRIMARY KEY,
    to_thread TEXT NOT NULL,
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    tries INTEGER NOT NULL,
    next_at_ms INTEGER NOT NULL,
    UNIQUE (to_thread, id)
) STRICT;
ALTER TABLE threads ADD COLUMN owes_news INTEGER NOT NULL DEFAULT 0;

INSERT OR IGNORE INTO outbox (to_thread, id, body, tries, next_at_ms)
SELECT news ->> '$.parent',
       'over:' || (news ->> '$.thread') || ':' || line,
       json_object('is', 'over', 'finished', json_set(news, '$.line', line)),
       0,
       0
FROM (
    SELECT told.key AS at,
           told.value AS news,
           coalesce((
               SELECT iif(json_valid(summary), summary, '{}') ->> '$.seq' FROM threads
               WHERE id = told.value ->> '$.thread'
           ), 0) AS line
    FROM settings, json_each(iif(json_valid(settings.value), settings.value, '[]')) AS told
    WHERE settings.key = 'untold' AND told.type = 'object'
)
ORDER BY at;
DELETE FROM settings WHERE key = 'untold';

CREATE TEMP TABLE was AS
SELECT id,
       its ->> '$.parent' AS parent,
       its ->> '$.archived' IS NOT NULL AS archived,
       coalesce(its ->> '$.running', 0) AS running,
       coalesce(its ->> '$.blocked', 0) AS blocked,
       coalesce(its ->> '$.failed', 0) AS failed,
       coalesce(its ->> '$.due', 0) AS due,
       coalesce(its ->> '$.due', 0) AS was_due,
       coalesce(its ->> '$.auto_resume', 0) AS resumes,
       its ->> '$.paused_until_ms' IS NOT NULL AS paused,
       its ->> '$.sign_in' IS NOT NULL AS signed_out,
       its ->> '$.question' IS NOT NULL AS asks,
       coalesce(json_array_length(its, '$.background'), 0) > 0 AS background,
       coalesce(json_array_length(its, '$.waits'), 0) > 0 AS waits,
       coalesce(json_array_length(its, '$.wake_ups'), 0) > 0 AS plans,
       own ->> '$.nudge' IS NOT NULL OR own ->> '$.unheard' IS NOT NULL AS told,
       max(coalesce(own ->> '$.delivered', 0), coalesce(own ->> '$.held_at', 0)) AS taken
FROM (
    SELECT id, summary AS its, iif(json_valid(local), local, '{}') AS own FROM threads
    WHERE json_valid(summary)
);
UPDATE temp.was SET due = told OR EXISTS (
    SELECT 1 FROM events AS said
    WHERE said.thread = was.id AND said.seq > was.taken
    AND said.body ->> '$.kind' = 'user_message'
    AND NOT EXISTS (
        SELECT 1 FROM events AS removed
        WHERE removed.thread = was.id AND removed.seq > said.seq
        AND removed.body ->> '$.kind' = 'message_removed'
        AND removed.body ->> '$.id' = said.body ->> '$.id'
    )
)
WHERE NOT running;
UPDATE temp.was SET due = 0 WHERE archived OR paused OR signed_out;
UPDATE threads SET summary = json_set(summary, '$.due', json('true'))
WHERE id IN (SELECT id FROM temp.was WHERE due AND NOT was_due);
UPDATE threads SET summary = json_remove(summary, '$.due')
WHERE id IN (SELECT id FROM temp.was WHERE was_due AND NOT due);

UPDATE threads SET owes_news = 1
WHERE id IN (
    SELECT id FROM temp.was
    WHERE parent IS NOT NULL AND NOT archived AND CASE
        WHEN running THEN NOT blocked
        WHEN background AND NOT failed AND NOT asks AND NOT signed_out THEN 1
        WHEN signed_out THEN 0
        WHEN paused THEN resumes
        WHEN due OR waits THEN 1
        ELSE plans AND NOT failed
    END
)
OR id IN (
    SELECT child.id FROM temp.was AS child JOIN temp.was AS above ON above.id = child.parent
    WHERE NOT child.archived AND NOT above.archived AND coalesce((
        SELECT body ->> '$.at_ms' FROM events
        WHERE thread = child.id AND body ->> '$.kind' = 'turn_finished'
        ORDER BY seq DESC LIMIT 1
    ), 0) > coalesce((
        SELECT max(body ->> '$.at_ms') FROM events
        WHERE thread = above.id AND body ->> '$.kind' = 'subthread_finished'
        AND body ->> '$.thread' = child.id
    ), 0)
);
DROP TABLE temp.was;
