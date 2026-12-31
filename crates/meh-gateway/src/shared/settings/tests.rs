use super::*;
use crate::base::db::{begin, open};
use meh_daemon_common::secrets::key_name;
use meh_link::{
    api::extensions::{DeviceScope, TagMatch},
    habitat::HabitatKind,
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{
        Connector, Destination, Device, Export, ExtensionRepository, McpServer, Profile, Project,
        ProjectScope, PromptProjects, Skills, vocabulary::VocabularyEntry,
    },
};
use meh_proto::{
    extension,
    profile::{Account, Harness},
};
use serde_json::json;

struct Kept {
    _folder: meh_testing::TestDir,
    db: Connection,
    settings: Settings,
}

impl Kept {
    fn new() -> Self {
        let folder = meh_testing::TestDir::new();
        let db = open(&folder.join("gateway.db"), "FULL").unwrap();
        db.execute_batch(TABLES).unwrap();
        let settings = Settings::load(&db, Uuid::nil()).unwrap();
        Self {
            _folder: folder,
            db,
            settings,
        }
    }

    fn save(&mut self, edit: impl FnOnce(&mut State)) {
        let tx = begin(&self.db).unwrap();
        let mut staged = StagedSettings::new(&self.settings);
        staged
            .edit(|state| {
                edit(state);
                Ok(())
            })
            .unwrap();
        let changed = staged.write(&tx, 7).unwrap();
        tx.commit().unwrap();
        if let Some(changed) = changed {
            self.settings.take(changed);
        }
        assert_eq!(self.again(), self.settings);
    }

    fn again(&self) -> Settings {
        Settings::load(&self.db, Uuid::nil()).unwrap()
    }

    fn count(&self, table: &str) -> i64 {
        let count = format!("SELECT count(*) FROM {table}");
        self.db.query_row(&count, [], |row| row.get(0)).unwrap()
    }

    fn row(&self, kind: &str) -> Value {
        let row = "SELECT json FROM settings WHERE kind = ?1";
        let row: String = self.db.query_row(row, [kind], |row| row.get(0)).unwrap();
        serde_json::from_str(&row).unwrap()
    }
}

fn device() -> Device {
    let key = DeviceKey::generate().public();
    Device {
        tags: ["gpu".to_owned()].into(),
        most_turns: Some(3),
        ..Device::new("gpu-01".into(), DeviceKind::Computer, key)
    }
}

fn server(secret: &str) -> McpServer {
    McpServer::Command {
        command: "docs".into(),
        args: vec![],
        secrets: vec![secret.into()],
    }
}

