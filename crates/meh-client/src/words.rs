use crate::harness;
use meh_link::{
    api::{Index, agents::EVERY_DEVICE_TAKES},
    shared::Profile,
};
pub use meh_proto::words::{all, clock, local, tokens, when};
use meh_proto::{
    event::ModelChoice,
    id::ProfileId,
    profile::{Account, Harness, Model},
    quota::Reading,
};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub fn ago(ms: u64, now: u64) -> String {
    let past = now.saturating_sub(ms);
    if past < MINUTE {
        return "just now".into();
    }
    if past < HOUR {
        return format!("{} ago", count(past / MINUTE, "minute"));
    }
    if past < 12 * HOUR {
        return format!("{} ago", count(past / HOUR, "hour"));
    }
    match (local(now).date() - local(ms).date()).get_days() {
        0 => format!("{} ago", count(past / HOUR, "hour")),
        1 => "yesterday".into(),
        days @ 2..=6 => format!("{days} days ago"),
        7..=13 => "last week".into(),
        _ => local(ms).strftime("%-d %B").to_string(),
    }
}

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

pub fn some(names: &[String], most: usize) -> String {
    if names.len() <= most {
        return all(names);
    }
    let (named, rest) = names.split_at(most.saturating_sub(1));
    format!("{} and {} more", named.join(", "), rest.len())
}

pub fn count(n: u64, thing: &str) -> String {
    let ending = match thing {
        _ if n == 1 => "",
        _ if thing.ends_with('s') || thing.ends_with("ch") => "es",
        _ => "s",
    };
    format!("{n} {thing}{ending}")
}

