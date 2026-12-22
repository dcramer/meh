use super::*;
use crate::{
    api::{
        connectors::NewConnector,
        projects::RemoveProject,
        settings::{Change, Grouped, Named},
    },
    shared::{McpServer, setting::Setting},
};
use meh_proto::extension::{ExtensionId, Kept, Package};
use serde_json::{Value, json};

const WEB: &str = "web";
const API: &str = "api";
const CALC: &str = "calc";
const CHATS: &str = "Chats";
const WORK_CHATS: &str = "Chats in Work";
const ALL: [&str; 5] = [WEB, API, CALC, CHATS, WORK_CHATS];

struct All {
    state: State,
}

fn project(name: &str) -> ProjectId {
    let at = ALL.iter().position(|it| *it == name).unwrap();
    format!("{at:026}").parse().unwrap()
}

fn work() -> For {
    For::Group("Work".to_owned())
}

fn only(name: &str) -> For {
    For::Project(project(name))
}

fn within(name: &str) -> Within {
    Within::Project(project(name))
}

fn command() -> McpServer {
    McpServer::Command {
        command: "notes".to_owned(),
        args: vec![],
        secrets: vec![],
    }
}

fn refused(did: Result<(), CantSet>) -> String {
    did.unwrap_err().to_string()
}

impl All {
    fn new() -> Self {
        let mut state = State::default();
        for (name, group) in [
            (WEB, Some("Work")),
            (API, Some("Work")),
            (CALC, None),
            (CHATS, None),
            (WORK_CHATS, Some("Work")),
        ] {
            let its = Project {
                name: name.to_owned(),
                group: group.map(str::to_owned),
                is_for_chats: name.starts_with(CHATS),
                ..Project::default()
            };
            state.projects.insert(project(name), its);
        }
        Self { state }
    }

    fn adds(&mut self, at: u64, name: &str, is_for: For) -> Result<ConnectorId, CantSet> {
        let connector = format!("{at:026}").parse().unwrap();
        let new = NewConnector {
            connector,
            name: name.to_owned(),
            server: command(),
            is_for,
        };
        self.does(&new).map(|()| connector)
    }

    fn does(&mut self, setting: &impl Setting) -> Result<(), CantSet> {
        self.state.show(setting, 1)
    }

    fn turns(&mut self, whose: impl Into<Whose>, within: Within, on: bool) -> Result<(), CantSet> {
        let whose = whose.into();
        self.does(&Change::UsedIn { whose, within, on })
    }

    fn put_in(&mut self, of: Grouped, group: Option<&str>) -> Result<(), CantSet> {
        let group = group.map(str::to_owned);
        self.does(&Change::Group { of, group })
    }

    fn renames(&mut self, connector: ConnectorId, name: &str) -> Result<(), CantSet> {
        let (of, name) = (Named::Connector(connector), name.to_owned());
        self.does(&Change::Name { of, name })
    }

    fn of(&self, name: &str) -> Vec<ConnectorId> {
        let its = &self.state.projects[&project(name)].connectors;
        its.iter().copied().collect()
    }

    fn who_has(&self, connector: ConnectorId) -> Vec<&'static str> {
        let all = ALL.into_iter();
        all.filter(|name| self.of(name).contains(&connector))
            .collect()
    }

    fn differs_in(&self, connector: ConnectorId) -> Vec<ProjectId> {
        self.state.connectors[&connector].used_in.differ().collect()
    }
}

#[test]
fn one_is_everywhere_until_chats_or_all_projects_are_turned_off() {
    let mut all = All::new();
    let mail = all.adds(1, "Mail", For::Every).unwrap();
    assert_eq!(all.who_has(mail), ALL);
    all.turns(mail, Within::Projects, false).unwrap();
    assert_eq!(all.who_has(mail), [CHATS, WORK_CHATS]);
    all.put_in(Grouped::Connector(mail), Some("Work")).unwrap();
    assert_eq!(all.who_has(mail), [WORK_CHATS]);
    all.turns(mail, Within::Chats, false).unwrap();
    assert_eq!(all.who_has(mail), [""; 0]);
    all.turns(mail, Within::Projects, true).unwrap();
    assert_eq!(all.who_has(mail), [WEB, API]);
}

