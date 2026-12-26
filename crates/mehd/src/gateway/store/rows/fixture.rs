use super::What;
use crate::{gateway::base::kept::KeptKind, now_ms};
use crate::{
    gateway::{bench::summary, store::Store},
    mcp_servers::ServerConfig,
};
use meh_link::{
    api::{HeldMessage, Listed},
    keys::DeviceKey,
    pairing::DeviceKind,
    push::PushKeyPair,
    release::Version,
    shared::{Connector, Device, McpServer, Profile, Project, Skills, State, UsedIn, Where},
};
use meh_proto::{
    content::Block,
    extension,
    id::{
        ClickId, ConnectorId, DeviceId, KeyId, MessageId, ProfileId, ProjectId, QuestionId,
        ThreadId,
    },
    profile::{Account, Harness},
};
use rusqlite::{Connection, params_from_iter, types::Value as Cell};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

const BUILD: &str = "it";

#[derive(Clone, Copy)]
pub struct Those {
    pub number: u64,
    pub device: DeviceId,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub key: KeyId,
    pub connector: ConnectorId,
    pub thread: ThreadId,
}

impl Those {
    pub fn numbered(number: u64) -> Self {
        Self {
            number,
            device: DeviceId::made_at(number * 10),
            project: ProjectId::made_at(number * 10 + 1),
            profile: ProfileId::made_at(number * 10 + 2),
            key: KeyId::made_at(number * 10 + 6),
            connector: ConnectorId::made_at(number * 10 + 3),
            thread: ThreadId::made_at(number * 10 + 4),
        }
    }

    pub fn id(&self, of: What) -> String {
        match of {
            What::Device => self.device.to_string(),
            What::Project => self.project.to_string(),
            What::Profile => self.profile.to_string(),
            What::Connector => self.connector.to_string(),
            What::Thread => self.thread.to_string(),
        }
    }

    fn named(&self, what: &str) -> String {
        format!("{what}-{}", self.number)
    }
}

fn cell(value: &Value) -> Cell {
    match value {
        Value::Null => Cell::Null,
        Value::Bool(is) => Cell::Integer((*is).into()),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => Cell::Integer(whole),
            None => Cell::Real(number.as_f64().unwrap()),
        },
        Value::String(text) => Cell::Text(text.clone()),
        Value::Array(_) | Value::Object(_) => Cell::Text(value.to_string()),
    }
}

fn add(db: &Connection, table: &str, row: Value) {
    let row = row.as_object().unwrap();
    let columns: Vec<_> = row.keys().map(|column| format!("\"{column}\"")).collect();
    let marks = vec!["?"; row.len()].join(", ");
    let columns = columns.join(", ");
    let sql = format!("INSERT INTO {table} ({columns}) VALUES ({marks})");
    db.execute(&sql, params_from_iter(row.values().map(cell)))
        .unwrap();
}

pub fn fill(path: &Path, those: &[Those]) {
    drop(Store::open(path).unwrap());
    let db = Connection::open(path).unwrap();
    for its in those {
        settings(&db, its);
        connectors(&db, its);
        threads(&db, its);
        usage(&db, its);
        devices(&db, its);
        kept(&db, its);
    }
    let own = Version::own().to_string();
    let wanted = those.iter().map(|its| {
        let to = json!({"to": "profile", "profile": its.profile, "on": its.device});
        json!([to, {"since_ms": 1, "rang": true, "put_off_ms": null}])
    });
    let last_here = json!({"thread": those[0].thread, "device": those[0].device, "at_ms": 1});
    for (kind, id, held) in [
        (KeptKind::LastHere, "last", last_here),
        (KeptKind::PanelsOpened, "panels", json!(["terminal"])),
        (KeptKind::Notifications, "seen", json!(1)),
        (KeptKind::Notifications, "cleared", json!(1)),
        (KeptKind::Todos, "all", wanted.collect()),
        (KeptKind::ReceiptKey, "own", json!("a-key")),
        (KeptKind::Ran, &own, json!(now_ms())),
    ] {
        keeps(&db, kind, id, held);
    }
}

pub fn put_builds(home: &Path, those: &[Those]) {
    let builds = home.join("builds");
    fs::create_dir_all(&builds).unwrap();
    for its in those {
        let (_, _, file) = a_set(its);
        fs::write(builds.join(file), BUILD).unwrap();
    }
}

fn a_set(its: &Those) -> (&'static str, Value, String) {
    let which = ["running", "coming"][its.number as usize - 1];
    let (file, sum) = ("mehd-linux-x64", format!("{:064}", its.number));
    let text = format!("mehd 0.1.1\nbuild 1600\n{sum}  {file}  {}\n", BUILD.len());
    let kept = json!({"of": {"text": text}, "since_ms": 1, "files": [file]});
    (which, kept, format!("{file}-{}", &sum[..16]))
}

