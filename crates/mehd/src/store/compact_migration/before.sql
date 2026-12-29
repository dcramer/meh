CREATE TABLE threads (
             id TEXT PRIMARY KEY,
             project TEXT NOT NULL,
             summary TEXT NOT NULL,
             local TEXT NOT NULL
         , owes_news INTEGER NOT NULL DEFAULT 0) STRICT, WITHOUT ROWID;
CREATE TABLE events (
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             seq INTEGER NOT NULL,
             body TEXT NOT NULL,
             PRIMARY KEY (thread, seq)
         ) STRICT, WITHOUT ROWID;
CREATE TABLE blobs (
             id TEXT PRIMARY KEY,
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             mime TEXT NOT NULL,
             bytes BLOB NOT NULL
         ) STRICT;
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)
             STRICT, WITHOUT ROWID;
CREATE TABLE said (
         id INTEGER PRIMARY KEY,
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         seq INTEGER NOT NULL,
         at_ms INTEGER NOT NULL,
         message TEXT,
         words TEXT NOT NULL,
         files TEXT
     , by TEXT NOT NULL DEFAULT 'unknown') STRICT;
CREATE VIRTUAL TABLE said_index USING fts5 (
         words, content = 'said', content_rowid = 'id',
         tokenize = 'unicode61 remove_diacritics 2', prefix = '1 2 3'
     );
CREATE TABLE turns (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         first INTEGER NOT NULL,
         last INTEGER NOT NULL,
         outline TEXT NOT NULL,
         PRIMARY KEY (thread, first)
     ) STRICT, WITHOUT ROWID;
CREATE TABLE inbox (
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    place INTEGER NOT NULL,
    body TEXT,
    state TEXT NOT NULL,
    starts INTEGER NOT NULL,
    doubtful INTEGER NOT NULL,
    handover TEXT,
    heard_as INTEGER,
    event INTEGER,
    PRIMARY KEY (thread, id)
) STRICT, WITHOUT ROWID;
CREATE TABLE outbox (
    n INTEGER PRIMARY KEY,
    to_thread TEXT NOT NULL,
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    tries INTEGER NOT NULL,
    next_at_ms INTEGER NOT NULL,
    UNIQUE (to_thread, id)
) STRICT;
CREATE TABLE ledger (id TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 0) STRICT;
CREATE TABLE used (number INTEGER PRIMARY KEY AUTOINCREMENT, turn TEXT NOT NULL) STRICT;
CREATE TABLE pull_requests (
    thread TEXT PRIMARY KEY REFERENCES threads (id) ON DELETE CASCADE,
    known TEXT NOT NULL,
    before_review TEXT,
    failure_told TEXT
) STRICT, WITHOUT ROWID;
CREATE TABLE connector_calls (
    id INTEGER PRIMARY KEY,
    connector TEXT NOT NULL,
    thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    took_ms INTEGER NOT NULL,
    error TEXT
) STRICT;
CREATE TABLE connector_days (
    connector TEXT NOT NULL,
    day INTEGER NOT NULL,
    calls INTEGER NOT NULL,
    PRIMARY KEY (connector, day)
) STRICT, WITHOUT ROWID;
CREATE TABLE connector_names (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         name TEXT NOT NULL,
         leads TEXT NOT NULL,
         PRIMARY KEY (thread, name)
     ) STRICT, WITHOUT ROWID;
CREATE TABLE tool_calls (
             thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
             id TEXT NOT NULL,
             answer TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             PRIMARY KEY (thread, id)
         ) STRICT, WITHOUT ROWID;
