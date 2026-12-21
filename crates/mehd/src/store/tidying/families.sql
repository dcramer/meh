ALTER TABLE threads ADD COLUMN parent ANY
AS (iif(json_valid(summary), summary ->> '$.parent', NULL)) VIRTUAL;
ALTER TABLE threads ADD COLUMN pr_number ANY
AS (iif(json_valid(summary), summary ->> '$.pr.number', NULL)) VIRTUAL;

CREATE INDEX threads_by_parent ON threads (parent) WHERE parent IS NOT NULL;
CREATE INDEX threads_by_pr ON threads (pr_number) WHERE pr_number IS NOT NULL;
