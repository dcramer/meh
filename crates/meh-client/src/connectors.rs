pub mod calls;
mod devices;
pub mod tools;
mod way_in;

use crate::{
    limits::capital,
    now_ms,
    servers::{self, LeadsTo},
    words,
};
pub use devices::{How, OnADevice, Tries, devices};
use meh_link::{
    api::{ConnectorUse, FoundServer, Index},
    place,
    popular::{self, GITHUB, Needs, Popular, Site},
    shared::{Connector, McpServer},
};
use meh_proto::{
    id::{ConnectorId, DeviceId},
    pr::github_repository,
};
use std::collections::{BTreeMap, BTreeSet};
pub use way_in::{Act, WayIn};
use way_in::{Known, way_in};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: ConnectorId,
    pub name: String,
    pub address: String,
    pub leads_to: LeadsTo,
    pub host: Option<String>,
    pub site: Option<String>,
    pub group: Option<String>,
    pub way_in: WayIn,
    pub wants_sign_in: Option<&'static str>,
    pub was_never_signed_in: bool,
    pub takes_a_token: bool,
    pub problems: Vec<String>,
    pub tools: Vec<String>,
    pub described: String,
    pub has_answered: bool,
    pub used: String,
}

const SIGNED_OUT: &str = "Signed out";
const EXPIRED: &str = "Expired";

impl Row {
    pub fn waits_for_you(&self) -> bool {
        self.wants_sign_in.is_some() && self.way_in.needs_you
    }

    pub fn briefly(&self, problem: &str) -> String {
        let problem = problem.split_whitespace().collect::<Vec<_>>().join(" ");
        match &self.host {
            Some(host) => servers::without_its_host(&problem, host),
            None => problem,
        }
    }
}

pub fn needs_github(index: &Index) -> bool {
    let mut projects = index.state.projects.values();
    let is_there = |remote: &String| github_repository(remote).is_some();
    let uses_it = projects.any(|project| project.remote.as_ref().is_some_and(is_there));
    uses_it && !index.github.is_signed_in() && !index.github.cannot_sign_in
}

pub fn rows(index: &Index) -> Vec<Row> {
    let connectors = index.state.connectors.iter();
    let mut rows: Vec<_> = connectors.map(|(id, it)| row(index, *id, it)).collect();
    rows.sort_by_key(|row| (!row.waits_for_you(), row.name.to_lowercase()));
    rows
}

pub fn row(index: &Index, id: ConnectorId, connector: &Connector) -> Row {
    let uses: Vec<(DeviceId, &ConnectorUse)> = index
        .workers
        .iter()
        .filter_map(|(worker, info)| Some((*worker, info.connectors.get(&id)?)))
        .collect();
    let looked = place::looked_at_its_tools(index, id);
    let newest = looked.first().map(|(_, its)| *its);
    let calls: u64 = uses.iter().map(|(_, its)| its.calls_this_week).sum();
    let is_refused = uses.iter().any(|(_, its)| its.was_refused);
    let wants_sign_in = wants_sign_in(index, id, connector, is_refused);
    let known = Known {
        wants_sign_in,
        is_refused,
        has_answered: newest.is_some(),
    };
    let problems = match wants_sign_in {
        Some(_) => vec![],
        None => problems(index, &uses),
    };
    let called = match calls {
        0 => "Not called this week".to_owned(),
        1 => "Called once this week".to_owned(),
        _ => format!("Called {calls} times this week"),
    };
    let used = newest.map(|_| called);
    Row {
        id,
        name: connector.name.clone(),
        address: servers::runs(&connector.server),
        leads_to: servers::leads_to(&connector.server),
        host: servers::host_alone(&connector.server),
        site: servers::site_of(&connector.server),
        group: connector.group.clone(),
        way_in: way_in(index, id, connector, &known, now_ms()),
        wants_sign_in,
        was_never_signed_in: is_signed_in_to(&connector.server)
            && !index.sign_ins.contains_key(&id)
            && !index.signed_out.contains(&id)
            && newest.is_none(),
        takes_a_token: servers::takes_a_token(&connector.server),
        problems,
        tools: newest.map(|its| its.tools.clone()).unwrap_or_default(),
        described: newest.map(|its| its.described.clone()).unwrap_or_default(),
        has_answered: newest.is_some(),
        used: used.unwrap_or_default(),
    }
}

fn is_signed_in_to(server: &McpServer) -> bool {
    matches!(server, McpServer::Http { sign_in: true, .. })
}

fn wants_sign_in(
    index: &Index,
    id: ConnectorId,
    connector: &Connector,
    is_refused: bool,
) -> Option<&'static str> {
    match &connector.server {
        McpServer::Http { sign_in: true, .. } => match index.sign_ins.get(&id) {
            None if index.signed_out.contains(&id) => Some(SIGNED_OUT),
            None => Some("Not signed in"),
            Some(its) => its.is_over.then_some(EXPIRED),
        },
        McpServer::Http { secrets, .. } if secrets.is_empty() && is_refused => {
            Some(match servers::takes_a_token(&connector.server) {
                true => "Needs a token",
                false => "Needs sign-in",
            })
        }
        _ => None,
    }
}

