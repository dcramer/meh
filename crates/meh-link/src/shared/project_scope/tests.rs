use super::*;
use crate::{
    api::{
        connectors::NewConnector,
        projects::RemoveProject,
        settings::{Change, Grouped, Named},
    },
    shared::{ChatRoom, McpServer, SpaceRef, setting::Setting},
};
use Which::{Chats, Group, In, Projects};
use meh_proto::{
    extension::{ExtensionId, InstalledExtension, Package},
    id::ChatId,
};
use serde_json::{Value, json};

const WEB: &str = "web";
const API: &str = "api";
const CALC: &str = "calc";
const CHATS: &str = "Chats";
const WORK_CHATS: &str = "Chats in Work";
const ALL: [&str; 5] = [WEB, API, CALC, CHATS, WORK_CHATS];

#[derive(Clone, Copy)]
enum Which {
    Chats,
    Projects,
    Group(&'static str),
    In(&'static str),
}

struct All {
    state: State,
}

fn project(name: &str) -> ProjectId {
    let at = ALL.iter().position(|it| *it == name).unwrap();
    format!("{at:026}").parse().unwrap()
}

fn chat(name: &str) -> ChatId {
    ChatId::from_project(project(name))
}

fn target(name: &str) -> ThreadTarget {
    match name.starts_with(CHATS) {
        true => chat(name).into(),
        false => project(name).into(),
    }
}

fn work() -> LegacyScope {
    LegacyScope::Group("Work".to_owned())
}

fn only(name: &str) -> LegacyScope {
    LegacyScope::Project(project(name))
}

fn turns(which: Which, on: bool) -> impl FnOnce(&mut ProjectScope, &State) {
    move |its, state| match which {
        Chats => its.turn_chats(on),
        Projects => {
            let chats = its.chats;
            its.turn_every(on);
            its.turn_chats(chats);
        }
        Group(group) => its.turn_group(group, on),
        In(name) => {
            let id = project(name);
            its.turn_project(id, &state.projects[&id], on);
        }
    }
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
        for (name, group) in [(WEB, Some("Work")), (API, Some("Work")), (CALC, None)] {
            let its = Project {
                name: name.to_owned(),
                group: group.map(str::to_owned),
                ..Project::default()
            };
            state.projects.insert(project(name), its);
        }
        for (name, group) in [(CHATS, None), (WORK_CHATS, Some("Work"))] {
            let its = ChatRoom {
                group: group.map(str::to_owned),
                ..ChatRoom::default()
            };
            assert_eq!(its.name(), name);
            state.chats.insert(chat(name), its);
        }
        Self { state }
    }

    fn adds(&mut self, at: u64, name: &str, is_for: LegacyScope) -> Result<ConnectorId, CantSet> {
        let connector = format!("{at:026}").parse().unwrap();
        let new = NewConnector {
            connector,
            name: name.to_owned(),
            server: command(),
            used_in: is_for.into(),
        };
        self.does(&new).map(|()| connector)
    }

    fn does(&mut self, setting: &impl Setting) -> Result<(), CantSet> {
        self.state.show(setting, 1)
    }

    fn turns(
        &mut self,
        whose: impl Into<ToolOwner>,
        which: Which,
        on: bool,
    ) -> Result<(), CantSet> {
        let whose = whose.into();
        let from = self.state.used_in(whose).cloned().unwrap_or_default();
        let mut used_in = from.clone();
        turns(which, on)(&mut used_in, &self.state);
        self.does(&Change::UseIn {
            whose,
            from,
            used_in,
        })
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
        let its = self.state.connectors_for(target(name));
        its.into_iter().collect()
    }

    fn who_has(&self, connector: ConnectorId) -> Vec<&'static str> {
        let all = ALL.into_iter();
        all.filter(|name| self.of(name).contains(&connector))
            .collect()
    }

    fn differs_in(&self, connector: ConnectorId) -> Vec<ProjectId> {
        let used_in = &self.state.connectors[&connector].used_in;
        let all = self.state.projects.iter();
        let differ = all.filter(|(id, its)| used_in.differs_in(**id, its));
        differ.map(|(id, _)| *id).collect()
    }
}