fn some_of_each(state: &mut State) {
    let project = Project {
        name: "api".into(),
        ..Project::default()
    };
    let connector = Connector {
        name: "docs".into(),
        server: server("KEY"),
        used_in: ProjectScope::default(),
    };
    let profile = Profile {
        name: "Work".into(),
        harness: Harness::Codex,
        account: Account::key("sk-good-4f2a"),
        group: None,
    };
    let skills = Skills {
        group: Some("Office".into()),
        ..Skills::default()
    };
    let stamp = Stamp {
        ms: 5,
        count: 2,
        device: DeviceId::made_at(1),
    };
    state.devices.insert(DeviceId::made_at(1), device());
    state.projects.insert(ProjectId::made_at(1), project);
    state.connectors.insert(ConnectorId::made_at(1), connector);
    let profile_id = ProfileId::made_at(1);
    state.profiles.insert(profile_id, profile);
    state.skills.insert("acme/skills".into(), skills);
    let repository = ExtensionRepository::default();
    let repositories = &mut state.extension_repositories;
    repositories.insert("acme/tools".into(), repository);
    let heard_as = ["Kramer".to_owned()].into();
    state
        .words
        .insert("Cramer".into(), VocabularyEntry { heard_as });
    state.extensions_off.insert("own:off".into());
    let package =
        extension::InstalledExtension::without_files(&extension::Package::new("{}", "code"));
    state.extensions.insert("own:off".into(), package);
    let package =
        extension::InstalledExtension::without_files(&extension::Package::new("{}", "agent"));
    state.extensions.insert("own:agent".into(), package);
    state.agents_wanted.insert("own:agent".into());
    state.extensions_gone.insert("own:gone".into(), stamp);
    let own = DeviceId::made_at(1);
    let mut but_one = DeviceScope::EVERY;
    but_one.turn_device(own, false, |_| TagMatch::No);
    state.runs_on.insert("own:off".into(), but_one);
    let destination = Destination {
        installation: None,
        label: "shop".into(),
        value: json!({"project": "1"}),
        dsn: "https://a@o1.ingest.acme.dev/1".into(),
        since_ms: 5,
        signed_in_ms: 0,
    };
    let sends = "own:off".parse().unwrap();
    state.destinations.insert(sends, destination);
    state
        .pages_pinned
        .insert("own:agent".parse().unwrap(), false);
    state.named_pages_pinned.insert(
        "own:agent".parse().unwrap(),
        [("traces".parse().unwrap(), true)].into(),
    );
    let options = ["auto_fix".to_owned()].into();
    state
        .options_on
        .insert("own:agent".parse().unwrap(), options);
    state.profile_env.insert(
        profile_id,
        [("ACME_WINDOW".to_owned(), "400000".to_owned())].into(),
    );
    state.prompt_projects.insert(
        "own:agent".parse().unwrap(),
        PromptProjects {
            installation: Some("1-0".into()),
            account_since_ms: Some(5),
            sources: [("org/api".to_owned(), ProjectId::made_at(1))].into(),
        },
    );
    state.diagnostics.share = Some(true);
    state.no_updates = true;
    state.no_basic_telemetry = true;
    state.advanced.archived_days = None;
    state.habitat = HabitatKind::Sandbox;
    state.share_connectors();
}

#[test]
fn each_is_a_row_and_what_goes_back_to_the_usual_has_none() {
    let mut kept = Kept::new();
    kept.save(some_of_each);
    let rows = [
        "a device",
        "a project",
        "a connector",
        "a profile",
        "skills",
        "a repository of extensions",
        "a word",
        "an extension",
        "one that's gone",
        "one that's an agent",
        "which agents are wanted",
        "where one runs",
        "where it sends threads",
        "that one's page isn't pinned",
        "which of one's named pages are pinned",
        "which of one's options are on",
        "a profile's environment variables",
        "which project a prompt source uses",
        "diagnostics",
        "updates",
        "basic telemetry",
        "advanced",
        "the habitat",
    ];
    assert_eq!(kept.count("settings"), rows.len() as i64);
    assert_eq!(kept.row("updates"), json!({"off": true}));
    let nowhere = kept.row("extension_runs_on");
    assert_eq!(nowhere["devices"], json!([]), "for an older gateway");
    assert_eq!(kept.row("destination")["label"], json!("shop"));
    let project = kept.row("project");
    assert_eq!(project.get(WORKED_OUT), None);
    let shown = &kept.settings.state().projects;
    assert_eq!(shown.values().next().unwrap().connectors.len(), 1);

    kept.save(|state| {
        let install = state.install;
        *state = State::default();
        state.install = install;
    });
    assert_eq!((kept.count("settings"), kept.count("gone")), (0, 4));
}

#[test]
fn only_what_changed_is_written() {
    let mut kept = Kept::new();
    kept.save(some_of_each);
    let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON settings WHEN NEW.kind != 'project'
                  BEGIN SELECT RAISE(ABORT, 'nothing else changed'); END";
    kept.db.execute_batch(refuse).unwrap();
    kept.save(|state| {
        let mut projects = state.projects.values_mut();
        projects.next().unwrap().name = "web".into();
    });
    let before = kept.db.total_changes();
    kept.save(|state| state.no_updates = true);
    assert_eq!(kept.db.total_changes(), before);
}