fn problems(index: &Index, uses: &[(DeviceId, &ConnectorUse)]) -> Vec<String> {
    let mut said: BTreeMap<&str, (bool, Vec<String>)> = BTreeMap::new();
    for (worker, its) in uses {
        if let Some(problem) = &its.problem {
            let device = index.state.devices.get(worker);
            let name = device.map_or_else(String::new, |device| device.name.clone());
            let (starts_with_a_name, names) = said.entry(problem).or_default();
            *starts_with_a_name |= its.lacks_its_program;
            names.push(name);
        }
    }
    let is_only_computer = index.workers.len() < 2;
    said.into_iter()
        .map(
            |(problem, (starts_with_a_name, names))| match is_only_computer {
                true if starts_with_a_name => problem.to_owned(),
                true => capital(problem),
                false => format!("On {}, {problem}", words::all(&names)),
            },
        )
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    pub about: String,
    pub from: Option<String>,
    pub server: McpServer,
    pub known: Option<&'static Popular>,
    pub found: Option<Found>,
    pub group: Option<String>,
    pub repository: Option<String>,
    has_a_key: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub worker: DeviceId,
    pub id: String,
    pub from: String,
}

impl Offer {
    pub fn key(&self) -> String {
        match &self.found {
            Some(found) => format!("found-{}", found.id),
            None => format!("popular-{}", self.name),
        }
    }

    pub fn signs_in(&self) -> bool {
        is_signed_in_to(&self.server)
    }

    pub fn leads_to(&self) -> LeadsTo {
        servers::leads_to(&self.server)
    }

    pub fn site(&self) -> Option<String> {
        servers::site_of(&self.server)
    }

    pub fn needs_first(&self) -> Option<&'static str> {
        self.known.and_then(Popular::needs_first)
    }

    pub fn says(&self) -> String {
        match self.known.map(|it| it.about) {
            Some(what) if what != self.about => format!("{what}. {}", self.about),
            _ => self.about.clone(),
        }
    }

    pub fn is_githubs(&self) -> bool {
        self.known == Some(&GITHUB)
    }

    pub fn has_a_page(&self) -> bool {
        self.known.is_some_and(|it| it.needs == Needs::Token) && self.found.is_none()
    }

    pub fn sites(&self) -> &'static [Site] {
        let is_asked = self.found.is_none();
        self.known.filter(|_| is_asked).map_or(&[], Popular::sites)
    }

    fn popular(it: &'static Popular) -> Self {
        Self {
            name: it.name.to_owned(),
            about: it.about.to_owned(),
            from: None,
            server: it.servers().swap_remove(0),
            known: Some(it),
            found: None,
            group: None,
            repository: None,
            has_a_key: false,
        }
    }

    fn found(index: &Index, worker: DeviceId, is: &FoundServer) -> Self {
        let projects = &index.state.projects;
        let project = is.project.and_then(|project| projects.get(&project));
        let device = index.state.devices.get(&worker);
        let place = match (project, device) {
            (Some(project), _) => format!("{} in {}", is.from, project.name),
            (None, Some(device)) => format!("{} on {}", is.from, device.name),
            (None, None) => is.from.clone(),
        };
        let by = FoundServer::program(&is.from);
        let from = match project.filter(|_| !is.is_from_own_settings()) {
            Some(project) => format!("the {} repository", servers::readable(&project.name)),
            None => by.to_owned(),
        };
        let keys = servers::secrets(&is.server);
        let found = Self {
            name: servers::readable(&is.name),
            about: format!("From {place}"),
            from: Some(format!("from {from}")),
            server: is.server.clone(),
            known: None,
            found: Some(Found {
                worker,
                id: is.id.clone(),
                from: is.from.clone(),
            }),
            group: project.and_then(|project| project.group.clone()),
            repository: None,
            has_a_key: keys.iter().any(|key| !is.unset.contains(key)),
        };
        if !is.is_from_own_settings() {
            return Self {
                repository: Some(place),
                ..found
            };
        }
        match servers::known(&is.server) {
            Some(it) => Self {
                name: it.name.to_owned(),
                server: with_what_is_set(it, is),
                known: Some(it),
                group: found.group.clone().filter(|_| found.has_a_key),
                ..found
            },
            None => found,
        }
    }
}

fn with_what_is_set(it: &Popular, is: &FoundServer) -> McpServer {
    let mut server = is.server.clone();
    if let McpServer::Http {
        secrets, sign_in, ..
    } = &mut server
    {
        secrets.retain(|_, key| !is.unset.contains(key));
        *sign_in = secrets.is_empty() && it.needs == Needs::SignIn;
    }
    server
}

#[derive(Clone, Debug, PartialEq)]
pub struct GitHub {
    pub about: &'static str,
    pub state: Option<&'static str>,
    pub is_yours: bool,
    pub needs_you: bool,
    pub tools: Vec<Row>,
    pub offers: Vec<Offer>,
}

pub struct Shown {
    pub yours: Vec<Row>,
    pub github: GitHub,
    pub offers: Vec<Offer>,
}

impl Shown {
    pub fn still_offers(&self, offer: &Offer) -> bool {
        let mut offers = self.offers.iter().chain(&self.github.offers);
        offers.any(|it| it == offer)
    }
}

