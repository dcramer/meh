ALTER TABLE threads ADD COLUMN archived_at_ms ANY
AS (iif(json_valid(summary), summary ->> '$.archived_at_ms', NULL)) VIRTUAL;
ALTER TABLE threads ADD COLUMN is_chat ANY
AS (iif(json_valid(local), local ->> '$.is_chat', NULL)) VIRTUAL;
ALTER TABLE threads ADD COLUMN removed ANY
AS (iif(json_valid(local), local ->> '$.removed', NULL)) VIRTUAL;
ALTER TABLE threads ADD COLUMN forgotten ANY
AS (iif(json_valid(local), local ->> '$.forgotten', NULL)) VIRTUAL;

CREATE INDEX threads_open ON threads (id) WHERE archived_at_ms IS NULL;
CREATE INDEX threads_with_a_folder ON threads (archived_at_ms)
WHERE removed IS NOT 1;
CREATE INDEX threads_to_forget ON threads (archived_at_ms)
WHERE archived_at_ms IS NOT NULL AND removed IS 1 AND forgotten IS NOT 1;
CREATE INDEX threads_of_chats ON threads (id) WHERE is_chat IS NOT 0 AND forgotten IS NOT 1;

ALTER TABLE threads ADD COLUMN kept_ms INTEGER NOT NULL DEFAULT 0;
UPDATE threads SET kept_ms = kept.value ->> '$'
FROM settings AS kept
WHERE kept.key = 'kept/' || threads.id
AND iif(json_valid(kept.value), json_type(kept.value) = 'integer', 0);
DELETE FROM settings WHERE key GLOB 'kept/*';
