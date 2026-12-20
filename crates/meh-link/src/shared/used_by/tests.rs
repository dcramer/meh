use super::*;
use crate::{
    api::{
        connectors::{AddConnector, AddFrom, GetOffers, NewConnector},
        endpoint::{Endpoint, read, write},
        projects::RemoveProject,
        settings::{Change, Grouped, Named},
    },
    shared::{McpServer, setting::Setting},
};
use serde_json::{Value, json};

const WEB: &str = "web";
const API: &str = "api";
const CALC: &str = "calc";

struct All {
    state: State,
}

fn project(name: &str) -> ProjectId {
    let at = [WEB, API, CALC].iter().position(|it| *it == name).unwrap();
    format!("{at:026}").parse().unwrap()
}

fn work() -> For {
    For::Group("Work".to_owned())
}

fn only(name: &str) -> For {
    For::Project(project(name))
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
        Self { state }
    }

    fn adds(&mut self, at: u64, name: &str, is_for: For) -> Result<ConnectorId, CantSet> {
        let connector = format!("{at:026}").parse().unwrap();
        let new = NewConnector {
            connector,
            name: name.to_owned(),
            server: McpServer::Command {
                command: "notes".to_owned(),
                args: vec![],
                secrets: vec![],
            },
            is_for,
        };
        self.does(&new).map(|()| connector)
    }

    fn does(&mut self, setting: &impl Setting) -> Result<(), CantSet> {
        self.state.show(setting, 1)
    }

    fn moves(&mut self, connector: ConnectorId, is_for: For) -> Result<(), CantSet> {
        self.does(&Change::ConnectorFor { connector, is_for })
    }

    fn renames(&mut self, connector: ConnectorId, name: &str) -> Result<(), CantSet> {
        let (of, name) = (Named::Connector(connector), name.to_owned());
        self.does(&Change::Name { of, name })
    }

    fn of(&self, name: &str) -> Vec<ConnectorId> {
        let its = &self.state.projects[&project(name)].connectors;
        its.iter().copied().collect()
    }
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

    all.renames(own, "Sentry of web").unwrap();
    assert_eq!(all.of(WEB), [works, own, linear]);
    let (of, group) = (Grouped::Project(project(WEB)), None);
    all.does(&Change::Group { of, group }).unwrap();
    assert_eq!(all.of(WEB), [everyones, own, linear]);
}

#[test]
fn two_for_the_same_projects_never_have_the_same_name() {
    let mut all = All::new();
    let refused = |did: Result<(), CantSet>| did.unwrap_err().to_string();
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
    let why = "web already has a connector called Sentry";
    assert_eq!(refused(all.moves(elsewhere, only(WEB))), why);
    let why = "Work already has a connector called Sentry";
    assert_eq!(refused(all.moves(elsewhere, work())), why);
    let group = Some("Work".to_owned());
    let of = Grouped::Connector(elsewhere);
    let by_an_older_app = all.does(&Change::Group { of, group });
    assert_eq!(refused(by_an_older_app), why);
    all.moves(elsewhere, only(CALC)).unwrap();
    assert_eq!(all.state.connectors[&elsewhere].is_for, only(CALC));
}

#[test]
fn one_is_only_for_a_project_that_is_there_and_goes_with_it() {
    let mut all = All::new();
    let own = all.adds(1, "Sentry", only(WEB)).unwrap();
    let shared = all.adds(2, "Linear", work()).unwrap();
    let web = project(WEB);
    all.does(&RemoveProject { project: web }).unwrap();
    assert_eq!(all.state.connectors.keys().collect::<Vec<_>>(), [&shared]);
    assert_eq!(all.moves(shared, only(WEB)), Err(CantSet::Gone("project")));
    assert_eq!(all.moves(own, For::Every), Err(CantSet::Gone("connector")));
    all.state
        .projects
        .get_mut(&project(API))
        .unwrap()
        .is_for_chats = true;
    assert_eq!(all.moves(shared, only(API)), Err(CantSet::is_for_chats()));
}

#[test]
fn an_older_app_or_device_still_reads_which_group_one_is_for() {
    let its = |is_for: For| {
        let connector = Connector {
            name: "Sentry".to_owned(),
            server: McpServer::Command {
                command: "notes".to_owned(),
                args: vec![],
                secrets: vec![],
            },
            is_for,
        };
        let written = serde_json::to_value(&connector).unwrap();
        assert_eq!(
            serde_json::from_value::<Connector>(written.clone()).unwrap(),
            connector
        );
        (written["group"].clone(), written.get("project").cloned())
    };
    assert_eq!(its(For::Every), (Value::Null, None));
    assert_eq!(its(work()), (json!("Work"), None));
    let web = json!(project(WEB));
    assert_eq!(its(only(WEB)), (Value::Null, Some(web)));
}

#[test]
fn an_older_gateway_cant_take_one_for_a_project_as_one_for_every_project() {
    #[derive(Deserialize)]
    struct Older {
        #[serde(default)]
        group: Option<String>,
    }
    let asked = |is_for: For| {
        let asked = AddConnector {
            connector: ConnectorId::made_at(1),
            from: AddFrom::Typed {
                words: "notes".to_owned(),
            },
            is_for,
            key: None,
            agreed: false,
        };
        let body = write(&asked).unwrap().body.unwrap();
        assert_eq!(read::<AddConnector>(&[], "", &body).unwrap(), asked);
        serde_json::from_slice::<Older>(&body).map(|it| it.group)
    };
    assert_eq!(asked(For::Every).unwrap(), None);
    assert_eq!(asked(work()).unwrap().as_deref(), Some("Work"));
    assert!(asked(only(WEB)).is_err());
}

#[test]
fn what_could_be_added_is_asked_for_whoever_would_get_it() {
    for is_for in [For::Every, work(), only(WEB)] {
        let asked = GetOffers { look: true, is_for };
        let path = write(&asked).unwrap().path;
        let query = path.strip_prefix(GetOffers::PATH).unwrap();
        let query = query.trim_start_matches('?');
        assert_eq!(read::<GetOffers>(&[], query, &[]).unwrap(), asked, "{path}");
    }
    let by_an_older_app = read::<GetOffers>(&[], "", &[]).unwrap();
    assert_eq!(by_an_older_app, GetOffers::default());
}

#[test]
fn an_older_gateways_offer_is_still_for_its_group() {
    let read = |its: serde_json::Value| {
        let offer: crate::api::connectors::Offer = serde_json::from_value(its).unwrap();
        offer.is_for
    };
    let work = For::Group("Work".into());
    assert_eq!(read(serde_json::json!({"group": "Work"})), Some(work));
    assert_eq!(read(serde_json::json!({"group": null})), None);
}
