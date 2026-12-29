use crate::{
    adapter::agents::Programs,
    agent_socket,
    cli_error::{CliError, ExitCode},
    install,
    local_device::Refused,
    log,
    search_path::{self, Answer},
    service::{self, Starts},
    timed_command::answer_within,
};
use meh_daemon_common::{
    config::{Config, Role},
    home::Home,
};
use meh_link::{
    api::{Diagnosis, OwnSignIn, WorkerInfo},
    copy::CHECK_ITS_THERE,
};
use meh_proto::profile::Harness;
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, process::Command, time::Duration};

pub type Check = (bool, String);

async fn version(program: &Path, path: Option<&str>) -> Option<String> {
    let mut command = Command::new(program);
    command
        .arg("--version")
        .envs(path.map(|path| ("PATH", path)));
    let output = answer_within(Duration::from_secs(20), command)
        .await?
        .ok()?;
    let said = String::from_utf8_lossy(&output.stdout)
        .trim()
        .lines()
        .next()?
        .to_owned();
    output.status.success().then_some(said)
}

fn git_is_recent(version: &str) -> bool {
    let number = version.split_whitespace().nth(2).unwrap_or_default();
    let mut parts = number
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (parts.next(), parts.next()) >= (Some(2), Some(20))
}

fn about_its_sign_in(own: Option<OwnSignIn>) -> &'static str {
    match own {
        None | Some(OwnSignIn::Unknown) => "",
        Some(OwnSignIn::Nobody) => ", with no sign-in of its own",
        Some(OwnSignIn::WithoutAProfile) => ", signed in with an account that has no profile",
        Some(OwnSignIn::WithAProfile) => ", signed in",
        Some(OwnSignIn::Refused) => ", signed in, but its maker refused that",
    }
}

