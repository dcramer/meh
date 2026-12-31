use super::{Held, LocalDevice};
use crate::{
    log_error, repository,
    worker::{Worker, WorkerError},
};
use meh_link::{
    api::{KnownProject, Report},
    shared::{Profile, State},
};
use meh_proto::{
    compat_serde::PreserveUnknown,
    id::{ChatId, ProfileId, ProjectId},
    thread::ThreadTarget,
};
use std::collections::{BTreeMap, BTreeSet};

const KNOWN_PROJECTS: &str = "projects";
pub(super) const KNOWN_PROFILES: &str = "profiles";

pub(super) struct Settings {
    state: State,
    has_been_heard: bool,
    projects: BTreeMap<ProjectId, KnownProject>,
    profiles: PreserveUnknown<BTreeMap<ProfileId, Profile>>,
    listed_profiles: BTreeSet<ProfileId>,
}

impl Settings {
    pub(super) fn load(worker: &Worker) -> Result<Self, WorkerError> {
        let mut projects: BTreeMap<ProjectId, KnownProject> = worker.setting(KNOWN_PROJECTS)?;
        projects.retain(|_, its| !its.is_for_chats);
        Ok(Self {
            state: State::default(),
            has_been_heard: false,
            projects,
            profiles: worker.setting(KNOWN_PROFILES)?,
            listed_profiles: BTreeSet::new(),
        })
    }

    pub(super) fn state(&self) -> &State {
        &self.state
    }

    pub(super) fn have_been_heard(&self) -> bool {
        self.has_been_heard
    }

    pub(super) fn known_profiles(&self) -> &BTreeMap<ProfileId, Profile> {
        &self.profiles
    }

    pub(super) fn may_come_from_another_gateway(&mut self) {
        self.listed_profiles.clear();
    }
}

impl Held {
    pub(super) fn knows(&self, project: ProjectId) -> Option<KnownProject> {
        self.settings.projects.get(&project).cloned().or_else(|| {
            let path = self.checkouts.of(project)?;
            let is_folder = self.settings.state.is_folder(project) || !path.join(".git").exists();
            Some(KnownProject {
                name: path.file_name()?.to_string_lossy().into_owned(),
                remote: (!is_folder).then(|| repository::remote(path)).flatten(),
                is_for_chats: false,
                is_folder,
            })
        })
    }
}

impl LocalDevice {
    pub fn state(&self) -> State {
        self.0.held.lock().unwrap().settings.state.clone()
    }

    pub fn heard_state(&self) -> Option<State> {
        let held = self.0.held.lock().unwrap();
        held.settings
            .has_been_heard
            .then(|| held.settings.state.clone())
    }

    pub(crate) fn set_state(&self, state: State) {
        let mut held = self.0.held.lock().unwrap();
        if let Some(own) = state.devices.get(&self.0.own) {
            self.0.worker.set_name(own.name.clone());
            let set = self.0.worker.set_most_turns(own.most_turns);
            log_error("couldn't save how many turns run at once", set);
        }
        let set = self.0.worker.set_advanced(state.advanced);
        log_error("couldn't save the advanced settings", set);
        state.apply_to_reports();
        if !held.settings.has_been_heard
            || (&state.diagnostics, state.install)
                != (
                    &held.settings.state.diagnostics,
                    held.settings.state.install,
                )
        {
            let saved = meh_link::reporting::save(&self.0.home.0, &state);
            log_error("couldn't save the diagnostics setting", saved);
        }
        let (off, gone) = self.profiles_off(&state, &held);
        self.catalog().forget_keys(&gone);
        self.forgets_sign_ins_of_another_company(&held, &state);
        let mut known = held.settings.profiles.clone();
        known.retain(|id, _| !held.settings.listed_profiles.contains(id));
        held.settings.listed_profiles = state.profiles.keys().copied().collect();
        known.extend(state.profiles.clone().into_known());
        if known != held.settings.profiles {
            let saved = self.0.worker.set_setting(KNOWN_PROFILES, &known);
            log_error("couldn't save which profiles there are", saved);
            held.settings.profiles = known;
        }
        self.0.worker.agents_are_off(off);
        self.follow_skills(&state);
        self.0.installed_extensions.forget_whats_off(&state);
        let github_is_off = state.github_is_off();
        let fixes_itself = state.fixes_pull_requests();
        let set = self.0.worker.set_fixes_itself(fixes_itself);
        log_error("couldn't save if pull requests are fixed", set);
        let fixes_itself = Some(fixes_itself);
        let own = self.own();
        if state.uses_sandboxes_on(own) && !held.settings.state.uses_sandboxes_on(own) {
            self.0.began_to_use_sandboxes.notify_one();
        }
        held.described = self.described(&state);
        self.catalog().hears_of_agents(held.described.clone());
        self.makes_places_for_added_agents(&mut held);
        self.keep_until_fetched(&held.settings.state, &state);
        held.settings.state = state;
        held.settings.has_been_heard = true;
        let moved = log_error(
            "couldn't follow where projects went",
            self.follow_projects(&mut held),
        );
        self.takes_sign_ins_for_sandboxes(&mut held);
        self.forgets_sign_ins_for_sandboxes(&held);
        self.match_up(&mut held);
        self.0.agents.notify_one();
        self.0
            .github_is_off
            .send_if_modified(|is_off| std::mem::replace(is_off, github_is_off) != github_is_off);
        self.0
            .fixes_itself
            .send_if_modified(|its| std::mem::replace(its, fixes_itself) != fixes_itself);
        let missing: Vec<_> = held
            .settings
            .state
            .projects
            .iter()
            .filter(|(id, _)| held.checkouts.of(**id).is_none())
            .filter_map(|(id, project)| Some((*id, project.remote.clone()?)))
            .collect();
        drop(held);
        log_error(
            "couldn't say where threads went",
            self.show_moved(&moved.unwrap_or_default()),
        );
        self.forgets_removed_servers();
        self.0.mcp_proxy.end_replaced_servers(self);
        self.0.installed_extensions.changed.notify_one();
        self.tell_connectors();
        self.describe_what_was_saved();
        if missing.is_empty() {
            return;
        }
        let local_device = self.clone();
        meh_telemetry::blocking(move || {
            log_error(
                "couldn't look for missing projects",
                local_device.look_for(&missing),
            )
        });
    }

