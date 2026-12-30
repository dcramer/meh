#[cfg(test)]
mod tests;

use super::{ExtensionState, ExtensionsThere};
use crate::{
    api::{
        DerivedStates, Index, Listed, WorkerInfo,
        agents::{AgentsThere, ModelsOf},
        devices::{DeviceState, TagState},
        updates::{Stage, UpdateProgress, UpdateTarget, UpdateThere},
    },
    hardware::Hardware,
    icons::sum_of,
    release::Version,
    shared::{Connector, Device, McpServer, Project, ProviderKey, State},
};
use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    extension::{is_from_an_extension, name_of},
    id::ProfileId,
    thread::{Status, Summary},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

struct Said<'a> {
    index: &'a Index,
    states: &'a DerivedStates,
    whose_commands: BTreeMap<String, &'a str>,
}

impl Index {
    pub fn all_shown_of_extensions(&self) -> Self {
        let ids = self.state.extension_ids();
        self.shown_of(ids.map(String::as_str))
    }

    pub fn all_shown_of_extension(&self, id: &str) -> Self {
        self.shown_of([id])
    }

    fn shown_of<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Self {
        let states = match &self.states {
            Some(states) => Cow::Borrowed(states),
            None => Cow::Owned(DerivedStates::of(self, 0)),
        };
        let said = Said {
            index: self,
            states: &states,
            whose_commands: self.state.whose_commands(),
        };
        let mut shown = said.of_all();
        for id in ids {
            said.adds_one(id, &mut shown);
        }
        shown
    }

    pub(in crate::api) fn mark_extensions(&self, states: &mut DerivedStates) {
        let said = Said {
            index: self,
            states,
            whose_commands: self.state.whose_commands(),
        };
        let of_all = sum(&said.of_all());
        let ids = states.extensions.keys();
        let marks = ids.map(|id| {
            let mut its = Self::default();
            said.adds_one(id, &mut its);
            sum(&(Version::own().to_string(), &of_all, its))
        });
        let marks: Vec<_> = marks.collect();
        for (its, mark) in states.extensions.values_mut().zip(marks) {
            its.mark = mark;
        }
    }
}

fn sum(of: &impl serde::Serialize) -> String {
    let all = serde_json::to_vec(of).expect("what's shown always serializes");
    sum_of(&all)
}

