use crate::{
    compose,
    words::{self, Room},
};
use meh_link::api::{Index, agents::Offered};
use meh_proto::{event::ModelChoice, id::ProfileId, profile::Model};

const SHORT: usize = 6;
const MOST_UP_FRONT: usize = 8;
const MOST_NAMED: usize = 2;

pub const NOT_LISTED_YET: &str = "The agent hasn't listed its models yet.";

#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub model: Model,
    pub choice: ModelChoice,
    pub room: Room,
    pub only_on: String,
    pub lost_effort: Option<String>,
    pub is_chosen: bool,
}

impl Offer {
    pub fn effort_changed(&self) -> Option<String> {
        let lost = self.lost_effort.as_ref()?;
        let now = self.choice.effort.as_deref();
        let now = now.map_or_else(|| "its default".to_owned(), in_words);
        Some(format!(
            "{} has no {lost} effort, so it's on {now}.",
            self.model.name
        ))
    }

    pub fn aside(&self, now_ms: u64) -> String {
        let both = [self.room.say(now_ms), self.only_on.clone()];
        let both = both.into_iter().filter(|words| !words.is_empty());
        both.collect::<Vec<_>>().join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effort {
    pub name: String,
    pub choice: ModelChoice,
    pub is_usual: bool,
    pub is_chosen: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    pub front: Vec<Offer>,
    pub more: Vec<Offer>,
    pub efforts: Vec<Effort>,
}

impl Menu {
    pub fn of(
        index: &Index,
        offered: Vec<Offered>,
        profile: ProfileId,
        chosen: &ModelChoice,
        now_ms: u64,
    ) -> Self {
        let readings = index.quotas.get(&profile).map_or(&[][..], |all| all);
        let its = offered.iter().find(|its| its.model.id == chosen.model);
        let efforts = its.map_or(vec![], |its| efforts(&its.model, chosen));
        let offers = offered.into_iter().map(|its| Offer {
            choice: switched(&its.model, chosen),
            room: Room::of_model(&its.model, readings, now_ms),
            only_on: its.only_on.map_or_else(String::new, |on| {
                let mut names: Vec<_> = on.iter().map(|id| compose::name(index, *id)).collect();
                names.sort();
                some_of(&names)
            }),
            lost_effort: lost_effort(&its.model, chosen),
            is_chosen: its.model.id == chosen.model,
            model: its.model,
        });
        let (front, more) = up_front_and_more(offers.collect());
        Self {
            front,
            more,
            efforts,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.front.is_empty() && self.more.is_empty()
    }
}

fn some_of(names: &[String]) -> String {
    match names {
        [first, rest @ ..] if names.len() > MOST_NAMED => {
            format!("{first} and {} more", rest.len())
        }
        names => names.join(" and "),
    }
}

fn switched(to: &Model, from: &ModelChoice) -> ModelChoice {
    let effort = match to.id == from.model {
        true => from.effort.clone(),
        false => to.effort(from.effort.as_deref()),
    };
    ModelChoice {
        model: to.id.clone(),
        effort,
    }
}

fn in_words(effort: &str) -> String {
    words::effort_name(effort).to_lowercase()
}

fn lost_effort(to: &Model, from: &ModelChoice) -> Option<String> {
    let was = from.effort.as_ref()?;
    let lost = to.id != from.model && !to.efforts.is_empty() && !to.efforts.contains(was);
    lost.then(|| in_words(was))
}

fn efforts(model: &Model, chosen: &ModelChoice) -> Vec<Effort> {
    if model.efforts.is_empty() {
        return vec![];
    }
    let usual = model.default_effort.as_ref();
    let now = chosen.effort.as_ref().or(usual);
    let effort = |name: String, effort: Option<&String>| Effort {
        name,
        choice: ModelChoice {
            model: model.id.clone(),
            effort: effort.cloned(),
        },
        is_usual: effort.is_some() && effort == usual,
        is_chosen: effort == now,
    };
    let unsaid = usual.is_none().then(|| effort("Default".into(), None));
    let said = model.efforts.iter();
    let said = said.map(|its| effort(words::effort_name(its), Some(its)));
    unsaid.into_iter().chain(said).collect()
}

fn up_front_and_more(offers: Vec<Offer>) -> (Vec<Offer>, Vec<Offer>) {
    if offers.len() <= SHORT {
        return (offers, vec![]);
    }
    let mut room = MOST_UP_FRONT;
    offers.into_iter().partition(|offer| {
        let fits = room > 0 && !offer.model.is_older;
        room -= usize::from(fits);
        fits
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_proto::id::DeviceId;

    const NOW: u64 = 1_797_300_000_000;

    pub fn model(name: &str) -> Offered {
        let model = Model {
            id: name.to_lowercase(),
            name: name.to_owned(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: false,
            is_older: false,
        };
        Offered {
            model,
            only_on: None,
        }
    }

    pub fn chosen(model: &str, effort: Option<&str>) -> ModelChoice {
        ModelChoice {
            model: model.into(),
            effort: effort.map(str::to_owned),
        }
    }

    fn menu(offered: Vec<Offered>, chosen: &ModelChoice) -> Menu {
        let bench = Bench::new();
        Menu::of(&bench.index, offered, ProfileId::made_at(1), chosen, NOW)
    }

    fn split(names: &[&str], is_older: impl Fn(&str) -> bool) -> [Vec<String>; 2] {
        let offered = names.iter().map(|name| {
            let mut offered = model(name);
            offered.model.is_older = is_older(name);
            offered
        });
        let menu = menu(offered.collect(), &chosen("default", None));
        [menu.front, menu.more].map(|all| all.into_iter().map(|its| its.model.name).collect())
    }

    #[test]
    fn what_its_agent_calls_older_isnt_up_front() {
        let names = ["a", "b", "c", "d", "e", "f", "g"];
        let [front, more] = split(&names, |name| ["b", "g"].contains(&name));
        assert_eq!(front, ["a", "c", "d", "e", "f"]);
        assert_eq!(more, ["b", "g"]);
    }

    #[test]
    fn every_model_is_somewhere_also_from_a_mehd_that_doesnt_say_whats_older() {
        let names: Vec<_> = ('a'..='k').map(|name| name.to_string()).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let [front, more] = split(&names, |_| false);
        assert_eq!(front, names[..8]);
        assert_eq!(more, names[8..]);
    }

    #[test]
    fn a_short_list_stays_whole() {
        let names = ["Opus 5.5", "Opus 5", "Opus 4.8"];
        let [front, more] = split(&names, |name| name != "Opus 5.5");
        assert_eq!(front, names);
        assert!(more.is_empty());
    }

    #[test]
    fn a_model_says_which_devices_have_it_only_when_not_all_do() {
        let mut bench = Bench::new();
        let ids = [3, 2, 1].map(DeviceId::made_at);
        for (id, name) in ids.iter().zip(["lab", "atlas", "gpu-01"]) {
            let device = serde_json::json!({
                "name": name, "kind": "computer",
                "key": meh_link::keys::DeviceKey::generate().public(),
            });
            let device = serde_json::from_value(device).unwrap();
            bench.index.state.devices.insert(*id, device);
        }
        let on = |many: usize| {
            let only_on = Some(ids[..many].iter().copied().collect());
            let offered = Offered {
                only_on,
                ..model("Opus")
            };
            let of = ProfileId::made_at(1);
            let menu = Menu::of(&bench.index, vec![offered], of, &chosen("opus", None), NOW);
            menu.front[0].aside(NOW)
        };
        assert_eq!(on(1), "lab");
        assert_eq!(on(2), "atlas and lab");
        assert_eq!(on(3), "atlas and 2 more");
        let everywhere = menu(vec![model("Opus")], &chosen("opus", None));
        assert_eq!(everywhere.front[0].aside(NOW), "");
    }

    fn with_efforts(name: &str, efforts: &[&str], usual: Option<&str>) -> Offered {
        let mut offered = model(name);
        offered.model.efforts = efforts.iter().map(ToString::to_string).collect();
        offered.model.default_effort = usual.map(str::to_owned);
        offered
    }

    fn levels(usual: Option<&str>, now: Option<&str>) -> Vec<(String, bool, bool)> {
        let opus = with_efforts("Opus", &["low", "xhigh"], usual);
        let menu = menu(vec![opus], &chosen("opus", now));
        let all = menu.efforts.into_iter();
        all.map(|its| (its.name, its.is_usual, its.is_chosen))
            .collect()
    }

    #[test]
    fn effort_can_go_back_to_what_the_agent_usually_does() {
        let line = |name: &str, is_usual, is_chosen| (name.to_owned(), is_usual, is_chosen);
        let unsaid = [
            line("Default", false, true),
            line("Low", false, false),
            line("Extra high", false, false),
        ];
        assert_eq!(levels(None, None), unsaid);
        assert!(levels(None, Some("xhigh"))[2].2);
        let said = [line("Low", true, true), line("Extra high", false, false)];
        assert_eq!(levels(Some("low"), None), said);
    }

    #[test]
    fn picking_a_model_keeps_the_effort_if_it_has_that() {
        let all = vec![
            with_efforts("Opus", &["low", "max"], Some("low")),
            with_efforts("Sonnet", &["low", "high"], Some("high")),
            with_efforts("Haiku", &["low", "max"], None),
            model("Nano"),
        ];
        let menu = menu(all, &chosen("opus", Some("max")));
        let said: Vec<_> = menu.front.iter().map(Offer::effort_changed).collect();
        let lost = "Sonnet has no max effort, so it's on high.".to_owned();
        assert_eq!(said, [None, Some(lost), None, None]);
        let choices: Vec<_> = menu.front.into_iter().map(|its| its.choice).collect();
        let expected = [
            chosen("opus", Some("max")),
            chosen("sonnet", Some("high")),
            chosen("haiku", Some("max")),
            chosen("nano", None),
        ];
        assert_eq!(choices, expected);
    }

    #[test]
    fn an_effort_without_a_default_to_fall_back_to_says_so() {
        let all = vec![with_efforts("Opus", &["low"], None)];
        let menu = menu(all, &chosen("sonnet", Some("xhigh")));
        assert_eq!(
            menu.front[0].effort_changed().as_deref(),
            Some("Opus has no extra high effort, so it's on its default.")
        );
    }

    #[test]
    fn a_choice_nobody_lists_has_no_efforts() {
        let menu = menu(vec![model("Opus")], &chosen("gone", Some("low")));
        assert_eq!(menu.efforts, []);
        assert!(menu.front.iter().all(|its| !its.is_chosen));
        assert!(Menu::default().is_empty());
    }
}
