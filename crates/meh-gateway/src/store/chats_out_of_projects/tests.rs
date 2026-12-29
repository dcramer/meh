use super::super::{STEPS, Store};
use meh_daemon_common::migrate::migrate;
use meh_link::shared::Limits;
use meh_proto::{
    id::{ChatId, DeviceId, ProfileId, ProjectId, ThreadId},
    thread::ThreadTarget,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const BEFORE: usize = 62;

struct Old {
    folder: meh_testing::TestDir,
    db: Connection,
}

impl Old {
    fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        let mut db = Connection::open(folder.join("gateway.db")).unwrap();
        migrate(&mut db, None, &STEPS[..BEFORE]).unwrap();
        Self { folder, db }
    }

    fn set(&self, kind: &str, id: impl ToString, json: &str) {
        let row = [kind, &id.to_string(), json];
        let put = "INSERT INTO settings (kind, id, json) VALUES (?1, ?2, ?3)";
        self.db.execute(put, row).unwrap();
    }

    fn keep(&self, kind: &str, id: impl ToString, held: &Value) {
        let row = [kind, &id.to_string(), &held.to_string()];
        let put = "INSERT INTO kept (kind, id, held) VALUES (?1, ?2, ?3)";
        self.db.execute(put, row).unwrap();
    }

    fn thread(&self, thread: ThreadId, project: ProjectId) {
        let summary = meh_testing::thread_summary("Plan", ProfileId::made_at(1), 0);
        let listed = json!({
            "worker": DeviceId::made_at(1), "project": project, "summary": summary,
            "from_later": 1.50,
        });
        let put = "INSERT INTO threads (id, listed) VALUES (?1, ?2)";
        let row = [thread.to_string(), listed.to_string()];
        self.db.execute(put, row).unwrap();
        let turn = json!({"thread": thread, "project": project, "seq": 3});
        let put = "INSERT INTO exporting (thread, seq, ended_ms, turn, goes_to)
             VALUES (?1, 3, 4, ?2, 'yours/1')";
        let row = [thread.to_string(), turn.to_string()];
        self.db.execute(put, row).unwrap();
        let used = "INSERT INTO used (ended_ms, thread, seq, model, chose, source, project,
                 profile, began_ms, ended, input, output, cache_read, cache_write)
             VALUES (4, ?1, 3, 'm', 'm', 1, ?2, 'p', 1, 'finished', 1, 1, 1, 1)";
        let row = params![thread.to_string(), project.to_string()];
        self.db.execute(used, row).unwrap();
    }

    fn all(&self, sql: &str) -> Vec<String> {
        let mut query = self.db.prepare(sql).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    fn one(&self, sql: &str) -> Value {
        let all = self.all(sql);
        let [one] = &all[..] else {
            panic!("{sql}: {all:?}");
        };
        serde_json::from_str(one).unwrap()
    }
}