impl Said<'_> {
    fn of_all(&self) -> Index {
        let state = &self.index.state;
        let devices = state.devices.iter().filter_map(|(id, its)| {
            let runs_threads = self.index.workers.contains_key(id);
            let named = match runs_threads {
                true => Device::new(its.name.clone(), its.kind, its.key),
                false => Device::new(String::new(), its.kind, its.key),
            };
            let shown = Device {
                tags: its.tags.clone(),
                group: its.group.clone(),
                no_threads: its.no_threads,
                ..named
            };
            (runs_threads || its.group.is_some()).then_some((*id, shown))
        });
        let workers = self.index.workers.iter().map(|(id, its)| {
            let tags = its.tags.iter().filter(|tag| !is_from_an_extension(tag));
            let shown = WorkerInfo {
                online: its.online,
                system: its.system.clone(),
                tags: tags.cloned().collect(),
                extensions: ExtensionsThere {
                    own_commands: its.extensions.own_commands.clone(),
                    ..ExtensionsThere::default()
                },
                hardware: its
                    .hardware
                    .as_ref()
                    .filter(|its| its.still_looking)
                    .map(|_| Hardware {
                        still_looking: true,
                        ..Hardware::default()
                    }),
                agents: AgentsThere {
                    knows_wanted: its.agents.knows_wanted,
                    ..AgentsThere::default()
                },
                update: UpdateThere {
                    release: its.update.release.clone(),
                    ..UpdateThere::default()
                },
                ..WorkerInfo::default()
            };
            (*id, shown)
        });
        let there = self.states.devices.iter();
        let there = there.filter(|(id, _)| self.index.workers.contains_key(id));
        let there = there.map(|(id, its)| {
            let is = DeviceState {
                is: its.is,
                ..DeviceState::default()
            };
            (*id, is)
        });
        let tags = self.states.tags.iter().flatten();
        let tags = tags.filter(|(tag, _)| !is_from_an_extension(tag));
        let tags = tags.map(|(tag, its)| {
            let on = TagState {
                on: its.on.clone(),
                ..TagState::default()
            };
            (tag.clone(), on)
        });
        let updating = self.index.underway.iter();
        let updating = updating.filter(|its| matches!(its.of, UpdateTarget::Device { .. }));
        let updating = updating
            .filter(|its| its.is.goes_on())
            .map(|its| UpdateProgress {
                of: its.of.clone(),
                is: Stage::Going,
                ..UpdateProgress::default()
            });
        Index {
            state: State {
                devices: devices.collect(),
                extensions_off: state.extensions_off.clone(),
                off_only_here: state.off_only_here.clone(),
                extensions_gone: state.extensions_gone.clone(),
                extension_facts: Some(BTreeMap::new()),
                runs_on: state.runs_on.clone(),
                ..State::default()
            },
            workers: workers.collect(),
            underway: updating.collect(),
            states: Some(DerivedStates {
                devices: there.collect(),
                tags: Some(tags.collect()),
                ..DerivedStates::default()
            }),
            ..Index::default()
        }
    }

    fn adds_one(&self, id: &str, shown: &mut Index) {
        let state = &self.index.state;
        self.adds_facts(id, shown);
        let same_name = state.extensions.iter();
        let same_name = same_name.filter(|(its, _)| name_of(its) == name_of(id));
        let same_name = same_name.map(|(its, kept)| (its.clone(), kept.clone()));
        shown.state.extensions.extend(same_name);
        if let Some(its) = state.extensions_used_in.get(id) {
            let its = (id.to_owned(), its.clone());
            shown.state.extensions_used_in.extend([its]);
        }
        let accounts = state.accounts.iter().filter(|(its, _)| its.as_str() == id);
        let accounts = accounts.map(|(id, its)| (*id, its.clone()));
        shown.state.accounts.extend(accounts);
        if let Some(its) = self.states.extensions.get(id) {
            let its = ExtensionState {
                mark: String::new(),
                ..its.clone()
            };
            let states = shown.states.get_or_insert_default();
            states.extensions.insert(id.to_owned(), its);
        }
        let is_its = |of: &UpdateTarget| matches!(of, UpdateTarget::Extension { extension } if extension == id);
        let rows = self.index.underway.iter().filter(|row| is_its(&row.of));
        shown.underway.extend(rows.cloned());
        self.adds_whose_commands(id, shown);
        self.adds_its_newest_commands(id, shown);
        self.adds_its_service(id, shown);
        self.adds_its_agent(id, shown);
        self.adds_what_works_with_it(id, shown);
    }

    fn adds_facts(&self, id: &str, shown: &mut Index) {
        if let Some(its) = self.index.state.about(id) {
            let all = shown.state.extension_facts.get_or_insert_default();
            all.insert(id.to_owned(), its.into_owned());
        }
    }

    fn adds_whose_commands(&self, id: &str, shown: &mut Index) {
        let its = self.index.state.about(id);
        for name in its.iter().flat_map(|its| &its.commands) {
            if let Some(whose) = self.whose_commands.get(name) {
                self.adds_facts(whose, shown);
            }
        }
    }

    fn adds_its_newest_commands(&self, id: &str, shown: &mut Index) {
        let all = self.index.newest_commands.iter();
        let its = all.filter(|(name, _)| self.whose_commands.get(*name) == Some(&id));
        let its = its.map(|(name, version)| (name.clone(), version.clone()));
        shown.newest_commands.extend(its);
    }

    fn adds_its_service(&self, id: &str, shown: &mut Index) {
        let state = &self.index.state;
        let Some(service) = self.index.services.get(id) else {
            return;
        };
        shown.services.insert(id.to_owned(), service.clone());
        let also = service.also.iter();
        for (id, connector) in also.filter_map(|id| Some((*id, state.connectors.get(id)?))) {
            let its = Connector {
                name: connector.name.clone(),
                server: McpServer::Http {
                    url: String::new(),
                    secrets: BTreeMap::new(),
                    sign_in: false,
                },
                used_in: connector.used_in.clone(),
            };
            let named = its.used_in.all_named();
            let named = named.filter_map(|id| Some((id, in_short(state.projects.get(&id)?))));
            shown.state.projects.extend(named);
            shown.state.connectors.insert(id, its);
        }
    }

    fn adds_its_agent(&self, id: &str, shown: &mut Index) {
        let state = &self.index.state;
        let kept = state.extensions.get(id);
        let Some(agent) = kept.and_then(|kept| kept.agent(id)) else {
            return;
        };
        let could_pay = state.profiles.iter().filter(|(_, its)| {
            let provider = its.account.provider();
            its.harness == agent || provider.is_some_and(|its| state.may_use(agent, its))
        });
        for (profile, its) in could_pay {
            shown.state.profiles.insert(*profile, its.clone());
            let key = its.account.provider_key();
            if let Some((id, key)) = key.and_then(|id| Some((id, state.keys.get(&id)?))) {
                let off = key.off.clone();
                let models = BTreeSet::new();
                shown.state.keys.insert(id, ProviderKey { models, off });
            }
            if let Some(brings) = its.account.provider() {
                self.adds_facts(brings, shown);
            }
            if its.harness == agent
                && let Some(on) = self.index.models.get(profile)
            {
                let all = on.all.iter().take(1).cloned().collect();
                let said_by = BTreeSet::new();
                shown.models.insert(*profile, ModelsOf { said_by, all });
            }
        }
        let wanted = state.agents_wanted.get(id);
        shown.state.agents_wanted.extend(wanted.cloned());
        let its = |all: &[String]| -> Vec<String> {
            let its = all.iter().filter(|name| *name == agent.reported_as());
            its.cloned().collect()
        };
        for (device, info) in &self.index.workers {
            let there = &mut shown.workers.entry(*device).or_default();
            let of_profiles = |all: &BTreeSet<ProfileId>| -> Vec<ProfileId> {
                let all = all.iter().copied();
                let is_its = |id: &ProfileId| {
                    let profile = state.profiles.get(id);
                    profile.is_some_and(|profile| profile.harness == agent)
                };
                all.filter(is_its).collect()
            };
            let inside = of_profiles(&info.habitats.signed_in_for_sandboxes);
            there.habitats.signed_in_for_sandboxes.extend(inside);
            let (has, all) = (&info.agents, &mut there.agents);
            all.profiles.extend(of_profiles(&has.profiles));
            all.refused.extend(of_profiles(&has.refused));
            all.keys_lent.extend(of_profiles(&has.keys_lent));
            all.installed.extend(its(&has.installed));
            if let Some(coming) = &has.installing {
                let all = all.installing.get_or_insert_default();
                all.extend(its(coming));
            }
            let failure = has.failed_agents.as_ref();
            let failure = failure.and_then(|all| all.get(agent.reported_as()));
            if let Some(failure) = failure {
                let all = all.failed_agents.get_or_insert_default();
                all.insert(agent.reported_as().to_owned(), failure.clone());
            }
            if let Some(missing) = has.missing.get(agent.reported_as()) {
                all.missing
                    .insert(agent.reported_as().to_owned(), missing.clone());
            }
        }
    }

    fn adds_what_works_with_it(&self, id: &str, shown: &mut Index) {
        let state = &self.index.state;
        let threads = self.index.threads.iter();
        for (thread, listed) in threads.filter(|(_, its)| its.status.is_busy()) {
            let profile = listed.summary.profile;
            let Some(its) = state.profiles.get(&profile) else {
                continue;
            };
            let agent = its.harness.slug();
            if agent != id && its.account.provider() != Some(id) {
                continue;
            }
            shown.threads.insert(*thread, busy(listed));
            shown.state.profiles.insert(profile, its.clone());
            let key = its.account.provider_key();
            let key = key.and_then(|id| Some((id, state.keys.get(&id)?.clone())));
            shown.state.keys.extend(key);
            for brings in [Some(agent), its.account.provider()].into_iter().flatten() {
                self.adds_facts(brings, shown);
            }
        }
    }
}

fn in_short(its: &Project) -> Project {
    Project {
        name: its.name.clone(),
        group: its.group.clone(),
        ..Project::default()
    }
}

fn busy(listed: &Listed) -> Listed {
    let created = Event {
        seq: 1,
        at_ms: 0,
        kind: EventKind::Created {
            title: String::new(),
            profile: listed.summary.profile,
            choice: ModelChoice {
                model: String::new(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
        },
    };
    let summary = Summary::start(&created).expect("a thread starts with its first event");
    Listed {
        status: Status {
            is_running: true,
            ..Status::default()
        },
        ..Listed::new(listed.worker, listed.target, summary)
    }
}
