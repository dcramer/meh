use super::{out::Out, reach::not_set_up};
use crate::{
    config::{self, Config},
    door,
    home::Home,
    log,
    problem::{Exit, Problem, Reason, Result},
    service,
};
use meh_link::release::VERSION;
use serde_json::{Value, json};
use std::time::Duration;

pub async fn start(out: Out) -> Result<()> {
    let home = config::home();
    if Config::load(&home)?.belongs_to().is_none() {
        return Err(not_set_up());
    }
    start_service(&home, out)?;
    let status = wait_for(&home).await?;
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

pub fn start_service(home: &Home, out: Out) -> Result<()> {
    let user = std::env::var("USER").unwrap_or_else(|_| "you".to_owned());
    home.forget_failure()?;
    let started = service::start(&service::program()?, home);
    match started.map_err(|error| couldnt_start(&error.to_string()))? {
        service::Started::Service => {
            out.say(format!(
                "Installed as a service for {user}, which starts by itself"
            ));
        }
        service::Started::UntilLogout { command } => {
            out.say(format!("Installed as a service for {user}"));
            out.say(format!(
                "It stops when you log out. To keep it running, run: {command}"
            ));
        }
        service::Started::ByItself => {
            out.say("Started. This system has no systemd, so after a restart run: meh start");
        }
    }
    Ok(())
}

fn couldnt_start(why: &str) -> Problem {
    let why = why.to_owned();
    Problem::new(Exit::NotStarted, format!("couldn't start mehd: {why}"))
        .because(Reason::DidntStart { why: Some(why) })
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
    for _ in 0..100 {
        match owner(home, "status", Value::Null).await {
            Ok(status) if is_up(&status) => return Ok(status),
            Err(problem) if problem.exit == Exit::TimedOut => break,
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let runs = || "one runs here already, but it doesn't answer".to_owned();
    let why = home.last_failure();
    let why = why.or_else(|| home.is_claimed().then(runs));
    let why = why.map(|why| why.trim_end_matches('.').to_owned());
    let text = why.as_ref().map_or_else(
        || "mehd didn't start".to_owned(),
        |why| format!("mehd didn't start: {why}"),
    );
    Err(Problem::unreachable(text)
        .because(Reason::DidntStart { why })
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
    let asked = meh_telemetry::blocking(move || door::ask(&socket, None, method, params));
    asked.await.map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::Work;
    use meh_proto::id::ThreadId;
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

    struct NoTools;

    impl crate::adapter::Host for NoTools {
        fn tools(&self) -> Value {
            json!([])
        }
        fn call(&self, _: ThreadId, _: String, _: Value) -> Work<Value> {
            Box::pin(async { Value::Null })
        }
        fn tool_done(&self, _: ThreadId) -> Work<()> {
            Box::pin(async {})
        }
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_runs_already_and_doesnt_answer_is_why_another_cant_start() {
        let home = Home(std::env::temp_dir().join(format!("meh-cli-{:x}", rand::random::<u64>())));
        let claimed = home.claim().await.unwrap();
        let problem = wait_for(&home).await.unwrap_err();
        assert_eq!(
            problem.text,
            "mehd didn't start: one runs here already, but it doesn't answer"
        );
        drop(claimed);
        let problem = wait_for(&home).await.unwrap_err();
        assert_eq!(problem.text, "mehd didn't start");
        std::fs::remove_dir_all(home.0).unwrap();
    }

    #[tokio::test]
    async fn setting_up_waits_until_mehd_listens() {
        let dir = std::env::temp_dir().join(format!("meh-cli-{:x}", rand::random::<u64>()));
        let door = door::Door::new(&dir.join("run"), "/opt/meh/meh".into());
        let asked = Arc::new(AtomicUsize::new(0));
        let owner: door::Owner = Arc::new(move |_, _| {
            let listening = match asked.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => json!([]),
                _ => json!(["127.0.0.1:7433"]),
            };
            Box::pin(async move { Ok(json!({"gateway": listening})) })
        });
        door.open(Arc::new(NoTools), owner).await.unwrap();
        let status = wait_for(&Home(dir.clone())).await.unwrap();
        assert_eq!(status["gateway"], json!(["127.0.0.1:7433"]));
        assert!(is_up(&json!({"gateway": null})));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
