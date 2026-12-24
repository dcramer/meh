mod drawing;
mod page;
mod web;

pub use super::known::popular_sites;
pub use web::Web;

use super::{
    State,
    known::{site_of, whose},
};
use crate::{
    gateway::{
        Gateway, Keep, Result, Step, View, While,
        base::{
            Tx,
            kept::{self, KeptKind},
            work::{Did, Every, Failed, Job, Next, Then},
        },
        shared::{access::Caller, trouble::Trouble},
    },
    now_ms,
};
use drawing::Drawn;
use meh_link::{
    api::{
        News,
        endpoint::File,
        icons::{GetIcon, LookForIcons},
        work::{Key, Kind},
    },
    icons::Icon,
    shared::{self, setting::CantSet},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const MOST_SITES: usize = 64;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const ICON_IS_GOOD_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(30);
const PNG: &str = "image/png";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Icons {
    web: Web,
    held: BTreeMap<String, Held>,
    not_before_ms: BTreeMap<String, u64>,
    just_added: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Held {
    is: Option<Drawn>,
    as_of_ms: u64,
}

fn after(ms: u64, time: Duration) -> u64 {
    ms.saturating_add(time.as_millis() as u64)
}

impl Icons {
    pub(super) fn load(tx: &Tx, web: Web) -> Result<Self> {
        Ok(Self {
            web,
            held: kept::kept(tx, KeptKind::Icon)?,
            ..Self::default()
        })
    }

    fn is_due(&self, site: &str, now: u64) -> bool {
        let held = self.held.get(site).filter(|held| held.as_of_ms <= now);
        let good_until = held.map_or(0, |held| {
            let time = held.is.as_ref().map_or(DAY, |_| ICON_IS_GOOD_FOR);
            after(held.as_of_ms, time)
        });
        let not_before = self.not_before_ms.get(site).copied().unwrap_or_default();
        let clock_was_ahead = not_before > after(now, DAY);
        now >= good_until && (now >= not_before || clock_was_ahead)
    }

    fn drawn(&self, site: &str) -> Option<&Drawn> {
        self.held.get(site)?.is.as_ref()
    }
}

fn without_copies(mut icons: BTreeMap<String, Icon>) -> BTreeMap<String, Icon> {
    let is_listed = |name: &String| whose(name).is_some();
    let listed = icons.iter().filter(|(name, _)| is_listed(name));
    let taken: BTreeSet<_> = listed.map(|(_, icon)| icon.sum.clone()).collect();
    icons.retain(|name, icon| is_listed(name) || !taken.contains(&icon.sum));
    icons
}

fn added(state: &shared::State) -> impl Iterator<Item = String> {
    let connectors = state.connectors.values();
    connectors.filter_map(|connector| site_of(&connector.server))
}

fn wanted(state: &shared::State) -> BTreeSet<String> {
    let mut wanted: BTreeSet<_> = popular_sites().map(str::to_owned).collect();
    for site in added(state) {
        if wanted.len() >= MOST_SITES {
            break;
        }
        wanted.insert(site);
    }
    wanted
}

fn key(site: &str) -> Key {
    Key::new(Kind::Icons, site)
}

pub(super) fn forget(step: &mut Step) -> Result<()> {
    let (before, now) = (&step.index().state, step.settings());
    let wanted = wanted(now);
    let servers = |state: &shared::State| {
        let all = state.connectors.iter();
        all.map(|(id, its)| (*id, its.server.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let had = servers(before);
    let new = servers(now).into_iter();
    let new = new.filter(|(id, server)| had.get(id) != Some(server));
    let new = new.filter_map(|(_, server)| site_of(&server));
    let new: BTreeSet<_> = new.filter(|site| wanted.contains(site)).collect();
    let held = step.mine::<State>().icons.held.keys();
    let gone: Vec<_> = held
        .filter(|site| !wanted.contains(*site))
        .cloned()
        .collect();
    for site in &gone {
        kept::keep(step.tx(), KeptKind::Icon, site, None::<&Held>)?;
    }
    step.change(move |state: &mut State| {
        let icons = &mut state.icons;
        icons.held.retain(|site, _| wanted.contains(site));
        icons.not_before_ms.retain(|site, _| wanted.contains(site));
        icons.just_added.extend(new);
    });
    Ok(())
}

pub(super) fn follow(view: &mut View) {
    let wanted = wanted(&view.index().state);
    let keys = wanted.iter().map(|site| key(site)).collect();
    view.work(|work| work.keep_only(Kind::Icons, &keys));
    show(view, &wanted);
    let just_added = std::mem::take(&mut view.mine_mut::<State>().icons.just_added);
    looks_for(view, just_added);
}

fn show(view: &mut View, wanted: &BTreeSet<String>) {
    let mine = &view.mine::<State>().icons;
    let shown = wanted.iter().filter_map(|site| {
        let icon = mine.drawn(site)?.icon.clone();
        Some((site.clone(), icon))
    });
    let icons = without_copies(shown.collect());
    if icons != view.index().icons {
        view.show(News::Icons { icons });
    }
}

fn looks_for(view: &mut View, sites: BTreeSet<String>) {
    let now = now_ms();
    let mine = &mut view.mine_mut::<State>().icons;
    if mine.web.asks_nobody() {
        return;
    }
    let due: Vec<_> = sites
        .into_iter()
        .filter(|site| mine.is_due(site, now))
        .collect();
    for site in due {
        let next = after(now, TRY_AGAIN_AFTER);
        view.mine_mut::<State>()
            .icons
            .not_before_ms
            .insert(site.clone(), next);
        let job = Job {
            key: key(&site),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST,
            is_shown: false,
        };
        view.work(|work| {
            let key = job.key.clone();
            work.want(job, looks);
            work.again(&key);
        });
    }
}

async fn looks(gateway: Gateway, site: String) -> Did {
    let (web, asked_ms) =
        gateway.with(|core| (core.view().mine::<State>().icons.web.clone(), now_ms()));
    match web.icon_of(&site).await {
        Ok(is) => {
            let held = Held {
                is,
                as_of_ms: asked_ms,
            };
            let saved = gateway.with(|core| {
                core.save(While::ItsTheGateway, Keep::Soon, |step| {
                    found(step, &site, held)
                })?;
                let mut view = core.view();
                let wanted = wanted(&view.index().state);
                show(&mut view, &wanted);
                Result::Ok(())
            });
            saved.map_err(|error| Failed {
                why: error.into(),
                then: Then::Next(Next::Never),
            })?;
        }
        Err(Trouble::Limited(_)) => gateway.with(|core| {
            let next = after(now_ms(), DAY);
            let mut view = core.view();
            view.mine_mut::<State>()
                .icons
                .not_before_ms
                .insert(site, next);
        }),
        Err(_) => {}
    }
    Ok(Next::Never)
}

fn found(step: &mut Step, site: &str, held: Held) -> Result<()> {
    if !wanted(step.settings()).contains(site) {
        return Ok(());
    }
    let site = site.to_owned();
    kept::keep(step.tx(), KeptKind::Icon, &site, Some(&held))?;
    step.change(move |state: &mut State| drop(state.icons.held.insert(site, held)));
    Ok(())
}

pub async fn look_for_icons(gateway: Gateway, _: Caller, _: LookForIcons) -> Result<()> {
    gateway.with(|core| {
        let mut view = core.view();
        let wanted = wanted(&view.index().state);
        looks_for(&mut view, wanted);
    });
    Ok(())
}

pub async fn get_icon(gateway: Gateway, _: Caller, asked: GetIcon) -> Result<File> {
    gateway.with(|core| {
        let view = core.view();
        let mut all = view.index().icons.iter();
        let site = all.find(|(_, icon)| icon.sum == asked.sum);
        let drawn = site.and_then(|(site, _)| view.mine::<State>().icons.drawn(site));
        let drawn = drawn.filter(|drawn| drawn.icon.sum == asked.sum);
        Ok(File {
            mime: PNG.to_owned(),
            bytes: drawn.ok_or(CantSet::Gone("icon"))?.png.clone(),
        })
    })
}

#[cfg(test)]
mod tests;
