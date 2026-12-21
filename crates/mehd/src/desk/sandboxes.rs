use super::{Desk, Held, SigningIn};
use crate::{
    files::ONLY_YOU,
    habitat::{delete, sandbox::away_from_the_keychain},
    harness::{model_service::GetsToItsModels, on_device},
    log_error,
    words::say,
};
use meh_link::{
    api::FoundAccount,
    habitat::{HabitatsThere, Sandboxes},
    shared::Profile,
};
use meh_proto::{
    id::ProfileId,
    profile::{Account, Harness, InASandbox},
};
use std::{
    collections::BTreeSet,
    fs::{DirBuilder, Permissions},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

const LOOKS_AGAIN: Duration = Duration::from_secs(60);

pub(super) fn signs_in_apart(profile: &Profile) -> bool {
    profile.harness.in_a_sandbox(&profile.account) == InASandbox::SignsInApart
}

fn is_whose(profile: &Profile, folder: &Path) -> bool {
    let found = Account::Subscription {
        email: on_device(profile.harness).signed_in_as(folder),
        plan: None,
    };
    profile.account.is(&found)
}

fn only_yours(folder: &Path) -> std::io::Result<()> {
    let mut makes = DirBuilder::new();
    makes.recursive(true).mode(ONLY_YOU).create(folder)?;
    std::fs::set_permissions(folder, Permissions::from_mode(ONLY_YOU))
}

impl Desk {
    fn kept_for_sandboxes(&self, id: ProfileId, profile: &Profile) -> Option<PathBuf> {
        let models = on_device(profile.harness).gets_to_its_models(&profile.account);
        let Some(GetsToItsModels::Itself { file, .. }) = models else {
            return None;
        };
        let all = self.0.home.sign_ins_of_sandboxes();
        Some(all.join(id.to_string()).join(file))
    }

    pub(super) fn signed_in_for_sandboxes(&self, held: &Held) -> BTreeSet<ProfileId> {
        let all = held.state.profiles.iter();
        let is_kept = |id: ProfileId, profile: &Profile| {
            let file = self.kept_for_sandboxes(id, profile);
            file.is_some_and(|file| file.symlink_metadata().is_ok_and(|its| its.is_file()))
        };
        all.filter(|(id, _)| !held.refused_in_sandboxes.contains(id))
            .filter(|(id, profile)| is_kept(**id, profile))
            .map(|(id, _)| *id)
            .collect()
    }

    pub(super) fn new_sign_in_for_sandboxes(&self, id: &str) -> PathBuf {
        self.0.home.sign_ins_of_sandboxes().join(id)
    }

    pub(super) fn didnt_begin(&self, id: &str) {
        let mut held = self.0.held.lock().unwrap();
        for its in held.signing_in.extract_if(.., |its| its.id == id) {
            if let Some(folder) = its.folder.filter(|_| its.for_sandboxes.is_some()) {
                log_error("couldn't delete where someone signed in", delete(&folder));
            }
        }
    }

    pub(super) fn takes_sign_ins_for_sandboxes(&self, held: &mut Held) {
        let runtime = &self.0.runtime;
        let over = held.signing_in.extract_if(.., |its| {
            its.for_sandboxes.is_some()
                && (runtime.has_terminal_succeeded(&its.id) || !runtime.is_terminal_open(&its.id))
        });
        for its in over.collect::<Vec<_>>() {
            let (Some(id), Some(folder)) = (its.for_sandboxes, its.folder) else {
                continue;
            };
            if runtime.take_terminal_success(&its.id)
                && let Some(profile) = held.state.profiles.get(&id).cloned()
            {
                let took = self.takes_one(id, &profile, &folder);
                let took = log_error("couldn't keep a sign-in for sandboxes", took).is_some();
                if took {
                    held.refused_in_sandboxes.remove(&id);
                }
                held.took_for_sandboxes.insert(id, (profile, took));
            }
            log_error("couldn't delete where someone signed in", delete(&folder));
        }
    }

    pub(super) async fn finds_accounts(&self, whose: Option<ProfileId>) -> Vec<FoundAccount> {
        let found = self.look_for_accounts().await;
        self.with_how_it_ended(found, whose)
    }

    fn with_how_it_ended(
        &self,
        mut found: Vec<FoundAccount>,
        whose: Option<ProfileId>,
    ) -> Vec<FoundAccount> {
        let held = self.0.held.lock().unwrap();
        let took = whose.and_then(|id| held.took_for_sandboxes.get(&id));
        let Some((profile, is_its)) = took else {
            return found;
        };
        let is_there =
            |its: &FoundAccount| its.harness == profile.harness && profile.account.is(&its.account);
        if !is_its {
            found.retain(|its| !is_there(its));
        } else if !found.iter().any(is_there) {
            found.push(FoundAccount {
                harness: profile.harness,
                account: profile.account.clone(),
                models: vec![],
            });
        }
        found
    }

    fn takes_one(&self, id: ProfileId, profile: &Profile, from: &Path) -> Result<(), String> {
        if !is_whose(profile, from) {
            return Err("it's another account".to_owned());
        }
        let to = self.kept_for_sandboxes(id, profile);
        let to = to.ok_or("that account has no sign-in for sandboxes")?;
        let (folder, file) = to.parent().zip(to.file_name()).ok_or("it has no folder")?;
        only_yours(folder).map_err(say)?;
        if to.is_dir() && !to.is_symlink() {
            std::fs::remove_dir_all(&to).map_err(say)?;
        }
        std::fs::rename(from.join(file), &to).map_err(say)
    }

    pub(super) fn forgets_sign_ins_for_sandboxes(&self, held: &mut Held) {
        let profiles = &held.state.profiles;
        held.took_for_sandboxes
            .retain(|id, _| profiles.contains_key(id));
        let all = std::fs::read_dir(self.0.home.sign_ins_of_sandboxes());
        for entry in all.into_iter().flatten().flatten() {
            let id = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok());
            let is_known = |id: ProfileId| held.state.profiles.contains_key(&id);
            let path = entry.path();
            let is_under_way = |its: &SigningIn| its.folder.as_ref() == Some(&path);
            let is_left = || !held.signing_in.iter().any(is_under_way);
            if id.map_or_else(is_left, |id| !is_known(id)) {
                let deleted = delete(&entry.path());
                log_error("couldn't delete a sign-in for sandboxes", deleted);
            }
        }
    }

    pub(super) fn signs_in_for_sandboxes(
        &self,
        harness: Harness,
        folder: &Path,
    ) -> Result<crate::adapter::Command, String> {
        only_yours(&self.0.home.sign_ins_of_sandboxes()).map_err(say)?;
        let mut makes = DirBuilder::new();
        makes.mode(ONLY_YOU).create(folder).map_err(say)?;
        let (command, environment) = self.0.catalog.sign_in(harness, Some(folder))?;
        Ok((away_from_the_keychain(command), environment))
    }

    pub(super) fn habitats(&self, held: &Held) -> HabitatsThere {
        HabitatsThere {
            signed_in_for_sandboxes: self.signed_in_for_sandboxes(held),
            ..held.info.habitats.clone()
        }
    }

    async fn sees_if_it_can_run_sandboxes(&self) -> bool {
        let can = self.0.runtime.can_make_rooms().await;
        let can = can.map_or_else(Sandboxes::Refused, |()| Sandboxes::Ready);
        let is_ready = can == Sandboxes::Ready;
        self.set_info(|info| info.habitats.sandboxes = Some(can));
        is_ready
    }

    pub async fn keeps_seeing_if_it_can_run_sandboxes(self) {
        while !self.sees_if_it_can_run_sandboxes().await {
            let begins = self.0.began_to_use_sandboxes.notified();
            if self.state().uses_sandboxes() {
                let _ = tokio::time::timeout(LOOKS_AGAIN, begins).await;
            } else {
                begins.await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::no_agents;
    use meh_link::{habitat::HabitatKind, shared::State};

    const FILE: &str = ".credentials.json";

    fn with_claude(desk: &Desk, id: ProfileId) -> Profile {
        let account = Account::Subscription {
            email: Some("ada@example.com".into()),
            plan: None,
        };
        let profile = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        let mut state = State {
            habitat: HabitatKind::Sandbox,
            ..State::default()
        };
        state.profiles.insert(id, profile.clone());
        desk.set_state(state);
        profile
    }

    fn someone_signs_in(desk: &Desk, email: &str) -> PathBuf {
        let folder = desk.new_sign_in_for_sandboxes("sign-in-1");
        only_yours(&folder).unwrap();
        let about = serde_json::json!({"oauthAccount": {"emailAddress": email}});
        std::fs::write(folder.join(".claude.json"), about.to_string()).unwrap();
        std::fs::write(folder.join(FILE), "new").unwrap();
        folder
    }

    fn has_one(desk: &Desk, id: ProfileId) -> bool {
        desk.show_agents();
        desk.info().habitats.signed_in_for_sandboxes.contains(&id)
    }

    #[test]
    fn a_sign_in_for_sandboxes_is_only_kept_for_its_own_account() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&desk, id);

        let someone_elses = someone_signs_in(&desk, "eve@example.com");
        assert!(desk.takes_one(id, &profile, &someone_elses).is_err());
        assert!(!has_one(&desk, id));

        let own = someone_signs_in(&desk, "Ada@example.com");
        desk.takes_one(id, &profile, &own).unwrap();
        assert!(has_one(&desk, id));
        assert!(!desk.info().agents.profiles.contains(&id));

        desk.sign_in_of_sandboxes_changed(id, false);
        assert!(!has_one(&desk, id));
        desk.sign_in_of_sandboxes_changed(id, true);
        assert!(has_one(&desk, id));
    }

    #[test]
    fn what_a_sandbox_left_in_its_place_leads_a_new_sign_in_nowhere() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&desk, id);
        let kept = desk.kept_for_sandboxes(id, &profile).unwrap();
        let yours = folder.join("yours");
        std::fs::write(&yours, "yours").unwrap();
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&yours, &kept).unwrap();
        assert!(!has_one(&desk, id), "a link is no sign-in");
        let own = someone_signs_in(&desk, "ada@example.com");
        desk.takes_one(id, &profile, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&yours).unwrap(), "yours");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "new");

        std::fs::remove_file(&kept).unwrap();
        std::fs::create_dir_all(kept.join("in the way")).unwrap();
        let own = someone_signs_in(&desk, "ada@example.com");
        desk.takes_one(id, &profile, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "new");
    }

    #[test]
    fn a_removed_profile_leaves_no_sign_in_behind() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&desk, id);
        let own = someone_signs_in(&desk, "ada@example.com");
        desk.takes_one(id, &profile, &own).unwrap();
        with_claude(&desk, id);
        let kept = desk.kept_for_sandboxes(id, &profile).unwrap();
        assert!(kept.exists());
        let left = someone_signs_in(&desk, "ada@example.com");
        with_claude(&desk, id);
        assert!(!left.exists(), "nobody signs in there any more");
        desk.set_state(State::default());
        assert!(!kept.parent().unwrap().exists());
    }

    #[test]
    fn how_a_sign_in_for_sandboxes_ended_is_only_said_about_that_one() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&desk, id);
        let took = |is_its| {
            let mut held = desk.0.held.lock().unwrap();
            let its = (profile.clone(), is_its);
            held.took_for_sandboxes.insert(id, its);
        };
        let says = |whose| desk.with_how_it_ended(vec![], whose);
        took(true);
        assert_eq!(says(Some(id)).len(), 1);
        assert_eq!(says(None), []);
        let other = Some(ProfileId::made_at(2));
        assert_eq!(says(other), []);
        took(false);
        assert_eq!(says(Some(id)), []);
        took(true);
        desk.set_state(State::default());
        assert_eq!(says(Some(id)), [], "it was removed");
    }

    #[tokio::test]
    async fn a_device_says_why_it_cant_run_sandboxes() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        assert_eq!(desk.info().habitats.sandboxes, Some(Sandboxes::Checking));
        assert!(!desk.sees_if_it_can_run_sandboxes().await);
        let refused = Sandboxes::Refused("this device can't make sandboxes".into());
        assert_eq!(desk.info().habitats.sandboxes, Some(refused));
    }
}
