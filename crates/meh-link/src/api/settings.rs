use super::{endpoint::endpoint, extensions::RunsOn};
use crate::{
    habitat::HabitatKind,
    load::MOST_TURNS,
    place,
    seen::on_one_line,
    shared::{
        Diagnostics, For, State, Whose, Within,
        advanced::Limit,
        setting::{CantSet, Setting, has_room, named, put_in, there},
        shares,
    },
};
use meh_proto::{
    extension::{self, fits},
    id::{ConnectorId, DeviceId, KeyId, ProfileId, ProjectId},
    profile::Harness,
    skills::{Picked, repository_of},
    words,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

const MOST_TAGS: usize = 20;
const MOST_CHANGES: usize = 50;
const MOST_PICKED: usize = 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeSettings {
    pub changes: Vec<Change>,
}

endpoint!(ChangeSettings: POST "/v2/settings" (), Admin => () {
    const MOST: usize = 64 * 1024;
});

impl ChangeSettings {
    pub fn check(&self) -> Result<(), CantSet> {
        if (1..=MOST_CHANGES).contains(&self.changes.len()) {
            return Ok(());
        }
        let why = format!("Send 1 to {MOST_CHANGES} changes at once.");
        Err(CantSet::because(why))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Named {
    Device(DeviceId),
    Project(ProjectId),
    Profile(ProfileId),
    Connector(ConnectorId),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grouped {
    Device(DeviceId),
    Project(ProjectId),
    Profile(ProfileId),
    Connector(ConnectorId),
    Skills(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Change {
    Name {
        of: Named,
        name: String,
    },
    Group {
        of: Grouped,
        group: Option<String>,
    },
    UsedIn {
        whose: Whose,
        within: Within,
        on: bool,
    },
    DeviceTag {
        device: DeviceId,
        tag: String,
        on: bool,
    },
    DeviceThreads {
        device: DeviceId,
        on: bool,
    },
    DeviceTurns {
        device: DeviceId,
        most: Option<u32>,
    },
    SetUpWorktrees {
        project: ProjectId,
        part: SetupPart,
    },
    ProjectChoice {
        project: ProjectId,
        by: String,
        choice: Option<Value>,
    },
    RemoveExtension {
        extension: String,
    },
    TurnExtension {
        extension: String,
        on: bool,
    },
    ExtensionRunsOn {
        extension: String,
        runs_on: RunsOn,
    },
    ExtensionDevice {
        extension: String,
        device: DeviceId,
        on: bool,
        from: RunsOn,
        others: BTreeSet<DeviceId>,
    },
    ExtensionOnlyThese {
        extension: String,
        from: RunsOn,
        these: BTreeSet<DeviceId>,
    },
    AddSkills {
        repository: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    Skills {
        repository: String,
        pick: Pick,
    },
    RemoveSkills {
        repository: String,
    },
    Reports {
        to: ReportTo,
    },
    FullReports {
        on: bool,
    },
    AutomaticUpdates {
        on: bool,
    },
    PushRelay {
        on: bool,
    },
    Advanced {
        limit: Limit,
    },
    Habitat {
        habitat: HabitatKind,
    },
    ProjectHabitat {
        project: ProjectId,
        habitat: Option<HabitatKind>,
    },
    DeviceHabitat {
        device: DeviceId,
        habitat: Option<HabitatKind>,
    },
    KeyAgent {
        key: KeyId,
        agent: Harness,
        profile: ProfileId,
        on: bool,
    },
    KeyModels {
        key: KeyId,
        models: BTreeSet<String>,
        on: bool,
    },
    #[serde(
        rename = "project_setup",
        alias = "pick_skills",
        alias = "diagnostics",
        alias = "connector_for"
    )]
    FromAnOlderApp {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupPart {
    Script(Option<String>),
    Cleanup(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    All,
    Nothing,
    Also(String),
    Without {
        skill: String,
        all: BTreeSet<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTo {
    Nobody,
    Meh,
    Own(String),
}

fn known_one(habitat: HabitatKind) -> Result<HabitatKind, CantSet> {
    match habitat {
        HabitatKind::Unknown => Err(CantSet::because("this gateway has to update first")),
        habitat => Ok(habitat),
    }
}

fn not_for_chats(state: &State, project: ProjectId) -> Result<(), CantSet> {
    match state.is_for_chats(project) {
        true => Err(CantSet::is_for_chats()),
        false => Ok(()),
    }
}

fn not_a_folder(state: &State, project: ProjectId) -> Result<(), CantSet> {
    match state.is_folder(project) {
        true => Err(CantSet::because(
            "that project is a folder without worktrees",
        )),
        false => Ok(()),
    }
}

fn group_in(state: &State, typed: Option<&String>) -> Result<Option<String>, CantSet> {
    let Some(typed) = typed else {
        return Ok(None);
    };
    if place::groups(state).contains(typed) {
        return Ok(Some(typed.clone()));
    }
    let group = place::group(state, typed).map_err(CantSet::Refused)?;
    Ok(Some(group))
}

pub(super) fn found_for(state: &State, asked: &For) -> Result<For, CantSet> {
    if let For::Project(project) = asked {
        not_for_chats(state, *project)?;
        let is_there = state.projects.contains_key(project);
        return is_there
            .then(|| asked.clone())
            .ok_or(CantSet::Gone("project"));
    }
    Ok(For::in_group(group_in(state, asked.group())?))
}

fn turn_in(state: &mut State, whose: Whose, within: Within, on: bool) -> Result<(), CantSet> {
    let what = match whose {
        Whose::Connector(_) => "connector",
        Whose::Extension(_) => "extension with tools",
    };
    let mut used_in = state.used_in(whose).ok_or(CantSet::Gone(what))?.clone();
    if let Within::Project(project) = within {
        not_for_chats(state, project)?;
        let its = there(&mut state.projects, &project, "project")?;
        if on && !shares(&its.group, &used_in.group) {
            let group = used_in.group.unwrap_or_default();
            return Err(CantSet::Refused(format!("{} isn't in {group}", its.name)));
        }
    }
    used_in.turn(within, on);
    state.use_in(whose, used_in)
}

impl Pick {
    fn change(&self, picked: &mut Picked) -> Result<(), CantSet> {
        match (self, &mut *picked) {
            (Self::All, _) => *picked = Picked::All,
            (Self::Nothing, _) => *picked = Picked::default(),
            (Self::Also(_), Picked::All) => {}
            (Self::Also(skill), Picked::Only(some)) => {
                if !some.contains(skill) && some.len() >= MOST_PICKED {
                    let why = format!("You can pick {MOST_PICKED} skills of a repository at most.");
                    return Err(CantSet::Refused(why));
                }
                some.insert(skill.clone());
            }
            (Self::Without { skill, all }, Picked::All) => {
                let rest = all.iter().filter(|its| *its != skill);
                *picked = Picked::Only(rest.take(MOST_PICKED).cloned().collect());
            }
            (Self::Without { skill, .. }, Picked::Only(some)) => drop(some.remove(skill)),
        }
        Ok(())
    }
}

impl ReportTo {
    fn change(&self, now: &mut Diagnostics) -> Result<(), CantSet> {
        now.share = Some(*self != Self::Nobody);
        match self {
            Self::Nobody => {}
            Self::Meh => (now.dsn, now.full) = (None, false),
            Self::Own(dsn) if meh_telemetry::is_dsn(dsn) => now.dsn = Some(dsn.clone()),
            Self::Own(_) => return Err(CantSet::because("that isn't a DSN")),
        }
        Ok(())
    }
}

impl Setting for Change {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        match self {
            Self::Name { of, name } => of.rename(state, named(name)?)?,
            Self::Group { of, group } => {
                let group = group_in(state, group.as_ref())?;
                of.put_in(state, group)?;
            }
            Self::UsedIn { whose, within, on } => turn_in(state, *whose, *within, *on)?,
            Self::DeviceTag { device, tag, on } => {
                let tags = &mut there(&mut state.devices, device, "device")?.tags;
                if !on {
                    tags.remove(tag);
                    return Ok(());
                }
                tags.insert(place::tag(tag).map_err(CantSet::Refused)?);
                if tags.len() > MOST_TAGS {
                    let why = format!("A device can have {MOST_TAGS} tags at most.");
                    return Err(CantSet::Refused(why));
                }
            }
            Self::DeviceThreads { device, on } => {
                there(&mut state.devices, device, "device")?.no_threads = !on;
            }
            Self::DeviceTurns { device, most } => {
                if most.is_some_and(|most| !(1..=MOST_TURNS).contains(&most)) {
                    let why = format!("A device can run 1 to {MOST_TURNS} agents at once.");
                    return Err(CantSet::Refused(why));
                }
                there(&mut state.devices, device, "device")?.most_turns = *most;
            }
            Self::SetUpWorktrees { project, part } => {
                not_for_chats(state, *project)?;
                not_a_folder(state, *project)?;
                let setup = &mut there(&mut state.projects, project, "project")?.setup;
                match part.clone() {
                    SetupPart::Script(script) => setup.script = script,
                    SetupPart::Cleanup(cleanup) => setup.cleanup = cleanup,
                }
            }
            Self::ProjectChoice {
                project,
                by,
                choice,
            } => {
                let choices = &mut there(&mut state.projects, project, "project")?.choices;
                let Some(choice) = choice.as_ref().filter(|it| !it.is_null()) else {
                    choices.remove(by);
                    return Ok(());
                };
                if !fits(choice) || !extension::has_room(choices, by) {
                    let why = "that's more than an extension can keep for a project";
                    return Err(CantSet::because(why));
                }
                choices.insert(by.clone(), choice.clone());
            }
            Self::RemoveExtension { extension } => {
                if !extension::is_own(extension) {
                    let why = "that one comes with meh. Turn it off instead";
                    return Err(CantSet::because(why));
                }
                state.remove_extension(extension, now_ms);
            }
            Self::TurnExtension {
                extension,
                on: true,
            } => {
                state.turn_extension_on(extension, now_ms);
            }
            Self::TurnExtension {
                extension,
                on: false,
            } => {
                if !state.extensions_off.contains(extension) {
                    has_room(state.extensions_off.len(), "extensions")?;
                    state.extensions_off.insert(extension.clone());
                }
            }
            Self::ExtensionRunsOn { extension, runs_on } => {
                runs_on.clone().choose(state, extension)?;
            }
            Self::ExtensionDevice {
                extension,
                device,
                on,
                from,
                others,
            } => {
                there(&mut state.devices, device, "device")?;
                let only = state.runs_on(extension).clone().only(from, others)?;
                only.ticked(*device, *on).choose(state, extension)?;
            }
            Self::ExtensionOnlyThese {
                extension,
                from,
                these,
            } => {
                let only = state.runs_on(extension).clone().only(from, these)?;
                only.choose(state, extension)?;
            }
            Self::AddSkills { repository, group } => {
                if state.skills.contains_key(repository) {
                    return Ok(());
                }
                if repository_of(repository).as_ref() != Some(repository) {
                    let why = "that isn't a repository on GitHub, such as acme/skills";
                    return Err(CantSet::because(why));
                }
                has_room(state.skills.len(), "repositories with skills")?;
                let group = group_in(state, group.as_ref())?;
                state.skills.entry(repository.clone()).or_default().group = group;
            }
            Self::Skills { repository, pick } => {
                let skills = there(&mut state.skills, repository, "repository of skills")?;
                pick.change(&mut skills.picked)?;
            }
            Self::RemoveSkills { repository } => {
                state.skills.remove(repository);
            }
            Self::KeyAgent {
                key,
                agent,
                profile,
                on,
            } => state.turn_agent(*key, *agent, *profile, *on)?,
            Self::KeyModels { key, models, on } => state.turn_models(*key, models, *on)?,
            Self::Reports { to } => to.change(&mut state.diagnostics)?,
            Self::FullReports { on } => {
                if *on && state.diagnostics.dsn.is_none() {
                    let why = "full details only go to a Sentry of your own";
                    return Err(CantSet::because(why));
                }
                state.diagnostics.full = *on;
            }
            Self::FromAnOlderApp {} => {
                let why = "an older app asked for that. Update it, then change it again";
                return Err(CantSet::because(why));
            }
            Self::AutomaticUpdates { on } => state.no_updates = !on,
            Self::PushRelay { on } => state.no_push_relay = !on,
            Self::Advanced { limit } => {
                state.advanced.set(*limit).map_err(CantSet::Refused)?;
            }
            Self::Habitat { habitat } => state.habitat = known_one(*habitat)?,
            Self::ProjectHabitat { project, habitat } => {
                not_for_chats(state, *project)?;
                not_a_folder(state, *project)?;
                let habitat = habitat.map(known_one).transpose()?;
                there(&mut state.projects, project, "project")?.habitat = habitat;
            }
            Self::DeviceHabitat { device, habitat } => {
                let habitat = habitat.map(known_one).transpose()?;
                there(&mut state.devices, device, "device")?.habitat = habitat;
            }
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        match self {
            Self::Name { of, name } => {
                format!("renamed {} to {}", of.named(state), on_one_line(name))
            }
            Self::Group { of, group } => put_in(&of.named(state), group.as_deref()),
            Self::UsedIn { whose, within, on } => {
                let whose = match whose {
                    Whose::Connector(id) => format!("the connector {}", state.connector_name(*id)),
                    Whose::Extension(id) => format!("the tools of {id}"),
                };
                let within = match within {
                    Within::Chats => "chats".to_owned(),
                    Within::Projects => "all projects".to_owned(),
                    Within::Project(id) => format!("the project {}", state.project_name(*id)),
                };
                let did = if *on { "on" } else { "off" };
                format!("turned {whose} {did} in {within}")
            }
            Self::DeviceTag { device, tag, on } => {
                let device = state.device_name(*device);
                match on {
                    true => format!("tagged {device} with {tag}"),
                    false => format!("took the tag {tag} off {device}"),
                }
            }
            Self::DeviceThreads { device, on } => {
                let device = state.device_name(*device);
                match on {
                    true => format!("let threads run on {device}"),
                    false => format!("stopped threads from running on {device}"),
                }
            }
            Self::DeviceTurns { device, most } => {
                let most = most.map_or_else(|| "an automatic number of".into(), |n| n.to_string());
                let device = state.device_name(*device);
                format!("let {device} run {most} agents at once")
            }
            Self::SetUpWorktrees { project, part } => {
                let project = state.project_name(*project);
                match part {
                    SetupPart::Script(_) => format!("changed the setup script of {project}"),
                    SetupPart::Cleanup(_) => format!("changed the cleanup script of {project}"),
                }
            }
            Self::ProjectChoice {
                project,
                by,
                choice,
            } => {
                let did = if choice.is_some() { "chose" } else { "forgot" };
                let (by, project) = (extension::name_of(by), state.project_name(*project));
                format!("{did} what the extension {by} shows for {project}")
            }
            Self::RemoveExtension { extension } => {
                format!("removed the extension {}", extension::name_of(extension))
            }
            Self::TurnExtension { extension, on } => {
                let did = if *on { "on" } else { "off" };
                format!(
                    "turned the extension {} {did}",
                    extension::name_of(extension)
                )
            }
            Self::ExtensionRunsOn { extension, runs_on } => {
                let extension = extension::name_of(extension);
                format!(
                    "let the extension {extension} run on {}",
                    runs_on.describe(state)
                )
            }
            Self::ExtensionOnlyThese {
                extension, these, ..
            } => {
                let extension = extension::name_of(extension);
                let devices = these.clone();
                format!(
                    "let the extension {extension} run on {}",
                    RunsOn::Only { devices }.describe(state)
                )
            }
            Self::ExtensionDevice {
                extension,
                device,
                on,
                ..
            } => {
                let extension = extension::name_of(extension);
                let device = state.device_name(*device);
                match on {
                    true => format!("let the extension {extension} run on {device}"),
                    false => format!("took the extension {extension} off {device}"),
                }
            }
            Self::AddSkills { repository, .. } => format!("added the skills of {repository}"),
            Self::Skills { repository, pick } => match pick {
                Pick::All => format!("turned all skills of {repository} on"),
                Pick::Nothing => format!("turned all skills of {repository} off"),
                Pick::Also(skill) => format!("turned the skill {skill} of {repository} on"),
                Pick::Without { skill, .. } => {
                    format!("turned the skill {skill} of {repository} off")
                }
            },
            Self::RemoveSkills { repository } => format!("removed the skills of {repository}"),
            Self::KeyAgent { key, agent, on, .. } => {
                let (agent, key) = (agent.name(), state.key_name(*key));
                match on {
                    true => format!("let {agent} use {key}"),
                    false => format!("stopped {agent} from using {key}"),
                }
            }
            Self::KeyModels { key, models, on } => {
                let (did, key) = (if *on { "on" } else { "off" }, state.key_name(*key));
                let models = words::count(models.len() as u64, "model");
                format!("turned {models} of {key} {did}")
            }
            Self::Reports { to } => match to {
                ReportTo::Nobody => "turned diagnostics off".to_owned(),
                ReportTo::Meh => "sent diagnostics to meh's Sentry".to_owned(),
                ReportTo::Own(_) => "sent diagnostics to your own Sentry".to_owned(),
            },
            Self::FullReports { on } => {
                let did = if *on { "added" } else { "left out" };
                format!("{did} full details in diagnostics")
            }
            Self::FromAnOlderApp {} => "asked for what this meh changes another way".to_owned(),
            Self::AutomaticUpdates { on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned automatic updates {did}")
            }
            Self::PushRelay { on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned push relay {did}")
            }
            Self::Advanced { limit } => limit.describe(),
            Self::Habitat { habitat } => match habitat {
                HabitatKind::Sandbox => "had new threads run in a sandbox".to_owned(),
                _ => "had new threads run in a worktree".to_owned(),
            },
            Self::ProjectHabitat { project, habitat } => {
                let project = state.project_name(*project);
                match habitat {
                    None => format!("had {project} run threads as other projects do"),
                    Some(HabitatKind::Sandbox) => {
                        format!("had new threads of {project} run in a sandbox")
                    }
                    Some(_) => format!("had new threads of {project} run in a worktree"),
                }
            }
            Self::DeviceHabitat { device, habitat } => {
                let device = state.device_name(*device);
                match habitat {
                    None => format!("had {device} run threads as other devices do"),
                    Some(HabitatKind::Sandbox) => {
                        format!("had new threads on {device} run in a sandbox")
                    }
                    Some(_) => format!("had new threads on {device} run in a worktree"),
                }
            }
        }
    }
}

impl Named {
    fn named(self, state: &State) -> String {
        match self {
            Self::Device(id) => state.device_name(id),
            Self::Project(id) => format!("project {}", state.project_name(id)),
            Self::Profile(id) => format!("profile {}", state.profile_name(id)),
            Self::Connector(id) => format!("the connector {}", state.connector_name(id)),
        }
    }

    fn rename(self, state: &mut State, name: String) -> Result<(), CantSet> {
        let its = match self {
            Self::Device(id) => &mut there(&mut state.devices, &id, "device")?.name,
            Self::Project(id) => {
                not_for_chats(state, id)?;
                &mut there(&mut state.projects, &id, "project")?.name
            }
            Self::Profile(id) => {
                return state.set_on_all_with_its_key(id, |its| its.name.clone_from(&name));
            }
            Self::Connector(id) => {
                let used_in = there(&mut state.connectors, &id, "connector")?
                    .used_in
                    .clone();
                state.may_be_called(id, &name, &used_in)?;
                &mut there(&mut state.connectors, &id, "connector")?.name
            }
        };
        *its = name;
        Ok(())
    }
}

impl Grouped {
    fn named(&self, state: &State) -> String {
        match self {
            Self::Device(id) => state.device_name(*id),
            Self::Project(id) => format!("the project {}", state.project_name(*id)),
            Self::Profile(id) => format!("the profile {}", state.profile_name(*id)),
            Self::Connector(id) => format!("the connector {}", state.connector_name(*id)),
            Self::Skills(repository) => format!("the skills of {repository}"),
        }
    }

    fn put_in(&self, state: &mut State, group: Option<String>) -> Result<(), CantSet> {
        let its = match self {
            Self::Device(id) => &mut there(&mut state.devices, id, "device")?.group,
            Self::Project(id) => {
                not_for_chats(state, *id)?;
                &mut there(&mut state.projects, id, "project")?.group
            }
            Self::Profile(id) => {
                return state.set_on_all_with_its_key(*id, |its| its.group.clone_from(&group));
            }
            Self::Connector(id) => {
                let its = there(&mut state.connectors, id, "connector")?;
                let mut used_in = its.used_in.clone();
                used_in.group = group;
                return state.use_in((*id).into(), used_in);
            }
            Self::Skills(repository) => {
                &mut there(&mut state.skills, repository, "repository of skills")?.group
            }
        };
        *its = group;
        Ok(())
    }
}
