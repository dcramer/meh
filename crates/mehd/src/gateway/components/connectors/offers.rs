#[cfg(test)]
mod tests;

use super::{
    State,
    known::{self, ALL, Popular, Site},
    servers::{already_serves, as_listed, is_inside, is_same, leads_to, site_of, the_real_one},
};
use crate::{
    connectors::services,
    gateway::{Gateway, GatewayError, Result, View, shared::access::Caller},
    mcp::shortened,
    now_ms,
    packs::sum_of,
};
use meh_link::{
    answer::read,
    api::{
        FoundServer, Index,
        connectors::{Agree, GetOffers, Needs, Offer, OfferFrom, Offers, Place},
        for_worker, order,
    },
    seen,
    servers::{quoted, readable, runs, secrets},
    shared::{For, McpServer, State as Settings, shares},
};
use meh_proto::id::{DeviceId, ProjectId};
use std::{collections::BTreeMap, time::Duration};
use tokio::task::JoinSet;
use tracing::Instrument;

const MOST_ON_A_DEVICE: usize = 200;
const MOST_BYTES: usize = 16 * 1024;
const LONGEST_ID: usize = 100;
const LONGEST_FROM: usize = 100;
const KNOWN_FOR: Duration = Duration::from_secs(10 * 60);
const LOOKS_WITHIN: Duration = Duration::from_secs(5);
const GIVES_KEYS_WITHIN: Duration = Duration::from_secs(10);
const KNOWN: &str = "known-";
const FOUND: &str = "found-";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Listed {
    asked_ms: u64,
    servers: Vec<FoundServer>,
}

pub(super) type FoundThere = BTreeMap<DeviceId, Listed>;

impl Listed {
    fn is_recent(&self, now_ms: u64) -> bool {
        let age = now_ms.checked_sub(self.asked_ms);
        age.is_some_and(|age| age < KNOWN_FOR.as_millis() as u64)
    }
}

