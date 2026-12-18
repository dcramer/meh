CREATE TEMP TABLE was AS
SELECT id,
       delivered,
       min(delivered, coalesce(own ->> '$.unheard.delivered', delivered)) AS heard,
       iif(own ->> '$.unheard.delivered' >= delivered
           AND NOT coalesce(its ->> '$.running' AND own ->> '$.is_stopping', 0),
           9223372036854775807, delivered) AS sent,
       max(delivered, coalesce(own ->> '$.held_at', 0)) AS held,
       coalesce(own ->> '$.held_items', 0) AS held_items,
       own ->> '$.unheard' IS NOT NULL OR EXISTS (
           SELECT 1 FROM inbox WHERE inbox.thread = old.id AND state = 'handed'
       ) AS on_its_way,
       coalesce(its ->> '$.running' AND own ->> '$.is_stopping', 0) AS stopping,
       iif(its ->> '$.paused_until_ms' IS NOT NULL AND its ->> '$.archived' IS NULL,
           its ->> '$.cut_off', NULL) AS cut_off,
       own ->> '$.session' IS NOT NULL AS has_session,
       coalesce(own ->> '$.unheard.in_a_new_session', 0) AS is_new,
       its ->> '$.archived' IS NOT NULL OR its ->> '$.paused_until_ms' IS NOT NULL
           OR its ->> '$.sign_in' IS NOT NULL AS rests,
       its ->> '$.archived' IS NOT NULL AS archived,
       coalesce(its ->> '$.running', 0) AS running,
       coalesce(its ->> '$.failed', 0) AS failed,
       coalesce(its ->> '$.due', 0) AS was_due,
       coalesce(own -> '$.notes', '[]') AS notes,
       coalesce(own -> '$.unheard.notes', '[]') AS unheard,
       coalesce(own -> '$.contexts', '{}') AS contexts,
       own ->> '$.nudge' AS nudge,
       coalesce(own -> '$.answers', '[]') AS answers
FROM (
    SELECT id, summary AS its, local AS own, coalesce(local ->> '$.delivered', 0) AS delivered
    FROM threads
    WHERE CASE WHEN json_valid(summary) THEN json_valid(local) ELSE 0 END
) AS old;

CREATE TEMP TABLE logged AS
SELECT thread, seq, kind, body, body ->> '$.id' AS id
FROM (
    SELECT thread, seq, body, CASE WHEN json_valid(body) THEN body ->> '$.kind' END AS kind
    FROM events
    WHERE thread IN (SELECT id FROM temp.was)
)
WHERE kind IN ('user_message', 'message_edited', 'message_removed', 'message_moved')
OR (kind = 'note' AND body ->> '$.waits_for_you')
OR kind IN ('turn_started', 'turn_finished', 'delivered', 'answered');
CREATE INDEX temp.logged_by_kind ON logged (thread, kind, id, seq);

CREATE TEMP TABLE unfinished AS
SELECT thread, step, row_number() OVER (PARTITION BY thread ORDER BY step) AS n
FROM (
    SELECT DISTINCT thread, substr(line, 1, 200)
        || iif(length(substr(line, 1, 200)) < length(subject), '…', '') AS step
    FROM (
        SELECT thread, subject, status, rtrim(iif(
                   instr(subject, char(10)), substr(subject, 1, instr(subject, char(10)) - 1), subject
               ), char(13)) AS line,
               row_number() OVER (PARTITION BY thread, id ORDER BY seq DESC) AS age
        FROM (
            SELECT events.thread, seq, body ->> '$.id' AS id, body ->> '$.status' AS status,
                   coalesce(body ->> '$.subject', '') AS subject
            FROM temp.was CROSS JOIN events ON events.thread = was.id
            WHERE was.cut_off IS NOT NULL AND seq > coalesce((
                SELECT max(began.seq) FROM temp.logged AS began
                WHERE began.thread = was.id AND began.kind = 'turn_started'
            ), 0)
            AND CASE WHEN json_valid(body) THEN body ->> '$.kind' = 'step' ELSE 0 END
        )
    )
    WHERE age = 1 AND status = 'running'
);

