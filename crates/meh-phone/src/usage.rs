use crate::keys;
use meh_client::{
    board::Board,
    harness::agent_icon,
    limits::{self, LOW, Limits},
    provider_keys::listed,
    query::{LiveQuery, Shows},
    usage::{self, DAYS_SHOWN, EachDayKept, Used},
    words,
};
use meh_link::{
    api::{Index, profiles::Room, usage::UsageKept},
    shared::Profile,
};
use meh_proto::id::{DeviceId, ProfileId};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, slice};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum ShownBy {
    Page,
    Profile,
    Sheet,
    Menu,
}

#[derive(Default)]
pub struct Usage {
    shown_by: BTreeSet<ShownBy>,
    kept: Option<LiveQuery<EachDayKept>>,
}

impl Usage {
    pub fn is_shown(&mut self, board: &Board, by: ShownBy, on: bool) {
        let _ = match on {
            true => self.shown_by.insert(by),
            false => self.shown_by.remove(&by),
        };
        if self.shown_by.is_empty() {
            self.kept = None;
        } else if self.kept.is_none() {
            self.kept = Some(board.shows(EachDayKept));
        }
    }

    pub fn looks_again(&self) {
        if let Some(kept) = &self.kept {
            kept.asks_again();
        }
    }

    pub fn news(&self, index: &Index, is_looked_at: bool, now: u64) -> Option<Value> {
        let kept = self.kept.as_ref()?;
        Some(said(index, &kept.seen(is_looked_at), now))
    }
}

fn said(index: &Index, shown: &Shows<UsageKept>, now: u64) -> Value {
    let known = shown.here().map(|its| &**its);
    let profiles = listed(&index.state);
    let used: Vec<_> = profiles
        .iter()
        .filter_map(|(id, _)| Some(usage::used(index, known?, *id, now)))
        .collect();
    let in_all = |tokens: String, uncounted: &BTreeSet<DeviceId>| match (known, shown.why_not()) {
        (Some(_), _) => {
            let all = match usage::without(&names(index, uncounted)) {
                Some(without) => format!("{tokens}, without {without}"),
                None => tokens,
            };
            match shown.as_of() {
                Some(as_of) => format!("{as_of}: {all}"),
                None => all,
            }
        }
        (None, Some(why)) => why,
        (None, None) => "Asking your gateway".to_owned(),
    };
    let uncounted = |id: ProfileId| -> BTreeSet<DeviceId> {
        let its = known.map(|known| usage::uncounted(index, known, id));
        its.into_iter().flatten().collect()
    };
    let cards: Vec<_> = profiles
        .iter()
        .enumerate()
        .map(|(at, (id, profile))| {
            let its = used.get(at);
            let says = in_all(
                its.map(cost_and_tokens).unwrap_or_default(),
                &uncounted(*id),
            );
            let days = days(its.map_or(&[], slice::from_ref));
            card(index, known, *id, profile, &says, &days, now)
        })
        .collect();
    let everywhere = profiles.iter().flat_map(|(id, _)| uncounted(*id)).collect();
    let tokens = total(used.iter().map(|its| its.tokens).sum());
    json!({
        "heard": "usage",
        "period": format!("Last {DAYS_SHOWN} days"),
        "profiles": cards,
        "says": in_all(tokens, &everywhere),
        "is_known": known.is_some(),
        "days": days(&used),
    })
}

fn names(index: &Index, devices: &BTreeSet<DeviceId>) -> Vec<String> {
    let devices = devices.iter();
    let named = devices.filter_map(|id| index.state.devices.get(id));
    named.map(|device| device.name.clone()).collect()
}

fn cost_and_tokens(used: &Used) -> String {
    let tokens = total(used.tokens);
    match &used.billed {
        Some(cost) => format!("{cost}, {tokens}"),
        None => tokens,
    }
}

fn card(
    index: &Index,
    known: Option<&UsageKept>,
    id: ProfileId,
    profile: &Profile,
    says: &str,
    days: &[Value],
    now: u64,
) -> Value {
    let past = known.and_then(|known| known.readings.get(&id));
    let limits = limits::limits(index, id, past.map_or(&[], Vec::as_slice), now);
    let its = index.profile(id, now);
    let waits = its.needs_sign_in;
    let windows = if waits { vec![] } else { windows(&limits) };
    let note = if waits {
        Some("Not signed in.".to_owned())
    } else if windows.is_empty() {
        Some(limits.about)
    } else {
        limits.pace
    };
    json!({
        "id": id,
        "name": profile.name,
        "account": words::pays_with(&index.state, profile),
        "icon": match profile.account.provider() {
            Some(provider) => keys::icon(&index.state, provider),
            None => agent_icon(profile.harness),
        },
        "left": if waits { String::new() } else { limits::in_short(&its.room, now) },
        "windows": windows,
        "note": note,
        "says": says,
        "days": days,
    })
}

pub fn beside_its_name(name: &str, room: &Room, now: u64) -> String {
    match room {
        Room::Left { .. } => format!("{name}, {} left", limits::in_short(room, now)),
        Room::Out { until_ms } => format!("{name}, out until {}", words::when(*until_ms, now)),
        Room::PerUse | Room::Unknown => name.to_owned(),
    }
}

pub fn windows(limits: &Limits) -> Vec<Value> {
    let windows = limits.windows.iter().map(|window| {
        json!({
            "name": window.name,
            "left": window.left,
            "low": window.left.is_some_and(|left| left < LOW),
            "resets": window.resets,
        })
    });
    windows.collect()
}

