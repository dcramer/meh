use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use meh_link::{api::NewVersion, shared::Profile};
use meh_proto::{
    event::ModelChoice,
    profile::{Account, Harness, Model},
    quota::Reading,
};

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

pub fn local(ms: u64) -> ZonedDateTime {
    let at = Timestamp::from_millisecond(ms.min(i64::MAX as u64) as i64)
        .unwrap_or(Timestamp::UNIX_EPOCH);
    at.to_zoned_datetime(TimeZone::system())
}

pub fn clock(ms: u64) -> String {
    local(ms).strftime("%H:%M").to_string()
}

pub fn when(ms: u64, now: u64) -> String {
    let (at, today) = (local(ms), local(now));
    let days = (at.date() - today.date()).get_days();
    match days {
        0 => clock(ms),
        1 => format!("tomorrow at {}", clock(ms)),
        -1 => format!("yesterday at {}", clock(ms)),
        2..=6 => format!("{} at {}", at.strftime("%A"), clock(ms)),
        _ => at.strftime("%-d %B").to_string(),
    }
}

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

pub fn new_version(update: &NewVersion, is_automatic: bool, now: u64) -> String {
    let version = &update.version;
    match (&update.problem, update.by_ms) {
        (Some(problem), _) => format!("Version {version} is out, but: {problem}."),
        (None, Some(by)) => format!(
            "Version {version} starts when no turn is running, or by {}.",
            when(by, now)
        ),
        (None, None) if is_automatic => format!("Version {version} is on its way."),
        (None, None) => format!("Version {version} is out."),
    }
}

pub fn all(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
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

pub fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..999_500 => format!("{}k", (n + 500) / 1_000),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

pub fn dollars(micros: u64) -> String {
    format!("${:.2}", micros as f64 / 1e6)
}

pub fn agent(harness: Harness) -> &'static str {
    match harness {
        Harness::ClaudeCode => "Claude",
        Harness::Codex => "Codex",
        Harness::Antigravity => "Antigravity",
    }
}

pub fn tile(harness: Harness) -> &'static str {
    match harness {
        Harness::ClaudeCode => "CC",
        Harness::Codex => "CX",
        Harness::Antigravity => "AG",
    }
}

pub fn account(harness: Harness, account: &Account) -> String {
    match account {
        Account::Subscription { email, plan } => {
            let plan = plan.as_ref().map(|plan| match harness {
                Harness::ClaudeCode | Harness::Antigravity => plan_name(plan),
                Harness::Codex => format!("ChatGPT {}", plan_name(plan)),
            });
            let parts: Vec<_> = plan.into_iter().chain(email.clone()).collect();
            if parts.is_empty() && harness == Harness::Antigravity {
                "Google account".into()
            } else if parts.is_empty() {
                "Subscription".into()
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
        Account::OnDevice { way } => way_name(way),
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

pub fn signed_in(harness: Harness, found: &Account) -> String {
    match found {
        Account::Subscription {
            email: Some(email), ..
        } => format!("Signed in as {email}"),
        Account::Subscription { email: None, .. } if harness == Harness::Antigravity => {
            "Signed in with Google".to_owned()
        }
        Account::OnDevice { way } => format!("Uses {}", way_name(way)),
        other => format!("Signed in as {}", account(harness, other)),
    }
}

fn way_name(way: &str) -> String {
    let name = match way {
        "bedrock" => "Amazon Bedrock",
        "vertex" => "Google Cloud",
        "foundry" => "Microsoft Foundry",
        "anthropicAws" => "Claude Platform on AWS",
        "gateway" => "your organization's gateway",
        "/login managed key" => "Anthropic Console",
        "apiKey" => "Codex's own API key",
        variable => return format!("{variable} on the device"),
    };
    name.to_owned()
}

fn plan_name(plan: &str) -> String {
    let plan = plan
        .strip_prefix("Claude ")
        .unwrap_or(plan)
        .replace('_', " ");
    let mut letters = plan.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

pub fn choice(choice: &ModelChoice, models: &[Model]) -> String {
    let named = models.iter().find(|model| model.id == choice.model);
    let name = match named {
        Some(model) => model.name.clone(),
        None if choice.model.is_empty() || choice.model == "default" => "Default model".into(),
        None if choice.model.chars().all(char::is_alphabetic) => plan_name(&choice.model),
        None => choice.model.clone(),
    };
    match &choice.effort {
        Some(effort) => format!("{name}, {} effort", effort_name(effort).to_lowercase()),
        None => name,
    }
}

pub fn choice_short(of: &ModelChoice, models: &[Model]) -> String {
    let words = choice(of, models);
    words
        .strip_suffix(" effort")
        .map_or(words.clone(), str::to_owned)
}

pub fn model_only(of: &ModelChoice, models: &[Model]) -> String {
    let bare = ModelChoice {
        effort: None,
        ..of.clone()
    };
    choice(&bare, models)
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

pub const CHATGPT_USAGE: &str = "https://chatgpt.com/settings/usage";

impl Room {
    pub fn of(profile: &Profile, readings: &[Reading], now: u64) -> Self {
        if profile.account.pays_per_use() {
            return Self::PerUse;
        }
        Self::tightest(readings.iter().filter(|r| is_general(r)), now)
    }

    pub fn of_model(model: &Model, readings: &[Reading], now: u64) -> Self {
        let words = [model.id.to_lowercase(), model.name.to_lowercase()];
        let own = readings.iter().filter(|reading| {
            let limit = reading.limit.to_lowercase();
            !is_general(reading)
                && words
                    .iter()
                    .any(|word| !word.is_empty() && (limit.contains(word) || word.contains(&limit)))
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
            Self::Out { until_ms } => format!("No room until {}", when(*until_ms, now)),
            Self::PerUse => "Billed per use".into(),
            Self::Unknown => String::new(),
        }
    }
}

pub fn is_general(reading: &Reading) -> bool {
    matches!(reading.limit.as_str(), "" | "all" | "codex" | "claude")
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

    const NOW: u64 = 1_797_300_000_000;

    fn reading(limit: &str, window: &str, used: f64, resets: u64) -> Reading {
        Reading {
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
        assert_eq!(
            [tokens(999), tokens(412_300), tokens(1_390_000)],
            ["999", "412k", "1.39M"]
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
            needs: None,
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
    fn a_computers_new_version_says_what_it_waits_for() {
        let update = |by_ms, problem: Option<&str>| NewVersion {
            version: "0.4.3".into(),
            by_ms,
            problem: problem.map(str::to_owned),
        };
        let say = |update, is_automatic| new_version(&update, is_automatic, NOW);
        assert_eq!(say(update(None, None), false), "Version 0.4.3 is out.");
        assert_eq!(
            say(update(None, None), true),
            "Version 0.4.3 is on its way."
        );
        assert_eq!(
            say(update(Some(NOW), None), true),
            format!(
                "Version 0.4.3 starts when no turn is running, or by {}.",
                clock(NOW)
            )
        );
        assert_eq!(
            say(update(None, Some("no network")), true),
            "Version 0.4.3 is out, but: no network."
        );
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
        assert_eq!(choice(&high, &[]), "Opus, high effort");
        let exact = ModelChoice {
            model: "gpt-6-luna".into(),
            effort: None,
        };
        assert_eq!(choice(&exact, &[]), "gpt-6-luna");
    }
}
