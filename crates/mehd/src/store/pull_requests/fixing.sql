ALTER TABLE pull_requests ADD COLUMN fixing TEXT;

CREATE TEMP TABLE would_start AS
SELECT thread, id, iif(json_valid(body), body ->> '$.is', NULL) IS 'pull_request' AS is_a_fix
FROM inbox
WHERE state = 'waiting' AND starts = 1;

UPDATE threads SET summary = json_set(summary, '$.due', json('false'))
WHERE json_valid(summary)
AND id IN (SELECT thread FROM would_start WHERE is_a_fix)
AND id NOT IN (SELECT thread FROM would_start WHERE NOT is_a_fix);

UPDATE pull_requests SET fixing = '{}'
WHERE thread IN (SELECT thread FROM would_start WHERE is_a_fix);

UPDATE inbox SET state = 'withdrawn', body = NULL
WHERE (thread, id) IN (SELECT thread, id FROM would_start WHERE is_a_fix);

DROP TABLE would_start;