fn connector(its: &Those) -> Connector {
    let server = McpServer::Http {
        url: format!("https://{}.invalid/mcp", its.named("docs")),
        secrets: [("X-Key".to_owned(), "KEY".to_owned())].into(),
        sign_in: true,
    };
    Connector {
        name: its.named("docs"),
        server,
        used_in: UsedIn::default(),
    }
}

fn settings(db: &Connection, its: &Those) {
    let device = Device::new(
        its.named("gpu"),
        DeviceKind::Computer,
        DeviceKey::generate().public(),
    );
    let project = Project {
        name: its.named("api"),
        ..Project::default()
    };
    let profile = Profile {
        name: its.named("Work"),
        harness: Harness::IN_MEH[0],
        account: Account::key("sk-good-4f2a"),
        group: None,
    };
    let connector = connector(its);
    let skills = Skills::default();
    let package = package(its);
    let extension = json!({"package": extension::Kept::without_files(&package)});
    let gone = json!({"gone": {"ms": 1, "count": 0, "device": its.device}});
    for (kind, id, json) in [
        ("device", its.device.to_string(), json!(device)),
        ("project", its.project.to_string(), json!(project)),
        ("profile", its.profile.to_string(), json!(profile)),
        (
            "provider_key",
            its.key.to_string(),
            json!({"models": ["big"]}),
        ),
        ("connector", its.connector.to_string(), json!(connector)),
        ("skills", its.named("acme/skills"), json!(skills)),
        ("extension_repository", its.named("acme/tools"), json!({})),
        ("extension", is_on(its), extension),
        (
            "extension_used_in",
            is_on(its),
            json!({"own": {its.project.to_string(): false}}),
        ),
        ("account", is_on(its), json!({})),
        ("extension", its.named("own:gone"), gone),
    ] {
        add(
            db,
            "settings",
            json!({"kind": kind, "id": id, "json": json}),
        );
    }
    let gone = json!({"kind": "device", "id": DeviceId::made_at(its.number), "at_ms": 1});
    add(db, "gone", gone);
    let package = json!({"mark": package.mark(), "package": package});
    add(db, "packages", package);
    let key = json!({
        "name": format!("key/{}", its.profile), "value": "hush", "since_ms": 1,
        "given": its.device,
    });
    add(db, "secrets", key);
    let of_connector = format!("connector/{}/KEY", its.connector);
    let of_connector = json!({"name": of_connector, "value": "hush", "given": its.device});
    add(db, "secrets", of_connector);
    let of_account = format!("account/{}", is_on(its));
    add(db, "secrets", json!({"name": of_account, "value": "hush"}));
    let sign_in = format!("sign-in/{}", its.connector);
    let ending = json!({"name": sign_in, "value": "hush", "since_ms": now_ms()});
    add(db, "ending", ending);
}

fn package(its: &Those) -> extension::Package {
    let account = json!({
        "authorize": "https://docs.invalid/authorize", "token": "https://docs.invalid/token",
        "client": "c1", "hosts": {"docs.invalid": "Bearer"},
    });
    let ours = json!({"api": 11, "name": "Docs", "account": account});
    let manifest = json!({"extensions": {"tools.meh": ours}});
    let code = its.named("code");
    let mut package = extension::Package::new(manifest.to_string(), code.as_str());
    let servers = json!({"mcpServers": {"docs": {"type": "http", "url": "https://docs.invalid"}}});
    let servers = servers.to_string().into();
    package.files.insert(extension::SERVERS.to_owned(), servers);
    package
}

fn is_on(its: &Those) -> String {
    its.named("own:on")
}

fn connectors(db: &Connection, its: &Those) {
    let connector = connector(its);
    let mut state = State::default();
    let kept = extension::Kept::without_files(&package(its));
    state.extensions.insert(is_on(its), kept);
    let of_extension = ServerConfig::from_service(&state, is_on(its).parse().unwrap()).unwrap();
    for serving in [
        ServerConfig::from_connector(its.connector, &connector),
        of_extension,
    ] {
        let key = serving.key();
        let service = json!({"key": key, "tried": {}, "spoke": "null"});
        add(db, "services", service);
        let learned = json!({"hello": {}, "tools": [], "looked_ms": 1});
        add(db, "learned", json!({"service": key, "learned": learned}));
    }
    let tools = json!({
        "connector": its.connector, "server": connector.server.mark(), "sum": "s",
        "tools": {"sum": "s", "tools": []},
    });
    add(db, "connector_tools", tools);
}

