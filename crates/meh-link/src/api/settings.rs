use super::{endpoint::endpoint, extensions::RunsOn};
use crate::{
    habitat::HabitatKind,
    load::MOST_TURNS,
    place,
    seen::on_one_line,
    shared::{
        Diagnostics, For, Setup, State,
        advanced::Limit,
        setting::{CantSet, Setting, has_room, named, put_in, there},
    },
};
use meh_proto::{
    extension::{self, fits},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId},
    skills::{Picked, repository_of},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

const MOST_TAGS: usize = 20;
const MOST_CHANGES: usize = 50;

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
    ConnectorFor {
        connector: ConnectorId,
        is_for: For,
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
    ProjectSetup {
        project: ProjectId,
        setup: Setup,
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
    PickSkills {
        repository: String,
        picked: Picked,
    },
    RemoveSkills {
        repository: String,
    },
    Diagnostics {
        diagnostics: Diagnostics,
    },
    AutomaticUpdates {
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

fn put_connector(state: &mut State, connector: ConnectorId, asked: &For) -> Result<(), CantSet> {
    let is_for = found_for(state, asked)?;
    let name = there(&mut state.connectors, &connector, "connector")?
        .name
        .clone();
    state.may_be_called(connector, &name, &is_for)?;
    there(&mut state.connectors, &connector, "connector")?.is_for = is_for;
    Ok(())
}

impl Setting for Change {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        match self {
            Self::Name { of, name } => of.rename(state, named(name)?)?,
            Self::Group { of, group } => {
                let group = group_in(state, group.as_ref())?;
                of.put_in(state, group)?;
            }
            Self::ConnectorFor { connector, is_for } => put_connector(state, *connector, is_for)?,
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
            Self::ProjectSetup { project, setup } => {
                not_for_chats(state, *project)?;
                not_a_folder(state, *project)?;
                there(&mut state.projects, project, "project")?.setup = setup.clone();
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
            Self::PickSkills { repository, picked } => {
                if !state.skills.contains_key(repository) {
                    if repository_of(repository).as_ref() != Some(repository) {
                        let why = "that isn't a repository on GitHub, such as acme/skills";
                        return Err(CantSet::because(why));
                    }
                    has_room(state.skills.len(), "repositories with skills")?;
                }
                let skills = state.skills.entry(repository.clone()).or_default();
                skills.picked = picked.clone();
            }
            Self::RemoveSkills { repository } => {
                state.skills.remove(repository);
            }
            Self::Diagnostics { diagnostics } => state.diagnostics = diagnostics.clone(),
            Self::AutomaticUpdates { on } => state.no_updates = !on,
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
        }
        Ok(())
    }

    fn describe(&self, state: &State) -> String {
        match self {
            Self::Name { of, name } => {
                format!("renamed {} to {}", of.named(state), on_one_line(name))
            }
            Self::Group { of, group } => put_in(&of.named(state), group.as_deref()),
            Self::ConnectorFor { connector, is_for } => {
                let whose = match is_for {
                    For::Every => "every project".to_owned(),
                    For::Group(group) => format!("the group {group}"),
                    For::Project(project) => {
                        format!("the project {}", state.project_name(*project))
                    }
                };
                let name = state.connector_name(*connector);
                format!("made the connector {name} for {whose}")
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
            Self::ProjectSetup { project, .. } => {
                let project = state.project_name(*project);
                format!("changed how worktrees of {project} are set up")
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
            Self::PickSkills { repository, .. } => match state.skills.contains_key(repository) {
                true => format!("chose skills from {repository}"),
                false => format!("added the skills of {repository}"),
            },
            Self::RemoveSkills { repository } => format!("removed the skills of {repository}"),
            Self::Diagnostics { diagnostics } => {
                let to = match (diagnostics.is_on(), &diagnostics.dsn) {
                    (false, _) => return "turned diagnostics off".to_owned(),
                    (true, None) => "meh's Sentry",
                    (true, Some(_)) => "your own Sentry",
                };
                let full = if diagnostics.is_full() {
                    ", with full details"
                } else {
                    ""
                };
                format!("sent diagnostics to {to}{full}")
            }
            Self::AutomaticUpdates { on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned automatic updates {did}")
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
            Self::Profile(id) => &mut there(&mut state.profiles, &id, "profile")?.name,
            Self::Connector(id) => {
                let is_for = there(&mut state.connectors, &id, "connector")?
                    .is_for
                    .clone();
                state.may_be_called(id, &name, &is_for)?;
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
            Self::Profile(id) => &mut there(&mut state.profiles, id, "profile")?.group,
            Self::Connector(id) => return put_connector(state, *id, &For::in_group(group)),
            Self::Skills(repository) => {
                &mut there(&mut state.skills, repository, "repository of skills")?.group
            }
        };
        *its = group;
        Ok(())
    }
}
