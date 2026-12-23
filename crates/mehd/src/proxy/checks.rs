use super::{At, Server, Setup, didnt_work};
use crate::{
    desk::Desk,
    mcp::{
        Refusal, Run,
        skills::{NotWhole, Whole},
    },
    packs::as_text,
    process::Programs,
    secrets::heard,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::api::{ConnectorUse, order};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle, time::timeout};
use tracing::Instrument;

pub const LONGEST: Duration = Duration::from_secs(2 * 60);

type Checked = Result<ConnectorUse, String>;
type Answer = watch::Receiver<Option<Checked>>;
type Turn = Arc<tokio::sync::Mutex<Programs>>;

#[derive(Default)]
pub struct Checks(Mutex<HashMap<String, Check>>);

struct Check {
    setup: Setup,
    answer: Answer,
    task: JoinHandle<()>,
    turn: Turn,
}

impl Checks {
    pub async fn check(&self, desk: &Desk, setup: &Setup) -> Checked {
        let mut answer = self.start_or_join(desk, setup);
        loop {
            let checked = answer.wait_for(Option::is_some).await;
            if let Some(checked) = checked.ok().and_then(|checked| checked.clone()) {
                return checked;
            }
            answer = self.instead_of(&answer, setup).ok_or("it was stopped")?;
        }
    }

    fn instead_of(&self, replaced: &Answer, setup: &Setup) -> Option<Answer> {
        let running = self.0.lock().unwrap();
        let newer = &running.get(&setup.serving.key())?.answer;
        (!newer.same_channel(replaced)).then(|| newer.clone())
    }

    fn start_or_join(&self, desk: &Desk, setup: &Setup) -> Answer {
        let mut running = self.0.lock().unwrap();
        running.retain(|_, check| !check.is_over());
        let key = setup.serving.key();
        let before = running.get(&key);
        if let Some(same) = before.filter(|check| check.also_answers(setup)) {
            return same.answer.clone();
        }
        let turn = before.map(|check| check.turn.clone()).unwrap_or_default();
        let new = Check::start(desk.clone(), setup.clone(), turn);
        let answer = new.answer.clone();
        if let Some(outdated) = running.insert(key, new) {
            outdated.task.abort();
        }
        answer
    }

    pub async fn stop(&self) {
        let running = std::mem::take(&mut *self.0.lock().unwrap());
        for check in running.values() {
            check.task.abort();
        }
        for check in running.into_values() {
            let _ = check.task.await;
            check.turn.lock().await.have_ended().await;
        }
    }
}

impl Check {
    fn start(desk: Desk, setup: Setup, turn: Turn) -> Self {
        let (tell, answer) = watch::channel(None);
        let (its, waits) = (setup.clone(), turn.clone());
        let outlasts_who_asked = async move {
            let programs = waits.lock().await;
            programs.have_ended().await;
            let run = Run {
                programs: programs.clone(),
                ..its.run()
            };
            let _ = tell.send(Some(look(&desk, &its, &run).await));
        };
        Self {
            setup,
            answer,
            task: tokio::spawn(outlasts_who_asked.in_current_span()),
            turn,
        }
    }

    fn also_answers(&self, setup: &Setup) -> bool {
        let is_the_same = self.setup.still_fits(setup) && self.setup.token == setup.token;
        is_the_same && !self.task.is_finished()
    }

    fn is_over(&self) -> bool {
        let none_is_left = |turn: &Turn| turn.try_lock().is_ok_and(|its| !its.are_there());
        self.task.is_finished() && none_is_left(&self.turn)
    }
}

async fn look(desk: &Desk, setup: &Setup, run: &Run) -> Checked {
    let looking = async {
        let thread = crate::new_thread();
        let server = Server::start_direct(desk, thread, setup, run).await?;
        server.learn(desk, thread).await
    };
    let looked = timeout(LONGEST, looking).await;
    let looked = looked.unwrap_or_else(|_| {
        let why = Refusal::took_too_long(run.words.so_far());
        Err(didnt_work(desk, &setup.serving, why))
    });
    if let (Ok(_), Some(id), Some(token)) = (&looked, setup.serving.connector_id(), &setup.token) {
        desk.hears_of_a_sign_in(id)(heard(&token.value, true));
    }
    match looked {
        Err(why) if !setup.serving.is_about_its_sign_in(&why) => Err(why.into()),
        _ => Ok(desk.connectors().use_of(&setup.serving)),
    }
}

