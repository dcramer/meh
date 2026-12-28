use super::{
    State,
    known::{self, ALL, Popular, site_of},
    public_address,
    servers::{as_listed, free_name, imitated_by, is_same, looks_like, read, the_real_one},
};
use crate::gateway::{
    GatewayError, Result, Step, View,
    shared::{
        permissions::{AnyAction, AskedBy, Leads, Look, Moot, Outcome, Prompt},
        sign_ins::{self, Network, ServerAccess},
    },
};
use meh_link::{
    answer::Failure,
    api::{
        Index,
        connectors::{ConnectorState, Needs, NewConnector, WayIn},
        permissions::{Asked, Line, Question},
    },
    seen::on_one_line,
    servers::{host_in_sight, plain_name},
    shared::{Connector, McpServer, Project, ProjectAccess, State as Settings, UsedIn, Whose},
};
use meh_proto::{
    extension::name_of,
    id::{ConnectorId, ProjectId},
};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

const NAME_ONE: &str = "say which one: give its name, or its https address if meh doesn't offer it";
const NAME_ISNT_YOURS: &str = "leave out the name. meh names it after its address";
const ISNT_ITS_ADDRESS: &str = "that isn't that connector's address. Give only one of them";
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
    Failure::from(why.into()).into()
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
    let is_extension = |name: &str| look.settings(|its| is_extension(its, by.project, name));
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
    let project = by.project;
    let action = super::add_server::AddServer::Request { address, project };
    Ok(Leads::Asks(AnyAction::new(&action)))
}

struct Requested<'a> {
    address: &'a str,
    host: String,
    known: Option<&'static Popular>,
    id: ProjectId,
    project: &'a Project,
    settings: &'a Settings,
}

impl<'a> Requested<'a> {
    fn of(
        settings: &'a Settings,
        address: &'a str,
        id: ProjectId,
    ) -> std::result::Result<Self, String> {
        let url = public_address::read(address)?;
        if url.as_str() != address {
            return Err("that address isn't written as meh does".to_owned());
        }
        let project = settings.projects.get(&id).ok_or(PROJECT_IS_GONE)?;
        Ok(Self {
            host: host_of(&url),
            known: known_at(address),
            address,
            id,
            project,
            settings,
        })
    }

    fn used_in(&self) -> UsedIn {
        UsedIn::only_in(self.id, self.project)
    }

    fn goes_to(&self) -> String {
        match (self.project.is_for_chats, &self.project.group) {
            (false, _) => on_one_line(&self.project.name),
            (true, Some(group)) => format!("chats in {}", on_one_line(group)),
            (true, None)
                if self
                    .settings
                    .projects
                    .values()
                    .any(|its| its.group.is_some()) =>
            {
                "chats outside groups".to_owned()
            }
            (true, None) => "chats".to_owned(),
        }
    }

    fn same(&self, access: ProjectAccess) -> Option<(&'a ConnectorId, &'a Connector)> {
        let server = bare(self.address, false);
        let mut all = self.settings.connectors.iter();
        all.find(|(_, its)| {
            its.used_in.access_of(self.id, self.project) == access && is_same(&its.server, &server)
        })
    }

    fn name(&self) -> String {
        let first = match self.known {
            Some(it) => it.name.to_owned(),
            None => read(self.address).map_or_else(|| self.host.clone(), |(name, _)| name),
        };
        let connectors = self.settings.connectors.values();
        let connectors = connectors
            .filter(|its| its.used_in.access_of(self.id, self.project) != ProjectAccess::Elsewhere)
            .map(|its| its.name.clone());
        let extensions = extension_names(self.settings, self.id, self.project);
        let offered = ALL.iter().filter(|it| Some(*it) != self.known);
        let offered = offered.map(|it| it.name.to_owned());
        let taken: Vec<_> = connectors.chain(extensions).chain(offered).collect();
        let is_like_another = |name: &str| {
            let mut taken = taken.iter();
            taken.any(|its| {
                looks_like(name, its)
                    || looks_like(its, name)
                    || plain_name(its).eq_ignore_ascii_case(&plain_name(name))
            })
        };
        let imitates = self.known.is_none() && imitated_by(&self.host).is_some();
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
        let line = |icon: &str, words: String, more: &str| Line {
            icon: icon.to_owned(),
            words,
            more: Some(more.to_owned()).filter(|more| !more.is_empty()),
            ..Line::default()
        };
        let goes_to = self.goes_to();
        let called = (name != title).then(|| format!("Settings lists it as {name}."));
        let unknown = self.known.is_none().then(|| {
            "meh doesn't know this server and hasn't checked what tools it offers.".to_owned()
        });
        let text = [
            self.warning(),
            Some(format!("Only for {goes_to}.")),
            called,
            unknown,
        ];
        let text: Vec<_> = text.into_iter().flatten().collect();
        let brings = match self.known {
            Some(it) => line("plug", format!("{}'s tools", it.name), it.about),
            None => line("plug", "Its tools".to_owned(), ""),
        };
        let sends_from = match self.project.is_for_chats {
            true => format!("From all {goes_to}"),
            false => format!("From every thread in {goes_to}"),
        };
        let connects = format!("Connect to {}", self.host);
        let sends = "Send it what agents give its tools".to_owned();
        let signs_in = match self.known.map(|it| &it.needs) {
            Some(Needs::Nothing) => None,
            Some(_) => Some(line(
                "log-in",
                "Act with your account there".to_owned(),
                "Once you sign in, under Settings > Connectors",
            )),
            None => Some(line(
                "log-in",
                "Act with your account there, if it needs one".to_owned(),
                "You'd sign in or add a key under Settings > Connectors. If it needs neither, \
                 agents can use it right away",
            )),
        };
        let may = [
            Some(line("network", connects, self.address)),
            Some(line("send", sends, &sends_from)),
            signs_in,
        ];
        Question {
            title: format!("Add {title}?"),
            text: text.join(" "),
            button: "Add".to_owned(),
            extensions: vec![Asked {
                brings: vec![brings],
                may: may.into_iter().flatten().collect(),
                ..Asked::default()
            }],
            ..Question::default()
        }
    }
}

