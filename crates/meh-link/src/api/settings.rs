use super::{
    endpoint::endpoint,
    extensions::{DeviceScope, EVERY_DEVICE},
};
use crate::{
    habitat::HabitatKind,
    placement,
    shared::{
        ProjectIconOverride, ProjectScope, SignInUse, State, Telemetry, ToolOwner,
        limits::{Expiry, LimitChange},
        project_scope::group_named,
        setting::{CantSet, Setting, has_room, named, put_in, there},
    },
    system_load::MOST_TURNS,
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::{self, ExtensionMetadata, InstalledExtension, Needs, fits_a_project},
    formatting,
    id::{ChatId, ConnectorId, DeviceId, KeyId, ProfileId, ProjectId},
    profile::Harness,
    skills::repository_of,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetWord {
    pub word: String,
    pub on: bool,
}

endpoint!(SetWord: PUT "/v2/words" (), Manage => ());

impl SetWord {
    fn change(&self) -> Change {
        Change::Word {
            word: self.word.clone(),
            on: self.on,
        }
    }
}

impl Setting for SetWord {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        self.change().apply(state, now_ms)
    }

    fn describe(&self, state: &State) -> String {
        self.change().describe(state)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetHeardAs {
    pub word: String,
    pub heard: String,
    pub on: bool,
}

endpoint!(SetHeardAs: PUT "/v2/words/heard-as" (), Manage => ());

impl SetHeardAs {
    fn change(&self) -> Change {
        Change::HeardAs {
            word: self.word.clone(),
            heard: self.heard.clone(),
            on: self.on,
        }
    }
}

impl Setting for SetHeardAs {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        self.change().apply(state, now_ms)
    }

    fn describe(&self, state: &State) -> String {
        self.change().describe(state)
    }
}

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
    Skills(String),
    #[serde(rename = "connector")]
    FromAnOlderApp(ConnectorId),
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
    UseIn {
        whose: ToolOwner,
        from: ProjectScope,
        used_in: ProjectScope,
    },
    UseInProject {
        whose: ToolOwner,
        project: ProjectId,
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
    ChatChoice {
        chat: ChatId,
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
    RunExtensionOn {
        extension: String,
        from: DeviceScope,
        runs_on: DeviceScope,
    },
    WantAgent {
        extension: String,
    },
    AddSkills {
        repository: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    ConfirmSkills {
        repository: String,
    },
    RemoveSkills {
        repository: String,
    },
    Word {
        word: String,
        on: bool,
    },
    HeardAs {
        word: String,
        heard: String,
        on: bool,
    },
    Telemetry {
        level: Telemetry,
    },
    AutomaticUpdates {
        on: bool,
    },
    PushRelay {
        on: bool,
    },
    Advanced {
        limit: LimitChange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Expiry>,
    },
    Habitat {
        habitat: HabitatKind,
    },
    ProjectHabitat {
        project: ProjectId,
        habitat: Option<HabitatKind>,
    },
    ProjectIcon {
        project: ProjectId,
        icon: Option<ProjectIconOverride>,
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
        alias = "reports",
        alias = "full_reports",
        alias = "connector_for",
        alias = "used_in",
        alias = "extension_runs_on",
        alias = "extension_device",
        alias = "extension_only_these"
    )]
    FromAnOlderApp {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupPart {
    Script(Option<String>),
    Cleanup(Option<String>),
}

fn from_an_older_app() -> CantSet {
    CantSet::because("an older app asked for that. Update it, then change it again")
}

fn known_one(habitat: HabitatKind) -> Result<HabitatKind, CantSet> {
    match habitat {
        HabitatKind::Unknown => Err(CantSet::because("this gateway has to update first")),
        habitat => Ok(habitat),
    }
}

pub(super) fn normalize_icon_override(
    raw: &ProjectIconOverride,
) -> Result<Option<ProjectIconOverride>, CantSet> {
    if raw.image.is_some() {
        return Err(CantSet::because("upload project icons directly"));
    }
    let label = match &raw.label {
        Some(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                if !trimmed.chars().all(char::is_alphabetic) {
                    return Err(CantSet::because("icon letters can only contain letters"));
                }
                let upper: String = trimmed.chars().flat_map(char::to_uppercase).collect();
                if upper.chars().count() > 2 {
                    return Err(CantSet::because("icon letters can be at most 2 characters"));
                }
                Some(upper)
            }
        }
        None => None,
    };
    if let Some(tint) = raw.tint
        && tint >= 6
    {
        return Err(CantSet::because("icon colour must be between 0 and 5"));
    }
    let next = ProjectIconOverride {
        label,
        tint: raw.tint,
        image: None,
    };
    Ok((!next.is_empty()).then_some(next))
}

fn not_for_chats(state: &State, project: ProjectId) -> Result<(), CantSet> {
    match state.is_legacy_chat(project) {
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

fn choose(
    choices: &mut ExtensionMetadata,
    by: &str,
    choice: Option<&Value>,
) -> Result<(), CantSet> {
    let Some(choice) = choice.filter(|it| !it.is_null()) else {
        choices.remove(by);
        return Ok(());
    };
    fits_a_project(choice).map_err(CantSet::because)?;
    if !extension::has_room(choices, by) {
        let why = "too many extensions keep something for this project";
        return Err(CantSet::because(why));
    }
    choices.insert(by.to_owned(), choice.clone());
    Ok(())
}

fn group_in(state: &State, typed: Option<&String>) -> Result<Option<String>, CantSet> {
    typed.map(|typed| group_named(state, typed)).transpose()
}

fn used_in_now(state: &State, whose: ToolOwner) -> Result<&ProjectScope, CantSet> {
    let what = match whose {
        ToolOwner::Connector(_) => "connector",
        ToolOwner::Extension(_) => "extension",
    };
    state.used_in(whose).ok_or(CantSet::Gone(what))
}

fn use_in(
    state: &mut State,
    whose: ToolOwner,
    from: &ProjectScope,
    used_in: &ProjectScope,
) -> Result<(), CantSet> {
    let now = used_in_now(state, whose)?;
    let found = used_in.clone().found_in(state, Some(now));
    if found.as_ref().is_ok_and(|its| its == now) {
        return Ok(());
    }
    if now != from {
        return Err(CantSet::because("where it's used was just changed"));
    }
    state.use_in(whose, found?)
}

fn use_in_project(
    state: &mut State,
    whose: ToolOwner,
    project: ProjectId,
    on: bool,
) -> Result<(), CantSet> {
    let mut used_in = used_in_now(state, whose)?.clone();
    not_for_chats(state, project)?;
    let its = there(&mut state.projects, &project, "project")?;
    used_in.turn_project(project, its, on);
    state.use_in(whose, used_in)
}

impl Setting for Change {
    fn apply(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
        match self {
            Self::Name { of, name } => of.rename(state, named(name)?)?,
            Self::Group { of, group } => {
                let group = group_in(state, group.as_ref())?;
                of.put_in(state, group)?;
            }
            Self::UseIn {
                whose,
                from,
                used_in,
            } => use_in(state, *whose, from, used_in)?,
            Self::UseInProject { whose, project, on } => {
                use_in_project(state, *whose, *project, *on)?;
            }
            Self::DeviceTag { device, tag, on } => {
                let tags = &mut there(&mut state.devices, device, "device")?.tags;
                if !on {
                    tags.remove(tag);
                    return Ok(());
                }
                tags.insert(placement::tag(tag).map_err(CantSet::Refused)?);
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
                let choices = match state.is_legacy_chat(*project) {
                    true => {
                        let chat = ChatId::from_project(*project);
                        &mut there(&mut state.chats, &chat, "chat")?.choices
                    }
                    false => &mut there(&mut state.projects, project, "project")?.choices,
                };
                choose(choices, by, choice.as_ref())?;
            }
            Self::ChatChoice { chat, by, choice } => {
                let choices = &mut there(&mut state.chats, chat, "chat")?.choices;
                choose(choices, by, choice.as_ref())?;
            }
            Self::RemoveExtension { extension } => {
                state.remove_extension(extension, now_ms)?;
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
                state.turn_extension_off(extension, now_ms)?;
            }
            Self::RunExtensionOn {
                extension,
                from,
                runs_on,
            } => runs_on.clone().choose(state, extension, from)?,
            Self::WantAgent { extension } => {
                let kept = state.extensions.get(extension);
                let is_one =
                    kept.is_some_and(InstalledExtension::is_an_agent) && state.has_on(extension);
                if !is_one {
                    return Err(CantSet::Gone("agent"));
                }
                state.agents_wanted.insert(extension.clone());
            }
            Self::AddSkills { repository, group } => {
                if state.skills.contains_key(repository) {
                    state.allows_sign_in(repository, SignInUse::Always);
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
            Self::ConfirmSkills { repository } => {
                if !state.skills.contains_key(repository) {
                    return Err(CantSet::Gone("repository"));
                }
                state.allows_sign_in(repository, SignInUse::Always);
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
            Self::Word { word, on: true } => state.add_word(word)?,
            Self::Word { word, on: false } => {
                state.words.remove(word);
            }
            Self::HeardAs {
                word,
                heard,
                on: true,
            } => state.hear_as(word, heard)?,
            Self::HeardAs {
                word,
                heard,
                on: false,
            } => state.no_longer_hear_as(word, heard),
            Self::Telemetry { level } => {
                state.no_basic_telemetry = *level == Telemetry::Off;
                state.diagnostics.share = Some(*level == Telemetry::Diagnostics);
            }
            Self::FromAnOlderApp {} => {
                return Err(from_an_older_app());
            }
            Self::AutomaticUpdates { on } => state.no_updates = !on,
            Self::PushRelay { on } => state.no_push_relay = !on,
            Self::Advanced { limit, from } => {
                let mut wanted = state.advanced;
                wanted.set(*limit).map_err(CantSet::Refused)?;
                let now = state.advanced.expiry();
                let is_as_seen = from.is_none_or(|from| from == now);
                if wanted != state.advanced && !is_as_seen {
                    let why = "when threads expire or are deleted was just changed";
                    return Err(CantSet::because(why));
                }
                state.advanced = wanted;
            }
            Self::Habitat { habitat } => state.habitat = known_one(*habitat)?,
            Self::ProjectHabitat { project, habitat } => {
                not_for_chats(state, *project)?;
                not_a_folder(state, *project)?;
                let habitat = habitat.map(known_one).transpose()?;
                there(&mut state.projects, project, "project")?.habitat = habitat;
            }
            Self::ProjectIcon { project, icon } => {
                not_for_chats(state, *project)?;
                let normalized = icon
                    .as_ref()
                    .map(normalize_icon_override)
                    .transpose()?
                    .flatten();
                there(&mut state.projects, project, "project")?.icon = normalized;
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
            Self::UseIn { whose, used_in, .. } => {
                let whose = tools_of(state, *whose);
                format!(
                    "changed where {whose} can be used: {}",
                    used_in.words(state)
                )
            }
            Self::UseInProject { whose, project, on } => {
                let whose = tools_of(state, *whose);
                let did = if *on { "on" } else { "off" };
                let project = state.project_name(*project);
                format!("turned {whose} {did} in the project {project}")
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
            Self::ChatChoice { chat, by, choice } => {
                let did = if choice.is_some() { "chose" } else { "forgot" };
                let (by, chat) = (extension::name_of(by), state.chat_name(*chat));
                format!("{did} what the extension {by} shows for {chat}")
            }
            Self::RemoveExtension { extension } => {
                format!("removed the extension {}", extension::name_of(extension))
            }
            Self::TurnExtension { extension, on } => {
                let did = if *on { "added" } else { "removed" };
                format!("{did} the extension {}", extension::name_of(extension))
            }
            Self::RunExtensionOn {
                extension, runs_on, ..
            } => {
                let needs = state.about(extension).and_then(|its| its.needs);
                let extension = extension::name_of(extension);
                let every = needs.map_or(EVERY_DEVICE, Needs::every);
                let words = runs_on.words(state, every, needs.map(Needs::tag));
                format!("changed where the extension {extension} runs: {words}")
            }
            Self::WantAgent { extension } => {
                let agent = extension::name_of(extension);
                format!("had the agent {agent} installed")
            }
            Self::AddSkills { repository, .. } | Self::ConfirmSkills { repository, .. } => {
                format!("added the skills of {repository}")
            }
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
                let models = formatting::count(models.len() as u64, "model");
                format!("turned {models} of {key} {did}")
            }
            Self::Word { word, on } => {
                let word = on_one_line(word);
                match on {
                    true => format!("added {word} to the names and words"),
                    false => format!("removed {word} from the names and words"),
                }
            }
            Self::HeardAs { word, heard, on } => {
                let (word, heard) = (on_one_line(word), on_one_line(heard));
                match on {
                    true => format!("had speech to text write {word} instead of {heard}"),
                    false => format!("stopped replacing {heard} with {word}"),
                }
            }
            Self::Telemetry { level } => match level {
                Telemetry::Off => "turned telemetry off".to_owned(),
                Telemetry::Basic => "shared basic telemetry with the meh team".to_owned(),
                Telemetry::Diagnostics => "shared diagnostics with the meh team".to_owned(),
            },
            Self::FromAnOlderApp {} => "asked for what this meh changes another way".to_owned(),
            Self::AutomaticUpdates { on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned automatic updates {did}")
            }
            Self::PushRelay { on } => {
                let did = if *on { "on" } else { "off" };
                format!("turned push relay {did}")
            }
            Self::Advanced { limit, .. } => limit.describe(),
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
            Self::ProjectIcon { project, icon } => {
                let project = state.project_name(*project);
                match icon.as_ref().filter(|it| !it.is_empty()) {
                    None => format!("reset the icon of {project}"),
                    Some(_) => format!("changed the icon of {project}"),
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

fn tools_of(state: &State, whose: ToolOwner) -> String {
    match whose {
        ToolOwner::Connector(id) => format!("the connector {}", state.connector_name(id)),
        ToolOwner::Extension(id) => format!("the extension {id}"),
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
            Self::Skills(repository) => format!("the skills of {repository}"),
            Self::FromAnOlderApp(id) => tools_of(state, (*id).into()),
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
            Self::FromAnOlderApp(_) => return Err(from_an_older_app()),
            Self::Skills(repository) => {
                &mut there(&mut state.skills, repository, "repository of skills")?.group
            }
        };
        *its = group;
        Ok(())
    }
}

#[test]
fn spaces_limit_from_an_older_app_is_refused_and_old_settings_load_cleanly() {
    use crate::shared::limits::SystemLimits;
    use serde_json::json;

    let mut state = State::default();
    for on in [true, false] {
        let wire = json!({"type": "advanced", "limit": {"spaces": on}});
        let change: Change = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(json!(change), wire);
        assert_eq!(
            change.describe(&state),
            "asked to change Spaces, which are always on now"
        );
        let err = change.apply(&mut state, 0).unwrap_err();
        assert_eq!(err.to_string(), "Spaces are always on now. Update the app.");
        assert_eq!(state.advanced, SystemLimits::USUAL);

        let read: SystemLimits = serde_json::from_value(json!({"spaces": on})).unwrap();
        assert_eq!(read, SystemLimits::USUAL);
        let saved = json!(read);
        assert_eq!(saved.get("spaces"), Some(&Value::Bool(true)));
    }
}
