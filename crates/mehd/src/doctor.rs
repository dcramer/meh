//! Looks for what's wrong, and says what to do about it (ON9).

use crate::{
    adapter::agents::Programs,
    config::{Config, Role},
    desk::Home,
    door, install, service,
};
use meh_link::api::WorkerInfo;
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

/// Whether something is fine, and a sentence about it. One that isn't says what to
/// do.
pub type Check = (bool, String);

async fn version(program: &Path) -> Option<String> {
    let mut command = Command::new(program);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(20), command.output())
        .await
        .ok()?
        .ok()?;
    let said = String::from_utf8_lossy(&output.stdout)
        .trim()
        .lines()
        .next()?
        .to_owned();
    output.status.success().then_some(said)
}

/// Worktrees and branches need a git from this decade.
fn git_is_recent(version: &str) -> bool {
    let number = version.split_whitespace().nth(2).unwrap_or_default();
    let mut parts = number
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (parts.next(), parts.next()) >= (Some(2), Some(20))
}

/// `info` is what this computer's mehd says about itself, if it's running.
async fn tools(programs: &Programs, info: Option<WorkerInfo>) -> Vec<Check> {
    let mut checks = vec![];
    match version(Path::new("git")).await {
        Some(git) if git_is_recent(&git) => checks.push((true, git)),
        Some(git) => checks.push((
            false,
            format!("{git} is too old. Install git 2.20 or newer"),
        )),
        None => checks.push((
            false,
            "git isn't installed. Threads can't start without it".into(),
        )),
    }
    let agents = [
        ("Claude Code", programs.claude()),
        ("Codex", programs.codex()),
    ];
    let info = info.unwrap_or_default();
    let mut none = true;
    for (name, program) in agents {
        let is_coming = info.installing.iter().flatten().any(|its| its == name);
        let check = match program {
            Some(program) => match version(&program).await {
                Some(version) => (true, format!("{name}: {version}")),
                None => (false, format!("{name} is installed, but it doesn't start")),
            },
            None if is_coming => match info.problems.iter().find(|why| why.starts_with(name)) {
                Some(why) => (false, why.clone()),
                None => (true, format!("{name} is being installed")),
            },
            // One you don't use isn't here, and that's fine.
            None => continue,
        };
        none = false;
        checks.push(check);
    }
    if none {
        let text = "no agents yet. meh installs one when you first use it";
        checks.push((true, text.to_owned()));
    }
    checks.push(match crate::github::signed_in().await {
        Ok(()) => (true, "GitHub is signed in".to_owned()),
        // gh's own answer is several lines long, and mixes up being offline and
        // being signed out.
        Err(_) => {
            let text = "GitHub isn't signed in here, or can't be reached. Pull requests need it. \
                        Run: gh auth login";
            (false, text.to_owned())
        }
    });
    checks
}

/// What the app shows for this computer, besides its agents. GitHub isn't here: it's
/// asked for when it's first needed.
pub async fn problems() -> Vec<String> {
    let mut problems = vec![];
    let git = version(Path::new("git")).await;
    if git.is_none_or(|git| !git_is_recent(&git)) {
        problems.push("git 2.20 or newer isn't installed. Threads can't start without it".into());
    }
    problems
}

