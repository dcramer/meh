mod agent;
mod agents_view;
mod devices;
mod experimental_badges;
mod page;
mod permissions;
mod prompts;
mod repositories;

pub use agents_view::has_it_there;
pub(super) use agents_view::{NEEDS_SIGN_IN, is_hidden, state_for_agents, whats_missing};
pub(super) use permissions::RequestedPermissions;
pub use prompts::{ApprovalOutcome, trial_prompts};
pub(super) use prompts::{approval_digest, install_prompt, offered_prompt};

use super::{
    State,
    catalog::{self, Offer, recommended},
    full_package,
    repositories::{self as offered, Catalogs},
};
use crate::{View, shared::access::Caller};
use devices::{PostInstallStatus, post_install_status};
use experimental_badges::ExperimentalBadges;
use meh_link::{
    api::{
        Index, Scope,
        background_jobs::JobStates,
        extensions::{
            Yours,
            view_model::{
                Button, ExtensionAction, ExtensionRow, ExtensionsView, Section, StatusBadge,
                ToStartWith, Tone, Update, UpdateAll,
            },
        },
        updates::UpdateTarget,
    },
    release::Version,
    shared::SkillOrigin,
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::{
        ExtensionId, InstalledExtension, Needs, Ours, is_experimental, is_own, name_of, ours_in,
        shortened,
    },
    formatting,
    profile::Harness,
};
use repositories::row_id;
use serde_json::Value;
use std::collections::BTreeMap;

const NEEDS_NEWER_MEH: &str = "Update meh to use this";
const MAX_NAME_LEN: usize = 60;
const MAX_DESCRIPTION_LEN: usize = 200;
const EMPTY_CUSTOM_HINT: &str = "Ask an agent for a panel, and keep it if you like it.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ExtensionKind {
    Agent,
    Provider,
    Service,
    Tool,
    Panel,
}

impl ExtensionKind {
    const ALL: [Self; 5] = [
        Self::Agent,
        Self::Provider,
        Self::Service,
        Self::Tool,
        Self::Panel,
    ];