#[test]
fn one_is_everywhere_until_chats_or_all_projects_are_turned_off() {
    let mut all = All::new();
    let mail = all.adds(1, "Mail", LegacyScope::Every).unwrap();
    assert_eq!(all.who_has(mail), ALL);
    all.turns(mail, Projects, false).unwrap();
    assert_eq!(all.who_has(mail), [CHATS, WORK_CHATS]);
    all.turns(mail, Group("Work"), true).unwrap();
    assert_eq!(all.who_has(mail), [WEB, API, CHATS, WORK_CHATS]);
    all.turns(mail, Chats, false).unwrap();
    assert_eq!(all.who_has(mail), [WEB, API, WORK_CHATS]);
    all.turns(mail, Group("Work"), false).unwrap();
    assert_eq!(all.who_has(mail), [""; 0]);
}

#[test]
fn a_project_that_differs_is_listed_and_new_ones_follow_the_rest() {
    let mut all = All::new();
    let linear = all.adds(1, "Linear", LegacyScope::Every).unwrap();
    all.turns(linear, In(WEB), false).unwrap();
    assert_eq!(all.who_has(linear), [API, CALC, CHATS, WORK_CHATS]);
    assert_eq!(all.differs_in(linear), [project(WEB)]);

    let calc = all.state.projects.remove(&project(CALC)).unwrap();
    all.state.share_connectors();
    all.state.projects.insert(project(CALC), calc);
    all.state.share_connectors();
    assert!(all.of(CALC).contains(&linear), "a new one has it");

    all.turns(linear, Projects, false).unwrap();
    assert_eq!(all.who_has(linear), [CHATS, WORK_CHATS]);
    assert_eq!(all.differs_in(linear), []);
    all.turns(linear, In(API), true).unwrap();
    assert_eq!(all.differs_in(linear), [project(API)]);
    all.turns(linear, Projects, true).unwrap();
    assert_eq!(
        all.differs_in(linear),
        [project(WEB)],
        "it's off there still"
    );
    all.turns(linear, In(WEB), true).unwrap();
    assert_eq!(all.who_has(linear), ALL);
    assert_eq!(all.differs_in(linear), []);
}

#[test]
fn the_narrowest_of_one_name_is_what_a_project_has() {
    let mut all = All::new();
    let own = all.adds(3, "sentry", only(WEB)).unwrap();
    let everyones = all.adds(1, "Sentry", LegacyScope::Every).unwrap();
    let works = all.adds(2, "Sentry", work()).unwrap();
    let linear = all.adds(4, "Linear", LegacyScope::Every).unwrap();
    assert_eq!(all.of(WEB), [own, linear]);
    assert_eq!(all.of(API), [works, linear]);
    assert_eq!(all.of(CALC), [everyones, linear]);
    assert_eq!(all.of(CHATS), [everyones, linear]);
    assert_eq!(all.of(WORK_CHATS), [works, linear]);

    all.renames(own, "Sentry of web").unwrap();
    assert_eq!(all.of(WEB), [works, own, linear]);
    all.turns(works, In(WEB), false).unwrap();
    assert_eq!(all.of(WEB), [everyones, own, linear]);
    all.put_in(Grouped::Project(project(API)), None).unwrap();
    assert_eq!(all.of(API), [everyones, linear]);
}

