use super::{Held, LocalDevice, skills::storage::remove_path};
use crate::{
    habitat::{delete, sandbox::restrict_macos_keychain_lookups},
    harness::{Described, model_service::GetsToItsModels},
    log_error,
};
use meh_daemon_common::{files::ONLY_YOU, formatting::error_string, native_agents::uses_adapter};
use meh_link::{
    habitat::{SandboxAvailability, WorkerHabitats},
    shared::{Profile, State},
};
use meh_proto::{
    id::ProfileId,
    profile::{Harness, SandboxAuth},
};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs::{DirBuilder, Permissions},
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const ANOTHER_ACCOUNT: &str = "that isn't the account it had";
const LOOKS_AGAIN: Duration = Duration::from_secs(60);

pub(super) fn signs_in_apart(state: &State, profile: &Profile) -> bool {
    let ways = state.ways(profile.harness);
    ways.in_a_sandbox(&profile.account) == SandboxAuth::SignsInApart
}

fn is_whose(profile: &Profile, folder: &Path) -> bool {
    let its = Described::default().accounts(profile.harness);
    let found = its.signed_in_as(folder);
    found.is_some_and(|found| profile.account.is(&found))
}

fn leaves_only(folder: &Path, file: Option<&OsStr>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if Some(entry.file_name().as_os_str()) == file {
            continue;
        }
        remove_path(&entry.path())?;
    }
    Ok(())
}

fn only_yours(folder: &Path) -> std::io::Result<()> {
    let mut makes = DirBuilder::new();
    makes.recursive(true).mode(ONLY_YOU).create(folder)?;
    std::fs::set_permissions(folder, Permissions::from_mode(ONLY_YOU))
}

impl LocalDevice {
    fn kept_for_sandboxes(
        &self,
        described: &Described,
        id: ProfileId,
        profile: &Profile,
    ) -> Option<PathBuf> {
        let models = described.gets_to_its_models(profile.harness, &profile.account, None);
        let Some(GetsToItsModels::Itself { file, .. }) = models else {
            return None;
        };
        let all = self.0.home.sign_ins_of_sandboxes();
        Some(all.join(id.to_string()).join(file))
    }

