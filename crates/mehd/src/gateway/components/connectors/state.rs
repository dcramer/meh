use super::{State, known::GITHUB_TOKENS, servers, serving};
use crate::{gateway::View, mcp::shortened};
use meh_link::{
    api::{
        ConnectorKey, ConnectorSignIn, ConnectorUse, Index, News, WorkerInfo,
        connectors::{
            Act, ConnectorPage, ConnectorState, Failed, How, Key, KeyGoes, OnADevice, Trouble,
            WayIn,
        },
    },
    place, seen,
    servers::secrets,
    shared::{Connector, McpServer, State as Settings},
};
use meh_proto::id::{ConnectorId, DeviceId};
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

pub fn how_it_did(view: &View, id: ConnectorId) -> ConnectorUse {
    let index = view.index();
    let looked = match Known::of(index, view.mine()).services.remove(&id) {
        Some(its) => Some(its),
        None => {
            let looked = place::looked_at_the_tools(index, id, |_| true);
            looked.first().map(|(_, its)| (*its).clone())
        }
    };
    looked.unwrap_or_default()
}

fn clean(its: &mut ConnectorUse) {
    let cut = |text: &str, most| shortened(&seen::on_one_line(text), most);
    its.tools.truncate(MOST_TOOLS);
    for name in &mut its.tools {
        *name = cut(name, LONGEST_NAME);
    }
    its.problem = its.problem.as_deref().map(|it| cut(it, LONGEST_PROBLEM));
    let printed = seen::lines(&its.printed);
    its.printed = shortened(printed.trim_matches('\n'), LONGEST_PRINTED);
    its.described = cut(&its.described, LONGEST_SUM);
    its.server = cut(&its.server, LONGEST_SUM);
}

pub(super) struct Known<'a> {
    index: &'a Index,
    state: &'a State,
    get: BTreeMap<DeviceId, BTreeSet<ConnectorId>>,
    services: BTreeMap<ConnectorId, ConnectorUse>,
}

impl<'a> Known<'a> {
    pub(super) fn of(index: &'a Index, state: &'a State) -> Self {
        let workers = index.workers.keys();
        let get = workers.map(|id| (*id, place::connectors_of(index, *id)));
        let services = index.state.connectors.keys().filter_map(|id| {
            let serving = serving::of(&index.state, *id)?;
            let mut its = state.services.use_of(*id, &serving);
            its.described = index.connector_tools.get(id).cloned().unwrap_or_default();
            clean(&mut its);
            Some((*id, its))
        });
        Self {
            index,
            state,
            get: get.collect(),
            services: services.collect(),
        }
    }

    fn gets(&self, worker: DeviceId, id: ConnectorId) -> bool {
        self.get.get(&worker).is_some_and(|its| its.contains(&id))
    }

    fn uses(&self, id: ConnectorId) -> Vec<(Option<DeviceId>, &ConnectorUse)> {
        if let Some(its) = self.services.get(&id) {
            return vec![(None, its)];
        }
        let workers = self.index.workers.iter();
        let used = workers
            .filter_map(|(worker, info)| Some((Some(*worker), info.connectors.used.get(&id)?)));
        used.collect()
    }

    fn newest(&self, id: ConnectorId) -> Option<&ConnectorUse> {
        if let Some(its) = self.services.get(&id) {
            return (its.looked_ms > 0).then_some(its);
        }
        let gets_it = |worker| self.gets(worker, id);
        let looked = place::looked_at_the_tools(self.index, id, gets_it);
        looked.first().map(|(_, its)| *its)
    }

    fn is_being_tried(&self, id: ConnectorId, on: DeviceId) -> bool {
        self.state.trying.contains_key(&(id, on))
    }