    fn from_manifest(ours: &Ours) -> Self {
        if ours.agent.is_some() {
            Self::Agent
        } else if ours.provider.is_some() {
            Self::Provider
        } else if ours.account.is_some() || !ours.hosts.is_empty() {
            Self::Service
        } else if ours.panel.is_some()
            || ours.artifact.is_some()
            || ours.page.is_some()
            || !ours.pages.is_empty()
        {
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
enum Compatibility {
    Compatible,
    NeedsNewerMeh,
    Invalid,
}

impl Compatibility {
    fn status_message(self) -> Option<StatusBadge> {
        let (tone, words) = match self {
            Self::Compatible => return None,
            Self::NeedsNewerMeh => (Tone::NeedsYou, NEEDS_NEWER_MEH),
            Self::Invalid => (Tone::Failed, "Incompatible with this version of meh"),
        };
        Some(status_text(tone, words))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ExtensionSummary {
    id: String,
    name: String,
    icon: String,
    about: String,
    is_experimental: bool,
    agent: Option<Harness>,
    kind: ExtensionKind,
    compatibility: Compatibility,
}

impl ExtensionSummary {
    fn from_kept(id: &str, kept: &InstalledExtension) -> Self {
        let manifest: Value = serde_json::from_str(&kept.manifest).unwrap_or_default();
        let ours = ours_in(&kept.manifest);
        Self {
            id: id.to_owned(),
            name: display_name(id, kept),
            icon: kept
                .icon()
                .unwrap_or_else(|| meh_proto::icons::UNKNOWN.to_owned()),
            about: truncate_single_line(
                manifest["description"].as_str().unwrap_or_default(),
                MAX_DESCRIPTION_LEN,
            ),
            is_experimental: is_experimental(&kept.manifest),
            agent: kept.agent(id),
            kind: ours
                .as_ref()
                .map_or(ExtensionKind::Tool, ExtensionKind::from_manifest),
            compatibility: match ours {
                _ if kept.needs_a_newer_meh() => Compatibility::NeedsNewerMeh,
                Err(_) => Compatibility::Invalid,
                Ok(_) => Compatibility::Compatible,
            },
        }
    }

    fn into_row(self) -> ExtensionRow {
        ExtensionRow {
            kind: self.kind.label().to_owned(),
            id: self.id,
            name: self.name,
            icon: self.icon,
            about: self.about,
            is_experimental: self.is_experimental,
            ..ExtensionRow::default()
        }
    }
}

pub(super) fn display_name(id: &str, kept: &InstalledExtension) -> String {
    let name = kept.name().unwrap_or_else(|| name_of(id).to_owned());
    truncate_single_line(&name, MAX_NAME_LEN)
}

fn truncate_single_line(text: &str, max_len: usize) -> String {
    shortened(&on_one_line(text), max_len)
}

fn status_text(tone: Tone, text: impl Into<String>) -> StatusBadge {
    let words = text.into();
    StatusBadge { tone, words }
}

fn button(label: &str, name: String, does: ExtensionAction) -> Button {
    Button {
        label: label.to_owned(),
        name,
        does,
        asks: None,
        notice: None,
    }
}

struct OfferEntry {
    summary: ExtensionSummary,
    kept: InstalledExtension,
    offer: Offer,
    yours: Yours,
    files_changed: Option<usize>,
}

impl OfferEntry {
    fn new(offer: Offer, yours: Yours) -> Self {
        let kept = offer.kept.clone();
        Self {
            summary: ExtensionSummary::from_kept(&offer.id, &kept),
            kept,
            offer,
            yours,
            files_changed: None,
        }
    }

    fn should_list_for_install(&self, index: &Index) -> bool {
        let id = &self.offer.id;
        let is_listed = index.state.extensions.contains_key(id) && index.state.shows(id);
        match self.is_from_meh() {
            true => self.yours == Yours::Nothing && !is_listed,
            false => matches!(self.yours, Yours::Nothing | Yours::Own),
        }
    }

    fn matches_any_worker_platform(&self, index: &Index) -> bool {
        let fits = |platform: Needs| {
            let mut devices = index.workers.values();
            devices.any(|worker| platform.fits(&worker.system))
        };
        let ours = ours_in(&self.kept.manifest);
        ours.is_ok_and(|ours| ours.server.platform.is_none_or(fits))
    }

    fn runs_on_host(&self) -> bool {
        let ours = ours_in(&self.kept.manifest);
        ours.is_ok_and(|ours| ours.server.runs_on.is_some())
    }
}

pub(super) struct ExtensionViewModel {
    index: Index,
    offered: Vec<OfferEntry>,
    recommended: Vec<String>,
    can_manage: bool,
    catalogs: Catalogs,
    work: JobStates,
    skills: BTreeMap<String, usize>,
    usual_hosts: BTreeMap<String, String>,
}

impl ExtensionViewModel {
    pub(super) fn for_all(view: &View, caller: &Caller) -> Self {
        let can_manage = view.may(caller, Scope::Admin);
        Self::from_view(view, can_manage, None)
    }

    pub(super) fn for_one(view: &View, caller: &Caller, id: &str) -> Self {
        let can_manage = view.may(caller, Scope::Admin);
        Self::from_view(view, can_manage, Some(id))
    }

    fn from_view(view: &View, can_manage: bool, only: Option<&str>) -> Self {
        let index = match only {
            Some(id) => view.index().all_shown_of_extension(id),
            None => view.index().all_shown_of_extensions(),
        };
        let state = view.mine::<State>();
        let settings = &view.index().state;
        let mut offers = catalog::now(state, &index.state, Version::own());
        let from_repositories = offered::offers(state, settings).into_iter();
        offers.extend(from_repositories.map(|offer| {
            let yours = offered::yours(settings, &offer);
            (offer, yours)
        }));
        let sources = view.index().skill_sources.iter();
        let skills = sources.filter_map(|source| match &source.from {
            SkillOrigin::Repository(repository) => Some((repository.clone(), source.skills.len())),
            SkillOrigin::Connector(_) => None,
        });
        let listed = crate::shared::repositories::all_listed(settings).into_iter();
        let listed = listed.map(|repo| (repo.clone(), 0));
        let mut skills_of: BTreeMap<_, _> = listed.collect();
        skills_of.extend(skills);
        let mut model = Self {
            catalogs: state.catalogs.clone(),
            work: view.index().work.clone(),
            skills: skills_of,
            usual_hosts: catalog::usual_hosts(state),
            ..Self::with_offers(index, offers, recommended(), can_manage)
        };
        for entry in &mut model.offered {
            if only.is_none_or(|id| id == entry.offer.id)
                && !entry.is_from_meh()
                && matches!(entry.yours, Yours::Older { .. })
                && let Some(installed) = settings.extensions.get(&entry.offer.id)
                && let Some(old) = full_package(view, &installed.mark)
                && let Some(new) = full_package(view, &entry.offer.mark)
            {
                entry.files_changed = prompts::count_changed_files(&old, &new);
            }
        }
        model
    }

    fn with_offers(
        index: Index,
        offers: Vec<(Offer, Yours)>,
        recommended: Vec<String>,
        can_manage: bool,
    ) -> Self {
        let offers = offers.into_iter();
        Self {
            index,
            offered: offers
                .map(|(offer, yours)| OfferEntry::new(offer, yours))
                .collect(),
            recommended,
            can_manage,
            catalogs: Catalogs::new(),
            work: JobStates::new(),
            skills: BTreeMap::new(),
            usual_hosts: BTreeMap::new(),
        }
    }

    fn if_admin(&self, button: Button) -> Option<Button> {
        self.can_manage.then_some(button)
    }

    pub(super) fn list(&self) -> ExtensionsView {
        let all = self.index.state.extensions.iter();
        let visible = all.filter(|(id, _)| self.index.state.shows(id));
        let mut installed: Vec<_> = visible
            .map(|(id, kept)| ExtensionSummary::from_kept(id, kept))
            .collect();
        installed.sort_by_key(|entry| {
            let agent = Harness::IN_MEH
                .iter()
                .position(|harness| Some(*harness) == entry.agent);
            let agent = agent.unwrap_or(Harness::IN_MEH.len());
            (entry.kind, agent, entry.name.to_lowercase())
        });
        let badges = ExperimentalBadges::new(
            installed
                .iter()
                .map(|entry| (entry.id.as_str(), entry.is_experimental)),
            self.offered
                .iter()
                .filter(|entry| entry.is_from_meh())
                .map(|entry| (entry.offer.id.as_str(), entry.summary.is_experimental)),
        );
        let has_custom = installed.iter().any(|entry| is_own(&entry.id));
        let kinds = ExtensionKind::ALL.into_iter().map(|kind| {
            let entries = installed.iter().filter(|entry| entry.kind == kind);
            let rows = entries.map(|entry| self.installed_row(entry, &badges));
            (kind.title(), rows.collect())
        });
        let installable = self
            .installable_offers()
            .map(|entry| self.offer_row(entry, &badges));
        let mut to_add: Vec<_> = installable.chain(self.unusable_rows()).collect();
        to_add.sort_by_key(|row| row.name.to_lowercase());
        let sections = kinds.chain([("Available", to_add)]);
        let sections = sections.filter(|(_, rows): &(_, Vec<_>)| !rows.is_empty());
        let repositories = self.repository_items();
        ExtensionsView {
            is_experimental: badges.show_in_title(),
            sections: sections
                .map(|(title, rows)| Section {
                    title: title.to_owned(),
                    rows,
                })
                .collect(),
            hint: (!has_custom).then(|| EMPTY_CUSTOM_HINT.to_owned()),
            update_all: self.update_all(),
            to_start_with: self.recommended_onboarding(),
            repository_summary: repositories::repositories_summary(&repositories),
            repositories,
            can_add_repository: self.can_manage,
        }
    }

    fn installed_row(&self, entry: &ExtensionSummary, badges: &ExperimentalBadges) -> ExtensionRow {
        let id: Option<ExtensionId> = entry.id.parse().ok();
        let live_status = || {
            self.agent_list_status(id?)
                .or_else(|| devices::list_status(&self.index, id?))
        };
        let button = self
            .available_updates()
            .find(|update| !update.is_from_meh() && update.offer.id == entry.id)
            .and_then(|update| self.if_admin(self.update_button(update)));
        ExtensionRow {
            button,
            is_experimental: badges.show_on_row(&entry.id, entry.is_experimental),
            update: self.update_status(&entry.id),
            says: entry.compatibility.status_message().or_else(live_status),
            opens: id.is_some(),
            repository: self.source_repository(&entry.id),
            ..entry.clone().into_row()
        }
    }

    fn offer_row(&self, entry: &OfferEntry, badges: &ExperimentalBadges) -> ExtensionRow {
        let button = self.install_button(entry);
        let needs_newer_meh = || status_text(Tone::NeedsYou, NEEDS_NEWER_MEH);
        let source = entry.offer.source.as_ref();
        let id = source.map(|source| row_id(&source.repository, &entry.offer.id));
        ExtensionRow {
            id: id.unwrap_or_else(|| entry.offer.id.clone()),
            repository: source.map(|source| source.repository.clone()),
            is_experimental: badges.show_on_row(&entry.offer.id, entry.summary.is_experimental),
            says: button.is_none().then(needs_newer_meh),
            button: button.and_then(|button| self.if_admin(button)),
            ..entry.summary.clone().into_row()
        }
    }

    fn installable_offers(&self) -> impl Iterator<Item = &OfferEntry> {
        self.offered
            .iter()
            .filter(|entry| entry.should_list_for_install(&self.index))
    }

    fn available_updates(&self) -> impl Iterator<Item = &OfferEntry> {
        self.offered.iter().filter(|entry| {
            matches!(entry.yours, Yours::Older { .. }) && entry.requested_permissions().is_some()
        })
    }

    fn update_status(&self, id: &str) -> Option<Update> {
        let extension = id.to_owned();
        if self
            .index
            .has_updated(&UpdateTarget::Extension { extension })
        {
            return Some(Update::Updated);
        }
        let mut updates = self.available_updates();
        let has_command_update = || {
            let mut names = self.index.newest_commands.keys();
            names.any(|name| self.newest_command(id, name).is_some())
        };
        let is_ready = updates.any(|entry| entry.offer.id == id) || has_command_update();
        is_ready.then_some(Update::Ready)
    }

    fn newest_command(&self, id: &str, name: &str) -> Option<&str> {
        let version = self.index.newest_commands.get(name)?;
        let owner = self.index.state.whose_command(name)?;
        (owner.as_str() == id).then_some(version)
    }

    fn update_all(&self) -> Option<UpdateAll> {
        let from_meh = self.available_updates().filter(|entry| entry.is_from_meh());
        let (needs_prompt, direct): (Vec<_>, Vec<_>) =
            from_meh.partition(|entry| entry.needs_approval());
        let has_multiple = self.can_manage && needs_prompt.len() + direct.len() > 1;
        has_multiple.then(|| UpdateAll {
            now: direct
                .iter()
                .map(|entry| entry.add_payload(&self.index.state))
                .collect(),
            asks: (!needs_prompt.is_empty()).then(|| self.batch_update_button(&needs_prompt)),
        })
    }

    fn recommended_onboarding(&self) -> ToStartWith {
        let ids = self.recommended.iter();
        let all = ids.filter_map(|id| self.offered.iter().find(|entry| entry.offer.id == *id));
        let eligible = |entry: &&OfferEntry| {
            let permissions = entry.requested_permissions();
            entry.matches_any_worker_platform(&self.index)
                && permissions.is_some_and(|permissions| permissions.is_program_only())
        };
        let all: Vec<_> = all.filter(eligible).collect();
        let is_installed =
            |entry: &OfferEntry| self.index.state.extensions.contains_key(&entry.offer.id);
        let unadded: Vec<_> = all
            .iter()
            .filter(|entry| !is_installed(entry))
            .copied()
            .collect();
        let rows = all.into_iter().map(|entry| match is_installed(entry) {
            true => self.onboarding_row_for_installed(entry),
            false => ExtensionRow {
                button: self.install_button(entry).map(|button| Button {
                    asks: None,
                    ..button
                }),
                ..entry.summary.clone().into_row()
            },
        });
        ToStartWith {
            rows: rows.filter(|_| self.can_manage).collect(),
            text: onboarding_permissions_note(&unadded),
        }
    }

    fn onboarding_row_for_installed(&self, entry: &OfferEntry) -> ExtensionRow {
        let row = entry.summary.clone().into_row();
        let Ok(id) = entry.offer.id.parse() else {
            return row;
        };
        match post_install_status(&self.index, id) {
            PostInstallStatus::Checking => ExtensionRow {
                says: Some(status_text(Tone::Working, "Checking")),
                ..row
            },
            PostInstallStatus::Done => ExtensionRow {
                says: Some(status_text(Tone::Done, "Added")),
                ..row
            },
            PostInstallStatus::NeedsYou(about) => ExtensionRow {
                button: Some(setup_button(id, &row.name)),
                about,
                ..row
            },
        }
    }
}

fn setup_button(extension: ExtensionId, name: &str) -> Button {
    let does = ExtensionAction::SetsUp { extension };
    button("Set up", format!("Set up {name}"), does)
}

fn onboarding_permissions_note(entries: &[&OfferEntry]) -> String {
    let runs = match entries {
        [_] => "It runs a program on your devices.",
        _ => "Each runs a program on your devices.",
    };
    let on_host = entries.iter().filter(|entry| entry.runs_on_host());
    let on_host: Vec<_> = on_host.map(|entry| entry.summary.name.clone()).collect();
    match on_host.is_empty() {
        true => runs.to_owned(),
        false => {
            let names = formatting::all(&on_host);
            format!("{runs} Apps in {names} aren't sandboxed.")
        }
    }
}

#[cfg(test)]
mod tests;
