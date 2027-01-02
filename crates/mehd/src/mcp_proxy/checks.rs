use super::{Server, ServerSetup, ServerTarget, record_server_failure};
use crate::{local_device::LocalDevice, process::Programs};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_daemon_common::{
    formatting::error_string,
    mcp::{
        Refusal, Run,
        skills::{NotWhole, fetch},
    },
    secrets::heard,
};
use meh_link::{
    api::{ConnectorUse, gateway_rpc},
    rpc::{RpcError, RpcErrorKind},
};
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
    setup: ServerSetup,
    answer: Answer,
    task: JoinHandle<()>,
    turn: Turn,
}

impl Checks {
    pub async fn check(&self, local_device: &LocalDevice, setup: &ServerSetup) -> Checked {
        let mut answer = self.start_or_join(local_device, setup);
        loop {
            let checked = answer.wait_for(Option::is_some).await;
            if let Some(checked) = checked.ok().and_then(|checked| checked.clone()) {
                return checked;
            }
            answer = self.instead_of(&answer, setup).ok_or("it was stopped")?;
        }
    }

    fn instead_of(&self, replaced: &Answer, setup: &ServerSetup) -> Option<Answer> {
        let running = self.0.lock().unwrap();
        let newer = &running.get(&setup.config.key())?.answer;
        (!newer.same_channel(replaced)).then(|| newer.clone())
    }