fn total(tokens: u64) -> String {
    if tokens == 0 {
        "Nothing used".to_owned()
    } else {
        format!("{} tokens", words::tokens(tokens))
    }
}

fn days(used: &[Used]) -> Vec<Value> {
    let Some(first) = used.first() else {
        return vec![];
    };
    let days = first.days.iter().enumerate();
    days.map(|(at, day)| {
        let tokens: u64 = used.iter().map(|its| its.days[at].tokens).sum();
        json!({"name": day.name, "tokens": tokens, "said": words::tokens(tokens)})
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::query::Fresh;
    use meh_link::api::usage::{self as kept, UsageKept};
    use meh_proto::{
        event,
        id::{ProjectId, ThreadId},
        profile::{Account, Harness},
        quota::Reading,
    };
    use std::path::Path;

    const NOW: u64 = 1_797_300_000_000;

    fn profile(name: &str, account: Account) -> Profile {
        Profile {
            name: name.into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        }
    }

    fn subscription() -> Account {
        Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        }
    }

    fn reading(window: &str, used_percent: f64) -> Reading {
        Reading {
            name: None,
            limit: String::new(),
            window: window.into(),
            used_percent,
            resets_at_ms: Some(NOW + 3_600_000),
            as_of_ms: NOW,
        }
    }

    fn used(profile: ProfileId, tokens: u64) -> kept::Used {
        kept::Used {
            since_ms: NOW,
            thread: ThreadId::made_at(1),
            project: ProjectId::made_at(1),
            profile,
            usage: event::Usage {
                input: tokens,
                ..event::Usage::default()
            },
        }
    }

    fn here(kept: UsageKept) -> Shows<UsageKept> {
        Shows::Here {
            answer: kept.into(),
            is: Fresh::Now,
        }
    }

    fn away() -> Shows<UsageKept> {
        let why = "Can't reach atlas.".to_owned();
        Shows::Not { why }
    }

    #[test]
    fn a_thread_says_whats_left_and_warns_only_once_its_low() {
        let left = |percent| Room::Left {
            percent,
            window: "5-hour".into(),
            as_of_ms: NOW,
            resets_at_ms: None,
        };
        let until_ms = NOW + 3 * 86_400_000;
        let until = words::when(until_ms, NOW);
        let said = |room| {
            let menu = beside_its_name("Work", &room, NOW);
            (menu, limits::thread_notice("Work", &room, NOW))
        };
        assert_eq!(said(left(62.0)), ("Work, 62% left".to_owned(), None));
        assert_eq!(said(left(25.0)).1, None);
        let low = Some("9% of 5-hour left".to_owned());
        assert_eq!(said(left(9.0)), ("Work, 9% left".to_owned(), low));
        let out = format!("Work is out of usage until {until}. Send it anyway and it'll wait.");
        assert_eq!(
            said(Room::Out { until_ms }),
            (format!("Work, out until {until}"), Some(out))
        );
        for room in [Room::PerUse, Room::Unknown] {
            assert_eq!(said(room), ("Work".to_owned(), None));
        }
    }

    #[test]
    fn every_profile_is_there_with_whats_left_and_what_it_used() {
        let mut index = Index::default();
        let (home, work) = (ProfileId::made_at(1), ProfileId::made_at(2));
        let profiles = &mut index.state.profiles;
        profiles.insert(work, profile("work", subscription()));
        profiles.insert(home, profile("Home", subscription()));
        let readings = vec![reading("5-hour", 90.0), reading("weekly", 10.0)];
        index.quotas.insert(work, readings);

        let before = said(&index, &Shows::NotYet { is_slow: false }, NOW);
        assert_eq!(before["says"], "Asking your gateway");
        let of_home = &before["profiles"][0];
        assert_eq!(
            (&of_home["says"], &of_home["days"]),
            (&json!("Asking your gateway"), &json!([]))
        );
        assert_eq!(before["profiles"][0]["name"], "Home");
        let left = [0, 1].map(|at| &before["profiles"][at]["left"]);
        assert_eq!(left, ["", "10%"]);
        assert!(before["profiles"][0]["note"].is_string());
        let windows = &before["profiles"][1]["windows"];
        assert_eq!(
            (&windows[0]["left"], &windows[0]["low"]),
            (&json!(10.0), &json!(true))
        );
        assert_eq!(
            (&windows[1]["left"], &windows[1]["low"]),
            (&json!(90.0), &json!(false))
        );

        assert_eq!(said(&index, &away(), NOW)["says"], "Can't reach atlas.");
        let kept = UsageKept {
            used: vec![used(home, 1000), used(work, 2000)],
            ..UsageKept::default()
        };
        let after = said(&index, &here(kept), NOW);
        assert_eq!(after["says"], total(3000));
        let of_work = &after["profiles"][1];
        assert_eq!(of_work["says"], total(2000));
        assert_eq!(
            of_work["days"].as_array().unwrap().last().unwrap()["tokens"],
            2000
        );
        let days = after["days"].as_array().unwrap();
        assert_eq!(days.len() as u64, DAYS_SHOWN);
        assert_eq!(days.last().unwrap()["tokens"], 3000);
    }

    #[test]
    fn the_phone_has_every_agents_logo() {
        for agent in Harness::IN_MEH {
            let icon = agent_icon(agent);
            let at = format!("../../ios/Meh/Assets.xcassets/Icons/{icon}.imageset/{icon}.svg");
            let at = Path::new(env!("CARGO_MANIFEST_DIR")).join(at);
            assert!(at.exists(), "{icon} isn't in the phone's icons");
        }
    }
}