    pub(super) fn signed_in_for_sandboxes(&self, held: &Held) -> BTreeSet<ProfileId> {
        let all = held.settings.state().profiles.iter();
        let is_kept = |id: ProfileId, profile: &Profile| {
            let file = self.kept_for_sandboxes(&held.described, id, profile);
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

    pub(super) fn takes_one(
        &self,
        id: ProfileId,
        profile: &Profile,
        from: &Path,
    ) -> Result<(), String> {
        match is_whose(profile, from) {
            true => self.keeps_one(&Described::default(), id, profile, from),
            false => Err(ANOTHER_ACCOUNT.to_owned()),
        }
    }

    pub(super) fn keeps_one(
        &self,
        described: &Described,
        id: ProfileId,
        profile: &Profile,
        from: &Path,
    ) -> Result<(), String> {
        let to = self.kept_for_sandboxes(described, id, profile);
        let to = to.ok_or("that account has no sign-in for sandboxes")?;
        let (folder, file) = to.parent().zip(to.file_name()).ok_or("it has no folder")?;
        let new = from.join(file);
        if !new.symlink_metadata().is_ok_and(|its| its.is_file()) {
            return Err("it left no sign-in for sandboxes".to_owned());
        }
        only_yours(folder).map_err(error_string)?;
        if uses_adapter(profile.harness) {
            leaves_only(folder, Some(file)).map_err(error_string)?;
        }
        if to.is_dir() && !to.is_symlink() {
            delete(&to).map_err(error_string)?;
        }
        std::fs::rename(new, &to).map_err(error_string)
    }

    pub(super) fn forgets_sign_ins_for_sandboxes(&self, held: &Held) {
        let all = std::fs::read_dir(self.0.home.sign_ins_of_sandboxes());
        for entry in all.into_iter().flatten().flatten() {
            let id = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok());
            let is_known = |id: ProfileId| held.settings.state().has_profile(id);
            let path = entry.path();
            let mut all = held.signing_in.iter();
            let is_left = || !all.any(|its| its.is_under_way_in(&path));
            if id.map_or_else(is_left, |id| !is_known(id)) {
                let deleted = delete(&entry.path());
                log_error("couldn't delete a sign-in for sandboxes", deleted);
            }
        }
    }

    pub(super) fn forgets_sign_ins_of_another_company(&self, held: &Held, state: &State) {
        for (id, now) in &state.profiles {
            let is_the_same = |before: &Profile| before.account.is_exactly(&now.account);
            let was = held.settings.known_profiles().get(id);
            if uses_adapter(now.harness) && !was.is_none_or(is_the_same) {
                let folder = self.0.home.sign_ins_of_sandboxes().join(id.to_string());
                let emptied = match leaves_only(&folder, None) {
                    Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                    emptied => emptied,
                };
                log_error("couldn't delete a sign-in for sandboxes", emptied);
            }
        }
    }

    pub(super) fn signs_in_for_sandboxes(
        &self,
        harness: Harness,
        folder: &Path,
    ) -> Result<crate::adapter::Command, String> {
        only_yours(&self.0.home.sign_ins_of_sandboxes()).map_err(error_string)?;
        let mut makes = DirBuilder::new();
        makes.mode(ONLY_YOU).create(folder).map_err(error_string)?;
        let (command, environment) = self.0.catalog.sign_in(harness, Some(folder))?;
        Ok((restrict_macos_keychain_lookups(command), environment))
    }

    pub(super) fn habitats(&self, held: &Held) -> WorkerHabitats {
        WorkerHabitats {
            signed_in_for_sandboxes: self.signed_in_for_sandboxes(held),
            ..held.device_info.current().habitats.clone()
        }
    }

    async fn sees_if_it_can_run_sandboxes(&self) -> bool {
        let can = self.0.runtime.check_sandboxes_available().await;
        let can = can.map_or_else(SandboxAvailability::Unavailable, |()| {
            SandboxAvailability::Ready
        });
        let is_ready = can == SandboxAvailability::Ready;
        self.set_info(|info| info.habitats.sandboxes = Some(can));
        is_ready
    }

    pub async fn keeps_seeing_if_it_can_run_sandboxes(self) {
        while !self.sees_if_it_can_run_sandboxes().await {
            let begins = self.0.began_to_use_sandboxes.notified();
            if self.state().uses_sandboxes_on(self.own()) {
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
    use crate::test_worker;
    use meh_link::{habitat::HabitatKind, shared::State};
    use meh_proto::profile::Account;

    const FILE: &str = ".credentials.json";

    fn with_claude(local_device: &LocalDevice, id: ProfileId) -> Profile {
        let account = Account::Subscription {
            email: Some("ada@example.com".into()),
            plan: None,
            organization: None,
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
        local_device.set_state(state);
        profile
    }

    fn someone_signs_in(local_device: &LocalDevice, email: &str) -> PathBuf {
        let folder = local_device.new_sign_in_for_sandboxes("sign-in-1");
        only_yours(&folder).unwrap();
        let about = serde_json::json!({"oauthAccount": {"emailAddress": email}});
        std::fs::write(folder.join(".claude.json"), about.to_string()).unwrap();
        std::fs::write(folder.join(FILE), "new").unwrap();
        folder
    }

    fn has_one(local_device: &LocalDevice, id: ProfileId) -> bool {
        local_device.show_agents();
        local_device
            .info()
            .habitats
            .signed_in_for_sandboxes
            .contains(&id)
    }

    #[test]
    fn a_sign_in_for_sandboxes_is_only_kept_for_its_own_account() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&local_device, id);

        let someone_elses = someone_signs_in(&local_device, "eve@example.com");
        assert!(
            local_device
                .takes_one(id, &profile, &someone_elses)
                .is_err()
        );
        assert!(!has_one(&local_device, id));

        let own = someone_signs_in(&local_device, "Ada@example.com");
        local_device.takes_one(id, &profile, &own).unwrap();
        assert!(has_one(&local_device, id));
        assert!(!local_device.info().agents.profiles.contains(&id));

        local_device.sign_in_of_sandboxes_changed(id, false);
        assert!(!has_one(&local_device, id));
        local_device.sign_in_of_sandboxes_changed(id, true);
        assert!(has_one(&local_device, id));
    }

    #[test]
    fn what_a_sandbox_left_in_its_place_leads_a_new_sign_in_nowhere() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&local_device, id);
        let kept = local_device
            .kept_for_sandboxes(&Described::default(), id, &profile)
            .unwrap();
        let yours = folder.join("yours");
        std::fs::write(&yours, "yours").unwrap();
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&yours, &kept).unwrap();
        assert!(!has_one(&local_device, id), "a link is no sign-in");
        let own = someone_signs_in(&local_device, "ada@example.com");
        local_device.takes_one(id, &profile, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&yours).unwrap(), "yours");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "new");

        std::fs::remove_file(&kept).unwrap();
        std::fs::create_dir_all(kept.join("in the way")).unwrap();
        let own = someone_signs_in(&local_device, "ada@example.com");
        local_device.takes_one(id, &profile, &own).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "new");
    }

    #[test]
    fn a_removed_profile_leaves_no_sign_in_behind() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&local_device, id);
        let own = someone_signs_in(&local_device, "ada@example.com");
        local_device.takes_one(id, &profile, &own).unwrap();
        with_claude(&local_device, id);
        let kept = local_device
            .kept_for_sandboxes(&Described::default(), id, &profile)
            .unwrap();
        assert!(kept.exists());
        let left = someone_signs_in(&local_device, "ada@example.com");
        with_claude(&local_device, id);
        assert!(!left.exists(), "nobody signs in there any more");
        local_device.set_state(State::default());
        assert!(!kept.parent().unwrap().exists());
    }

    #[test]
    fn a_profile_from_a_later_meh_keeps_its_sign_in() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        let id = ProfileId::made_at(1);
        let profile = with_claude(&local_device, id);
        let own = someone_signs_in(&local_device, "ada@example.com");
        local_device.takes_one(id, &profile, &own).unwrap();
        let mut state = serde_json::to_value(local_device.state()).unwrap();
        state["profiles"][id.to_string()]["harness"] = "from_later".into();
        local_device.set_state(serde_json::from_value(state).unwrap());
        assert!(
            local_device
                .kept_for_sandboxes(&Described::default(), id, &profile)
                .unwrap()
                .exists()
        );
    }

    #[tokio::test]
    async fn a_device_says_why_it_cant_run_sandboxes() {
        let folder = meh_testing::TestDir::new();
        let local_device = test_worker::local_device(&folder);
        assert_eq!(
            local_device.info().habitats.sandboxes,
            Some(SandboxAvailability::Checking)
        );
        assert!(!local_device.sees_if_it_can_run_sandboxes().await);
        let refused = SandboxAvailability::Unavailable("this device can't make sandboxes".into());
        assert_eq!(local_device.info().habitats.sandboxes, Some(refused));
    }
}
