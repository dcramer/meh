CREATE TABLE pull_requests (
    thread TEXT PRIMARY KEY REFERENCES threads (id) ON DELETE CASCADE,
    known TEXT NOT NULL,
    before_review TEXT,
    failure_told TEXT
) STRICT, WITHOUT ROWID;

INSERT INTO pull_requests (thread, known, before_review, failure_told)
SELECT threads.id,
       pr.value,
       (
           SELECT began.value
           FROM json_each(iif(json_valid(threads.summary), threads.summary, '{}'), '$.waits') AS wait
           JOIN settings AS began ON began.key = 'wait/' || (wait.value ->> '$.id')
           WHERE wait.value ->> '$.for.what' = 'review' AND began.value <> 'null'
           ORDER BY wait.key DESC LIMIT 1
       ),
       (
           SELECT iif(json_valid(told.value), told.value ->> '$', NULL) FROM settings AS told
           WHERE told.key = 'pr-failure-told/' || threads.id
       )
FROM settings AS pr JOIN threads ON pr.key = 'pr/' || threads.id
WHERE pr.value <> 'null';

DELETE FROM settings
WHERE key GLOB 'pr/*' OR key GLOB 'pr-failure-told/*' OR key GLOB 'wait/*';
