use super::{
    State,
    presets::{self, ALL, Popular, site_of},
    public_address,
    servers::{
        as_listed, free_name, has_name_in_it, imitated_by, is_same, looks_like, read, the_real_one,
    },
};
use crate::{
    GatewayError, Result, Step, View,
    shared::{
        permissions::{AnyAction, AskedBy, HEARS_OF_IT, Leads, Look, Moot, Outcome, Prompt},
        sign_ins::{self, Network, ServerAccess},
        space_coverage::add_coverage,
    },
};
use meh_link::{
    api::{
        Index,
        connectors::{ConnectorState, NewConnector, WayIn},
        permissions::{Asked, AwaitedAuth, Line, Question},
    },
    legacy_chats::as_project,
    placement::NOT_IN_A_PROJECT,
    rpc::RpcError,
    servers::{host_in_sight, plain_name},
    shared::{
        Connector, ConnectorConflict, McpServer, ProjectAccess, ProjectScope, State as Settings,
        ToolOwner,
    },
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::name_of,
    id::{ConnectorId, ProjectId},
    thread::ThreadTarget,
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

const NAME_ONE: &str = "say which one: give its name, or its https address if meh doesn't offer it";
const NAME_ISNT_YOURS: &str = "leave out the name. meh names it after its address";
const ISNT_ITS_ADDRESS: &str = "that isn't that connector's address. Give only one of them";
const OVERRIDDEN_BY_GROUP: &str =
    "not in this space, which has another of the same name. Use it in a subthread in its project";
const AMBIGUOUS_NAME: &str = "not in this space, since its linked projects have different ones of the same name. Use it in a subthread in its project";
const NEEDS_CHECKOUT: &str =
    "not in this space, since it runs on a device. Use it in a subthread in its project";
const IS_EXTENSION: &str = "that's an extension they have already, not a connector. settings_read \
     about extensions says if it works here or what it still needs";
const PROJECT_IS_GONE: &str = "that project was removed";
const IS_OFF: &str = "they have it already, but it's off here. Only they can turn it on, under \
     Settings > Connectors";
const BEHIND_A_PROXY: &str = "meh's gateway reaches the internet through a proxy, so it can't \
     check where that address leads. The person can add it themselves, under Settings > Connectors";
const NEEDS_SIGN_IN: &str = "it needs a sign-in, under Settings > Connectors";
const NEEDS_KEY: &str = "it needs a key, under Settings > Connectors";
const WAS_REFUSED: &str =
    "it doesn't let meh in. It may need a key or a sign-in, under Settings > Connectors";
const DOESNT_ANSWER: &str = "it doesn't answer. Its page under Settings > Connectors says more";
const DOESNT_WORK: &str =
    "it doesn't work right now. Its page under Settings > Connectors says why";
const GETS_IT_LATER: &str = "Once that's done, you have its tools when meh starts you again. It \
     does when they write to you after about 10 minutes without work. A new thread has them right \
     away. Tell them that";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorWanted {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    address: Option<String>,
}

fn refused(why: impl Into<String>) -> GatewayError {
    RpcError::from(why.into()).into()
}

fn offered() -> String {
    let named: Vec<_> = ALL.iter().map(|it| it.name).collect();
    named.join(", ")
}

pub fn names_a_known_one(about: &str) -> bool {
    let words = |text: &str| {
        let text = text.to_lowercase();
        let words = text.split(|c: char| !c.is_alphanumeric());
        let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
        format!(" {} ", words.join(" "))
    };
    let about = words(about);
    let names = ALL.iter().map(|it| words(it.name));
    about.contains(" mcp ") || names.into_iter().any(|name| about.contains(&name))
}

fn known_address(it: &Popular) -> std::result::Result<String, String> {
    match it.sites() {
        [] => Ok(it
            .servers()
            .into_iter()
            .find_map(address_of)
            .unwrap_or_default()),
        sites => {
            let all = sites
                .iter()
                .map(|site| format!("{} at {}", site.of, site.url));
            let all: Vec<_> = all.collect();
            let name = it.name;
            Err(format!(
                "{name} has several sites: {}. Ask the person which one is theirs unless you know, \
                 and call this again with its address.",
                all.join(", ")
            ))
        }
    }
}

fn address_of(server: McpServer) -> Option<String> {
    match server {
        McpServer::Http { url, .. } => Some(url),
        McpServer::Command { .. } => None,
    }
}

fn bare(address: &str, sign_in: bool) -> McpServer {
    McpServer::Http {
        url: address.to_owned(),
        secrets: Default::default(),
        sign_in,
    }
}

pub(super) fn known_at(address: &str) -> Option<&'static Popular> {
    as_listed(&bare(address, false)).map(|(it, _)| it)
}