#[test]
fn every_chat_leaves_the_projects_with_all_it_has() {
    let mut old = Old::new();
    let source = "INSERT INTO used_from VALUES (1, 'worker', 'ledger', 7)";
    old.db.execute(source, []).unwrap();
    let [own, work, before, web, unread] = [1, 2, 3, 4, 5].map(ProjectId::made_at);
    let chats = r#"{"name": "Chats", "is_for_chats": true, "group": null}"#;
    old.set("project", own, chats);
    let of_work = r#"{"name": "Chats in Work", "is_for_chats": true, "group": "Work",
        "limits": {"subthreads": 9, "depth": 2}, "choices": {"own:notes": {"kept": 1}}}"#;
    old.set("project", work, of_work);
    old.set("project", before, of_work);
    let of_code = r#"{"name": "web", "remote": null,
        "setup": {"script": null, "cleanup": null, "copy": []},
        "limits": {"subthreads": 9, "depth": 2}}"#;
    old.set("project", web, of_code);
    let from_later = r#"{"name": "Chats", "is_for_chats": true, "choices": 3}"#;
    old.set("project", unread, from_later);
    old.set("project", "broken", "{");

    let profile = ProfileId::made_at(1);
    let (chat, code) = (ThreadId::made_at(1), ThreadId::made_at(2));
    old.thread(chat, work);
    old.thread(code, web);
    let mark = "INSERT INTO threads (id, listed) VALUES ('odd', '{')";
    old.db.execute(mark, []).unwrap();
    for (at, project) in [(3, work), (4, web)] {
        let start = json!({"start": {"project": project, "content": []}, "at_ms": 6});
        old.keep("starting", ThreadId::made_at(at), &start);
    }
    for project in [work, web] {
        old.keep("skills brought", format!("{project}/{profile}"), &json!([]));
        old.keep("made_on", project, &json!("d"));
        old.keep("brought_by", project, &json!("d"));
        old.keep("project_icon", project, &json!({}));
    }

    migrate(&mut old.db, None, &STEPS).unwrap();

    let rooms = old.all("SELECT id FROM settings WHERE kind = 'chat' ORDER BY id");
    let mut wanted = [own, work, before].map(|id| id.to_string());
    wanted.sort();
    assert_eq!(rooms, wanted);
    let left = old.all("SELECT id FROM settings WHERE kind = 'project' ORDER BY id");
    assert_eq!(
        left.len(),
        3,
        "a project, and two nobody can read: {left:?}"
    );
    let still = format!("SELECT json FROM settings WHERE id = '{unread}'");
    assert_eq!(old.all(&still), [from_later]);

    let listed = |id: ThreadId| old.one(&format!("SELECT listed FROM threads WHERE id = '{id}'"));
    let (of_chat, of_code) = (listed(chat), listed(code));
    assert_eq!(of_chat["chat"], json!(work));
    assert!(of_chat.get("project").is_none());
    assert_eq!(of_chat["from_later"], json!(1.5));
    assert_eq!(of_code["project"], json!(web));
    assert_eq!(
        old.all("SELECT listed FROM threads WHERE id = 'odd'"),
        ["{"]
    );

    let turn = |id: ThreadId| old.one(&format!("SELECT turn FROM exporting WHERE thread = '{id}'"));
    assert_eq!(turn(chat), json!({"thread": chat, "chat": work, "seq": 3}));
    assert_eq!(turn(code)["project"], json!(web), "both still go out");
    let used = "SELECT coalesce(project, '') || '|' || coalesce(chat, '') FROM used ORDER BY 1";
    let mut wanted = [format!("|{work}"), format!("{web}|")];
    wanted.sort();
    let mut used = old.all(used);
    used.sort();
    assert_eq!(used, wanted);

    let start = |at| {
        let id = ThreadId::made_at(at);
        let sql = "SELECT held FROM kept WHERE kind = 'starting'";
        old.all(sql).into_iter().map(move |it| (id, it))
    };
    let starts: Vec<Value> = start(3)
        .map(|(_, held)| serde_json::from_str(&held).unwrap())
        .collect();
    let has = |target: Value| starts.iter().any(|it: &Value| it["start"] == target);
    assert!(has(json!({"chat": work, "content": []})));
    assert!(has(json!({"project": web, "content": []})));

    let brought = old.all("SELECT id FROM kept WHERE kind = 'skills brought' ORDER BY id DESC");
    let wanted = [format!("chat:{work}/{profile}"), format!("{web}/{profile}")];
    assert_eq!(brought, wanted);
    for kind in ["made_on", "brought_by", "project_icon"] {
        let ids = old.all(&format!("SELECT id FROM kept WHERE kind = '{kind}'"));
        assert_eq!(ids, [web.to_string()], "{kind}");
    }

    let Old { folder, db } = old;
    drop(db);
    let store = Store::open(&folder.join("gateway.db")).unwrap();
    let settings = store.settings().unwrap();
    let state = settings.state();
    assert_eq!(state.projects.keys().collect::<Vec<_>>(), [&web]);
    let room = &state.chats[&ChatId::from_project(work)];
    assert_eq!(room.group.as_deref(), Some("Work"));
    let limits = Limits {
        subthreads: 9,
        depth: 2,
    };
    assert_eq!(room.limits, limits);
    assert_eq!(room.choices["own:notes"], json!({"kept": 1}));
    assert_eq!(state.chats[&ChatId::from_project(own)].group, None);
}

#[test]
fn a_thread_reads_back_as_one_in_a_chat() {
    let mut old = Old::new();
    let source = "INSERT INTO used_from VALUES (1, 'worker', 'ledger', 7)";
    old.db.execute(source, []).unwrap();
    let (chats, thread) = (ProjectId::made_at(1), ThreadId::made_at(1));
    old.set(
        "project",
        chats,
        r#"{"name": "Chats", "is_for_chats": true}"#,
    );
    old.thread(thread, chats);
    migrate(&mut old.db, None, &STEPS).unwrap();
    let Old { folder, db } = old;
    drop(db);
    let store = Store::open(&folder.join("gateway.db")).unwrap();
    let target = store.threads().unwrap()[&thread].target;
    assert_eq!(target, ThreadTarget::Chat(ChatId::from_project(chats)));
}
