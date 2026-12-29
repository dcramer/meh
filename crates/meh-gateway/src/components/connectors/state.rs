use super::{
    State,
    keys::{self, ConnectorKey, ConnectorKeys},
    presets, servers, serving,
};
use crate::{View, shared::sign_ins};
use meh_daemon_common::formatting::truncate;
use meh_link::{
    api::{
        ConnectorSignIn, ConnectorUse, Index, News, WorkerInfo,
        connectors::{
            Act, ConnectorPage, ConnectorState, Failed, How, Key, KeyGoes, OnADevice, Trouble,
            WayIn,
        },
    },
    placement,
    servers::secrets,
    shared::{GITHUB, McpServer, State as Settings, ToolOwner},
    text_sanitize,
};
use meh_proto::{
    extension::{ExtensionId, InstalledExtension},
    id::{ConnectorId, DeviceId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

const NOT_LET_IN: &str = "it says you aren't allowed in";
const MOST_TOOLS: usize = 1000;
const LONGEST_NAME: usize = 800;
const LONGEST_PROBLEM: usize = 2000;
const LONGEST_PRINTED: usize = 8 * 1024;
const LONGEST_SUM: usize = 200;
const MOST_SCOPES: usize = 200;
const LONGEST_WHO: usize = 100;
const LONGEST_MAILBOX: usize = 64;
const LONGEST_DOMAIN: usize = 100;

pub fn cleaned(info: &mut WorkerInfo, settings: &Settings) {
    let runs_there = |id: &ConnectorId| {
        let its = settings.connectors.get(id);
        its.is_some_and(|its| its.server.is_on_the_device())
    };
    info.connectors.used.retain(|id, _| runs_there(id));
    info.connectors.used.values_mut().for_each(clean);
}

fn clean(its: &mut ConnectorUse) {
    let cut = |text: &str, most| truncate(&text_sanitize::on_one_line(text), most);
    its.tools.truncate(MOST_TOOLS);
    for name in &mut its.tools {
        *name = cut(name, LONGEST_NAME);
    }
    its.problem = its.problem.as_deref().map(|it| cut(it, LONGEST_PROBLEM));
    let printed = text_sanitize::lines(&its.printed);
    its.printed = truncate(printed.trim_matches('\n'), LONGEST_PRINTED);
    its.described = cut(&its.described, LONGEST_SUM);
    its.server = cut(&its.server, LONGEST_SUM);
}

pub(super) struct Known<'a> {
    index: &'a Index,
    state: &'a State,
    sign_ins: BTreeMap<ToolOwner, ConnectorSignIn>,
    keys: ConnectorKeys,
    turned_away: BTreeSet<ToolOwner>,
    signed_out: BTreeSet<ToolOwner>,
    live: BTreeSet<ToolOwner>,
    get: BTreeMap<DeviceId, BTreeSet<ConnectorId>>,
    services: BTreeMap<ToolOwner, ConnectorUse>,
}

impl<'a> Known<'a> {
    pub(super) fn of(view: &'a View<'a>) -> Self {
        let (index, state) = (view.index(), view.mine::<State>());
        let workers = index.workers.keys();
        let get = workers.map(|id| (*id, placement::connectors_of(index, *id)));
        let services = serving::everyone(&index.state).filter_map(|whose| {
            let serving = serving::of(&index.state, whose)?;
            let mut its = state.services.use_of(&serving);
            its.described = match whose {
                ToolOwner::Connector(id) => index.connector_tools.get(&id).cloned(),
                ToolOwner::Extension(_) => {
                    state.services.learned(&serving).map(|its| its.version())
                }
            }
            .unwrap_or_default();
            clean(&mut its);
            Some((whose, its))
        });
        Self {
            sign_ins: sign_ins::all(view),
            keys: keys::all(view),
            turned_away: sign_ins::turned_away(view),
            signed_out: view.mine::<sign_ins::State>().signed_out().collect(),
            live: sign_ins::may_still_be_live(view),
            index,
            state,
            get: get.collect(),
            services: services.collect(),
        }
    }

    fn gets(&self, worker: DeviceId, id: ConnectorId) -> bool {
        self.get.get(&worker).is_some_and(|its| its.contains(&id))
    }

    fn uses(&self, whose: ToolOwner) -> Vec<(Option<DeviceId>, &ConnectorUse)> {
        if let Some(its) = self.services.get(&whose) {
            return vec![(None, its)];
        }
        let Some(id) = whose.connector() else {
            return vec![];
        };
        let workers = self.index.workers.iter();
        let used = workers
            .filter_map(|(worker, info)| Some((Some(*worker), info.connectors.used.get(&id)?)));
        used.collect()
    }

    fn newest(&self, whose: ToolOwner) -> Option<&ConnectorUse> {
        if let Some(its) = self.services.get(&whose) {
            return (its.looked_ms > 0).then_some(its);
        }
        let id = whose.connector()?;
        let gets_it = |worker| self.gets(worker, id);
        let looked = placement::looked_at_the_tools(self.index, id, gets_it);
        looked.first().map(|(_, its)| *its)
    }

    fn is_being_tried(&self, whose: ToolOwner, on: DeviceId) -> bool {
        self.state.trying.contains_key(&(whose, on))
    }

    pub(super) fn page(&self, whose: ToolOwner) -> ConnectorPage {
        let newest = self.newest(whose);
        let sign_in = self.sign_ins.get(&whose);
        let scopes = sign_in.as_ref().map_or(&[][..], |its| &its.scopes);
        let scopes = scopes.iter().take(MOST_SCOPES);
        let page = ConnectorPage {
            page: String::new(),
            devices: self.devices(whose),
            tools: newest.map(|its| its.tools.clone()).unwrap_or_default(),
            described: newest.map(|its| its.described.clone()).unwrap_or_default(),
            scopes: scopes.map(|it| truncate(it, LONGEST_NAME)).collect(),
        };
        let mut hasher = DefaultHasher::new();
        page.hash(&mut hasher);
        ConnectorPage {
            page: format!("{:x}", hasher.finish()),
            ..page
        }
    }

    fn devices(&self, whose: ToolOwner) -> Vec<OnADevice> {
        let id = whose.connector();
        let Some(id) = id.filter(|_| !self.services.contains_key(&whose)) else {
            return vec![];
        };
        let workers = self.index.workers.iter();
        let mut online = workers.clone().filter(|(_, info)| info.online);
        let another_stands_in = !online.any(|(worker, _)| self.gets(*worker, id));
        let shown = workers.filter(|(worker, info)| {
            self.gets(**worker, id) || (another_stands_in && info.connectors.used.contains_key(&id))
        });
        let shown = shown.map(|(worker, info)| OnADevice {
            worker: *worker,
            is_online: info.online,
            how: match info.online && self.is_being_tried(whose, *worker) {
                true => How::Checking,
                false => info.connectors.used.get(&id).map_or(How::NotTried, how),
            },
        });
        shown.collect()
    }

    pub(super) fn shown(&self, whose: ToolOwner, server: &McpServer) -> ConnectorState {
        let was_refused = match server {
            McpServer::Http { sign_in: true, .. } => self.turned_away.contains(&whose),
            _ => self.uses(whose).iter().any(|(_, its)| its.was_refused),
        };
        let way_in = self.way_in(whose, server, was_refused);
        let waits = matches!(
            way_in,
            WayIn::NotSignedIn | WayIn::SignedOut | WayIn::Expired { .. } | WayIn::TurnedAway
        );
        let mut tried = self.state.trying.keys();
        ConnectorState {
            can: match whose {
                ToolOwner::Connector(_) => can(server, &way_in, was_refused),
                ToolOwner::Extension(id) => self.can_with_its_account(id, &way_in, was_refused),
            },
            leads_to: servers::leads_to(server),
            site: presets::site_of(server),
            known_as: servers::as_listed(server).map(|(it, _)| it.name.to_owned()),
            trouble: match waits || !serving::is_on(&self.index.state, whose) {
                true => vec![],
                false => self.trouble(whose),
            },
            may_still_be_live: self.live.contains(&whose),
            has_answered: self.newest(whose).is_some(),
            is_being_tried: tried.any(|(its, _)| *its == whose),
            page: self.page(whose).page,
            also: match whose {
                ToolOwner::Connector(_) => vec![],
                ToolOwner::Extension(id) => self.connectors_beside(id, server),
            },
            way_in,
        }
    }

    fn connectors_beside(&self, id: ExtensionId, service: &McpServer) -> Vec<ConnectorId> {
        let is_served = self.services.contains_key(&id.into());
        let is_beside = |server: &McpServer| match id.as_str() {
            GITHUB => servers::is_githubs(server),
            _ => is_served && servers::is_inside(service, server),
        };
        let all = self.index.state.connectors.iter();
        let beside = all.filter(|(_, its)| is_beside(&its.server));
        beside.map(|(id, _)| *id).collect()
    }

    fn can_with_its_account(&self, id: ExtensionId, way_in: &WayIn, was_refused: bool) -> Vec<Act> {
        let kept = self.index.state.extensions.get(id.as_str());
        let account = kept.and_then(InstalledExtension::account);
        let may_sign_in = account.is_some_and(|account| account.can_sign_in());
        let signs_in = match way_in {
            WayIn::NotSignedIn | WayIn::SignedOut | WayIn::Expired { .. } => may_sign_in,
            WayIn::SignedIn { .. } => may_sign_in && was_refused,
            _ => false,
        };
        let switches = matches!(way_in, WayIn::SignedIn { .. }) && may_sign_in && !was_refused;
        let has_a_session = matches!(way_in, WayIn::SignedIn { .. } | WayIn::Expired { .. });
        let all = [
            signs_in.then_some(Act::SignIn),
            has_a_session.then_some(Act::SignOut),
            switches.then_some(Act::SwitchAccount),
        ];
        all.into_iter().flatten().collect()
    }

    fn trouble(&self, whose: ToolOwner) -> Vec<Trouble> {
        let mut all: BTreeMap<&str, Trouble> = BTreeMap::new();
        for (worker, its) in self.uses(whose) {
            let problem = its.problem.as_deref();
            let problem = problem.map(|why| if its.was_refused { NOT_LET_IN } else { why });
            if let Some(problem) = problem {
                let one = all.entry(problem).or_default();
                one.names_a_program |= its.lacks_its_program;
                one.on.extend(worker);
            }
        }
        if let Some(why) = self
            .state
            .couldnt_try
            .get(&whose)
            .filter(|_| all.is_empty())
        {
            all.insert(why, Trouble::default());
        }
        let all = all.into_iter().map(|(what, one)| Trouble {
            what: what.to_owned(),
            ..one
        });
        all.collect()
    }

    fn way_in(&self, whose: ToolOwner, server: &McpServer, was_refused: bool) -> WayIn {
        if let McpServer::Http { sign_in: true, .. } = server {
            return match self.sign_ins.get(&whose) {
                Some(its) => signed_in(whose, its),
                None if self.signed_out.contains(&whose) => WayIn::SignedOut,
                None => WayIn::NotSignedIn,
            };
        }
        let secrets = secrets(server);
        let is_http = matches!(server, McpServer::Http { .. });
        if secrets.is_empty() {
            return match is_http && was_refused {
                true => WayIn::TurnedAway,
                false => WayIn::Nothing,
            };
        }
        let none = BTreeMap::new();
        let held = whose.connector().and_then(|id| self.keys.get(&id));
        let held = held.unwrap_or(&none);
        if let Some(name) = secrets.iter().find(|name| !held.contains_key(*name)) {
            return WayIn::WantsKey {
                name: name.clone(),
                shown_as: shown_as(server, name),
            };
        }
        let each = secrets.iter().map(|name| key(server, name, &held[name]));
        WayIn::Keys {
            each: each.collect(),
        }
    }
}

fn key(server: &McpServer, name: &str, its: &ConnectorKey) -> Key {
    Key {
        name: name.to_owned(),
        shown_as: shown_as(server, name),
        since_ms: its.since_ms,
        from: its.from.clone(),
        on: its.on,
    }
}

fn how(its: &ConnectorUse) -> How {
    let looked = Some(its.looked_ms).filter(|ms| *ms > 0);
    match (&its.problem, its.worked_ms.or(looked)) {
        (Some(why), _) => How::Failed(Failed {
            why: why.clone(),
            at_ms: its.failed_ms,
            printed: its.printed.clone(),
            was_refused: its.was_refused,
            names_a_program: its.lacks_its_program,
        }),
        (None, Some(at_ms)) => How::Works { at_ms },
        (None, None) => How::NotTried,
    }
}

fn signed_in(whose: ToolOwner, its: &ConnectorSignIn) -> WayIn {
    let who = its.who.clone().filter(|who| match whose {
        ToolOwner::Connector(_) => is_an_address(who),
        ToolOwner::Extension(_) => is_a_name(who),
    });
    match its.is_over {
        true => WayIn::Expired { who },
        false => WayIn::SignedIn {
            who,
            since_ms: its.since_ms,
        },
    }
}

fn can(server: &McpServer, way_in: &WayIn, was_refused: bool) -> Vec<Act> {
    let secrets = secrets(server);
    let is_http = matches!(server, McpServer::Http { .. });
    let has_a_session = matches!(way_in, WayIn::SignedIn { .. } | WayIn::Expired { .. });
    let signs_in = match way_in {
        WayIn::SignedIn { .. } => was_refused,
        WayIn::Expired { .. } | WayIn::NotSignedIn | WayIn::SignedOut => true,
        _ => is_http && secrets.is_empty(),
    };
    let switches = matches!(way_in, WayIn::SignedIn { .. }) && !was_refused;
    let as_a = match is_http {
        true => KeyGoes::Header,
        false => KeyGoes::Variable,
    };
    let sign_ins = [
        signs_in.then_some(Act::SignIn),
        has_a_session.then_some(Act::SignOut),
        switches.then_some(Act::SwitchAccount),
    ];
    let sets = secrets.into_iter().map(|name| Act::SetKey { name });
    let sign_ins = sign_ins.into_iter().flatten();
    sign_ins.chain(sets).chain([Act::AddKey { as_a }]).collect()
}

fn shown_as(server: &McpServer, secret: &str) -> String {
    let McpServer::Http { secrets, .. } = server else {
        return secret.to_owned();
    };
    let mut headers = secrets.iter();
    let header = headers.find(|(_, held)| *held == secret);
    header.map_or(secret, |(header, _)| header).to_owned()
}

fn is_a_name(who: &str) -> bool {
    let length = who.chars().count();
    (1..=LONGEST_WHO).contains(&length) && text_sanitize::on_one_line(who) == who
}

fn is_an_address(who: &str) -> bool {
    let Some((mailbox, domain)) = who.split_once('@') else {
        return false;
    };
    let is_in_a_mailbox = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    let is_in_a_label = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let is_a_label = |label: &str| !label.is_empty() && label.chars().all(is_in_a_label);
    (1..=LONGEST_MAILBOX).contains(&mailbox.len())
        && mailbox.chars().all(is_in_a_mailbox)
        && domain.len() <= LONGEST_DOMAIN
        && domain.contains('.')
        && domain.split('.').all(is_a_label)
}

pub fn show_each(view: &mut View) {
    let settings = view.index().state.clone();
    let is_there = |whose: &ToolOwner| match whose {
        ToolOwner::Connector(id) => settings.connectors.contains_key(id),
        ToolOwner::Extension(id) => settings.signs_in_to(*id).is_some(),
    };
    let mine = view.mine_mut::<State>();
    let is_used = |whose: &ToolOwner| is_there(whose) && serving::is_on(&settings, *whose);
    mine.couldnt_try.retain(|whose, _| is_used(whose));
    mine.trying.retain(|(whose, _), _| is_there(whose));
    let index = view.index();
    let known = Known::of(view);
    let gone = index
        .connectors
        .keys()
        .filter(|id| !settings.connectors.contains_key(id));
    let gone = gone.map(|connector| News::Connector {
        connector: *connector,
        state: None,
    });
    let shown = settings.connectors.iter().filter_map(|(id, it)| {
        let now = known.shown((*id).into(), &it.server);
        let is_news = index.connectors.get(id) != Some(&now);
        is_news.then(|| News::Connector {
            connector: *id,
            state: Some(Box::new(now)),
        })
    });
    let left = index.services.keys().filter(|id| {
        let whose = id.parse().map(ToolOwner::Extension);
        !whose.is_ok_and(|whose| is_there(&whose))
    });
    let left = left.map(|extension| News::Service {
        extension: extension.clone(),
        state: None,
    });
    let services = settings.extensions.keys().filter_map(|extension| {
        let id = extension.parse().ok()?;
        let now = known.shown(ToolOwner::Extension(id), &settings.signs_in_to(id)?);
        let is_news = index.services.get(extension) != Some(&now);
        is_news.then(|| News::Service {
            extension: extension.clone(),
            state: Some(Box::new(now)),
        })
    });
    let news: Vec<_> = gone.chain(shown).chain(left).chain(services).collect();
    view.show_all(news);
}

pub(super) fn is_tried(view: &mut View, whose: ToolOwner, by: DeviceId, on: &[DeviceId]) {
    let state = view.mine_mut::<State>();
    state.couldnt_try.remove(&whose);
    state.is_no_longer_tried(whose, by, |_| true);
    for worker in on {
        let its = state.trying.entry((whose, *worker)).or_default();
        its.insert(by);
    }
    show_each(view);
}

pub(super) fn was_tried(view: &mut View, whose: ToolOwner, by: DeviceId, on: DeviceId) {
    let state = view.mine_mut::<State>();
    state.is_no_longer_tried(whose, by, |worker| worker == on);
    show_each(view);
}

pub(super) fn isnt_tried(view: &mut View, whose: ToolOwner, by: DeviceId) {
    let state = view.mine_mut::<State>();
    state.is_no_longer_tried(whose, by, |_| true);
    show_each(view);
}

impl State {
    fn is_no_longer_tried(
        &mut self,
        whose: ToolOwner,
        by: DeviceId,
        there: impl Fn(DeviceId) -> bool,
    ) {
        for ((its, worker), all) in &mut self.trying {
            if *its == whose && there(*worker) {
                all.remove(&by);
            }
        }
        self.trying.retain(|_, all| !all.is_empty());
    }
}

pub(super) fn couldnt_try(view: &mut View, whose: ToolOwner, why: &str) {
    let why = truncate(&text_sanitize::on_one_line(why), LONGEST_PROBLEM);
    let state = view.mine_mut::<State>();
    state.couldnt_try.insert(whose, why);
    show_each(view);
}

pub(super) fn could_try(view: &mut View, whose: ToolOwner) {
    let state = view.mine_mut::<State>();
    if state.couldnt_try.remove(&whose).is_some() {
        show_each(view);
    }
}

#[cfg(test)]
mod tests;
