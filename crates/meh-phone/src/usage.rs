use crate::keys;
use meh_client::{
    harness::agent_icon,
    known::Seen,
    limits::{self, LOW},
    provider_keys::listed,
    usage::{self, DAYS_SHOWN, Used},
    words,
};
use meh_link::{
    api::{Index, usage::UsageKept},
    shared::Profile,
};
use meh_proto::id::{DeviceId, ProfileId};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn said(index: &Index, seen: &Seen<UsageKept>, why_not: Option<String>, now: u64) -> Value {
    let known = seen.answer.as_deref();
    let profiles = listed(&index.state);
    let used: Vec<_> = profiles
        .iter()
        .filter_map(|(id, _)| Some(usage::used(index, known?, *id, DAYS_SHOWN, now)))
        .collect();
    let cards: Vec<_> = profiles
        .iter()
        .enumerate()
        .map(|(at, (id, profile))| card(index, known, *id, profile, used.get(at), now))
        .collect();
    let uncounted: BTreeSet<DeviceId> = profiles
        .iter()
        .filter_map(|(id, _)| Some(usage::uncounted(index, known?, *id)))
        .flatten()
        .collect();
    let uncounted: Vec<_> = uncounted
        .iter()
        .filter_map(|id| Some(index.state.devices.get(id)?.name.clone()))
        .collect();
    let says = match (known, why_not) {
        (Some(_), _) => {
            let total = total(used.iter().map(|its| its.tokens).sum());
            let without = usage::without(&uncounted);
            let all = without.map_or(total.clone(), |it| format!("{total}, without {it}"));
            seen.as_of()
                .map_or(all.clone(), |as_of| format!("{as_of}: {all}"))
        }
        (None, Some(why)) => why,
        (None, None) => "Asking your gateway".to_owned(),
    };
    let no_profiles = known.map_or(says.as_str(), |_| "There are no profiles yet.");
    json!({
        "heard": "usage",
        "period": format!("Last {DAYS_SHOWN} days"),
        "profiles": cards,
        "no_profiles": no_profiles,
        "says": says,
        "is_known": known.is_some(),
        "days": days(&used),
    })
}

fn card(
    index: &Index,
    known: Option<&UsageKept>,
    id: ProfileId,
    profile: &Profile,
    used: Option<&Used>,
    now: u64,
) -> Value {
    let past = known.and_then(|known| known.readings.get(&id));
    let limits = limits::limits(index, id, past.map_or(&[], Vec::as_slice), now);
    let waits = index.profile(id, now).needs_sign_in;
    let windows: Vec<_> = limits
        .windows
        .iter()
        .filter(|_| !waits)
        .map(|window| {
            json!({
                "name": window.name,
                "left": window.left,
                "low": window.left.is_some_and(|left| left < LOW),
                "resets": window.resets,
            })
        })
        .collect();
    let note = if waits {
        Some("Not signed in.".to_owned())
    } else if windows.is_empty() {
        Some(limits.about)
    } else {
        limits.pace
    };
    let used = used.filter(|used| used.tokens > 0).map(|used| {
        let tokens = total(used.tokens);
        match &used.billed {
            Some(cost) => format!("{cost}, {tokens} in {DAYS_SHOWN} days"),
            None => format!("{tokens} in {DAYS_SHOWN} days"),
        }
    });
    json!({
        "id": id,
        "name": profile.name,
        "account": words::pays_with(&index.state, profile),
        "icon": match profile.account.provider() {
            Some(provider) => keys::icon(&index.state, provider),
            None => agent_icon(profile.harness),
        },
        "windows": windows,
        "note": note,
        "used": used,
    })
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
    use meh_client::known::Is;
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

    #[test]
    fn every_profile_is_there_with_whats_left_and_what_it_used() {
        let mut index = Index::default();
        let (home, work) = (ProfileId::made_at(1), ProfileId::made_at(2));
        let profiles = &mut index.state.profiles;
        profiles.insert(work, profile("work", subscription()));
        profiles.insert(home, profile("Home", subscription()));
        let readings = vec![reading("5-hour", 90.0), reading("weekly", 10.0)];
        index.quotas.insert(work, readings);

        let mut seen = Seen {
            answer: None,
            at_ms: 0,
            is: Is::Coming,
        };
        let before = said(&index, &seen, None, NOW);
        assert_eq!(before["says"], "Asking your gateway");
        assert_eq!(before["profiles"][0]["name"], "Home");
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

        let away = Some("Can't reach atlas.".to_owned());
        assert_eq!(said(&index, &seen, away, NOW)["says"], "Can't reach atlas.");
        let kept = UsageKept {
            used: vec![used(home, 1000), used(work, 2000)],
            ..UsageKept::default()
        };
        seen.answer = Some(kept.into());
        let after = said(&index, &seen, None, NOW);
        assert_eq!(after["says"], total(3000));
        let of_work = format!("{} in {DAYS_SHOWN} days", total(2000));
        assert_eq!(after["profiles"][1]["used"], of_work);
        let days = after["days"].as_array().unwrap();
        assert_eq!(days.len() as u64, DAYS_SHOWN);
        assert_eq!(days.last().unwrap()["tokens"], 3000);
    }

    #[test]
    fn it_only_says_there_are_no_profiles_once_it_knows() {
        let index = Index::default();
        let mut seen = Seen {
            answer: None,
            at_ms: 0,
            is: Is::Unreachable,
        };
        let away = Some("Can't reach atlas.".to_owned());
        let before = said(&index, &seen, away, NOW);
        assert_eq!(before["no_profiles"], "Can't reach atlas.");
        seen.answer = Some(UsageKept::default().into());
        let after = said(&index, &seen, None, NOW);
        assert_eq!(after["no_profiles"], "There are no profiles yet.");
    }

    #[test]
    fn the_phone_has_every_agents_logo() {
        for agent in Harness::ALL {
            let icon = agent_icon(agent);
            let at = format!("../../ios/Meh/Assets.xcassets/Icons/{icon}.imageset/{icon}.svg");
            let at = Path::new(env!("CARGO_MANIFEST_DIR")).join(at);
            assert!(at.exists(), "{icon} isn't in the phone's icons");
        }
    }
}
