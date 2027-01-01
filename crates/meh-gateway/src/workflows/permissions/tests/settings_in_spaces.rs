use super::{skills_add::Library, *};
use crate::{
    components::spaces::tests::{keep_space, owned_by},
    test_harness::acme,
    workflows::settings_areas,
};
use meh_link::{
    api::SpaceSummary,
    shared::{Connector, LegacyScope, McpServer, Project, ProjectScope},
};
use meh_proto::{
    extension::InstalledExtension,
    id::{ConnectorId, SpaceId},
    thread::ThreadTarget,
};

struct SpaceOffice {
    library: Library,
    projects: [ProjectId; 3],
    space: SpaceId,
    thread: ThreadId,
}

fn service(name: &str, used_in: impl Into<ProjectScope>) -> Connector {
    Connector {
        name: name.to_owned(),
        server: McpServer::Http {
            url: format!("https://{}.example/mcp", name.to_lowercase()),
            secrets: BTreeMap::new(),
            sign_in: false,
        },
        used_in: used_in.into(),
    }
}

impl SpaceOffice {
    async fn new() -> Self {
        let library = Library::with(&["ship"]).await;
        let projects = [1, 2, 3].map(ProjectId::made_at);
        library.office.edits(|state| {
            let named = [("web", "Work"), ("api", "Work"), ("calc", "Home")];
            for (id, (name, group)) in projects.into_iter().zip(named) {
                let its = Project {
                    name: name.to_owned(),
                    group: Some(group.to_owned()),
                    remote: Some(format!("git@github.com:acme/{name}.git")),
                    ..Project::default()
                };
                state.projects.insert(id, its);
            }
        });
        let its = Self {
            library,
            projects,
            space: SpaceId::made_at(1),
            thread: ThreadId::made_at(10),
        };
        its.links(&[]);
        let office = &its.library.office;
        let report = Report::Thread {
            thread: its.thread,
            target: ThreadTarget::Space(its.space),
            summary: Box::new(super::its()),
        };
        office.worker.reports(&office.gateway, report);
        its
    }

    fn links(&self, linked: &[ProjectId]) {
        let office = &self.library.office;
        let space = SpaceSummary {
            thread_id: self.thread,
            group: Some("Work".to_owned()),
            linked_projects: linked.iter().copied().collect(),
            ..owned_by(office.worker.id)
        };
        keep_space(&office.gateway, self.space, &space);
    }

    fn reads(&self, about: &str) -> Value {
        let gateway = &self.library.office.gateway;
        let read = gateway.with(|core| settings_areas::read(&core.view(), self.thread, about));
        let said: Value = serde_json::from_str(&read.unwrap()).unwrap();
        assert_eq!(said["changes"], json!([]), "a space can't change {about}");
        assert!(said["note"].as_str().unwrap().contains("A space can't"));
        said
    }

    fn listed(&self, about: &str, name: &str) -> Option<Value> {
        let said = self.reads(about);
        let mut all = said[about].as_array().unwrap().iter();
        let its = all.find(|its| its["name"] == name && its["state"] != "offered");
        its.cloned()
    }

    fn used_in(&self, about: &str, name: &str) -> Value {
        self.listed(about, name).unwrap()["used_in"].clone()
    }
}

fn used_in(whole_group: bool, on: &[&str], off: &[&str]) -> Value {
    json!({
        "whole_group": whole_group,
        "linked_projects_on": on,
        "linked_projects_off": off,
    })
}

const WEB: &str = "web (acme/web)";
const API: &str = "api (acme/api)";

