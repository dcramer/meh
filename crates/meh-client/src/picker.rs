#[cfg(test)]
mod tests;

use crate::{
    filter_threshold::is_many,
    skills::Chosen,
    system::{System, device_icon},
};
use meh_link::{
    api::{
        Index,
        extensions::{
            DeviceScope,
            view_model::{DeviceSelectionView, Tone},
        },
    },
    placement,
    shared::{Project, ProjectScope},
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProjectId},
};
use std::collections::BTreeSet;

const LIKELY: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    RunsOn(ExtensionId, Box<DeviceSelectionView>, DeviceScope),
    UsedIn(ProjectScope),
    Skills(Chosen),
    SpaceProjects {
        group: Option<String>,
        linked: BTreeSet<ProjectId>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pick {
    All,
    Chats,
    ChatsIn(String),
    Device(DeviceId),
    Project(ProjectId),
    Tag(String),
    Group(String),
    Skill(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub pick: Pick,
    pub icon: &'static str,
    pub name: String,
    pub says: String,
    pub is_on: bool,
    pub could_be_on: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub all: Option<Line>,
    pub each: Vec<Line>,
    pub heading: &'static str,
    pub together: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    was: Choice,
    opened: Choice,
    now: Choice,
}

impl Choice {
    pub fn words(&self, index: &Index) -> String {
        match self {
            Self::RunsOn(_, its, runs_on) => {
                runs_on.words(&index.state, &its.all, its.own_tag.as_deref())
            }
            Self::UsedIn(used_in) => used_in.words(&index.state),
            Self::Skills(chosen) => chosen.words(index),
            Self::SpaceProjects { linked, .. } => {
                crate::spaces::linked_projects_label(linked.len())
            }
        }
    }

    pub fn searches(&self) -> &'static str {
        match self {
            Self::RunsOn(..) => "Search devices and tags",
            Self::UsedIn(_) | Self::SpaceProjects { .. } => "Search projects",
            Self::Skills(_) => "Search skills",
        }
    }

    fn may_be_nothing(&self) -> bool {
        matches!(self, Self::Skills(_) | Self::SpaceProjects { .. })
    }

    fn flip(&mut self, index: &Index, pick: &Pick, on: bool) {
        match (self, pick) {
            (Self::RunsOn(_, _, its), Pick::All) => its.turn_every(on),
            (Self::RunsOn(_, _, its), Pick::Tag(tag)) => its.turn_tag(tag, on),
            (Self::RunsOn(_, _, its), Pick::Device(id)) => {
                placement::turn_device(index, its, *id, on)
            }
            (Self::UsedIn(its), Pick::All) => its.turn_every(on),
            (Self::UsedIn(its), Pick::Chats) => its.turn_chats(on),
            (Self::UsedIn(its), Pick::ChatsIn(group)) => its.turn_chats_in(group, on),
            (Self::UsedIn(its), Pick::Group(group)) => its.turn_group(group, on),
            (Self::UsedIn(its), Pick::Project(id)) => {
                if let Some(project) = index.state.projects.get(id) {
                    its.turn_project(*id, project, on);
                }
            }
            (Self::Skills(its), Pick::All) => its.turn_all(index, on),
            (Self::Skills(its), Pick::Skill(id)) => its.turn(index, id, on),
            (Self::SpaceProjects { linked, .. }, Pick::Project(id)) => {
                if on {
                    linked.insert(*id);
                } else {
                    linked.remove(id);
                }
            }
            _ => {}
        }
    }

    fn lines(&self, index: &Index) -> Lines {
        match self {
            Self::RunsOn(_, its, runs_on) => devices(index, its, runs_on),
            Self::UsedIn(used_in) => projects(index, used_in),
            Self::Skills(chosen) => chosen.lines(index),
            Self::SpaceProjects { group, linked } => space_projects(index, group.as_ref(), linked),
        }
    }

    fn differs(&self, index: &Index, pick: &Pick) -> bool {
        match (self, pick) {
            (Self::RunsOn(_, _, its), Pick::Tag(tag)) => {
                its.tags(true).chain(its.tags(false)).any(|it| it == tag)
            }
            (Self::RunsOn(_, _, its), Pick::Device(id)) => its
                .devices(true)
                .chain(its.devices(false))
                .any(|it| it == *id),
            (Self::UsedIn(its), Pick::Group(group)) => {
                its.groups_that_differ().any(|it| it == group)
            }
            (Self::UsedIn(its), Pick::Project(id)) => {
                let project = index.state.projects.get(id);
                project.is_some_and(|project| its.differs_in(*id, project))
            }
            (Self::Skills(its), Pick::Skill(id)) => its.has(id),
            (Self::SpaceProjects { linked, .. }, Pick::Project(id)) => linked.contains(id),
            _ => false,
        }
    }
}

impl Lines {
    fn every_one(&self) -> impl Iterator<Item = &Line> {
        self.all.iter().chain(&self.each).chain(&self.together)
    }

    fn has_one_on(&self) -> bool {
        self.every_one().any(|line| line.is_on)
    }
}

impl Picker {
    pub fn new(was: Choice) -> Self {
        let mut opened = was.clone();
        if let Choice::RunsOn(_, its, runs_on) = &mut opened
            && let Some(tag) = &its.own_tag
            && *runs_on == DeviceScope::tagged(tag.clone())
        {
            *runs_on = DeviceScope::EVERY;
        }
        Self {
            was,
            now: opened.clone(),
            opened,
        }
    }

    pub fn follows(&mut self, now: impl Fn(ExtensionId) -> Option<DeviceSelectionView>) {
        for choice in [&mut self.was, &mut self.opened, &mut self.now] {
            if let Choice::RunsOn(id, its, _) = choice
                && let Some(now) = now(*id)
            {
                **its = now;
            }
        }
    }

    pub fn is_long(&self, index: &Index) -> bool {
        is_many(self.now.lines(index).each.len())
    }

    pub fn searches(&self) -> &'static str {
        self.now.searches()
    }

    pub fn flip(&mut self, index: &Index, pick: &Pick) {
        let lines = self.now.lines(index);
        let line = lines
            .every_one()
            .find(|line| line.pick == *pick && line.could_be_on);
        if let Some(on) = line.map(|line| !line.is_on) {
            self.now.flip(index, pick, on);
        }
    }

    pub fn lines(&self, index: &Index, is_searching: bool) -> Lines {
        let mut lines = self.now.lines(index);
        let differs = |line: &Line| self.opened.differs(index, &line.pick);
        let is_first = |line: &Line| matches!(line.pick, Pick::Chats | Pick::ChatsIn(_));
        let order = |line: &Line| (!line.could_be_on, !is_first(line), !differs(line));
        lines.each.sort_by_key(order);
        lines.together.sort_by_key(|line| !differs(line));
        if !is_searching && is_many(lines.each.len()) {
            let differ = lines
                .each
                .iter()
                .filter(|line| is_first(line) || differs(line));
            let likely = differ.count().max(LIKELY);
            lines.each.truncate(likely);
        }
        lines
    }

    pub fn changed(self, index: &Index) -> Option<(Choice, Choice)> {
        let has_none = !self.now.may_be_nothing() && !self.now.lines(index).has_one_on();
        let is_kept = self.now == self.opened || has_none;
        (!is_kept).then_some((self.was, self.now))
    }
}