async fn tools(programs: &Programs, info: Option<WorkerInfo>, path: Option<&str>) -> Vec<Check> {
    let mut checks = vec![];
    match version(Path::new("git"), path).await {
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
    let installer = &programs.installer;
    let info = info.unwrap_or_default();
    let own_sign_ins = info.agents.own_sign_ins.as_ref();
    let mut none = true;
    let reported = info.agents.installed.iter();
    let reported = reported.chain(info.agents.installing.iter().flatten());
    let reported = reported.filter_map(|name| Harness::reported(name));
    let all: BTreeSet<_> = Harness::IN_MEH.into_iter().chain(reported).collect();
    for of in all {
        let (name, program) = (of.name(), installer.ready(of));
        let is_coming = info
            .agents
            .installing
            .iter()
            .flatten()
            .any(|its| its == of.reported_as());
        let check = match program {
            Some(program) => match version(&program.path, path).await {
                Some(version) => {
                    let sign_in = about_its_sign_in(
                        own_sign_ins
                            .and_then(|all| all.get(of.reported_as()))
                            .copied(),
                    );
                    (true, format!("{name}: {version}{sign_in}"))
                }
                None => (false, format!("{name} is installed, but it doesn't start")),
            },
            None if is_coming => {
                none = false;
                let Some(check) = about_one_thats_missing(&info, of) else {
                    continue;
                };
                check
            }
            None => continue,
        };
        none = false;
        checks.push(check);
    }
    checks.extend(only_said(&info).map(|why| (false, why.clone())));
    if none {
        let text = "no agents here. meh installs one when you first use it";
        checks.push((true, text.to_owned()));
    }
    checks
}

fn about_one_thats_missing(info: &WorkerInfo, of: Harness) -> Option<Check> {
    if let Some(why) = info.agent_failure(of) {
        return Some((false, why));
    }
    let is_known = only_said(info).next().is_none();
    is_known.then(|| (true, format!("{} is being installed", of.name())))
}

fn only_said(info: &WorkerInfo) -> impl Iterator<Item = &String> {
    let is_older = info.agents.failed_agents.is_none();
    info.problems.iter().filter(move |_| is_older)
}

pub async fn problems() -> Vec<String> {
    let path = search_path::first().await.map(|(_, path)| path);
    let git = version(Path::new("git"), path.as_deref()).await;
    let mut problems = vec![];
    if git.is_none_or(|git| !git_is_recent(&git)) {
        problems.push("git 2.20 or newer isn't installed. Threads can't start without it".into());
    }
    problems.extend(search_path::answer().and_then(|answer| answer.problem));
    problems
}

fn about(path: &Answer) -> Check {
    let Answer { shell, path, .. } = match (&path.problem, path.is_from_before) {
        (Some(problem), true) => {
            return (
                false,
                format!("{problem}. They get the PATH it said before"),
            );
        }
        (Some(problem), false) => {
            return (false, format!("{problem}. They only get {}", path.path));
        }
        (None, _) => path,
    };
    let text = if shell.is_empty() {
        format!("this user has no shell, so agents get {path}")
    } else {
        format!("agents get the PATH of a new {shell}")
    };
    (true, text)
}

fn about_its_start(starts: Starts) -> Check {
    let wrong = match starts {
        Starts::ByItself => return (true, "it starts by itself".to_owned()),
        Starts::UntilLogout { command } => {
            format!("it stops when you log out. To keep it running, run: {command}")
        }
        Starts::TurnedOff { command } => {
            format!("its service is turned off, so it won't start by itself. Run: {command}")
        }
        Starts::NotSetUp => "meh has no service here, so unless you made your own, it won't start \
                             by itself. Run: meh start"
            .to_owned(),
        Starts::NoManager => {
            "neither systemd nor launchd runs for this user, so it won't start by \
                              itself. After each restart, run: meh start"
                .to_owned()
        }
        Starts::Unknown => {
            let manager = if cfg!(target_os = "macos") {
                "launchd"
            } else {
                "systemd"
            };
            format!(
                "{manager} doesn't answer, so meh can't tell if it starts by itself. Try again: \
                 meh doctor"
            )
        }
    };
    (false, wrong)
}

pub fn why_not_connected(status: &Value, config: &Config) -> Option<CliError> {
    if !status["gateway"].is_null() || status["linked"] == true {
        return None;
    }
    let gateway = config.belongs_to().unwrap_or("its gateway");
    let refused: Option<Refused> =
        serde_json::from_value(status["refused"].clone()).unwrap_or_default();
    let Some(refused) = refused else {
        let text = format!("not connected to {gateway}");
        return Some(CliError::unreachable(text).detail(format!("{CHECK_ITS_THERE}.")));
    };
    let said = CliError::refused(format!("{gateway} says {}", refused.message));
    Some(match refused.way_back() {
        Some(back) => said.hint(back),
        None => said,
    })
}

fn in_a_line(why: &CliError) -> String {
    let said = std::iter::once(&why.text).chain(&why.details);
    let mut said: Vec<_> = said.map(|it| it.trim_end_matches('.').to_owned()).collect();
    said.extend(why.hint.as_ref().map(|hint| format!("Run: {hint}")));
    said.join(". ")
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
                "this device isn't set up. Run: meh setup gateway, or meh setup join <address>";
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
    let status = meh_telemetry::blocking(move || {
        agent_socket::request(&socket, None, "status", Value::Null)
    })
    .await;
    let (mut info, mut path) = (None, None);
    match status {
        Ok(Ok(status)) => {
            info = serde_json::from_value(status["agents"].clone()).ok();
            path = serde_json::from_value::<Option<Answer>>(status["path"].clone())
                .ok()
                .flatten();
            checks.push((
                true,
                format!(
                    "mehd {} is running",
                    status["release"].as_str().unwrap_or("?")
                ),
            ));
            if matches!(config.role, Role::Worker { .. }) {
                checks.push(match why_not_connected(&status, &config) {
                    None => (true, "connected to its gateway".to_owned()),
                    Some(why) => (false, in_a_line(&why)),
                });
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
        Ok(Err(problem)) if problem.exit == ExitCode::TimedOut => {
            checks.push((false, format!("{}. Run: meh restart", problem.text)));
        }
        _ if config.belongs_to().is_some() => {
            let file = log::file(home);
            checks.push((
                false,
                format!(
                    "mehd isn't running. Run: meh start. Its log is {}",
                    file.display()
                ),
            ));
        }
        _ => {}
    }
    if config.belongs_to().is_some() {
        let starts = meh_telemetry::blocking(service::how_it_starts).await;
        checks.push(about_its_start(starts.unwrap_or(Starts::Unknown)));
        checks.extend(path.iter().map(about));
        let path = path.as_ref().map(|answer| answer.path.as_str());
        checks.extend(tools(&install::programs(home), info, path).await);
    }
    checks
}

pub async fn diagnose(home: &Home) -> Diagnosis {
    let checks = check(home).await;
    let mut lines = vec![format!(
        "meh {} on {} {}",
        meh_link::release::VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH
    )];
    lines.extend(
        checks
            .iter()
            .map(|(fine, text)| format!("{} {text}", if *fine { "ok " } else { "BAD" })),
    );
    let log = log::latest(home, 1024 * 1024);
    let tail: Vec<_> = log.lines().rev().take(200).collect();
    lines.push("\nLatest from the log:".to_owned());
    lines.extend(tail.into_iter().rev().map(str::to_owned));
    Diagnosis {
        report: redact(&lines.join("\n")),
        problems: count_problems(&checks),
    }
}

pub fn count_problems(checks: &[Check]) -> usize {
    checks.iter().filter(|(fine, _)| !fine).count()
}

pub fn redact(text: &str) -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let hidden = |word: &str| {
        let plain = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let prefixes = ["sk-", "ghp_", "gho_", "github_pat_", "xoxb-", "AKIA", "eyJ"];
        let mut parts = plain.split(['=', ':', ',', '"', '\'', '/']);
        let known = parts.any(|part| prefixes.iter().any(|prefix| part.starts_with(prefix)));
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
    let text = meh_telemetry::redact_keys(text);
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

pub fn as_json(checks: &[Check]) -> Value {
    checks
        .iter()
        .map(|(fine, text)| json!({"ok": fine, "text": text}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::AgentFailure;
    use meh_link::api::AgentsThere;
    use std::collections::BTreeMap;

    #[test]
    fn reports_carry_no_secrets() {
        let log = "key=sk-ant-api03-abc fine\ntoken 0123456789abcdef0123456789abcdef, dana@acme.dev \
                   lost atlas: can't reach 192.168.1.24:7433\npostgres://dana:hunter2@db/app\n\
                   password=swordfish";
        let clean = redact(log);
        for secret in [
            "0123456789abcdef",
            "dana@",
            "sk-ant",
            "hunter2",
            "swordfish",
        ] {
            assert!(!clean.contains(secret), "{clean}");
        }
        assert!(clean.contains("192.168.1.24:7433"));
    }

    #[test]
    fn a_worker_says_why_it_isnt_connected_and_what_to_do() {
        let folder = meh_testing::TestDir::new();
        let config = Config::load(&Home(folder.clone())).unwrap();
        let line = |status: Value| {
            let why = why_not_connected(&status, &config);
            why.map(|why| (why.exit, in_a_line(&why)))
        };
        assert_eq!(line(json!({"linked": true})), None);
        assert_eq!(line(json!({"gateway": ["127.0.0.1:7433"]})), None);
        let (exit, said) = line(json!({"linked": false})).unwrap();
        assert_eq!(exit, ExitCode::Unreachable);
        assert_eq!(
            said,
            "not connected to its gateway. Check that it's on, and on the same network or VPN as this device"
        );
        let refused = json!({"refused": {"code": "not_paired", "message": "you were removed"}});
        let (exit, said) = line(refused).unwrap();
        assert_eq!(exit, ExitCode::Refused);
        assert_eq!(
            said,
            "its gateway says you were removed. Run: meh setup reset, and then meh setup join <address>"
        );
    }

    #[test]
    fn an_agent_thats_missing_is_only_fine_while_nothing_says_otherwise() {
        let about = |info: &WorkerInfo| about_one_thats_missing(info, Harness::Codex);
        let mut info = WorkerInfo {
            problems: vec!["git is missing".into()],
            agents: AgentsThere {
                failed_agents: Some(BTreeMap::new()),
                ..AgentsThere::default()
            },
            ..WorkerInfo::default()
        };
        assert!(about(&info).unwrap().0);
        assert_eq!(only_said(&info).next(), None);
        let failed = [("Codex".to_owned(), AgentFailure::default())];
        info.agents.failed_agents = Some(failed.into());
        assert!(!about(&info).unwrap().0);

        info.agents.failed_agents = None;
        assert_eq!(about(&info), None, "an older mehd only says it");
        assert_eq!(only_said(&info).collect::<Vec<_>>(), ["git is missing"]);
        info.problems.clear();
        assert!(about(&info).unwrap().0);
    }

    #[test]
    fn old_git_is_noticed() {
        assert!(git_is_recent("git version 2.34.1"));
        assert!(git_is_recent("git version 2.39.3 (Apple Git-146)"));
        assert!(!git_is_recent("git version 2.17.1"));
        assert!(!git_is_recent("nonsense"));
    }
}