pub async fn add(look: Look, by: AskedBy, wanted: ConnectorWanted) -> Result<Leads> {
    let filled = |text: Option<String>| text.filter(|its| !its.trim().is_empty());
    let (name, address) = (filled(wanted.name), filled(wanted.address));
    let named = name.as_ref().map(|name| {
        let name = name.trim();
        ALL.iter().find(|it| it.name.eq_ignore_ascii_case(name))
    });
    let is_extension = |name: &str| look.settings(|its| is_extension(its, by.target, name));
    let address = match (named, address) {
        (Some(None), None) if name.as_deref().is_some_and(is_extension) => {
            return Err(refused(IS_EXTENSION));
        }
        (None, None) => return Err(refused(NAME_ONE)),
        (Some(None), None) => {
            return Err(refused(format!(
                "meh offers no connector of that name. It offers {}. It may be an extension: \
                 settings_read about extensions lists those. For any other MCP server, give its \
                 https address",
                offered()
            )));
        }
        (Some(Some(it)), None) => match known_address(it) {
            Ok(address) => address,
            Err(says) => return Ok(Leads::Answers(says)),
        },
        (named, Some(typed)) => {
            let url = public_address::read(&typed).map_err(refused)?;
            let known = known_at(url.as_str());
            match (named, known) {
                (Some(None), _) => return Err(refused(NAME_ISNT_YOURS)),
                (Some(Some(it)), known) if known != Some(it) => {
                    return Err(refused(ISNT_ITS_ADDRESS));
                }
                _ => {}
            }
            let listed = as_listed(&bare(url.as_str(), false));
            let listed = listed.and_then(|(_, server)| address_of(server));
            listed.unwrap_or_else(|| url.into())
        }
    };
    let project = as_project(by.target).project();
    let project = project.ok_or_else(|| refused(NOT_IN_A_PROJECT))?;
    let action = super::add_server::AddServer::Request { address, project };
    Ok(Leads::Asks(AnyAction::new(&action)))
}

struct Requested<'a> {
    address: &'a str,
    host: String,
    known: Option<&'static Popular>,
    target: ThreadTarget,
    used_in: ProjectScope,
    settings: &'a Settings,
}

impl<'a> Requested<'a> {
    fn of(
        settings: &'a Settings,
        address: &'a str,
        project: ProjectId,
    ) -> std::result::Result<Self, String> {
        let url = public_address::read(address)?;
        if url.as_str() != address {
            return Err("that address isn't written as meh does".to_owned());
        }
        let target = settings.resolve_target(project);
        let used_in = settings.only_in(target).ok_or(PROJECT_IS_GONE)?;
        Ok(Self {
            host: host_of(&url),
            known: known_at(address),
            address,
            target,
            used_in,
            settings,
        })
    }

    fn goes_to(&self) -> String {
        if self.target.chat().is_none() {
            let name = self.settings.target_name(self.target);
            return on_one_line(&name.unwrap_or_default());
        }
        let projects = self.settings.projects.values().map(|its| &its.group);
        let chats = self.settings.chats.values().map(|its| &its.group);
        match self.settings.group_of(self.target) {
            Some(Some(group)) => format!("chats in {}", on_one_line(group)),
            _ if projects.chain(chats).any(Option::is_some) => "chats outside groups".to_owned(),
            _ => "chats".to_owned(),
        }
    }

    fn same(&self, access: ProjectAccess) -> Option<(&'a ConnectorId, &'a Connector)> {
        let server = bare(self.address, false);
        let mut all = self.settings.connectors.iter();
        all.find(|(id, its)| {
            self.settings.connector_access(**id, self.target) == access
                && is_same(&its.server, &server)
        })
    }

    fn name(&self) -> String {
        let first = match self.known {
            Some(it) => it.name.to_owned(),
            None => read(self.address).map_or_else(|| self.host.clone(), |(name, _)| name),
        };
        let connectors = self.settings.connectors.values();
        let connectors = connectors
            .filter(|its| {
                self.settings.access_of(&its.used_in, self.target) != ProjectAccess::Elsewhere
            })
            .map(|its| its.name.clone());
        let extensions = extension_names(self.settings, self.target);
        let offered = ALL.iter().filter(|it| Some(*it) != self.known);
        let offered = offered.map(|it| it.name.to_owned());
        let taken: Vec<_> = connectors.chain(extensions).chain(offered).collect();
        let is_unknown = self.known.is_none();
        let is_like_another = |name: &str| {
            let mut taken = taken.iter();
            taken.any(|its| {
                looks_like(name, its)
                    || looks_like(its, name)
                    || plain_name(its).eq_ignore_ascii_case(&plain_name(name))
                    || is_unknown && has_name_in_it(&self.host, its)
            })
        };
        let imitates = is_unknown && imitated_by(&self.host).is_some();
        if !imitates && !is_like_another(&first) {
            return first;
        }
        let is_taken = |name: &str| {
            let mut taken = taken.iter();
            taken.any(|its| plain_name(its).eq_ignore_ascii_case(&plain_name(name)))
        };
        free_name(&self.host, is_taken)
    }

