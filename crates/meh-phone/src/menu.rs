use meh_client::{filter_threshold::is_many, project_icon::ProjectIcon};
use meh_link::thread_search::score;
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, KeyId, ProfileId, ProjectId},
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

const FRONT: usize = 5;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Mark {
    Project {
        project_icon: meh_phone_api::ProjectIcon,
    },
    Icon {
        icon: String,
    },
    Bars {
        full: usize,
        of: usize,
    },
    Nothing {},
}

impl Mark {
    pub fn icon(name: impl Into<String>) -> Self {
        Self::Icon { icon: name.into() }
    }

    pub fn project(icon: &ProjectIcon) -> Self {
        Self::Project {
            project_icon: crate::icons::of_project(icon),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Pick {
    Project {
        project: ProjectId,
    },
    Device {
        #[serde(default)]
        device: Option<DeviceId>,
    },
    Profile {
        profile: ProfileId,
    },
    Model {
        profile: ProfileId,
        choice: ModelChoice,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub mark: Mark,
    pub name: String,
    pub says: String,
    pub is_refused: bool,
    pub is_chosen: bool,
    pub pick: Pick,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct All {
    pub name: String,
    pub title: &'static str,
    pub search: String,
    pub count: usize,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TurnsOn {
    pub key: KeyId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct List {
    pub name: &'static str,
    pub mark: Mark,
    pub says: String,
    pub rows: Vec<Row>,
    pub all: Option<All>,
    pub lists: Vec<List>,
    pub turns_on: Option<TurnsOn>,
}

pub struct Many {
    pub title: &'static str,
    pub count: usize,
    pub last_used: Vec<Pick>,
}

impl List {
    pub fn new(name: &'static str, mark: Mark, says: String, rows: Vec<Row>) -> Self {
        Self {
            name,
            mark,
            says,
            rows,
            all: None,
            lists: vec![],
            turns_on: None,
        }
    }

    pub fn shortened(mut self, many: &Many) -> Self {
        if !is_many(many.count) {
            return self;
        }
        let used = |row: &Row| many.last_used.iter().position(|pick| *pick == row.pick);
        let mut front = self.rows.clone();
        front.sort_by_key(|row| {
            let used = used(row).unwrap_or(usize::MAX);
            (!row.is_chosen, row.is_refused, used)
        });
        front.truncate(FRONT);
        let mut rows = std::mem::replace(&mut self.rows, front);
        rows.sort_by_cached_key(|row| (!row.is_chosen, row.name.to_lowercase()));
        let each = many.title.to_lowercase();
        self.all = Some(All {
            name: format!("All {each}"),
            title: many.title,
            search: format!("Search {each}"),
            count: many.count,
            rows,
        });
        self
    }

    pub fn has_a_choice(&self) -> bool {
        let has_another = self.rows.iter().any(|row| !row.is_chosen);
        has_another || !self.lists.is_empty() || self.turns_on.is_some()
    }
}

pub fn find(lists: Vec<List>, name: &str, typed: &str) -> Vec<Row> {
    let mut left = lists;
    while let Some(mut list) = left.pop() {
        if list.name != name {
            left.append(&mut list.lists);
            continue;
        }
        let rows = list.all.map_or(list.rows, |all| all.rows).into_iter();
        let found = rows.filter_map(|row| Some((score(typed, &row.name, "")?, row)));
        let mut found: Vec<_> = found.collect();
        found.sort_by_key(|(score, _)| Reverse(*score));
        return found.into_iter().map(|(_, row)| row).collect();
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(count: usize) -> List {
        let ids: Vec<_> = (0..9).map(DeviceId::made_at).collect();
        let device = |at: usize| Pick::Device {
            device: Some(ids[at]),
        };
        let names = ["maximus", "Atlas", "studio", "build-1", "den", "lab"];
        let row = |at: usize| Row {
            mark: Mark::icon("server"),
            name: names
                .get(at)
                .map_or_else(|| format!("office-{at}"), |it| (*it).to_owned()),
            says: String::new(),
            is_refused: at == 1,
            is_chosen: at == 2,
            pick: device(at),
        };
        let rows = (0..count).map(row).collect();
        let many = Many {
            title: "Devices",
            count,
            last_used: vec![device(5), device(2), device(1)],
        };
        List::new("Device", Mark::icon("server"), "studio".to_owned(), rows).shortened(&many)
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|row| &*row.name).collect()
    }

    #[test]
    fn eight_are_all_there_in_the_order_they_came_in() {
        let list = list(8);
        assert_eq!(list.rows.len(), 8);
        assert_eq!(names(&list.rows)[..3], ["maximus", "Atlas", "studio"]);
        assert_eq!(list.all, None);
    }

    #[test]
    fn of_more_than_eight_it_shows_five_you_can_use_with_what_you_use_first() {
        let list = list(9);
        let front = ["studio", "lab", "maximus", "build-1", "den"];
        assert_eq!(names(&list.rows), front);
        let all = list.all.expect("the full screen");
        assert_eq!((&*all.name, all.count), ("All devices", 9));
        assert_eq!(all.search, "Search devices");
        let from_a_to_z = [
            "studio", "Atlas", "build-1", "den", "lab", "maximus", "office-6", "office-7",
            "office-8",
        ];
        assert_eq!(names(&all.rows), from_a_to_z);
    }

    #[test]
    fn a_search_goes_through_all_of_them_also_in_a_list_within_a_list() {
        let mark = Mark::icon("agent-claude");
        let mut model = List::new("Model", mark, String::new(), vec![]);
        model.lists = vec![list(9)];
        let found = |typed| {
            let found = find(vec![model.clone()], "Device", typed);
            names(&found).join(" ")
        };
        assert_eq!(found("la"), "lab Atlas");
        assert_eq!(found("office 8"), "office-8");
        assert_eq!(found("nowhere"), "");
        assert_eq!(found(" ").split(' ').count(), 9);
    }
}
