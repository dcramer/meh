use crate::{
    api::{Index, Listed, StartThread, WorkerInfo},
    placement,
    shared::{Project, State},
};
use meh_proto::{
    compat_serde::lenient_de,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness, SandboxAuth},
    thread::{Needs, ThreadTarget},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HabitatKind {
    #[default]
    Worktree,
    Sandbox,
    #[serde(other)]
    Unknown,
}

impl HabitatKind {
    pub const ALL: [Self; 2] = [Self::Worktree, Self::Sandbox];

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Worktree => "Worktree",
            Self::Sandbox => "Sandbox",
            Self::Unknown => "Unknown",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Worktree => "It can reach everything you can.",
            Self::Sandbox => "Only its own files, and the internet.",
            Self::Unknown => "",
        }
    }

    pub fn is_experimental(self) -> bool {
        self == Self::Sandbox
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum SandboxAvailability {
    Checking,
    Ready,
    #[serde(rename = "refused")]
    Unavailable(SandboxUnavailable),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxUnavailable {
    #[serde(rename = "why")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

impl From<String> for SandboxUnavailable {
    fn from(reason: String) -> Self {
        Self {
            reason,
            command: None,
        }
    }
}

impl From<&str> for SandboxUnavailable {
    fn from(reason: &str) -> Self {
        reason.to_owned().into()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerHabitats {
    #[serde(
        deserialize_with = "lenient_de::if_known",
        skip_serializing_if = "Option::is_none"
    )]
    pub sandboxes: Option<SandboxAvailability>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub signed_in_for_sandboxes: BTreeSet<ProfileId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HabitatRequirement {
    Exactly(HabitatKind),
    AtLeast(HabitatKind),
}

impl HabitatRequirement {
    pub const DEFAULT: Self = Self::AtLeast(HabitatKind::Worktree);

    pub fn resolve(self, picked: HabitatKind) -> HabitatKind {
        match self {
            Self::Exactly(kind) => kind,
            Self::AtLeast(kind) => kind.max(picked),
        }
    }

    pub fn resolve_for(
        self,
        state: &State,
        target: impl Into<ThreadTarget>,
        device: DeviceId,
    ) -> HabitatKind {
        self.resolve(state.effective_habitat(target, device))
    }
}

impl StartThread {
    pub fn habitat_requirement(&self) -> HabitatRequirement {
        HabitatRequirement::AtLeast(self.habitat.unwrap_or_default())
    }
}

impl State {
    fn habitat_picked_for(&self, device: DeviceId) -> Option<HabitatKind> {
        self.devices.get(&device)?.habitat
    }

    pub fn effective_habitat(
        &self,
        target: impl Into<ThreadTarget>,
        device: DeviceId,
    ) -> HabitatKind {
        let project = match target.into() {
            ThreadTarget::Project(id) => id,
            ThreadTarget::Space(_) | ThreadTarget::Chat(_) => return HabitatKind::Worktree,
        };
        let its = self.projects.get(&project);
        if its.is_some_and(|its| its.is_folder) {
            return HabitatKind::Worktree;
        }
        let picked = [
            its.and_then(|its| its.habitat),
            self.habitat_picked_for(device),
        ];
        let least = picked.into_iter().flatten().min();
        least.unwrap_or(self.habitat)
    }

    pub fn uses_sandboxes_on(&self, device: DeviceId) -> bool {
        if let Some(picked) = self.habitat_picked_for(device) {
            return picked == HabitatKind::Sandbox;
        }
        let mut all = self.projects.iter();
        self.habitat == HabitatKind::Sandbox
            || all.any(|(_, its)| its.habitat == Some(HabitatKind::Sandbox))
    }
}

impl Index {
    pub fn thread_habitat(&self, thread: ThreadId) -> Option<HabitatKind> {
        self.threads.get(&thread).map(kind_of)
    }

    pub fn inherited_habitat(&self, thread: ThreadId) -> HabitatRequirement {
        HabitatRequirement::AtLeast(self.thread_habitat(thread).unwrap_or_default())
    }

    fn has_sandboxes_on(&self, device: DeviceId) -> bool {
        let mut there = self.threads.values().filter(|its| its.worker == device);
        self.state.uses_sandboxes_on(device)
            || there.any(|its| kind_of(its) == HabitatKind::Sandbox)
    }

    pub fn missing_sign_in_habitat(&self, device: DeviceId, profile: ProfileId) -> HabitatKind {
        let its = self.state.profiles.get(&profile);
        let Some((its, info)) = its.zip(self.workers.get(&device)) else {
            return HabitatKind::Worktree;
        };
        let has = |kind| is_signed_in_on(self, kind, device, profile);
        let could = self.state.ways(its.harness).in_a_sandbox(&its.account)
            == SandboxAuth::SignsInApart
            && matches!(
                info.habitats.sandboxes,
                Some(SandboxAvailability::Ready | SandboxAvailability::Checking)
            );
        if !could || has(HabitatKind::Sandbox) {
            return HabitatKind::Worktree;
        }
        let waiting = self.threads.values().filter(|its| {
            its.worker == device
                && its.summary.profile == profile
                && its.status.needs == Some(Needs::SignIn)
                && its.summary.archived.is_none()
        });
        let waiting = waiting.max_by_key(|its| its.status.needs_since_ms);
        let has_the_usual = has(HabitatKind::Worktree);
        let is_used = self.has_sandboxes_on(device);
        waiting
            .map(kind_of)
            .unwrap_or(match (has_the_usual, is_used) {
                (true, true) => HabitatKind::Sandbox,
                (true, false) => HabitatKind::Worktree,
                (false, _) => {
                    let picked = self.state.habitat_picked_for(device);
                    picked.unwrap_or(self.state.habitat)
                }
            })
    }
}

fn kind_of(listed: &Listed) -> HabitatKind {
    match listed.summary.is_sandboxed {
        true => HabitatKind::Sandbox,
        false => HabitatKind::Worktree,
    }
}

pub fn validate_project_habitat(kind: HabitatKind, project: &Project) -> Result<(), String> {
    let name = &project.name;
    match kind {
        HabitatKind::Worktree => Ok(()),
        HabitatKind::Unknown => Err(format!("{name} needs a newer meh to start here")),
        HabitatKind::Sandbox if project.is_folder => Err(format!(
            "{name} is a folder, not a repository, so it can't run in a sandbox"
        )),
        HabitatKind::Sandbox => Ok(()),
    }
}

pub fn validate_target_habitat(
    index: &Index,
    kind: HabitatKind,
    target: ThreadTarget,
) -> Result<(), String> {
    match target {
        ThreadTarget::Project(id) => validate_project_id_habitat(index, kind, id),
        ThreadTarget::Space(_) | ThreadTarget::Chat(_) => {
            validate_non_code_target_habitat(index, kind, target)
        }
    }
}

fn validate_non_code_target_habitat(
    index: &Index,
    kind: HabitatKind,
    target: ThreadTarget,
) -> Result<(), String> {
    let name = index.state.target_name(target);
    let name = name.ok_or_else(|| placement::was_removed(target))?;
    validate_non_code_habitat(kind, &name)
}

pub fn validate_non_code_habitat(kind: HabitatKind, name: &str) -> Result<(), String> {
    match kind {
        HabitatKind::Worktree => Ok(()),
        HabitatKind::Unknown => Err(format!("{name} needs a newer meh to start here")),
        HabitatKind::Sandbox => Err(format!("{name} can't run in a sandbox")),
    }
}

pub fn validate_project_id_habitat(
    index: &Index,
    kind: HabitatKind,
    project: ProjectId,
) -> Result<(), String> {
    let its = index.state.projects.get(&project);
    let its = its.ok_or("That project was removed")?;
    validate_project_habitat(kind, its)?;
    if kind == HabitatKind::Sandbox && its.on_github().is_none() {
        let name = &its.name;
        return Err(format!(
            "{name} isn't on GitHub, which sandboxes require. Switch it to a worktree in project settings."
        ));
    }
    Ok(())
}

pub fn validate_device_habitat(
    index: &Index,
    kind: HabitatKind,
    id: DeviceId,
) -> Result<(), String> {
    let device = || index.state.device_name(id);
    match kind {
        HabitatKind::Worktree => return Ok(()),
        HabitatKind::Unknown => return Err(format!("{} has to update first", device())),
        HabitatKind::Sandbox => {}
    }
    let info = index.workers.get(&id);
    match info.and_then(|info| info.habitats.sandboxes.as_ref()) {
        Some(SandboxAvailability::Ready) => Ok(()),
        Some(SandboxAvailability::Unavailable(_)) => {
            Err(format!("{} can't run sandboxes yet", device()))
        }
        Some(SandboxAvailability::Checking) => {
            let device = device();
            Err(format!(
                "{device} is still checking if it can run sandboxes"
            ))
        }
        None => Err(format!("{} has to update to run sandboxes", device())),
    }
}

pub fn validate_agent_habitat(
    state: &State,
    kind: HabitatKind,
    of: Harness,
    account: &Account,
) -> Result<(), String> {
    let is_in_one = kind == HabitatKind::Sandbox;
    match is_in_one && state.ways(of).in_a_sandbox(account) == SandboxAuth::CantRun {
        true => Err(format!(
            "{} can't run in a sandbox with this account yet",
            of.name()
        )),
        false => Ok(()),
    }
}

impl WorkerInfo {
    pub fn is_checking_for_sandboxes(&self) -> bool {
        self.habitats.sandboxes == Some(SandboxAvailability::Checking)
    }

    pub fn is_signed_in_any_habitat(&self, profile: ProfileId) -> bool {
        let inside = &self.habitats.signed_in_for_sandboxes;
        self.agents.profiles.contains(&profile) || inside.contains(&profile)
    }

    pub fn sandbox_unavailable_reason(&self) -> Option<&SandboxUnavailable> {
        match self.habitats.sandboxes.as_ref()? {
            SandboxAvailability::Unavailable(reason) => Some(reason),
            SandboxAvailability::Ready | SandboxAvailability::Checking => None,
        }
    }
}

pub fn is_signed_in_on(
    index: &Index,
    kind: HabitatKind,
    device: DeviceId,
    profile: ProfileId,
) -> bool {
    let its = index.state.profiles.get(&profile);
    let its = its.zip(index.workers.get(&device));
    its.is_some_and(|(its, info)| {
        is_signed_in(
            &index.state,
            info,
            kind,
            (profile, its.harness, &its.account),
        )
    })
}

pub fn is_signed_in(
    state: &State,
    info: &WorkerInfo,
    kind: HabitatKind,
    (id, of, account): (ProfileId, Harness, &Account),
) -> bool {
    let has_its_own = kind == HabitatKind::Sandbox
        && state.ways(of).in_a_sandbox(account) == SandboxAuth::SignsInApart;
    match has_its_own {
        true => info.habitats.signed_in_for_sandboxes.contains(&id),
        false => info.agents.profiles.contains(&id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile},
    };

    #[test]
    fn a_sign_in_is_for_what_lacks_one() {
        let (device, profile) = (DeviceId::made_at(1), ProfileId::made_at(1));
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let claude = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        let mut index = Index::default();
        index.state.profiles.insert(profile, claude);
        index.workers.insert(device, WorkerInfo::default());
        let lacks = |index: &Index| index.missing_sign_in_habitat(device, profile);
        let info = |index: &mut Index, change: fn(&mut WorkerInfo, ProfileId)| {
            change(index.workers.get_mut(&device).unwrap(), profile);
        };
        index.state.habitat = HabitatKind::Sandbox;
        assert_eq!(lacks(&index), HabitatKind::Worktree, "it can't run one");
        info(&mut index, |its, _| {
            its.habitats.sandboxes = Some(SandboxAvailability::Checking);
        });
        assert_eq!(
            lacks(&index),
            HabitatKind::Sandbox,
            "it may once it has checked"
        );
        info(&mut index, |its, _| {
            its.habitats.sandboxes = Some(SandboxAvailability::Ready)
        });
        assert_eq!(lacks(&index), HabitatKind::Sandbox);
        index.state.habitat = HabitatKind::Worktree;
        assert_eq!(lacks(&index), HabitatKind::Worktree);
        info(&mut index, |its, id| {
            its.agents.profiles.insert(id);
        });
        assert_eq!(lacks(&index), HabitatKind::Worktree, "nothing uses one");
        index.state.habitat = HabitatKind::Sandbox;
        assert_eq!(lacks(&index), HabitatKind::Sandbox);
        info(&mut index, |its, id| {
            its.habitats.signed_in_for_sandboxes.insert(id);
        });
        assert_eq!(lacks(&index), HabitatKind::Worktree);
    }

    #[test]
    fn a_worktree_picked_for_the_project_or_the_device_wins() {
        let (project, device) = (ProjectId::made_at(1), DeviceId::made_at(1));
        let (worktree, sandbox) = (HabitatKind::Worktree, HabitatKind::Sandbox);
        for (everywhere, of_project, of_device, lives_in, uses_them) in [
            (worktree, None, None, worktree, false),
            (sandbox, None, None, sandbox, true),
            (sandbox, None, Some(worktree), worktree, false),
            (worktree, None, Some(sandbox), sandbox, true),
            (worktree, Some(sandbox), None, sandbox, true),
            (worktree, Some(sandbox), Some(worktree), worktree, false),
            (worktree, Some(worktree), Some(sandbox), worktree, true),
            (worktree, Some(sandbox), Some(sandbox), sandbox, true),
        ] {
            let mut state = State {
                habitat: everywhere,
                ..State::default()
            };
            let its = Project {
                habitat: of_project,
                ..Project::default()
            };
            state.projects.insert(project, its);
            let key = DeviceKey::generate().public();
            let its = Device {
                habitat: of_device,
                ..Device::new("mac".into(), DeviceKind::Computer, key)
            };
            state.devices.insert(device, its);
            let case = (everywhere, of_project, of_device);
            assert_eq!(
                state.effective_habitat(project, device),
                lives_in,
                "{case:?}"
            );
            assert_eq!(state.uses_sandboxes_on(device), uses_them, "{case:?}");
            let shown = HabitatRequirement::AtLeast(sandbox);
            assert_eq!(
                shown.resolve_for(&state, project, device),
                sandbox,
                "{case:?}"
            );
        }
    }

    #[test]
    fn a_folder_project_stays_out_of_sandboxes() {
        let project = ProjectId::made_at(1);
        let mut index = Index::default();
        index.state.habitat = HabitatKind::Sandbox;
        index.state.projects.insert(
            project,
            Project {
                name: "code".into(),
                is_folder: true,
                ..Project::default()
            },
        );
        let device = DeviceId::made_at(1);
        assert_eq!(
            index.state.effective_habitat(project, device),
            HabitatKind::Worktree
        );
        assert!(validate_project_id_habitat(&index, HabitatKind::Worktree, project).is_ok());
        assert!(
            validate_project_id_habitat(&index, HabitatKind::Sandbox, project)
                .unwrap_err()
                .contains("is a folder")
        );
        let its = index.state.projects.get_mut(&project).unwrap();
        its.is_folder = false;
        assert!(validate_project_id_habitat(&index, HabitatKind::Sandbox, project).is_err());
        let could = validate_project_habitat(HabitatKind::Sandbox, &index.state.projects[&project]);
        assert!(could.is_ok(), "only its checkout knows for sure");
    }
}
