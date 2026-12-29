CREATE TABLE apps (id TEXT PRIMARY KEY, info TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE audit (
             id INTEGER PRIMARY KEY,
             at_ms INTEGER NOT NULL,
             device TEXT NOT NULL,
             what TEXT NOT NULL
         ) STRICT;
CREATE TABLE changes (
             slot TEXT PRIMARY KEY,
             change TEXT NOT NULL,
             signature BLOB NOT NULL
         ) STRICT, WITHOUT ROWID;
INSERT INTO "changes" VALUES('automatic-updates','{"on":false,"set":"automatic_updates","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001017}}',X'01020304');
INSERT INTO "changes" VALUES('connector/01HF7YAT01DDM3HWMJGWQHZCRM','{"id":"01HF7YAT01DDM3HWMJGWQHZCRM","name":"docs","server":{"args":["--all"],"command":"docs","secrets":["TOKEN","OTHER"],"type":"command"},"set":"connector","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001027}}',X'01020304');
INSERT INTO "changes" VALUES('connector/01HF7YAT02EQHHP8JDZZR03DFK','{"id":"01HF7YAT02EQHHP8JDZZR03DFK","name":"tracker","server":{"secrets":{"X-Key":"KEY"},"sign_in":true,"type":"http","url":"https://mcp.acme.dev"},"set":"connector","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001028}}',X'01020304');
INSERT INTO "changes" VALUES('connector/01HF7YAT02EQHHP8JDZZR03DFK/group','{"group":"Office","id":"01HF7YAT02EQHHP8JDZZR03DFK","set":"connector_group","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001029}}',X'01020304');
INSERT INTO "changes" VALUES('connector/01HF7YAT03VQVARN1VRNXRN629','{"id":"01HF7YAT03VQVARN1VRNXRN629","name":"gone","server":{"command":"gone","type":"command"},"set":"connector","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001028}}',X'01020304');
INSERT INTO "changes" VALUES('connector/01HF7YAT03VQVARN1VRNXRN629/gone','{"id":"01HF7YAT03VQVARN1VRNXRN629","set":"connector_gone","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001030}}',X'01020304');
INSERT INTO "changes" VALUES('connector/01HF7YAT03VQVARN1VRNXRN629/group','{"group":"Office","id":"01HF7YAT03VQVARN1VRNXRN629","set":"connector_group","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001029}}',X'01020304');
INSERT INTO "changes" VALUES('damaged','{"set": "dev',X'');
INSERT INTO "changes" VALUES('device/01HF7YAT01R5BN36M2PBNPCSDT','{"device":{"id":"01HF7YAT01R5BN36M2PBNPCSDT","key":"gZIMo1RvmminhYuuBnPt0SO_I9Y3LDWKqRkdCg2xvQ8","kind":"computer","name":"atlas"},"set":"device","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001000}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT01R5BN36M2PBNPCSDT/gateway','{"addresses":["https://atlas:7433","https://10.0.0.2:7433"],"certificate":"AQID","id":"01HF7YAT01R5BN36M2PBNPCSDT","set":"gateway","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001003}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2','{"device":{"id":"01HF7YAT02ADDF62VE1GJWAXS2","key":"bOnBwYvnW4QXJe1Ofzi_mfNDZ-ba1aa5JO3yM9MX17Y","kind":"computer","name":"gpu-01"},"set":"device","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001000}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/concern/copied_key','{"concern":"copied_key","id":"01HF7YAT02ADDF62VE1GJWAXS2","set":"device_concern","since_ms":1700000000200,"stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001012}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/device_agent','{"harness":"codex","id":"01HF7YAT02ADDF62VE1GJWAXS2","on":true,"set":"device_agent","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001043}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/device_reserved','{"id":"01HF7YAT02ADDF62VE1GJWAXS2","on":true,"set":"device_reserved","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001042}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/gateway','{"addresses":[],"certificate":"","id":"01HF7YAT02ADDF62VE1GJWAXS2","set":"gateway","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001004}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/group','{"group":"Office","id":"01HF7YAT02ADDF62VE1GJWAXS2","set":"device_group","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001008}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/suspended','{"id":"01HF7YAT02ADDF62VE1GJWAXS2","set":"device_suspended","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001014},"suspended":{"since_ms":1700000000500,"why":"copied_key"}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/tag/gpu','{"id":"01HF7YAT02ADDF62VE1GJWAXS2","on":true,"set":"device_tag","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001006},"tag":"gpu"}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/tag/quiet','{"id":"01HF7YAT02ADDF62VE1GJWAXS2","on":false,"set":"device_tag","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001007},"tag":"quiet"}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/threads','{"id":"01HF7YAT02ADDF62VE1GJWAXS2","on":true,"set":"device_threads","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001010}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT02ADDF62VE1GJWAXS2/turns','{"id":"01HF7YAT02ADDF62VE1GJWAXS2","most":3,"set":"device_turns","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001010}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT03GA8WSQR8NP9NJ0PG','{"device":{"id":"01HF7YAT03GA8WSQR8NP9NJ0PG","key":"_PcmykOt7l2485aEnxMgJtrKZNz375St25y2ZFDLrMM","kind":"app","name":"laptop"},"set":"device","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001001}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT03GA8WSQR8NP9NJ0PG/group','{"group":null,"id":"01HF7YAT03GA8WSQR8NP9NJ0PG","set":"device_group","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001009}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT03GA8WSQR8NP9NJ0PG/name','{"id":"01HF7YAT03GA8WSQR8NP9NJ0PG","name":"Sam''s laptop","set":"device_name","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001004}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT03GA8WSQR8NP9NJ0PG/new','{"id":"01HF7YAT03GA8WSQR8NP9NJ0PG","set":"device_new","since_ms":1700000000100,"stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001011}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT03GA8WSQR8NP9NJ0PG/threads','{"id":"01HF7YAT03GA8WSQR8NP9NJ0PG","on":false,"set":"device_threads","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001009}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT04ZZXM2NWRDR7M3XTS','{"device":{"id":"01HF7YAT04ZZXM2NWRDR7M3XTS","key":"cuPccTu-9Y5oPn9vsqOOzNSLYz8vYYXuBL3_3wrlW8o","kind":"phone","name":"phone"},"set":"device","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001001}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT04ZZXM2NWRDR7M3XTS/concern/joined','{"concern":"joined","id":"01HF7YAT04ZZXM2NWRDR7M3XTS","set":"device_concern","since_ms":null,"stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001012}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT04ZZXM2NWRDR7M3XTS/new','{"id":"01HF7YAT04ZZXM2NWRDR7M3XTS","set":"device_new","since_ms":1700000000100,"stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001011}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT04ZZXM2NWRDR7M3XTS/suspended','{"id":"01HF7YAT04ZZXM2NWRDR7M3XTS","set":"device_suspended","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001015},"suspended":null}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT05TM1H7954A9H10B8E','{"device":{"id":"01HF7YAT05TM1H7954A9H10B8E","key":"jXzDhBCUKdWYFT55TPmTGbx2TVFKdBPbNHdZvjwpVoo","kind":"script","name":"ci"},"set":"device","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001002}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT05TM1H7954A9H10B8E/concern/outdated','{"concern":"outdated","id":"01HF7YAT05TM1H7954A9H10B8E","set":"device_concern","since_ms":1700000000300,"stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001013}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT05TM1H7954A9H10B8E/concern/unknown','{"concern":"lost","id":"01HF7YAT05TM1H7954A9H10B8E","set":"device_concern","since_ms":1700000000400,"stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001013}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT05TM1H7954A9H10B8E/suspended','{"id":"01HF7YAT05TM1H7954A9H10B8E","set":"device_suspended","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001014},"suspended":{"since_ms":1700000000500}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT0626XVJ573S2VKSAGW','{"device":{"id":"01HF7YAT0626XVJ573S2VKSAGW","key":"tSNWSYJ8f9vL0nb2c2b6lRoAtUjGZaYPU4bQ6pGz42A","kind":"computer","name":"old-pc"},"set":"device","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001002}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT0626XVJ573S2VKSAGW/gone','{"id":"01HF7YAT0626XVJ573S2VKSAGW","set":"device_gone","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001005}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT0626XVJ573S2VKSAGW/name','{"id":"01HF7YAT0626XVJ573S2VKSAGW","name":"older-pc","set":"device_name","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001005}}',X'01020304');
INSERT INTO "changes" VALUES('device/01HF7YAT078DD4HSYX001FVQR9/name','{"id":"01HF7YAT078DD4HSYX001FVQR9","name":"never there","set":"device_name","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001006}}',X'01020304');
INSERT INTO "changes" VALUES('diagnostics','{"diagnostics":{"dsn":"https://public@sentry.acme.dev/1","share":true},"set":"diagnostics","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001016}}',X'01020304');
INSERT INTO "changes" VALUES('extension/own:gone/gone','{"id":"own:gone","package":null,"set":"extension_kept","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001023}}',X'01020304');
INSERT INTO "changes" VALUES('extension/own:gone/kept','{"id":"own:gone","package":{"code":"gone","files":{"a.html":"<p>"},"manifest":"{\"name\":\"notes\"}","release":"1.2.0"},"set":"extension_kept","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001022}}',X'01020304');
INSERT INTO "changes" VALUES('extension/own:loud','{"id":"own:loud","on":true,"set":"extension","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001018}}',X'01020304');
INSERT INTO "changes" VALUES('extension/own:notes/gone','{"id":"own:notes","package":null,"set":"extension_kept","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001021}}',X'01020304');
INSERT INTO "changes" VALUES('extension/own:notes/kept','{"id":"own:notes","package":{"code":"again","files":{"a.html":"<p>"},"manifest":"{\"name\":\"notes\"}","release":"1.2.0"},"set":"extension_kept","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001021}}',X'01020304');
INSERT INTO "changes" VALUES('extension/own:quiet','{"id":"own:quiet","on":false,"set":"extension","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001017}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT01M7Z060HZKV9DCKYF','{"account":{"email":"dana@acme.dev","plan":"max","type":"subscription"},"harness":"claude_code","id":"01HF7YAT01M7Z060HZKV9DCKYF","set":"profile","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001037}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT01M7Z060HZKV9DCKYF/group','{"group":"Office","id":"01HF7YAT01M7Z060HZKV9DCKYF","set":"profile_group","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001038}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT01M7Z060HZKV9DCKYF/name','{"id":"01HF7YAT01M7Z060HZKV9DCKYF","name":"Work","set":"profile_name","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001038}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT01M7Z060HZKV9DCKYF/profile','{"account":{"type":"api_key"},"harness":"some_other_agent","id":"01HF7YAT01M7Z060HZKV9DCKYF","set":"profile","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001045}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT01M7Z060HZKV9DCKYF/profile_choice','{"by":"own:notes","id":"01HF7YAT01M7Z060HZKV9DCKYF","set":"profile_choice","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001044}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT02VMHP9650VMEB1NZ1','{"account":{"type":"api_key"},"harness":"claude_code","id":"01HF7YAT02VMHP9650VMEB1NZ1","set":"profile","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001039}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT030T1V0G743HYX5TFX','{"account":{"email":null,"id":"oaiapp_1","type":"chat_gpt"},"harness":"codex","id":"01HF7YAT030T1V0G743HYX5TFX","set":"profile","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001039}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT04PJHNP18E4P2BEPWE','{"account":{"location":"global","project":"acme-1","type":"agent_platform"},"harness":"antigravity","id":"01HF7YAT04PJHNP18E4P2BEPWE","set":"profile","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001040}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT05V8MRM07EMHSEJ1YF','{"account":{"type":"on_device","way":"bedrock"},"harness":"codex","id":"01HF7YAT05V8MRM07EMHSEJ1YF","set":"profile","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001040}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT06AS3D965X3ZRK5ZNG','{"account":{"ends":"4f2a","organization":"acme","type":"api_key"},"harness":"codex","id":"01HF7YAT06AS3D965X3ZRK5ZNG","set":"profile","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001041}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT07MVMXQ2SBA320D7RD','{"account":{"ends":"9999","type":"api_key"},"harness":"codex","id":"01HF7YAT07MVMXQ2SBA320D7RD","set":"profile","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001041}}',X'01020304');
INSERT INTO "changes" VALUES('profile/01HF7YAT07MVMXQ2SBA320D7RD/gone','{"id":"01HF7YAT07MVMXQ2SBA320D7RD","set":"profile_gone","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001042}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","name":"web-app","set":"project","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001020}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/choice/own:gone','{"by":"own:gone","choice":[1,2],"id":"01HF7YAT01QN14DTRC7VZ7R8MM","set":"project_choice","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001022}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/choice/own:loud','{"by":"own:loud","id":"01HF7YAT01QN14DTRC7VZ7R8MM","set":"project_choice","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001024}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/choice/own:notes','{"by":"own:notes","choice":{"from":"before it was removed"},"id":"01HF7YAT01QN14DTRC7VZ7R8MM","set":"project_choice","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001020}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/choice/own:quiet','{"by":"own:quiet","choice":{"shows":"all"},"id":"01HF7YAT01QN14DTRC7VZ7R8MM","set":"project_choice","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001023}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/group','{"group":"Office","id":"01HF7YAT01QN14DTRC7VZ7R8MM","set":"project_group","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001033}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/limits','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","limits":{"subthreads":9},"set":"project_limits","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001035}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/project_connector','{"connector":"01HF7YAT01DDM3HWMJGWQHZCRM","id":"01HF7YAT01QN14DTRC7VZ7R8MM","on":false,"set":"project_connector","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001044}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/project_rules','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","rules":["be brief"],"set":"project_rules","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001043}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/remote','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","remote":"git@github.com:acme/api.git","set":"project_remote","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001033}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/server/docs','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","name":"docs","server":{"type":"http","url":"https://docs.acme.dev"},"set":"project_server","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001035}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/server/gone','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","name":"gone","server":null,"set":"project_server","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001037}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/server/tests','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","name":"tests","server":{"args":["--all"],"command":"docs","secrets":["TOKEN","OTHER"],"type":"command"},"set":"project_server","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001036}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT01QN14DTRC7VZ7R8MM/setup','{"id":"01HF7YAT01QN14DTRC7VZ7R8MM","set":"project_setup","setup":{"cleanup":"rm -r tmp","copy":[".env"],"script":"npm ci"},"stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001034}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT02A7E08S9ENFS7XZH5','{"id":"01HF7YAT02A7E08S9ENFS7XZH5","name":"chats","set":"project","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001030}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT02A7E08S9ENFS7XZH5/choice/own:notes','{"by":"own:notes","choice":{"from":"after it was added again"},"id":"01HF7YAT02A7E08S9ENFS7XZH5","set":"project_choice","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001050}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT02A7E08S9ENFS7XZH5/for-chats','{"id":"01HF7YAT02A7E08S9ENFS7XZH5","set":"project_for_chats","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001031}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT02A7E08S9ENFS7XZH5/setup','{"id":"01HF7YAT02A7E08S9ENFS7XZH5","set":"project_setup","setup":{},"stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001034}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT03PEVBR2DTGERNYKTQ','{"id":"01HF7YAT03PEVBR2DTGERNYKTQ","name":"gone","set":"project","stamp":{"count":1,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001031}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT03PEVBR2DTGERNYKTQ/gone','{"id":"01HF7YAT03PEVBR2DTGERNYKTQ","set":"project_gone","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001032}}',X'01020304');
INSERT INTO "changes" VALUES('project/01HF7YAT03PEVBR2DTGERNYKTQ/remote','{"id":"01HF7YAT03PEVBR2DTGERNYKTQ","remote":"git@github.com:acme/gone.git","set":"project_remote","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001032}}',X'01020304');
INSERT INTO "changes" VALUES('skills/acme/gone','{"picked":null,"repository":"acme/gone","set":"skills","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001026}}',X'01020304');
INSERT INTO "changes" VALUES('skills/acme/gone/group','{"group":"Office","repository":"acme/gone","set":"skills_group","stamp":{"count":0,"device":"01HF7YAT01R5BN36M2PBNPCSDT","ms":1700000001027}}',X'01020304');
INSERT INTO "changes" VALUES('skills/acme/more','{"picked":{"only":["review","write"]},"repository":"acme/more","set":"skills","stamp":{"count":0,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001025}}',X'01020304');
INSERT INTO "changes" VALUES('skills/acme/more/group','{"group":"Office","repository":"acme/more","set":"skills_group","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001026}}',X'01020304');
INSERT INTO "changes" VALUES('skills/acme/skills','{"picked":"all","repository":"acme/skills","set":"skills","stamp":{"count":1,"device":"01HF7YAT03GA8WSQR8NP9NJ0PG","ms":1700000001024}}',X'01020304');
CREATE TABLE connector_tools (
         connector TEXT PRIMARY KEY,
         server TEXT NOT NULL,
         sum TEXT NOT NULL,
         tools TEXT NOT NULL
     ) STRICT;
CREATE TABLE deletions (thread TEXT PRIMARY KEY, worker TEXT NOT NULL)
             STRICT, WITHOUT ROWID;
CREATE TABLE install (id TEXT NOT NULL) STRICT;
INSERT INTO "install" VALUES('efd88675-194d-4c62-8a40-fa17a0a97c8f');
CREATE TABLE kept (
             kind TEXT NOT NULL,
             id TEXT NOT NULL,
             held TEXT NOT NULL,
             PRIMARY KEY (kind, id)
         ) STRICT, WITHOUT ROWID;
CREATE TABLE measured (
         worker TEXT PRIMARY KEY,
         load TEXT NOT NULL,
         memory TEXT NOT NULL,
         disk TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
CREATE TABLE models (
         worker TEXT NOT NULL,
         profile TEXT NOT NULL,
         agent TEXT NOT NULL,
         as_of_ms INTEGER NOT NULL,
         models TEXT NOT NULL,
         PRIMARY KEY (worker, profile)
     ) STRICT, WITHOUT ROWID;
CREATE TABLE moments (
         worker TEXT NOT NULL,
         at_ms INTEGER NOT NULL,
         cpu_percent INTEGER NOT NULL,
         memory_bytes INTEGER NOT NULL,
         threads_bytes INTEGER NOT NULL,
         PRIMARY KEY (worker, at_ms)
     ) STRICT, WITHOUT ROWID;
CREATE TABLE notifications (
             id TEXT PRIMARY KEY,
             thread TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             is_read INTEGER NOT NULL,
             row TEXT NOT NULL
         ) STRICT, WITHOUT ROWID;
CREATE TABLE quotas (profile TEXT PRIMARY KEY, readings TEXT NOT NULL)
             STRICT, WITHOUT ROWID;
CREATE TABLE readings (
         profile TEXT NOT NULL,
         "limit" TEXT NOT NULL,
         "window" TEXT NOT NULL,
         as_of_ms INTEGER NOT NULL,
         used_percent REAL NOT NULL,
         resets_at_ms INTEGER,
         PRIMARY KEY (profile, "limit", "window", as_of_ms)
     ) STRICT, WITHOUT ROWID;
CREATE TABLE threads (id TEXT PRIMARY KEY, listed TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE TABLE "used" (
         ended_ms INTEGER NOT NULL,
         thread TEXT NOT NULL,
         seq INTEGER NOT NULL,
         model TEXT NOT NULL,
         chose TEXT NOT NULL,
         effort TEXT,
         parent TEXT,
         source INTEGER NOT NULL REFERENCES used_from (id),
         project TEXT NOT NULL,
         profile TEXT NOT NULL,
         began_ms INTEGER NOT NULL,
         ended TEXT NOT NULL,
         input INTEGER NOT NULL,
         output INTEGER NOT NULL,
         cache_read INTEGER NOT NULL,
         cache_write INTEGER NOT NULL,
         cost_micros INTEGER,
         PRIMARY KEY (ended_ms, thread, seq, model)
     ) STRICT, WITHOUT ROWID;
CREATE TABLE used_from (
         id INTEGER PRIMARY KEY,
         worker TEXT NOT NULL,
         ledger TEXT NOT NULL,
         had INTEGER NOT NULL,
         UNIQUE (worker, ledger)
     ) STRICT;
CREATE TABLE workers (id TEXT PRIMARY KEY, info TEXT NOT NULL) STRICT, WITHOUT ROWID;
CREATE INDEX notifications_by_thread ON notifications (thread);
CREATE INDEX notifications_by_time ON notifications (at_ms, id);
CREATE INDEX used_by_turn ON used (thread, seq);
CREATE INDEX used_by_parent ON used (parent) WHERE parent IS NOT NULL;
PRAGMA user_version = 12;