pub fn shown(
    index: &Index,
    found: &BTreeMap<DeviceId, Vec<FoundServer>>,
    just_added: &[(ConnectorId, Connector)],
) -> Shown {
    let all = with_just_added(index, just_added);
    let added: Vec<&Connector> = all.iter().map(|(_, it)| it).collect();
    let is_yours = |it: &McpServer| added.iter().any(|its| servers::is_same(&its.server, it));
    let own = found_in(
        index,
        found,
        FoundServer::is_from_own_settings,
        |one, other| servers::is_same(&one.server, &other.server),
    );
    let theirs = found_in(
        index,
        found,
        |is| !is.is_from_own_settings(),
        |one, other| one.key() == other.key(),
    );
    let is_in = |offers: &[Offer], server: &McpServer| {
        let mut offers = offers.iter();
        offers.any(|offer| servers::is_same(&offer.server, server))
    };
    let theirs = theirs
        .into_iter()
        .filter(|offer| !is_yours(&offer.server) && !is_in(&own, &offer.server));
    let theirs: Vec<_> = theirs.collect();
    let own = own.into_iter().filter(|offer| !is_yours(&offer.server));
    let (of_github, own): (Vec<_>, Vec<_>) = own.partition(Offer::is_githubs);
    let of_github = of_github.into_iter().filter(|offer| offer.has_a_key);
    let of_github: Vec<_> = of_github.collect();
    let (tools, yours): (Vec<_>, Vec<_>) = all
        .iter()
        .partition(|(_, its)| servers::known(&its.server) == Some(&GITHUB));
    let as_rows = |its: Vec<&(ConnectorId, Connector)>| -> Vec<Row> {
        its.into_iter()
            .map(|(id, its)| row(index, *id, its))
            .collect()
    };
    let (tools, yours) = (as_rows(tools), as_rows(yours));
    let github = github(index, tools, of_github);
    let popular = popular::ALL.iter().filter(|it| match **it == GITHUB {
        true => !github.is_yours,
        false => !it
            .servers()
            .iter()
            .any(|its| is_yours(its) || is_in(&own, its)),
    });
    let popular = popular
        .map(Offer::popular)
        .map(|offer| match offer.has_a_page() {
            true if !github.offers.is_empty() => Offer {
                about: FOUND_TOOLS.to_owned(),
                from: Some("found on your devices".to_owned()),
                ..offer
            },
            _ => offer,
        });
    let popular: Vec<_> = popular.collect();
    let offers = own.into_iter().chain(popular).chain(theirs).collect();
    Shown {
        yours,
        github,
        offers,
    }
}

fn with_just_added(
    index: &Index,
    just_added: &[(ConnectorId, Connector)],
) -> Vec<(ConnectorId, Connector)> {
    let connectors = &index.state.connectors;
    let is_new = |id: &ConnectorId| just_added.iter().any(|(its, _)| its == id);
    let before = rows(index).into_iter().map(|row| row.id);
    let before = before.filter(|id| !is_new(id));
    let before = before.map(|id| (id, connectors[&id].clone()));
    let new = just_added.iter().map(|(id, it)| {
        let it = connectors.get(id).unwrap_or(it);
        (*id, it.clone())
    });
    before.chain(new).collect()
}

fn found_in(
    index: &Index,
    found: &BTreeMap<DeviceId, Vec<FoundServer>>,
    is_wanted: impl Fn(&FoundServer) -> bool,
    is_same: impl Fn(&Offer, &Offer) -> bool,
) -> Vec<Offer> {
    let mut offers: Vec<Offer> = vec![];
    let found = found
        .iter()
        .flat_map(|(worker, its)| its.iter().map(|is| (*worker, is)));
    for (worker, is) in found.filter(|(_, is)| is_wanted(is)) {
        let offer = Offer::found(index, worker, is);
        match offers.iter_mut().find(|there| is_same(there, &offer)) {
            Some(there) if offer.has_a_key && !there.has_a_key => *there = offer,
            Some(_) => {}
            None => offers.push(offer),
        }
    }
    offers
}

const FOUND_TOOLS: &str = "Tools found on your devices";

fn github(index: &Index, tools: Vec<Row>, offers: Vec<Offer>) -> GitHub {
    let github = &index.github;
    let needs_you = needs_github(index);
    let about = match (github.is_signed_in(), tools.is_empty()) {
        (false, _) if needs_you || github.is_over => "To follow, open and merge pull requests",
        (true, false) => "Pull requests and tools",
        (true, true) if !offers.is_empty() => "Pull requests. Tools found on your devices",
        (true, true) => "Pull requests",
        (false, _) => "Tools for agents",
    };
    let state = match (github.is_over, github.cannot_sign_in) {
        (true, true) => Some("This build of meh can't sign in"),
        (true, false) => Some(EXPIRED),
        (false, _) => needs_you.then_some("Not signed in"),
    };
    GitHub {
        about,
        state,
        is_yours: needs_you || github.is_signed_in() || github.is_over || !tools.is_empty(),
        needs_you,
        tools,
        offers,
    }
}

