use super::{gateway_client::not_set_up, out::Out};
use crate::{
    agent_socket,
    cli_error::{CliError, ErrorReason, ExitCode, Result},
    log, service,
};
use meh_daemon_common::{
    config::{self, Config},
    home::{Holder, Home},
};
use meh_link::release::VERSION;
use serde_json::{Value, json};
use std::{cell::LazyCell, time::Duration};
use tokio::time::Instant;

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const STARTS_WITHIN: Duration = Duration::from_secs(2 * 60);
const LOOK: Duration = Duration::from_millis(100);

pub async fn start(out: Out) -> Result<()> {
    let home = config::home();
    if Config::load(&home)?.belongs_to().is_none() {
        return Err(not_set_up());
    }
    say_started(&start_service(&home)?, out);
    let status = out.during("Starting mehd", wait_for(&home)).await?;
    out.data(&json!({
        "running": true, "name": status["name"], "release": status["release"],
    }));
    Ok(())
}

pub fn stop(out: Out) -> Result<()> {
    service::remove(&config::home())?;
    out.say("meh: stopped. To start it again, run: meh start");
    out.data(&json!({"running": false}));
    Ok(())
}

pub fn start_service(home: &Home) -> Result<service::Started> {
    home.forget_failure()?;
    let started = service::start(&service::program()?, home);
    started.map_err(|error| couldnt_start(&error.to_string()))
}

pub fn say_started(started: &service::Started, out: Out) {
    let user = std::env::var("USER").unwrap_or_else(|_| "you".to_owned());
    match started {
        service::Started::Service => {
            out.done(format!(
                "Runs as a service for {user}, and starts by itself"
            ));
        }
        service::Started::UntilLogout { command } => {
            out.done(format!("Runs as a service for {user}"));
            out.say(format!(
                "It stops when you log out. To keep it running, run: {command}"
            ));
        }
        service::Started::ByItself => {
            out.done("Started. This system has no systemd, so after a restart run: meh start");
        }
    }
}

fn couldnt_start(why: &str) -> CliError {
    let why = why.to_owned();
    CliError::new(ExitCode::NotStarted, format!("couldn't start mehd: {why}"))
        .because(ErrorReason::DidntStart { why: Some(why) })
}

pub async fn is_already_up(home: &Home) -> bool {
    let status = owner(home, "status", Value::Null).await;
    status.is_ok_and(|status| status["gateway"].is_array() && is_worth_keeping(&status))
}

fn is_worth_keeping(status: &Value) -> bool {
    let is_busy = status["running"]
        .as_u64()
        .is_some_and(|running| running > 0);
    is_up(status) && (is_busy || status["release"] == VERSION)
}

pub async fn wait_for(home: &Home) -> Result<Value> {
    let is_tried_again = LazyCell::new(service::starts_it_again);
    let began = Instant::now();
    let mut last_starting = began;
    loop {
        match owner(home, "status", Value::Null).await {
            Ok(status) if is_up(&status) => return Ok(status),
            Err(problem) if problem.exit == ExitCode::TimedOut => break,
            _ => {}
        }
        let has_failed = home.last_failure().is_some();
        if has_failed && !*is_tried_again {
            break;
        }
        if !has_failed && home.holder() == Some(Holder::Starting) {
            last_starting = Instant::now();
        }
        if last_starting.elapsed() >= ANSWERS_WITHIN || began.elapsed() >= STARTS_WITHIN {
            break;
        }
        tokio::time::sleep(LOOK).await;
    }
    let why = home.last_failure().or_else(|| {
        Some(match home.holder()? {
            Holder::Starting => "it's still starting".to_owned(),
            Holder::Runs => "it's already running here, but isn't responding".to_owned(),
        })
    });
    let why = why.map(|why| why.trim_end_matches('.').to_owned());
    let text = why.as_ref().map_or_else(
        || "mehd didn't start".to_owned(),
        |why| format!("mehd didn't start: {why}"),
    );
    Err(CliError::unreachable(text)
        .because(ErrorReason::DidntStart { why })
        .detail(format!("Its log is {}", log::file(home).display()))
        .hint("meh logs, or meh doctor"))
}

fn is_up(status: &Value) -> bool {
    status["gateway"]
        .as_array()
        .is_none_or(|addresses| !addresses.is_empty())
}

pub async fn owner(home: &Home, method: &'static str, params: Value) -> Result<Value> {
    let socket = home.0.join("run/mehd.sock");
    let asked =
        meh_telemetry::blocking(move || agent_socket::request(&socket, None, method, params));
    asked.await.map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn a_gateway_that_works_is_only_restarted_when_its_old_and_idle() {
        let status = |release: &str, running: u64| json!({"gateway": ["127.0.0.1:7433"], "release": release, "running": running});
        assert!(is_worth_keeping(&status(VERSION, 0)));
        assert!(is_worth_keeping(&status("0.0.1", 2)));
        assert!(!is_worth_keeping(&status("0.0.1", 0)));
        let deaf = json!({"gateway": [], "release": VERSION, "running": 0});
        assert!(!is_worth_keeping(&deaf));
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_runs_already_and_doesnt_answer_is_why_another_cant_start() {
        let home = meh_testing::TestDir::new().holds(Home);
        let claimed = home.claim().await.unwrap();
        claimed.is_ready();
        let problem = wait_for(&home).await.unwrap_err();
        assert_eq!(
            problem.text,
            "mehd didn't start: it's already running here, but isn't responding"
        );
        drop(claimed);
        let problem = wait_for(&home).await.unwrap_err();
        assert_eq!(problem.text, "mehd didn't start");
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_starts_slowly_is_waited_for_and_can_still_say_why_it_ended() {
        let home = meh_testing::TestDir::new().holds(Home);
        let claimed = home.claim().await.unwrap();
        let slowly = async {
            tokio::time::sleep(ANSWERS_WITHIN * 3).await;
            drop(claimed);
            tokio::time::sleep(ANSWERS_WITHIN / 2).await;
            home.keep_failure("another program already uses port 7433")
                .unwrap();
        };
        let (problem, ()) = tokio::join!(wait_for(&home), slowly);
        assert_eq!(
            problem.unwrap_err().text,
            "mehd didn't start: another program already uses port 7433"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_never_gets_ready_isnt_waited_for_forever() {
        let home = meh_testing::TestDir::new().holds(Home);
        let claimed = home.claim().await.unwrap();
        let began = Instant::now();
        let problem = wait_for(&home).await.unwrap_err();
        assert_eq!(problem.text, "mehd didn't start: it's still starting");
        assert!(began.elapsed() >= STARTS_WITHIN);

        claimed.is_forgotten();
        assert_eq!(home.holder(), Some(Holder::Runs), "an older one took over");
    }

    #[tokio::test]
    async fn setting_up_waits_until_mehd_listens() {
        let dir = meh_testing::TestDir::new();
        let agent_socket = agent_socket::AgentSocket::new(&dir.join("run"), "/opt/meh/meh".into());
        let asked = Arc::new(AtomicUsize::new(0));
        let owner: agent_socket::OwnerHandler = Arc::new(move |_, _| {
            let listening = match asked.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => json!([]),
                _ => json!(["127.0.0.1:7433"]),
            };
            Box::pin(async move { Ok(json!({"gateway": listening})) })
        });
        agent_socket.open(None, owner).await.unwrap();
        let status = wait_for(&Home(dir.clone())).await.unwrap();
        assert_eq!(status["gateway"], json!(["127.0.0.1:7433"]));
        assert!(is_up(&json!({"gateway": null})));
    }
}