pub async fn check(home: &Home) -> Vec<Check> {
    let mut checks = vec![];
    let config = match Config::load(home) {
        Ok(config) => config,
        Err(error) => return vec![(false, format!("can't read meh's settings: {error}"))],
    };
    match &config.role {
        Role::Undecided => {
            let text =
                "this computer isn't set up. Run: meh setup gateway, or meh setup join <address>";
            checks.push((false, text.to_owned()));
        }
        Role::Joining { address } => checks.push((
            false,
            format!("it never finished joining {address}. Run: meh setup join {address}"),
        )),
        Role::Gateway { .. } => checks.push((true, format!("{} is a gateway", config.name))),
        Role::Worker { paired, .. } => {
            checks.push((
                true,
                format!("{} belongs to {}", config.name, paired.gateway_name),
            ));
        }
    }
    let socket = home.0.join("run/mehd.sock");
    let status =
        tokio::task::spawn_blocking(move || door::ask(&socket, None, "status", Value::Null)).await;
    let mut info = None;
    match status {
        Ok(Ok(status)) => {
            info = serde_json::from_value(status["agents"].clone()).ok();
            checks.push((
                true,
                format!(
                    "mehd {} is running",
                    status["release"].as_str().unwrap_or("?")
                ),
            ));
            if matches!(config.role, Role::Worker { .. }) {
                let linked = status["linked"] == true;
                let text = if linked {
                    "connected to its gateway"
                } else {
                    "not connected to its gateway. Check that the gateway is on, and that this \
                     computer is on the same network or tailnet"
                };
                checks.push((linked, text.to_owned()));
            }
            if let Some(addresses) = status["gateway"].as_array() {
                let list = addresses
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>();
                checks.push((
                    !list.is_empty(),
                    format!("listening on {}", list.join(", ")),
                ));
            }
        }
        _ if config.belongs_to().is_some() => {
            let log = service::log_file(home);
            checks.push((
                false,
                format!(
                    "mehd isn't running. Run: meh start. Its log is {}",
                    log.display()
                ),
            ));
        }
        _ => {}
    }
    checks.push(if service::is_installed() {
        (true, "it starts by itself".to_owned())
    } else {
        (
            false,
            "it won't start by itself after a restart: there's no systemd or launchd service"
                .into(),
        )
    });
    // They're installed when mehd first runs, so before that it's not a problem.
    if config.belongs_to().is_some() {
        checks.extend(tools(&install::programs(home), info).await);
    }
    checks
}

/// Everything useful for a bug report, with nothing secret in it.
pub async fn report(home: &Home) -> String {
    let checks = check(home).await;
    let mut lines = vec![format!(
        "meh {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )];
    lines.extend(
        checks
            .iter()
            .map(|(fine, text)| format!("{} {text}", if *fine { "ok " } else { "BAD" })),
    );
    let log = std::fs::read_to_string(service::log_file(home)).unwrap_or_default();
    let tail: Vec<_> = log.lines().rev().take(200).collect();
    lines.push("\nLatest from the log:".to_owned());
    lines.extend(tail.into_iter().rev().map(str::to_owned));
    redact(&lines.join("\n"))
}

/// Remove what looks like a secret, your address and your user name.
pub fn redact(text: &str) -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let hidden = |word: &str| {
        let plain = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let prefixes = ["sk-", "ghp_", "gho_", "github_pat_", "xoxb-", "AKIA", "eyJ"];
        // Often behind something, as in `key=sk-…`.
        let mut parts = plain.split(['=', ':', ',', '"', '\'', '/']);
        let known = parts.any(|part| prefixes.iter().any(|prefix| part.starts_with(prefix)));
        // Long, mixed and unbroken: a key, whatever kind it is.
        let long = plain.len() >= 32
            && plain
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_+=".contains(&b))
            && plain.bytes().any(|b| b.is_ascii_digit())
            && plain.bytes().any(|b| b.is_ascii_alphabetic());
        known || long || (plain.contains('@') && plain.contains('.'))
    };
    let line = |line: &str| {
        let words = line
            .split(' ')
            .map(|word| if hidden(word) { "[removed]" } else { word });
        let line = words.collect::<Vec<_>>().join(" ");
        if user.len() > 2 {
            line.replace(&user, "[user]")
        } else {
            line
        }
    };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

/// For scripts, and for the app to show.
pub fn as_json(checks: &[Check]) -> Value {
    checks
        .iter()
        .map(|(fine, text)| json!({"ok": fine, "text": text}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_carry_no_secrets() {
        let log = "key=sk-ant-api03-abc fine\ntoken 0123456789abcdef0123456789abcdef, dana@acme.dev \
                   lost atlas: can't reach 192.168.1.24:7433";
        let clean = redact(log);
        for secret in ["0123456789abcdef", "dana@", "sk-ant"] {
            assert!(!clean.contains(secret), "{clean}");
        }
        assert!(clean.contains("192.168.1.24:7433"));
    }

    #[test]
    fn old_git_is_noticed() {
        assert!(git_is_recent("git version 2.34.1"));
        assert!(git_is_recent("git version 2.39.3 (Apple Git-146)"));
        assert!(!git_is_recent("git version 2.17.1"));
        assert!(!git_is_recent("nonsense"));
    }
}
