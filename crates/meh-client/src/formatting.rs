use crate::harness;
pub use meh_link::copy::{room, sentence, share_left};
use meh_link::{
    api::{Index, agents::EVERY_DEVICE_TAKES},
    shared::{Profile, State},
};
pub use meh_proto::formatting::{
    ago, all, capital, clock, count, grouped, local, some, tokens, when,
};
use meh_proto::{
    event::ModelChoice,
    id::ProfileId,
    profile::{Account, Harness},
};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub fn age(ms: u64, now: u64) -> String {
    let past = now.saturating_sub(ms);
    let (at, today) = (local(ms), local(now));
    match past {
        _ if past < MINUTE => "now".into(),
        _ if past < HOUR => format!("{}m", past / MINUTE),
        _ if past < DAY => format!("{}h", past / HOUR),
        _ if past < 7 * DAY => format!("{}d", past / DAY),
        _ if at.year() == today.year() => at.strftime("%-d %b").to_string(),
        _ => at.strftime("%b %Y").to_string(),
    }
}

pub fn day(ms: u64, now: u64) -> String {
    let (then, now) = (local(ms).date(), local(now).date());
    match (now - then).get_days() {
        0 => "today".into(),
        1 => "yesterday".into(),
        _ if then.year() == now.year() => then.strftime("%-d %B").to_string(),
        _ => then.strftime("%-d %B %Y").to_string(),
    }
}

pub fn span(ms: u64) -> String {
    match ms {
        _ if ms < 90 * MINUTE => count((ms / MINUTE).max(1), "minute"),
        _ if ms < 2 * DAY => count((ms + HOUR / 2) / HOUR, "hour"),
        _ => count((ms + DAY / 2) / DAY, "day"),
    }
}

pub fn spent(ms: u64) -> String {
    match ms {
        _ if ms < MINUTE => format!("{}s", ms / 1000),
        _ if ms < HOUR => format!("{}m", ms / MINUTE),
        _ if ms < DAY => format!("{}h {:02}m", ms / HOUR, ms % HOUR / MINUTE),
        _ => format!("{}d {}h", ms / DAY, ms % DAY / HOUR),
    }
}

pub fn bytes(n: u64) -> String {
    let (mut size, mut unit) = (n as f64, "bytes");
    for next in ["KB", "MB", "GB", "TB"] {
        if size < 1000.0 {
            break;
        }
        (size, unit) = (size / 1000.0, next);
    }
    if size < 10.0 && unit != "bytes" {
        format!("{size:.1} {unit}")
    } else {
        format!("{size:.0} {unit}")
    }
}

pub fn dollars(micros: u64) -> String {
    let cents = (micros + 5_000) / 10_000;
    format!("${}.{:02}", grouped(cents / 100), cents % 100)
}

fn oauth_provider_label(account: &meh_proto::profile::ProviderAccount) -> String {
    match (&account.workspace, &account.label) {
        (Some(w), Some(l)) if !w.eq_ignore_ascii_case(l) => format!("{w}, {l}"),
        (Some(w), _) => w.clone(),
        (None, Some(l)) => l.clone(),
        (None, None) => "Signed in".into(),
    }
}

pub fn pays_with(state: &State, profile: &Profile) -> String {
    match &profile.account {
        Account::Provider {
            provider,
            account: Some(account),
            ..
        } => {
            format!(
                "{}, {}",
                state.provider_name(provider),
                oauth_provider_label(account)
            )
        }
        Account::Provider { provider, ends, .. } => {
            format!("{}, key ending in {ends}", state.provider_name(provider))
        }
        its => account(state, profile.harness, its),
    }
}

pub fn plan_or_key(state: &State, profile: &Profile) -> String {
    match &profile.account {
        Account::Provider {
            account: Some(account),
            ..
        } => oauth_provider_label(account),
        Account::Provider { ends, .. } => format!("Key …{ends}"),
        Account::ApiKey { ends, .. } if !ends.is_empty() => format!("Key …{ends}"),
        Account::ChatGpt { .. } => "ChatGPT plan".into(),
        Account::Subscription { plan, .. } => plan_of(state, profile.harness, plan.as_deref())
            .unwrap_or_else(|| {
                harness::shown(state, profile.harness)
                    .accounts
                    .nameless
                    .clone()
            }),
        _ => pays_with(state, profile),
    }
}