INSERT INTO threads VALUES ('0000000001CZCYWK78DVQADYT0', '0000000001C3JZYQ7MFCNZZDXY', '{"seq":26,"title":"New thread","profile":"00000000013Q4TSQ1BF6CK92BC","choice":{"model":"opus"},"parent":null,"running":true,"question":null,"waiting_since_ms":null,"paused_until_ms":null,"auto_resume":false,"tries_again":false,"failed":false,"pr":{"number":77,"url":"https://github.com/acme/shed/pull/77","state":"open","checks":"none","changes_requested":false},"usage":{"input":0,"output":14,"cache_read":0,"cache_write":0},"last_active_ms":1025,"pinned":false,"archived":null,"archived_at_ms":null,"restored":false,"unread":23}', '{"repo":"","is_chat":false,"worktree":{"path":"","branch":"","base":""},"session":null,"is_new_session":false,"just_heard":null,"began_with":null,"setup":null,"made_with":null,"waits_for_you":null,"next_turn_is_free":false,"stop":null,"is_stopping":false,"port":29087,"removed":false,"forgotten":false,"cleanup_failed":null,"dropped_when_archived_at":null,"titled":false,"wakes":0,"new_task_is_settled":false,"cut_offs":[],"starts_over":false,"counted":{"input":0,"output":0,"cache_read":0,"cache_write":0},"has_no_plans":false,"run":null}', 0);
INSERT INTO threads VALUES ('00000000025NKN9514VASVPS89', '0000000002RPHX3PCTTFEB7WAX', '{"seq":6,"title":"New thread","profile":"00000000016XXWZ96V4467S4X3","choice":{"model":"opus"},"parent":null,"running":false,"question":null,"waiting_since_ms":null,"paused_until_ms":null,"auto_resume":false,"tries_again":false,"failed":false,"pr":null,"usage":{"input":0,"output":7,"cache_read":0,"cache_write":0},"last_active_ms":1029,"pinned":false,"archived":"by_hand","archived_at_ms":1030,"restored":false}', '{"repo":"","is_chat":false,"worktree":{"path":"","branch":"","base":""},"session":null,"is_new_session":false,"just_heard":null,"began_with":null,"setup":null,"made_with":null,"waits_for_you":null,"next_turn_is_free":false,"stop":null,"is_stopping":false,"port":29311,"removed":false,"forgotten":false,"cleanup_failed":null,"dropped_when_archived_at":null,"titled":false,"wakes":0,"new_task_is_settled":false,"cut_offs":[],"starts_over":false,"counted":{"input":0,"output":0,"cache_read":0,"cache_write":0},"has_no_plans":false,"run":null}', 0);
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 1, '{"seq":1,"at_ms":1,"kind":"created","title":"New thread","profile":"00000000013Q4TSQ1BF6CK92BC","choice":{"model":"opus"}}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 2, '{"seq":2,"at_ms":1001,"kind":"user_message","id":"000000000B257PRABT1RBDSS5A","content":[{"type":"text","text":"Paint the shed yellow"}],"device":null}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 3, '{"seq":3,"at_ms":1002,"kind":"user_message","id":"000000000CMSRJQHD9RC4QFR4D","content":[{"type":"text","text":"Then sweep the porch"}],"device":null}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 4, '{"seq":4,"at_ms":1003,"kind":"user_message","id":"000000000DF3BTWYKDQE8PT0NE","content":[{"type":"text","text":"Order more nails"}],"device":null}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 5, '{"seq":5,"at_ms":1004,"kind":"turn_started"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 6, '{"seq":6,"at_ms":1005,"kind":"agent_message","id":"000000003398MKVT8JREMEJMP0","content":[{"type":"text","text":"Looking for the brushes."}]}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 7, '{"action":"read","apart":true,"at_ms":1006,"brief":{},"id":"r","kind":"step","result":[{"text":"","type":"text"}],"seq":7,"status":"done","subject":"src/shed.rs"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 8, '{"seq":8,"at_ms":1007,"kind":"step","id":"e","action":"edit","subject":"src/shed.rs","status":"done","files":[{"path":"src/shed.rs","added":3,"removed":1}]}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 9, '{"action":"run","apart":true,"at_ms":1008,"brief":{},"id":"l","kind":"step","seq":9,"status":"running","subject":"make sandpaper é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é "}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 10, '{"action":"run","apart":true,"at_ms":1009,"brief":{"exit_code":2,"tests":{"failed":1,"passed":4}},"files":[{"added":3,"path":"src/hidden.rs","removed":1}],"id":"l","kind":"step","result":[{"text":"","type":"text"}],"seq":10,"status":"failed","subject":"make sandpaper é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é "}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 11, '{"action":"other","apart":true,"at_ms":1010,"brief":{},"id":"p","kind":"step","result":[{"text":"","type":"text"},{"data":{"base64":"aGk="},"mime":"image/png","type":"image"}],"seq":11,"status":"done","subject":"screenshot"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 12, '{"seq":12,"at_ms":1011,"kind":"message_edited","id":"000000000B257PRABT1RBDSS5A","content":[{"type":"text","text":"Paint the shed Grün-blau"}]}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 13, '{"seq":13,"at_ms":1012,"kind":"message_edited","id":"000000000CMSRJQHD9RC4QFR4D","content":[{"type":"image","mime":"image/png","data":{"base64":"aGk="}}]}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 14, '{"seq":14,"at_ms":1013,"kind":"message_removed","id":"000000000DF3BTWYKDQE8PT0NE"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 15, '{"seq":15,"at_ms":1014,"kind":"agent_message","id":"0000000033GCA4YJYT1B6BSZMR","content":[{"type":"text","text":"Painted.\n\n- The **shed** is [blue](https://example.com/blue)\n- naïve café"}]}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 16, '{"seq":16,"at_ms":1015,"kind":"turn_finished","outcome":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 17, '{"seq":17,"at_ms":1016,"kind":"turn_started"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 18, '{"seq":18,"at_ms":1017,"kind":"asked","id":"0000000005PPEBMGDQM6PWE33H","question":"Which ladder?","choices":[],"pick":null,"blocks":true}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 19, '{"seq":19,"at_ms":1018,"kind":"answered","id":"0000000005PPEBMGDQM6PWE33H","answer":"The wooden one","device":"0000000001S9XGEDYXERESRME5"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 20, '{"seq":20,"at_ms":1019,"kind":"suggested","id":"00000000069A0SWYWK97SH4Z4R","title":"Oil the hinges","why":"They squeak","prompt":"Oil them"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 21, '{"seq":21,"at_ms":1020,"kind":"pr_changed","pr":{"number":77,"url":"https://github.com/acme/shed/pull/77","state":"open","checks":"none","changes_requested":false},"note":"Robin asked about the roof"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 22, '{"seq":22,"at_ms":1021,"kind":"agent_message","id":"0000000033JT27QMKTSQ26YJPG","content":[{"type":"text","text":"Climbed up."}]}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 23, '{"seq":23,"at_ms":1022,"kind":"turn_finished","outcome":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 24, '{"seq":24,"at_ms":1023,"kind":"user_message","id":"000000000NNDR6MPP8YAXZAW5Y","content":[{"type":"text","text":"What about the gutter?"}],"device":null}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 25, '{"seq":25,"at_ms":1024,"kind":"turn_started"}');
INSERT INTO events VALUES ('0000000001CZCYWK78DVQADYT0', 26, '{"action":"search","apart":true,"at_ms":1025,"brief":{},"id":"g","kind":"step","result":[{"text":"","type":"text"}],"seq":26,"status":"done","subject":"gutter"}');
INSERT INTO events VALUES ('00000000025NKN9514VASVPS89', 1, '{"seq":1,"at_ms":1,"kind":"created","title":"New thread","profile":"00000000016XXWZ96V4467S4X3","choice":{"model":"opus"}}');
INSERT INTO events VALUES ('00000000025NKN9514VASVPS89', 2, '{"seq":2,"at_ms":1026,"kind":"user_message","id":"000000000ZDAX0HWQ92DG9FVF9","content":[{"type":"text","text":"Paint the fence"}],"device":null}');
INSERT INTO events VALUES ('00000000025NKN9514VASVPS89', 3, '{"seq":3,"at_ms":1027,"kind":"turn_started"}');
INSERT INTO events VALUES ('00000000025NKN9514VASVPS89', 4, '{"seq":4,"at_ms":1028,"kind":"agent_message","id":"000000003314XZK5E0X2WN8803","content":[{"type":"text","text":"Painted the fence"}]}');
INSERT INTO events VALUES ('00000000025NKN9514VASVPS89', 5, '{"seq":5,"at_ms":1029,"kind":"turn_finished","outcome":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}');
INSERT INTO events VALUES ('00000000025NKN9514VASVPS89', 6, '{"seq":6,"at_ms":1030,"kind":"archived","why":"by_hand"}');
INSERT INTO settings VALUES ('clones-to', '"/a"');
INSERT INTO settings VALUES ('kept/0000000001CZCYWK78DVQADYT0', '5000');
INSERT INTO settings VALUES ('kept/0000000009AWCJC829GP5D4EFR', '6000');
INSERT INTO settings VALUES ('output-apart', 'true');
INSERT INTO settings VALUES ('threads-made-small', 'true');
INSERT INTO said VALUES (1, '0000000001CZCYWK78DVQADYT0', 12, 1001, '000000000B257PRABT1RBDSS5A', 'Paint the shed Grün-blau', NULL, 'you');
INSERT INTO said VALUES (2, '0000000001CZCYWK78DVQADYT0', 13, 1002, '000000000CMSRJQHD9RC4QFR4D', '', NULL, 'you');
INSERT INTO said VALUES (4, '0000000001CZCYWK78DVQADYT0', 6, 1005, NULL, 'Looking for the brushes.', NULL, 'agent');
INSERT INTO said VALUES (5, '0000000001CZCYWK78DVQADYT0', 7, 1006, NULL, 'src/shed.rs', NULL, 'read');
INSERT INTO said VALUES (6, '0000000001CZCYWK78DVQADYT0', 8, 1007, NULL, 'src/shed.rs', 'src/shed.rs', 'changed');
INSERT INTO said VALUES (7, '0000000001CZCYWK78DVQADYT0', 10, 1009, NULL, 'make sandpaper é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é é  varnish src/hidden.rs', 'src/hidden.rs', 'ran');
INSERT INTO said VALUES (8, '0000000001CZCYWK78DVQADYT0', 11, 1010, NULL, 'screenshot', NULL, 'used');
INSERT INTO said VALUES (9, '0000000001CZCYWK78DVQADYT0', 15, 1014, NULL, 'Painted.

- The **shed** is [blue](https://example.com/blue)
- naïve café', NULL, 'agent');
INSERT INTO said VALUES (10, '0000000001CZCYWK78DVQADYT0', 18, 1017, NULL, 'Which ladder?', NULL, 'agent');
INSERT INTO said VALUES (11, '0000000001CZCYWK78DVQADYT0', 19, 1018, NULL, 'The wooden one', NULL, 'you');
INSERT INTO said VALUES (12, '0000000001CZCYWK78DVQADYT0', 20, 1019, NULL, 'Oil the hinges
They squeak', NULL, 'agent');
INSERT INTO said VALUES (13, '0000000001CZCYWK78DVQADYT0', 21, 1020, NULL, '#77: Robin asked about the roof', NULL, 'pull_request');
INSERT INTO said VALUES (14, '0000000001CZCYWK78DVQADYT0', 22, 1021, NULL, 'Climbed up.', NULL, 'agent');
INSERT INTO said VALUES (15, '0000000001CZCYWK78DVQADYT0', 24, 1023, '000000000NNDR6MPP8YAXZAW5Y', 'What about the gutter?', NULL, 'you');
INSERT INTO said VALUES (16, '0000000001CZCYWK78DVQADYT0', 26, 1025, NULL, 'gutter', NULL, 'searched');
INSERT INTO said VALUES (17, '00000000025NKN9514VASVPS89', 2, 1026, '000000000ZDAX0HWQ92DG9FVF9', 'Paint the fence', NULL, 'you');
INSERT INTO said VALUES (18, '00000000025NKN9514VASVPS89', 4, 1028, NULL, 'Painted the fence', NULL, 'agent');
INSERT INTO turns VALUES ('0000000001CZCYWK78DVQADYT0', 1, 16, '[{"seq":1,"at_ms":1,"kind":"created","title":"New thread","profile":"00000000013Q4TSQ1BF6CK92BC","choice":{"model":"opus"}},{"seq":2,"at_ms":1001,"kind":"user_message","id":"000000000B257PRABT1RBDSS5A","content":[{"type":"text","text":"Paint the shed yellow"}],"device":null},{"seq":3,"at_ms":1002,"kind":"user_message","id":"000000000CMSRJQHD9RC4QFR4D","content":[{"type":"text","text":"Then sweep the porch"}],"device":null},{"seq":4,"at_ms":1003,"kind":"user_message","id":"000000000DF3BTWYKDQE8PT0NE","content":[{"type":"text","text":"Order more nails"}],"device":null},{"seq":5,"at_ms":1004,"kind":"turn_started"},{"seq":6,"at_ms":1005,"kind":"skipped","last":10,"steps":3,"failed":0,"files":[{"path":"src/shed.rs","added":3,"removed":1},{"path":"src/hidden.rs","added":3,"removed":1}]},{"seq":11,"at_ms":1010,"kind":"step","id":"p","action":"other","subject":"screenshot","status":"done","result":[{"type":"text","text":""},{"type":"image","mime":"image/png","data":{"base64":"aGk="}}],"brief":{}},{"seq":12,"at_ms":1011,"kind":"message_edited","id":"000000000B257PRABT1RBDSS5A","content":[{"type":"text","text":"Paint the shed Grün-blau"}]},{"seq":13,"at_ms":1012,"kind":"message_edited","id":"000000000CMSRJQHD9RC4QFR4D","content":[{"type":"image","mime":"image/png","data":{"base64":"aGk="}}]},{"seq":14,"at_ms":1013,"kind":"message_removed","id":"000000000DF3BTWYKDQE8PT0NE"},{"seq":15,"at_ms":1014,"kind":"agent_message","id":"0000000033GCA4YJYT1B6BSZMR","content":[{"type":"text","text":"Painted.\n\n- The **shed** is [blue](https://example.com/blue)\n- naïve café"}]},{"seq":16,"at_ms":1015,"kind":"turn_finished","outcome":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}]');
INSERT INTO turns VALUES ('0000000001CZCYWK78DVQADYT0', 17, 23, '[{"seq":17,"at_ms":1016,"kind":"turn_started"},{"seq":18,"at_ms":1017,"kind":"asked","id":"0000000005PPEBMGDQM6PWE33H","question":"Which ladder?","choices":[],"pick":null,"blocks":true},{"seq":19,"at_ms":1018,"kind":"answered","id":"0000000005PPEBMGDQM6PWE33H","answer":"The wooden one","device":"0000000001S9XGEDYXERESRME5"},{"seq":20,"at_ms":1019,"kind":"suggested","id":"00000000069A0SWYWK97SH4Z4R","title":"Oil the hinges","why":"They squeak","prompt":"Oil them"},{"seq":21,"at_ms":1020,"kind":"pr_changed","pr":{"number":77,"url":"https://github.com/acme/shed/pull/77","state":"open","checks":"none","changes_requested":false},"note":"Robin asked about the roof"},{"seq":22,"at_ms":1021,"kind":"agent_message","id":"0000000033JT27QMKTSQ26YJPG","content":[{"type":"text","text":"Climbed up."}]},{"seq":23,"at_ms":1022,"kind":"turn_finished","outcome":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}]');
INSERT INTO turns VALUES ('00000000025NKN9514VASVPS89', 1, 5, '[{"seq":1,"at_ms":1,"kind":"created","title":"New thread","profile":"00000000016XXWZ96V4467S4X3","choice":{"model":"opus"}},{"seq":2,"at_ms":1026,"kind":"user_message","id":"000000000ZDAX0HWQ92DG9FVF9","content":[{"type":"text","text":"Paint the fence"}],"device":null},{"seq":3,"at_ms":1027,"kind":"turn_started"},{"seq":4,"at_ms":1028,"kind":"agent_message","id":"000000003314XZK5E0X2WN8803","content":[{"type":"text","text":"Painted the fence"}]},{"seq":5,"at_ms":1029,"kind":"turn_finished","outcome":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}]');
INSERT INTO inbox VALUES ('0000000001CZCYWK78DVQADYT0', 'message:000000000B257PRABT1RBDSS5A', 1, '{"is":"message","message":"000000000B257PRABT1RBDSS5A","content":[{"type":"text","text":"Paint the shed Grün-blau"}],"from_a_person":false,"from":null,"queued":false}', 'waiting', 1, 0, NULL, NULL, 2);
INSERT INTO inbox VALUES ('0000000001CZCYWK78DVQADYT0', 'message:000000000CMSRJQHD9RC4QFR4D', 2, '{"is":"message","message":"000000000CMSRJQHD9RC4QFR4D","content":[{"type":"image","mime":"image/png","data":{"base64":"aGk="}}],"from_a_person":false,"from":null,"queued":false}', 'waiting', 1, 0, NULL, NULL, 3);
INSERT INTO inbox VALUES ('0000000001CZCYWK78DVQADYT0', 'message:000000000DF3BTWYKDQE8PT0NE', 3, NULL, 'withdrawn', 1, 0, NULL, NULL, 4);
INSERT INTO inbox VALUES ('0000000001CZCYWK78DVQADYT0', 'message:000000000NNDR6MPP8YAXZAW5Y', 4, '{"is":"message","message":"000000000NNDR6MPP8YAXZAW5Y","content":[{"type":"text","text":"What about the gutter?"}],"from_a_person":false,"from":null,"queued":false}', 'waiting', 1, 0, NULL, NULL, 24);
INSERT INTO inbox VALUES ('00000000025NKN9514VASVPS89', 'message:000000000ZDAX0HWQ92DG9FVF9', 1, '{"is":"message","message":"000000000ZDAX0HWQ92DG9FVF9","content":[{"type":"text","text":"Paint the fence"}],"from_a_person":false,"from":null,"queued":false}', 'waiting', 1, 0, NULL, NULL, 2);
INSERT INTO ledger VALUES ('41ebad64-e10d-4c9e-9d3d-855af14290c8', 19);
INSERT INTO used VALUES (1, '{"number":0,"thread":"0000000001CZCYWK78DVQADYT0","seq":16,"project":"0000000001C3JZYQ7MFCNZZDXY","profile":"00000000013Q4TSQ1BF6CK92BC","choice":{"model":"opus"},"began_ms":1004,"ended_ms":1015,"end":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}');
INSERT INTO used VALUES (2, '{"number":0,"thread":"0000000001CZCYWK78DVQADYT0","seq":23,"project":"0000000001C3JZYQ7MFCNZZDXY","profile":"00000000013Q4TSQ1BF6CK92BC","choice":{"model":"opus"},"began_ms":1016,"ended_ms":1022,"end":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}');
INSERT INTO used VALUES (3, '{"number":0,"thread":"00000000025NKN9514VASVPS89","seq":5,"project":"0000000002RPHX3PCTTFEB7WAX","profile":"00000000016XXWZ96V4467S4X3","choice":{"model":"opus"},"began_ms":1027,"ended_ms":1029,"end":"finished","usage":{"input":0,"output":7,"cache_read":0,"cache_write":0}}');
INSERT INTO connector_calls VALUES (1, '0000000001MFAPE9P5VVA1Z1YR', '0000000001CZCYWK78DVQADYT0', 'look', 9, 1, NULL);
INSERT INTO connector_days VALUES ('0000000001MFAPE9P5VVA1Z1YR', 0, 1);
CREATE INDEX threads_by_project ON threads (project);
CREATE INDEX blobs_by_thread ON blobs (thread);
CREATE INDEX said_by_thread ON said (thread, message);
CREATE INDEX said_by_file ON said (files, thread) WHERE files IS NOT NULL;
CREATE TRIGGER said_comes AFTER INSERT ON said BEGIN
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;
CREATE TRIGGER said_goes AFTER DELETE ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
     END;
CREATE INDEX inbox_open ON inbox (thread, place) WHERE state IN ('waiting', 'handed');
CREATE UNIQUE INDEX one_thread_to_a_port
ON threads (iif(json_valid(local), local ->> '$.port', NULL));
CREATE INDEX newest_calls_of_a_connector ON connector_calls (connector, id);
CREATE INDEX connector_calls_of_a_thread ON connector_calls (thread);
CREATE TRIGGER said_changes AFTER UPDATE OF words ON said BEGIN
         INSERT INTO said_index (said_index, rowid, words) VALUES ('delete', old.id, old.words);
         INSERT INTO said_index (rowid, words) VALUES (new.id, new.words);
     END;
INSERT INTO said_index (said_index) VALUES ('rebuild');
PRAGMA user_version = 19;