fn devices(index: &Index, its: &DeviceSelectionView, runs_on: &DeviceScope) -> Lines {
    let all = Line {
        pick: Pick::All,
        icon: crate::icons::DEVICE,
        name: its.all.clone(),
        says: String::new(),
        is_on: runs_on.every,
        could_be_on: true,
    };
    let each = its.devices.iter().map(|device| {
        let could_be_on = device.could_run;
        let is_on = could_be_on && placement::would_be_chosen(index, runs_on, device.id);
        let says = match &device.says.words {
            words if is_on && device.says.tone != Tone::Done || !could_be_on => words.clone(),
            _ => String::new(),
        };
        Line {
            pick: Pick::Device(device.id),
            icon: device_icon(index, device.id, System::of(index, device.id)),
            name: device.name.clone(),
            says,
            is_on,
            could_be_on,
        }
    });
    let mut tags = its.tags.clone();
    let chosen = runs_on.tags(true).chain(runs_on.tags(false));
    tags.extend(chosen.cloned());
    tags.retain(|tag| its.own_tag.as_ref() != Some(tag));
    let together = tags.into_iter().map(|tag| Line {
        icon: "tag",
        is_on: runs_on.is_tag_on(&tag),
        name: tag.clone(),
        pick: Pick::Tag(tag),
        says: String::new(),
        could_be_on: true,
    });
    Lines {
        all: Some(all),
        each: each.collect(),
        heading: "Tagged",
        together: together.collect(),
    }
}

fn projects(index: &Index, used_in: &ProjectScope) -> Lines {
    let state = &index.state;
    let line = |pick: Pick, icon: &'static str, name: &str, is_on: bool| Line {
        pick,
        icon,
        name: name.to_owned(),
        says: String::new(),
        is_on,
        could_be_on: true,
    };
    let mut groups = placement::groups(state);
    groups.extend(used_in.groups_that_differ().cloned());
    let rooms = state.chats.values();
    let rooms = rooms.filter_map(|its| its.group.as_ref());
    let without_one = groups.iter().filter(|group| {
        used_in.has_chats_in(Some(group)) && !used_in.chats && !used_in.has_projects_in(Some(group))
    });
    let rooms: BTreeSet<_> = rooms.chain(without_one).cloned().collect();
    let rooms = rooms.into_iter().map(|group| {
        let (name, is_on) = (
            format!("Chats in {group}"),
            used_in.has_chats_in(Some(&group)),
        );
        line(Pick::ChatsIn(group), crate::icons::CHAT, &name, is_on)
    });
    let chats = line(Pick::Chats, crate::icons::CHAT, "Chats", used_in.chats);
    let mut each: Vec<(&ProjectId, &Project)> = state.projects.iter().collect();
    each.sort_by_key(|(_, its)| its.name.to_lowercase());
    let each = each.into_iter().map(|(id, its)| {
        let is_on = used_in.includes(*id, its);
        line(Pick::Project(*id), crate::icons::PROJECT, &its.name, is_on)
    });
    let together = groups.into_iter().map(|group| {
        let is_on = used_in.has_projects_in(Some(&group));
        line(
            Pick::Group(group.clone()),
            crate::icons::SPACE,
            &group,
            is_on,
        )
    });
    Lines {
        all: Some(line(
            Pick::All,
            crate::icons::PROJECT,
            "All",
            used_in.projects,
        )),
        each: std::iter::once(chats).chain(rooms).chain(each).collect(),
        heading: "Groups",
        together: together.collect(),
    }
}

fn space_projects(index: &Index, group: Option<&String>, linked: &BTreeSet<ProjectId>) -> Lines {
    let each = crate::spaces::linkable(index, group)
        .into_iter()
        .map(|(id, name)| Line {
            pick: Pick::Project(id),
            icon: crate::icons::PROJECT,
            name,
            says: String::new(),
            is_on: linked.contains(&id),
            could_be_on: true,
        })
        .collect();
    Lines {
        all: None,
        each,
        heading: "",
        together: vec![],
    }
}