    fn warning(&self) -> Option<String> {
        let it = imitated_by(&self.host).filter(|_| self.known.is_none())?;
        the_real_one(it.name, &bare(self.address, false))
    }

    fn question(&self, title: &str, name: &str) -> Question {
        let goes_to = self.goes_to();
        let text = match name != title {
            true => format!("Only in {goes_to} · Saved as {name}"),
            false => format!("Only in {goes_to}"),
        };
        let unverified = self
            .known
            .is_none()
            .then_some("Unverified server. Tools have not been checked.");
        let caution = match (self.warning(), unverified) {
            (Some(warning), Some(unverified)) => Some(format!("{warning} {unverified}")),
            (Some(warning), None) => Some(warning),
            (None, Some(unverified)) => Some(unverified.to_owned()),
            (None, None) => None,
        };
        let endpoint = Line {
            icon: "link".to_owned(),
            words: self.address.to_owned(),
            more: Some("Remote MCP endpoint".to_owned()),
            is_mono: true,
            ..Line::default()
        };
        let tool_more = match self.known {
            Some(it) => format!("{} · Tool inputs are sent to {}", it.about, self.host),
            None => format!("Tool inputs are sent to {}", self.host),
        };
        let tools = Line {
            icon: meh_proto::icons::CONNECTOR.to_owned(),
            words: format!("Agents in {goes_to} can call its tools"),
            more: Some(tool_more),
            ..Line::default()
        };
        Question {
            title: format!("Add {title}?"),
            text,
            caution,
            button: "Add".to_owned(),
            extensions: vec![Asked {
                may: vec![endpoint, tools],
                ..Asked::default()
            }],
            ..Question::default()
        }
    }
}

fn extension_names<'a>(
    settings: &'a Settings,
    target: ThreadTarget,
) -> impl Iterator<Item = String> + 'a {
    let is_visible = move |extension: &str| {
        let used_in = extension.parse().ok();
        let used_in = used_in.and_then(|its| settings.used_in(ToolOwner::Extension(its)));
        used_in.is_none_or(|its| settings.access_of(its, target) != ProjectAccess::Elsewhere)
    };
    let all = settings.extensions.iter();
    let all = all.filter(move |(id, _)| settings.has_on(id) && is_visible(id));
    all.flat_map(|(extension, kept)| {
        let service = kept.service.as_ref().map(|its| its.name.clone());
        let program = kept.program.as_ref().map(|its| its.name.clone());
        let id = Some(name_of(extension).to_owned());
        [id, service, program, kept.name()].into_iter().flatten()
    })
}

fn is_extension(settings: &Settings, target: ThreadTarget, name: &str) -> bool {
    let mut names = extension_names(settings, target);
    settings.has_target(target) && names.any(|its| looks_like(name, &its))
}

fn host_of(url: &Url) -> String {
    host_in_sight(url.as_str())
}

fn whats_missing(state: &ConnectorState) -> Option<&'static str> {
    match state.way_in {
        WayIn::WantsKey { .. } => Some(NEEDS_KEY),
        WayIn::TurnedAway => Some(WAS_REFUSED),
        _ if state.wants_sign_in(false).is_some() => Some(NEEDS_SIGN_IN),
        _ if !state.trouble.is_empty() => Some(DOESNT_WORK),
        _ => None,
    }
}

fn missing_of(index: &Index, id: ConnectorId) -> Option<&'static str> {
    index.connectors.get(&id).and_then(whats_missing)
}

fn state_for_agents(missing: Option<&str>) -> String {
    match missing {
        Some(missing) => format!("on, but {missing}"),
        None => "on".to_owned(),
    }
}

fn awaits(id: ConnectorId, missing: Option<&str>) -> Option<(ToolOwner, AwaitedAuth)> {
    let needs = match missing? {
        NEEDS_SIGN_IN => AwaitedAuth::SignIn,
        NEEDS_KEY | WAS_REFUSED => AwaitedAuth::Key,
        _ => return None,
    };
    Some((ToolOwner::Connector(id), needs))
}