    pub(super) fn page(&self, id: ConnectorId) -> ConnectorPage {
        let newest = self.newest(id);
        let sign_in = self.index.sign_ins.get(&id);
        let scopes = sign_in.map_or(&[][..], |its| &its.scopes);
        let scopes = scopes.iter().take(MOST_SCOPES);
        let page = ConnectorPage {
            page: String::new(),
            devices: self.devices(id),
            tools: newest.map(|its| its.tools.clone()).unwrap_or_default(),
            described: newest.map(|its| its.described.clone()).unwrap_or_default(),
            scopes: scopes.map(|it| shortened(it, LONGEST_NAME)).collect(),
            calls_this_week: self
                .uses(id)
                .iter()
                .map(|(_, its)| its.calls_this_week)
                .sum(),
        };
        let mut hasher = DefaultHasher::new();
        page.hash(&mut hasher);
        ConnectorPage {
            page: format!("{:x}", hasher.finish()),
            ..page
        }
    }

    fn devices(&self, id: ConnectorId) -> Vec<OnADevice> {
        if self.services.contains_key(&id) {
            return vec![];
        }
        let workers = self.index.workers.iter();
        let mut online = workers.clone().filter(|(_, info)| info.online);
        let another_stands_in = !online.any(|(worker, _)| self.gets(*worker, id));
        let shown = workers.filter(|(worker, info)| {
            self.gets(**worker, id) || (another_stands_in && info.connectors.used.contains_key(&id))
        });
        let shown = shown.map(|(worker, info)| OnADevice {
            worker: *worker,
            is_online: info.online,
            how: match info.online && self.is_being_tried(id, *worker) {
                true => How::Checking,
                false => info.connectors.used.get(&id).map_or(How::NotTried, how),
            },
        });
        shown.collect()
    }

    pub(super) fn shown(&self, id: ConnectorId, connector: &Connector) -> ConnectorState {
        let server = &connector.server;
        let was_refused = self.uses(id).iter().any(|(_, its)| its.was_refused);
        let way_in = self.way_in(id, server, was_refused);
        let waits = matches!(
            way_in,
            WayIn::NotSignedIn | WayIn::SignedOut | WayIn::Expired { .. } | WayIn::TurnedAway
        );
        let mut tried = self.state.trying.keys();
        ConnectorState {
            can: can(server, &way_in, was_refused),
            leads_to: servers::leads_to(server),
            site: servers::site_of(server),
            known_as: servers::known(server).map(|it| it.name.to_owned()),
            trouble: match waits {
                true => vec![],
                false => self.trouble(id),
            },
            may_still_be_live: self.index.may_still_be_let_in.contains(&id),
            has_answered: self.newest(id).is_some(),
            is_being_tried: tried.any(|(its, _)| *its == id),
            page: self.page(id).page,
            called_ms: self.services.get(&id).and_then(|its| its.called_ms),
            way_in,
        }
    }

    fn trouble(&self, id: ConnectorId) -> Vec<Trouble> {
        let mut all: BTreeMap<&str, Trouble> = BTreeMap::new();
        for (worker, its) in self.uses(id) {
            let problem = its.problem.as_deref();
            let problem = problem.map(|why| if its.was_refused { NOT_LET_IN } else { why });
            if let Some(problem) = problem {
                let one = all.entry(problem).or_default();
                one.names_a_program |= its.lacks_its_program;
                one.on.extend(worker);
            }
        }
        if let Some(why) = self.state.couldnt_try.get(&id).filter(|_| all.is_empty()) {
            all.insert(why, Trouble::default());
        }
        let all = all.into_iter().map(|(what, one)| Trouble {
            what: what.to_owned(),
            ..one
        });
        all.collect()
    }