#[test]
fn what_went_cant_come_back() {
    let mut kept = Kept::new();
    let id = DeviceId::made_at(1);
    kept.save(|state| drop(state.devices.insert(id, device())));
    kept.save(|state| drop(state.devices.remove(&id)));
    assert!(kept.settings.is_gone(id));
    let mut staged = StagedSettings::new(&kept.settings);
    let mut adds = |id| {
        staged.edit(|state| {
            state.devices.insert(id, device());
            Ok(())
        })
    };
    let refused = adds(id).unwrap_err();
    assert!(matches!(refused, GatewayError::Removed));
    let other = DeviceId::made_at(1);
    adds(other).unwrap();
    staged
        .edit(|state| {
            state.devices.remove(&other);
            Ok(())
        })
        .unwrap();
    assert!(staged.is_gone(other), "also within one save");
    let back = staged.edit(|state| {
        state.devices.insert(other, device());
        Ok(())
    });
    assert!(back.is_err());
}

#[test]
fn a_row_that_cant_be_read_is_left_alone_with_its_secrets() {
    let mut kept = Kept::new();
    kept.save(some_of_each);
    let (project, connector) = (ProjectId::made_at(2), ConnectorId::made_at(2));
    let profile = ProfileId::made_at(2);
    let rows = [
        ("project", project.to_string()),
        ("connector", connector.to_string()),
        ("profile", profile.to_string()),
        ("something newer", "it".to_owned()),
    ];
    for (kind, id) in &rows {
        let add = "INSERT INTO settings VALUES (?1, ?2, '{\"from\": \"a newer one\"}')";
        kept.db.execute(add, [kind, &**id]).unwrap();
    }
    kept.settings = kept.again();
    let told = serde_json::to_value(kept.settings.state()).unwrap();
    let told: State = serde_json::from_value(told).unwrap();
    assert!(told.has_profile(profile), "it isn't gone");
    let all = kept.count("settings");
    kept.save(|state| {
        state.projects.clear();
        state.no_updates = false;
    });
    assert_eq!(kept.count("settings"), all - 2);
    for (kind, id) in &rows {
        let is_there = "SELECT count(*) FROM settings WHERE kind = ?1 AND id = ?2";
        let count = |row: &rusqlite::Row| row.get::<_, i64>(0);
        let count = kept.db.query_row(is_there, [kind, &**id], count).unwrap();
        assert_eq!(count, 1, "{kind}");
    }
    let staged = StagedSettings::new(&kept.settings);
    let is_named = staged.names_secrets();
    assert!(is_named(&format!("project/{project}/TOKEN")));
    assert!(is_named(&format!("connector/{connector}/KEY")));
    assert!(is_named("codex-key-9999"), "it may be of that profile");
    assert!(!is_named(&format!(
        "project/{}/TOKEN",
        ProjectId::made_at(3)
    )));
}

#[test]
fn a_profile_that_cant_be_read_keeps_the_key_it_names() {
    let names = |json: &str, secret: &str| MayName::read(PROFILE, json).names(secret);
    let chatgpt = r#"{"harness":"codex","account":{"type":"chat_gpt","id":"one","email":null}}"#;
    assert!(names(chatgpt, &chatgpt_name("one")));
    assert!(!names(chatgpt, &chatgpt_name("two")));
    let odd = r#"{"harness":"codex","account":{"type":"a newer one"}}"#;
    for unknown in [odd, "not json"] {
        assert!(names(unknown, "codex-key-4f2a"));
    }
    assert!(!names("{}", "codex-key-4f2a"));
}

#[test]
fn a_key_of_a_kind_only_a_newer_one_knows_stays() {
    let mut settings = Settings::default();
    settings.state.export = Some(Export {
        to: ExportTo::Unknown,
        since_ms: 1,
    });
    let is_named = StagedSettings::new(&settings).names_secrets();
    for newer in ["export/", "gitlab", "later/one", "later-key-4f2a"] {
        assert!(is_named(newer), "{newer}");
    }
    let id = ProfileId::made_at(1);
    let connector = ConnectorId::made_at(1);
    for unused in [
        format!("key/{id}"),
        format!("connector/{connector}/KEY"),
        format!("sign-in/{connector}"),
        key_name(Harness::Codex, "4f2a"),
        chatgpt_name("one"),
    ] {
        assert!(!is_named(&unused), "{unused}");
    }
}