#[test]
fn a_project_that_differs_is_listed_and_new_ones_follow_the_rest() {
    let mut all = All::new();
    let linear = all.adds(1, "Linear", For::Every).unwrap();
    all.turns(linear, within(WEB), false).unwrap();
    assert_eq!(all.who_has(linear), [API, CALC, CHATS, WORK_CHATS]);
    assert_eq!(all.differs_in(linear), [project(WEB)]);

    let calc = all.state.projects.remove(&project(CALC)).unwrap();
    all.state.share_connectors();
    all.state.projects.insert(project(CALC), calc);
    all.state.share_connectors();
    assert!(all.of(CALC).contains(&linear), "a new one has it");

    all.turns(linear, Within::Projects, false).unwrap();
    assert_eq!(all.who_has(linear), [CHATS, WORK_CHATS]);
    assert_eq!(all.differs_in(linear), []);
    all.turns(linear, within(API), true).unwrap();
    assert_eq!(all.differs_in(linear), [project(API)]);
    all.turns(linear, Within::Projects, true).unwrap();
    assert_eq!(
        all.differs_in(linear),
        [project(WEB)],
        "it's off there still"
    );
    all.turns(linear, within(WEB), true).unwrap();
    assert_eq!(all.who_has(linear), ALL);
    assert_eq!(all.differs_in(linear), []);
}

#[test]
fn the_narrowest_of_one_name_is_what_a_project_has() {
    let mut all = All::new();
    let own = all.adds(3, "sentry", only(WEB)).unwrap();
    let everyones = all.adds(1, "Sentry", For::Every).unwrap();
    let works = all.adds(2, "Sentry", work()).unwrap();
    let linear = all.adds(4, "Linear", For::Every).unwrap();
    assert_eq!(all.of(WEB), [own, linear]);
    assert_eq!(all.of(API), [works, linear]);
    assert_eq!(all.of(CALC), [everyones, linear]);
    assert_eq!(all.of(CHATS), [everyones, linear]);
    assert_eq!(all.of(WORK_CHATS), [works, linear]);

    all.renames(own, "Sentry of web").unwrap();
    assert_eq!(all.of(WEB), [works, own, linear]);
    all.turns(works, within(WEB), false).unwrap();
    assert_eq!(all.of(WEB), [everyones, own, linear]);
    all.put_in(Grouped::Project(project(API)), None).unwrap();
    assert_eq!(all.of(API), [everyones, linear]);
}

#[test]
fn two_in_the_same_place_never_have_the_same_name() {
    let mut all = All::new();
    for (at, is_for, whose) in [
        (1, For::Every, "every project"),
        (4, work(), "Work"),
        (7, only(WEB), "web"),
    ] {
        all.adds(at, "Sentry", is_for.clone()).unwrap();
        let why = format!("{whose} already has a connector called ");
        let same = all.adds(at + 1, "sentry", is_for.clone()).map(drop);
        assert_eq!(refused(same), format!("{why}sentry"));
        let other = all.adds(at + 1, "Tracker", is_for).unwrap();
        assert_eq!(
            refused(all.renames(other, "Sentry")),
            format!("{why}Sentry")
        );
        all.renames(other, "tracker").unwrap();
    }
    let elsewhere = all.adds(10, "Sentry", only(API)).unwrap();
    let moved = all.turns(elsewhere, within(WEB), true);
    let why = "web already has a connector called Sentry";
    assert_eq!(refused(moved), why);
    let moved = all.turns(elsewhere, Within::Projects, true);
    let why = "every project already has a connector called Sentry";
    assert_eq!(refused(moved), why);
    let moved = all.turns(elsewhere, Within::Chats, true);
    let why = "every chat already has a connector called Sentry";
    assert_eq!(refused(moved), why);
    assert_eq!(all.who_has(elsewhere), [API]);
}

#[test]
fn two_accounts_can_have_one_name_where_they_never_meet() {
    let mut all = All::new();
    let mine = all.adds(1, "Mail", For::Every).unwrap();
    all.turns(mine, Within::Projects, false).unwrap();
    let shared = all.adds(2, "Mail", only(WEB)).unwrap();
    all.turns(shared, within(API), true).unwrap();
    assert_eq!(all.who_has(mine), [CHATS, WORK_CHATS]);
    assert_eq!(all.who_has(shared), [WEB, API]);
}

#[test]
fn a_project_has_to_be_there_and_in_its_group() {
    let mut all = All::new();
    let linear = all.adds(1, "Linear", work()).unwrap();
    let refuses = |all: &mut All, name: &str| all.turns(linear, within(name), true).unwrap_err();
    let why = CantSet::because("calc isn't in Work");
    assert_eq!(refuses(&mut all, CALC), why);
    assert_eq!(refuses(&mut all, CHATS), CantSet::is_for_chats());
    let web = project(WEB);
    all.does(&RemoveProject { project: web }).unwrap();
    assert_eq!(refuses(&mut all, WEB), CantSet::Gone("project"));
    let gone = all.turns(ConnectorId::made_at(9), Within::Chats, false);
    assert_eq!(gone, Err(CantSet::Gone("connector")));
}