#[tokio::test]
async fn a_space_reads_which_of_its_linked_projects_have_each_connector() {
    let office = SpaceOffice::new().await;
    let [web, api, calc] = office.projects;
    office.library.office.edits(|state| {
        let mut almost = ProjectScope::from(LegacyScope::Group("Work".to_owned()));
        almost.turn_project(web, &state.projects[&web], false);
        let all = [
            service("Mail", almost),
            service("Tracker", LegacyScope::Project(web)),
            service("Private", LegacyScope::Project(calc)),
            service("Files", LegacyScope::Project(web)),
            service("Files", LegacyScope::Project(api)),
            Connector {
                server: McpServer::Command {
                    command: "node".to_owned(),
                    args: vec!["tools.mjs".to_owned()],
                    secrets: vec![],
                },
                ..service("Local", LegacyScope::Project(api))
            },
        ];
        for (at, connector) in (1..).zip(all) {
            state.connectors.insert(ConnectorId::made_at(at), connector);
        }
    });
    assert_eq!(
        office.used_in("connectors", "Mail"),
        used_in(true, &[], &[])
    );
    for name in ["Tracker", "Private", "Files", "Local"] {
        assert_eq!(office.listed("connectors", name), None, "{name}");
    }

    office.links(&[web]);
    let tracker = office.used_in("connectors", "Tracker");
    assert_eq!(tracker, used_in(false, &[WEB], &[]));
    assert_eq!(
        office.used_in("connectors", "Mail"),
        used_in(true, &[], &[WEB])
    );

    office.links(&[web, api, calc]);
    let tracker = office.used_in("connectors", "Tracker");
    assert_eq!(tracker, used_in(false, &[WEB], &[API]));
    assert_eq!(
        office.used_in("connectors", "Mail"),
        used_in(true, &[API], &[WEB])
    );
    assert_eq!(office.listed("connectors", "Private"), None);
    for (name, why) in [("Files", "different ones"), ("Local", "runs on a device")] {
        let its = office.listed("connectors", name).unwrap();
        let state = its["state"].as_str().unwrap();
        assert!(state.starts_with("not in this space"), "{state}");
        assert!(state.contains(why), "{state}");
    }
}

#[tokio::test]
async fn a_group_connector_isnt_off_where_a_project_has_its_own_of_that_name() {
    let office = SpaceOffice::new().await;
    let [web, ..] = office.projects;
    office.library.office.edits(|state| {
        let whole_group = service("Tracker", LegacyScope::Group("Work".to_owned()));
        let own = service("Tracker", LegacyScope::Project(web));
        for (at, connector) in (1..).zip([whole_group, own]) {
            state.connectors.insert(ConnectorId::made_at(at), connector);
        }
    });
    office.links(&[web]);
    let said = office.reads("connectors");
    let all = said["connectors"].as_array().unwrap().iter();
    let trackers = all.filter(|its| its["name"] == "Tracker");
    let coverage: Vec<_> = trackers.map(|its| its["used_in"].clone()).collect();
    assert_eq!(coverage.len(), 2);
    assert!(coverage.contains(&used_in(true, &[WEB], &[])));
    assert!(coverage.contains(&used_in(false, &[WEB], &[])));
}

#[tokio::test]
async fn a_space_reads_which_of_its_linked_projects_have_each_extension() {
    let office = SpaceOffice::new().await;
    let [web, api, _] = office.projects;
    let only_web = LegacyScope::Project(web);
    let id = "own:acme";
    office.library.office.edits(|state| {
        let mut package = acme::package(|ours| *ours = json!({"api": 11, "name": "Acme"}));
        let server = json!({"type": "http", "url": "https://acme.dev/mcp"});
        let servers = json!({"mcpServers": {"acme": server}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        let kept = InstalledExtension::without_files(&package);
        state.extensions.insert(id.to_owned(), kept);
        let scope = ProjectScope::from(only_web.clone());
        state.extensions_used_in.insert(id.to_owned(), scope);
    });
    let unused = office.listed("extensions", "acme").unwrap();
    let state = unused["state"].as_str().unwrap();
    assert!(state.contains("isn't used in this space"), "{state}");
    assert_eq!(unused["used_in"], used_in(false, &[], &[]));
    office.links(&[web]);
    let one = office.used_in("extensions", "acme");
    assert_eq!(one, used_in(false, &[WEB], &[]));
    office.links(&[web, api]);
    let both = office.used_in("extensions", "acme");
    assert_eq!(both, used_in(false, &[WEB], &[API]));
}

#[tokio::test]
async fn a_space_reads_its_skills_and_still_cant_change_settings() {
    let office = SpaceOffice::new().await;
    let [web, api, _] = office.projects;
    office.library.turns_on("ship").await;
    for (linked, on) in [
        (&[][..], &[][..]),
        (&[web], &[WEB]),
        (&[web, api], &[API, WEB]),
    ] {
        office.links(linked);
        let ship = office.listed("skills", "ship").unwrap();
        assert_eq!(ship["state"], "on");
        assert_eq!(ship["used_in"], used_in(true, on, &[]));
    }
    for change in ["extension_install", "connector_add", "skills_add"] {
        let asked = office.library.office.asks_for(
            change,
            office.thread,
            change,
            json!({"name": "linear"}),
        );
        let refused = asked.await.unwrap_err();
        assert!(refused.contains("isn't in a project"), "{refused}");
    }
}