fn threads(db: &Connection, its: &Those) {
    let listed = Listed::new(its.device, its.project, summary(its.profile));
    add(db, "threads", json!({"id": its.thread, "listed": listed}));
    let trail = json!({"seq": 5, "answer": "It works now."});
    add(db, "trails", json!({"thread": its.thread, "trail": trail}));
    let held = HeldMessage {
        id: MessageId::made_at(its.number + 6),
        thread: its.thread,
        at_ms: 6,
        content: vec![Block::text("Wait for me")],
        seen: None,
        edits: Default::default(),
        by: Some(its.device),
        from: None,
        asked_by: None,
        saw: Default::default(),
        paused_there: Default::default(),
        not_sent: None,
        why: None,
        is_reworded: false,
        was_an_answer: false,
    };
    add(
        db,
        "held_messages",
        json!({"id": held.id, "thread": its.thread, "at_ms": 6, "message": held}),
    );
    let file = "INSERT INTO held_files (id, message, mime, bytes) VALUES (?1, ?2, ?3, x'00')";
    let of = (its.named("file"), held.id.to_string(), "image/png");
    db.execute(file, of).unwrap();
    let id = its.named("news");
    let is = json!({
        "id": id, "thread": its.thread, "at_ms": 1, "came_ms": 1,
        "what": {"is": "needs_you", "text": "Which?"},
    });
    let news = json!({
        "id": id, "thread": its.thread, "at_ms": 1, "is_read": 0,
        "row": {"is": is, "rang": true},
    });
    add(db, "notifications", news);
    let was_deleted = ThreadId::made_at(its.number + 5);
    let deletion = json!({"thread": was_deleted, "worker": its.device});
    add(db, "deletions", deletion);
}

fn usage(db: &Connection, its: &Those) {
    let ledger = its.named("ledger");
    let from = json!({"id": its.number, "worker": its.device, "ledger": ledger, "had": 1});
    add(db, "used_from", from);
    let used = json!({
        "ended_ms": 9, "thread": its.thread, "seq": 5, "model": "big", "chose": "big",
        "source": its.number, "project": its.project, "profile": its.profile, "began_ms": 1,
        "ended": "finished", "input": 1, "output": 1, "cache_read": 0, "cache_write": 0,
    });
    add(db, "used", used);
    let turn = json!({
        "number": 1, "thread": its.thread, "seq": 5, "project": its.project,
        "profile": its.profile, "choice": {"model": "big", "effort": null}, "began_ms": 1,
        "ended_ms": 9, "end": "finished", "usage": {"all": {
            "input": 1, "output": 1, "cache_read": 0, "cache_write": 0,
        }},
    });
    let exporting = json!({"thread": its.thread, "seq": 5, "ended_ms": now_ms(), "turn": turn});
    add(db, "exporting", exporting);
    let reading = json!({
        "profile": its.profile, "limit": "all", "window": "5h", "as_of_ms": 7,
        "used_percent": 29.5,
    });
    add(db, "readings", reading);
    add(
        db,
        "quotas",
        json!({"profile": its.profile, "readings": []}),
    );
}

fn devices(db: &Connection, its: &Those) {
    let info = json!(meh_link::api::WorkerInfo::default());
    add(db, "workers", json!({"id": its.device, "info": info}));
    let info = json!(meh_link::api::AppInfo::default());
    add(db, "apps", json!({"id": its.device, "info": info}));
    let models = json!({
        "worker": its.device, "profile": its.profile, "agent": "1.0.0", "as_of_ms": 7,
        "models": [],
    });
    add(db, "models", models);
    let measured = json!({
        "worker": its.device, "load": meh_link::load::Load::default(), "memory": {},
        "disk": {}, "cpu": {}, "own": meh_link::disk::Own::default(),
    });
    add(db, "measured", measured);
    let moment = json!({
        "worker": its.device, "at_ms": 1, "cpu_percent": 1, "memory_bytes": 1,
        "threads_bytes": 1, "threads_cpu_percent": 1,
    });
    add(db, "moments", moment);
    let line = json!({"at_ms": 5, "device": its.device, "what": "paired"});
    add(db, "audit", line);
}

fn keeps(db: &Connection, kind: KeptKind, id: impl ToString, held: Value) {
    let row = json!({"kind": kind.name(), "id": id.to_string(), "held": held.to_string()});
    add(db, "kept", row);
}