CREATE TEMP TABLE aside AS
SELECT handed.thread, one.value AS id, handed.seq AS since, one.key AS at, (
    SELECT count(*) FROM temp.logged AS began
    WHERE began.thread = handed.thread AND began.kind = 'turn_started' AND began.seq > handed.seq
) AS turns
FROM temp.logged AS handed, json_each(handed.body, '$.messages') AS one
WHERE handed.kind = 'delivered' AND EXISTS (
    SELECT 1 FROM temp.logged AS line
    WHERE line.thread = handed.thread AND line.kind = 'note' AND line.seq = handed.seq + 2
);

CREATE TEMP TABLE message AS
SELECT said.thread, said.id, max(said.seq) AS seq, coalesce((
           SELECT edited.body -> '$.content' FROM temp.logged AS edited
           WHERE edited.thread = said.thread AND edited.kind = 'message_edited'
           AND edited.id = said.id AND edited.seq > said.seq
           ORDER BY edited.seq DESC LIMIT 1
       ), said.body -> '$.content', '[]') AS content,
       said.body ->> '$.device' IS NOT NULL AS from_a_person,
       said.body -> '$.from' AS sender,
       coalesce(said.body ->> '$.queued', 0) AS queued,
       EXISTS (
           SELECT 1 FROM temp.logged AS removed
           WHERE removed.thread = said.thread AND removed.kind = 'message_removed'
           AND removed.id = said.id AND removed.seq > said.seq
       ) AS removed,
       'heard' AS state,
       0 AS flies,
       0 AS since,
       0 AS at
FROM temp.logged AS said
WHERE said.kind = 'user_message' AND said.id IS NOT NULL
GROUP BY said.thread, said.id;
CREATE UNIQUE INDEX temp.message_by_id ON message (thread, id);

UPDATE temp.message SET state = 'withdrawn' WHERE removed;
UPDATE temp.message SET state = 'waiting', since = was.delivered + 1, flies = seq <= was.sent
FROM temp.was
WHERE was.id = message.thread AND message.seq > was.heard AND NOT message.removed;
UPDATE temp.message SET state = 'waiting', since = found.since, at = found.at, flies = found.flies
FROM (
    SELECT aside.thread, aside.id, aside.since, aside.at, tells.flies
    FROM temp.aside JOIN temp.was ON was.id = aside.thread
    JOIN temp.message AS said ON said.thread = aside.thread AND said.id = aside.id
    JOIN (SELECT 1 AS flies UNION ALL SELECT 0) AS tells
    WHERE said.state = 'heard' AND aside.turns <= tells.flies AND EXISTS (
        SELECT 1 FROM json_each(said.content) AS block WHERE block.value ->> '$.type' = 'text'
    ) AND NOT EXISTS (
        SELECT 1 FROM json_each(said.content) AS block
        WHERE block.value ->> '$.type' = 'text' AND NOT EXISTS (
            SELECT 1 FROM json_each(iif(tells.flies, was.unheard, was.notes)) AS note
            WHERE note.value = block.value ->> '$.text'
        )
    )
) AS found
WHERE found.thread = message.thread AND found.id = message.id;

CREATE TEMP TABLE moved AS
SELECT logged.thread, kind, logged.id, body ->> '$.before' AS before,
       row_number() OVER (PARTITION BY logged.thread ORDER BY seq) AS n
FROM temp.logged JOIN temp.was ON was.id = logged.thread
WHERE kind IN ('user_message', 'message_moved', 'message_removed') AND seq > was.heard;
CREATE INDEX temp.moved_by_n ON moved (thread, n);
WITH RECURSIVE line (thread, n, ids) AS (
    SELECT id, 0, ',' FROM temp.was
    UNION ALL
    SELECT moved.thread, moved.n, CASE
        WHEN moved.kind = 'user_message' THEN line.ids || moved.id || ','
        WHEN instr(line.ids, ',' || moved.id || ',') = 0 THEN line.ids
        WHEN moved.kind = 'message_removed' THEN replace(line.ids, ',' || moved.id || ',', ',')
        WHEN moved.before <> moved.id AND instr(line.ids, ',' || moved.before || ',') THEN replace(
            replace(line.ids, ',' || moved.id || ',', ','),
            ',' || moved.before || ',',
            ',' || moved.id || ',' || moved.before || ','
        )
        ELSE replace(line.ids, ',' || moved.id || ',', ',') || moved.id || ','
    END
    FROM line JOIN temp.moved ON moved.thread = line.thread AND moved.n = line.n + 1
),
last AS (SELECT thread, max(n), ids FROM line GROUP BY thread)
UPDATE temp.message SET at = instr(last.ids, ',' || message.id || ',')
FROM last JOIN temp.was ON was.id = last.thread
WHERE last.thread = message.thread AND message.seq > was.heard;