async fn from_a_skill(
    desk: &Desk,
    setup: &Setup,
    run: &Run,
    (uri, sum, path): (&str, &str, Option<&str>),
) -> Result<Vec<u8>, String> {
    let known = desk.connectors().learned(&setup.serving);
    let all = known.map(|known| known.skills).unwrap_or_default();
    let its = all.into_iter().find(|its| its.uri == uri);
    let its = its.filter(|its| its.sum().as_deref() == Some(sum));
    let its = its.ok_or("its connector lists another one now. Look at it again")?;
    let file = path.map(|path| its.file(path).map(|file| &file.uri));
    let file = file.transpose()?;
    let reading = async {
        let (thread, at) = (crate::new_thread(), At::of(&setup.serving));
        let server = Server::start_direct(desk, thread, setup, run).await?;
        let reads = async |what| {
            let asked = server
                .reach
                .request(desk, thread, &at, "resources/read", what);
            server.heard(desk, asked.await)
        };
        let content = match path.zip(file) {
            None => match Whole::fetch(&its, reads).await {
                Ok(whole) => whole
                    .written()
                    .map_err(|error| NotWhole::Because(error.to_string().into())),
                Err(why) => Err(why),
            },
            Some((path, uri)) => match reads(json!({"uri": uri})).await {
                Ok(answer) => its.file_from(path, &answer).map_err(NotWhole::IsAnother),
                Err(why) => Err(why.into()),
            },
        };
        if matches!(content, Err(NotWhole::IsAnother(_) | NotWhole::IsBroken(_))) {
            let _ = server.learn(desk, thread).await;
        }
        server.reach.end_direct().await;
        content.map_err(|why| match why {
            NotWhole::IsAnother(why) | NotWhole::IsBroken(why) => {
                format!("{why}. Look at it again").into()
            }
            NotWhole::Because(why) => why,
        })
    };
    let content: Result<_, Refusal> = timeout(LONGEST, reading)
        .await
        .map_err(|_| "it took too long to answer")?;
    Ok(content?)
}

pub async fn file_of_a_skill(
    desk: &Desk,
    setup: &Setup,
    asked: &order::FileOfSkill,
) -> Result<String, String> {
    let run = setup.run();
    let its = (&*asked.uri, &*asked.sum, Some(&*asked.path));
    let content = from_a_skill(desk, setup, &run, its).await?;
    Ok(run.words.hidden().out_of(&as_text(content)?))
}

