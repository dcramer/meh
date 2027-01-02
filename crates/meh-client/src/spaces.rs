use crate::{
    drafts::Of,
    formatting::{ago, count},
    project_icon::{self, ProjectIcon},
    query::{Fresh, LiveQuery, Shows},
    tabs::SpacePanel,
};
use meh_link::{
    api::{
        Index, SpaceSummary, Threads, WorkerInfo,
        devices::DeviceIs,
        family,
        spaces::{
            CreateSpace, GetSpaceMemory, MAX_BRIEF_BYTES, MAX_MEMORY_BYTES, SpaceChange,
            SpaceEntry, SpaceMemory, can_link, valid_name,
        },
        threads::MOST_LEVELS_BELOW,
    },
    icons::IconOverride,
    placement, text_sanitize,
};
use meh_proto::{
    id::{DeviceId, ProjectId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use std::{collections::BTreeSet, sync::Arc};

pub const MEMORY_FILE: &str = "MEMORY.md";
pub const AGENT_IS_WORKING: &str = "Agent is working — save once the turn finishes";
pub const BRIEF_HINT: &str = "What this space is for, and anything its agent should always know.";
pub const NO_DEVICE: &str = "No device that can host a space is online.";
const MAX_SPACE_NAME_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promoting {
    pub thread: ThreadId,
    pub title: String,
    pub group: Option<String>,
    pub can_adopt: bool,
}

pub fn can_promote_to_space(index: &Index, thread: ThreadId) -> bool {
    if !can_create(index) {
        return false;
    }
    let Some(listed) = index.threads.get(&thread) else {
        return false;
    };
    listed.summary.archived.is_none()
        && !listed.summary.has_expired()
        && listed.summary.parent.is_none()
        && matches!(
            listed.target,
            ThreadTarget::Project(_) | ThreadTarget::Chat(_)
        )
}

pub fn promoted_space_name(title: &str) -> String {
    let clean = text_sanitize::on_one_line(title);
    if clean.chars().count() <= MAX_SPACE_NAME_CHARS {
        return clean;
    }
    clean
        .chars()
        .take(MAX_SPACE_NAME_CHARS)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn pick_promoted_device(
    index: &Index,
    worker: DeviceId,
    group: &Option<String>,
) -> Option<DeviceId> {
    let compatible: Vec<DeviceId> = owners(index)
        .into_iter()
        .map(|owner| owner.device)
        .filter(|device| {
            index
                .state
                .devices
                .get(device)
                .is_some_and(|its| placement::may_run_in(its, group).is_ok())
        })
        .collect();
    let in_same_group = |device: &DeviceId| group_of_device(index, *device) == *group;
    compatible
        .iter()
        .copied()
        .find(|device| *device == worker && in_same_group(device))
        .or_else(|| compatible.iter().copied().find(in_same_group))
        .or_else(|| compatible.iter().copied().find(|device| *device == worker))
        .or_else(|| compatible.first().copied())
}

pub fn levels_below(threads: &Threads, root: ThreadId) -> usize {
    let mut seen = BTreeSet::from([root]);
    let mut depth = 0;
    let mut frontier = vec![root];
    while !frontier.is_empty() {
        let mut next = vec![];
        for (&id, listed) in threads {
            if listed
                .summary
                .parent
                .is_some_and(|parent| frontier.contains(&parent))
                && seen.insert(id)
            {
                next.push(id);
            }
        }
        if next.is_empty() {
            break;
        }
        depth += 1;
        frontier = next;
    }
    depth
}

pub fn can_adopt(threads: &Threads, root: ThreadId) -> bool {
    levels_below(threads, root) < MOST_LEVELS_BELOW
}

pub fn adopters(index: &Index, thread: ThreadId) -> BTreeSet<ThreadId> {
    let Some(listed) = index.threads.get(&thread) else {
        return BTreeSet::new();
    };
    let can_move = listed.target.space().is_none()
        && listed.summary.archived.is_none()
        && !listed.summary.has_expired()
        && !listed.is_hidden_automation();
    if !can_move {
        return BTreeSet::new();
    }
    let takes_it = |(id, space): (&SpaceId, &SpaceSummary)| {
        let target = ThreadTarget::Space(*id);
        let root = index.threads.get(&space.thread_id)?;
        let can_take = !space.deleting
            && !space.unavailable
            && is_shown(index, target)
            && root.summary.archived.is_none()
            && listed.summary.parent != Some(space.thread_id)
            && placement::shares_a_group(&index.state, target, listed.target);
        can_take.then_some(space.thread_id)
    };
    let adopters: BTreeSet<_> = index.spaces.iter().filter_map(takes_it).collect();
    match adopters.is_empty() || can_adopt(&index.threads, thread) {
        true => adopters,
        false => BTreeSet::new(),
    }
}

pub fn promoted_new_space(
    index: &Index,
    thread: ThreadId,
    now_ms: u64,
) -> Option<(NewSpace, Promoting)> {
    if !can_promote_to_space(index, thread) {
        return None;
    }
    let listed = index.threads.get(&thread)?;
    let mut new = NewSpace::on(index, now_ms);
    new.name = promoted_space_name(&listed.summary.title);
    let source_group = index.state.group_of(listed.target).cloned().flatten();
    if let Some(device) = pick_promoted_device(index, listed.worker, &source_group) {
        new.pick_device(index, device);
        new.pick_group(index, source_group.clone());
    } else if new.device.is_none() {
        new.pick_group(index, source_group.clone());
    }
    if let Some(project) = listed.target.project()
        && can_link(&index.state, new.group.as_ref(), project)
    {
        new.linked_projects.insert(project);
    }
    let promoting = Promoting {
        thread,
        title: listed.summary.title.clone(),
        group: source_group,
        can_adopt: can_adopt(&index.threads, thread),
    };
    Some((new, promoting))
}

pub fn promote_draft(thread: ThreadId, title: &str, can_adopt: bool) -> String {
    let link = crate::link_to(thread);
    let title = text_sanitize::on_one_line(title);
    match (can_adopt, title.is_empty()) {
        (true, true) => format!(
            "Adopt {link} into this Space with thread_adopt, read it with thread_read, set a concise Space brief with space_update, and capture the key context, decisions, and open work in MEMORY.md."
        ),
        (true, false) => format!(
            "Adopt {link} (\"{title}\") into this Space with thread_adopt, read it with thread_read, set a concise Space brief with space_update, and capture the key context, decisions, and open work in MEMORY.md."
        ),
        (false, true) => format!(
            "Read {link} with thread_read (its subthreads are too deep to adopt directly), set a concise Space brief with space_update, capture the key context, decisions, and open work in MEMORY.md, and confirm once everything is captured so I can archive the old thread."
        ),
        (false, false) => format!(
            "Read {link} (\"{title}\") with thread_read (its subthreads are too deep to adopt directly), set a concise Space brief with space_update, capture the key context, decisions, and open work in MEMORY.md, and confirm once everything is captured so I can archive the old thread."
        ),
    }
}

pub fn promote_note(title: &str, same_group: bool, can_adopt: bool) -> String {
    let title = text_sanitize::on_one_line(title);
    let subject = if title.is_empty() {
        "this thread".to_owned()
    } else {
        format!("“{title}”")
    };
    if !same_group {
        return format!(
            "This Space is in a different group from {subject}, so it won't be able to adopt it."
        );
    }
    if can_adopt {
        format!(
            "Creating this Space prefills a prompt to adopt {subject} and set up the brief and memory. You can edit it before sending."
        )
    } else {
        format!(
            "Creating this Space prefills a prompt to read {subject} and set up the brief and memory. Its subthreads are too deep to adopt directly."
        )
    }
}

pub fn is_hidden(index: &Index, target: ThreadTarget) -> bool {
    target
        .space()
        .is_some_and(|id| index.spaces.get(&id).is_none_or(|its| its.deleting))
}

pub fn is_shown(index: &Index, target: ThreadTarget) -> bool {
    !is_hidden(index, target)
}

pub fn of_thread(index: &Index, thread: ThreadId) -> Option<(SpaceId, &SpaceSummary)> {
    let space = index.threads.get(&thread)?.target.space()?;
    Some((space, index.spaces.get(&space)?))
}

pub fn is_main_thread(index: &Index, thread: ThreadId) -> bool {
    of_thread(index, thread).is_some_and(|(_, its)| its.thread_id == thread)
}

pub fn unavailable(index: &Index, thread: ThreadId) -> Option<String> {
    let (_, its) = of_thread(index, thread)?;
    why_unavailable(index, its)
}

pub fn panels(its: &SpaceSummary) -> Vec<SpacePanel> {
    let files = (!its.unavailable).then_some(SpacePanel::Files);
    [SpacePanel::Brief, SpacePanel::Memory]
        .into_iter()
        .chain(files)
        .collect()
}

pub fn linked_projects(index: &Index, its: &SpaceSummary) -> Vec<(ProjectId, String, ProjectIcon)> {
    let mut icons = project_icon::all(&index.state.projects);
    let mut projects: Vec<_> = its
        .linked_projects
        .iter()
        .filter_map(|id| {
            let project = index.state.projects.get(id)?;
            let icon = icons
                .remove(id)
                .unwrap_or_else(|| ProjectIcon::for_project(project));
            Some((*id, project.name.clone(), icon))
        })
        .collect();
    projects.sort_by_key(|(_, name, _)| name.to_lowercase());
    projects
}

pub fn linked_names(index: &Index, its: &SpaceSummary) -> Vec<String> {
    let links = its.linked_projects.iter();
    let mut names: Vec<_> = links
        .filter_map(|id| index.state.projects.get(id))
        .map(|project| project.name.clone())
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

fn supports_spaces(info: &WorkerInfo) -> bool {
    info.spaces.is_supported
}

pub fn can_create(index: &Index) -> bool {
    index.workers.values().any(supports_spaces)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub device: DeviceId,
    pub name: String,
}

pub fn owners(index: &Index) -> Vec<Owner> {
    let workers = index.workers.iter();
    let there = workers.filter(|(id, info)| {
        let device = index.state.devices.get(id);
        let runs = device.is_some_and(|its| placement::may_run_in(its, &its.group).is_ok());
        index.device(**id).is_online() && supports_spaces(info) && runs
    });
    let mut owners: Vec<_> = there
        .map(|(id, _)| Owner {
            device: *id,
            name: index.state.device_name(*id),
        })
        .collect();
    owners.sort_by_key(|its| its.name.to_lowercase());
    owners
}

pub fn group_of_device(index: &Index, device: DeviceId) -> Option<String> {
    index.state.devices.get(&device)?.group.clone()
}

pub fn groups(index: &Index, device: DeviceId) -> Vec<String> {
    match group_of_device(index, device) {
        Some(_) => vec![],
        None => placement::groups(&index.state).into_iter().collect(),
    }
}

pub fn linked_projects_label(linked_count: usize) -> String {
    match linked_count {
        0 => "Link projects".to_owned(),
        n => count(n as u64, "project"),
    }
}

pub fn linkable(index: &Index, group: Option<&String>) -> Vec<(ProjectId, String)> {
    let projects = index.state.projects.iter();
    let its = projects.filter(|(id, _)| can_link(&index.state, group, **id));
    let mut its: Vec<_> = its.map(|(id, its)| (*id, its.name.clone())).collect();
    its.sort_by_key(|(_, name)| name.to_lowercase());
    its
}

pub fn runs_directly_on(index: &Index, device: DeviceId) -> String {
    let device = index.state.device_name(device);
    format!(
        "This Space runs directly on {device}. Threads it starts use each project's usual habitat."
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewSpace {
    pub id: SpaceId,
    pub name: String,
    pub device: Option<DeviceId>,
    pub group: Option<String>,
    pub linked_projects: BTreeSet<ProjectId>,
    pub icon: IconOverride,
    pub brief: String,
}

fn merge<T: PartialEq>(mine: &mut T, before: &T, now: T) {
    if *mine == *before {
        *mine = now;
    }
}

impl NewSpace {
    pub fn on(index: &Index, now_ms: u64) -> Self {
        let mut new = Self {
            id: SpaceId::made_at(now_ms),
            name: String::new(),
            device: None,
            group: None,
            linked_projects: BTreeSet::new(),
            icon: IconOverride::default(),
            brief: String::new(),
        };
        new.follows(index);
        new
    }

    pub fn of(id: SpaceId, its: &SpaceSummary) -> Self {
        Self {
            id,
            name: its.name.clone(),
            device: Some(its.owner_device_id),
            group: its.group.clone(),
            linked_projects: its.linked_projects.clone(),
            icon: its.icon.clone().unwrap_or_default(),
            brief: String::new(),
        }
    }

    pub fn merge(&mut self, before: &Self, now: Self) {
        merge(&mut self.name, &before.name, now.name);
        merge(&mut self.icon, &before.icon, now.icon);
        merge(&mut self.group, &before.group, now.group);
        let (before, now) = (&before.linked_projects, now.linked_projects);
        merge(&mut self.linked_projects, before, now);
    }

    pub fn follows(&mut self, index: &Index) {
        if self.device.is_none()
            && let Some(first) = owners(index).first()
        {
            self.pick_device(index, first.device);
        } else if let Some(device) = self.device
            && let Some(group) = group_of_device(index, device)
        {
            self.group = Some(group);
        }
        self.keep_linkable(index);
    }

    pub fn pick_device(&mut self, index: &Index, device: DeviceId) {
        self.device = Some(device);
        if let Some(group) = group_of_device(index, device) {
            self.group = Some(group);
        }
        self.keep_linkable(index);
    }

    pub fn pick_group(&mut self, index: &Index, group: Option<String>) {
        self.group = group;
        self.keep_linkable(index);
    }

    pub fn toggle_project(&mut self, project: ProjectId) {
        if !self.linked_projects.remove(&project) {
            self.linked_projects.insert(project);
        }
    }

    pub fn unlink_project(&mut self, project: ProjectId) -> bool {
        self.linked_projects.remove(&project)
    }

    pub fn apply_linked_projects_diff(
        &mut self,
        index: &Index,
        from: &BTreeSet<ProjectId>,
        to: &BTreeSet<ProjectId>,
    ) {
        for id in to.difference(from) {
            self.linked_projects.insert(*id);
        }
        for id in from.difference(to) {
            self.linked_projects.remove(id);
        }
        self.keep_linkable(index);
    }

    fn keep_linkable(&mut self, index: &Index) {
        let (state, group) = (&index.state, self.group.as_ref());
        self.linked_projects
            .retain(|project| can_link(state, group, *project));
    }

    pub fn why_not(&self, index: &Index) -> Option<String> {
        let Some(device) = self.device else {
            return Some(NO_DEVICE.to_owned());
        };
        let available = owners(index);
        if !available.iter().any(|its| its.device == device) {
            let name = index.state.device_name(device);
            return Some(if available.is_empty() {
                if !index.device(device).is_online() {
                    format!("{name} is offline. Bring a device online to create a Space.")
                } else {
                    format!("{name} can't host a Space right now.")
                }
            } else {
                format!("{name} can't host a Space right now. Pick another device.")
            });
        }
        if self.name.trim().is_empty() {
            return Some("Enter a name first.".to_owned());
        }
        if self.brief.len() > MAX_BRIEF_BYTES {
            return Some(BRIEF_TOO_LONG.to_owned());
        }
        valid_name(&self.name).err().map(|why| why.to_string())
    }

    pub fn asks(&self, index: &Index) -> Result<CreateSpace, String> {
        if let Some(why) = self.why_not(index) {
            return Err(why);
        }
        let icon = self.icon.normalized().map_err(|why| why.to_string())?;
        Ok(CreateSpace {
            id: self.id,
            name: self.name.trim().to_owned(),
            owner_device_id: self.device.ok_or(NO_DEVICE)?,
            group: self.group.clone(),
            linked_projects: self.linked_projects.clone(),
            icon,
            brief: (!self.brief.trim().is_empty()).then(|| self.brief.clone()),
        })
    }
}

const TOO_BIG: &str = "MEMORY.md is too big to show in full. Ask the agent to trim it.";
const BRIEF_TOO_LONG: &str = "A brief can be 64 KB at most.";
const MEMORY_TOO_LONG: &str = "MEMORY.md can be 1 MB at most.";

pub fn why_brief_cant_be_saved(text: &str) -> Option<&'static str> {
    (text.len() > MAX_BRIEF_BYTES).then_some(BRIEF_TOO_LONG)
}

pub fn why_memory_cant_be_saved(text: &str) -> Option<&'static str> {
    (text.len() > MAX_MEMORY_BYTES).then_some(MEMORY_TOO_LONG)
}

pub fn where_it_is(index: &Index, its: &SpaceSummary) -> String {
    let device = index.state.device_name(its.owner_device_id);
    let names = linked_names(index, its);
    match names.is_empty() {
        true => device,
        false => format!("{device} · {}", names.join(", ")),
    }
}

pub fn why_unavailable(index: &Index, its: &SpaceSummary) -> Option<String> {
    let device = index.state.device_name(its.owner_device_id);
    let is_known = index.state.devices.contains_key(&its.owner_device_id);
    its.unavailable.then(|| match is_known {
        true => format!(
            "{} isn't available. Its folder isn't on {device} anymore.",
            its.name
        ),
        false => format!(
            "{} isn't available because its device was removed.",
            its.name
        ),
    })
}

pub fn offline_files_note(index: &Index, space: SpaceId, is_up_to_date: bool) -> Option<String> {
    let its = index.spaces.get(&space)?;
    let is_offline = is_up_to_date && index.device(its.owner_device_id).is == DeviceIs::Offline;
    is_offline.then(|| {
        let device = index.state.device_name(its.owner_device_id);
        format!("{device} is offline. Files will be available when it reconnects.")
    })
}

pub fn can_archive(index: &Index, its: &SpaceSummary) -> bool {
    its.has_begun
        && index
            .threads
            .get(&its.thread_id)
            .is_some_and(|listed| !crate::outbox::is_starting(listed))
}

fn has_an_unsettled_turn(index: &Index, its: &SpaceSummary) -> bool {
    let listed = index.threads.get(&its.thread_id);
    listed.is_some_and(|listed| listed.status.is_in_a_turn())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    Brief,
    Memory,
}

impl Document {
    pub fn draft(self, thread: ThreadId) -> Of {
        let on = match self {
            Self::Brief => "space brief",
            Self::Memory => "space memory",
        };
        let on = on.to_owned();
        Of::Field { thread, on }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edited {
    pub base_hash: String,
    pub text: String,
}

impl Edited {
    pub fn read(draft: &str) -> Option<Self> {
        let (base_hash, text) = draft.split_once('\n')?;
        Some(Self {
            base_hash: base_hash.to_owned(),
            text: text.to_owned(),
        })
    }

    pub fn as_draft(&self) -> String {
        format!("{}\n{}", self.base_hash, self.text)
    }

    pub fn is_behind(&self, hash: &str) -> bool {
        self.base_hash != hash
    }
}

pub fn file_within(folder: &str, name: &str) -> String {
    match folder.is_empty() {
        true => name.to_owned(),
        false => format!("{folder}/{name}"),
    }
}

pub fn file_parent(path: &str) -> Option<&str> {
    let above = path.rsplit_once('/').map_or("", |(above, _)| above);
    (!path.is_empty()).then_some(above)
}

pub fn files_in_order(entries: &[SpaceEntry]) -> Vec<&SpaceEntry> {
    let mut entries: Vec<_> = entries.iter().collect();
    entries.sort_by_key(|its| (!its.is_folder, its.name.to_lowercase()));
    entries
}

#[derive(Clone, Debug, PartialEq)]
pub enum Memory {
    NotYet {
        is_slow: bool,
    },
    Not {
        why: String,
    },
    Unknown {
        why: String,
    },
    Snapshot {
        memory: Arc<SpaceMemory>,
        says: String,
    },
    Live {
        memory: Arc<SpaceMemory>,
        is_held: bool,
    },
}

impl Memory {
    pub fn now(index: &Index, live: &LiveQuery<GetSpaceMemory>) -> Self {
        Self::of(index, live.of(), &live.now(), live.is_heard())
    }

    fn of(
        index: &Index,
        asked: &GetSpaceMemory,
        shown: &Shows<SpaceMemory>,
        is_heard: bool,
    ) -> Self {
        let Some(its) = index.spaces.get(&asked.space) else {
            let why = "That space was deleted.".to_owned();
            return Self::Not { why };
        };
        let (memory, is) = match shown {
            Shows::Here { answer, is } => (answer.clone(), is.clone()),
            Shows::Before { is_slow, .. } | Shows::NotYet { is_slow } => {
                return Self::NotYet { is_slow: *is_slow };
            }
            Shows::Not { why } => return Self::Not { why: why.clone() },
        };
        let device = index.state.device_name(its.owner_device_id);
        let is_online = index.device(its.owner_device_id).is_online();
        let where_it_went = match (its.unavailable || memory.unavailable, is_online) {
            (true, _) => format!("Its folder isn't on {device} anymore."),
            (false, false) => format!("{device} is offline."),
            (false, true) => format!("{device} didn't respond."),
        };
        let Some(at_ms) = memory.as_of_ms else {
            let why = format!("{where_it_went} meh hasn't synced this space's memory yet.");
            return Self::Unknown { why };
        };
        let is_from_now = is_heard && matches!(is, Fresh::Now | Fresh::Coming);
        let is_live = memory.is_live && is_online && is_from_now && !its.unavailable;
        if is_live && memory.oversized {
            let says = TOO_BIG.to_owned();
            return Self::Snapshot { memory, says };
        }
        if is_live {
            let is_held = has_an_unsettled_turn(index, its);
            return Self::Live { memory, is_held };
        }
        let as_of = format!("As of {}.", ago(at_ms, crate::now_ms()));
        let says = match is {
            Fresh::Failed(why) if is_online => format!("{as_of} {why}"),
            Fresh::AsOf(_) => as_of,
            Fresh::Coming if is_online && !its.unavailable => as_of,
            _ => format!("{as_of} {where_it_went}"),
        };
        let says = match memory.oversized {
            true => format!("{says} {TOO_BIG}"),
            false => says,
        };
        Self::Snapshot { memory, says }
    }

    pub fn memory(&self) -> Option<&SpaceMemory> {
        match self {
            Self::Snapshot { memory, .. } | Self::Live { memory, .. } => Some(memory),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletes {
    pub title: String,
    pub text: String,
    pub children: Option<String>,
    pub expected_children: BTreeSet<ThreadId>,
}

pub fn deleting(index: &Index, its: &SpaceSummary) -> Deletes {
    let device = index.state.device_name(its.owner_device_id);
    let children: BTreeSet<_> = family(&index.threads, its.thread_id).into_iter().collect();
    let below = children.len() as u64;
    let stays = match below {
        0 => String::new(),
        _ => " The threads it started are kept.".to_owned(),
    };
    Deletes {
        title: format!("Delete {}?", its.name),
        text: format!(
            "Its conversation, brief, memory and files on {device} will be permanently deleted.{stays}"
        ),
        children: (below > 0).then(|| format!("Also delete {}", count(below, "subthread"))),
        expected_children: children,
    }
}

pub fn changes(before: &SpaceSummary, now: &NewSpace) -> Vec<SpaceChange> {
    let NewSpace {
        name,
        group,
        linked_projects: links,
        icon,
        ..
    } = now;
    let mut changes = vec![];
    if *name != before.name {
        changes.push(SpaceChange::Name { name: name.clone() });
    }
    if *group != before.group {
        changes.push(SpaceChange::Group {
            group: group.clone(),
        });
    }
    if *links != before.linked_projects {
        changes.push(SpaceChange::LinkedProjects {
            linked_projects: links.clone(),
        });
    }
    if *icon != before.icon.clone().unwrap_or_default() {
        changes.push(SpaceChange::Icon {
            icon: (!icon.is_empty()).then(|| icon.clone()),
        });
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::{
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Project},
    };

    fn device(bench: &mut Bench, name: &str, group: Option<&str>) {
        let key = DeviceKey::generate().public();
        let mut its = Device::new(name.into(), DeviceKind::Computer, key);
        its.group = group.map(str::to_owned);
        bench.index.state.devices.insert(bench.worker, its);
        bench.device_is(|info| info.spaces.is_supported = true);
    }

    fn live(text: &str) -> SpaceMemory {
        SpaceMemory {
            text: text.into(),
            content_hash: "1".into(),
            is_live: true,
            as_of_ms: Some(crate::now_ms()),
            ..SpaceMemory::default()
        }
    }

    fn now(memory: SpaceMemory) -> Shows<SpaceMemory> {
        Shows::Here {
            answer: Arc::new(memory),
            is: Fresh::Now,
        }
    }

    #[test]
    fn a_new_space_takes_its_devices_group_and_only_that_groups_projects() {
        let mut bench = Bench::new();
        assert!(!can_create(&bench.index), "no device can have one");
        device(&mut bench, "atlas", Some("Work"));
        let work = bench.another_project("payments");
        let its: &mut Project = bench.index.state.projects.get_mut(&work).unwrap();
        its.group = Some("Work".into());

        assert!(can_create(&bench.index));
        let mut new = NewSpace::on(&bench.index, 1);
        assert_eq!(new.device, Some(bench.worker));
        assert_eq!(new.group.as_deref(), Some("Work"));
        assert!(
            groups(&bench.index, bench.worker).is_empty(),
            "it's settled"
        );
        let names = linkable(&bench.index, new.group.as_ref());
        assert_eq!(names, [(work, "payments".to_owned())]);

        assert_eq!(new.why_not(&bench.index).unwrap(), "Enter a name first.");
        new.name = " Launch ".into();
        new.toggle_project(work);
        let asks = new.asks(&bench.index).unwrap();
        assert_eq!((asks.name.as_str(), asks.brief), ("Launch", None));
        assert!(asks.linked_projects.contains(&work));
        new.pick_group(&bench.index, None);
        assert!(new.linked_projects.is_empty(), "it isn't in that group");

        bench.device_is(|info| info.online = false);
        assert!(can_create(&bench.index), "it can have one once it's back");
        let picked = new.device;
        let (other, info) = (
            DeviceId::made_at(9),
            bench.index.workers[&bench.worker].clone(),
        );
        let its = Device::new(
            "aaa".into(),
            DeviceKind::Computer,
            DeviceKey::generate().public(),
        );
        bench.index.state.devices.insert(other, its);
        let is_there = WorkerInfo {
            online: true,
            ..info
        };
        bench.index.workers.insert(other, is_there);
        new.follows(&bench.index);
        assert_eq!(new.device, picked, "it only moves if you say so");
        let why = new.why_not(&bench.index).unwrap();
        assert_eq!(
            why,
            "atlas can't host a Space right now. Pick another device."
        );
        assert_eq!(owners(&bench.index)[0].device, other);

        bench.index.workers.get_mut(&other).unwrap().online = false;
        new.name.clear();
        let why = new.why_not(&bench.index).unwrap();
        assert!(why.contains("atlas"), "{why}");
        assert!(!why.contains("Pick another device"), "{why}");
        assert!(!why.contains("Enter a name"), "{why}");

        new.device = None;
        assert_eq!(new.why_not(&bench.index).as_deref(), Some(NO_DEVICE));
    }

    #[test]
    fn saving_a_change_never_takes_back_what_somebody_else_changed() {
        let mut bench = Bench::new();
        let (space, _) = bench.space("Home lab");
        let before = bench.index.spaces[&space].clone();
        let mut mine = NewSpace::of(space, &before);
        mine.icon.tint = Some(2);
        let sent = mine.clone();
        assert_eq!(changes(&before, &mine).len(), 1);
        mine.icon.glyph = Some("house".into());

        let accepted = SpaceSummary {
            name: "Lab".into(),
            icon: Some(sent.icon.clone()),
            ..before
        };
        mine.merge(&sent, NewSpace::of(space, &accepted));
        assert_eq!(mine.name, "Lab");
        let left = changes(&accepted, &mine);
        assert!(matches!(&left[..], [SpaceChange::Icon { .. }]), "{left:?}");
    }

    #[test]
    fn memory_nobody_saw_is_never_an_empty_file_to_write_in() {
        let mut bench = Bench::new();
        device(&mut bench, "atlas", None);
        let (space, thread) = bench.space("Home");
        let asked = GetSpaceMemory { space };
        let of = |bench: &Bench, shown| Memory::of(&bench.index, &asked, &shown, true);

        let empty = of(&bench, now(live("")));
        assert!(matches!(empty, Memory::Live { is_held: false, .. }));

        let listed = bench.index.threads.get_mut(&thread).unwrap();
        listed.changes(|s| meh_testing::PatchSummary::patch(s, "running", true));
        let held = of(&bench, now(live("")));
        assert!(matches!(held, Memory::Live { is_held: true, .. }));

        let cached = Shows::Here {
            answer: Arc::new(live("milk")),
            is: Fresh::AsOf("As of 5 minutes ago".into()),
        };
        assert!(matches!(of(&bench, cached), Memory::Snapshot { .. }));

        bench.device_is(|info| info.online = false);
        let unseen = of(&bench, now(SpaceMemory::default()));
        let Memory::Unknown { why } = unseen else {
            panic!("{unseen:?}");
        };
        let expected = "atlas is offline. meh hasn't synced this space's memory yet.";
        assert_eq!(why, expected);
        let was_live = of(&bench, now(live("milk")));
        assert!(matches!(was_live, Memory::Snapshot { .. }), "it just left");

        bench.device_is(|info| info.online = true);
        let from_disk = Shows::Here {
            answer: Arc::new(live("milk")),
            is: Fresh::Coming,
        };
        let Memory::Snapshot { says, .. } = Memory::of(&bench.index, &asked, &from_disk, false)
        else {
            panic!("nobody said it's still so");
        };
        assert_eq!(says, "As of just now.");
        let cut_short = SpaceMemory {
            is_live: false,
            oversized: true,
            ..live("milk")
        };
        let Memory::Snapshot { says, .. } = of(&bench, now(cut_short)) else {
            panic!("it's a snapshot");
        };
        assert!(
            says.starts_with("As of ") && says.ends_with(TOO_BIG),
            "{says}"
        );

        let snapshot = SpaceMemory {
            is_live: false,
            unavailable: true,
            ..live("milk")
        };
        let Memory::Snapshot { memory, says } = of(&bench, now(snapshot)) else {
            panic!("it's a snapshot");
        };
        assert_eq!(memory.text, "milk");
        assert!(
            says.ends_with("Its folder isn't on atlas anymore."),
            "{says}"
        );
    }

    #[test]
    fn deleting_keeps_the_threads_it_started_unless_you_say_so() {
        let mut bench = Bench::new();
        device(&mut bench, "atlas", None);
        let (space, thread) = bench.space("Home");
        let asks = |bench: &Bench| deleting(&bench.index, &bench.index.spaces[&space]);
        assert_eq!(asks(&bench).children, None);
        let child = bench.thread("Fix race", |s| {
            (s.parent, s.expired_at_ms) = (Some(thread), Some(1));
        });
        let its = asks(&bench);
        assert_eq!(its.expected_children, [child].into(), "expired ones go too");
        assert!(its.text.ends_with("The threads it started are kept."));
        assert_eq!(its.children.as_deref(), Some("Also delete 1 subthread"));
    }

    #[test]
    fn what_you_typed_remembers_what_it_was_typed_over() {
        let edited = Edited {
            base_hash: "abc".into(),
            text: "\nfirst\nsecond".into(),
        };
        let read = Edited::read(&edited.as_draft()).unwrap();
        assert_eq!(read, edited);
        assert!(read.is_behind("def"));
        assert_eq!(Edited::read(""), None);
    }

    #[test]
    fn offline_files_note_names_the_device_only_when_gateway_is_up_to_date() {
        let mut bench = Bench::new();
        device(&mut bench, "atlas", None);
        let (space, _) = bench.space("Home");
        bench.device_is(|info| info.online = false);
        assert_eq!(offline_files_note(&bench.index, space, false), None);
        assert_eq!(
            offline_files_note(&bench.index, space, true).as_deref(),
            Some("atlas is offline. Files will be available when it reconnects.")
        );
        bench.device_is(|info| info.online = true);
        assert_eq!(offline_files_note(&bench.index, space, true), None);
    }

    #[test]
    fn can_archive_needs_a_begun_real_thread() {
        let mut bench = Bench::new();
        device(&mut bench, "atlas", None);
        let (space, thread) = bench.space("Home");
        let can = |bench: &Bench| can_archive(&bench.index, &bench.index.spaces[&space]);
        assert!(can(&bench));
        bench.index.threads.get_mut(&thread).unwrap().summary.seq = 0;
        assert!(!can(&bench));
        bench.index.threads.get_mut(&thread).unwrap().summary.seq = 2;
        bench.index.spaces.get_mut(&space).unwrap().has_begun = false;
        assert!(!can(&bench));
    }

    #[test]
    fn why_cant_write_to_distinguishes_deleting_and_removed_owner() {
        let mut bench = Bench::new();
        device(&mut bench, "atlas", None);
        let (space, thread) = bench.space("Home");
        bench.index.spaces.get_mut(&space).unwrap().deleting = true;
        assert_eq!(
            crate::outbox::why_cant_write_to(&bench.index, thread).as_deref(),
            Some("That space is being deleted")
        );
        let its = bench.index.spaces.get_mut(&space).unwrap();
        its.deleting = false;
        its.unavailable = true;
        let owner = its.owner_device_id;
        bench.index.state.devices.remove(&owner);
        assert_eq!(
            crate::outbox::why_cant_write_to(&bench.index, thread).as_deref(),
            Some("Home isn't available because its device was removed.")
        );
    }

    #[test]
    fn space_panels_omit_settings_and_include_files_while_available() {
        let mut bench = Bench::new();
        let (space, _) = bench.space("Home");
        let mut summary = bench.index.spaces[&space].clone();
        summary.has_begun = false;
        summary.unavailable = false;
        assert_eq!(
            panels(&summary),
            vec![SpacePanel::Brief, SpacePanel::Memory, SpacePanel::Files]
        );
        summary.has_begun = true;
        assert_eq!(
            panels(&summary),
            vec![SpacePanel::Brief, SpacePanel::Memory, SpacePanel::Files]
        );
        summary.has_begun = false;
        summary.unavailable = true;
        assert_eq!(
            panels(&summary),
            vec![SpacePanel::Brief, SpacePanel::Memory]
        );
    }

    #[test]
    fn linked_projects_returns_sorted_ids_names_and_disambiguated_icons() {
        let mut bench = Bench::new();
        let metrics = bench.another_project("metrics");
        let meh = bench.another_project("meh");
        let missing = ProjectId::made_at(999);
        let (space, _) = bench.space("Launch");
        let summary = bench.index.spaces.get_mut(&space).unwrap();
        summary.linked_projects = [metrics, meh, missing].into();
        let summary = summary.clone();
        let linked = linked_projects(&bench.index, &summary);
        let expected_icons = project_icon::all(&bench.index.state.projects);
        assert_eq!(
            linked,
            vec![
                (meh, "meh".to_owned(), expected_icons[&meh].clone()),
                (
                    metrics,
                    "metrics".to_owned(),
                    expected_icons[&metrics].clone()
                ),
            ]
        );
    }

    fn add_device(index: &mut Index, id: DeviceId, name: &str, group: Option<&str>, online: bool) {
        let key = DeviceKey::generate().public();
        let mut device = Device::new(name.into(), DeviceKind::Computer, key);
        device.group = group.map(str::to_owned);
        index.state.devices.insert(id, device);
        let mut worker = WorkerInfo {
            online,
            ..WorkerInfo::default()
        };
        worker.spaces.is_supported = true;
        index.workers.insert(id, worker);
    }

    fn add_project(index: &mut Index, id: ProjectId, name: &str, group: Option<&str>) {
        index.state.projects.insert(
            id,
            Project {
                name: name.into(),
                group: group.map(str::to_owned),
                ..Project::default()
            },
        );
    }

    fn add_chat(index: &mut Index, id: meh_proto::id::ChatId, group: Option<&str>) {
        index.state.chats.insert(
            id,
            meh_link::shared::ChatRoom {
                group: group.map(str::to_owned),
                ..meh_link::shared::ChatRoom::default()
            },
        );
    }

    fn add_thread(
        index: &mut Index,
        id: ThreadId,
        worker: DeviceId,
        target: ThreadTarget,
        title: &str,
        edit: impl FnOnce(&mut meh_proto::thread::Summary),
    ) {
        let mut summary =
            meh_testing::thread_summary(title, meh_proto::id::ProfileId::made_at(1), 1);
        edit(&mut summary);
        index
            .threads
            .insert(id, meh_link::api::Listed::new(worker, target, summary));
    }

    #[test]
    fn promote_to_space_eligibility_name_and_draft() {
        let mut index = Index::default();
        let worker = DeviceId::made_at(1);
        let project = ProjectId::made_at(2);
        let chat = meh_proto::id::ChatId::made_at(3);
        let space = SpaceId::made_at(4);
        add_device(&mut index, worker, "atlas", None, true);
        add_project(&mut index, project, "web", None);
        add_chat(&mut index, chat, None);

        let project_thread = ThreadId::made_at(10);
        let chat_thread = ThreadId::made_at(11);
        let child_thread = ThreadId::made_at(12);
        let archived_thread = ThreadId::made_at(13);
        let expired_thread = ThreadId::made_at(14);
        let space_thread = ThreadId::made_at(15);

        add_thread(
            &mut index,
            project_thread,
            worker,
            project.into(),
            "Fix auth redirect",
            |_| {},
        );
        add_thread(
            &mut index,
            chat_thread,
            worker,
            chat.into(),
            "Brainstorm Q3 roadmap",
            |_| {},
        );
        add_thread(
            &mut index,
            child_thread,
            worker,
            project.into(),
            "Subthread",
            |s| s.parent = Some(project_thread),
        );
        add_thread(
            &mut index,
            archived_thread,
            worker,
            project.into(),
            "Old thread",
            |s| s.archived = Some(meh_proto::event::Archived::ByHand),
        );
        add_thread(
            &mut index,
            expired_thread,
            worker,
            project.into(),
            "Expired thread",
            |s| s.expired_at_ms = Some(1),
        );
        add_thread(
            &mut index,
            space_thread,
            worker,
            space.into(),
            "Home",
            |_| {},
        );

        assert!(can_promote_to_space(&index, project_thread));
        assert!(can_promote_to_space(&index, chat_thread));
        assert!(!can_promote_to_space(&index, child_thread));
        assert!(!can_promote_to_space(&index, archived_thread));
        assert!(!can_promote_to_space(&index, expired_thread));
        assert!(!can_promote_to_space(&index, space_thread));
        assert!(!can_promote_to_space(&index, ThreadId::made_at(999)));

        index.workers.get_mut(&worker).unwrap().spaces.is_supported = false;
        assert!(!can_promote_to_space(&index, project_thread));

        assert_eq!(promoted_space_name("  Fix\nlogin   bug  "), "Fix login bug");
        assert_eq!(promoted_space_name("   \n\t "), "");
        let long = format!("{} trailing words", "a".repeat(85));
        let clamped = promoted_space_name(&long);
        assert_eq!(clamped.chars().count(), 80);
        assert!(valid_name(&clamped).is_ok());

        let draft = promote_draft(project_thread, "Fix\nauth redirect", true);
        assert_eq!(
            draft,
            format!(
                "Adopt meh://thread/{project_thread} (\"Fix auth redirect\") into this Space with thread_adopt, read it with thread_read, set a concise Space brief with space_update, and capture the key context, decisions, and open work in MEMORY.md."
            )
        );
        let untitled_adopt = promote_draft(project_thread, "   ", true);
        assert!(untitled_adopt.starts_with(&format!(
            "Adopt meh://thread/{project_thread} into this Space with thread_adopt"
        )));
        assert!(untitled_adopt.contains("space_update"));
        let read_only = promote_draft(project_thread, "Deep tree", false);
        assert_eq!(
            read_only,
            format!(
                "Read meh://thread/{project_thread} (\"Deep tree\") with thread_read (its subthreads are too deep to adopt directly), set a concise Space brief with space_update, capture the key context, decisions, and open work in MEMORY.md, and confirm once everything is captured so I can archive the old thread."
            )
        );
        assert!(!read_only.contains("thread_adopt"));
        assert!(!read_only.contains("thread_update"));
        let untitled_read_only = promote_draft(project_thread, "   ", false);
        assert!(untitled_read_only.starts_with(&format!(
            "Read meh://thread/{project_thread} with thread_read (its subthreads are too deep to adopt directly)"
        )));
        assert!(untitled_read_only.contains("space_update"));
        assert!(!untitled_read_only.contains("thread_update"));
        let adopt_note = promote_note("Fix auth redirect", true, true);
        assert!(adopt_note.contains("adopt “Fix auth redirect”"));
        assert!(adopt_note.contains("set up the brief and memory"));
        let deep_note = promote_note("Fix auth redirect", true, false);
        assert!(deep_note.contains("set up the brief and memory"));
        assert!(deep_note.contains("too deep to adopt directly"));
        assert!(promote_note("Fix auth redirect", false, true).contains("different group"));
    }

    #[test]
    fn promoted_new_space_prefills_title_group_device_and_links() {
        let mut index = Index::default();

        let atlas = DeviceId::made_at(1);
        let work_box = DeviceId::made_at(2);
        let personal_box = DeviceId::made_at(3);
        add_device(&mut index, atlas, "atlas", None, true);
        add_device(&mut index, work_box, "work-box", Some("Work"), true);
        add_device(
            &mut index,
            personal_box,
            "personal-box",
            Some("Personal"),
            true,
        );

        let work_project = ProjectId::made_at(10);
        let ungrouped_project = ProjectId::made_at(11);
        let work_chat = meh_proto::id::ChatId::made_at(12);
        add_project(&mut index, work_project, "payments", Some("Work"));
        add_project(&mut index, ungrouped_project, "notes", None);
        add_chat(&mut index, work_chat, Some("Work"));

        let work_thread = ThreadId::made_at(20);
        let chat_thread = ThreadId::made_at(21);
        let ungrouped_thread = ThreadId::made_at(22);
        add_thread(
            &mut index,
            work_thread,
            atlas,
            work_project.into(),
            "Migrate billing webhooks",
            |_| {},
        );
        add_thread(
            &mut index,
            chat_thread,
            atlas,
            work_chat.into(),
            "Q4 planning chat",
            |_| {},
        );
        add_thread(
            &mut index,
            ungrouped_thread,
            atlas,
            ungrouped_project.into(),
            "Home notes",
            |_| {},
        );

        let (new, promoting) = promoted_new_space(&index, work_thread, 100).unwrap();
        assert_eq!(new.name, "Migrate billing webhooks");
        assert_eq!(new.device, Some(work_box));
        assert_eq!(new.group.as_deref(), Some("Work"));
        assert_eq!(new.linked_projects, [work_project].into());
        assert_eq!(promoting.thread, work_thread);
        assert!(new.asks(&index).is_ok());

        let (new, _) = promoted_new_space(&index, chat_thread, 101).unwrap();
        assert_eq!(new.name, "Q4 planning chat");
        assert_eq!(new.device, Some(work_box));
        assert_eq!(new.group.as_deref(), Some("Work"));
        assert!(new.linked_projects.is_empty());
        assert!(new.asks(&index).is_ok());

        let (new, _) = promoted_new_space(&index, ungrouped_thread, 102).unwrap();
        assert_eq!(new.device, Some(atlas));
        assert_eq!(new.group, None);
        assert_eq!(new.linked_projects, [ungrouped_project].into());

        index.workers.get_mut(&work_box).unwrap().online = false;
        let (new, _) = promoted_new_space(&index, work_thread, 103).unwrap();
        assert_eq!(new.device, Some(atlas));
        assert_eq!(new.group.as_deref(), Some("Work"));
        assert_eq!(new.linked_projects, [work_project].into());
        assert!(new.asks(&index).is_ok());

        index.workers.get_mut(&atlas).unwrap().online = false;
        let (new, promoting) = promoted_new_space(&index, work_thread, 104).unwrap();
        assert_eq!(new.device, Some(personal_box));
        assert_eq!(new.group.as_deref(), Some("Personal"));
        assert_eq!(promoting.group.as_deref(), Some("Work"));
        assert!(new.linked_projects.is_empty());
        assert!(new.asks(&index).is_ok());

        let child = ThreadId::made_at(30);
        let grandchild = ThreadId::made_at(31);
        add_thread(
            &mut index,
            child,
            atlas,
            work_project.into(),
            "Child",
            |s| {
                s.parent = Some(work_thread);
            },
        );
        assert!(
            promoted_new_space(&index, work_thread, 105)
                .unwrap()
                .1
                .can_adopt
        );
        assert!(can_adopt(&index.threads, work_thread));
        add_thread(
            &mut index,
            grandchild,
            atlas,
            work_project.into(),
            "Grandchild",
            |s| s.parent = Some(child),
        );
        assert!(
            !promoted_new_space(&index, work_thread, 106)
                .unwrap()
                .1
                .can_adopt
        );
        assert!(!can_adopt(&index.threads, work_thread));
        index.threads.get_mut(&grandchild).unwrap().summary.archived =
            Some(meh_proto::event::Archived::ByHand);
        assert!(
            !promoted_new_space(&index, work_thread, 107)
                .unwrap()
                .1
                .can_adopt,
            "archived grandchildren still count toward MOST_LEVELS_BELOW in gateway may_adopt"
        );
    }

    #[test]
    fn a_thread_can_be_dropped_on_each_space_that_could_adopt_it() {
        let mut bench = crate::sidebar::tests::Bench::new();
        let (_, launch) = bench.space("Launch");
        let (support_id, support) = bench.space("Support");
        let thread = bench.thread("Fix the race", |_| {});
        let below = bench.thread("Write the test", |its| its.parent = Some(launch));
        let archived = bench.thread("Old", |its| {
            its.archived = Some(meh_proto::event::Archived::ByHand);
        });
        let index = &mut bench.index;
        assert_eq!(adopters(index, thread), [launch, support].into());
        assert_eq!(adopters(index, below), [support].into(), "not where it is");
        assert!(adopters(index, archived).is_empty());
        assert!(
            adopters(index, launch).is_empty(),
            "a space stays top-level"
        );

        let space = index.spaces.get_mut(&support_id).unwrap();
        space.unavailable = true;
        assert_eq!(adopters(index, thread), [launch].into());
        let space = index.spaces.get_mut(&support_id).unwrap();
        (space.unavailable, space.deleting) = (false, true);
        assert_eq!(adopters(index, thread), [launch].into());
        for parent in [thread, below] {
            let child = index.threads[&below].clone();
            let id = ThreadId::made_at(900 + u64::from(parent == below));
            index.threads.insert(id, child);
            index.threads.get_mut(&id).unwrap().summary.parent = Some(parent);
        }
        assert_eq!(adopters(index, thread), [launch].into());
        index.threads.get_mut(&below).unwrap().summary.parent = Some(thread);
        assert!(adopters(index, thread).is_empty(), "too deep");
    }

    #[test]
    fn linked_project_diff_preserves_concurrent_links_and_unlink_is_idempotent() {
        let mut bench = Bench::new();
        device(&mut bench, "atlas", None);
        let p1 = bench.another_project("alpha");
        let p2 = bench.another_project("beta");
        let p3 = bench.another_project("gamma");

        let mut space = NewSpace::on(&bench.index, 1);
        space.linked_projects = [p1, p2].into();
        let opened: BTreeSet<_> = [p1].into();
        let picked: BTreeSet<_> = [p3].into();

        space.apply_linked_projects_diff(&bench.index, &opened, &picked);
        assert_eq!(
            space.linked_projects,
            [p2, p3].into(),
            "concurrent p2 survives while p1 is removed and p3 is added"
        );
        assert!(space.unlink_project(p2));
        assert!(!space.unlink_project(p2), "second unlink is a no-op");
        assert_eq!(space.linked_projects, [p3].into());
    }
}