#[test]
fn two_in_the_same_place_never_have_the_same_name() {
    let mut all = All::new();
    for (at, is_for, whose) in [
        (1, LegacyScope::Every, "every project"),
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
    let moved = all.turns(elsewhere, In(WEB), true);
    let why = "web already has a connector called Sentry";
    assert_eq!(refused(moved), why);
    let moved = all.turns(elsewhere, Projects, true);
    let why = "every project already has a connector called Sentry";
    assert_eq!(refused(moved), why);
    let moved = all.turns(elsewhere, Chats, true);
    let why = "every chat already has a connector called Sentry";
    assert_eq!(refused(moved), why);
    assert_eq!(all.who_has(elsewhere), [API]);
}

#[test]
fn two_accounts_can_have_one_name_where_they_never_meet() {
    let mut all = All::new();
    let mine = all.adds(1, "Mail", LegacyScope::Every).unwrap();
    all.turns(mine, Projects, false).unwrap();
    let shared = all.adds(2, "Mail", only(WEB)).unwrap();
    all.turns(shared, In(API), true).unwrap();
    assert_eq!(all.who_has(mine), [CHATS, WORK_CHATS]);
    assert_eq!(all.who_has(shared), [WEB, API]);
}

#[test]
fn a_project_has_to_be_there_and_a_choice_undoes_nobodys() {
    let mut all = All::new();
    let linear = all.adds(1, "Linear", work()).unwrap();
    let whose = linear.into();
    let here = |name: &str, on| Change::UseInProject {
        whose,
        project: project(name),
        on,
    };
    all.does(&here(CALC, true)).unwrap();
    assert_eq!(all.who_has(linear), [WEB, API, CALC, WORK_CHATS]);
    assert_eq!(all.does(&here(CHATS, true)), Err(CantSet::is_for_chats()));

    let from = all.state.used_in(whose).unwrap().clone();
    let mut used_in = from.clone();
    used_in.turn_chats(true);
    let with_chats = Change::UseIn {
        whose,
        from,
        used_in,
    };
    all.does(&with_chats).unwrap();
    all.does(&with_chats).unwrap();
    all.does(&here(WEB, false)).unwrap();
    let why = "where it's used was just changed";
    assert_eq!(refused(all.does(&with_chats)), why);

    let web = project(WEB);
    all.does(&RemoveProject { project: web }).unwrap();
    assert_eq!(all.does(&here(WEB, true)), Err(CantSet::Gone("project")));
    let gone = all.adds(2, "Board", only(WEB));
    assert_eq!(gone, Err(CantSet::Gone("project")));
    let gone = all.turns(ConnectorId::made_at(9), Chats, false);
    assert_eq!(gone, Err(CantSet::Gone("connector")));
}

#[test]
fn a_project_that_moves_keeps_only_what_was_said_of_it_everywhere() {
    let mut all = All::new();
    let work_only = json!({"group": "Work", "chats": false, "projects": false, "own": {project(WEB).to_string(): true}});
    let its = all.adds(1, "Board", work()).unwrap();
    let used_in = serde_json::from_value(work_only).unwrap();
    all.state.connectors.get_mut(&its).unwrap().used_in = used_in;
    all.state.share_connectors();
    assert_eq!(all.who_has(its), [WEB]);
    let web = Grouped::Project(project(WEB));
    all.put_in(web.clone(), None).unwrap();
    assert_eq!(all.who_has(its), [""; 0], "it was picked in Work");
    all.put_in(web, Some("Work")).unwrap();
    assert_eq!(all.who_has(its), [WEB]);

    let everywhere = all.adds(2, "Mail", LegacyScope::Every).unwrap();
    all.turns(everywhere, In(WEB), false).unwrap();
    for group in [None, Some("Home"), Some("Work")] {
        all.put_in(Grouped::Project(project(WEB)), group).unwrap();
        assert!(!all.who_has(everywhere).contains(&WEB), "{group:?}");
    }
}

#[test]
fn whats_off_stays_off_whatever_is_turned_off_and_on_around_it() {
    let mut all = All::new();
    let mail = all.adds(1, "Mail", LegacyScope::Every).unwrap();
    all.turns(mail, In(CALC), false).unwrap();
    all.turns(mail, Group("Work"), false).unwrap();
    assert_eq!(all.who_has(mail), [CHATS]);
    all.turns(mail, Projects, false).unwrap();
    all.turns(mail, Projects, true).unwrap();
    assert_eq!(all.who_has(mail), [CHATS]);
    all.turns(mail, Group("Work"), true).unwrap();
    all.turns(mail, In(WEB), false).unwrap();
    all.turns(mail, Projects, false).unwrap();
    all.turns(mail, Group("Work"), true).unwrap();
    assert_eq!(all.who_has(mail), [API, CHATS, WORK_CHATS]);
    all.turns(mail, Projects, true).unwrap();
    assert_eq!(all.who_has(mail), [API, CHATS, WORK_CHATS]);
}

#[test]
fn a_project_thats_off_stays_off_wherever_it_moves() {
    let mut all = All::new();
    let mail = all.adds(1, "Mail", work()).unwrap();
    all.put_in(Grouped::Project(project(CALC)), Some("Home"))
        .unwrap();
    all.turns(mail, Group("Home"), true).unwrap();
    all.turns(mail, In(WEB), false).unwrap();
    let from_before = json!({"group": "Work", "own": {project(WEB).to_string(): false}});
    let mut both: ProjectScope = serde_json::from_value(from_before).unwrap();
    for group in [Some("Home"), None, Some("Work")] {
        all.put_in(Grouped::Project(project(WEB)), group).unwrap();
        assert!(!all.who_has(mail).contains(&WEB), "{group:?}");
    }
    let web = &all.state.projects[&project(WEB)];
    both.turn_group("Home", true);
    let home = Project {
        group: Some("Home".to_owned()),
        ..web.clone()
    };
    assert!(!both.includes(project(WEB), &home), "said before it moved");
}

#[test]
fn chats_that_are_off_stay_off() {
    let state = All::new().state;
    let mut its = ProjectScope::default();
    let mut turn = |which, on| {
        turns(which, on)(&mut its, &state);
        its.clone()
    };
    let read = |its: ProjectScope| -> ProjectScope {
        serde_json::from_value(serde_json::to_value(its).unwrap()).unwrap()
    };
    let before = turn(Chats, false);
    let mut off = before.clone();
    off.turn_every(false);
    let mut again = read(off);
    again.turn_every(true);
    assert_eq!(again, before);
    turn(Group("Work"), false);
    let its = turn(Chats, true);
    assert!(its.chats && !its.has_chats_in(Some(&"Work".to_owned())));

    let work = "Work".to_owned();
    let mut but_chats = before;
    but_chats.turn_every(false);
    but_chats.turn_group(&work, true);
    assert_eq!(but_chats.words(&state), "Projects in Work");
    let mut without = ProjectScope::from(only(WEB));
    without.turn_group(&work, true);
    without.turn_chats_in(&work, false);
    for mut its in [but_chats, without] {
        its.turn_every(true);
        assert!(its.has_projects_in(Some(&work)) && !its.has_chats_in(Some(&work)));
    }

    let mut picked = ProjectScope::from(only(WEB));
    picked.turn_every(true);
    assert_eq!(picked, ProjectScope::default(), "nobody turned chats off");
}

#[test]
fn whats_said_of_it_leaves_nothing_out() {
    let state = All::new().state;
    let says = |turned: &[(Which, bool)]| {
        let mut its = ProjectScope::default();
        for (which, on) in turned {
            turns(*which, *on)(&mut its, &state);
        }
        its.words(&state)
    };
    let but_work = (Group("Work"), false);
    let all = "Chats and all projects";
    assert_eq!(says(&[but_work]), format!("{all}, not Work"));
    let with_web = says(&[but_work, (In(WEB), true)]);
    assert_eq!(with_web, format!("{all}, not Work, but {WEB}"));
}

#[test]
fn another_of_the_same_is_offered_where_there_is_none() {
    let state = All::new().state;
    let of = |turned: &[(Which, bool)]| {
        let mut its = ProjectScope::from(only(WEB));
        its.turn_every(false);
        turns(In(WEB), false)(&mut its, &state);
        for (which, on) in turned {
            turns(*which, *on)(&mut its, &state);
        }
        its
    };
    let every = ProjectScope::default();
    let but_work = {
        let mut its = every.clone();
        turns(Group("Work"), false)(&mut its, &state);
        its
    };
    let (chats, projects) = (
        of(&[(Chats, true)]),
        of(&[(Projects, true), (Chats, false)]),
    );
    let two = of(&[(In(WEB), true), (In(API), true)]);
    let (one, other) = (of(&[(In(API), true)]), of(&[(In(CALC), true)]));
    for (yours, whom) in [
        (&every, &chats),
        (&every, &every),
        (&chats, &every),
        (&two, &one),
        (&of(&[]), &every),
    ] {
        assert!(yours.was_added_for(whom), "{yours:?} {whom:?}");
    }
    let but_web = {
        let mut its = but_work.clone();
        turns(In(WEB), true)(&mut its, &state);
        its
    };
    assert!(but_web.was_added_for(&only(WEB).into()));
    for (yours, whom) in [
        (&projects, &chats),
        (&two, &other),
        (&every, &one),
        (&every, &work().into()),
        (&but_work, &work().into()),
    ] {
        assert!(!yours.was_added_for(whom), "{yours:?} {whom:?}");
    }
}

#[test]
fn a_project_lists_what_it_has_and_what_was_turned_off_in_it() {
    let state = All::new().state;
    let could = |turned: &[(Which, bool)], name| {
        let mut its = ProjectScope::default();
        for (which, on) in turned {
            turns(*which, *on)(&mut its, &state);
        }
        let id = project(name);
        its.could_be_on_in(id, &state.projects[&id])
    };
    let work_and_calc = [
        (Projects, false),
        (Chats, false),
        (Group("Work"), true),
        (In(CALC), true),
    ];
    assert!(could(&work_and_calc, CALC) && could(&work_and_calc, WEB));
    assert!(!could(&work_and_calc[..3], CALC));
    assert!(!could(&[(Group("Work"), false)], WEB));
    assert!(could(&[(In(WEB), false)], WEB));
    let not_work = [
        (Group("Work"), false),
        (Projects, false),
        (Chats, false),
        (In(CALC), true),
    ];
    assert!(!could(
        &[not_work.as_slice(), &[(Group("Home"), true)]].concat(),
        WEB
    ));
}

#[test]
fn an_older_device_hears_what_it_can_read_and_never_more() {
    let mut all = All::new();
    let server = json!({"acme": {"type": "http", "url": "https://mcp.acme.dev/mcp"}});
    let id = extension(&mut all, "own:acme", server);
    all.turns(id, Group("Work"), false).unwrap();
    let its = |state: &State| state.extensions_used_in["own:acme"].clone();
    let written = serde_json::to_value(its(&all.state)).unwrap();
    let mut unread = written.clone();
    unread.as_object_mut().unwrap().remove("mixed").unwrap();
    let unread: ProjectScope = serde_json::from_value(unread).unwrap();
    assert!(unread.is_nowhere(), "{written}");
    let mut state = all.state.clone();
    state.spell_out_where_its_used();
    let read = serde_json::to_value(its(&state)).unwrap();
    assert!(read.get("mixed").is_none(), "{read}");
    let has = |name| state.uses(project(name), "own:acme");
    assert_eq!(ALL.map(has), [false, false, true, false, false]);
}

#[test]
fn a_removed_project_takes_along_only_what_was_for_it_alone() {
    let mut all = All::new();
    let own = all.adds(1, "Sentry", only(WEB)).unwrap();
    let both = all.adds(2, "Board", only(WEB)).unwrap();
    all.turns(both, In(API), true).unwrap();
    let shared = all.adds(3, "Linear", LegacyScope::Every).unwrap();
    all.turns(shared, In(WEB), false).unwrap();
    let nowhere = all.adds(4, "Notes", only(API)).unwrap();
    all.turns(nowhere, In(API), false).unwrap();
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
    let ours = json!({"api": 11, "name": "Acme", "icon": "box"});
    let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
    let mut package = Package::new(manifest.to_string(), "");
    let servers = json!({"mcpServers": server}).to_string();
    package.files.insert("mcp.json".to_owned(), servers.into());
    let kept = InstalledExtension::without_files(&package);
    all.state.extensions.insert(id.to_owned(), kept);
    id.parse().unwrap()
}

#[test]
fn one_with_only_a_command_is_off_in_every_group_until_its_turned_on_there() {
    let mut all = All::new();
    let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
    let account = json!({
        "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
        "client": "c", "scopes": ["all"], "hosts": {"acme.dev": "Bearer"},
        "commands": {"acme": {"version": "1.2.3", "get": get}},
    });
    let ours = json!({"api": 11, "name": "Acme", "account": account});
    let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
    let kept = InstalledExtension::without_files(&Package::new(manifest.to_string(), ""));
    all.state.extensions.insert("own:acme".to_owned(), kept);
    let id: ExtensionId = "own:acme".parse().unwrap();
    let has = |all: &All| {
        let names = ALL.into_iter();
        let names = names.filter(|name| all.state.uses(target(name), "own:acme"));
        names.collect::<Vec<_>>()
    };
    assert_eq!(has(&all), [CALC, CHATS]);
    let its = || Grouped::Project(project(CALC));
    all.put_in(its(), Some("Home")).unwrap();
    assert_eq!(has(&all), [CHATS], "also in a new group");

    all.put_in(its(), None).unwrap();
    all.turns(id, Group("Work"), true).unwrap();
    assert_eq!(has(&all), ALL);
    all.put_in(its(), Some("Home")).unwrap();
    assert_eq!(has(&all), [WEB, API, CHATS, WORK_CHATS], "each on its own");
    all.turns(id, Group("Home"), true).unwrap();
    assert_eq!(has(&all), ALL);
    let gone = RemoveProject {
        project: project(API),
    };
    all.does(&gone).unwrap();
    assert_eq!(has(&all), [WEB, CALC, CHATS, WORK_CHATS], "it's still on");

    let used_in = all.state.used_in(id.into()).unwrap();
    let mut said = serde_json::to_value(used_in).unwrap();
    assert_eq!(
        serde_json::from_value::<ProjectScope>(said.clone()).unwrap(),
        *used_in
    );
    let before_it = said["mixed"].as_object_mut().unwrap();
    before_it.remove("besides_groups").unwrap();
    let before_it: ProjectScope = serde_json::from_value(said).unwrap();
    assert!(!before_it.has_projects_in(Some(&"Another".to_owned())));
    assert_eq!(used_in.words(&all.state), "Chats and all projects");

    all.turns(id, Group("Work"), false).unwrap();
    let words = |all: &All| all.state.used_in(id.into()).unwrap().words(&all.state);
    assert_eq!(words(&all), "Chats and all projects, not Work");
    all.turns(id, Group("Home"), false).unwrap();
    assert!(all.state.extensions_used_in.is_empty(), "as it started");

    all.turns(id, Projects, false).unwrap();
    all.turns(id, Chats, true).unwrap();
    assert_eq!(has(&all), [CHATS]);
    all.turns(id, Projects, true).unwrap();
    assert_eq!(has(&all), [WEB, CALC, CHATS, WORK_CHATS], "all is all");
}

#[test]
fn an_extensions_tools_follow_the_same_rule_and_the_extension_stays_on() {
    let mut all = All::new();
    let server = json!({"acme": {"type": "http", "url": "https://mcp.acme.dev/mcp"}});
    let id = extension(&mut all, "own:acme", server);
    let has = |all: &All| {
        let names = ALL.into_iter();
        let names = names.filter(|name| all.state.uses(target(name), "own:acme"));
        names.collect::<Vec<_>>()
    };
    assert_eq!(has(&all), ALL);
    all.turns(id, In(WEB), false).unwrap();
    all.turns(id, Chats, false).unwrap();
    assert_eq!(has(&all), [API, CALC]);
    assert!(all.state.has_on("own:acme"));
    all.turns(id, In(WEB), true).unwrap();
    all.turns(id, Chats, true).unwrap();
    assert!(all.state.extensions_used_in.is_empty(), "that's the usual");

    all.turns(id, In(WEB), false).unwrap();
    all.state.remove_project(project(WEB));
    assert!(all.state.extensions_used_in.is_empty());
    all.turns(id, Projects, false).unwrap();
    all.state.remove_extension("own:acme", 1).unwrap();
    assert!(all.state.extensions_used_in.is_empty());

    let panel = extension(&mut all, "own:panel", json!({}));
    let without_tools = all.turns(panel, Chats, false);
    assert_eq!(without_tools, Err(CantSet::Gone("extension")));
}

#[test]
fn whats_saved_reads_as_it_did_and_an_older_one_reads_what_it_knows() {
    let its = |used_in: ProjectScope| {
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
    assert_eq!(its(ProjectScope::default()), json!({"group": null}));
    assert_eq!(its(work().into()), json!({"group": "Work"}));
    let for_web = json!({"group": null, "project": web});
    assert_eq!(its(only(WEB).into()), for_web);

    let state = All::new().state;
    let mut mail = ProjectScope::default();
    turns(Projects, false)(&mut mail, &state);
    assert_eq!(its(mail.clone()), json!({"group": null, "projects": false}));
    turns(In(WEB), true)(&mut mail, &state);
    let own = json!({"group": null, "projects": false, "own": {web.to_string(): true}});
    assert_eq!(its(mail.clone()), own);
    turns(Chats, false)(&mut mail, &state);
    assert_eq!(its(mail.clone()), for_web);
    turns(In(API), true)(&mut mail, &state);
    let own = json!({web.to_string(): true, api.to_string(): true});
    let both = json!({"group": null, "chats": false, "projects": false, "own": own});
    assert_eq!(its(mail.clone()), both);
    turns(Group("Work"), true)(&mut mail, &state);
    assert!(its(mail)["mixed"]["groups"]["Work"].is_object());
    let limited = json!({"group": "Work", "chats": false, "own": {web.to_string(): false}});
    let read: ProjectScope = serde_json::from_value(limited.clone()).unwrap();
    assert_eq!(its(read), limited);
}

#[test]
fn what_an_agent_adds_is_only_where_it_is() {
    let all = All::new();
    let json_of = |its: &ProjectScope| serde_json::to_string(its).unwrap();
    for name in ALL {
        let used_in = all.state.only_in(target(name)).unwrap();
        let used_in: ProjectScope = serde_json::from_str(&json_of(&used_in)).unwrap();
        let used_in = used_in.found_in(&all.state, None).unwrap();
        for other in ALL {
            let is_on = all.state.includes_target(&used_in, target(other));
            assert_eq!(is_on, name == other, "{name} in {other}");
        }
    }
    let its = json_of(&all.state.only_in(target(WORK_CHATS)).unwrap());
    assert!(!its.contains("mixed"), "older ones read it: {its}");
}

#[test]
fn one_that_is_only_elsewhere_isnt_told_from_one_that_isnt_there() {
    use ProjectAccess::{Elsewhere, Off, On};
    let all = All::new();
    let access = |its: &ProjectScope, name: &str| all.state.access_of(its, target(name));
    let mut without_web = ProjectScope::default();
    turns(In(WEB), false)(&mut without_web, &all.state);
    let mut only_chats = ProjectScope::NOWHERE;
    only_chats.turn_chats(true);
    let mut not_work = ProjectScope::default();
    not_work.turn_group("Work", false);
    for (used_in, expected) in [
        (not_work, [Elsewhere, Elsewhere, On, On, Elsewhere]),
        (ProjectScope::default(), [On, On, On, On, On]),
        (without_web, [Off, On, On, On, On]),
        (
            only(API).into(),
            [Elsewhere, On, Elsewhere, Elsewhere, Elsewhere],
        ),
        (
            only(CALC).into(),
            [Elsewhere, Elsewhere, On, Elsewhere, Elsewhere],
        ),
        (work().into(), [On, On, Elsewhere, Elsewhere, On]),
        (
            ProjectScope::OUTSIDE_GROUPS,
            [Elsewhere, Elsewhere, On, On, Elsewhere],
        ),
        (ProjectScope::NOWHERE, [Elsewhere; 5]),
        (only_chats, [Elsewhere, Elsewhere, Elsewhere, On, On]),
        (
            ProjectScope::only_in_chats(None),
            [Elsewhere, Elsewhere, Elsewhere, On, Elsewhere],
        ),
    ] {
        assert_eq!(
            ALL.map(|name| access(&used_in, name)),
            expected,
            "{used_in:?}"
        );
    }
}

fn space() -> SpaceId {
    format!("{:026}", 1).parse().unwrap()
}

fn service() -> McpServer {
    McpServer::Http {
        url: "https://tracker.example/mcp".to_owned(),
        secrets: BTreeMap::new(),
        sign_in: false,
    }
}

impl All {
    fn links(&mut self, group: Option<&str>, projects: &[&str]) {
        let its = SpaceRef {
            name: "Launch".to_owned(),
            group: group.map(str::to_owned),
            thread_id: None,
            linked_projects: projects.iter().map(|name| project(name)).collect(),
        };
        self.state.spaces.insert(space(), its);
    }

    fn adds_service(&mut self, at: u64, name: &str, is_for: LegacyScope) -> ConnectorId {
        let id = self.adds(at, name, is_for).unwrap();
        self.state.connectors.get_mut(&id).unwrap().server = service();
        id
    }

    fn of_space(&self) -> Vec<ConnectorId> {
        let its = self.state.connectors_for(space().into());
        for id in self.state.connectors.keys() {
            let access = self.state.connector_access(*id, space().into());
            assert_eq!(access == ProjectAccess::On, its.contains(id));
        }
        its.into_iter().collect()
    }

    fn conflicts(&self) -> Vec<(ConnectorId, ConnectorConflict)> {
        let all = self.state.connector_conflicts(space());
        all.into_iter().collect()
    }
}

#[test]
fn a_space_has_the_connectors_of_every_linked_project_until_its_unlinked() {
    let mut all = All::new();
    let group = all.adds_service(1, "Mail", work());
    let web = all.adds_service(2, "Linear", only(WEB));
    let api = all.adds_service(3, "Sentry", only(API));
    let both = all.adds_service(4, "Notion", only(WEB));
    all.turns(both, In(API), true).unwrap();

    all.links(Some("Work"), &[]);
    assert_eq!(all.of_space(), [group]);
    all.links(Some("Work"), &[WEB]);
    assert_eq!(all.of_space(), [group, web, both]);
    all.links(Some("Work"), &[WEB, API]);
    assert_eq!(all.of_space(), [group, web, api, both]);
    all.links(Some("Work"), &[API]);
    assert_eq!(all.of_space(), [group, api, both]);
    all.links(Some("Work"), &[]);
    assert_eq!(all.of_space(), [group]);
    assert_eq!(all.conflicts(), []);

    all.turns(group, In(WEB), false).unwrap();
    all.links(Some("Work"), &[WEB]);
    assert_eq!(all.of_space(), [group, web, both], "the group still has it");
}

#[test]
fn a_link_to_another_group_gives_a_space_nothing() {
    let mut all = All::new();
    let web = all.adds_service(1, "Linear", only(WEB));
    let calc = all.adds_service(2, "Sentry", only(CALC));
    let used_in = all.state.connectors[&web].used_in.clone();
    for (group, expected) in [(Some("Work"), vec![web]), (None, vec![calc])] {
        all.links(group, &[WEB, CALC]);
        assert_eq!(all.of_space(), expected);
        assert_eq!(all.conflicts(), []);
        let has_web = all.state.includes_target(&used_in, space().into());
        assert_eq!(has_web, group.is_some());
    }
    all.links(Some("Home"), &[WEB, CALC]);
    assert_eq!(all.of_space(), []);

    all.links(Some("Work"), &[WEB]);
    all.put_in(Grouped::Project(project(WEB)), Some("Home"))
        .unwrap();
    assert_eq!(all.of_space(), [], "the project left the group");
}

#[test]
fn a_space_never_guesses_between_connectors_of_the_same_name() {
    use ConnectorConflict::{AmbiguousName, NeedsCheckout, OverriddenByGroup};

    let mut all = All::new();
    let web = all.adds_service(1, "Tracker", only(WEB));
    let api = all.adds(2, "tracker", only(API)).unwrap();
    all.links(Some("Work"), &[WEB, API]);
    assert_eq!(all.of_space(), []);
    assert_eq!(
        all.conflicts(),
        [(web, AmbiguousName), (api, AmbiguousName)]
    );
    all.links(Some("Work"), &[API]);
    assert_eq!(all.of_space(), [], "its program belongs in the checkout");
    assert_eq!(all.conflicts(), [(api, NeedsCheckout)]);
    all.links(Some("Work"), &[WEB]);
    assert_eq!(all.of_space(), [web]);
    assert_eq!(all.conflicts(), []);

    let group = all.adds(3, "Tracker", work()).unwrap();
    all.links(Some("Work"), &[WEB, API]);
    assert_eq!(all.of_space(), [group]);
    let overridden = [(web, OverriddenByGroup), (api, OverriddenByGroup)];
    assert_eq!(all.conflicts(), overridden);
}
