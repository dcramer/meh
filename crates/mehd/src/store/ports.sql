UPDATE threads SET local = json_remove(local, '$.port')
WHERE iif(json_valid(local), local ->> '$.removed', 0);

UPDATE threads SET local = json_remove(local, '$.port')
WHERE id IN (
    SELECT id FROM (
        SELECT id, port, row_number() OVER (PARTITION BY port ORDER BY is_archived, id) AS place
        FROM (
            SELECT
                id,
                iif(json_valid(local), local ->> '$.port', NULL) AS port,
                iif(json_valid(summary), summary ->> '$.archived' IS NOT NULL, 0) AS is_archived
            FROM threads
        )
    )
    WHERE port IS NOT NULL AND place > 1
);

CREATE UNIQUE INDEX one_thread_to_a_port
ON threads (iif(json_valid(local), local ->> '$.port', NULL));