    fn profiles_off(
        &self,
        state: &State,
        held: &Held,
    ) -> (BTreeSet<ProfileId>, BTreeSet<ProfileId>) {
        let mut all = self.0.worker.profiles_in_use();
        all.extend(held.settings.profiles.keys());
        all.extend(state.profiles.keys());
        let mut gone = all.clone();
        gone.retain(|id| match held.settings.profiles.get(id) {
            _ if state.has_profile(*id) || held.settings.profiles.is_from_later(id) => false,
            Some(its) => its.account.is_shared() || held.settings.listed_profiles.contains(id),
            None => self.0.worker.agent_is_off(*id),
        });
        all.retain(|id| gone.contains(id) || !state.is_on(*id));
        (all, gone)
    }

    fn follow_projects(&self, held: &mut Held) -> Result<Vec<ThreadTarget>, WorkerError> {
        let its_projects = self.0.worker.projects()?;
        let mut known = held.settings.projects.clone();
        let mut moved = vec![];
        for (id, project) in &held.settings.state.projects {
            let its = KnownProject {
                name: project.name.clone(),
                remote: project.remote.clone(),
                is_for_chats: false,
                is_folder: project.is_folder,
            };
            known.insert(*id, its);
        }
        for id in its_projects {
            if held.settings.state.projects.contains_key(&id) {
                continue;
            }
            if held.settings.state.is_legacy_chat(id) {
                let chat = ChatId::from_project(id).into();
                self.0.worker.move_threads(id, chat)?;
                known.remove(&id);
                moved.push(chat);
                continue;
            }
            let Some(remote) = held.knows(id).and_then(|project| project.remote) else {
                continue;
            };
            let Some(to) = held.settings.state.project_at(&remote) else {
                continue;
            };
            self.0.worker.move_threads(id, to.into())?;
            known.remove(&id);
            held.checkouts.go_with(id, to, &self.0.worker)?;
            moved.push(to.into());
        }
        if known != held.settings.projects {
            self.0.worker.set_setting(KNOWN_PROJECTS, &known)?;
            held.settings.projects = known;
        }
        Ok(moved)
    }

    fn show_moved(&self, moved: &[ThreadTarget]) -> Result<(), WorkerError> {
        if moved.is_empty() {
            return Ok(());
        }
        for (thread, (target, summary)) in self.0.worker.all()? {
            if moved.contains(&target) {
                let summary = Box::new(summary);
                self.report(Report::Thread {
                    thread,
                    target,
                    summary,
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{local_device::tests::with_a_thread, test_worker};
    use meh_proto::profile::{Account, Harness};

    #[tokio::test]
    async fn a_removed_profile_stops_its_threads_but_not_one_the_gateway_hasnt_heard_of() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let thread = with_a_thread(&local_device, &folder).await;
        let its = local_device.worker().summary(thread).unwrap().profile;
        let own = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        for (account, is_claimed) in [(own, true), (Account::key("sk-one-4f2a"), false)] {
            let mut with_it = State::default();
            let profile = Profile {
                name: "Mine".into(),
                harness: Harness::Codex,
                account,
                group: None,
            };
            with_it.profiles.insert(its, profile);
            local_device.set_state(with_it.clone());
            assert!(!local_device.worker().agent_is_off(its));

            let _another_gateway = local_device.open(None).await;
            local_device.set_state(State::default());
            assert_eq!(local_device.worker().agent_is_off(its), !is_claimed);

            local_device.set_state(with_it);
            assert!(!local_device.worker().agent_is_off(its));
            for _ in 0..2 {
                local_device.set_state(State::default());
                assert!(local_device.worker().agent_is_off(its));
            }
        }
    }

    #[test]
    fn first_state_overwrites_stale_diagnostics_file_even_when_default() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let path = local_device.home().0.join("diagnostics.json");
        std::fs::write(&path, r#"{"share":true}"#).unwrap();

        local_device.set_state(State::default());

        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["share"], serde_json::Value::Null);
    }
}