fn plan_of(state: &State, of: Harness, plan: Option<&str>) -> Option<String> {
    let its = harness::shown(state, of).accounts;
    let plan = plan?;
    let plan = plan.strip_prefix(&*its.plan_starts).unwrap_or(plan);
    Some(format!("{}{}", its.plan_of, plan_name(plan)))
}

pub fn account(state: &State, of: Harness, account: &Account) -> String {
    match account {
        Account::Subscription { email, plan, .. } => {
            let plan = plan_of(state, of, plan.as_deref());
            let company = account.company().map(str::to_owned);
            let parts = plan.into_iter().chain(email.clone()).chain(company);
            let parts: Vec<_> = parts.collect();
            if parts.is_empty() {
                harness::shown(state, of).accounts.nameless.clone()
            } else {
                parts.join(", ")
            }
        }
        Account::ChatGpt { email, .. } => {
            let email = email.as_ref().map(|email| format!(", {email}"));
            format!("ChatGPT plan{}", email.unwrap_or_default())
        }
        Account::AgentPlatform { project, location } => {
            format!("Agent Platform, {project} in {location}")
        }
        Account::OnDevice { way } => state.ways(of).name_of(way),
        Account::Provider {
            account: Some(account),
            ..
        } => oauth_provider_label(account),
        Account::Provider { ends, .. } => format!("Key ending in {ends}"),
        Account::ApiKey { organization, ends } => {
            let key = if ends.is_empty() {
                "API key".into()
            } else {
                format!("API key ending in {ends}")
            };
            organization
                .as_ref()
                .map_or(key.clone(), |name| format!("{key}, {name}"))
        }
    }
}

pub fn signed_in(state: &State, of: Harness, found: &Account) -> String {
    let nameless = harness::shown(state, of).accounts.signed_in_nameless;
    match (found, nameless) {
        (
            Account::Subscription {
                email: Some(email), ..
            },
            _,
        ) => match found.company() {
            Some(company) => format!("Signed in as {email}, {company}"),
            None => format!("Signed in as {email}"),
        },
        (Account::Subscription { .. }, Some(words)) => words,
        (Account::OnDevice { way }, _) => format!("Uses {}", state.ways(of).name_of(way)),
        _ => format!("Signed in as {}", account(state, of, found)),
    }
}

fn plan_name(plan: &str) -> String {
    capital(&plan.replace('_', " "))
}

fn model_fallback(id: &str) -> String {
    if id.is_empty() || id == EVERY_DEVICE_TAKES {
        "Default model".into()
    } else if id.chars().all(char::is_alphabetic) {
        plan_name(id)
    } else {
        id.to_owned()
    }
}

pub fn model(index: &Index, profile: ProfileId, id: &str) -> String {
    let models = index.models.get(&profile);
    let its = models.and_then(|its| its.all.iter().find(|its| its.model.id == id));
    match its {
        Some(its) => its.model.name.clone(),
        None => model_fallback(id),
    }
}

pub fn any_model(index: &Index, id: &str) -> String {
    for offered in index.models.values() {
        if let Some(found) = offered.all.iter().find(|it| it.model.id == id) {
            return found.model.name.clone();
        }
    }
    model_fallback(id)
}

pub fn choice(index: &Index, profile: ProfileId, choice: &ModelChoice) -> String {
    let name = model(index, profile, &choice.model);
    match &choice.effort {
        Some(effort) => format!("{name}, {} effort", effort_name(effort).to_lowercase()),
        None => name,
    }
}

pub fn effort_name(effort: &str) -> String {
    match effort {
        "xhigh" => "Extra high".into(),
        other => plan_name(other),
    }
}

pub fn same_day(a: u64, b: u64) -> bool {
    local(a).date() == local(b).date()
}

pub fn start_of_day(ms: u64) -> u64 {
    let start = local(ms)
        .start_of_day()
        .map_or(ms as i64, |at| at.timestamp().as_millisecond());
    u64::try_from(start).unwrap_or(0)
}