pub fn span(ms: u64) -> String {
    match ms {
        _ if ms < 90 * MINUTE => count((ms / MINUTE).max(1), "minute"),
        _ if ms < 2 * DAY => count((ms + HOUR / 2) / HOUR, "hour"),
        _ => count((ms + DAY / 2) / DAY, "day"),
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
    format!("${:.2}", micros as f64 / 1e6)
}

pub fn account(of: Harness, account: &Account) -> String {
    match account {
        Account::Subscription { email, plan } => {
            let its = &harness::about(of).accounts;
            let plan = plan.as_ref();
            let plan = plan.map(|plan| plan.strip_prefix(its.plan_starts).unwrap_or(plan));
            let plan = plan.map(|plan| format!("{}{}", its.plan_of, plan_name(plan)));
            let parts: Vec<_> = plan.into_iter().chain(email.clone()).collect();
            if parts.is_empty() {
                its.nameless.into()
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
        Account::OnDevice { way } => Account::way_name(way),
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

pub fn signed_in(of: Harness, found: &Account) -> String {
    let nameless = harness::about(of).accounts.signed_in_nameless;
    match (found, nameless) {
        (
            Account::Subscription {
                email: Some(email), ..
            },
            _,
        ) => format!("Signed in as {email}"),
        (Account::Subscription { .. }, Some(words)) => words.to_owned(),
        (Account::OnDevice { way }, _) => format!("Uses {}", Account::way_name(way)),
        _ => format!("Signed in as {}", account(of, found)),
    }
}

fn plan_name(plan: &str) -> String {
    let plan = plan.replace('_', " ");
    let mut letters = plan.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

pub fn model(index: &Index, profile: ProfileId, id: &str) -> String {
    let models = index.models.get(&profile);
    let its = models.and_then(|its| its.all.iter().find(|its| its.model.id == id));
    match its {
        Some(its) => its.model.name.clone(),
        None if id.is_empty() || id == EVERY_DEVICE_TAKES => "Default model".into(),
        None if id.chars().all(char::is_alphabetic) => plan_name(id),
        None => id.to_owned(),
    }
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

#[derive(Clone, Debug, PartialEq)]
pub enum Room {
    Left {
        percent: f64,
        window: String,
        as_of_ms: u64,
    },
    Out {
        until_ms: u64,
    },
    PerUse,
    Unknown,
}

impl Room {
    pub fn of(profile: &Profile, readings: &[Reading], now: u64) -> Self {
        if profile.account.pays_per_use() {
            return Self::PerUse;
        }
        Self::tightest(for_any_model(readings, now).into_iter(), now)
    }

    pub fn with_model(index: &Index, id: ProfileId, model: &str, now: u64) -> Option<Self> {
        let profile = index.state.profiles.get(&id)?;
        let readings = index.quotas.get(&id).map_or(&[][..], |readings| readings);
        let whole = Self::of(profile, readings, now);
        if whole == Self::PerUse || readings.iter().any(is_general) {
            return Some(whole);
        }
        let mut all = index.models.get(&id).into_iter().flat_map(|its| &its.all);
        let own = all.find(|its| its.model.id == model);
        let own = own.map(|its| Self::of_model(&its.model, readings, now));
        Some(own.filter(|own| *own != Self::Unknown).unwrap_or(whole))
    }

    pub fn of_model(model: &Model, readings: &[Reading], now: u64) -> Self {
        let words = [model.id.to_lowercase(), model.name.to_lowercase()];
        let own = readings.iter().filter(|reading| {
            let limit = reading.limit_name().to_lowercase();
            let names = || limit.split(" and ");
            let is_in = |word: &String| names().any(|its| its.contains(word) || word.contains(its));
            !is_general(reading) && words.iter().any(|word| !word.is_empty() && is_in(word))
        });
        Self::tightest(own, now)
    }

    fn tightest<'a>(readings: impl Iterator<Item = &'a Reading>, now: u64) -> Self {
        let left = readings.filter_map(|r| Some((r.left_percent(now)?, r)));
        let Some((percent, tightest)) = left.min_by(|a, b| a.0.total_cmp(&b.0)) else {
            return Self::Unknown;
        };
        match tightest.resets_at_ms {
            Some(until_ms) if percent < 1.0 => Self::Out { until_ms },
            _ => Self::Left {
                percent,
                window: tightest.window.clone(),
                as_of_ms: tightest.as_of_ms,
            },
        }
    }

    pub fn is_out(&self) -> bool {
        matches!(self, Self::Out { .. })
    }

    pub fn rank(&self) -> f64 {
        match self {
            Self::Left { percent, .. } => *percent,
            Self::PerUse | Self::Unknown => 50.0,
            Self::Out { .. } => -1.0,
        }
    }

    pub fn say(&self, now: u64) -> String {
        match self {
            Self::Left {
                percent,
                window,
                as_of_ms,
            } => {
                let left = format!("{percent:.0}% of {window} left");
                if now.saturating_sub(*as_of_ms) < HOUR {
                    left
                } else {
                    format!("{left}, {}", ago(*as_of_ms, now))
                }
            }
            Self::Out { until_ms } => format!("Out until {}", when(*until_ms, now)),
            Self::PerUse => "Billed per use".into(),
            Self::Unknown => String::new(),
        }
    }
}

pub fn is_general(reading: &Reading) -> bool {
    let limit = reading.limit.as_str();
    matches!(limit, "" | "all") || Harness::ALL.iter().any(|of| of.main_limit() == limit)
}

pub fn for_any_model(readings: &[Reading], now: u64) -> Vec<&Reading> {
    let general: Vec<_> = readings.iter().filter(|r| is_general(r)).collect();
    if !general.is_empty() {
        return general;
    }
    let room = |limit: &str| Room::tightest(limited_by(readings, limit), now).rank();
    let limits = readings.iter().map(|r| r.limit.as_str());
    let most = limits.reduce(|a, b| if room(b) > room(a) { b } else { a });
    most.map_or_else(Vec::new, |most| limited_by(readings, most).collect())
}

fn limited_by<'a>(readings: &'a [Reading], limit: &str) -> impl Iterator<Item = &'a Reading> {
    readings.iter().filter(move |r| r.limit == limit)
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

pub fn sentence(why: &str) -> String {
    let mut letters = why.trim_end_matches('.').chars();
    let end = if why.ends_with(['?', '!']) { "" } else { "." };
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str() + end
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::agents::ModelsOf;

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
        let claude = |way: &str| account(Harness::ClaudeCode, &Account::on_device(way));
        assert_eq!(claude("bedrock"), "Amazon Bedrock");
        assert_eq!(claude("/login managed key"), "Anthropic Console");
        assert_eq!(
            claude("ANTHROPIC_API_KEY"),
            "ANTHROPIC_API_KEY on the device"
        );
        let found = Account::on_device("bedrock");
        assert_eq!(
            signed_in(Harness::ClaudeCode, &found),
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
        });
        let readings = [
            reading("all", "5-hour", 29.0, NOW + HOUR),
            reading("all", "week", 10.0, NOW + DAY),
        ];
        assert_eq!(
            Room::of(&profile, &readings, NOW).say(NOW),
            "71% of 5-hour left"
        );
        assert_eq!(
            Room::of(&profile, &readings, NOW + 2 * HOUR).say(NOW + 2 * HOUR),
            format!("90% of week left, {}", ago(NOW, NOW + 2 * HOUR)),
            "a window that has reset says nothing, and old numbers say so"
        );
        let full = [reading("all", "5-hour", 100.0, NOW + HOUR)];
        assert!(Room::of(&profile, &full, NOW).is_out());
        assert_eq!(Room::of(&profile, &[], NOW).say(NOW), "");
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
        assert_eq!(
            Room::of_model(&model("opus", "Opus"), &readings, NOW).say(NOW),
            "38% of week left"
        );
        assert_eq!(
            Room::of_model(&model("sonnet", "Sonnet"), &readings, NOW),
            Room::Unknown
        );
        let profile = profile(Account::Subscription {
            email: None,
            plan: None,
        });
        assert_eq!(
            Room::of(&profile, &readings, NOW).say(NOW),
            "90% of week left"
        );
    }

    #[test]
    fn where_each_limit_is_for_some_models_only_the_one_you_picked_is_out() {
        let mut bench = crate::sidebar::tests::Bench::new();
        let id = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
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
        assert_eq!(
            Room::of(&google, &readings, NOW).say(NOW),
            "70% of 5-hour left",
            "something can still be used"
        );
        let shown = crate::limits::meters(&readings, NOW);
        assert_eq!(
            shown,
            [("5-hour".into(), 70.0, false), ("week".into(), 90.0, false)]
        );
        bench.index.state.profiles.insert(id, google);
        bench.index.quotas.insert(id, readings);
        let offered = ["Gemini-Neon", "Claude-Opus-5-5", "GPT-OSS", "Orchestrator"]
            .map(crate::models::tests::model);
        let models = ModelsOf {
            all: offered.into(),
            ..ModelsOf::default()
        };
        bench.index.models.insert(id, models);
        let with = |model| Room::with_model(&bench.index, id, model, NOW).unwrap();
        assert!(with("gemini-neon").is_out());
        for other in ["claude-opus-5-5", "gpt-oss", "orchestrator", "unlisted"] {
            assert_eq!(with(other).say(NOW), "70% of 5-hour left", "{other}");
        }
    }

    #[test]
    fn accounts_and_choices_read_like_words() {
        let person = Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("pro".into()),
        };
        assert_eq!(
            account(Harness::Codex, &person),
            "ChatGPT Pro, dana@acme.dev"
        );
        assert_eq!(
            account(Harness::ClaudeCode, &Account::key("sk-ant-4f2a")),
            "API key ending in 4f2a"
        );
        let google = |plan: Option<&str>| {
            let plan = plan.map(str::to_owned);
            let account = Account::Subscription { email: None, plan };
            super::account(Harness::Antigravity, &account)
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
