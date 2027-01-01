use crate::icons;
use meh_client::{
    extensions::Pages,
    overview::icon_or_puzzle,
    project_icon::{self, ProjectIcon},
    search, sidebar,
    space_icon::{self, SpaceIcon},
};
use meh_link::api::Index;
use meh_phone_api::{
    FoundGroup, FoundItem, FoundMark, FoundMessage, FoundPart, FoundPlace, ProjectIcon as Tile,
    SettingsPage,
};
use meh_proto::{
    id::{ProjectId, SpaceId},
    thread::{State, ThreadTarget},
};
use std::collections::BTreeMap;

pub struct Icons {
    projects: BTreeMap<ProjectId, ProjectIcon>,
    spaces: BTreeMap<SpaceId, SpaceIcon>,
}

impl Icons {
    pub fn of(index: &Index) -> Self {
        Self {
            projects: project_icon::all(&index.state.projects),
            spaces: space_icon::all(&index.spaces),
        }
    }

    pub fn tile(&self, target: ThreadTarget) -> Option<Tile> {
        match target {
            ThreadTarget::Project(id) => self.projects.get(&id).map(icons::of_project),
            ThreadTarget::Space(id) => self.spaces.get(&id).map(icons::of_space),
            ThreadTarget::Chat(_) => Some(Tile::Chat),
        }
    }
}

pub fn groups(
    index: &Index,
    typed: &str,
    looking: &search::Looking,
    now: u64,
    connected: bool,
    can_operate: bool,
) -> Vec<FoundGroup> {
    let pages = match typed.trim().is_empty() {
        true => Pages::default(),
        false => Pages::of(index, None),
    };
    let opens = |of| place_of(index, of, can_operate).is_some();
    let icons = Icons::of(index);
    let groups = search::groups_of(index, typed, looking, &pages, now, opens).into_iter();
    let item = |found: search::Found| {
        let place = place_of(index, found.place, can_operate)?;
        Some(item_of(index, found, place, &icons, connected))
    };
    let groups = groups.map(|group| FoundGroup {
        name: group.name.to_string(),
        found: group.found.into_iter().filter_map(item).collect(),
    });
    groups.collect()
}

fn place_of(index: &Index, of: sidebar::Place, can_operate: bool) -> Option<FoundPlace> {
    use sidebar::{Page, Place};
    Some(match of {
        Place::Thread(id) => FoundPlace::Thread { id },
        Place::Project(id) => FoundPlace::Project { id },
        Place::Artifact(id) => {
            let its = index.artifacts.get(&id);
            let name = its.map_or("Artifact", |its| &its.name).to_owned();
            FoundPlace::Artifact { id, name }
        }
        Place::NewThread if can_operate => FoundPlace::NewThread,
        Place::NewSpace if can_operate => FoundPlace::NewSpace,
        Place::Settings(page) => {
            let page = match page {
                Page::General => SettingsPage::General,
                Page::Devices => SettingsPage::Devices,
                Page::Profiles => SettingsPage::Profiles,
                Page::Connectors => SettingsPage::Connectors,
                Page::Skills => SettingsPage::Skills,
                Page::Extensions => SettingsPage::Extensions,
                _ => return None,
            };
            FoundPlace::Settings { page }
        }
        Place::Profile(id) => FoundPlace::Profile { id },
        Place::Device(id) => FoundPlace::Device { id },
        Place::Connector(id) => FoundPlace::Connector { id: id.to_string() },
        Place::Skills(mark) => {
            let source = meh_client::skills::marked(index, mark)?;
            let from = source.is.from.to_string();
            FoundPlace::SkillSource { from }
        }
        Place::Notifications => FoundPlace::Notifications,
        Place::Extension(project, extension_id, page) => FoundPlace::Page {
            extension_id,
            page,
            project: Some(project),
        },
        Place::PageOfAccount(extension_id, page) => FoundPlace::Page {
            extension_id,
            page,
            project: None,
        },
        _ => return None,
    })
}

fn tile_of(index: &Index, place: sidebar::Place, icons: &Icons) -> Option<Tile> {
    match place {
        sidebar::Place::Project(id) => icons.tile(id.into()),
        sidebar::Place::Thread(id) => {
            let target = index.threads.get(&id)?.target;
            target.space().and_then(|_| icons.tile(target))
        }
        _ => None,
    }
}

fn item_of(
    index: &Index,
    found: search::Found,
    place: FoundPlace,
    icons: &Icons,
    connected: bool,
) -> FoundItem {
    let tile = tile_of(index, found.place, icons);
    let icon = found.icon.as_deref().map(|name| FoundMark::Icon {
        name: icon_or_puzzle(name).to_owned(),
    });
    let mark = tile.map(|icon| FoundMark::Project { icon }).or(icon);
    let state = |state| FoundMark::State {
        state,
        is_working: state == State::Working && connected,
    };
    match found.is {
        search::Is::Elsewhere { kind } => FoundItem {
            place,
            title: found.title,
            mark: mark.unwrap_or_else(|| state(State::Quiet)),
            detail: kind.to_string(),
            age: None,
            is_archived: false,
            message: None,
        },
        search::Is::Thread(its) => FoundItem {
            place,
            title: found.title,
            mark: mark.unwrap_or_else(|| state(its.mark)),
            detail: its.within,
            age: Some(its.age),
            is_archived: its.is_archived,
            message: its.said.as_ref().map(message_of),
        },
    }
}

fn message_of(said: &search::Quoted) -> FoundMessage {
    let parts = said.parts_in_a_row().into_iter();
    let parts = parts.map(|(text, is_found)| FoundPart {
        text: text.to_owned(),
        is_found,
    });
    FoundMessage {
        seq: said.seq,
        words: said.words(),
        icon: said.icon.map(str::to_owned),
        parts: parts.collect(),
    }
}