pub const DAY_MS: u64 = DAY;

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::{
            agents::{ModelsOf, Offered},
            profiles::{ProfileState, Room},
        },
        shared::Profile,
    };
    use meh_proto::{
        profile::{Model, Organization},
        quota::Reading,
    };

    const NOW: u64 = 1_797_300_000_000;

    fn reading(limit: &str, window: &str, used: f64, resets: u64) -> Reading {
        Reading {
            name: None,
            limit: limit.into(),
            window: window.into(),
            used_percent: used,
            resets_at_ms: Some(resets),
            as_of_ms: NOW,
        }
    }

    fn profile(account: Account) -> Profile {
        Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        }
    }

    fn state(of: &Profile, readings: &[Reading], models: &[Model], now: u64) -> ProfileState {
        let (mut index, id) = (Index::default(), ProfileId::made_at(1));
        index.state.profiles.insert(id, of.clone());
        index.quotas.insert(id, readings.to_vec());
        let offered = models.iter().map(|model| Offered {
            model: model.clone(),
            only_on: None,
        });
        let models = ModelsOf {
            all: offered.collect(),
            ..ModelsOf::default()
        };
        index.models.insert(id, models);
        index.profile(id, now).into_owned()
    }

    #[test]
    fn time_spent_is_as_exact_as_its_short() {
        let all = [40, 8 * 60, 72 * 60, 50 * 3600 + 59].map(|seconds| spent(seconds * 1000));
        assert_eq!(all, ["40s", "8m", "1h 12m", "2d 2h"]);
    }

    #[test]
    fn an_age_is_short_enough_for_a_column() {
        for (past, expected) in [
            (MINUTE - 1, "now"),
            (59 * MINUTE, "59m"),
            (DAY - 1, "23h"),
            (7 * DAY - 1, "6d"),
        ] {
            assert_eq!(age(NOW - past, NOW), expected);
        }
        let at = local(NOW - 7 * DAY);
        assert_eq!(age(NOW - 7 * DAY, NOW), at.strftime("%-d %b").to_string());
        assert_eq!(age(NOW - 400 * DAY, NOW), "Nov 2025");
    }

    #[test]
    fn a_device_says_what_its_agent_already_uses() {
        let claude = |way: &str| {
            account(
                &State::default(),
                Harness::ClaudeCode,
                &Account::on_device(way),
            )
        };
        assert_eq!(claude("bedrock"), "Amazon Bedrock");
        assert_eq!(claude("/login managed key"), "Anthropic Console");
        assert_eq!(
            claude("ANTHROPIC_API_KEY"),
            "ANTHROPIC_API_KEY on the device"
        );
        let found = Account::on_device("bedrock");
        assert_eq!(
            signed_in(&State::default(), Harness::ClaudeCode, &found),
            "Uses Amazon Bedrock"
        );
    }

    #[test]
    fn says_amounts_and_times_plainly() {
        assert_eq!(
            [count(1, "thread"), count(4, "branch"), count(2, "minute")],
            ["1 thread", "4 branches", "2 minutes"]
        );
        assert_eq!(
            [bytes(812), bytes(3_200_000_000), bytes(45_600_000)],
            ["812 bytes", "3.2 GB", "46 MB"]
        );
        assert_eq!(dollars(4_120_000), "$4.12");
        assert_eq!(dollars(6_421_195_000), "$6,421.20");
        assert_eq!(ago(NOW - 90_000, NOW), "1 minute ago");
        assert_eq!(
            ago(NOW + 5, NOW),
            "just now",
            "another device's clock may be ahead"
        );
    }

    #[test]
    fn a_picker_says_the_tightest_window() {
        let profile = profile(Account::Subscription {
            email: None,
            plan: Some("max".into()),
            organization: None,
        });
        let readings = [
            reading("all", "5-hour", 29.0, NOW + HOUR),
            reading("all", "week", 10.0, NOW + DAY),
        ];
        assert_eq!(
            room(&state(&profile, &readings, &[], NOW).room, NOW),
            "71% of 5-hour left"
        );
        let later = NOW + 2 * HOUR;
        assert_eq!(
            room(&state(&profile, &readings, &[], later).room, later),
            format!("90% of week left, {}", ago(NOW, NOW + 2 * HOUR)),
            "a window that has reset says nothing, and old numbers say so"
        );
        let full = [reading("all", "5-hour", 100.0, NOW + HOUR)];
        assert!(state(&profile, &full, &[], NOW).room.is_out());
        assert_eq!(state(&profile, &[], &[], NOW).room, Room::Unknown);
        assert_eq!(room(&Room::Unknown, NOW), "");
    }

    #[test]
    fn a_models_own_window_is_only_about_that_model() {
        let model = |id: &str, name: &str| Model {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: false,
            is_older: false,
        };
        let readings = [
            reading("all", "week", 10.0, NOW + DAY),
            reading("opus", "week", 62.0, NOW + DAY),
        ];
        let profile = profile(Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        });
        let models = [model("opus", "Opus"), model("sonnet", "Sonnet")];
        let its = state(&profile, &readings, &models, NOW);
        assert_eq!(room(&its.room_of("opus"), NOW), "38% of week left");
        assert_eq!(its.room_of("sonnet"), Room::Unknown);
        assert_eq!(room(&its.room, NOW), "90% of week left");
    }

    #[test]
    fn where_each_limit_is_for_some_models_only_the_one_you_picked_is_out() {
        let account = Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        };
        let google = Profile {
            harness: Harness::Antigravity,
            ..profile(account)
        };
        let group = |limit: &str, name: &str, window: &str, used: f64| Reading {
            name: Some(name.into()),
            ..reading(limit, window, used, NOW + HOUR)
        };
        let readings = vec![
            group("gemini", "Gemini", "5-hour", 100.0),
            group("gemini", "Gemini", "week", 40.0),
            group("3p", "Claude and GPT", "5-hour", 30.0),
            group("3p", "Claude and GPT", "week", 10.0),
        ];
        let offered = ["Gemini-Neon", "Claude-Opus-5-5", "GPT-OSS", "Orchestrator"]
            .map(|name| crate::models::tests::model(name).model);
        let its = state(&google, &readings, &offered, NOW);
        assert_eq!(
            room(&its.room, NOW),
            "70% of 5-hour left",
            "something can still be used"
        );
        let shown = crate::limits::meters(&its, NOW);
        assert_eq!(
            shown,
            [("5-hour".into(), 70.0, false), ("week".into(), 90.0, false)]
        );
        assert!(its.room_with("gemini-neon").is_out());
        for other in ["claude-opus-5-5", "gpt-oss", "orchestrator", "unlisted"] {
            let its = its.room_with(other);
            assert_eq!(room(its, NOW), "70% of 5-hour left", "{other}");
        }
    }

    #[test]
    fn accounts_and_choices_read_like_words() {
        let person = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("pro".into()),
            organization: None,
        };
        assert_eq!(
            account(&State::default(), Harness::Codex, &person),
            "ChatGPT Pro, dana@acme.dev"
        );
        let seat = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("team".into()),
            organization: Some(Organization {
                id: "1".into(),
                name: "Acme".into(),
            }),
        };
        let said = account(&State::default(), Harness::ClaudeCode, &seat);
        assert!(said.ends_with("Team, dana@acme.dev, Acme"), "{said}");
        assert_eq!(
            account(
                &State::default(),
                Harness::ClaudeCode,
                &Account::key("sk-ant-4f2a")
            ),
            "API key ending in 4f2a"
        );
        let short = |account: &Account| {
            let its = Profile {
                harness: Harness::Codex,
                ..profile(account.clone())
            };
            plan_or_key(&State::default(), &its)
        };
        assert_eq!(short(&person), "ChatGPT Pro");
        let unnamed = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
            organization: None,
        };
        assert!(!short(&unnamed).contains("dana"), "that's in its tooltip");
        assert_eq!(short(&Account::key("sk-ant-4f2a")), "Key …4f2a");
        let google = |plan: Option<&str>| {
            let plan = plan.map(str::to_owned);
            let account = Account::Subscription {
                email: None,
                plan,
                organization: None,
            };
            super::account(&State::default(), Harness::Antigravity, &account)
        };
        assert_eq!(google(None), "Google account");
        assert_eq!(google(Some("Google AI Pro")), "Google AI Pro");
        let high = ModelChoice {
            model: "opus".into(),
            effort: Some("high".into()),
        };
        let (index, of) = (Index::default(), ProfileId::made_at(1));
        assert_eq!(choice(&index, of, &high), "Opus, high effort");
        let exact = ModelChoice {
            model: "gpt-6-luna".into(),
            effort: None,
        };
        assert_eq!(choice(&index, of, &exact), "gpt-6-luna");
        assert_eq!(model(&index, of, EVERY_DEVICE_TAKES), "Default model");
    }
}