CREATE TEMP TABLE told AS
SELECT thread, 0 AS part, seq AS since, 0 AS at, 'message:' || id AS id, NULL AS body, state,
       1 AS starts, 0 AS flies, seq AS event
FROM temp.message WHERE state <> 'waiting'
UNION ALL
SELECT was.id, 1, 0, note.key, 'old:unheard:' || note.key,
       json_object('is', 'note', 'text', note.value), 'waiting', 1, 1, NULL
FROM temp.was, json_each(was.unheard) AS note
WHERE NOT EXISTS (
    SELECT 1 FROM temp.message, json_each(message.content) AS block
    WHERE message.thread = was.id AND message.state = 'waiting' AND message.flies
    AND message.seq <= was.heard AND block.value ->> '$.text' = note.value
)
UNION ALL
SELECT was.id, 2, 0, note.key, 'old:note:' || note.key,
       json_object('is', 'note', 'text', note.value), 'waiting', 0, 0, NULL
FROM temp.was, json_each(was.notes) AS note
WHERE NOT EXISTS (
    SELECT 1 FROM temp.message, json_each(message.content) AS block
    WHERE message.thread = was.id AND message.state = 'waiting' AND NOT message.flies
    AND message.seq <= was.heard AND block.value ->> '$.text' = note.value
)
UNION ALL
SELECT was.id, 3, 0, row_number() OVER (PARTITION BY was.id ORDER BY app.key),
       'app:' || app.key || ':1', json_object('is', 'note', 'text', app.value), 'waiting', 0, 0, NULL
FROM temp.was, json_each(was.contexts) AS app
UNION ALL
SELECT id, 4, 0, 0, 'old:nudge', json_object('is', 'note', 'text', nudge), 'waiting', 1, 0, NULL
FROM temp.was WHERE nudge IS NOT NULL
UNION ALL
SELECT thread, 5, since, at, 'message:' || id, json_object(
           'is', 'message',
           'message', id,
           'content', json(content),
           'from_a_person', json(iif(from_a_person, 'true', 'false')),
           'from', json(sender),
           'queued', json(iif(queued, 'true', 'false'))
       ), state, 1, flies, seq
FROM temp.message WHERE state = 'waiting'
UNION ALL
SELECT id, 6, 0, 0, 'go-on:1', json_object(
           'is', 'go_on',
           'why', iif(cut_off = 'agent', 'agent_stopped', 'meh_restarted'),
           'steps', json((
               SELECT json_group_array(step ORDER BY n) FROM temp.unfinished
               WHERE unfinished.thread = was.id AND n <= 5
           ))
       ), 'waiting', 1, 0, NULL
FROM temp.was
WHERE cut_off IS NOT NULL AND has_session AND NOT is_new
AND instr(coalesce(nudge, ''), 'meh restarted while you were working') = 0
AND instr(coalesce(nudge, ''), 'You stopped unexpectedly while you were working') = 0;
CREATE INDEX temp.told_by_part ON told (thread, part, at);

UPDATE temp.told SET state = 'handed'
WHERE flies AND thread IN (SELECT id FROM temp.was WHERE NOT rests);
UPDATE inbox SET state = 'waiting', doubtful = 1, handover = NULL
WHERE state = 'handed' AND thread IN (SELECT id FROM temp.was WHERE rests);

UPDATE temp.told SET body = json_set(body, '$.answers', json(was.answers)), event = (
    SELECT max(answered.seq) FROM temp.logged AS answered
    WHERE answered.thread = told.thread AND answered.kind = 'answered'
    AND answered.id IN (SELECT value FROM json_each(was.answers))
)
FROM temp.was
WHERE was.id = told.thread AND json_array_length(was.answers) > 0 AND told.rowid = (
    SELECT last.rowid FROM temp.told AS last
    WHERE last.thread = told.thread AND last.part IN (1, 2, 4)
    ORDER BY last.part DESC, last.at DESC LIMIT 1
);

INSERT OR IGNORE INTO inbox
    (thread, id, place, body, state, starts, doubtful, handover, heard_as, event)
