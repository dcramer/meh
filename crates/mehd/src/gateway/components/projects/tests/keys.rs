use super::{
    super::keys::{remove_project_key, set_by_name, set_project_key},
    *,
};
use crate::gateway::{
    base::secrets::SecretId,
    bench::{allow, at_once},
};
use meh_link::{
    api::{
        Hidden,
        projects::{RemoveProjectKey, SetProjectKey},
    },
    shared::McpServer,
};
use std::sync::LazyLock;

static ITS: LazyLock<ProjectId> = LazyLock::new(|| ProjectId::made_at(1));

const HUSH: &str = "hush-4f2a";

fn command(secrets: &[&str]) -> McpServer {
    McpServer::Command {
        command: "docs".into(),
        args: vec![],
        secrets: secrets.iter().map(|&name| name.to_owned()).collect(),
    }
}

fn its_key(name: &str) -> SecretId {
    SecretId::Project {
        project: *ITS,
        name: name.into(),
    }
}

impl Office {
    fn with(server: McpServer) -> Self {
        let office = Self::new();
        let project = Project {
            servers: [("docs".to_owned(), server)].into(),
            ..at(None, None)
        };
        office.has(*ITS, project);
        office
    }

    fn sets(&self, server: &str, name: &str, value: &str) -> Result<()> {
        let asked = SetProjectKey {
            project: *ITS,
            server: server.into(),
            name: name.into(),
            value: Hidden(value.into()),
        };
        at_once(set_project_key(
            self.gateway().clone(),
            self.caller(),
            asked,
        ))
    }

    fn removes(&self, name: &str) -> Result<()> {
        let asked = RemoveProjectKey {
            project: *ITS,
            server: "docs".into(),
            name: name.into(),
        };
        at_once(remove_project_key(
            self.gateway().clone(),
            self.caller(),
            asked,
        ))
    }

    fn sets_as_before(&self, value: &str) -> Result<()> {
        let project = *ITS;
        let (name, value) = ("TOKEN".to_owned(), value.to_owned());
        set_by_name(self.gateway(), &self.caller(), project, name, value)
    }

    fn server(&self) -> McpServer {
        self.projects()[&ITS].servers["docs"].clone()
    }
}

#[test]
fn a_key_its_server_doesnt_have_yet_is_added_with_the_server_or_not_at_all() {
    let office = Office::with(command(&["KEY"]));
    let refused = office
        .bench
        .refused_at_each_write(|| office.sets("docs", "TEAM", HUSH));
    assert!(refused >= 3, "{refused}: its server, the key, the log");
    assert_eq!(office.server(), command(&["KEY", "TEAM"]));
    assert_eq!(office.bench.holds(&its_key("TEAM")).as_deref(), Some(HUSH));
    assert_eq!(office.bench.audited(), ["set TEAM for api"]);
    office.sets("docs", "TEAM", " new ").unwrap();
    assert_eq!(office.bench.holds(&its_key("TEAM")).as_deref(), Some("new"));

    for (server, name, value) in [
        ("docs", "NO WAY", "x"),
        ("docs", "", "x"),
        ("docs", "KEY", " \n"),
        ("board", "KEY", "x"),
    ] {
        let before = office.bench.everything();
        office.sets(server, name, value).unwrap_err();
        assert_eq!(office.bench.everything(), before, "{server} {name:?}");
    }
}

#[test]
fn a_removed_key_goes_and_its_server_still_wants_it() {
    let office = Office::with(command(&["KEY"]));
    office.sets("docs", "KEY", HUSH).unwrap();
    office.removes("OTHER").unwrap_err();
    let refused = office.bench.refused_at_each_write(|| office.removes("KEY"));
    assert!(refused >= 1);
    assert_eq!(office.bench.holds(&its_key("KEY")), None);
    assert_eq!(office.server(), command(&["KEY"]));
}

#[test]
fn a_removed_projects_keys_go_with_it() {
    let office = Office::with(command(&["KEY"]));
    office.sets("docs", "KEY", HUSH).unwrap();
    let project = *ITS;
    let gone = |state: &mut Settings| drop(state.projects.remove(&project));
    office.bench.edits(gone).unwrap();
    assert_eq!(office.bench.holds(&its_key("KEY")), None);
    office.sets("docs", "KEY", HUSH).unwrap_err();
}

#[test]
fn an_older_apps_key_is_kept_or_refused_and_goes_when_its_empty() {
    let office = Office::with(command(&["TOKEN"]));
    office.sets_as_before("old").unwrap();
    let database = office.bench.refuse("INSERT ON secrets");
    office.sets_as_before("new").unwrap_err();
    allow(&database);
    office
        .bench
        .edits(|state| {
            let its = state.projects.get_mut(&*ITS).unwrap();
            its.name = "web".into();
        })
        .unwrap();
    assert_eq!(
        office.bench.holds(&its_key("TOKEN")).as_deref(),
        Some("old")
    );
    office.sets_as_before("").unwrap();
    assert_eq!(office.bench.holds(&its_key("TOKEN")), None);
    let said = ["set TOKEN for api", "set TOKEN for web"];
    assert_eq!(office.bench.audited(), said, "only what happened is told");
}
