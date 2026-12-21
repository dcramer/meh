UPDATE threads
SET summary = json_set(threads.summary, '$.earlier_prs', json(earlier.prs))
FROM (
    SELECT its.thread, json_group_array(json(its.pr) ORDER BY its.seq) AS prs
    FROM (
        SELECT thread, max(seq) AS seq, body -> '$.pr' AS pr, body ->> '$.pr.number' AS number
        FROM events
        WHERE instr(body, '"kind":"pr_changed"') AND iif(json_valid(body), body ->> '$.kind' = 'pr_changed', 0)
        GROUP BY thread, body ->> '$.pr.number'
    ) AS its
    JOIN threads AS now ON now.id = its.thread
    WHERE iif(json_valid(now.summary), now.summary ->> '$.pr.number' <> its.number, 0)
    GROUP BY its.thread
) AS earlier
WHERE earlier.thread = threads.id;