#[test]
fn a_removed_project_takes_along_only_what_was_for_it_alone() {
    let mut all = All::new();
    let own = all.adds(1, "Sentry", only(WEB)).unwrap();
    let both = all.adds(2, "Board", only(WEB)).unwrap();
    all.turns(both, within(API), true).unwrap();
    let shared = all.adds(3, "Linear", For::Every).unwrap();
    all.turns(shared, within(WEB), false).unwrap();
    let nowhere = all.adds(4, "Notes", only(API)).unwrap();
    all.turns(nowhere, within(API), false).unwrap();
    all.does(&RemoveProject {
        project: project(WEB),
    })
    .unwrap();
    let left = all.state.connectors.keys().copied().collect::<Vec<_>>();
    assert_eq!(left, [both, shared, nowhere], "without {own}");
    assert_eq!(all.differs_in(both), [project(API)]);
    let written = serde_json::to_string(&all.state).unwrap();
    assert!(!written.contains(&project(WEB).to_string()), "{written}");
}

fn extension(all: &mut All, id: &str, server: Value) -> ExtensionId {
    let ours = json!({"api": 2, "name": "Acme", "icon": "box"});
    let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
    let mut package = Package::new(manifest.to_string(), "");
    let servers = json!({"mcpServers": server}).to_string();
    package.files.insert("mcp.json".to_owned(), servers.into());
    let kept = Kept::without_files(&package);
    all.state.extensions.insert(id.to_owned(), kept);
    id.parse().unwrap()
}

#[test]
fn an_extensions_tools_follow_the_same_rule_and_the_extension_stays_on() {
    let mut all = All::new();
    let server = json!({"acme": {"type": "http", "url": "https://mcp.acme.dev/mcp"}});
    let id = extension(&mut all, "own:acme", server);
    let has = |all: &All| {
        let names = ALL.into_iter();
        let names = names.filter(|name| all.state.has_tools_of(project(name), "own:acme"));
        names.collect::<Vec<_>>()
    };
    assert_eq!(has(&all), ALL);
    all.turns(id, within(WEB), false).unwrap();
    all.turns(id, Within::Chats, false).unwrap();
    assert_eq!(has(&all), [API, CALC]);
    assert!(all.state.has_on("own:acme"));
    all.turns(id, within(WEB), true).unwrap();
    all.turns(id, Within::Chats, true).unwrap();
    assert!(all.state.extensions_used_in.is_empty(), "that's the usual");

    all.turns(id, within(WEB), false).unwrap();
    all.state.remove_project(project(WEB));
    assert!(all.state.extensions_used_in.is_empty());
    all.turns(id, Within::Projects, false).unwrap();
    all.state.remove_extension("own:acme", 1).unwrap();
    assert!(all.state.extensions_used_in.is_empty());

    let panel = extension(&mut all, "own:panel", json!({}));
    let without_tools = all.turns(panel, Within::Chats, false);
    assert_eq!(without_tools, Err(CantSet::Gone("extension with tools")));
}

#[test]
fn whats_saved_reads_as_it_did_and_an_older_one_reads_what_it_knows() {
    let its = |used_in: UsedIn| {
        let connector = Connector {
            name: "Sentry".to_owned(),
            server: command(),
            used_in,
        };
        let mut written = serde_json::to_value(&connector).unwrap();
        let read = serde_json::from_value::<Connector>(written.clone()).unwrap();
        assert_eq!(read, connector);
        let written = written.as_object_mut().unwrap();
        written.retain(|name, _| !["name", "server"].contains(&name.as_str()));
        json!(written)
    };
    let (web, api) = (project(WEB), project(API));
    assert_eq!(its(UsedIn::default()), json!({"group": null}));
    assert_eq!(its(work().into()), json!({"group": "Work"}));
    let for_web = json!({"group": null, "project": web});
    assert_eq!(its(only(WEB).into()), for_web);

    let mut mail = UsedIn::default();
    mail.turn(Within::Projects, false);
    assert_eq!(its(mail.clone()), json!({"group": null, "projects": false}));
    mail.turn(within(WEB), true);
    let own = json!({"group": null, "projects": false, "own": {web.to_string(): true}});
    assert_eq!(its(mail.clone()), own);
    mail.turn(Within::Chats, false);
    assert_eq!(its(mail.clone()), for_web);
    mail.turn(within(API), true);
    let own = json!({web.to_string(): true, api.to_string(): true});
    let both = json!({"group": null, "chats": false, "projects": false, "own": own});
    assert_eq!(its(mail), both);
}
