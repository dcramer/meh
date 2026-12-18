use crate::{limits::capital, servers, words};
use meh_link::{
    api::{ConnectorUse, FoundServer, Index},
    shared::{Connector, McpServer},
};
use meh_proto::{
    extension::{GITHUB, Known, known},
    id::{ConnectorId, DeviceId, ProjectId},
    pr::github_repository,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: ConnectorId,
    pub name: String,
    pub address: String,
    pub signed_in: Option<String>,
    pub wants_sign_in: Option<&'static str>,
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
    rows.sort_by_key(|row| row.name.to_lowercase());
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
        signed_in: index
            .sign_ins
            .get(&id)
            .filter(|its| !its.is_over)
            .and_then(|its| its.who.clone()),
        wants_sign_in,
        problems,
        tools: newest.map(|its| its.tools.clone()).unwrap_or_default(),
        weight: weight.unwrap_or_default(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    GitHub,
    SignIn(ConnectorId),
    New(&'static Known),
    OtherGroup,
    Unknown,
}

pub fn missing(index: &Index, project: ProjectId, host: &str) -> Option<Missing> {
    if host == GITHUB {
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
    Some(known(host).map_or(Missing::Unknown, Missing::New))
}

pub fn ready(index: &Index, project: ProjectId) -> BTreeSet<String> {
    let connectors = index.state.connectors.values();
    let hosts = connectors.filter_map(|it| it.server.host());
    hosts
        .chain([GITHUB])
        .filter(|host| missing(index, project, host).is_none())
        .map(str::to_owned)
        .collect()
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
pub struct Found {
    pub worker: DeviceId,
    pub is: FoundServer,
    pub about: String,
    pub group: Option<String>,
}

pub fn to_import(index: &Index, found: &BTreeMap<DeviceId, Vec<FoundServer>>) -> Vec<Found> {
    let mut seen: Vec<&McpServer> = index
        .state
        .connectors
        .values()
        .map(|connector| &connector.server)
        .collect();
    let mut all = vec![];
    for (worker, its) in found {
        for is in its {
            if seen
                .iter()
                .any(|server| servers::is_same(server, &is.server))
            {
                continue;
            }
            seen.push(&is.server);
            all.push(describe(index, *worker, is));
        }
    }
    all
}

fn describe(index: &Index, worker: DeviceId, is: &FoundServer) -> Found {
    let projects = &index.state.projects;
    let project = is.project.and_then(|project| projects.get(&project));
    let device = index.state.devices.get(&worker);
    let about = match (project, device) {
        (Some(project), _) => format!("{} in {}", is.from, project.name),
        (None, Some(device)) => format!("{} on {}", is.from, device.name),
        (None, None) => is.from.clone(),
    };
    Found {
        worker,
        is: is.clone(),
        about,
        group: project.and_then(|project| project.group.clone()),
    }
}

pub fn free_name(index: &Index, name: &str) -> String {
    let connectors = index.state.connectors.values();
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
        assert_eq!(missing(&index, GITHUB), Some(Missing::GitHub));
        index.github.who = Some("dana".into());
        assert_eq!(missing(&index, GITHUB), None);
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
        let all = [linear, GITHUB].map(str::to_owned);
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

    #[test]
    fn what_is_found_is_offered_once_and_not_when_it_is_here_already() {
        let (index, _) = with(remote(true));
        let found = |name: &str, server| FoundServer {
            id: name.into(),
            name: name.into(),
            server,
            from: "Claude Code's settings".into(),
            project: None,
        };
        let command = McpServer::Command {
            command: "github-mcp".into(),
            args: vec![],
            secrets: vec!["TOKEN".into()],
        };
        let bare = McpServer::Command {
            command: "github-mcp".into(),
            args: vec![],
            secrets: vec![],
        };
        let all = [
            (
                DeviceId::made_at(1),
                vec![found("linear", remote(false)), found("github", command)],
            ),
            (DeviceId::made_at(2), vec![found("github", bare)]),
        ];
        let offered = to_import(&index, &all.into());
        let names: Vec<_> = offered.iter().map(|it| it.is.name.as_str()).collect();
        assert_eq!(names, ["github"]);
        assert_eq!(offered[0].about, "Claude Code's settings");
        assert_eq!(free_name(&index, "linear"), "linear-2");
    }
}
