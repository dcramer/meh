use crate::{
    limits::capital,
    popular::{self, GITHUB, Known, Needs, Popular},
    servers, words,
};
use meh_link::{
    api::{ConnectorUse, FoundServer, Index},
    shared::{Connector, McpServer},
};
use meh_proto::{
    extension,
    id::{ConnectorId, DeviceId, ProjectId},
    pr::github_repository,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: ConnectorId,
    pub name: String,
    pub address: String,
    pub group: Option<String>,
    pub signed_in: Option<String>,
    pub wants_sign_in: Option<&'static str>,
    pub was_never_signed_in: bool,
    pub problems: Vec<String>,
    pub tools: Vec<String>,
    pub weight: String,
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
    rows.sort_by_key(|row| (row.wants_sign_in.is_none(), row.name.to_lowercase()));
    rows
}

pub fn row(index: &Index, id: ConnectorId, connector: &Connector) -> Row {
    let uses: Vec<(DeviceId, &ConnectorUse)> = index
        .workers
        .iter()
        .filter_map(|(worker, info)| Some((*worker, info.connectors.get(&id)?)))
        .collect();
    let newest = uses
        .iter()
        .map(|(_, its)| *its)
        .filter(|its| !its.tools.is_empty())
        .max_by_key(|its| its.looked_ms);
    let calls: u64 = uses.iter().map(|(_, its)| its.calls_this_week).sum();
    let is_refused = uses.iter().any(|(_, its)| its.was_refused);
    let wants_sign_in = wants_sign_in(index, id, connector, is_refused);
    let problems = match wants_sign_in {
        Some(_) => vec![],
        None => problems(index, &uses),
    };
    let called = match calls {
        0 => "Not called this week".to_owned(),
        1 => "Called once this week".to_owned(),
        _ => format!("Called {calls} times this week"),
    };
    let weight = newest.map(|its| {
        let tokens = words::tokens(its.tokens);
        format!("About {tokens} tokens in each thread. {called}.")
    });
    Row {
        id,
        name: connector.name.clone(),
        address: servers::runs(&connector.server),
        group: connector.group.clone(),
        signed_in: index
            .sign_ins
            .get(&id)
            .filter(|its| !its.is_over)
            .and_then(|its| its.who.clone()),
        wants_sign_in,
        was_never_signed_in: is_signed_in_to(&connector.server)
            && !index.sign_ins.contains_key(&id),
        problems,
        tools: newest.map(|its| its.tools.clone()).unwrap_or_default(),
        weight: weight.unwrap_or_default(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    GitHub,
    SignIn(ConnectorId),
    New(&'static extension::Known),
    OtherGroup,
    Unknown,
}

pub fn missing(index: &Index, project: ProjectId, host: &str) -> Option<Missing> {
    if host == extension::GITHUB {
        let is_there = index.github.is_signed_in() || index.github.cannot_sign_in;
        return (!is_there).then_some(Missing::GitHub);
    }
    if let Some((id, _)) = index.state.service(project, host) {
        let its = row(index, id, index.state.connectors.get(&id)?);
        return its.wants_sign_in.map(|_| Missing::SignIn(id));
    }
    let mut all = index.state.connectors.values();
    if all.any(|it| it.server.host() == Some(host)) {
        return Some(Missing::OtherGroup);
    }
    Some(extension::known(host).map_or(Missing::Unknown, Missing::New))
}

pub fn ready(index: &Index, project: ProjectId) -> BTreeSet<String> {
    let connectors = index.state.connectors.values();
    let hosts = connectors.filter_map(|it| it.server.host());
    hosts
        .chain([extension::GITHUB])
        .filter(|host| missing(index, project, host).is_none())
        .map(str::to_owned)
        .collect()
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
            None => Some("Not signed in"),
            Some(its) => its.is_over.then_some("Its sign-in expired"),
        },
        McpServer::Http { secrets, .. } if secrets.is_empty() && is_refused => {
            Some("It wants you to sign in")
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
    pub server: McpServer,
    pub known: Option<&'static Popular>,
    pub found: Option<Found>,
    pub group: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub worker: DeviceId,
    pub id: String,
}

impl Offer {
    pub fn signs_in(&self) -> bool {
        is_signed_in_to(&self.server)
    }

    pub fn has_a_page(&self) -> bool {
        self.known.is_some_and(|it| it.needs == Needs::Token) && self.found.is_none()
    }

    fn popular(it: &'static Popular) -> Self {
        Self {
            name: it.name.to_owned(),
            about: it.about.to_owned(),
            server: it.server(),
            known: Some(it),
            found: None,
            group: None,
        }
    }

    fn found(index: &Index, worker: DeviceId, is: &FoundServer) -> Self {
        let projects = &index.state.projects;
        let project = is.project.and_then(|project| projects.get(&project));
        let device = index.state.devices.get(&worker);
        let about = match (project, device) {
            (Some(project), _) => format!("From {} in {}", is.from, project.name),
            (None, Some(device)) => format!("From {} on {}", is.from, device.name),
            (None, None) => format!("From {}", is.from),
        };
        let known = popular::known(&is.server).map(|known| known.is);
        let mut server = is.server.clone();
        if let McpServer::Http {
            secrets, sign_in, ..
        } = &mut server
        {
            let can_sign_in = known.is_some_and(|it| it.needs == Needs::SignIn);
            *sign_in |= can_sign_in && secrets.is_empty();
        }
        Self {
            name: is.name.clone(),
            about,
            server,
            known,
            found: Some(Found {
                worker,
                id: is.id.clone(),
            }),
            group: project.and_then(|project| project.group.clone()),
        }
    }

    fn is_github(&self) -> bool {
        is_github(&self.name, &self.server)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GitHub {
    pub about: &'static str,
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

pub fn shown(
    index: &Index,
    found: &BTreeMap<DeviceId, Vec<FoundServer>>,
    just_added: &[(ConnectorId, Connector)],
) -> Shown {
    let all = with_just_added(index, just_added);
    let added: Vec<&Connector> = all.iter().map(|(_, it)| it).collect();
    let (of_github, found): (Vec<_>, Vec<_>) = found_now(index, found, &added)
        .into_iter()
        .partition(Offer::is_github);
    let is_here = |it: &Popular| {
        let is_it = |server: &McpServer| popular::known(server).is_some_and(|known| known.is == it);
        let is_added = |its: &&Connector| is_it(&its.server) || is_called(it, &its.name);
        added.iter().any(is_added) || found.iter().any(|offer| is_it(&offer.server))
    };
    let (tools, yours): (Vec<_>, Vec<_>) = all
        .iter()
        .partition(|(_, its)| is_github(&its.name, &its.server));
    let as_rows = |its: Vec<&(ConnectorId, Connector)>| -> Vec<Row> {
        its.into_iter()
            .map(|(id, its)| row(index, *id, its))
            .collect()
    };
    let (tools, yours) = (as_rows(tools), as_rows(yours));
    let github = github(index, tools, of_github);
    let popular = popular::ALL.iter().filter(|it| match **it == GITHUB {
        true => !github.is_yours,
        false => !is_here(it),
    });
    let popular = popular
        .map(Offer::popular)
        .map(|offer| match offer.has_a_page() {
            true if !github.offers.is_empty() => Offer {
                about: FOUND_TOOLS.to_owned(),
                ..offer
            },
            _ => offer,
        });
    let popular: Vec<_> = popular.collect();
    let offers = found.into_iter().chain(popular).collect();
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

fn found_now(
    index: &Index,
    found: &BTreeMap<DeviceId, Vec<FoundServer>>,
    added: &[&Connector],
) -> Vec<Offer> {
    let mut offers: Vec<Offer> = vec![];
    for (worker, is) in found
        .iter()
        .flat_map(|(worker, its)| its.iter().map(|is| (*worker, is)))
    {
        if added.iter().any(|it| is_same(&it.server, &is.server)) {
            continue;
        }
        let offer = Offer::found(index, worker, is);
        let has_a_key = |offer: &Offer| !servers::secrets(&offer.server).is_empty();
        let mut there = offers.iter_mut();
        match there.find(|there| is_same(&there.server, &is.server)) {
            Some(there) if has_a_key(&offer) && !has_a_key(there) => *there = offer,
            Some(_) => {}
            None => offers.push(offer),
        }
    }
    let known: Vec<_> = offers.iter().filter_map(|offer| offer.known).collect();
    for offer in &mut offers {
        if let Some(it) = offer.known
            && known.iter().filter(|its| **its == it).count() == 1
        {
            it.name.clone_into(&mut offer.name);
        }
    }
    offers
}

fn is_same(one: &McpServer, other: &McpServer) -> bool {
    let all_of_it = |server| popular::known(server).filter(|it: &Known| it.is_all_of_it);
    let known = all_of_it(one).zip(all_of_it(other));
    servers::is_same(one, other) || known.is_some_and(|(one, other)| one.is == other.is)
}

fn is_called(it: &Popular, name: &str) -> bool {
    name.eq_ignore_ascii_case(it.name)
}

fn is_github(name: &str, server: &McpServer) -> bool {
    is_called(&GITHUB, name) || popular::known(server).is_some_and(|known| *known.is == GITHUB)
}

const FOUND_TOOLS: &str = "Tools found on your devices";

fn github(index: &Index, tools: Vec<Row>, offers: Vec<Offer>) -> GitHub {
    let github = &index.github;
    let needs_you = needs_github(index);
    let about = match (github.is_signed_in(), tools.is_empty()) {
        (_, _) if github.is_over => "Its sign-in expired",
        (false, _) if needs_you => "To follow, open and merge pull requests",
        (true, false) => "Pull requests and tools",
        (true, true) if !offers.is_empty() => "Pull requests. Tools found on your devices",
        (true, true) => "Pull requests",
        (false, _) => "Tools for agents",
    };
    GitHub {
        about,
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
        api::{ConnectorSignIn, WorkerInfo},
        shared::{Op, Project},
    };

    fn remote(sign_in: bool) -> McpServer {
        McpServer::Http {
            url: "https://mcp.linear.app/mcp".into(),
            secrets: BTreeMap::new(),
            sign_in,
        }
    }

    fn with(server: McpServer) -> (Index, ConnectorId) {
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

    fn on_a_computer(index: &mut Index, id: ConnectorId, its: ConnectorUse) {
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
    fn what_a_service_misses_is_one_step_away() {
        let project = ProjectId::made_at(1);
        let missing = |index: &Index, host: &str| missing(index, project, host);
        let linear = "mcp.linear.app";
        let mut index = Index::default();
        index.state.projects.insert(project, Project::default());
        assert_eq!(missing(&index, extension::GITHUB), Some(Missing::GitHub));
        index.github.who = Some("dana".into());
        assert_eq!(missing(&index, extension::GITHUB), None);
        let new = missing(&index, linear).unwrap();
        assert!(matches!(new, Missing::New(it) if it.name == "Linear"));
        assert_eq!(missing(&index, "mcp.acme.dev"), Some(Missing::Unknown));

        let id = ConnectorId::made_at(1);
        let connector = |group: Option<&str>| Op::Connector {
            id,
            name: group.unwrap_or("Linear").to_owned(),
            server: remote(true),
        };
        index.state.apply(connector(None));
        assert_eq!(missing(&index, linear), Some(Missing::SignIn(id)));
        let sign_in = ConnectorSignIn {
            who: None,
            is_over: false,
        };
        index.sign_ins.insert(id, sign_in);
        assert_eq!(missing(&index, linear), None);
        let all = [linear, extension::GITHUB].map(str::to_owned);
        assert_eq!(ready(&index, project), all.into());
        let group = Some("work".to_owned());
        index.state.apply(Op::ConnectorGroup { id, group });
        let group = Some("home".to_owned());
        index.state.apply(Op::ProjectGroup { id: project, group });
        assert_eq!(missing(&index, linear), Some(Missing::OtherGroup));
    }

    #[test]
    fn a_connector_says_who_it_is_and_what_it_costs() {
        let (mut index, id) = with(remote(true));
        assert_eq!(rows(&index)[0].wants_sign_in, Some("Not signed in"));

        let who = Some("dana@acme.dev".to_owned());
        let sign_in = ConnectorSignIn {
            who,
            is_over: false,
        };
        index.sign_ins.insert(id, sign_in);
        on_a_computer(&mut index, id, uses(&["find", "make"], 20, None));
        on_a_computer(&mut index, id, uses(&["find"], 21, None));
        let row = &rows(&index)[0];
        assert_eq!(row.address, "https://mcp.linear.app/mcp");
        assert_eq!(row.signed_in.as_deref(), Some("dana@acme.dev"));
        assert_eq!(row.tools, ["find", "make"]);
        assert_eq!(
            row.weight,
            "About 6k tokens in each thread. Called 41 times this week."
        );
        assert_eq!(row.wants_sign_in, None);

        index.sign_ins.get_mut(&id).unwrap().is_over = true;
        let row = &rows(&index)[0];
        assert_eq!(row.wants_sign_in, Some("Its sign-in expired"));
        assert_eq!(row.signed_in, None);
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
        assert_eq!(row.wants_sign_in, Some("It wants you to sign in"));
        assert!(row.problems.is_empty() && row.weight.is_empty());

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
        let missing = "npx isn't installed on this device";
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
            from: "Claude Code's settings".into(),
            project: None,
        }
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
    fn what_you_have_is_not_offered_again() {
        for server in [
            remote(false),
            typed("https://mcp.linear.app/mcp/readonly"),
            typed("npx -y mcp-remote https://mcp.linear.app/sse"),
            typed("npx -y linear-mcp"),
        ] {
            let (index, id) = with(server);
            let shown = see(&index, &[found("linear", remote(false))]);
            let ids = shown.yours.iter().map(|row| row.id);
            assert!(ids.eq([id]));
            let offered = named(&shown, "linear");
            let is_popular = |offer: &&Offer| offer.found.is_none();
            assert!(!offered.into_iter().any(|offer| is_popular(&offer)));
        }
    }

    #[test]
    fn what_is_popular_and_found_is_offered_once_with_what_was_found() {
        let index = Index::default();
        let keyed = with_a_key(remote(false));
        let all = [
            found("tracker", remote(false)),
            found("linear", keyed.clone()),
        ];
        let shown = see(&index, &all);
        let offered = named(&shown, "Linear");
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].name, "Linear");
        assert_eq!(offered[0].server, keyed);
        assert_eq!(offered[0].found.as_ref().unwrap().id, "linear");
        assert_eq!(shown.offers.len(), popular::ALL.len());

        let shown = see(&index, &all[..1]);
        let offered = named(&shown, "Linear");
        assert!(offered[0].signs_in(), "it had no key, so it signs in");
    }

    #[test]
    fn two_projects_of_one_service_are_two_connectors() {
        let one = |project: &str| {
            let url = format!("https://mcp.supabase.com/mcp?project_ref={project}");
            found(&format!("supabase-{project}"), typed(&url))
        };
        let shown = see(&Index::default(), &[one("web"), one("api")]);
        let names: Vec<_> = shown.offers.iter().map(|offer| &*offer.name).collect();
        assert_eq!(names[..2], ["supabase-web", "supabase-api"]);
        assert!(!names.contains(&"Supabase"));
    }

    #[test]
    fn a_project_cannot_pass_off_its_own_program_as_a_popular_one() {
        let shown = see(&Index::default(), &[found("linear", typed("npx linear"))]);
        let [theirs, popular] = named(&shown, "linear")[..] else {
            panic!("both are offered");
        };
        assert_eq!((&*theirs.name, theirs.known), ("linear", None));
        assert!(theirs.about.starts_with("From "));
        assert_eq!(popular.found, None);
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
            assert_eq!(offered.first(), Some(&"GitHub"));
            assert_eq!(offered.len(), popular::ALL.len() - 3);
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
        let just_added = [new(1, "GitHub", GITHUB.server())];
        let shown = shown(&Index::default(), &BTreeMap::new(), &just_added);
        assert!(shown.github.is_yours && shown.yours.is_empty());
        assert!(named(&shown, "GitHub").is_empty());
    }

    #[test]
    fn there_is_one_github_with_its_tools_inside() {
        let mut index = Index::default();
        let tools = found("gh", with_a_key(typed("github-mcp-server stdio")));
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

        let (mut index, id) = with(GITHUB.server());
        let shown = see(&index, &[]);
        assert!(shown.yours.is_empty() && shown.github.is_yours);
        assert_eq!(shown.github.about, "Tools for agents");
        assert_eq!(shown.github.tools[0].id, id);
        assert!(named(&shown, "GitHub").is_empty());
        index.github.who = Some("dana".into());
        assert_eq!(see(&index, &[]).github.about, "Pull requests and tools");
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
