mod agent;
mod asking;
mod devices;
mod marks;
mod page;
mod permissions;
mod repositories;

pub(super) use asking::agreed_to;
pub use asking::{Agreed, asks_of_a_trial};
pub(super) use permissions::Wants;

use super::{
    State,
    offers::{self, Offer, recommended},
    repositories::{self as offered, Catalogs},
};
use crate::gateway::{View, shared::access::Caller};
use devices::{SinceAdded, since_added};
use marks::Marks;
use meh_link::{
    api::{
        Index, Scope,
        extensions::{
            Yours,
            shown::{
                Button, Does, Extensions, Row, Says, Section, ToStartWith, Tone, Update, UpdateAll,
            },
        },
        updates::Of,
        work::Work,
    },
    release::Version,
    shared::SkillsFrom,
};
use meh_proto::{
    extension::{
        ExtensionId, Kept, Needs, Ours, is_experimental, is_own, name_of, ours_in, shortened,
    },
    profile::Harness,
    words,
};
use repositories::row_id;
use serde_json::Value;
use std::collections::BTreeMap;

const NEEDS_A_NEWER_MEH: &str = "Update meh to use this";
const LONGEST_NAME: usize = 60;
const LONGEST_ABOUT: usize = 200;
const HOW_TO_GET_ONE: &str = "Ask an agent for a panel, and keep it if you like it.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Agent,
    Provider,
    Service,
    Tool,
    Panel,
}

impl Kind {
    const ALL: [Self; 5] = [
        Self::Agent,
        Self::Provider,
        Self::Service,
        Self::Tool,
        Self::Panel,
    ];