pub async fn whole_skill(
    desk: &Desk,
    setup: &Setup,
    asked: &order::WholeSkill,
) -> Result<String, String> {
    let its = (&*asked.uri, &*asked.sum, None);
    let written = from_a_skill(desk, setup, &setup.run(), its).await?;
    Ok(STANDARD.encode(written))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        connectors::{Runs, Serving, Source},
        mcp::Cause,
        no_agents, process,
    };
    use meh_link::shared::McpServer;
    use meh_proto::id::ConnectorId;

    const PRETEND: &str = include_str!("../../tests/data/mcp.sh");
    const TOO_LONG: &str = "it took too long";

    struct Bench {
        folder: meh_testing::Folder,
        desk: Desk,
        checks: Arc<Checks>,
        setup: Setup,
    }

    impl Bench {
        fn with_a_server_that_never_lists_its_tools() -> Self {
            Self::with_a_server_that("unlisted", |_| {})
        }

        fn with_a_server_that(speaks: &str, wraps: impl FnOnce(&mut Vec<String>)) -> Self {
            let folder = meh_testing::Folder::new();
            let desk = no_agents::desk(&folder);
            let heard = folder.join("heard").display().to_string();
            let mut args = ["-c", PRETEND, "sh", speaks, &heard]
                .map(str::to_owned)
                .into();
            wraps(&mut args);
            let serving = Serving {
                name: "notes".into(),
                source: Source::Connector(ConnectorId::made_at(1)),
                server: McpServer::Command {
                    command: "sh".into(),
                    args,
                    secrets: vec![],
                },
                runs: Runs::WithItsThread,
            };
            let setup = Setup {
                serving,
                secrets: Default::default(),
                token: None,
                signed_in_ms: None,
                folder: folder.join("user"),
                port: None,
            };
            Self {
                folder,
                desk,
                checks: Arc::default(),
                setup,
            }
        }

        fn check(&self) -> JoinHandle<Checked> {
            self.check_with(self.setup.clone())
        }

        fn check_with(&self, setup: Setup) -> JoinHandle<Checked> {
            let (checks, desk) = (self.checks.clone(), self.desk.clone());
            tokio::spawn(async move { checks.check(&desk, &setup).await })
        }

        fn started(&self) -> Vec<String> {
            let starts = std::fs::read_to_string(self.folder.join("heard.starts"));
            let starts = starts.unwrap_or_default();
            starts.lines().map(str::to_owned).collect()
        }

        async fn until_asked_for_tools(&self, times: usize) {
            let asked = async || {
                let heard = std::fs::read_to_string(self.folder.join("heard"));
                heard.unwrap_or_default().matches("\"tools/list\"").count()
            };
            meh_testing::until(asked, |asked| *asked == times).await;
        }

        fn left(&self) -> Vec<String> {
            let mut all = self.started();
            all.retain(|pid| {
                let found = std::process::Command::new("kill")
                    .args(["-0", pid])
                    .output();
                found.unwrap().status.success()
            });
            all
        }

        async fn until_none_is_left(&self) {
            meh_testing::until(async || self.left(), Vec::is_empty).await;
        }

        fn with_another_key(&self) -> Setup {
            let mut setup = self.setup.clone();
            setup.secrets.insert("NOTES_KEY".into(), "new".into());
            setup
        }

        fn known(&self) -> ConnectorUse {
            let all = self
                .desk
                .connectors()
                .used(std::slice::from_ref(&self.setup.serving));
            all.into_values().next().unwrap_or_default()
        }
    }

    #[tokio::test]
    async fn a_check_that_hangs_ends_and_several_at_once_are_one() {
        let bench = Bench::with_a_server_that_never_lists_its_tools();
        for run in 1..=3 {
            let asked = [bench.check(), bench.check(), bench.check()];
            bench.until_asked_for_tools(run).await;
            meh_testing::passes(LONGEST).await;
            for asked in asked {
                let why = asked.await.unwrap().unwrap_err();
                assert!(why.starts_with(TOO_LONG), "{why}");
            }
            assert_eq!(bench.started().len(), run);
            assert_eq!(bench.known().problem.as_deref(), Some(TOO_LONG));
            bench.until_none_is_left().await;
        }
    }

    #[tokio::test]
    async fn a_check_ends_even_if_whoever_asked_is_gone() {
        let bench = Bench::with_a_server_that_never_lists_its_tools();
        let asked = bench.check();
        bench.until_asked_for_tools(1).await;
        asked.abort();
        let _ = asked.await;
        meh_testing::passes(LONGEST).await;
        let problem = async || bench.known().problem;
        let problem = meh_testing::until(problem, Option::is_some).await;
        assert_eq!(problem.as_deref(), Some(TOO_LONG));
        bench.until_none_is_left().await;
    }

    #[tokio::test]
    async fn whoever_asked_with_an_older_key_hears_how_the_newer_one_does() {
        let only_with_a_key = "[ -n \"$NOTES_KEY\" ] && set -- new \"$2\"\n";
        let bench = Bench::with_a_server_that("unlisted", |args| {
            args[1] = args[1].replacen('\n', &format!("\n{only_with_a_key}"), 1);
        });
        let older = bench.check();
        bench.until_asked_for_tools(1).await;
        let newer = bench.check_with(bench.with_another_key());
        let tools = newer.await.unwrap().unwrap().tools;
        assert!(!tools.is_empty());
        assert_eq!(older.await.unwrap().unwrap().tools, tools);
        assert_eq!(bench.known().problem, None);
    }

    #[tokio::test]
    async fn a_program_that_wont_stop_is_gone_before_the_next_starts_and_once_mehd_stops() {
        let bench = Bench::with_a_server_that("unlisted", |args| {
            let wrapper = "trap '' TERM; env -u MEH_THREAD sh -c \"$0\" \"$@\"; echo done >&2";
            args.insert(1, wrapper.into());
        });
        let older = bench.check();
        bench.until_asked_for_tools(1).await;
        let first = bench.left();
        assert!(!first.is_empty());
        let newer = bench.check_with(bench.with_another_key());
        meh_testing::lives_through(process::GRACE).await;
        bench.until_asked_for_tools(2).await;
        let left = bench.left();
        assert!(!left.is_empty() && first.iter().all(|pid| !left.contains(pid)));

        let newest = bench.check();
        meh_testing::comes_to_rest().await;
        let checks = bench.checks.clone();
        let stopped = tokio::spawn(async move { checks.stop().await });
        meh_testing::lives_through(process::GRACE).await;
        meh_testing::soon(stopped).await.unwrap();
        assert_eq!(bench.left(), [""; 0]);
        for asked in [older, newer, newest] {
            assert_eq!(asked.await.unwrap().unwrap_err(), "it was stopped");
        }
        assert_eq!(bench.known().problem, None, "none of it is its fault");
    }

    #[tokio::test]
    async fn one_we_ended_ourselves_hasnt_failed() {
        let bench = Bench::with_a_server_that_never_lists_its_tools();
        let run = Run::default();
        let thread = crate::new_thread();
        let server = Server::start_direct(&bench.desk, thread, &bench.setup, &run);
        let server = Arc::new(server.await.unwrap());
        let learning = tokio::spawn({
            let (server, desk) = (server.clone(), bench.desk.clone());
            async move { server.learn(&desk, thread).await }
        });
        bench.until_asked_for_tools(1).await;
        server.reach.end(bench.desk.runtime()).await;
        let why = learning.await.unwrap().unwrap_err();
        assert_eq!(why.cause, Cause::Ended);
        assert_eq!(bench.known().problem, None);
    }
}
