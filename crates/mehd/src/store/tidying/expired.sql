ALTER TABLE threads ADD COLUMN expired_at_ms ANY
AS (iif(json_valid(summary), summary ->> '$.expired_at_ms', NULL)) VIRTUAL;
CREATE INDEX threads_expired ON threads (id) WHERE expired_at_ms IS NOT NULL;
CREATE INDEX threads_expired_to_forget ON threads (id)
WHERE expired_at_ms IS NOT NULL AND removed IS 1 AND forgotten IS NOT 1;