    fn of(ours: &Ours) -> Self {
        if ours.agent.is_some() {
            Self::Agent
        } else if ours.provider.is_some() {
            Self::Provider
        } else if ours.account.is_some() {
            Self::Service
        } else if ours.panel.is_some() || ours.page.is_some() {
            Self::Panel
        } else {
            Self::Tool
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Provider => "Provider",
            Self::Service => "Service",
            Self::Tool => "Tool",
            Self::Panel => "Panel",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Agent => "Agents",
            Self::Provider => "Providers",
            Self::Service => "Services",
            Self::Tool => "Tools",
            Self::Panel => "Panels",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Works,
    NeedsANewerMeh,
    Broken,
}

impl Stands {
    fn why_idle(self) -> Option<Says> {
        let (tone, words) = match self {
            Self::Works => return None,
            Self::NeedsANewerMeh => (Tone::NeedsYou, NEEDS_A_NEWER_MEH),
            Self::Broken => (Tone::Failed, "Doesn't work with this meh"),
        };
        Some(says(tone, words))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    id: String,
    name: String,
    icon: String,
    about: String,
    is_experimental: bool,
    agent: Option<Harness>,
    kind: Kind,
    stands: Stands,
}

impl Listed {
    fn of(id: &str, kept: &Kept) -> Self {
        let manifest: Value = serde_json::from_str(&kept.manifest).unwrap_or_default();
        let ours = ours_in(&kept.manifest);
        Self {
            id: id.to_owned(),
            name: in_one_line(
                &kept.name().unwrap_or_else(|| name_of(id).to_owned()),
                LONGEST_NAME,
            ),
            icon: kept.icon().unwrap_or_else(|| "puzzle".to_owned()),
            about: in_one_line(
                manifest["description"].as_str().unwrap_or_default(),
                LONGEST_ABOUT,
            ),
            is_experimental: is_experimental(&kept.manifest),
            agent: kept.agent(id),
            kind: ours.as_ref().map_or(Kind::Tool, Kind::of),
            stands: match ours {
                _ if kept.needs_a_newer_meh() => Stands::NeedsANewerMeh,
                Err(_) => Stands::Broken,
                Ok(_) => Stands::Works,
            },
        }
    }

    fn row(self) -> Row {
        Row {
            kind: self.kind.label().to_owned(),
            id: self.id,
            name: self.name,
            icon: self.icon,
            about: self.about,
            is_experimental: self.is_experimental,
            ..Row::default()
        }
    }
}

fn in_one_line(words: &str, longest: usize) -> String {
    let words: Vec<_> = words.split_whitespace().collect();
    shortened(&words.join(" "), longest)
}

fn says(tone: Tone, words: impl Into<String>) -> Says {
    let words = words.into();
    Says { tone, words }
}

fn button(label: &str, name: String, does: Does) -> Button {
    Button {
        label: label.to_owned(),
        name,
        does,
        asks: None,
        notice: None,
    }
}

struct Offered {
    listed: Listed,
    kept: Kept,
    offer: Offer,
    yours: Yours,
    files_changed: Option<usize>,
}

impl Offered {
    fn of(offer: Offer, yours: Yours) -> Self {
        let kept = offer.kept.clone();
        Self {
            listed: Listed::of(&offer.id, &kept),
            kept,
            offer,
            yours,
            files_changed: None,
        }
    }

    fn is_to_add(&self, index: &Index) -> bool {
        let id = &self.offer.id;
        let is_listed = index.state.extensions.contains_key(id) && index.state.shows(id);
        match self.is_from_meh() {
            true => self.yours == Yours::Nothing && !is_listed,
            false => matches!(self.yours, Yours::Nothing | Yours::Own),
        }
    }

    fn could_run(&self, index: &Index) -> bool {
        let fits = |platform: Needs| {
            let mut devices = index.workers.values();
            devices.any(|its| platform.fits(&its.system))
        };
        let ours = ours_in(&self.kept.manifest);
        ours.is_ok_and(|ours| ours.server.platform.is_none_or(fits))
    }

    fn runs_on_the_device(&self) -> bool {
        let ours = ours_in(&self.kept.manifest);
        ours.is_ok_and(|ours| ours.server.runs_on.is_some())
    }
}

pub(super) struct Shown {
    index: Index,
    offered: Vec<Offered>,
    recommended: Vec<String>,
    may_change: bool,
    catalogs: Catalogs,
    work: Work,
    skills: BTreeMap<String, usize>,
}

impl Shown {
    pub(super) fn of_all(view: &View, caller: &Caller) -> Self {
        Self::of(view, caller, view.index().all_shown_of_extensions())
    }

    pub(super) fn of_one(view: &View, caller: &Caller, id: &str) -> Self {
        Self::of(view, caller, view.index().all_shown_of_extension(id))
    }

    fn of(view: &View, caller: &Caller, index: Index) -> Self {
        let state = view.mine::<State>();
        let settings = &view.index().state;
        let mut offers = offers::now(state, &index.state, Version::own());
        let from_repositories = offered::offers(state, settings).into_iter();
        offers.extend(from_repositories.map(|offer| {
            let yours = offered::yours(settings, &offer);
            (offer, yours)
        }));
        let recommended = recommended(&state.offered);
        let may_change = view.may(caller, Scope::Admin);
        let sources = view.index().skill_sources.iter();
        let skills = sources.filter_map(|its| match &its.from {
            SkillsFrom::Repository(repository) => Some((repository.clone(), its.skills.len())),
            SkillsFrom::Connector(_) => None,
        });
        let listed = offered::all_listed(settings).into_iter();
        let listed = listed.map(|its| (its.clone(), 0));
        let mut skills_of: BTreeMap<_, _> = listed.collect();
        skills_of.extend(skills);
        let mut shown = Self {
            catalogs: state.catalogs.clone(),
            work: view.index().work.clone(),
            skills: skills_of,
            ..Self::with(index, offers, recommended, may_change)
        };
        for it in &mut shown.offered {
            if !it.is_from_meh()
                && matches!(it.yours, Yours::Older { .. })
                && let Some(had) = settings.extensions.get(&it.offer.id)
                && let Some(old) = state.packages.get(&had.mark)
            {
                it.files_changed = asking::files_changed(&old.package, &it.offer.package);
            }
        }
        shown
    }

    fn with(
        index: Index,
        offers: Vec<(Offer, Yours)>,
        recommended: Vec<String>,
        may_change: bool,
    ) -> Self {
        let offers = offers.into_iter();
        Self {
            index,
            offered: offers
                .map(|(offer, yours)| Offered::of(offer, yours))
                .collect(),
            recommended,
            may_change,
            catalogs: Catalogs::new(),
            work: Work::new(),
            skills: BTreeMap::new(),
        }
    }

    fn if_it_may(&self, button: Button) -> Option<Button> {
        self.may_change.then_some(button)
    }

    pub(super) fn list(&self) -> Extensions {
        let all = self.index.state.extensions.iter();
        let shown = all.filter(|(id, _)| self.index.state.shows(id));
        let mut listed: Vec<_> = shown.map(|(id, kept)| Listed::of(id, kept)).collect();
        listed.sort_by_key(|it| {
            let agent = Harness::IN_MEH.iter().position(|of| Some(*of) == it.agent);
            let agent = agent.unwrap_or(Harness::IN_MEH.len());
            (it.kind, agent, it.name.to_lowercase())
        });
        let marks = Marks::new(
            listed.iter().map(|it| (it.id.as_str(), it.is_experimental)),
            self.offered
                .iter()
                .filter(|it| it.is_from_meh())
                .map(|it| (it.offer.id.as_str(), it.listed.is_experimental)),
        );
        let has_own = listed.iter().any(|it| is_own(&it.id));
        let kinds = Kind::ALL.into_iter().map(|kind| {
            let its = listed.iter().filter(|it| it.kind == kind);
            let rows = its.map(|it| self.listed_row(it, &marks));
            (kind.title(), rows.collect())
        });
        let to_add = self.to_add().map(|it| self.row_to_add(it, &marks));
        let mut to_add: Vec<_> = to_add.chain(self.unusable()).collect();
        to_add.sort_by_key(|it| it.name.to_lowercase());
        let sections = kinds.chain([("More to add", to_add)]);
        let sections = sections.filter(|(_, rows): &(_, Vec<_>)| !rows.is_empty());
        let repositories = self.repositories();
        Extensions {
            is_experimental: marks.are_in_the_title(),
            sections: sections
                .map(|(title, rows)| Section {
                    title: title.to_owned(),
                    rows,
                })
                .collect(),
            hint: (!has_own).then(|| HOW_TO_GET_ONE.to_owned()),
            update_all: self.update_all(),
            to_start_with: self.to_start_with(),
            repository_summary: repositories::summary(&repositories),
            repositories,
            can_add_repository: self.may_change,
        }
    }

    fn listed_row(&self, it: &Listed, marks: &Marks) -> Row {
        let id: Option<ExtensionId> = it.id.parse().ok();
        let how_it_is = || {
            self.how_its_agent_is(id?)
                .or_else(|| devices::in_the_list(&self.index, id?))
        };
        let button = self
            .updates()
            .find(|update| !update.is_from_meh() && update.offer.id == it.id)
            .and_then(|update| self.if_it_may(self.update_to(update)));
        Row {
            button,
            is_experimental: marks.marks(&it.id, it.is_experimental),
            update: self.update_of(&it.id),
            says: it.stands.why_idle().or_else(how_it_is),
            opens: id.is_some(),
            repository: self.repository_of(&it.id),
            ..it.clone().row()
        }
    }

    fn row_to_add(&self, it: &Offered, marks: &Marks) -> Row {
        let button = self.adds(it);
        let needs_a_newer_meh = || says(Tone::NeedsYou, NEEDS_A_NEWER_MEH);
        let source = it.offer.source.as_ref();
        let id = source.map(|source| row_id(&source.repository, &it.offer.id));
        Row {
            id: id.unwrap_or_else(|| it.offer.id.clone()),
            repository: source.map(|its| its.repository.clone()),
            is_experimental: marks.marks(&it.offer.id, it.listed.is_experimental),
            says: button.is_none().then(needs_a_newer_meh),
            button: button.and_then(|button| self.if_it_may(button)),
            ..it.listed.clone().row()
        }
    }

    fn to_add(&self) -> impl Iterator<Item = &Offered> {
        self.offered.iter().filter(|it| it.is_to_add(&self.index))
    }

    fn updates(&self) -> impl Iterator<Item = &Offered> {
        self.offered
            .iter()
            .filter(|it| matches!(it.yours, Yours::Older { .. }) && it.wants().is_some())
    }

    fn update_of(&self, id: &str) -> Option<Update> {
        let extension = id.to_owned();
        if self.index.has_updated(&Of::Extension { extension }) {
            return Some(Update::Updated);
        }
        let mut updates = self.updates();
        let has_a_command = || {
            let mut names = self.index.newest_commands.keys();
            names.any(|name| self.newest_command(id, name).is_some())
        };
        let is_ready = updates.any(|it| it.offer.id == id) || has_a_command();
        is_ready.then_some(Update::Ready)
    }

    fn newest_command(&self, id: &str, name: &str) -> Option<&str> {
        let version = self.index.newest_commands.get(name)?;
        let whose = self.index.state.whose_command(name)?;
        (whose.as_str() == id).then_some(version)
    }

    fn update_all(&self) -> Option<UpdateAll> {
        let from_meh = self.updates().filter(|it| it.is_from_meh());
        let (ask, go): (Vec<_>, Vec<_>) = from_meh.partition(|it| it.wants_more());
        let is_several = self.may_change && ask.len() + go.len() > 1;
        is_several.then(|| UpdateAll {
            now: go.iter().map(|it| it.adds(&self.index.state)).collect(),
            asks: (!ask.is_empty()).then(|| self.updates_to(&ask)),
        })
    }

    fn to_start_with(&self) -> ToStartWith {
        let ids = self.recommended.iter();
        let all = ids.filter_map(|id| self.offered.iter().find(|it| it.offer.id == *id));
        let fits = |it: &&Offered| {
            let wants = it.wants();
            it.could_run(&self.index) && wants.is_some_and(|wants| wants.is_only_a_program())
        };
        let all: Vec<_> = all.filter(fits).collect();
        let is_there = |it: &Offered| self.index.state.extensions.contains_key(&it.offer.id);
        let new: Vec<_> = all.iter().filter(|it| !is_there(it)).copied().collect();
        let rows = all.into_iter().map(|it| match is_there(it) {
            true => self.row_since_added(it),
            false => Row {
                button: self.adds(it).map(|button| Button {
                    asks: None,
                    ..button
                }),
                ..it.listed.clone().row()
            },
        });
        ToStartWith {
            rows: rows.filter(|_| self.may_change).collect(),
            text: what_they_may(&new),
        }
    }

    fn row_since_added(&self, it: &Offered) -> Row {
        let row = it.listed.clone().row();
        let Ok(id) = it.offer.id.parse() else {
            return row;
        };
        match since_added(&self.index, id) {
            SinceAdded::Checking => Row {
                says: Some(says(Tone::Working, "Checking")),
                ..row
            },
            SinceAdded::Works => Row {
                says: Some(says(Tone::Done, "Added")),
                ..row
            },
            SinceAdded::NeedsYou(about) => Row {
                button: Some(sets_up(id, &row.name)),
                about,
                ..row
            },
        }
    }
}

fn sets_up(extension: ExtensionId, name: &str) -> Button {
    let does = Does::SetsUp { extension };
    button("Set up", format!("Set up {name}"), does)
}

fn what_they_may(new: &[&Offered]) -> String {
    let runs = match new {
        [_] => "It runs a program on your devices.",
        _ => "Each runs a program on your devices.",
    };
    let on_the_device = new.iter().filter(|it| it.runs_on_the_device());
    let on_the_device: Vec<_> = on_the_device.map(|it| it.listed.name.clone()).collect();
    match on_the_device.is_empty() {
        true => runs.to_owned(),
        false => {
            let names = words::all(&on_the_device);
            format!("{runs} Apps in {names} aren't sandboxed.")
        }
    }
}

#[cfg(test)]
mod tests;
