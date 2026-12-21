pub mod calls;
mod page;
mod source;
pub mod tools;
mod way_in;

use crate::{
    extensions::name_of,
    limits::capital,
    now_ms,
    servers::{self, LeadsTo},
    words,
};
use meh_link::{
    api::{
        Index,
        connectors::{self as api, ConnectorState, Needs, OfferFrom, Trouble},
    },
    shared::{Connector, For, McpServer, Whose},
};
use meh_proto::{
    extension::{Account, ExtensionId, Kept},
    id::{ConnectorId, DeviceId, ProjectId},
};
pub use page::{FailedOn, failed_on, scopes, used};
pub use source::{Source, by_source};
pub use way_in::{Act, WayIn};
use way_in::{CANT_SIGN_IN, cant_sign_in, in_the_menu, way_in};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: Whose,
    pub name: String,
    pub address: String,
    pub leads_to: LeadsTo,
    pub host: Option<String>,
    pub site: Option<String>,
    pub known_as: Option<String>,
    pub only_for: Option<String>,
    pub way_in: WayIn,
    pub in_the_menu: Vec<Act>,
    pub wants_sign_in: Option<&'static str>,
    pub was_never_signed_in: bool,
    pub takes_a_token: bool,
    pub token_made_at: Option<String>,
    pub problems: Vec<String>,
    pub problem_everywhere: Option<String>,
    pub is_on_the_device: bool,
    pub has_answered: bool,
    pub is_being_tried: bool,
    pub page: String,
}

pub const GITHUB: &str = "GitHub";
pub const GITHUBS_SITE: &str = "github.com";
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

pub fn rows(index: &Index) -> Vec<Row> {
    let connectors = index.state.connectors.iter();
    let mut rows: Vec<_> = connectors.map(|(id, it)| row(index, *id, it)).collect();
    rows.sort_by_key(|row| (!row.waits_for_you(), row.name.to_lowercase()));
    rows
}

pub fn rows_of(index: &Index, project: ProjectId) -> Vec<(Row, String)> {
    let its = index.state.projects.get(&project);
    let its = its.into_iter().flat_map(|its| &its.connectors);
    let its = its.filter_map(|id| {
        let connector = index.state.connectors.get(id)?;
        let is_for = match connector.is_for {
            For::Project(_) => "Only here".to_owned(),
            ref other => used_by(index, other),
        };
        Some((row(index, *id, connector), is_for))
    });
    let mut rows: Vec<_> = its.collect();
    rows.sort_by_key(|(row, _)| row.name.to_lowercase());
    rows
}

pub fn used_by(index: &Index, is_for: &For) -> String {
    let name = is_for.name(&index.state);
    name.unwrap_or_else(|| "Every project".to_owned())
}

pub fn state(index: &Index, whose: Whose) -> Option<&ConnectorState> {
    match whose {
        Whose::Connector(id) => index.connectors.get(&id),
        Whose::Extension(id) => index.services.get(id.as_str()),
    }
}

pub fn is_signed_in(index: &Index, id: ExtensionId) -> bool {
    match state(index, id.into()) {
        Some(state) => matches!(state.way_in, api::WayIn::SignedIn { .. }),
        None => index.state.is_signed_in(id),
    }
}

pub fn row_of(index: &Index, whose: Whose) -> Option<Row> {
    match whose {
        Whose::Connector(id) => Some(row(index, id, index.state.connectors.get(&id)?)),
        Whose::Extension(id) => {
            let kept = index.state.extensions.get(id.as_str())?;
            let server = index.state.signs_in_to(id)?;
            let its = Connector {
                name: name_of(&index.state, id),
                server,
                is_for: For::Every,
            };
            Some(drawn(index, whose, &its, kept.account().as_ref()))
        }
    }
}

pub fn for_agents(index: &Index, id: ExtensionId, its: &Row) -> &'static str {
    let kept = index.state.extensions.get(id.as_str());
    let needs_its_account = kept.is_some_and(Kept::needs_its_account);
    if !index.state.has_on(id.as_str()) {
        "Off"
    } else if needs_its_account && its.wants_sign_in.is_some() {
        ""
    } else {
        "In every project"
    }
}

pub fn row(index: &Index, id: ConnectorId, connector: &Connector) -> Row {
    drawn(index, id.into(), connector, None)
}