    fn start_or_join(&self, local_device: &LocalDevice, setup: &ServerSetup) -> Answer {
        let mut running = self.0.lock().unwrap();
        running.retain(|_, check| !check.is_over());
        let key = setup.config.key();
        let before = running.get(&key);
        if let Some(same) = before.filter(|check| check.also_answers(setup)) {
            return same.answer.clone();
        }
        let turn = before.map(|check| check.turn.clone()).unwrap_or_default();
        let new = Check::start(local_device.clone(), setup.clone(), turn);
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
    fn start(local_device: LocalDevice, setup: ServerSetup, turn: Turn) -> Self {
        let (tell, answer) = watch::channel(None);
        let (its, waits) = (setup.clone(), turn.clone());
        let outlasts_who_asked = async move {
            let programs = waits.lock().await;
            programs.have_ended().await;
            let run = Run {
                programs: programs.clone(),
                ..its.run_context()
            };
            let _ = tell.send(Some(probe_connector(&local_device, &its, &run).await));
        };
        Self {
            setup,
            answer,
            task: tokio::spawn(outlasts_who_asked.in_current_span()),
            turn,
        }
    }

    fn also_answers(&self, setup: &ServerSetup) -> bool {
        let is_the_same = self.setup.matches(setup) && self.setup.token == setup.token;
        is_the_same && !self.task.is_finished()
    }

    fn is_over(&self) -> bool {
        let none_is_left = |turn: &Turn| turn.try_lock().is_ok_and(|its| !its.are_there());
        self.task.is_finished() && none_is_left(&self.turn)
    }
}

async fn probe_connector(local_device: &LocalDevice, setup: &ServerSetup, run: &Run) -> Checked {
    let discovery = async {
        let thread = crate::new_thread();
        let server = Server::start_direct(local_device, thread, setup, run).await?;
        server.discover(local_device, thread).await
    };
    let result = timeout(LONGEST, discovery).await;
    let result = result.unwrap_or_else(|_| {
        let why = Refusal::took_too_long(run.words.so_far());
        Err(record_server_failure(local_device, &setup.config, why))
    });
    if let (Ok(_), Some(id), Some(token)) = (&result, setup.config.connector_id(), &setup.token) {
        local_device.hears_of_a_sign_in(id)(heard(&token.value, true));
    }
    match result {
        Err(why) if !setup.config.is_sign_in_error(&why) => Err(why.into()),
        _ => Ok(local_device.connectors().use_of(&setup.config)),
    }
}

pub async fn copy_of_a_skill(
    local_device: &LocalDevice,
    setup: &ServerSetup,
    asked: &gateway_rpc::CopyOfSkill,
) -> Result<String, RpcError> {
    let gone = |why: &str| RpcError::new(RpcErrorKind::Gone, why);
    let known = local_device.connectors().learned(&setup.config);
    let all = known.map(|known| known.skills).unwrap_or_default();
    let its = all.into_iter().find(|its| its.uri == asked.uri);
    let its = its.ok_or("its connector didn't confirm that it still has that skill")?;
    if its.sum().as_ref() != Some(&asked.sum) {
        return Err(gone("its connector has a different version now"));
    }
    let run = setup.run_context();
    let fetching = async {
        let (thread, target) = (crate::new_thread(), ServerTarget::for_config(&setup.config));
        let server = Server::start_direct(local_device, thread, setup, &run).await;
        let server = server.map_err(|why| RpcError::from(why.message))?;
        let reads = async |what| {
            let asked =
                server
                    .connection
                    .request(local_device, thread, &target, "resources/read", what);
            server.record_response(local_device, asked.await)
        };
        let copy = fetch(&its, reads).await;
        if matches!(copy, Err(NotWhole::IsAnother(_))) {
            let _ = server.discover(local_device, thread).await;
        }
        server.connection.end_direct().await;
        copy.map_err(|why| match why {
            NotWhole::IsAnother(why) => gone(&why),
            NotWhole::Because(why) => why.message.into(),
        })
    };
    let copy: Result<_, RpcError> = timeout(LONGEST, fetching)
        .await
        .map_err(|_| "it took too long to respond")?;
    Ok(STANDARD.encode(copy?.written().map_err(error_string)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{process, test_worker};
    use meh_daemon_common::{
        mcp::Cause,
        mcp_servers::{ServerConfig, ServerLifetime, ServerSource},
    };
    use meh_link::shared::McpServer;
    use meh_proto::id::ConnectorId;

    const PRETEND: &str = meh_daemon_common::mcp::TEST_MCP_SERVER_SCRIPT;
    const TOO_LONG: &str = "it took too long";

    struct Bench {
        folder: meh_testing::TestDir,
        local_device: LocalDevice,
        checks: Arc<Checks>,
        setup: ServerSetup,
    }

    impl Bench {
        fn with_a_server_that_never_lists_its_tools() -> Self {
            Self::with_a_server_that("unlisted", |_| {})
        }

        fn with_a_server_that(speaks: &str, wraps: impl FnOnce(&mut Vec<String>)) -> Self {
            let folder = meh_testing::TestDir::new();
            let local_device = test_worker::local_device(&folder);
            let heard = folder.join("heard").display().to_string();
            let mut args = ["-c", PRETEND, "sh", speaks, &heard]
                .map(str::to_owned)
                .into();
            wraps(&mut args);
            let config = ServerConfig {
                name: "notes".into(),
                source: ServerSource::Connector(ConnectorId::made_at(1)),
                server: McpServer::Command {
                    command: "sh".into(),
                    args,
                    secrets: vec![],
                },
                runs: ServerLifetime::Thread,
            };
            let setup = ServerSetup {
                config,
                secrets: Default::default(),
                token: None,
                signed_in_ms: None,
                folder: folder.join("user"),
                port: None,
            };
            Self {
                folder,
                local_device,
                checks: Arc::default(),
                setup,
            }
        }

        fn check(&self) -> JoinHandle<Checked> {
            self.check_with(self.setup.clone())
        }

        fn check_with(&self, setup: ServerSetup) -> JoinHandle<Checked> {
            let (checks, local_device) = (self.checks.clone(), self.local_device.clone());
            tokio::spawn(async move { checks.check(&local_device, &setup).await })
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

        fn with_another_key(&self) -> ServerSetup {
            let mut setup = self.setup.clone();
            setup.secrets.insert("NOTES_KEY".into(), "new".into());
            setup
        }

        fn known(&self) -> ConnectorUse {
            let all = self
                .local_device
                .connectors()
                .used(std::slice::from_ref(&self.setup.config));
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
        let server = Server::start_direct(&bench.local_device, thread, &bench.setup, &run);
        let server = Arc::new(server.await.unwrap());
        let learning = tokio::spawn({
            let (server, local_device) = (server.clone(), bench.local_device.clone());
            async move { server.discover(&local_device, thread).await }
        });
        bench.until_asked_for_tools(1).await;
        server.connection.end(bench.local_device.runtime()).await;
        let why = learning.await.unwrap().unwrap_err();
        assert_eq!(why.cause, Cause::Ended);
        assert_eq!(bench.known().problem, None);
    }
}
