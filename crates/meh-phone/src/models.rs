use meh_client::{
    models::{Effort, Menu, NOT_LISTED_YET, Offer},
    now_ms, words,
};
use meh_link::api::{Index, Listed, agents};
use meh_proto::{event::ModelChoice, id::ProfileId};
use serde_json::{Map, Value, json};

#[derive(Default)]
pub struct Models {
    told: Value,
}

impl Models {
    pub fn news(&mut self, index: &Index) -> Option<Value> {
        let said = of_threads(index);
        if self.told == said {
            return None;
        }
        self.told.clone_from(&said);
        Some(said)
    }
}

pub struct Of {
    pub profile: ProfileId,
    pub name: Option<String>,
    pub refused: Option<&'static str>,
    pub offered: Vec<agents::Offered>,
    pub usual: ModelChoice,
}

pub fn menu(index: &Index, profile: ProfileId, chosen: &ModelChoice, all: Vec<Of>) -> Value {
    let now = now_ms();
    let mut efforts = vec![];
    let sections = all.into_iter().map(|of| {
        let is_on = of.profile == profile;
        let menu = Menu::of(index, of.offered, of.profile, chosen, now);
        if is_on {
            efforts = menu.efforts;
        }
        let offer = |offer: Offer| {
            let lost = offer.lost_effort.as_ref();
            let lost = lost.map(|lost| format!("No {lost} effort"));
            let about = [Some(offer.aside(now)).filter(|it| !it.is_empty()), lost];
            json!({
                "name": offer.model.name,
                "about": about.into_iter().flatten().collect::<Vec<_>>().join(". "),
                "chosen": is_on && offer.is_chosen,
                "choice": offer.choice,
            })
        };
        let mut front: Vec<_> = menu.front.into_iter().map(offer).collect();
        let more: Vec<_> = menu.more.into_iter().map(offer).collect();
        if front.is_empty() && more.is_empty() {
            front.push(json!({
                "name": words::model(index, of.profile, &of.usual.model),
                "about": NOT_LISTED_YET,
                "chosen": is_on,
                "choice": of.usual,
            }));
        }
        json!({
            "profile": of.profile,
            "name": of.name,
            "refused": of.refused,
            "front": front,
            "more": more,
        })
    });
    let sections: Vec<_> = sections.collect();
    let effort = |effort: Effort| {
        json!({
            "name": effort.name,
            "about": if effort.is_usual { "Default" } else { "" },
            "chosen": effort.is_chosen,
            "choice": effort.choice,
        })
    };
    json!({
        "profile": profile,
        "name": words::model(index, profile, &chosen.model),
        "effort": chosen.effort.as_deref().map(words::effort_name),
        "said": words::choice(index, profile, chosen),
        "sections": sections,
        "efforts": efforts.into_iter().map(effort).collect::<Vec<_>>(),
    })
}

fn of_threads(index: &Index) -> Value {
    let mut menus: Vec<Value> = vec![];
    let mut known: Vec<(&Listed, usize)> = vec![];
    let mut threads = Map::new();
    let open = index.threads.iter();
    for (id, listed) in open.filter(|(_, listed)| listed.summary.archived.is_none()) {
        let has_same = |other: &Listed| {
            other.worker == listed.worker
                && other.summary.profile == listed.summary.profile
                && other.summary.choice == listed.summary.choice
        };
        let same = known.iter().find(|(other, _)| has_same(other));
        let at = same.map(|(_, at)| *at).unwrap_or_else(|| {
            let (profile, choice) = (listed.summary.profile, &listed.summary.choice);
            let offered = agents::offered_on(index, listed.worker, profile);
            let of = Of {
                profile,
                name: None,
                refused: None,
                offered,
                usual: choice.clone(),
            };
            menus.push(menu(index, profile, choice, vec![of]));
            known.push((listed, menus.len() - 1));
            menus.len() - 1
        });
        threads.insert(id.to_string(), at.into());
    }
    json!({"heard": "models", "menus": menus, "threads": threads})
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::agents::{ModelsOf, Offered};
    use meh_proto::id::{DeviceId, ProjectId, ThreadId};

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
        let said = models.news(&index).expect("it's new");
        let unlisted = &said["menus"][0]["sections"][0]["front"];
        let opus = json!({"model": "opus", "effort": "xhigh"});
        let only = json!([
            {"name": "Opus", "about": NOT_LISTED_YET, "chosen": true, "choice": opus},
        ]);
        assert_eq!(unlisted, &only);
        assert_eq!(said["menus"][0]["said"], "Opus, extra high effort");
        assert_eq!(models.news(&index), None, "nothing changed");

        let its = ModelsOf {
            said_by: [atlas, lab].into(),
            all: vec![
                offered("opus", "Opus 5.5", None),
                offered("early", "Early", Some(lab)),
            ],
        };
        index.models.insert(of, its);
        let said = models.news(&index).expect("it changed");
        let threads = &said["threads"];
        assert_eq!(threads[ids[0].to_string()], threads[ids[1].to_string()]);
        assert_eq!(threads.as_object().expect("threads").len(), 3, "{threads}");
        let of = |id: ThreadId| {
            let at = threads[id.to_string()].as_u64().expect("a menu") as usize;
            said["menus"][at].clone()
        };
        let names = |menu: &Value| {
            let all = menu["sections"][0]["front"]
                .as_array()
                .expect("models")
                .iter();
            all.map(|it| it["name"].as_str().expect("a name").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&of(ids[0])), ["Opus 5.5"]);
        assert_eq!(names(&of(ids[2])), ["Opus 5.5", "Early"]);
        let menu = of(ids[2]);
        let section = &menu["sections"][0];
        assert_eq!(section["name"], Value::Null, "it has one profile");
        assert_eq!(section["front"][0]["chosen"], true);
        let early = json!({"model": "early", "effort": "xhigh"});
        assert_eq!(section["front"][1]["choice"], early);
        let efforts = json!([
            {"name": "Low", "about": "Default", "chosen": false,
             "choice": {"model": "opus", "effort": "low"}},
            {"name": "Extra high", "about": "", "chosen": true,
             "choice": {"model": "opus", "effort": "xhigh"}},
        ]);
        assert_eq!(menu["efforts"], efforts);
    }
}