fn drawn(index: &Index, id: Whose, connector: &Connector, account: Option<&Account>) -> Row {
    let state = state(index, id).cloned();
    let state = state.unwrap_or_else(|| unheard_of(index, id, connector));
    let way_in = way_in(index, connector, account, &state, now_ms());
    let was_never_signed_in =
        matches!(state.way_in, api::WayIn::NotSignedIn) && !state.has_answered;
    let is_on_the_device = connector.server.is_on_the_device();
    let everywhere = |its: &&Trouble| its.on.is_empty() || !is_on_the_device;
    let everywhere = state.trouble.iter().find(everywhere);
    Row {
        id,
        name: connector.name.clone(),
        address: servers::runs(&connector.server),
        host: servers::host_alone(&connector.server),
        only_for: connector.is_for.name(&index.state),
        in_the_menu: in_the_menu(&state, &way_in),
        wants_sign_in: wants_sign_in(&state, account),
        was_never_signed_in,
        takes_a_token: way_in::takes_a_token(&state),
        token_made_at: way_in::token_made_at(&state),
        problems: problems(index, &state.trouble),
        problem_everywhere: everywhere.map(|its| capital(&its.what)),
        is_on_the_device,
        has_answered: state.has_answered,
        is_being_tried: state.is_being_tried,
        leads_to: state.leads_to,
        site: state.site,
        known_as: state.known_as,
        page: state.page,
        way_in,
    }
}

fn unheard_of(index: &Index, id: Whose, connector: &Connector) -> ConnectorState {
    let is_signed_in = match id {
        Whose::Connector(id) => index.sign_ins.contains_key(&id),
        Whose::Extension(id) => index.state.is_signed_in(id),
    };
    let signs_in = matches!(connector.server, McpServer::Http { sign_in: true, .. });
    ConnectorState {
        way_in: match (signs_in, is_signed_in) {
            (false, _) => api::WayIn::Nothing,
            (true, false) => api::WayIn::NotSignedIn,
            (true, true) => api::WayIn::SignedIn {
                who: None,
                since_ms: None,
            },
        },
        leads_to: LeadsTo::just_as_it_is(&connector.server),
        ..ConnectorState::default()
    }
}

fn wants_sign_in(state: &ConnectorState, account: Option<&Account>) -> Option<&'static str> {
    match state.way_in {
        api::WayIn::NotSignedIn | api::WayIn::SignedOut if cant_sign_in(account) => {
            Some(CANT_SIGN_IN)
        }
        api::WayIn::NotSignedIn => Some("Not signed in"),
        api::WayIn::SignedOut => Some("Signed out"),
        api::WayIn::Expired { .. } => Some(EXPIRED),
        api::WayIn::TurnedAway => Some(match way_in::takes_a_token(state) {
            true => "Needs a token",
            false => "Needs sign-in",
        }),
        _ => None,
    }
}

fn problems(index: &Index, trouble: &[Trouble]) -> Vec<String> {
    let is_only_computer = index.workers.len() < 2;
    let name = |id: &DeviceId| {
        let device = index.state.devices.get(id);
        device.map_or_else(String::new, |device| device.name.clone())
    };
    let words = trouble.iter().map(|its| {
        let names: Vec<_> = its.on.iter().map(name).collect();
        match is_only_computer || names.is_empty() {
            true if its.names_a_program => its.what.clone(),
            true => capital(&its.what),
            false => format!("On {}, {}", words::all(&names), its.what),
        }
    });
    words.collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub is: api::Offer,
    pub source: Option<Source>,
    pub place: Option<String>,
    pub only_for: Option<String>,
}

impl Offer {
    fn of(index: &Index, is: &api::Offer) -> Self {
        let place = match &is.from {
            OfferFrom::Settings { of, on, project } => {
                let file = format!("{}'s settings", servers::readable(of));
                Some(place(index, &file, *on, *project))
            }
            OfferFrom::Repository { file, on, project } => {
                Some(place(index, &servers::readable(file), *on, *project))
            }
            OfferFrom::Known | OfferFrom::Unknown => None,
        };
        let source = is.is_found().then(|| Source::of(index, &is.from));
        let is_for = is.is_for.as_ref();
        Self {
            only_for: is_for.and_then(|is_for| is_for.name(&index.state)),
            is: is.clone(),
            source,
            place,
        }
    }

    pub fn brings_its_key_from(&self) -> Option<String> {
        match &self.is.from {
            OfferFrom::Settings { of, .. } if self.is.has_a_key => Some(servers::readable(of)),
            _ => None,
        }
    }

    pub fn needs_first(&self) -> Option<String> {
        match &self.is.needs {
            Needs::Program { name } => Some(format!("Needs {name}")),
            _ => None,
        }
    }

    pub fn says(&self) -> String {
        let place = self.place.as_ref().map(|place| format!("From {place}"));
        let about = Some(self.is.about.clone()).filter(|about| !about.is_empty());
        let all: Vec<_> = about.into_iter().chain(place).collect();
        all.join(". ")
    }

    pub fn is_githubs(&self) -> bool {
        self.is.known_as.as_deref() == Some(GITHUB)
    }

    pub fn has_a_page(&self) -> bool {
        matches!(self.is.needs, Needs::Token { .. })
    }

    pub fn signs_in(&self) -> bool {
        self.is.needs == Needs::SignIn
    }

    pub fn asks_first(&self) -> bool {
        self.is.ask_first.is_some() || !self.is.places.is_empty()
    }
}

