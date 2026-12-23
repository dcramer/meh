#[cfg(test)]
mod tests;

use crate::{
    extensions::devices::{Where, needs},
    find::is_many,
    skills::Chosen,
    system::{System, device_icon},
};
use meh_link::{
    api::{Index, extensions::RunsOn},
    place,
    shared::{Project, UsedIn},
};
use meh_proto::{
    extension::ExtensionId,
    id::{DeviceId, ProjectId},
};
use std::collections::BTreeSet;

const LIKELY: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    RunsOn(ExtensionId, RunsOn),
    UsedIn(UsedIn),
    Skills(Chosen),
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
            Self::RunsOn(id, runs_on) => runs_on.words(&index.state, needs(index, *id)),
            Self::UsedIn(used_in) => used_in.words(&index.state),
            Self::Skills(chosen) => chosen.words(index),
        }
    }

    pub fn searches(&self) -> &'static str {
        match self {
            Self::RunsOn(..) => "Search devices and tags",
            Self::UsedIn(_) => "Search projects",
            Self::Skills(_) => "Search skills",
        }
    }

    fn may_be_nothing(&self) -> bool {
        matches!(self, Self::Skills(_))
    }

    fn flip(&mut self, index: &Index, pick: &Pick, on: bool) {
        match (self, pick) {
            (Self::RunsOn(_, its), Pick::All) => its.turn_every(on),
            (Self::RunsOn(_, its), Pick::Tag(tag)) => its.turn_tag(tag, on),
            (Self::RunsOn(_, its), Pick::Device(id)) => place::turn_device(index, its, *id, on),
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
            _ => {}
        }
    }

    fn lines(&self, index: &Index) -> Lines {
        match self {
            Self::RunsOn(id, runs_on) => devices(index, *id, runs_on),
            Self::UsedIn(used_in) => projects(index, used_in),
            Self::Skills(chosen) => chosen.lines(index),
        }
    }

    fn differs(&self, index: &Index, pick: &Pick) -> bool {
        match (self, pick) {
            (Self::RunsOn(_, its), Pick::Tag(tag)) => {
                its.tags(true).chain(its.tags(false)).any(|it| it == tag)
            }
            (Self::RunsOn(_, its), Pick::Device(id)) => its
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
    pub fn new(index: &Index, was: Choice) -> Self {
        let mut opened = was.clone();
        if let Choice::RunsOn(id, runs_on) = &mut opened
            && let Some(needs) = needs(index, *id)
            && *runs_on == RunsOn::tagged(needs.tag().to_owned())
        {
            *runs_on = RunsOn::EVERY;
        }
        Self {
            was,
            now: opened.clone(),
            opened,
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

fn devices(index: &Index, id: ExtensionId, runs_on: &RunsOn) -> Lines {
    let Some(its) = Where::of(index, id) else {
        return Lines::default();
    };
    let needs = needs(index, id);
    let all = Line {
        pick: Pick::All,
        icon: "server",
        name: needs
            .map_or("All devices", |needs| needs.every())
            .to_owned(),
        says: String::new(),
        is_on: runs_on.every,
        could_be_on: true,
    };
    let each = its.devices.into_iter().map(|device| {
        let could_be_on = device.ticked.is_some();
        let is_on = could_be_on && place::would_be_chosen(index, runs_on, device.id);
        let says = match device.says.words {
            words if is_on && words != "Ready" || !could_be_on => words,
            _ => String::new(),
        };
        Line {
            pick: Pick::Device(device.id),
            icon: device_icon(index, device.id, System::of(index, device.id)),
            name: device.name,
            says,
            is_on,
            could_be_on,
        }
    });
    let mut tags = its.tags;
    let chosen = runs_on.tags(true).chain(runs_on.tags(false));
    tags.extend(chosen.cloned());
    tags.retain(|tag| needs.is_none_or(|needs| needs.tag() != tag));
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

fn projects(index: &Index, used_in: &UsedIn) -> Lines {
    let state = &index.state;
    let line = |pick: Pick, icon: &'static str, name: &str, is_on: bool| Line {
        pick,
        icon,
        name: name.to_owned(),
        says: String::new(),
        is_on,
        could_be_on: true,
    };
    let mut groups = place::groups(state);
    groups.extend(used_in.groups_that_differ().cloned());
    let rooms = state.projects.values().filter(|its| its.is_for_chats);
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
        line(Pick::ChatsIn(group), "message-circle", &name, is_on)
    });
    let chats = line(Pick::Chats, "message-circle", "Chats", used_in.chats);
    let mut each: Vec<(&ProjectId, &Project)> = state.real_projects().collect();
    each.sort_by_key(|(_, its)| its.name.to_lowercase());
    let each = each.into_iter().map(|(id, its)| {
        let is_on = used_in.includes(*id, its);
        line(Pick::Project(*id), "folder", &its.name, is_on)
    });
    let together = groups.into_iter().map(|group| {
        let is_on = used_in.has_projects_in(Some(&group));
        line(Pick::Group(group.clone()), "layers", &group, is_on)
    });
    Lines {
        all: Some(line(Pick::All, "folder", "All", used_in.projects)),
        each: std::iter::once(chats).chain(rooms).chain(each).collect(),
        heading: "Groups",
        together: together.collect(),
    }
}