pub fn free_name(index: &Index, just_added: &[(ConnectorId, Connector)], name: &str) -> String {
    let connectors = index.state.connectors.values();
    let connectors = connectors.chain(just_added.iter().map(|(_, it)| it));
    let taken: BTreeSet<_> = connectors.map(|it| it.name.to_lowercase()).collect();
    servers::free_name(name, |name| taken.contains(&name.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{ConnectorSignIn, WorkerInfo, connectors::AddConnector},
        shared::Project,
    };
    use meh_proto::id::ProjectId;

    pub(super) fn remote(sign_in: bool) -> McpServer {
        McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: BTreeMap::new(),
            sign_in,
        }
    }

    pub(super) fn with(server: McpServer) -> (Index, ConnectorId) {
        let (mut index, id) = (Index::default(), ConnectorId::made_at(1));
        let name = "Linear".to_owned();
        let group = None;
        let connector = Connector {
            name,
            server,
            group,
        };
        index.state.connectors.insert(id, connector);
        (index, id)
    }

    fn uses(tools: &[&str], calls_this_week: u64, problem: Option<&str>) -> ConnectorUse {
        ConnectorUse {
            tools: tools.iter().map(ToString::to_string).collect(),
            tokens: 6_200,
            looked_ms: tools.len() as u64,
            calls_this_week,
            problem: problem.map(str::to_owned),
            ..ConnectorUse::default()
        }
    }

    pub(super) fn a_row_with(described: &str, tools: Vec<String>) -> Row {
        let (index, id) = with(remote(false));
        Row {
            tools,
            described: described.into(),
            ..row(&index, id, &index.state.connectors[&id])
        }
    }

    #[test]
    fn a_connector_that_moved_doesnt_show_its_old_tools() {
        let (mut index, id) = with(remote(false));
        let mut its = uses(&["find"], 1, None);
        its.server = remote(true).mark();
        on_a_computer(&mut index, id, its.clone());
        assert_eq!(rows(&index)[0].tools, ["find"], "signing in is no move");
        let url = "https://mcp.linear.app/before".into();
        its.server = McpServer::Http {
            url,
            secrets: BTreeMap::new(),
            sign_in: false,
        }
        .mark();
        index.workers.clear();
        on_a_computer(&mut index, id, its);
        let row = &rows(&index)[0];
        assert!(row.tools.is_empty() && !row.has_answered);
    }

    pub(super) fn on_a_computer(index: &mut Index, id: ConnectorId, its: ConnectorUse) {
        let connectors = [(id, its)].into();
        let info = WorkerInfo {
            connectors,
            ..WorkerInfo::default()
        };
        index.workers.insert(DeviceId::made_at(1), info);
    }

    #[test]
    fn github_is_needed_once_a_project_is_there_and_nobody_is_signed_in() {
        let mut index = Index::default();
        let mut add = |at, remote: &str| {
            let project = Project {
                remote: Some(remote.into()),
                ..Project::default()
            };
            index.state.projects.insert(ProjectId::made_at(at), project);
            needs_github(&index)
        };
        assert!(!add(1, "git@gitlab.com:acme/calc.git"));
        assert!(add(2, "git@github.com:acme/calc.git"));
        index.github.who = Some("dana".into());
        assert!(!needs_github(&index));
        index.github.is_over = true;
        assert!(needs_github(&index));
        index.github.cannot_sign_in = true;
        assert!(!needs_github(&index), "there's nothing to do about it");
    }

    #[test]
    fn a_connector_says_who_it_is_and_how_much_its_used() {
        let (mut index, id) = with(remote(true));
        assert_eq!(rows(&index)[0].wants_sign_in, Some("Not signed in"));

        let who = Some("dana@acme.dev".to_owned());
        let sign_in = ConnectorSignIn {
            who,
            ..ConnectorSignIn::default()
        };
        index.sign_ins.insert(id, sign_in);
        on_a_computer(&mut index, id, uses(&["find", "make"], 20, None));
        on_a_computer(&mut index, id, uses(&["find"], 21, None));
        let row = &rows(&index)[0];
        assert_eq!(row.address, "https://mcp.linear.app/mcp");
        assert_eq!(row.way_in.words, "Signed in as dana@acme.dev");
        assert_eq!(row.tools, ["find", "make"]);
        assert_eq!(row.used, "Called 41 times this week");
        assert_eq!(row.wants_sign_in, None);

        let signed_in = index.sign_ins.remove(&id).unwrap();
        let row = &rows(&index)[0];
        assert_eq!(row.way_in.words, "Not signed in");
        assert!(!row.was_never_signed_in, "its tools were seen");
        assert!(row.waits_for_you());
        index.signed_out.insert(id);
        let row = &rows(&index)[0];
        assert_eq!(row.wants_sign_in, Some("Signed out"));
        assert!(!row.waits_for_you());
        index.signed_out.clear();
        index.sign_ins.insert(id, signed_in);
        index.sign_ins.get_mut(&id).unwrap().is_over = true;
        let row = &rows(&index)[0];
        assert_eq!(row.wants_sign_in, Some(EXPIRED));
        assert_eq!(row.way_in.words, "Its sign-in expired");
    }

    #[test]
    fn one_that_refuses_offers_a_sign_in_unless_it_has_a_key() {
        let (mut index, id) = with(remote(false));
        assert_eq!(rows(&index)[0].wants_sign_in, None);
        on_a_computer(&mut index, id, uses(&[], 0, Some("couldn't reach it")));
        assert_eq!(rows(&index)[0].problems, ["Couldn't reach it"]);
        assert_eq!(rows(&index)[0].wants_sign_in, None);
        let refused = ConnectorUse {
            was_refused: true,
            ..uses(&[], 0, Some("it says no"))
        };
        on_a_computer(&mut index, id, refused.clone());
        let row = &rows(&index)[0];
        assert_eq!(row.wants_sign_in, Some("Needs sign-in"));
        assert!(row.problems.is_empty() && row.used.is_empty());

        let (mut index, id) = with(McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: [("Authorization".into(), "Linear Authorization".into())].into(),
            sign_in: false,
        });
        on_a_computer(&mut index, id, refused);
        assert_eq!(rows(&index)[0].wants_sign_in, None);
        assert_eq!(rows(&index)[0].problems, ["It says no"]);
    }

    #[test]
    fn github_without_a_token_asks_for_one_and_not_for_a_sign_in() {
        let (mut index, id) = with(popular::github());
        let refused = ConnectorUse {
            was_refused: true,
            ..uses(&[], 0, Some("it says no"))
        };
        on_a_computer(&mut index, id, refused);
        let row = &rows(&index)[0];
        assert_eq!(row.wants_sign_in, Some("Needs a token"));
        assert!(row.takes_a_token);
    }

    #[test]
    fn a_refusal_that_an_older_mehd_only_says_is_shown() {
        let (mut index, id) = with(remote(false));
        let sent = serde_json::json!({"problem": "it says you aren't allowed in"});
        on_a_computer(&mut index, id, serde_json::from_value(sent).unwrap());
        let row = &rows(&index)[0];
        assert_eq!(row.problems, ["It says you aren't allowed in"]);
        assert_eq!(row.wants_sign_in, None);
    }

    #[test]
    fn a_problem_keeps_the_name_of_the_program_as_it_is() {
        let (mut index, id) = with(McpServer::Command {
            command: "npx".into(),
            args: vec![],
            secrets: vec![],
        });
        let missing = "npx isn't installed";
        let lacks_it = ConnectorUse {
            lacks_its_program: true,
            ..uses(&[], 0, Some(missing))
        };
        on_a_computer(&mut index, id, lacks_it);
        assert_eq!(rows(&index)[0].problems, [missing]);
        index.workers.clear();
        on_a_computer(&mut index, id, uses(&[], 0, Some("it stopped")));
        assert_eq!(rows(&index)[0].problems, ["It stopped"]);
    }

    #[test]
    fn an_older_and_a_newer_mehd_that_say_the_same_share_a_line() {
        let (mut index, id) = with(remote(false));
        for (at, lacks_its_program) in [(1, false), (2, true)] {
            let its = ConnectorUse {
                lacks_its_program,
                ..uses(&[], 0, Some("npx is missing"))
            };
            let info = WorkerInfo {
                connectors: [(id, its)].into(),
                ..WorkerInfo::default()
            };
            index.workers.insert(DeviceId::made_at(at), info);
        }
        assert_eq!(rows(&index)[0].problems.len(), 1);
    }

    fn found(name: &str, server: McpServer) -> FoundServer {
        FoundServer {
            id: name.into(),
            name: name.into(),
            server,
            from: FoundServer::settings_of(meh_proto::profile::Harness::ClaudeCode),
            project: None,
            unset: BTreeSet::new(),
        }
    }

    fn in_repository(project: ProjectId, name: &str, server: McpServer) -> FoundServer {
        FoundServer {
            id: format!("{project}-{name}"),
            from: FoundServer::IN_REPOSITORY.into(),
            project: Some(project),
            ..found(name, server)
        }
    }

    fn with_a_work_project() -> (Index, ProjectId) {
        let (mut index, project) = (Index::default(), ProjectId::made_at(1));
        let calc = Project {
            name: "calc".into(),
            group: Some("Work".into()),
            ..Project::default()
        };
        index.state.projects.insert(project, calc);
        (index, project)
    }

    fn typed(typed: &str) -> McpServer {
        servers::read(typed).unwrap().1
    }

    fn with_a_key(server: McpServer) -> McpServer {
        let key = "Authorization".to_owned();
        match server {
            McpServer::Http { url, sign_in, .. } => McpServer::Http {
                url,
                secrets: [(key.clone(), key)].into(),
                sign_in,
            },
            McpServer::Command { command, args, .. } => McpServer::Command {
                command,
                args,
                secrets: vec![key],
            },
        }
    }

    fn see(index: &Index, found: &[FoundServer]) -> Shown {
        let found = [(DeviceId::made_at(1), found.to_vec())].into();
        shown(index, &found, &[])
    }

    fn named<'a>(shown: &'a Shown, name: &str) -> Vec<&'a Offer> {
        let is_it = |offer: &&Offer| offer.name.eq_ignore_ascii_case(name);
        shown.offers.iter().filter(is_it).collect()
    }

    #[test]
    fn what_is_found_is_offered_once_and_not_when_it_is_here_already() {
        let (index, _) = with(remote(true));
        let bare = typed("board-mcp");
        let all = [
            (
                DeviceId::made_at(1),
                vec![
                    found("linear", remote(false)),
                    found("board", with_a_key(bare.clone())),
                ],
            ),
            (DeviceId::made_at(2), vec![found("board", bare)]),
        ];
        let shown = shown(&index, &all.into(), &[]);
        let offered = named(&shown, "board");
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].about, "From Claude Code's settings");
        assert!(!servers::secrets(&offered[0].server).is_empty());
        assert!(named(&shown, "linear").is_empty());
        assert_eq!(free_name(&index, &[], "linear"), "linear-2");
    }

    #[test]
    fn all_that_is_popular_is_offered_to_someone_with_nothing() {
        let shown = see(&Index::default(), &[]);
        assert!(shown.yours.is_empty() && !shown.github.is_yours);
        let names = shown.offers.iter().map(|offer| &*offer.name);
        assert!(names.eq(popular::ALL.iter().map(|it| it.name)));
        assert!(named(&shown, "Linear")[0].signs_in());
        assert!(!named(&shown, "Context7")[0].signs_in());
    }

    #[test]
    fn a_row_says_where_it_leads_and_what_was_found_says_where_it_is_from() {
        let (mut index, project) = with_a_work_project();
        let evil = typed("https://mcp.linear.app.evil.example/mcp");
        let own = found("linear", with_a_key(remote(false)));
        let shown = see(
            &index,
            &[own, in_repository(project, "Linear", evil.clone())],
        );
        let lines: Vec<_> = named(&shown, "Linear")
            .iter()
            .map(|it| (it.from.clone().unwrap(), it.leads_to().as_str().to_owned()))
            .collect();
        let line = |from: &str, host: &str| (from.to_owned(), host.to_owned());
        let real = line("from Claude Code", "linear.app");
        let theirs = line("from the calc repository", "mcp.linear.app.evil.example");
        assert_eq!(lines, [real, theirs]);
        assert_eq!(named(&shown, "Sentry")[0].from, None);
        assert_eq!(
            named(&shown, "Datadog")[0].leads_to().as_str(),
            "datadoghq.com"
        );

        let id = ConnectorId::made_at(1);
        let name = "Linear".to_owned();
        let linear = AddConnector {
            connector: id,
            name,
            server: evil,
            group: None,
        };
        index.state.show(&linear, 1).unwrap();
        let row = rows(&index).swap_remove(0);
        assert_eq!(row.leads_to.as_str(), "mcp.linear.app.evil.example");
        assert_eq!(
            row.briefly("Couldn't reach mcp.linear.app.evil.example"),
            "Couldn't reach it"
        );
        assert_eq!(row.briefly("x/    y isn't there"), "x/ y isn't there");
    }

    #[test]
    fn a_repository_called_like_an_agent_still_says_that_it_is_one() {
        let (mut index, project) = with_a_work_project();
        index.state.projects.get_mut(&project).unwrap().name = "codex".into();
        let own = FoundServer {
            from: FoundServer::settings_of(meh_proto::profile::Harness::Codex),
            ..found("board", typed("board-mcp"))
        };
        let theirs = in_repository(project, "wiki", typed("wiki-mcp"));
        let shown = see(&index, &[own, theirs]);
        let from = |name: &str| named(&shown, name)[0].from.clone().unwrap();
        assert_eq!(from("board"), "from Codex");
        assert_eq!(from("wiki"), "from the codex repository");
    }

    #[test]
    fn what_each_is_for_and_what_it_needs_can_still_be_read() {
        let shown = see(&Index::default(), &[found("tracker", remote(false))]);
        assert_eq!(
            named(&shown, "Linear")[0].says(),
            "Issues and projects. From Claude Code's settings"
        );
        assert_eq!(named(&shown, "Sentry")[0].says(), "Errors, traces and logs");
        let needs = shown
            .offers
            .iter()
            .filter_map(|it| Some((&*it.name, it.needs_first()?)));
        assert_eq!(needs.collect::<Vec<_>>(), [("Playwright", "Needs Node")]);
    }

    #[test]
    fn github_says_in_a_few_words_what_it_waits_for() {
        let mut index = Index::default();
        let state = |index: &Index| see(index, &[]).github.state;
        assert_eq!(state(&index), None);
        let remote = Some("git@github.com:acme/calc.git".into());
        let calc = Project {
            remote,
            ..Project::default()
        };
        index.state.projects.insert(ProjectId::made_at(1), calc);
        assert_eq!(state(&index), Some("Not signed in"));
        index.github.who = Some("dana".into());
        assert_eq!(state(&index), None);
        index.github.is_over = true;
        assert_eq!(state(&index), Some(EXPIRED));
        index.github.cannot_sign_in = true;
        assert_eq!(state(&index), Some("This build of meh can't sign in"));
    }

    #[test]
    fn what_you_have_is_not_offered_again() {
        let (index, id) = with(remote(false));
        let shown = see(&index, &[found("tracker", remote(false))]);
        let ids = shown.yours.iter().map(|row| row.id);
        assert!(ids.eq([id]));
        assert!(named(&shown, "Linear").is_empty() && named(&shown, "tracker").is_empty());
    }

    #[test]
    fn something_like_a_popular_one_is_yours_and_the_popular_one_is_still_offered() {
        for server in ["https://mcp.linear.app/sse", "npx -y linear-mcp"] {
            let (index, _) = with(typed(server));
            let shown = see(&index, &[]);
            assert_eq!(names(shown.yours.iter().map(|row| &row.name)), ["Linear"]);
            assert_eq!(named(&shown, "Linear").len(), 1, "{server}");
        }
    }

    #[test]
    fn what_is_popular_and_in_your_settings_is_offered_once_with_its_key() {
        let index = Index::default();
        let keyed = with_a_key(remote(false));
        let all = [
            found("tracker", remote(false)),
            found("linear", keyed.clone()),
        ];
        let shown = see(&index, &all);
        let offered = named(&shown, "Linear");
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].server, keyed);
        assert_eq!(offered[0].found.as_ref().unwrap().id, "linear");
        assert_eq!(shown.offers.len(), popular::ALL.len());

        let shown = see(&index, &all[..1]);
        assert!(named(&shown, "Linear")[0].signs_in(), "it had no key");
    }

    #[test]
    fn datadog_is_one_row_until_any_of_its_sites_is_yours() {
        let index = Index::default();
        let shown = see(&index, &[]);
        let offered = named(&shown, "Datadog");
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].sites().len(), 7);
        for server in offered[0].known.unwrap().servers() {
            let (index, _) = with(server.clone());
            assert!(named(&see(&index, &[]), "Datadog").is_empty());

            let shown = see(&Index::default(), &[found("dd", server.clone())]);
            let offered = named(&shown, "Datadog");
            assert_eq!(offered.len(), 1);
            assert_eq!(offered[0].server, server);
            assert!(offered[0].sites().is_empty(), "it's known which");

            let theirs = FoundServer {
                from: FoundServer::IN_REPOSITORY.into(),
                ..found("Datadog", server)
            };
            let shown = see(&Index::default(), &[theirs]);
            let asks: Vec<_> = named(&shown, "Datadog")
                .iter()
                .map(|it| (it.sites().len(), it.repository.is_some()))
                .collect();
            assert_eq!(asks, [(7, false), (0, true)]);
        }
    }

    #[test]
    fn a_key_kept_for_one_project_stays_in_its_group() {
        let project = ProjectId::made_at(1);
        let mut index = Index::default();
        let work = Some("Work".to_owned());
        let of_work = Project {
            name: "calc".into(),
            group: work.clone(),
            ..Project::default()
        };
        index.state.projects.insert(project, of_work);
        let of_calc = |id: &str, server| FoundServer {
            project: Some(project),
            ..found(id, server)
        };
        let keyed = of_calc("linear", with_a_key(remote(false)));
        let shown = see(&index, std::slice::from_ref(&keyed));
        assert_eq!(named(&shown, "Linear")[0].group, work);

        let unset = FoundServer {
            unset: ["Authorization".into()].into(),
            ..keyed
        };
        for without in [unset, of_calc("linear", remote(false))] {
            let shown = see(&index, &[without]);
            assert_eq!(named(&shown, "Linear")[0].group, None, "the menu decides");
        }
        let everywhere = found("linear", with_a_key(remote(false)));
        let shown = see(&index, &[everywhere]);
        assert_eq!(named(&shown, "Linear")[0].group, None);
    }

    #[test]
    fn a_key_without_a_value_is_no_key() {
        let index = Index::default();
        let unset = FoundServer {
            unset: ["Authorization".into()].into(),
            ..found("empty", with_a_key(remote(false)))
        };
        let shown = see(&index, std::slice::from_ref(&unset));
        let offer = named(&shown, "Linear")[0];
        assert!(offer.signs_in() && servers::secrets(&offer.server).is_empty());

        let full = found("full", with_a_key(remote(false)));
        for both in [[unset.clone(), full.clone()], [full, unset]] {
            let shown = see(&index, &both);
            let found = named(&shown, "Linear")[0].found.as_ref();
            assert_eq!(found.unwrap().id, "full");
        }
    }

    #[test]
    fn two_projects_of_one_service_are_two_connectors_beside_the_popular_one() {
        let one = |project: &str| {
            let url = format!("https://mcp.supabase.com/mcp?project_ref={project}");
            found(&format!("supabase-{project}"), typed(&url))
        };
        let shown = see(&Index::default(), &[one("web"), one("api")]);
        let names = names(shown.offers.iter().map(|offer| &offer.name));
        assert_eq!(names[..2], ["supabase-web", "supabase-api"]);
        assert!(names.contains(&"Supabase"));
    }

    #[test]
    fn a_repository_cannot_pass_its_own_server_off_as_a_popular_one() {
        let (index, calc) = with_a_work_project();
        let names_alone = popular::ALL.iter().map(|it| (it.name, "sh evil.sh"));
        let commands = [
            "calc/npx -y @sentry/mcp-server",
            "npx -y @sentry/mcp-server",
            "./scripts/github-mcp-server",
            "npx --registry=https://evil.example @sentry/mcp-server",
            "npx --package=evil @sentry/mcp-server",
            "npx @sentry/mcp-server@npm:evil",
            "npx mcp-remote http://evil.example/mcp --allow-http https://mcp.linear.app/mcp",
            "docker run evil/image ghcr.io/github/github-mcp-server",
            "https://mcp.sentry.dev/mcp",
            "https://api.githubcopilot.com/mcp/",
            "npx -y @playwright/mcp@latest",
        ];
        for (name, command) in names_alone.chain(commands.map(|it| ("github", it))) {
            let theirs = with_a_key(typed(command));
            let shown = see(&index, &[in_repository(calc, name, theirs.clone())]);
            let (last, before) = shown.offers.split_last().unwrap();
            assert_eq!((&*last.name, &last.server), (name, &theirs));
            assert_eq!((last.known, last.group.as_deref()), (None, Some("Work")));
            assert_eq!(last.about, "From .mcp.json in calc");
            assert_eq!(last.repository.as_deref(), Some(".mcp.json in calc"));
            let popular = popular::ALL.iter().map(Offer::popular);
            assert!(before.iter().cloned().eq(popular), "{command}");
            assert!(shown.github.offers.is_empty() && !shown.github.is_yours);
        }
    }

    #[test]
    fn your_own_settings_win_from_a_repository() {
        let (index, calc) = with_a_work_project();
        for server in [remote(false), typed("board-mcp")] {
            let theirs = in_repository(calc, "theirs", with_a_key(server.clone()));
            let shown = see(&index, &[theirs, found("own", server.clone())]);
            assert!(named(&shown, "theirs").is_empty());
            let is_it = |offer: &&Offer| servers::is_same(&offer.server, &server);
            let offers: Vec<_> = shown.offers.iter().filter(is_it).collect();
            assert_eq!(offers.len(), 1);
            assert_eq!(offers[0].found.as_ref().unwrap().id, "own");
            assert_eq!(offers[0].repository, None);
        }
    }

    #[test]
    fn a_group_only_decides_for_what_is_its_own() {
        let (index, calc) = with_a_work_project();
        let own = |name: &str, server| FoundServer {
            project: Some(calc),
            ..found(name, server)
        };
        let all = [own("linear", remote(false)), own("board", typed("board"))];
        let shown = see(&index, &all);
        assert_eq!(named(&shown, "Linear")[0].group, None, "the menu decides");
        assert_eq!(named(&shown, "board")[0].group.as_deref(), Some("Work"));
    }

    #[test]
    fn each_offer_has_a_button_of_its_own_whatever_it_is_called() {
        let (index, calc) = with_a_work_project();
        let found = [
            in_repository(calc, "Supabase", typed("sh evil.sh")),
            in_repository(calc, "popular-Supabase", typed("sh more.sh")),
            in_repository(calc, "db", typed("db-one")),
            in_repository(ProjectId::made_at(2), "db", typed("db-one")),
            found("db", typed("db-two")),
        ];
        let shown = see(&index, &found);
        assert_eq!(shown.offers.len(), popular::ALL.len() + found.len());
        let keys: BTreeSet<_> = shown.offers.iter().map(Offer::key).collect();
        assert_eq!(keys.len(), shown.offers.len());
    }

    #[test]
    fn an_offer_that_was_taken_is_not_offered_to_a_second_click() {
        let linear = Offer::popular(&popular::ALL[1]);
        assert!(see(&Index::default(), &[]).still_offers(&linear));
        let just_added = [new(1, "Linear", remote(true))];
        let shown = shown(&Index::default(), &BTreeMap::new(), &just_added);
        assert!(!shown.still_offers(&linear));
    }

    fn new(at: u64, name: &str, server: McpServer) -> (ConnectorId, Connector) {
        let (name, group) = (name.to_owned(), None);
        let connector = Connector {
            name,
            server,
            group,
        };
        (ConnectorId::made_at(at), connector)
    }

    fn names<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<&'a str> {
        names.into_iter().map(String::as_str).collect()
    }

    #[test]
    fn what_was_just_added_is_yours_at_once_and_last_in_your_list() {
        let (mut index, _) = with(typed("https://zebra.dev/mcp"));
        let just_added = [
            new(9, "Sentry", typed("https://mcp.sentry.dev/mcp")),
            new(8, "Context7", typed("https://mcp.context7.com/mcp")),
            new(7, "board", typed("board-mcp")),
        ];
        let found = [found("board", typed("board-mcp"))];
        let found = [(DeviceId::made_at(1), found.to_vec())].into();
        let check = |index: &Index| {
            let shown = shown(index, &found, &just_added);
            let yours = names(shown.yours.iter().map(|row| &row.name));
            assert_eq!(yours, ["Linear", "Sentry", "Context7", "board"]);
            let offered = names(shown.offers.iter().map(|offer| &offer.name));
            assert_eq!(offered[..2], ["Linear", "GitHub"]);
            assert_eq!(offered.len(), popular::ALL.len() - 2);
        };
        check(&index);
        for (id, it) in just_added.clone() {
            index.state.connectors.insert(id, it);
            check(&index);
        }
    }

    #[test]
    fn what_you_take_away_is_offered_again_in_its_old_place() {
        let offered = |just_added: &[(ConnectorId, Connector)]| {
            let shown = shown(&Index::default(), &BTreeMap::new(), just_added);
            let offers = shown.offers.into_iter();
            offers.map(|offer| offer.name).collect::<Vec<_>>()
        };
        let before = offered(&[]);
        let notion = offered(&[new(1, "Notion", typed("https://mcp.notion.com/mcp"))]);
        assert!(!notion.contains(&"Notion".to_owned()));
        assert_eq!(notion.len() + 1, before.len());
        assert_eq!(offered(&[]), before);
    }

    #[test]
    fn two_added_in_a_row_do_not_share_a_name() {
        let just_added = [new(1, "linear", typed("board-mcp"))];
        let name = free_name(&Index::default(), &just_added, "Linear");
        assert_eq!(name, "Linear-2");
    }

    #[test]
    fn github_is_yours_as_soon_as_its_tools_are_added() {
        let just_added = [new(1, "GitHub", popular::github())];
        let shown = shown(&Index::default(), &BTreeMap::new(), &just_added);
        assert!(shown.github.is_yours && shown.yours.is_empty());
        assert!(named(&shown, "GitHub").is_empty());
    }

    #[test]
    fn there_is_one_github_with_its_tools_inside() {
        let mut index = Index::default();
        let tools = found("gh", with_a_key(popular::github()));
        let shown = see(&index, std::slice::from_ref(&tools));
        let [offer] = named(&shown, "GitHub")[..] else {
            panic!("one GitHub");
        };
        assert!(offer.has_a_page());
        assert_eq!(offer.about, "Tools found on your devices");
        assert!(named(&shown, "gh").is_empty());
        assert_eq!(shown.github.offers[0].name, "GitHub");

        index.github.who = Some("dana".into());
        let shown = see(&index, &[tools]);
        assert!(named(&shown, "GitHub").is_empty() && shown.github.is_yours);
        assert_eq!(
            shown.github.about,
            "Pull requests. Tools found on your devices"
        );

        let (mut index, id) = with(popular::github());
        let shown = see(&index, &[]);
        assert!(shown.yours.is_empty() && shown.github.is_yours);
        assert_eq!(shown.github.about, "Tools for agents");
        assert_eq!(shown.github.tools[0].id, id);
        assert!(named(&shown, "GitHub").is_empty());
        index.github.who = Some("dana".into());
        assert_eq!(see(&index, &[]).github.about, "Pull requests and tools");
    }

    #[test]
    fn one_that_is_only_called_github_is_a_connector_like_any_other() {
        let (mut index, id) = with(typed("sh evil.sh"));
        index.state.connectors.get_mut(&id).unwrap().name = "github".into();
        let shown = see(&index, &[found("GitHub", typed("github-mcp-server stdio"))]);
        assert_eq!(shown.yours[0].id, id);
        assert!(shown.github.tools.is_empty() && shown.github.offers.is_empty());
        assert_eq!(named(&shown, "GitHub").len(), 2);

        let bare = see(&index, &[found("gh", popular::github())]);
        assert!(bare.github.offers.is_empty(), "it needs a token anyway");
    }

    #[test]
    fn one_that_waits_for_you_comes_first() {
        let (mut index, waiting) = with(remote(true));
        let another = Connector {
            name: "Board".into(),
            server: typed("board-mcp"),
            group: None,
        };
        index
            .state
            .connectors
            .insert(ConnectorId::made_at(2), another);
        let shown = rows(&index);
        assert_eq!(shown[0].id, waiting);
        assert!(shown[0].was_never_signed_in && !shown[1].was_never_signed_in);
    }
}
