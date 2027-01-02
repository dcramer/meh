use meh_harness::{SignInSpec, percent, timed_command::answer_within};
use meh_proto::{
    formatting::read_time,
    quota::{Reading, window_name},
};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const WITHIN: Duration = Duration::from_secs(60);
const FIVE_HOURS: u64 = 5 * 60;
const A_WEEK: u64 = 7 * 24 * 60;

#[derive(Deserialize)]
struct Said {
    command: Answered,
}

#[derive(Deserialize)]
struct Answered {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Group {
    #[serde(default)]
    name: String,
    #[serde(default)]
    buckets: Vec<Bucket>,
}

#[derive(Deserialize)]
struct Bucket {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    window: String,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

pub fn folder(sign_in: &SignInSpec) -> Option<&Path> {
    sign_in.home.as_deref().filter(|_| sign_in.on_plan)
}

pub async fn ask(
    program: &Path,
    home: Option<(String, PathBuf)>,
    path: Option<String>,
) -> Result<Vec<Reading>, String> {
    let mut asked = Command::new(program);
    asked
        .args(["usage", "--json"])
        .env_remove("GEMINI_API_KEY")
        .envs(path.map(|path| ("PATH", path)))
        .envs(home)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .current_dir(std::env::temp_dir());
    let asked = answer_within(WITHIN, asked)
        .await
        .ok_or("Antigravity took too long to report its limits")?
        .map_err(|e| format!("couldn't start Antigravity: {e}"))?;
    if !asked.status.success() {
        let why = String::from_utf8_lossy(&asked.stderr);
        let why = why.lines().next().unwrap_or("it didn't say why");
        return Err(format!("Antigravity didn't report its limits: {why}"));
    }
    read(&asked.stdout, meh_harness::now_ms())
}

fn read(said: &[u8], now_ms: u64) -> Result<Vec<Reading>, String> {
    let said: Said = serde_json::from_slice(said)
        .map_err(|e| format!("couldn't read Antigravity's limits: {e}"))?;
    let groups = said.command.data.groups.into_iter();
    Ok(groups.flat_map(|group| in_group(group, now_ms)).collect())
}

fn in_group(group: Group, now_ms: u64) -> Vec<Reading> {
    let name = group.name.trim();
    let name = name
        .strip_suffix(" Models")
        .or_else(|| name.strip_suffix(" models"))
        .unwrap_or(name);
    let mut buckets = group.buckets;
    buckets.sort_by_key(|bucket| minutes(&bucket.window).unwrap_or(u64::MAX));
    let reading = |bucket: Bucket| {
        let limit = bucket
            .id
            .rsplit_once('-')
            .map_or(&*bucket.id, |(its, _)| its);
        Some(Reading {
            limit: limit.to_owned(),
            name: (!name.is_empty()).then(|| name.to_owned()),
            window: minutes(&bucket.window).map_or(bucket.name, window_name),
            used_percent: percent(1.0 - bucket.remaining_fraction?)?,
            resets_at_ms: bucket
                .reset_time
                .and_then(|at| read_time(&at))
                .filter(|at| *at > 0),
            as_of_ms: now_ms,
        })
    };
    buckets.into_iter().filter_map(reading).collect()
}

fn minutes(window: &str) -> Option<u64> {
    match window {
        "5h" => Some(FIVE_HOURS),
        "weekly" => Some(A_WEEK),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::write_stub_script;
    use serde_json::json;

    const NOW: u64 = 1_797_300_000_000;

    fn said() -> String {
        json!({"status": "SUCCESS", "num_turns": 0, "command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini Models", "buckets": [
                {"id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly",
                    "remaining_fraction": 0.75, "reset_time": "2026-12-26T05:30:58Z"},
                {"id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h",
                    "remaining_fraction": 0, "reset_time": "2026-12-20T03:55:08Z"}]},
            {"name": "Claude and GPT models", "buckets": [
                {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 1},
                {"id": "3p-5h", "window": "5h", "remaining_fraction": 1,
                    "reset_time": "1970-01-01T00:00:00Z"},
                {"id": "3p-monthly", "name": "Monthly", "window": "monthly"}]},
        ]}}})
        .to_string()
    }

    #[test]
    fn each_group_of_models_has_its_own_limits_the_short_one_first() {
        let read = read(said().as_bytes(), NOW).unwrap();
        let shown: Vec<_> = read
            .iter()
            .map(|r| (r.limit_name(), &*r.window, r.used_percent, r.resets_at_ms))
            .collect();
        assert_eq!(
            shown,
            [
                ("Gemini", "5-hour", 100.0, Some(1_797_738_908_000)),
                ("Gemini", "week", 25.0, Some(1_798_263_058_000)),
                ("Claude and GPT", "5-hour", 0.0, None),
                ("Claude and GPT", "week", 0.0, None),
            ],
            "one that hasn't begun has no reset, and one without a number isn't known"
        );
        assert_eq!((&*read[0].limit, &*read[2].limit), ("gemini", "3p"));
    }

    #[test]
    fn only_a_google_account_has_limits() {
        let google = SignInSpec {
            on_plan: true,
            home: Some("/accounts/antigravity/.gemini".into()),
            ..SignInSpec::default()
        };
        assert_eq!(folder(&google), google.home.as_deref());
        let on_a_key = SignInSpec {
            on_plan: false,
            ..google
        };
        assert_eq!(folder(&on_a_key), None, "billed per use");
    }

    #[tokio::test]
    async fn its_own_command_is_asked_and_its_reason_is_passed_on() {
        let folder = meh_testing::TestDir::new();
        let program = folder.join("agy");
        let says = format!(
            "[ \"$HOME $*\" = '/accounts/one usage --json' ] && cat <<'END'\n{}\nEND",
            said()
        );
        write_stub_script(&folder, "agy", &says);
        let ask = || {
            super::ask(
                &program,
                Some(("HOME".into(), "/accounts/one".into())),
                None,
            )
        };
        assert_eq!(ask().await.unwrap().len(), 4);
        write_stub_script(&folder, "agy", "echo 'Error: Please sign in.' >&2; exit 1");
        assert_eq!(
            ask().await.unwrap_err(),
            "Antigravity didn't report its limits: Error: Please sign in."
        );
    }
}