pub(super) fn prompt(
    view: &View,
    address: &str,
    project: ProjectId,
) -> std::result::Result<Prompt, Moot> {
    let index = view.index();
    let its = Requested::of(&index.state, address, project).map_err(Moot::Gone)?;
    if let Some((id, connector)) = its.same(ProjectAccess::On) {
        let missing = missing_of(index, *id);
        let awaits = awaits(*id, missing);
        let state = state_for_agents(missing);
        let then = awaits.map_or_else(String::new, |_| format!(". {HEARS_OF_IT}"));
        let name = on_one_line(&connector.name);
        return Err(Moot::Done(Outcome {
            says: format!("the connector {name} is there already, and it's {state}{then}"),
            renews_agent: missing.is_none(),
            awaits,
        }));
    }
    if its.same(ProjectAccess::Off).is_some() {
        return Err(Moot::Gone(IS_OFF.to_owned()));
    }
    if its.known.is_none() && !sign_ins::internet(view).looks_names_up_itself() {
        return Err(Moot::Gone(BEHIND_A_PROXY.to_owned()));
    }
    let title = its.known.map_or(&*its.host, |it| it.name);
    let name = its.name();
    Ok(Prompt {
        title: format!("Add {title} for {}", its.goes_to()),
        doing: format!("Adding {title}"),
        done: format!("You added {title} for {}", its.goes_to()),
        declined: format!("You didn't add {title}"),
        question: its.question(title, &name),
        basis: json!((&name, &its.used_in)).to_string(),
        ..Prompt::default()
    })
}

pub(super) fn save(
    step: &mut Step,
    address: &str,
    project: ProjectId,
    access: ServerAccess,
) -> Result<Outcome> {
    let its = Requested::of(step.settings(), address, project).map_err(refused)?;
    let (name, used_in, goes_to) = (its.name(), its.used_in.clone(), its.goes_to());
    let connector = ConnectorId::made_at(step.now_ms());
    step.set(&NewConnector {
        connector,
        name: name.clone(),
        server: bare(address, access == ServerAccess::NeedsSignIn),
        used_in,
    })?;
    sign_ins::decides_network(step, connector, address, Some(Network::Internet))?;
    step.change(move |state: &mut State| {
        state.untried.insert(connector);
    });
    let missing = match access {
        ServerAccess::Open => None,
        ServerAccess::NeedsSignIn => Some(NEEDS_SIGN_IN),
        ServerAccess::Refused => Some(WAS_REFUSED),
        ServerAccess::NoAnswer => Some(DOESNT_ANSWER),
    };
    let awaits = awaits(connector, missing);
    let then = match awaits {
        Some(_) => HEARS_OF_IT,
        None => GETS_IT_LATER,
    };
    Ok(Outcome {
        says: match missing {
            None => format!("the connector {name} is on for {goes_to}"),
            Some(missing) => {
                format!("the connector {name} was added for {goes_to}, but {missing}. {then}")
            }
        },
        renews_agent: missing.is_none(),
        awaits,
    })
}

fn why_not_in_space(conflict: ConnectorConflict) -> &'static str {
    match conflict {
        ConnectorConflict::OverriddenByGroup => OVERRIDDEN_BY_GROUP,
        ConnectorConflict::AmbiguousName => AMBIGUOUS_NAME,
        ConnectorConflict::NeedsCheckout => NEEDS_CHECKOUT,
    }
}

pub fn listed_for_agents(view: &View, by: AskedBy) -> Vec<Value> {
    let index = view.index();
    let mut there = vec![];
    let mut servers = vec![];
    let space = by.target.space();
    let conflicts = space.map(|space| index.state.connector_conflicts(space));
    let conflicts = conflicts.unwrap_or_default();
    for (id, its) in &index.state.connectors {
        let state = match index.state.connector_access(*id, by.target) {
            ProjectAccess::Elsewhere => match conflicts.get(id) {
                Some(conflict) => why_not_in_space(*conflict).to_owned(),
                None => continue,
            },
            ProjectAccess::On => state_for_agents(missing_of(index, *id)),
            ProjectAccess::Off => {
                "off here. Only the person can turn it on, under Settings > Connectors".to_owned()
            }
        };
        servers.push(&its.server);
        let at = site_of(&its.server);
        let mut listed = json!({"name": on_one_line(&its.name), "state": state});
        if let Some(at) = at {
            listed["at"] = at.into();
        }
        let group = index.state.group_of(by.target).and_then(Option::as_ref);
        let whole_group = its.used_in.has_projects_in(group);
        add_coverage(
            &mut listed,
            &index.state,
            by.target,
            whole_group,
            |project| {
                let scope = &its.used_in;
                let project_state = index.state.projects.get(&project);
                project_state.is_some_and(|its| scope.includes(project, its))
            },
        );
        there.push(listed);
    }
    let is_new = |it: &&Popular| {
        let known = it.servers();
        !servers
            .iter()
            .any(|its| known.iter().any(|known| is_same(its, known)))
    };
    let offered = presets::ALL.iter().filter(is_new);
    let offered = offered.map(|it| json!({"name": it.name, "at": it.site, "state": "offered"}));
    there.extend(offered);
    there.sort_by_key(|its| its["name"].as_str().map(str::to_lowercase));
    there
}