#[cfg(test)]
pub(super) fn is_old(listed: &mut Listed) {
    listed.asked_ms -= KNOWN_FOR.as_millis() as u64;
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Found {
    pub(super) offer: Offer,
    pub(super) server: McpServer,
    pub(super) from: String,
    there: String,
    same_as: String,
    is_own: bool,
}

fn cleaned(mut is: FoundServer) -> Option<FoundServer> {
    let size = serde_json::to_vec(&is.server).map_or(usize::MAX, |its| its.len());
    if size > MOST_BYTES || is.id.len() > LONGEST_ID {
        return None;
    }
    if let McpServer::Http { sign_in, .. } = &mut is.server {
        *sign_in = false;
    }
    let keys = secrets(&is.server);
    is.unset.retain(|name| keys.contains(name));
    is.name = readable(&is.name);
    is.from = shortened(&seen::on_one_line(&is.from), LONGEST_FROM);
    Some(is)
}

fn with_what_is_set(it: &Popular, its: McpServer, is: &FoundServer) -> McpServer {
    match (its, &is.server) {
        (McpServer::Http { url, .. }, McpServer::Http { secrets, .. }) => {
            let mut secrets = secrets.clone();
            secrets.retain(|_, key| !is.unset.contains(key));
            McpServer::Http {
                url,
                sign_in: secrets.is_empty() && it.needs == known::Needs::SignIn,
                secrets,
            }
        }
        _ => is.server.clone(),
    }
}

fn needs(it: &Popular) -> Needs {
    match it.needs {
        known::Needs::Nothing => Needs::Nothing,
        known::Needs::SignIn => Needs::SignIn,
        known::Needs::Node => Needs::Program {
            name: "Node".to_owned(),
        },
    }
}

fn asks_first(name: &str, server: &McpServer) -> Option<Agree> {
    let sets: Vec<_> = match server {
        McpServer::Command { secrets, .. } => secrets.iter().collect(),
        McpServer::Http { secrets, .. } => secrets.keys().collect(),
    };
    if as_listed(server).is_some() && sets.is_empty() {
        return None;
    }
    Some(Agree {
        runs: runs(server),
        sets: sets.into_iter().map(|name| quoted(name)).collect(),
        runs_as_you: matches!(server, McpServer::Command { .. }),
        isnt_the_real: the_real_one(name, server),
    })
}

fn known_id(it: &Popular, site: Option<&Site>) -> String {
    let site = site.map_or_else(String::new, |site| format!("-{}", site.name));
    format!("{KNOWN}{}{site}", it.name).to_lowercase()
}

pub(super) fn known(offer: &str, place: Option<&str>) -> Result<Option<(&'static str, McpServer)>> {
    if !offer.starts_with(KNOWN) {
        return Ok(None);
    }
    let gone = || GatewayError::Worker("that isn't offered any more. Look again".into());
    for it in &ALL {
        let mut sites = it.sites().iter();
        let is_named = |site: &&Site| match place {
            Some(place) => known_id(it, None) == offer && site.name == place,
            None => known_id(it, Some(site)) == offer,
        };
        if let Some(site) = sites.find(is_named) {
            return Ok(Some((it.name, it.server_at(site.url))));
        }
        if known_id(it, None) == offer {
            return match (it.sites(), place) {
                ([], None) => Ok(Some((it.name, it.servers().swap_remove(0)))),
                ([], Some(_)) => Err(gone()),
                _ => Err(GatewayError::Worker(
                    format!("say which {} it is", it.name).into(),
                )),
            };
        }
    }
    Err(gone())
}

fn of_known(it: &Popular) -> Offer {
    let server = it.servers().swap_remove(0);
    let places = it.sites().iter().map(|site| Place {
        name: site.name.to_owned(),
        leads_to: site.of.to_owned(),
    });
    Offer {
        id: known_id(it, None),
        name: it.name.to_owned(),
        about: it.about.to_owned(),
        known_as: Some(it.name.to_owned()),
        site: site_of(&server),
        from: OfferFrom::Known,
        leads_to: leads_to(&server),
        needs: needs(it),
        has_a_key: false,
        places: places.collect(),
        is_for: None,
        ask_first: None,
    }
}

fn found(worker: DeviceId, is: &FoundServer) -> Found {
    let listed = as_listed(&is.server);
    let it = listed.as_ref().map(|(it, _)| *it);
    let server = match listed {
        Some((it, its)) => with_what_is_set(it, its, is),
        None => is.server.clone(),
    };
    let name = it.map_or(&*is.name, |it| it.name).to_owned();
    let ask_first = asks_first(&name, &server);
    let mut keys = secrets(&server).into_iter();
    let has_a_key = keys.any(|key| !is.unset.contains(&key));
    let is_for = is.project.filter(|_| ask_first.is_some());
    let is_for = is_for.map(For::Project);
    let what = (&is.name, &is.server, is.project, &is.from);
    let mark =
        |what: serde_json::Result<Vec<u8>>| sum_of(&what.expect("an offer always serializes"));
    let same_as = mark(serde_json::to_vec(&what));
    let shown = mark(serde_json::to_vec(&(what, &ask_first, &is_for, has_a_key)));
    let id = match (it, &ask_first, &server) {
        (Some(it), None, McpServer::Http { url, .. }) => {
            known_id(it, it.sites().iter().find(|site| site.url == url))
        }
        (Some(it), None, _) => known_id(it, None),
        _ => format!("{FOUND}{worker}-{shown}"),
    };
    let is_own = is.is_from_own_settings();
    let (on, project) = (worker, is.project);
    let from = match is_own {
        true => OfferFrom::Settings {
            of: FoundServer::program(&is.from).to_owned(),
            on,
            project,
        },
        false => OfferFrom::Repository {
            file: is.from.clone(),
            on,
            project,
        },
    };
    let needs = match it {
        _ if has_a_key => Needs::Nothing,
        Some(it) => needs(it),
        None => Needs::Unknown,
    };
    let offer = Offer {
        id,
        name,
        about: it.map_or("", |it| it.about).to_owned(),
        known_as: it.map(|it| it.name.to_owned()),
        site: site_of(&server),
        from,
        leads_to: leads_to(&server),
        needs,
        has_a_key,
        places: vec![],
        is_for,
        ask_first,
    };
    Found {
        offer,
        server,
        from: is.from.clone(),
        there: is.id.clone(),
        same_as,
        is_own,
    }
}

fn each_once(all: Vec<Found>, is_same: impl Fn(&Found, &Found) -> bool) -> Vec<Found> {
    let mut once: Vec<Found> = vec![];
    for one in all {
        match once.iter_mut().find(|there| is_same(there, &one)) {
            Some(there) if one.offer.has_a_key && !there.offer.has_a_key => *there = one,
            Some(_) => {}
            None => once.push(one),
        }
    }
    once
}

pub(super) fn is_yours(settings: &Settings, server: &McpServer, is_for: &For) -> bool {
    let mut yours = settings.connectors.values();
    yours.any(|its| its.used_in.was_added_for(is_for) && is_same(&its.server, server))
}

fn is_off_in(settings: &Settings, is_for: &For, is_it: impl Fn(&McpServer) -> bool) -> bool {
    let its = is_for
        .project()
        .and_then(|id| Some((id, settings.projects.get(&id)?)));
    its.is_some_and(|(id, project)| {
        let mut yours = settings.connectors.values();
        yours.any(|its| {
            let could_be_on = shares(&project.group, &its.used_in.group);
            could_be_on && !its.used_in.includes(id, project) && is_it(&its.server)
        })
    })
}

fn offers(index: &Index, there: &FoundThere, picked: &For) -> Vec<Offer> {
    let is_online = |id: &DeviceId| index.workers.get(id).is_some_and(|info| info.online);
    let mut devices: Vec<_> = there.iter().collect();
    devices.sort_by_key(|(id, _)| !is_online(id));
    let all = devices.into_iter().flat_map(|(worker, its)| {
        let its = its.servers.iter();
        its.map(|is| found(*worker, is))
    });
    let is_off = |server: &McpServer| {
        is_off_in(&index.state, picked, |its| {
            is_same(its, server) || already_serves(its, server)
        })
    };
    let goes_to = |it: &Found| it.offer.is_for.clone().unwrap_or_else(|| picked.clone());
    let is_new = |it: &Found| {
        let to = goes_to(it);
        let project = to.project();
        project.is_none_or(|its| index.state.projects.contains_key(&its))
            && (picked.project().is_none() || to == *picked)
            && !is_yours(&index.state, &it.server, &to)
            && !(it.is_own && is_off(&it.server))
    };
    let (own, theirs): (Vec<_>, Vec<_>) = all.filter(is_new).partition(|it| it.is_own);
    let own = each_once(own, |one, other| {
        is_same(&one.server, &other.server) && one.offer.is_for == other.offer.is_for
    });
    let is_in_own = |server: &McpServer, to: &For| {
        let mut own = own
            .iter()
            .filter(|it| goes_to(it) == *to || it.offer.is_for.is_none());
        own.any(|it| is_same(&it.server, server))
    };
    let mut theirs = each_once(theirs, |one, other| one.same_as == other.same_as);
    theirs.retain(|it| it.offer.ask_first.is_some() && !is_in_own(&it.server, &goes_to(it)));
    let is_left = |it: &Popular| {
        let is_known = |its: &McpServer| {
            is_yours(&index.state, its, picked) || is_off(its) || is_in_own(its, picked)
        };
        !it.servers().iter().any(is_known)
    };
    let left: Vec<_> = ALL.iter().map(|it| (it, is_left(it))).collect();
    let all = own.into_iter().chain(theirs);
    let (mut found, listed): (Vec<_>, Vec<_>) = all.partition(|it| it.offer.is_found());
    found.retain(|it| !is_served(&index.state, it, &goes_to(it)));
    found.sort_by_cached_key(|it| in_order(index, &it.offer));
    let known = left.into_iter().flat_map(|(it, is_left)| {
        let its = listed.iter().map(|one| &one.offer);
        let its = its.filter(|offer| offer.known_as.as_deref() == Some(it.name));
        its.cloned().chain(is_left.then(|| of_known(it)))
    });
    let known: Vec<_> = known.collect();
    let found = found.into_iter().map(|it| it.offer);
    known.into_iter().chain(found).collect()
}

fn is_served(settings: &Settings, found: &Found, is_for: &For) -> bool {
    let mut yours = settings.connectors.values();
    yours.any(|its| its.used_in.was_added_for(is_for) && already_serves(&its.server, &found.server))
        || services(settings).any(|its| is_inside(&its.server, &found.server))
}

fn in_order(index: &Index, offer: &Offer) -> (bool, String, Option<ProjectId>, String) {
    let (is_in_a_repository, source, project) = match &offer.from {
        OfferFrom::Repository { project, .. } => {
            let its = project.and_then(|id| index.state.projects.get(&id));
            let name = its.map_or("", |its| &its.name);
            (true, name, *project)
        }
        OfferFrom::Settings { of, .. } => (false, &**of, None),
        OfferFrom::Known | OfferFrom::Unknown => (false, "", None),
    };
    let name = offer.name.to_lowercase();
    (is_in_a_repository, source.to_lowercase(), project, name)
}

pub async fn get_offers(gateway: Gateway, caller: Caller, asked: GetOffers) -> Result<Offers> {
    if asked.look {
        look(&gateway, &caller).await;
    }
    Ok(gateway.with(|core| {
        let (mut view, now) = (core.view(), now_ms());
        forget_the_old(&mut view, now);
        let there = &view.mine::<State>().found;
        let workers = view.index().workers.keys();
        Offers {
            offers: offers(view.index(), there, &asked.is_for),
            silent: workers
                .filter(|id| !there.contains_key(id))
                .copied()
                .collect(),
        }
    }))
}

fn forget_the_old(view: &mut View, now_ms: u64) {
    let there: Vec<_> = view.index().workers.keys().copied().collect();
    let found = &mut view.mine_mut::<State>().found;
    found.retain(|id, its| there.contains(id) && its.is_recent(now_ms));
}

async fn look(gateway: &Gateway, caller: &Caller) {
    let workers = gateway.with(|core| core.view().linked());
    let mut looking = JoinSet::new();
    for worker in workers {
        let (gateway, caller) = (gateway.clone(), caller.clone());
        let looks = async move { drop(what_is_on(&gateway, &caller, worker).await) };
        looking.spawn(looks.in_current_span());
    }
    looking.join_all().await;
}

async fn what_is_on(
    gateway: &Gateway,
    caller: &Caller,
    worker: DeviceId,
) -> Result<Vec<FoundServer>> {
    let command = for_worker::FindServers {}.into();
    let what = order::Worker { command }.into();
    let found = gateway.ask_device(caller, worker, None, what, LOOKS_WITHIN);
    let found = read::<for_worker::FindServers>(found.await?)?;
    let found = found.into_iter().filter_map(cleaned);
    let servers: Vec<_> = found.take(MOST_ON_A_DEVICE).collect();
    let listed = Listed {
        asked_ms: now_ms(),
        servers: servers.clone(),
    };
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().found.insert(worker, listed);
    });
    Ok(servers)
}