fn kept(db: &Connection, its: &Those) {
    let Those {
        device,
        project,
        profile,
        connector,
        thread,
        ..
    } = *its;
    let (now, before) = (now_ms(), DeviceId::made_at(its.number + 5));
    let (which, set, _) = a_set(its);
    let site = ["linear.app", "notion.com"][its.number as usize - 1];
    let pr = json!({
        "number": 1, "url": "u", "title": "t", "branch": "b", "state": "open", "checks": [],
        "reviews": [], "comments": [], "mergeable": "yes", "changes_requested": false,
    });
    let receipt = json!({"number": 1, "given": "it", "shown": null});
    let starting = ThreadId::made_at(its.number + 7);
    let starts = json!({
        "start": {
            "id": starting, "on": Where::Anywhere, "project": project, "profile": profile,
            "choice": {"model": "big", "effort": null}, "content": [],
        },
        "at_ms": 6, "on": device,
    });
    let push_key = PushKeyPair::generate().public();
    let question = QuestionId::made_at(its.number);
    let answer = json!([{"question": question, "answer": "Left", "by": device, "at_ms": now}]);
    for (kind, id, held) in [
        (KeptKind::BroughtBy, project.to_string(), json!(device)),
        (KeptKind::Build, which.to_owned(), set),
        (
            KeptKind::Click,
            ClickId::made_at(its.number).to_string(),
            json!({"by": device, "on": "m", "at_ms": now, "did": {"did": "changed"}}),
        ),
        (
            KeptKind::ConnectorKey,
            format!("connector/{connector}/KEY"),
            json!({"since_ms": 1, "from": "KEY", "on": device}),
        ),
        (KeptKind::FlaggedThrough, device.to_string(), json!(5)),
        (
            KeptKind::FoundAgent,
            its.named("agent"),
            json!({"version": "1.0.0", "mark": "", "at_ms": now}),
        ),
        (KeptKind::Handed, device.to_string(), json!({})),
        (KeptKind::HeldAnswer, thread.to_string(), answer),
        (
            KeptKind::Icon,
            site.to_owned(),
            json!({"is": null, "as_of_ms": now}),
        ),
        (
            KeptKind::LeftoverAgents,
            device.to_string(),
            json!(BTreeMap::from([(Harness::IN_MEH[0], json!({}))])),
        ),
        (
            KeptKind::Raised,
            its.number.to_string(),
            json!({"about": "copy", "goes_on": true, "is_read": false,
                "flag": {"title": "A damaged copy", "on": device, "thread": thread}}),
        ),
        (KeptKind::MadeOn, project.to_string(), json!(device)),
        (
            KeptKind::Placed,
            thread.to_string(),
            json!({"on": device, "at_ms": now, "parent": thread}),
        ),
        (
            KeptKind::PullRequest,
            format!("acme/api#{}", its.number),
            json!({"is": pr, "as_of_ms": 1, "mark": "m"}),
        ),
        (
            KeptKind::ProviderModels,
            its.key.to_string(),
            json!({"models": [], "as_of_ms": now}),
        ),
        (
            KeptKind::PushRegistration,
            device.to_string(),
            json!({"token": "t", "pass": "p", "key": push_key, "sandbox": true}),
        ),
        (KeptKind::ReadUpto, thread.to_string(), json!(5)),
        (KeptKind::Receipt, device.to_string(), receipt),
        (KeptKind::Replaced, before.to_string(), json!(device)),
        (KeptKind::SignedOut, connector.to_string(), json!(1)),
        (KeptKind::SignedOutAccount, is_on(its), json!(1)),
        (
            KeptKind::SkillsBrought,
            format!("{project}/{profile}"),
            json!([{"name": "look", "about": ""}]),
        ),
        (
            KeptKind::SkillsBrought,
            format!("{project}/{profile}/{device}"),
            json!([{"name": "uncommitted:mine", "about": ""}]),
        ),
        (KeptKind::Starting, starting.to_string(), json!(starts)),
        (KeptKind::SkillSource, its.named("acme/skills"), json!({})),
        (
            KeptKind::ExtensionCatalog,
            its.named("acme/tools"),
            json!({}),
        ),
        (
            KeptKind::StillOpen,
            connector.to_string(),
            json!({"1": null}),
        ),
        (KeptKind::StillOpenAccount, is_on(its), json!({"1": null})),
        (
            KeptKind::Changed,
            thread.to_string(),
            json!([{"to": {"do": "pin", "pinned": true}, "at_ms": now}]),
        ),
        (
            KeptKind::WaitingCommand,
            format!("{} {{\"npm\":\"acme\"}}", its.named("command")),
            json!({"version": "1.2.3", "get": {}}),
        ),
        (
            KeptKind::Wanted,
            thread.to_string(),
            json!({"archived": "by_hand", "at_ms": now}),
        ),
    ] {
        keeps(db, kind, id, held);
    }
}
