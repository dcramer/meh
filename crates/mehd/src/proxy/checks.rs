use super::{Server, Setup, didnt_work};
use crate::{
    desk::Desk,
    mcp::{Refusal, Words},
};
use meh_link::api::ConnectorUse;
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::{sync::watch, task::JoinHandle, time::timeout};
use tracing::Instrument;

pub const LONGEST: Duration = Duration::from_secs(2 * 60);

type Checked = Result<ConnectorUse, String>;

#[derive(Default)]
pub struct Checks(Mutex<HashMap<String, Check>>);

struct Check {
    setup: Setup,
    checked: watch::Receiver<Option<Checked>>,
    task: JoinHandle<()>,
}

impl Checks {
    pub async fn check(&self, desk: &Desk, setup: &Setup) -> Checked {
        let mut checked = self.start_or_join(desk, setup);
        let checked = checked.wait_for(Option::is_some).await;
        let checked = checked.ok().and_then(|checked| checked.clone());
        checked.unwrap_or_else(|| Err("it was changed or stopped meanwhile".to_owned()))
    }

    fn start_or_join(&self, desk: &Desk, setup: &Setup) -> watch::Receiver<Option<Checked>> {
        let mut running = self.0.lock().unwrap();
        running.retain(|_, check| !check.task.is_finished());
        let key = setup.serving.key();
        if let Some(check) = running.get(&key)
            && check.setup.still_fits(setup)
            && check.setup.token == setup.token
        {
            return check.checked.clone();
        }
        let (tell, checked) = watch::channel(None);
        let checks = check(desk.clone(), setup.clone());
        let outlasts_who_asked = async move { drop(tell.send(Some(checks.await))) };
        let task = tokio::spawn(outlasts_who_asked.in_current_span());
        let check = Check {
            setup: setup.clone(),
            checked: checked.clone(),
            task,
        };
        if let Some(outdated) = running.insert(key, check) {
            outdated.task.abort();
        }
        checked
    }

    pub async fn stop(&self) {
        let running = std::mem::take(&mut *self.0.lock().unwrap());
        for check in running.into_values() {
            check.task.abort();
            let _ = check.task.await;
        }
    }
}

async fn check(desk: Desk, setup: Setup) -> Checked {
    let words = Words::without(setup.hidden());
    let looking = async {
        let server = Server::start(&desk, crate::new_thread(), &setup, &words).await?;
        server.learn(&desk).await
    };
    let looked = timeout(LONGEST, looking).await;
    let looked = looked.unwrap_or_else(|_| {
        let why = Refusal::took_too_long(words.so_far());
        Err(didnt_work(&desk, &setup.serving, why))
    });
    Ok(looked?.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        connectors::{Serving, Source},
        mcp::Cause,
        no_agents,
    };
    use meh_link::shared::McpServer;
    use meh_proto::id::ConnectorId;
    use std::{path::PathBuf, sync::Arc};

    const PRETEND: &str = include_str!("../../tests/data/mcp.sh");
    const TOO_LONG: &str = "it took too long";

    struct Bench {
        folder: PathBuf,
        desk: Desk,
        checks: Arc<Checks>,
        setup: Setup,
    }

    impl Bench {
        fn with_a_server_that_never_lists_its_tools() -> Self {
            let name = format!("meh-checks-{:x}", rand::random::<u64>());
            let folder = std::env::temp_dir().join(name);
            let desk = no_agents::desk(&folder);
            let heard = folder.join("heard").display().to_string();
            let args = ["-c", PRETEND, "sh", "unlisted", &heard];
            let serving = Serving {
                name: "notes".into(),
                source: Source::Connector(ConnectorId::made_at(1)),
                server: McpServer::Command {
                    command: "sh".into(),
                    args: args.map(str::to_owned).into(),
                    secrets: vec![],
                },
            };
            let setup = Setup {
                serving,
                secrets: Default::default(),
                token: None,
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

        async fn until_none_is_left(&self) {
            let left = async || {
                let mut all = self.started();
                all.retain(|pid| {
                    let found = std::process::Command::new("kill")
                        .args(["-0", pid])
                        .output();
                    found.unwrap().status.success()
                });
                all
            };
            meh_testing::until(left, Vec::is_empty).await;
        }

        fn known(&self) -> ConnectorUse {
            let all = self
                .desk
                .connectors()
                .used(std::slice::from_ref(&self.setup.serving));
            all.into_values().next().unwrap_or_default()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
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
    async fn a_check_with_an_older_key_makes_way_and_all_end_with_mehd() {
        let bench = Bench::with_a_server_that_never_lists_its_tools();
        let older = bench.check();
        bench.until_asked_for_tools(1).await;
        let mut setup = bench.setup.clone();
        setup.secrets.insert("NOTES_KEY".into(), "new".into());
        let newer = bench.check_with(setup);
        assert!(older.await.unwrap().is_err());
        bench.until_asked_for_tools(2).await;
        bench.checks.stop().await;
        assert!(newer.await.unwrap().is_err());
        bench.until_none_is_left().await;
        assert_eq!(bench.known().problem, None, "none of it is its fault");
    }

    #[tokio::test]
    async fn one_we_ended_ourselves_hasnt_failed() {
        let bench = Bench::with_a_server_that_never_lists_its_tools();
        let words = Words::default();
        let thread = crate::new_thread();
        let server = Server::start(&bench.desk, thread, &bench.setup, &words);
        let server = Arc::new(server.await.unwrap());
        let learning = tokio::spawn({
            let (server, desk) = (server.clone(), bench.desk.clone());
            async move { server.learn(&desk).await }
        });
        bench.until_asked_for_tools(1).await;
        server.client.end().await;
        let why = learning.await.unwrap().unwrap_err();
        assert_eq!(why.cause, Cause::Ended);
        assert_eq!(bench.known().problem, None);
    }
}