    fn way_in(&self, id: ConnectorId, server: &McpServer, was_refused: bool) -> WayIn {
        if let McpServer::Http { sign_in: true, .. } = server {
            return match self.index.sign_ins.get(&id) {
                Some(its) => signed_in(its),
                None if self.index.signed_out.contains(&id) => WayIn::SignedOut,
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
        let held = self.index.keys.get(&id).unwrap_or(&none);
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

fn signed_in(its: &ConnectorSignIn) -> WayIn {
    let who = its.who.clone().filter(|who| is_an_address(who));
    match its.is_over {
        true => WayIn::Expired { who },
        false => WayIn::SignedIn {
            who,
            since_ms: its.since_ms,
        },
    }
}

fn can(server: &McpServer, way_in: &WayIn, was_refused: bool) -> Vec<Act> {
    let takes_a_token = servers::takes_a_token(server);
    let secrets = secrets(server);
    let is_http = matches!(server, McpServer::Http { .. });
    let has_a_session = matches!(way_in, WayIn::SignedIn { .. } | WayIn::Expired { .. });
    let signs_in = match way_in {
        WayIn::SignedIn { .. } => was_refused,
        WayIn::Expired { .. } => true,
        WayIn::NotSignedIn | WayIn::SignedOut => !takes_a_token,
        _ => is_http && secrets.is_empty() && !takes_a_token,
    };
    let made_at = GITHUB_TOKENS.to_owned();
    let as_a = match is_http {
        true => KeyGoes::Header,
        false => KeyGoes::Variable,
    };
    let sign_ins = [
        signs_in.then_some(Act::SignIn),
        has_a_session.then_some(Act::SignOut),
        takes_a_token.then_some(Act::PasteToken { made_at }),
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
    let settings = view.index().state.connectors.clone();
    let is_there = |id: &ConnectorId| settings.contains_key(id);
    let mine = view.mine_mut::<State>();
    mine.couldnt_try.retain(|id, _| is_there(id));
    mine.trying.retain(|(id, _), _| is_there(id));
    let index = view.index();
    let known = Known::of(index, view.mine());
    let gone = index.connectors.keys().filter(|id| !is_there(id));
    let gone = gone.map(|id| (*id, None));
    let shown = settings.iter().filter_map(|(id, it)| {
        let now = known.shown(*id, it);
        (index.connectors.get(id) != Some(&now)).then(|| (*id, Some(Box::new(now))))
    });
    for (connector, state) in gone.chain(shown).collect::<Vec<_>>() {
        view.show(News::Connector { connector, state });
    }
}

pub(super) fn is_tried(view: &mut View, connector: ConnectorId, by: DeviceId, on: &[DeviceId]) {
    let state = view.mine_mut::<State>();
    state.couldnt_try.remove(&connector);
    state.is_no_longer_tried(connector, by, |_| true);
    for worker in on {
        let its = state.trying.entry((connector, *worker)).or_default();
        its.insert(by);
    }
    show_each(view);
}

pub(super) fn was_tried(view: &mut View, connector: ConnectorId, by: DeviceId, on: DeviceId) {
    let state = view.mine_mut::<State>();
    state.is_no_longer_tried(connector, by, |worker| worker == on);
    show_each(view);
}

pub(super) fn isnt_tried(view: &mut View, connector: ConnectorId, by: DeviceId) {
    let state = view.mine_mut::<State>();
    state.is_no_longer_tried(connector, by, |_| true);
    show_each(view);
}

impl State {
    fn is_no_longer_tried(
        &mut self,
        connector: ConnectorId,
        by: DeviceId,
        there: impl Fn(DeviceId) -> bool,
    ) {
        for ((its, worker), all) in &mut self.trying {
            if *its == connector && there(*worker) {
                all.remove(&by);
            }
        }
        self.trying.retain(|_, all| !all.is_empty());
    }
}

pub(super) fn couldnt_try(view: &mut View, connector: ConnectorId, why: &str) {
    let why = shortened(&seen::on_one_line(why), LONGEST_PROBLEM);
    let state = view.mine_mut::<State>();
    state.couldnt_try.insert(connector, why);
    show_each(view);
}

pub(super) fn could_try(view: &mut View, connector: ConnectorId) {
    let state = view.mine_mut::<State>();
    if state.couldnt_try.remove(&connector).is_some() {
        show_each(view);
    }
}

#[cfg(test)]
mod tests;
