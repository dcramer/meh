ALTER TABLE pull_requests RENAME TO one_pull_request;

CREATE TABLE pull_requests (
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    number INTEGER NOT NULL,
    known TEXT NOT NULL,
    failure_told TEXT,
    PRIMARY KEY (thread, url)
) STRICT, WITHOUT ROWID;

CREATE INDEX pull_requests_by_number ON pull_requests (number);

INSERT INTO pull_requests (thread, url, number, known, failure_told)
SELECT thread, known ->> '$.url', known ->> '$.number', known, failure_told
FROM one_pull_request
WHERE iif(
    json_valid(known),
    json_type(known, '$.url') = 'text' AND json_type(known, '$.number') = 'integer',
    0
);

DROP TABLE one_pull_request;

ALTER TABLE threads ADD COLUMN earlier_prs ANY
AS (iif(
    json_valid(summary),
    iif(json_type(summary, '$.earlier_prs') = 'array', summary ->> '$.earlier_prs', NULL),
    NULL
)) VIRTUAL;
CREATE INDEX threads_with_earlier_prs ON threads (id) WHERE earlier_prs IS NOT NULL;