pub(super) struct Taken {
    pub(super) found: Found,
    pub(super) worker: DeviceId,
    pub(super) keys: Vec<(String, String)>,
}

pub(super) async fn take(
    gateway: &Gateway,
    caller: &Caller,
    offer: &str,
    has_agreed: bool,
) -> Result<Taken> {
    let changed = || {
        let why = "that changed since it was shown. Look again";
        GatewayError::Worker(why.into())
    };
    let of = offer.strip_prefix(FOUND);
    let worker = of.and_then(|of| of.rsplit_once('-')?.0.parse().ok());
    let worker: DeviceId = worker.ok_or_else(changed)?;
    let there = what_is_on(gateway, caller, worker).await?;
    let mut all = there.iter().map(|is| found(worker, is));
    let found = all.find(|it| it.offer.id == offer);
    let found = found.ok_or_else(changed)?;
    if found.offer.ask_first.is_some() && !has_agreed {
        let why = "nobody agreed to what that runs. Its offer says what that is";
        return Err(GatewayError::Worker(why.into()));
    }
    let keys = match found.offer.has_a_key {
        true => keys_of(gateway, caller, worker, &found).await?,
        false => vec![],
    };
    Ok(Taken {
        found,
        worker,
        keys,
    })
}

async fn keys_of(
    gateway: &Gateway,
    caller: &Caller,
    worker: DeviceId,
    found: &Found,
) -> Result<Vec<(String, String)>> {
    let what = order::SecretsOfFound {
        found: found.there.clone(),
    };
    let given = gateway.ask_device(caller, worker, None, what.into(), GIVES_KEYS_WITHIN);
    let given = read::<order::SecretsOfFound>(given.await?)?;
    let wanted = secrets(&found.server);
    let given = given.into_iter();
    Ok(given
        .filter(|(name, value)| wanted.contains(name) && !value.is_empty())
        .collect())
}