fn extension_names<'a>(
    settings: &'a Settings,
    id: ProjectId,
    project: &'a Project,
) -> impl Iterator<Item = String> + 'a {
    let is_visible = move |extension: &str| {
        let used_in = extension.parse().ok();
        let used_in = used_in.and_then(|its| settings.used_in(Whose::Extension(its)));
        used_in.is_none_or(|its| its.access_of(id, project) != ProjectAccess::Elsewhere)
    };
    let all = settings.extensions.iter();
    let all = all.filter(move |(extension, _)| is_visible(extension));
    all.flat_map(|(extension, kept)| {
        let service = kept.service.as_ref().map(|its| its.name.clone());
        let program = kept.program.as_ref().map(|its| its.name.clone());
        let id = Some(name_of(extension).to_owned());
        [id, service, program, kept.name()].into_iter().flatten()
    })
}

fn is_extension(settings: &Settings, id: ProjectId, name: &str) -> bool {
    let project = settings.projects.get(&id);
    project.is_some_and(|project| {
        let mut names = extension_names(settings, id, project);
        names.any(|its| looks_like(name, &its))
    })
}

fn host_of(url: &Url) -> String {
    host_in_sight(url.as_str())
}

fn whats_missing(state: &ConnectorState) -> Option<&'static str> {
    match state.way_in {
        WayIn::NotSignedIn | WayIn::SignedOut | WayIn::Expired { .. } => Some(NEEDS_SIGN_IN),
        WayIn::WantsKey { .. } => Some(NEEDS_KEY),
        WayIn::TurnedAway => Some(WAS_REFUSED),
        _ if !state.trouble.is_empty() => Some(DOESNT_WORK),
        _ => None,
    }
}

fn state_for_agents(index: &Index, id: ConnectorId) -> (String, bool) {
    let missing = index.connectors.get(&id).and_then(whats_missing);
    match missing {
        Some(missing) => (format!("on, but {missing}"), false),
        None => ("on".to_owned(), true),
    }
}

pub(super) fn prompt(
    view: &View,
    address: &str,
    project: ProjectId,
) -> std::result::Result<Prompt, Moot> {
    let index = view.index();
    let its = Requested::of(&index.state, address, project).map_err(Moot::Gone)?;
    if let Some((id, connector)) = its.same(ProjectAccess::On) {
        let (state, renews_agent) = state_for_agents(index, *id);
        let name = on_one_line(&connector.name);
        return Err(Moot::Done(Outcome {
            says: format!("the connector {name} is there already, and it's {state}"),
            renews_agent,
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
        basis: json!((&name, &its.project.group, its.project.is_for_chats)).to_string(),
    })
}

pub(super) fn save(
    step: &mut Step,
    address: &str,
    project: ProjectId,
    access: ServerAccess,
) -> Result<Outcome> {
    let its = Requested::of(step.settings(), address, project).map_err(refused)?;
    let (name, used_in, goes_to) = (its.name(), its.used_in(), its.goes_to());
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
    Ok(Outcome {
        says: match missing {
            None => format!("the connector {name} is on for {goes_to}"),
            Some(missing) => {
                format!(
                    "the connector {name} was added for {goes_to}, but {missing}. {GETS_IT_LATER}"
                )
            }
        },
        renews_agent: missing.is_none(),
    })
}

pub fn listed_for_agents(view: &View, by: AskedBy) -> Vec<Value> {
    let index = view.index();
    let Some(project) = index.state.projects.get(&by.project) else {
        return vec![];
    };
    let mut there = vec![];
    let mut servers = vec![];
    for (id, its) in &index.state.connectors {
        let state = match its.used_in.access_of(by.project, project) {
            ProjectAccess::Elsewhere => continue,
            ProjectAccess::On => state_for_agents(index, *id).0,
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
        there.push(listed);
    }
    let is_new = |it: &&Popular| {
        let known = it.servers();
        !servers
            .iter()
            .any(|its| known.iter().any(|known| is_same(its, known)))
    };
    let offered = known::ALL.iter().filter(is_new);
    let offered = offered.map(|it| json!({"name": it.name, "at": it.site, "state": "offered"}));
    there.extend(offered);
    there.sort_by_key(|its| its["name"].as_str().map(str::to_lowercase));
    there
}
