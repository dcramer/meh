use super::{State, state::show_each, tools_described};
use crate::gateway::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Did, Every, Job, Next},
};
use meh_link::{
    answer::read,
    api::{
        WorkerInfo, order,
        tools::ConnectorTools,
        work::{Key, Kind},
    },
    place,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const LONGEST: Duration = Duration::from_secs(15 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(14 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asking {
    refused: BTreeMap<ConnectorId, New>,
    ahead: BTreeMap<DeviceId, BTreeMap<ConnectorId, u64>>,
}

impl Asking {
    pub fn forget(&mut self, worker: DeviceId) {
        self.ahead.remove(&worker);
    }
}

#[derive(Clone, Debug, PartialEq)]
struct New {
    connector: ConnectorId,
    server: String,
    worker: DeviceId,
    link: u64,
    sum: String,
}

pub fn nobody_looked_in_the_future(step: &mut Step, worker: DeviceId, info: &mut WorkerInfo) {
    let (now, before) = (step.now_ms(), step.index().workers.get(&worker));
    let said_before = step.mine::<State>().asking.ahead.get(&worker);
    let mut ahead = BTreeMap::new();
    for (id, its) in &mut info.connectors.used {
        let said = its.looked_ms;
        let last = said_before.and_then(|before| before.get(id));
        if said <= now && last != Some(&said) {
            continue;
        }
        let before = before.and_then(|info| info.connectors.used.get(id));
        let same = before.filter(|before| {
            before.looked_ms > 0
                && last.is_none_or(|last| *last == said)
                && (&before.described, &before.server) == (&its.described, &its.server)
        });
        its.looked_ms = same.map_or(now, |before| before.looked_ms.min(now));
        ahead.insert(*id, said);
    }
    step.change(move |state: &mut State| {
        let all = &mut state.asking.ahead;
        all.remove(&worker);
        all.extend((!ahead.is_empty()).then_some((worker, ahead)));
    });
}

fn new_tools_of(view: &View, connector: ConnectorId) -> Option<New> {
    let (index, state) = (view.index(), view.mine::<State>());
    let looked = place::looked_at_its_tools(index, connector);
    let mut looked: Vec<_> = looked.into_iter().collect();
    looked.retain(|(_, its)| !its.described.is_empty() && !its.lacks_its_program);
    let before = state.tools.get(&connector).and_then(|its| its.by);
    let before = looked.iter().find(|(worker, _)| Some(*worker) == before);
    let (worker, its) = *before.or(looked.first())?;
    let new = New {
        connector,
        server: index.state.connectors[&connector].server.mark(),
        worker,
        link: view.link_to(worker)?,
        sum: its.described.clone(),
    };
    let known = state.tools.get(&connector);
    let is_known = known.is_some_and(|its| its.sum == new.sum && its.by == Some(worker));
    let is_refused = state.asking.refused.get(&connector) == Some(&new);
    (!is_known && !is_refused).then_some(new)
}

fn key(connector: ConnectorId) -> Key {
    Key::new(Kind::ConnectorTools, connector.to_string())
}

pub fn ask_for_new_tools(view: &mut View) {
    let connectors = view.index().state.connectors.iter();
    let there = connectors.filter(|(_, its)| its.server.is_on_the_device());
    let new = there.filter(|(id, _)| new_tools_of(view, **id).is_some());
    for connector in new.map(|(id, _)| *id).collect::<Vec<_>>() {
        let job = Job {
            key: key(connector),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST,
            is_shown: false,
        };
        view.work(|work| {
            work.want(job, move |gateway, _| describe(gateway, connector));
            work.again(&key(connector));
        });
    }
}

async fn describe(gateway: Gateway, connector: ConnectorId) -> Did {
    let Some(new) = gateway.with(|core| new_tools_of(&core.view(), connector)) else {
        return Ok(Next::Never);
    };
    let what = order::DescribeConnector { connector }.into();
    let said = gateway.ask_device(None, new.worker, None, what, ANSWERS_WITHIN);
    let said = said.await;
    let its = said.and_then(|said| Ok(read::<order::DescribeConnector>(said)?));
    gateway.with(|core| {
        if new_tools_of(&core.view(), connector).as_ref() == Some(&new) {
            let kept = its.and_then(|its| {
                is_what_it_was_asked_for(&new, &its)?;
                core.save(While::ItsTheGateway, Keep::Soon, |step| {
                    let gone = BTreeSet::new();
                    let (server, by) = (new.server.clone(), Some(new.worker));
                    tools_described(step, connector, server, by, &its, &gone)
                })
            });
            let mut view = core.view();
            let refused = &mut view.mine_mut::<State>().asking.refused;
            match kept {
                Ok(()) => drop(refused.remove(&connector)),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't get what a connector's tools do");
                    refused.insert(connector, new);
                }
            }
        }
        let mut view = core.view();
        show_each(&mut view);
        ask_for_new_tools(&mut view);
    });
    Ok(Next::Never)
}

fn is_what_it_was_asked_for(new: &New, its: &ConnectorTools) -> Result<()> {
    match its.sum == new.sum {
        true => Ok(()),
        false => {
            let why = "it described other tools than it was asked for";
            Err(GatewayError::Worker(why.into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gateway::{
            bench::{Adds, Bench, Laptop, Worker, connector},
            components::connectors,
        },
        mcp::skills::NotWhole,
    };
    use meh_link::{
        answer::{Failure, FailureKind},
        api::{
            ConnectorUse, ConnectorsThere, Report, What, WorkerInfo, connectors::RemoveConnector,
            settings::Change, tools::ConnectorTool,
        },
        shared::McpServer,
    };
    use meh_proto::id::ProjectId;

    trait Describes {
        fn has(&self, gateway: &Gateway, described: &str, looked_ms: u64);
        fn has_from(&self, server: &str, gateway: &Gateway, described: &str, looked_ms: u64);
        fn has_no_program(&self, gateway: &Gateway, described: &str, looked_ms: u64);
        fn says(&self, gateway: &Gateway, its: ConnectorUse);
    }

    impl Describes for Worker {
        fn has(&self, gateway: &Gateway, described: &str, looked_ms: u64) {
            self.has_from("", gateway, described, looked_ms);
        }

        fn has_from(&self, server: &str, gateway: &Gateway, described: &str, looked_ms: u64) {
            let its = ConnectorUse {
                looked_ms,
                described: described.into(),
                server: server.into(),
                ..ConnectorUse::default()
            };
            self.says(gateway, its);
        }

        fn has_no_program(&self, gateway: &Gateway, described: &str, looked_ms: u64) {
            let its = ConnectorUse {
                looked_ms,
                described: described.into(),
                lacks_its_program: true,
                ..ConnectorUse::default()
            };
            self.says(gateway, its);
        }

        fn says(&self, gateway: &Gateway, its: ConnectorUse) {
            let info = WorkerInfo {
                connectors: ConnectorsThere {
                    used: [(connector(), its)].into(),
                    ..ConnectorsThere::default()
                },
                ..WorkerInfo::default()
            };
            self.reports(gateway, Report::Info { info });
        }
    }

    fn to_describe(what: &What) -> bool {
        matches!(what, What::DescribeConnector(_))
    }

    fn has_it_at(_laptop: &mut Laptop, gateway: &Gateway, command: &str) {
        let (id, name, server) = (connector(), "Notes".into(), at(command));
        gateway.set(Adds::Connector { id, name, server }).unwrap();
    }

    fn uses_it_in_a_project(_laptop: &mut Laptop, gateway: &Gateway) {
        let id = ProjectId::made_at(1);
        let (name, remote) = ("api".into(), Some("git@github.com:acme/api.git".into()));
        gateway.set(Adds::Project { id, name }).unwrap();
        gateway.set(Adds::Remote { id, remote }).unwrap();
    }

    fn has_a_connector(gateway: &Gateway) -> Laptop {
        let mut laptop = Laptop::joins(gateway);
        has_it_at(&mut laptop, gateway, "notes");
        laptop
    }

    fn at(command: &str) -> McpServer {
        McpServer::Command {
            command: command.into(),
            args: vec![],
            secrets: vec![],
        }
    }

    fn tools(sum: &str) -> ConnectorTools {
        let tool = ConnectorTool {
            name: format!("find-{sum}"),
            ..ConnectorTool::default()
        };
        ConnectorTools {
            sum: sum.into(),
            tools: vec![tool],
            ..ConnectorTools::default()
        }
    }

    async fn until_known(gateway: &Gateway, sum: &str) {
        let known = async || gateway.index().connector_tools.get(&connector()).cloned();
        meh_testing::until(known, |known| known.as_deref() == Some(sum)).await;
        assert_eq!(gateway.tools_of(connector()).unwrap(), tools(sum));
    }

    fn that_works() -> Bench {
        let bench = Bench::new();
        tokio::spawn(bench.gateway.clone().works());
        bench
    }

    fn is_asked(gateway: &Gateway) -> bool {
        gateway.with(|core| {
            let mut view = core.view();
            let is_new = new_tools_of(&view, connector()).is_some();
            is_new || view.work(|work| work.joins(&key(connector()))).is_some()
        })
    }

    async fn until_nobody_is_asked(gateway: &Gateway) {
        meh_testing::until(async || is_asked(gateway), |is_asked| !is_asked).await;
    }

    #[tokio::test]
    async fn new_tools_are_asked_for_once_and_known_without_the_device() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let (mut one, mut other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        let _laptop = has_a_connector(gateway);
        assert!(gateway.tools_of(connector()).is_err());
        one.has(gateway, "a", 5);
        one.has(gateway, "a", 6);
        other.has(gateway, "a", 5);
        let order = one.is_asked(to_describe).await;
        one.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        until_nobody_is_asked(gateway).await;
        other.has(gateway, "a", 7);
        assert!(one.wasnt_asked(to_describe) && other.wasnt_asked(to_describe));

        one.has(gateway, "b", 8);
        let order = one.is_asked(to_describe).await;
        one.has(gateway, "c", 9);
        one.answers(gateway, order, &tools("b"));
        let order = one.is_asked(to_describe).await;
        one.answers(gateway, order, &tools("c"));
        until_known(gateway, "c").await;

        gateway.unlink(one.id, one.link);
        until_known(gateway, "c").await;
        until_known(&bench.opened_again(), "c").await;

        gateway
            .set(RemoveConnector {
                connector: connector(),
            })
            .unwrap();
        assert!(gateway.index().connector_tools.is_empty());
        assert!(gateway.tools_of(connector()).is_err());
        assert!(bench.opened_again().index().connector_tools.is_empty());
    }

    #[tokio::test]
    async fn one_device_says_what_it_has_until_it_has_it_no_more() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let (mut one, mut other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        let _laptop = has_a_connector(gateway);
        let leads_to = |gateway: &Gateway| {
            gateway.with(|core| {
                let its = connectors::has_skills(&core.view(), connector().into());
                its.unwrap().leads_to
            })
        };
        one.has(gateway, "a", 5);
        let order = one.is_asked(to_describe).await;
        one.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        let first = leads_to(gateway);
        other.has(gateway, "b", 8);
        assert!(!is_asked(gateway) && other.wasnt_asked(to_describe));
        gateway.unlink(one.id, one.link);
        other.has(gateway, "b", 9);
        assert!(!is_asked(gateway), "it's only off");
        assert_eq!(leads_to(gateway), first);
        assert_eq!(leads_to(&bench.opened_again()), first);

        one.comes_back(gateway);
        one.has_no_program(gateway, "a", 10);
        let order = other.is_asked(to_describe).await;
        other.answers(gateway, order, &tools("b"));
        until_known(gateway, "b").await;
        assert_ne!(leads_to(gateway), first, "so trust ends");
    }

    #[tokio::test]
    async fn only_the_device_that_lists_a_skill_can_say_its_gone() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let (mut one, mut other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        let _laptop = has_a_connector(gateway);
        one.has(gateway, "a", 5);
        let order = one.is_asked(to_describe).await;
        one.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        other.has(gateway, "b", 5);

        let fetches = || {
            let gateway = gateway.clone();
            tokio::spawn(async move {
                let whose = connector().into();
                connectors::skills::copy_of_a_skill(&gateway, whose, "skill://notes", "2").await
            })
        };
        let to_copy = |what: &What| matches!(what, What::CopyOfSkill(_));
        let no = || Failure::new(FailureKind::Gone, "it has another version now");
        gateway.unlink(one.id, one.link);
        let fetched = fetches();
        let order = other.is_asked(to_copy).await;
        other.refuses(gateway, order, no());
        let fetched = fetched.await.unwrap();
        assert!(
            matches!(fetched, Err(NotWhole::Because(_))),
            "it's only off"
        );

        one.comes_back(gateway);
        one.has(gateway, "a", 6);
        let fetched = fetches();
        let order = one.is_asked(to_copy).await;
        one.refuses(gateway, order, no());
        let fetched = fetched.await.unwrap();
        assert!(matches!(fetched, Err(NotWhole::IsAnother(_))));
    }

    #[tokio::test]
    async fn a_device_that_couldnt_answer_isnt_asked_again_until_something_changes() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let mut worker = Worker::joins(gateway, 2);
        has_a_connector(gateway);
        worker.has(gateway, "a", 5);
        worker.is_asked(to_describe).await;
        gateway.unlink(worker.id, worker.link);
        until_nobody_is_asked(gateway).await;

        worker.comes_back(gateway);
        let mut huge = tools("a");
        huge.tools[0].about = "a".repeat(2 * 1024 * 1024);
        for (sum, answer) in [("a", huge), ("b", tools("z"))] {
            worker.has(gateway, sum, 5);
            let order = worker.is_asked(to_describe).await;
            worker.answers(gateway, order, &answer);
            until_nobody_is_asked(gateway).await;
            assert!(gateway.index().connector_tools.is_empty());
            worker.has(gateway, sum, 6);
            assert!(!is_asked(gateway) && worker.wasnt_asked(to_describe));
        }

        gateway.unlink(worker.id, worker.link);
        worker.comes_back(gateway);
        worker.has(gateway, "b", 6);
        let order = worker.is_asked(to_describe).await;
        worker.answers(gateway, order, &tools("b"));
        until_known(gateway, "b").await;
    }

    #[tokio::test]
    async fn only_a_device_with_a_reason_says_what_the_tools_are() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let (mut one, mut other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        let mut laptop = has_a_connector(gateway);
        uses_it_in_a_project(&mut laptop, gateway);
        let (id, on) = (other.id, false);
        gateway
            .set(Change::DeviceThreads { device: id, on })
            .unwrap();
        other.has(gateway, "strange", u64::MAX);
        let strange = other.is_asked(to_describe).await;
        one.has(gateway, "a", crate::now_ms());
        other.answers(gateway, strange, &tools("strange"));
        let order = one.is_asked(to_describe).await;
        assert!(
            gateway.index().connector_tools.is_empty(),
            "it has no reason now"
        );
        one.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        until_nobody_is_asked(gateway).await;
        other.has(gateway, "stranger", u64::MAX);
        assert!(!is_asked(gateway) && other.wasnt_asked(to_describe));
        until_known(gateway, "a").await;
    }

    #[tokio::test]
    async fn nobody_looks_in_the_future() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let (one, other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        has_a_connector(gateway);
        let looked = |worker: &Worker| {
            gateway.index().workers[&worker.id].connectors.used[&connector()].looked_ms
        };
        one.has(gateway, "a", u64::MAX);
        let first = looked(&one);
        assert!(first <= crate::now_ms());
        meh_testing::until(async || crate::now_ms(), |now| *now > first).await;
        one.has(gateway, "a", u64::MAX);
        assert_eq!(looked(&one), first, "saying it again isn't looking again");
        one.has(gateway, "a", u64::MAX - 1);
        let again = looked(&one);
        assert!(again > first, "it looked again and found the same");
        let later = meh_testing::until(async || crate::now_ms(), |now| *now > again).await;
        other.has(gateway, "b", later);
        assert_eq!(looked(&other), later);
        assert_eq!(
            gateway
                .with(|core| new_tools_of(&core.view(), connector()))
                .unwrap()
                .sum,
            "b"
        );
        assert_eq!(
            bench.opened_again().index().workers[&one.id]
                .connectors
                .used[&connector()]
                .looked_ms,
            again
        );
    }

    #[tokio::test]
    async fn a_server_that_moved_takes_its_tools_along() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let mut worker = Worker::joins(gateway, 2);
        let mut laptop = has_a_connector(gateway);
        let (before, now) = (at("notes").mark(), at("notes-2").mark());
        worker.has_from(&before, gateway, "a", 5);
        let order = worker.is_asked(to_describe).await;
        worker.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        until_nobody_is_asked(gateway).await;

        worker.has_from(&before, gateway, "b", 6);
        let order = worker.is_asked(to_describe).await;
        has_it_at(&mut laptop, gateway, "notes-2");
        assert!(gateway.tools_of(connector()).is_err());
        assert!(gateway.index().connector_tools.is_empty());
        worker.answers(gateway, order, &tools("b"));
        until_nobody_is_asked(gateway).await;
        worker.has_from(&before, gateway, "b", 7);
        assert!(gateway.tools_of(connector()).is_err() && worker.wasnt_asked(to_describe));
        assert!(bench.opened_again().tools_of(connector()).is_err());

        worker.has_from(&now, gateway, "c", 8);
        let order = worker.is_asked(to_describe).await;
        worker.answers(gateway, order, &tools("c"));
        until_known(gateway, "c").await;
    }

    #[tokio::test]
    async fn an_older_meh_isnt_asked() {
        let bench = that_works();
        let gateway = &bench.gateway;
        let (mut worker, mut older) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        has_a_connector(gateway);
        older.has(gateway, "", 9);
        assert!(older.wasnt_asked(to_describe));
        worker.has(gateway, "a", 5);
        let order = worker.is_asked(to_describe).await;
        worker.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        assert!(older.wasnt_asked(to_describe));
    }
}
