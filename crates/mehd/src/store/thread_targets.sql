CREATE TABLE threads_with_targets (
    id TEXT PRIMARY KEY,
    project TEXT,
    space TEXT,
    chat TEXT,
    summary TEXT NOT NULL,
    local TEXT NOT NULL,
    owes_news INTEGER NOT NULL DEFAULT 0,
    archived_at_ms ANY
    AS (iif(json_valid(summary), summary ->> '$.archived_at_ms', NULL)) VIRTUAL,
    is_chat ANY
    AS (iif(json_valid(local), local ->> '$.is_chat', NULL)) VIRTUAL,
    removed ANY
    AS (iif(json_valid(local), local ->> '$.removed', NULL)) VIRTUAL,
    forgotten ANY
    AS (iif(json_valid(local), local ->> '$.forgotten', NULL)) VIRTUAL,
    kept_ms INTEGER NOT NULL DEFAULT 0,
    lives_in ANY
    AS (iif(json_valid(local), local -> '$.lives_in', NULL)) VIRTUAL,
    parent ANY
    AS (iif(json_valid(summary), summary ->> '$.parent', NULL)) VIRTUAL,
    pr_number ANY
    AS (iif(json_valid(summary), summary ->> '$.pr.number', NULL)) VIRTUAL,
    expired_at_ms ANY
    AS (iif(json_valid(summary), summary ->> '$.expired_at_ms', NULL)) VIRTUAL,
    earlier_prs ANY
    AS (iif(
        json_valid(summary),
        iif(json_type(summary, '$.earlier_prs') = 'array', summary ->> '$.earlier_prs', NULL),
        NULL
    )) VIRTUAL
) STRICT, WITHOUT ROWID;

INSERT INTO threads_with_targets (id, project, chat, summary, local, owes_news, kept_ms)
SELECT
    id,
    CASE WHEN is_chat IS 1 THEN NULL ELSE project END,
    CASE WHEN is_chat IS 1 THEN project ELSE NULL END,
    summary,
    local,
    owes_news,
    kept_ms
FROM threads ORDER BY id;

DROP TABLE threads;
ALTER TABLE threads_with_targets RENAME TO threads;

CREATE INDEX threads_by_project ON threads (project);
CREATE INDEX threads_open ON threads (id) WHERE archived_at_ms IS NULL;
CREATE INDEX threads_with_a_folder ON threads (archived_at_ms)
WHERE removed IS NOT 1;
CREATE INDEX threads_to_forget ON threads (archived_at_ms)
WHERE archived_at_ms IS NOT NULL AND removed IS 1 AND forgotten IS NOT 1;
CREATE INDEX threads_of_chats ON threads (id)
WHERE (chat IS NOT NULL OR is_chat IS NOT 0) AND forgotten IS NOT 1;
CREATE INDEX threads_by_parent ON threads (parent) WHERE parent IS NOT NULL;
CREATE INDEX threads_by_pr ON threads (pr_number) WHERE pr_number IS NOT NULL;
CREATE INDEX threads_expired ON threads (id) WHERE expired_at_ms IS NOT NULL;
CREATE INDEX threads_expired_to_forget ON threads (id)
WHERE expired_at_ms IS NOT NULL AND removed IS 1 AND forgotten IS NOT 1;
CREATE INDEX threads_with_earlier_prs ON threads (id) WHERE earlier_prs IS NOT NULL;
CREATE UNIQUE INDEX one_thread_to_a_port
ON threads (iif(json_valid(local), local ->> '$.port', NULL));
