use crate::{
    menu::{self, List, Many, Mark, Pick, Row, TurnsOn},
    new_thread::profile_list,
};
use meh_client::{
    client_state::ClientState,
    compose::{self, Start},
    formatting,
    harness::agent_icon,
    models::{Effort, Menu, NOT_LISTED_YET, Offer},
    now_ms,
};
use meh_link::{
    api::{Index, Listed, agents},
    placement::needs_a_model,
};
use meh_proto::{
    event::ModelChoice,
    id::{ProfileId, SpaceId, ThreadId},
};
use serde_json::{Map, Value, json};

#[derive(Default)]
pub struct Models {
    told: Value,
}

impl Models {
    pub fn news(&mut self, board: &ClientState) -> Option<Value> {
        let said = of_threads(board);
        if self.told == said {
            return None;
        }
        self.told.clone_from(&said);
        Some(said)
    }
}

pub const MODEL: &str = "Model";
const MORE: &str = "More models";

pub fn says(index: &Index, profile: ProfileId, chosen: &ModelChoice) -> String {
    let name = formatting::model(index, profile, &chosen.model);
    let effort = chosen.effort.as_deref().map(formatting::effort_name);
    [Some(name), effort]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn list(
    index: &Index,
    profile: ProfileId,
    chosen: &ModelChoice,
    offered: Vec<agents::Offered>,
) -> List {
    let now = now_ms();
    let harness = index.state.profiles.get(&profile).map(|its| its.harness);
    let logo = Mark::icon(harness.map_or_else(|| meh_client::icons::DEVICE.to_owned(), agent_icon));
    if let Some(key) = needs_a_model(index, profile) {
        let name = index.state.key_name(key);
        return List {
            turns_on: Some(TurnsOn { key, name }),
            ..List::new(MODEL, logo, "Choose models".to_owned(), vec![])
        };
    }
    let menu = Menu::of(index, offered, profile, chosen, now);
    let pick = |choice| Pick::Model { profile, choice };
    let row = |offer: Offer| {
        let lost = offer.lost_effort.as_ref();
        let lost = lost.map(|lost| format!("No {lost} effort"));
        let says = [Some(offer.aside(now)).filter(|it| !it.is_empty()), lost];
        Row {
            mark: logo.clone(),
            says: says.into_iter().flatten().collect::<Vec<_>>().join(". "),
            is_refused: false,
            is_chosen: offer.is_chosen,
            pick: pick(offer.choice),
            name: offer.model.name,
        }
    };
    let name = formatting::model(index, profile, &chosen.model);
    let mut front: Vec<_> = menu.front.into_iter().map(row).collect();
    let more: Vec<_> = menu.more.into_iter().map(row).collect();
    if front.is_empty() && more.is_empty() {
        front.push(Row {
            mark: logo.clone(),
            name,
            says: NOT_LISTED_YET.to_owned(),
            is_refused: false,
            is_chosen: true,
            pick: pick(chosen.clone()),
        });
    }
    let says = says(index, profile, chosen);
    let mut model = List::new(MODEL, logo.clone(), says, front);
    if !more.is_empty() {
        let says = more.iter().find(|row| row.is_chosen);
        let says = says.map_or_else(String::new, |row| row.name.clone());
        let more = List::new(MORE, logo, says, more);
        model.lists.push(more);
    }
    let efforts = efforts(menu.efforts, pick);
    model
        .lists
        .extend(efforts.filter(|list| list.rows.len() > 1));
    model
}

fn efforts(all: Vec<Effort>, pick: impl Fn(ModelChoice) -> Pick) -> Option<List> {
    let of = all.iter().filter(|it| it.choice.effort.is_some()).count();
    let without = all.len() - of;
    let rows = all.into_iter().enumerate().map(|(at, effort)| Row {
        mark: Mark::Bars {
            full: (at + 1).saturating_sub(without),
            of,
        },
        name: effort.name,
        says: if effort.is_usual { "Default" } else { "" }.to_owned(),
        is_refused: false,
        is_chosen: effort.is_chosen,
        pick: pick(effort.choice),
    });
    let rows: Vec<_> = rows.collect();
    let now = rows.iter().find(|row| row.is_chosen).or(rows.first())?;
    let (mark, says) = (now.mark.clone(), now.name.clone());
    Some(List::new("Effort", mark, says, rows))
}

pub fn find(
    index: &Index,
    thread: ThreadId,
    start: Option<(SpaceId, Start)>,
    list: &str,
    typed: &str,
) -> Vec<Row> {
    let listed = index.threads.get(&thread);
    let of_thread = || listed.map(|listed| of_thread(index, listed));
    let its = match start {
        Some((space, start)) => of_empty_space(index, space, &start),
        None => of_thread(),
    };
    menu::find(its.into_iter().collect(), list, typed)
}

fn of_empty_space(index: &Index, space: SpaceId, start: &Start) -> Option<List> {
    let (profile, now) = (start.profile?, now_ms());
    let choice = compose::space::choice(index, space, start)?;
    let offered = compose::space::offered(index, space, start);
    let mut its = of_choice(index, profile, &choice, offered);
    let (candidates, _) = compose::space::candidates(index, space, now);
    let profiles = profile_list(index, candidates, profile, now);
    if profiles.has_a_choice() {
        its.lists.insert(0, profiles);
    }
    Some(its)
}

fn of_thread(index: &Index, listed: &Listed) -> List {
    let (profile, choice) = (listed.summary.profile, &listed.summary.choice);
    let offered = agents::offered_on(index, listed.worker, profile);
    of_choice(index, profile, choice, offered)
}

fn of_choice(
    index: &Index,
    profile: ProfileId,
    choice: &ModelChoice,
    offered: Vec<agents::Offered>,
) -> List {
    let mut its = list(index, profile, choice, offered);
    its.mark = Mark::icon("cpu");
    without_marks(&mut its.rows);
    let mut every = its.rows.clone();
    let (more, mut lists): (Vec<_>, Vec<_>) = its.lists.into_iter().partition(|it| it.name == MORE);
    for mut more in more {
        more.mark = Mark::Nothing {};
        without_marks(&mut more.rows);
        every.extend(more.rows.iter().cloned());
        let mut more = shortened(more);
        if let Some(all) = &mut more.all {
            all.count = every.len();
            all.rows.clone_from(&every);
        }
        lists.push(more);
    }
    shortened(List { lists, ..its })
}

fn without_marks(rows: &mut [Row]) {
    for row in rows {
        row.mark = Mark::Nothing {};
    }
}

fn shortened(list: List) -> List {
    let many = Many {
        title: "Models",
        count: list.rows.len(),
        last_used: vec![],
    };
    list.shortened(&many)
}

fn of_threads(board: &ClientState) -> Value {
    let index = &*board.index;
    let mut menus: Vec<List> = vec![];
    let mut known: Vec<&Listed> = vec![];
    let mut threads = Map::new();
    let open = index.threads.iter();
    for (id, listed) in open.filter(|(_, listed)| listed.summary.archived.is_none()) {
        if let Some((space, start)) = board.space_start(*id) {
            let menu = of_empty_space(index, space, &start);
            if let Some(menu) = menu.filter(List::has_a_choice) {
                threads.insert(id.to_string(), menus.len().into());
                menus.push(menu);
            }
            continue;
        }
        let has_same = |other: &&Listed| {
            other.worker == listed.worker
                && other.summary.profile == listed.summary.profile
                && other.summary.choice == listed.summary.choice
        };
        let at = known.iter().position(has_same).unwrap_or_else(|| {
            menus.push(of_thread(index, listed));
            known.push(listed);
            menus.len() - 1
        });
        if menus[at].has_a_choice() {
            threads.insert(id.to_string(), at.into());
        }
    }
    json!({"heard": "models", "menus": menus, "threads": threads})
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::client_state::Stores;
    use meh_link::api::agents::{ModelsOf, Offered};
    use meh_proto::id::{DeviceId, ProjectId, ThreadId};

    fn board(index: &Index) -> ClientState {
        let (mut board, _) = ClientState::new(Stores::memory());
        board.index.beneath(|its| its.clone_from(index));
        board
    }

    fn thread(worker: DeviceId, profile: ProfileId, archived: bool) -> Listed {
        let summary = json!({
            "seq": 1, "title": "t", "profile": profile,
            "choice": {"model": "opus", "effort": "xhigh"}, "parent": null, "running": false,
            "question": null, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null,
            "archived": archived.then_some("by_hand"),
            "usage": meh_proto::event::Usage::default(), "last_active_ms": 0,
        });
        Listed::new(
            worker,
            ProjectId::made_at(1),
            serde_json::from_value(summary).expect("a summary"),
        )
    }

    fn offered(id: &str, name: &str, only_on: Option<DeviceId>) -> Offered {
        let mut said = json!({
            "id": id, "name": name, "description": "", "efforts": ["low", "xhigh"],
            "default_effort": "low", "is_default": false,
        });
        if let Some(only_on) = only_on {
            said["only_on"] = json!([only_on]);
        }
        serde_json::from_value(said).expect("a model")
    }

    #[test]
    fn a_thread_offers_what_its_device_has_and_says_it_once() {
        let mut index = Index::default();
        let (atlas, lab, of) = (
            DeviceId::made_at(1),
            DeviceId::made_at(2),
            ProfileId::made_at(1),
        );
        let ids = [1, 2, 3, 4].map(ThreadId::made_at);
        let on = [(atlas, false), (atlas, false), (lab, false), (lab, true)];
        for (id, (worker, archived)) in ids.iter().zip(on) {
            index.threads.insert(*id, thread(worker, of, archived));
        }
        let mut models = Models::default();
        let said = models.news(&board(&index)).expect("it's new");
        assert_eq!(said["threads"], json!({}), "nothing to choose yet");
        assert_eq!(said["menus"][0]["rows"][0]["says"], NOT_LISTED_YET);
        assert_eq!(models.news(&board(&index)), None, "nothing changed");

        let its = ModelsOf {
            said_by: [atlas, lab].into(),
            all: vec![
                offered("opus", "Opus 5.5", None),
                offered("early", "Early", Some(lab)),
            ],
        };
        index.models.insert(of, its);
        let said = models.news(&board(&index)).expect("it changed");
        let threads = &said["threads"];
        assert_eq!(threads[ids[0].to_string()], threads[ids[1].to_string()]);
        assert_eq!(threads.as_object().expect("threads").len(), 3, "{threads}");
        let of = |id: ThreadId| {
            let at = threads[id.to_string()].as_u64().expect("a menu") as usize;
            said["menus"][at].clone()
        };
        let names = |menu: &Value| {
            let all = menu["rows"].as_array().expect("models").iter();
            all.map(|it| it["name"].as_str().expect("a name").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&of(ids[0])), ["Opus 5.5"]);
        let menu = of(ids[2]);
        assert_eq!(names(&menu), ["Opus 5.5", "Early"]);
        assert_eq!(menu["says"], "Opus 5.5 Extra high");
        assert_eq!(menu["rows"][0]["is_chosen"], true);
        let early = json!({"model": "early", "effort": "xhigh"});
        assert_eq!(menu["rows"][1]["pick"]["choice"], early);
        let lists = menu["lists"].as_array().expect("lists");
        assert_eq!(lists.len(), 1, "its profile can't change");
        let effort = &lists[0];
        assert_eq!(
            (&effort["name"], &effort["says"]),
            (&json!("Effort"), &json!("Extra high"))
        );
        let low = &effort["rows"][0];
        assert_eq!(low["mark"], json!({"full": 1, "of": 2}));
        assert_eq!(
            (&low["says"], &low["is_chosen"]),
            (&json!("Default"), &json!(false))
        );
        assert_eq!(effort["rows"][1]["is_chosen"], true);
        assert_eq!(menu["mark"], json!({"icon": "cpu"}));
        assert_eq!(menu["rows"][0]["mark"], json!({}));
    }

    #[test]
    fn a_threads_many_older_models_have_a_search_through_all_of_them() {
        let (device, profile, id) = (
            DeviceId::made_at(1),
            ProfileId::made_at(1),
            ThreadId::made_at(1),
        );
        let mut index = Index::default();
        index.threads.insert(id, thread(device, profile, false));
        let older = |at: usize| {
            let mut its = offered(&format!("old-{at}"), &format!("Old {at}"), None);
            its.model.is_older = true;
            its
        };
        let its = ModelsOf {
            said_by: [device].into(),
            all: std::iter::once(offered("opus", "Opus 5.5", None))
                .chain((1..=9).map(older))
                .collect(),
        };
        index.models.insert(profile, its);
        let said = Models::default().news(&board(&index)).expect("it's new");
        let lists = &said["menus"][0]["lists"];
        assert_eq!(lists[0]["name"], "Effort", "the usual change comes first");
        let more = &lists[1];
        assert_eq!((&more["name"], &more["mark"]), (&json!(MORE), &json!({})));
        assert_eq!(more["rows"].as_array().expect("rows").len(), 5);
        assert_eq!(more["all"]["name"], "All models");
        assert_eq!(more["all"]["count"], 10);
        let found = |typed| {
            let rows = find(&index, id, None, MORE, typed).into_iter();
            rows.map(|row| row.name).collect::<Vec<_>>()
        };
        assert_eq!(found("opus"), ["Opus 5.5"]);
        assert_eq!(found("old 7"), ["Old 7"]);
        assert_eq!(find(&index, ThreadId::made_at(9), None, MORE, ""), []);
    }
}