SELECT thread,
       id,
       coalesce((SELECT max(place) FROM inbox WHERE inbox.thread = told.thread), 0)
           + row_number() OVER (PARTITION BY thread ORDER BY part, since, at),
       body,
       state,
       starts,
       flies AND state = 'waiting',
       iif(state = 'handed', 'old', NULL),
       iif(state = 'heard', coalesce((
           SELECT max(heard_as) FROM inbox WHERE inbox.thread = told.thread
       ), 0) + sum(state = 'heard') OVER (PARTITION BY thread ORDER BY part, since, at), NULL),
       event
FROM temp.told;

CREATE TEMP TABLE stands AS
SELECT id, CASE
    WHEN archived THEN 'archived'
    WHEN stopping THEN iif(EXISTS (
        SELECT 1 FROM temp.message
        WHERE message.thread = was.id AND message.state = 'waiting' AND NOT message.flies
        AND message.from_a_person AND message.seq <= was.held
    ), 'archived', 'you_stopped_it')
    WHEN may_start OR NOT EXISTS (
        SELECT 1 FROM inbox WHERE thread = was.id AND state IN ('waiting', 'handed') AND starts
    ) THEN NULL
    WHEN EXISTS (
        SELECT 1 FROM temp.message
        WHERE message.thread = was.id AND message.state = 'waiting' AND message.seq <= was.heard
    ) OR EXISTS (
        SELECT 1 FROM temp.logged AS line
        WHERE line.thread = was.id AND line.kind = 'note' AND line.seq > coalesce((
            SELECT max(turn.seq) FROM temp.logged AS turn
            WHERE turn.thread = was.id AND turn.kind IN ('turn_started', 'turn_finished')
        ), 0)
    ) THEN 'out_of_turns'
    WHEN failed THEN 'failed'
    ELSE 'you_stopped_it'
END AS waits
FROM (
    SELECT was.*, nudge IS NOT NULL
    OR (on_its_way AND (running OR held = delivered)) OR EXISTS (
        SELECT 1 FROM temp.message
        WHERE message.thread = was.id AND NOT message.removed AND message.seq > was.held
    ) OR EXISTS (
        SELECT 1 FROM inbox
        WHERE thread = was.id AND starts AND place > was.held_items
        AND state IN ('waiting', 'handed')
        AND id NOT GLOB 'message:*' AND id NOT GLOB 'old:*'
    ) AS may_start
    FROM temp.was
) AS was;

UPDATE threads SET local = json_remove(
    local, '$.delivered', '$.held_at', '$.held_items', '$.notes', '$.contexts', '$.nudge',
    '$.answers', '$.unheard'
)
WHERE id IN (SELECT id FROM temp.was);
UPDATE threads SET local = json_remove(local, '$.is_stopping')
WHERE id IN (SELECT id FROM temp.was WHERE NOT running);
UPDATE threads SET local = json_set(local, '$.waits_for_you', stands.waits)
FROM temp.stands WHERE stands.id = threads.id AND stands.waits IS NOT NULL;
UPDATE threads SET local = json_set(local, '$.is_new_session', json('true'))
WHERE id IN (SELECT id FROM temp.was WHERE is_new AND NOT rests);
UPDATE threads SET local = json_set(json_remove(local, '$.counted'), '$.session', NULL)
WHERE id IN (SELECT id FROM temp.was WHERE is_new AND rests);

CREATE TEMP TABLE coming AS
SELECT was.id, was_due, stands.waits, NOT rests AND EXISTS (
    SELECT 1 FROM inbox WHERE thread = was.id AND state IN ('waiting', 'handed') AND starts
) AS would_start
FROM temp.was JOIN temp.stands ON stands.id = was.id WHERE NOT running;
UPDATE threads SET summary = json_set(summary, '$.due', json('true'))
WHERE id IN (SELECT id FROM temp.coming WHERE would_start AND waits IS NULL AND NOT was_due);
UPDATE threads SET summary = json_remove(summary, '$.due')
WHERE id IN (SELECT id FROM temp.coming WHERE was_due AND NOT (would_start AND waits IS NULL));
UPDATE threads SET summary = json_set(summary, '$.waits_for_you', coming.waits)
FROM temp.coming WHERE coming.id = threads.id AND would_start AND waits IS NOT NULL;

DROP TABLE temp.coming;
DROP TABLE temp.stands;
DROP TABLE temp.told;
DROP TABLE temp.moved;
DROP TABLE temp.message;
DROP TABLE temp.aside;
DROP TABLE temp.unfinished;
DROP TABLE temp.logged;
DROP TABLE temp.was;