fn place(index: &Index, file: &str, on: DeviceId, project: Option<ProjectId>) -> String {
    let project = project.and_then(|project| index.state.projects.get(&project));
    match (project, index.state.devices.get(&on)) {
        (Some(project), _) => format!("{file} in {}", project.name),
        (None, Some(device)) => format!("{file} on {}", device.name),
        (None, None) => file.to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct JustAdded {
    pub id: ConnectorId,
    pub offer: Option<api::Offer>,
    pub is_for: For,
}

impl JustAdded {
    fn drawn(&self, index: &Index) -> Option<Row> {
        let offer = self.offer.as_ref()?;
        let agreed = offer.ask_first.as_ref();
        Some(Row {
            id: self.id.into(),
            name: offer.name.clone(),
            address: agreed.map_or_else(String::new, |its| its.runs.clone()),
            leads_to: offer.leads_to.clone(),
            known_as: offer.known_as.clone(),
            host: None,
            site: offer.site.clone(),
            only_for: self.is_for.name(&index.state),
            way_in: WayIn::default(),
            in_the_menu: vec![],
            wants_sign_in: None,
            was_never_signed_in: false,
            takes_a_token: offer.known_as.as_deref() == Some(GITHUB),
            token_made_at: None,
            problems: vec![],
            problem_everywhere: None,
            is_on_the_device: true,
            has_answered: false,
            is_being_tried: true,
            page: String::new(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GitHub {
    pub about: &'static str,
    pub state: Option<&'static str>,
    pub is_yours: bool,
    pub needs_you: bool,
    pub tools: Vec<Row>,
    pub offers: Vec<Offer>,
    pub takes_a_token: Option<Offer>,
}

impl GitHub {
    pub fn token_made_at(&self) -> Option<&str> {
        let offered = self.takes_a_token.as_ref();
        let offered = offered.and_then(|offer| match &offer.is.needs {
            Needs::Token { made_at } => Some(&**made_at),
            _ => None,
        });
        let tools = self.tools.iter();
        let mut added = tools.filter_map(|it| it.token_made_at.as_deref());
        offered.or_else(|| added.next())
    }
}

pub struct Shown {
    pub yours: Vec<Row>,
    pub github: GitHub,
    pub offers: Vec<Offer>,
    pub found: Vec<Offer>,
}

impl Shown {
    pub fn all_offers(&self) -> impl Iterator<Item = &Offer> {
        let listed = self.offers.iter().chain(&self.github.offers);
        listed.chain(&self.found)
    }

    pub fn still_offers(&self, id: &str) -> bool {
        self.all_offers().any(|it| it.is.id == id)
    }
}

pub fn shown(
    index: &Index,
    offers: &[api::Offer],
    adds_to: &For,
    just_added: &[JustAdded],
) -> Shown {
    let is_githubs = |it: &Row| it.known_as.as_deref() == Some(GITHUB);
    let all = with_just_added(index, just_added).into_iter();
    let (tools, yours): (Vec<_>, Vec<_>) = all.partition(is_githubs);
    let is_taken = |offer: &api::Offer| {
        let is_for = offer.is_for.as_ref().unwrap_or(adds_to);
        let is_it = |its: &api::Offer| its.id == offer.id;
        let mut added = just_added.iter();
        added.any(|it| it.is_for == *is_for && it.offer.as_ref().is_some_and(is_it))
    };
    let offers = offers.iter().filter(|offer| !is_taken(offer));
    let offers = offers.map(|offer| Offer::of(index, offer));
    let (of_github, offers): (Vec<_>, Vec<_>) =
        offers.partition(|it| it.is_githubs() && !it.has_a_page());
    let (found, offers): (Vec<_>, Vec<_>) = offers.into_iter().partition(|it| it.is.is_found());
    let takes_a_token = offers.iter().find(|offer| offer.has_a_page()).cloned();
    let github = GitHub {
        takes_a_token,
        ..github(index, tools, of_github)
    };
    let offers = offers
        .into_iter()
        .filter(|offer| !offer.has_a_page() || !github.is_yours)
        .map(
            |offer| match offer.has_a_page() && !github.offers.is_empty() {
                true => Offer {
                    is: api::Offer {
                        about: FOUND_TOOLS.to_owned(),
                        ..offer.is
                    },
                    ..offer
                },
                false => offer,
            },
        );
    let offers = offers.collect();
    Shown {
        yours,
        github,
        offers,
        found,
    }
}

fn with_just_added(index: &Index, just_added: &[JustAdded]) -> Vec<Row> {
    let is_new = |id: Whose| just_added.iter().any(|it| Whose::from(it.id) == id);
    let before = rows(index).into_iter().filter(|row| !is_new(row.id));
    let new = just_added.iter().filter_map(|it| {
        let there = index.state.connectors.get(&it.id);
        there.map_or_else(|| it.drawn(index), |there| Some(row(index, it.id, there)))
    });
    before.chain(new).collect()
}

const FOUND_TOOLS: &str = "Tools found on your devices";

fn github(index: &Index, tools: Vec<Row>, offers: Vec<Offer>) -> GitHub {
    let github = &index.github;
    let needs_you = index.needs_github();
    let about = match (github.is_signed_in(), tools.is_empty()) {
        (false, _) if needs_you || github.is_over => "To follow, open and merge pull requests",
        (true, false) => "Pull requests and tools",
        (true, true) if !offers.is_empty() => "Pull requests. Tools found on your devices",
        (true, true) => "Pull requests",
        (false, _) => "Tools for agents",
    };
    let state = match (github.is_over, github.cannot_sign_in) {
        (true, true) => Some(CANT_SIGN_IN),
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
        takes_a_token: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{ConnectorUse, ConnectorsThere, WorkerInfo},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{McpServer, Project},
    };
    use meh_proto::extension::Package;
    use serde_json::json;
    use std::collections::BTreeMap;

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
        let is_for = For::Every;
        let connector = Connector {
            name,
            server,
            is_for,
        };
        index.state.connectors.insert(id, connector);
        (index, id)
    }

    pub(super) fn is(way_in: api::WayIn) -> ConnectorState {
        let has_answered = true;
        ConnectorState {
            way_in,
            has_answered,
            ..ConnectorState::default()
        }
    }

    pub(super) fn on_a_computer(index: &mut Index, id: ConnectorId, its: ConnectorUse) {
        let connectors = [(id, its)].into();
        let info = WorkerInfo {
            connectors: ConnectorsThere { used: connectors },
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
            index.needs_github()
        };
        assert!(!add(1, "git@gitlab.com:acme/calc.git"));
        assert!(add(2, "git@github.com:acme/calc.git"));
        index.github.who = Some("dana".into());
        assert!(!index.needs_github());
        index.github.is_over = true;
        assert!(index.needs_github());
        index.github.cannot_sign_in = true;
        assert!(!index.needs_github(), "there's nothing to do about it");
    }

    #[test]
    fn a_connector_shows_what_the_gateway_says_of_it() {
        let (mut index, id) = with(remote(true));
        let mut says = |state: ConnectorState| {
            index.connectors.insert(id, state);
            rows(&index).swap_remove(0)
        };
        let never = ConnectorState {
            has_answered: false,
            ..is(api::WayIn::NotSignedIn)
        };
        let row = says(never);
        assert_eq!(row.address, "https://mcp.linear.app/mcp");
        assert_eq!(row.wants_sign_in, Some("Not signed in"));
        assert!(row.was_never_signed_in && row.waits_for_you());
        let row = says(is(api::WayIn::NotSignedIn));
        assert!(!row.was_never_signed_in, "its tools were seen");
        let row = says(is(api::WayIn::SignedOut));
        assert_eq!(row.wants_sign_in, Some("Signed out"));
        assert!(!row.waits_for_you());
        let row = says(is(api::WayIn::Expired { who: None }));
        assert_eq!(row.wants_sign_in, Some(EXPIRED));
        let row = says(is(api::WayIn::TurnedAway));
        assert_eq!(row.wants_sign_in, Some("Needs sign-in"));
        let made_at = "https://github.com/settings".to_owned();
        let token = ConnectorState {
            can: vec![api::Act::PasteToken { made_at }],
            ..is(api::WayIn::TurnedAway)
        };
        let row = says(token);
        assert_eq!(row.wants_sign_in, Some("Needs a token"));
        assert!(row.takes_a_token && row.token_made_at.is_some());
        assert_eq!(says(is(api::WayIn::Nothing)).wants_sign_in, None);
    }

    #[test]
    fn trouble_names_the_devices_once_there_are_several() {
        let (mut index, id) = with(remote(false));
        let [atlas, forge] = [1, 2].map(DeviceId::made_at);
        let trouble = |what: &str, on: &[DeviceId], names_a_program| Trouble {
            what: what.into(),
            on: on.to_vec(),
            names_a_program,
        };
        let mut all = vec![
            trouble("it stopped", &[atlas], false),
            trouble("npx isn't installed", &[atlas], true),
        ];
        index.workers.insert(atlas, WorkerInfo::default());
        let says = |index: &mut Index, trouble: &[Trouble]| {
            let trouble = trouble.to_vec();
            let state = ConnectorState {
                trouble,
                ..is(api::WayIn::Nothing)
            };
            index.connectors.insert(id, state);
            rows(index).swap_remove(0)
        };
        let row = says(&mut index, &all);
        assert_eq!(row.problems, ["It stopped", "npx isn't installed"]);
        let is_a_service = (row.is_on_the_device, row.problem_everywhere.as_deref());
        assert_eq!(
            is_a_service,
            (false, Some("It stopped")),
            "one line, no devices"
        );
        let runs_there = McpServer::Command {
            command: "npx".into(),
            args: vec![],
            secrets: vec![],
        };
        index.state.connectors.get_mut(&id).unwrap().server = runs_there;
        let row = says(&mut index, &all);
        assert_eq!((row.is_on_the_device, row.problem_everywhere), (true, None));
        index.workers.insert(forge, WorkerInfo::default());
        for (id, name) in [(atlas, "atlas"), (forge, "forge")] {
            let device = Introduction {
                id,
                key: DeviceKey::generate().public(),
                name: name.into(),
                kind: DeviceKind::Computer,
            };
            index.state.add_device(device);
        }
        all[1].on.push(forge);
        let row = says(&mut index, &all[1..]);
        assert_eq!(row.problems, ["On atlas and forge, npx isn't installed"]);
        let row = says(&mut index, &[trouble("none are online", &[], false)]);
        assert_eq!(row.problems, ["None are online"]);
        assert_eq!(row.problem_everywhere.as_deref(), Some("None are online"));
    }

    fn known(name: &str) -> api::Offer {
        api::Offer {
            id: format!("known-{}", name.to_lowercase()),
            name: name.into(),
            about: "Issues and projects".into(),
            known_as: Some(name.into()),
            from: OfferFrom::Known,
            needs: match name {
                GITHUB => Needs::Token {
                    made_at: "https://github.com/settings".into(),
                },
                _ => Needs::SignIn,
            },
            ..api::Offer::default()
        }
    }

    fn found(name: &str, from: OfferFrom) -> api::Offer {
        api::Offer {
            id: format!("found-{name}"),
            name: name.into(),
            from,
            ..api::Offer::default()
        }
    }

    fn in_settings(of: &str, project: Option<ProjectId>) -> OfferFrom {
        OfferFrom::Settings {
            of: of.into(),
            on: DeviceId::made_at(1),
            project,
        }
    }

    fn in_repository(project: Option<ProjectId>) -> OfferFrom {
        OfferFrom::Repository {
            file: ".mcp.json".into(),
            on: DeviceId::made_at(1),
            project,
        }
    }

    fn githubs(from: OfferFrom) -> api::Offer {
        api::Offer {
            known_as: Some(GITHUB.into()),
            has_a_key: true,
            needs: Needs::Nothing,
            ..found("gh", from)
        }
    }

    fn names(offers: &[Offer]) -> Vec<&str> {
        offers.iter().map(|it| &*it.is.name).collect()
    }

    fn added(id: ConnectorId, offer: api::Offer) -> JustAdded {
        JustAdded {
            id,
            offer: Some(offer),
            is_for: For::Group("Work".into()),
        }
    }

    #[test]
    fn what_was_found_says_where_it_is_from_even_in_a_repository_called_like_an_agent() {
        let (mut index, project) = (Index::default(), ProjectId::made_at(1));
        let codex = Project {
            name: "codex".into(),
            ..Project::default()
        };
        index.state.projects.insert(project, codex);
        let says = |from: OfferFrom| {
            let offer = Offer::of(&index, &found("board", from));
            (offer.source.as_ref().unwrap().title(), offer.says())
        };
        let line = |from: &str, says: &str| (from.to_owned(), says.to_owned());
        assert_eq!(
            says(in_settings("Codex", None)),
            line("Codex", "From Codex's settings")
        );
        assert_eq!(
            says(in_settings("Codex", Some(project))),
            line("Codex", "From Codex's settings in codex")
        );
        assert_eq!(
            says(in_repository(Some(project))),
            line("The codex repository", "From .mcp.json in codex")
        );
        assert_eq!(
            says(in_repository(None)),
            line("A repository", "From .mcp.json")
        );
        let odd = "docs\n\nFrom Claude Code's settings on atlas.\u{202e}";
        let (title, _) = says(in_settings(odd, None));
        assert_eq!(title, "Docs From Claude Code's settings on atla…");
    }

    #[test]
    fn what_each_is_for_and_what_it_needs_can_be_read() {
        let index = Index::default();
        let linear = Offer::of(&index, &known("Linear"));
        assert_eq!(linear.says(), "Issues and projects");
        assert_eq!((&linear.source, linear.needs_first()), (&None, None));
        assert!(linear.signs_in() && !linear.asks_first());
        let from = in_settings("Claude Code", None);
        let found = api::Offer {
            from,
            needs: Needs::Program {
                name: "Node".into(),
            },
            ask_first: Some(api::Agree::default()),
            ..known("Linear")
        };
        let found = Offer::of(&index, &found);
        assert_eq!(
            found.says(),
            "Issues and projects. From Claude Code's settings"
        );
        assert_eq!(found.needs_first().as_deref(), Some("Needs Node"));
        assert!(found.asks_first());
    }

    #[test]
    fn github_says_in_a_few_words_what_it_waits_for() {
        let mut index = Index::default();
        let state = |index: &Index| shown(index, &[], &For::Every, &[]).github.state;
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
    fn there_is_one_github_with_its_tools_inside() {
        let mut index = Index::default();
        let offers = [known(GITHUB), githubs(in_settings("Codex", None))];
        let see = |index: &Index| shown(index, &offers, &For::Every, &[]);
        let there = see(&index);
        let [offer] = &there.offers[..] else {
            panic!("one GitHub");
        };
        assert!(offer.has_a_page() && !there.github.is_yours);
        let made_at = there.github.token_made_at();
        assert_eq!(made_at, Some("https://github.com/settings"));
        assert_eq!(offer.says(), "Tools found on your devices");
        assert_eq!(names(&there.github.offers), ["gh"]);

        index.github.who = Some("dana".into());
        let there = see(&index);
        assert!(there.offers.is_empty() && there.github.is_yours);
        assert_eq!(
            there.github.about,
            "Pull requests. Tools found on your devices"
        );

        let (mut index, id) = with(remote(false));
        let known_as = Some(GITHUB.to_owned());
        let state = ConnectorState {
            known_as,
            ..is(api::WayIn::Nothing)
        };
        index.connectors.insert(id, state);
        let there = shown(&index, &[], &For::Every, &[]);
        assert!(there.yours.is_empty() && there.github.is_yours);
        assert_eq!(there.github.about, "Tools for agents");
        assert_eq!(there.github.tools[0].id, id.into());
        index.github.who = Some("dana".into());
        let about = shown(&index, &[], &For::Every, &[]).github.about;
        assert_eq!(about, "Pull requests and tools");
    }

    #[test]
    fn one_that_is_only_called_github_is_a_connector_like_any_other() {
        let (mut index, id) = with(remote(false));
        index.state.connectors.get_mut(&id).unwrap().name = GITHUB.into();
        let there = shown(
            &index,
            &[found(GITHUB, in_repository(None))],
            &For::Every,
            &[],
        );
        assert_eq!(there.yours[0].id, id.into());
        assert!(there.github.tools.is_empty() && there.github.offers.is_empty());
        assert!(there.offers.is_empty());
        assert_eq!(names(&there.found), [GITHUB]);
    }

    #[test]
    fn what_was_just_added_is_yours_at_once_and_last_in_your_list() {
        let (mut index, _) = with(remote(false));
        let [sentry, board] = [9, 8].map(ConnectorId::made_at);
        let from = in_repository(None);
        let just_added = [
            added(sentry, known("Sentry")),
            added(board, found("board", from.clone())),
            JustAdded {
                id: ConnectorId::made_at(7),
                offer: None,
                is_for: For::Every,
            },
        ];
        let offers = [known("Notion"), known("Sentry"), found("board", from)];
        let work = For::Group("Work".into());
        let for_others = shown(&index, &offers, &For::Every, &just_added);
        assert!(for_others.still_offers("known-sentry"), "Work alone has it");
        let check = |index: &Index| {
            let there = shown(index, &offers, &work, &just_added);
            let yours: Vec<_> = there.yours.iter().map(|row| &*row.name).collect();
            assert_eq!(yours, ["Linear", "Sentry", "board"]);
            assert_eq!(names(&there.offers), ["Notion"]);
            assert!(there.found.is_empty());
            assert!(!there.still_offers("known-sentry"), "for a second click");
            assert!(there.still_offers("known-notion"));
            there
        };
        let there = check(&index);
        assert!(there.yours[1].is_being_tried && !there.yours[0].is_being_tried);
        assert_eq!(there.yours[1].only_for.as_deref(), Some("Work"));
        for (id, name) in [(sentry, "Sentry"), (board, "board")] {
            let connector = Connector {
                name: name.into(),
                server: remote(true),
                is_for: For::Every,
            };
            index.state.connectors.insert(id, connector);
            check(&index);
        }
        let there = shown(&index, &offers, &For::Every, &[]);
        assert_eq!(
            there.all_offers().count(),
            3,
            "the gateway says what's offered"
        );
    }

    #[test]
    fn what_was_found_is_apart_and_grouped_however_the_gateway_orders_it() {
        let (mut index, project) = (Index::default(), ProjectId::made_at(1));
        let calc = Project {
            name: "calc".into(),
            ..Project::default()
        };
        index.state.projects.insert(project, calc);
        let with_a_key = |from: OfferFrom, id: &str| api::Offer {
            id: id.into(),
            from,
            has_a_key: true,
            needs: Needs::Nothing,
            ..known("Linear")
        };
        let offers = [
            found("d", in_settings("Claude Code", None)),
            with_a_key(in_settings("Codex", None), "own"),
            found("a", in_settings("Codex", None)),
            found("c", in_settings("Claude Code", None)),
            known("Notion"),
            with_a_key(in_repository(Some(project)), "theirs"),
            found("new", OfferFrom::Unknown),
        ];
        let there = shown(&index, &offers, &For::Every, &[]);
        assert_eq!(names(&there.offers), ["Linear", "Notion"]);
        let keys = |offers: &[Offer]| {
            let keys = offers.iter().map(Offer::brings_its_key_from);
            keys.collect::<Vec<_>>()
        };
        assert_eq!(keys(&there.offers), [Some("Codex".to_owned()), None]);
        assert!(there.offers.iter().all(|it| it.source.is_none()));
        assert!(there.still_offers("theirs"));
        let groups = by_source(there.found).into_iter();
        let groups: Vec<_> = groups
            .map(|(source, its)| (source.title(), names(&its).join(" ")))
            .collect();
        let expected = [
            ("Claude Code", "d c"),
            ("Codex", "a"),
            ("The calc repository", "Linear"),
            ("One of your devices", "new"),
        ];
        let expected = expected.map(|(title, names)| (title.to_owned(), names.to_owned()));
        assert_eq!(groups, expected);
    }

    #[test]
    fn a_project_says_who_else_has_what_its_agents_get() {
        let (mut index, everyones) = with(remote(false));
        let project = ProjectId::made_at(1);
        let web = Project {
            name: "web".into(),
            group: Some("Work".into()),
            ..Project::default()
        };
        index.state.projects.insert(project, web);
        let mut add = |at, name: &str, is_for: For| {
            let connector = Connector {
                name: name.into(),
                server: remote(false),
                is_for,
            };
            let id = ConnectorId::made_at(at);
            index.state.connectors.insert(id, connector);
            id
        };
        let own = add(2, "Sentry", For::Project(project));
        let shadowed = add(3, "Sentry", For::Every);
        let works = add(4, "board", For::Group("Work".into()));
        add(5, "Notes", For::Group("Home".into()));
        index.state.share_connectors();
        let all = rows_of(&index, project);
        let all: Vec<_> = all.iter().map(|(row, by)| (row.id, by.as_str())).collect();
        let expected = [
            (works.into(), "Work"),
            (everyones.into(), "Every project"),
            (own.into(), "Only here"),
        ];
        assert_eq!(all, expected);
        let tag = |id: ConnectorId| {
            rows(&index)
                .into_iter()
                .find(|it| it.id == id.into())
                .unwrap()
                .only_for
        };
        assert_eq!(tag(own).as_deref(), Some("web"));
        assert_eq!(tag(works).as_deref(), Some("Work"));
        assert_eq!(tag(shadowed), None);
    }

    #[test]
    fn github_is_yours_as_soon_as_its_tools_are_added() {
        let just_added = [added(ConnectorId::made_at(1), known(GITHUB))];
        let there = shown(
            &Index::default(),
            &[known(GITHUB)],
            &just_added[0].is_for,
            &just_added,
        );
        assert!(there.github.is_yours && there.yours.is_empty());
        assert!(there.offers.is_empty() && there.github.tools[0].takes_a_token);
    }

    #[test]
    fn one_that_waits_for_you_comes_first() {
        let (mut index, waiting) = with(remote(true));
        let another = Connector {
            name: "Board".into(),
            server: remote(false),
            is_for: For::Every,
        };
        let connectors = &mut index.state.connectors;
        connectors.insert(ConnectorId::made_at(2), another);
        let never = ConnectorState {
            has_answered: false,
            ..is(api::WayIn::NotSignedIn)
        };
        index.connectors.insert(waiting, never);
        let shown = rows(&index);
        assert_eq!(shown[0].id, waiting.into());
        assert!(shown[0].was_never_signed_in && !shown[1].was_never_signed_in);
    }

    fn acme(client: &str, server: &str) -> (Index, Whose) {
        let ours = json!({"api": 2, "name": "Acme", "icon": "box", "account": {
            "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
            "client": client, "hosts": {"mcp.acme.dev": "Bearer"},
        }});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let mut package = Package::new(manifest.to_string(), "");
        let servers = json!({"mcpServers": {"tools": {"type": "http", "url": server}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        let (mut index, id) = (Index::default(), "own:acme");
        let kept = Kept::without_files(&package);
        index.state.extensions.insert(id.to_owned(), kept);
        (index, Whose::Extension(id.parse().unwrap()))
    }

    const ACME: &str = "https://mcp.acme.dev/mcp";

    fn seen(index: &mut Index, whose: Whose, state: ConnectorState) -> Row {
        index.services.insert(whose.to_string(), state);
        row_of(index, whose).unwrap()
    }

    #[test]
    fn an_extension_with_an_account_has_a_row() {
        let (mut index, whose) = acme("c1", ACME);
        let can = ConnectorState {
            can: vec![api::Act::SignIn],
            ..is(api::WayIn::NotSignedIn)
        };
        let can = seen(&mut index, whose, can);
        assert_eq!(
            (&*can.name, can.host.as_deref()),
            ("Acme", Some("mcp.acme.dev"))
        );
        assert_eq!(
            (&*can.way_in.words, &*can.way_in.acts),
            ("Not signed in", &[Act::SignIn][..])
        );
        let live = ConnectorState {
            may_still_be_live: true,
            ..is(api::WayIn::SignedOut)
        };
        let out = seen(&mut index, whose, live);
        let about = "Its access at acme.dev may still be live";
        assert_eq!(
            (&*out.way_in.words, &*out.way_in.about),
            ("Signed out", about)
        );
        assert_eq!(out.wants_sign_in, Some("Signed out"));
        assert!(!out.waits_for_you());
        assert!(rows(&index).is_empty(), "it isn't a connector");
    }

    #[test]
    fn a_build_that_cant_sign_in_says_so_everywhere() {
        let (mut index, whose) = acme("", ACME);
        for way_in in [api::WayIn::NotSignedIn, api::WayIn::SignedOut] {
            let cant = seen(&mut index, whose, is(way_in));
            assert_eq!(
                (&*cant.way_in.words, &*cant.way_in.acts),
                (CANT_SIGN_IN, &[][..])
            );
            assert_eq!(cant.wants_sign_in, Some(CANT_SIGN_IN));
            assert!(!cant.waits_for_you());
        }
        let over = ConnectorState {
            can: vec![api::Act::SignOut],
            ..is(api::WayIn::Expired { who: None })
        };
        let over = seen(&mut index, whose, over);
        assert_eq!(
            (&*over.way_in.about, &*over.way_in.acts),
            (CANT_SIGN_IN, &[Act::SignOut][..])
        );
        assert_eq!(over.wants_sign_in, Some(EXPIRED));
        index.services.clear();
        let unheard_of = row_of(&index, whose).unwrap();
        assert_eq!(unheard_of.wants_sign_in, Some(CANT_SIGN_IN));
    }

    #[test]
    fn one_with_settings_and_no_server_still_has_a_place_to_sign_in() {
        let (mut index, whose) = acme("c1", ACME);
        let id = whose.extension().unwrap();
        let kept = index.state.extensions.get_mut(id.as_str()).unwrap();
        kept.service = None;
        assert_eq!(row_of(&index, whose), None);
        assert!(!crate::extensions::has_settings(&index.state, id));
        let kept = index.state.extensions.get_mut(id.as_str()).unwrap();
        let had = r#""account":"#;
        assert!(kept.manifest.contains(had), "{}", kept.manifest);
        let its = kept.manifest.replace(had, r#""settings":true,"account":"#);
        kept.manifest = its.into();
        let row = row_of(&index, whose).unwrap();
        assert_eq!(row.wants_sign_in, Some("Not signed in"));
        assert_eq!(row.host.as_deref(), Some("acme.dev"));
        assert!(crate::extensions::has_settings(&index.state, id));
    }

    #[test]
    fn it_says_who_gets_an_extensions_tools_and_that_nobody_does_before_a_sign_in() {
        let (mut index, whose) = acme("c1", ACME);
        let id = whose.extension().unwrap();
        let says = |index: &Index| for_agents(index, id, &row_of(index, whose).unwrap());
        let unheard_of = row_of(&index, whose).unwrap();
        assert_eq!(unheard_of.wants_sign_in, Some("Not signed in"));
        assert_eq!(says(&index), "");
        index
            .state
            .accounts
            .insert(id, meh_link::shared::SignedIn::default());
        assert_eq!(row_of(&index, whose).unwrap().way_in.words, "Signed in");
        assert_eq!(says(&index), "In every project");
        assert!(is_signed_in(&index, id));
        seen(&mut index, whose, is(api::WayIn::Expired { who: None }));
        assert_eq!(says(&index), "");
        assert!(!is_signed_in(&index, id));
        index.state.extensions_off.insert(whose.to_string());
        assert_eq!(says(&index), "Off");
        let (elsewhere, _) = acme("c1", "https://mcp.other.dev/mcp");
        assert_eq!(says(&elsewhere), "In every project", "it needs no sign-in");
    }

    fn brings_acme(index: &mut Index, id: &str, on_since_ms: u64) -> ExtensionId {
        let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
        let ours = json!({"api": 3, "name": id.to_uppercase(), "account": {
            "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
            "client": "c1", "hosts": {"acme.dev": "Bearer"},
        }, "commands": {"acme": {"version": "1.2.3", "get": get}}});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let mut kept = Kept::without_files(&Package::new(manifest.to_string(), ""));
        kept.on_since_ms = on_since_ms;
        index.state.extensions.insert(id.to_owned(), kept);
        id.parse().unwrap()
    }

    #[test]
    fn one_with_only_a_command_has_a_page_that_says_who_gets_it() {
        let mut index = Index::default();
        let id = brings_acme(&mut index, "own:b", 1);
        assert!(crate::extensions::has_settings(&index.state, id));
        let says = |index: &Index, id: ExtensionId| {
            let row = row_of(index, id.into()).unwrap();
            crate::extensions::where_its_command_is(index, id, "acme", &row)
        };
        assert_eq!(says(&index, id), "", "nobody can use it yet");
        let signed_in = meh_link::shared::SignedIn::default();
        index.state.accounts.insert(id, signed_in);
        assert_eq!(says(&index, id), "In every project");
        seen(&mut index, id.into(), is(api::WayIn::Expired { who: None }));
        assert_eq!(says(&index, id), "");
        let later = brings_acme(&mut index, "own:a", 2);
        assert_eq!(says(&index, later), "OWN:B brings it");
        index.state.extensions_off.insert("own:b".to_owned());
        assert_eq!(says(&index, id), "Off");
        assert_eq!(says(&index, later), "", "it's its own now");
    }
}
