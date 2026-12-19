use crate::gateway::{
    Core, Gateway, GatewayError, Keep, Result, components::connectors, together::reports,
};
use meh_link::{
    api::{WorkerInfo, order, tools::ConnectorTools},
    place,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(in crate::gateway) struct Asking {
    under_way: BTreeSet<ConnectorId>,
    refused: BTreeMap<ConnectorId, New>,
    ahead: BTreeMap<DeviceId, BTreeMap<ConnectorId, u64>>,
}

#[derive(Clone, PartialEq)]
struct New {
    connector: ConnectorId,
    server: String,
    worker: DeviceId,
    link: u64,
    sum: String,
}

impl Core {
    pub(in crate::gateway) fn nobody_looked_in_the_future(
        &mut self,
        worker: DeviceId,
        info: &mut WorkerInfo,
        now: u64,
    ) {
        let before = self.index.workers.get(&worker);
        let said_before = self.asking_for_tools.ahead.remove(&worker);
        let said_before = said_before.unwrap_or_default();
        let mut ahead = BTreeMap::new();
        for (id, its) in &mut info.connectors {
            let (said, last) = (its.looked_ms, said_before.get(id));
            if said <= now && last != Some(&said) {
                continue;
            }
            let before = before.and_then(|info| info.connectors.get(id));
            let same = before.filter(|before| {
                before.looked_ms > 0
                    && last.is_none_or(|last| *last == said)
                    && (&before.described, &before.server) == (&its.described, &its.server)
            });
            its.looked_ms = same.map_or(now, |before| before.looked_ms.min(now));
            ahead.insert(*id, said);
        }
        if !ahead.is_empty() {
            self.asking_for_tools.ahead.insert(worker, ahead);
        }
    }

    fn new_tools(&self) -> Vec<New> {
        let connectors = self.index.state.connectors.keys();
        let new = connectors.filter_map(|connector| self.new_tools_of(*connector));
        new.collect()
    }

    fn new_tools_of(&self, connector: ConnectorId) -> Option<New> {
        let looked = place::looked_at_its_tools(&self.index, connector);
        let mut looked = looked.into_iter();
        let (worker, its) = looked.find(|(_, its)| !its.described.is_empty())?;
        let new = New {
            connector,
            server: self.index.state.connectors[&connector].server.mark(),
            worker,
            link: self.links.get(&worker)?.id,
            sum: its.described.clone(),
        };
        let is_known = self.index.connector_tools.get(&connector) == Some(&new.sum);
        let is_refused = self.asking_for_tools.refused.get(&connector) == Some(&new);
        (!is_known && !is_refused).then_some(new)
    }

    fn takes_tools(&mut self, new: &New, answer: Result<ConnectorTools>) {
        let connector = new.connector;
        if self.new_tools_of(connector).as_ref() != Some(new) {
            return;
        }
        let kept = answer.and_then(|its| self.keep_tools(new, &its));
        match &kept {
            Ok(()) => drop(self.asking_for_tools.refused.remove(&connector)),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't get what a connector's tools do");
                let refused = &mut self.asking_for_tools.refused;
                refused.insert(connector, new.clone());
            }
        }
    }

    fn keep_tools(&mut self, new: &New, its: &ConnectorTools) -> Result<()> {
        if its.sum != new.sum {
            let why = "it described other tools than it was asked for";
            return Err(GatewayError::Worker(why.into()));
        }
        reports::tools(self, new.connector, new.server.clone(), its)
    }
}

impl Gateway {
    pub(in crate::gateway) fn ask_for_new_tools(&self, core: &mut Core) {
        for new in core.new_tools() {
            if core.asking_for_tools.under_way.insert(new.connector) {
                let gateway = self.clone();
                tokio::spawn(async move { gateway.ask_for_tools(new).await });
            }
        }
    }

    async fn ask_for_tools(&self, mut new: New) {
        loop {
            let connector = new.connector;
            let what = order::DescribeConnector { connector };
            let answer = self.order(new.worker, None, what).await;
            let mut core = self.core();
            core.takes_tools(&new, answer);
            match core.new_tools_of(connector) {
                Some(next) if next != new => new = next,
                _ => {
                    core.asking_for_tools.under_way.remove(&connector);
                    return;
                }
            }
        }
    }

    pub fn tools_of(&self, connector: ConnectorId) -> Result<ConnectorTools> {
        connectors::tools_of(&self.core().store.begin(Keep::Soon)?, connector)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, Laptop};
    use meh_link::{
        api::{ConnectorUse, Order, Report, What, WorkerInfo, tools::ConnectorTool},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{McpServer, Op},
    };
    use meh_proto::id::ProjectId;
    use std::sync::LazyLock;
    use tokio::sync::mpsc::UnboundedReceiver;

    struct Worker {
        id: DeviceId,
        link: u64,
        orders: UnboundedReceiver<Order>,
    }

    impl Worker {
        fn joins(gateway: &Gateway, at: u64) -> Self {
            let id = DeviceId::made_at(at);
            let device = Introduction {
                id,
                key: DeviceKey::generate().public(),
                name: format!("gpu-{at}"),
                kind: DeviceKind::Computer,
            };
            gateway.set(Op::Device { device }).unwrap();
            let (link, orders) = gateway.link(id);
            Self { id, link, orders }
        }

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
            let info = WorkerInfo {
                connectors: [(connector(), its)].into(),
                ..WorkerInfo::default()
            };
            self.reports(gateway, Report::Info { info });
        }

        fn reports(&self, gateway: &Gateway, report: Report) {
            gateway.report(self.id, self.link, vec![report]).unwrap();
        }

        async fn is_asked(&mut self) -> u64 {
            let asked = async {
                loop {
                    let order = self.orders.recv().await.unwrap();
                    if matches!(order.what, What::DescribeConnector(_)) {
                        return order.id;
                    }
                }
            };
            meh_testing::soon(asked).await
        }

        fn wasnt_asked(&mut self) -> bool {
            let mut orders = std::iter::from_fn(|| self.orders.try_recv().ok());
            orders.all(|order| !matches!(order.what, What::DescribeConnector(_)))
        }

        fn answers(&self, gateway: &Gateway, order: u64, its: &ConnectorTools) {
            let result = Ok(serde_json::to_value(its).unwrap());
            self.reports(gateway, Report::Answer { order, result });
        }
    }

    fn connector() -> ConnectorId {
        static ONE: LazyLock<ConnectorId> = LazyLock::new(|| ConnectorId::made_at(1));
        *ONE
    }

    fn has_it_at(laptop: &mut Laptop, gateway: &Gateway, command: &str) {
        let (id, name, server) = (connector(), "Notes".into(), at(command));
        laptop.changes(gateway, Op::Connector { id, name, server });
    }

    fn uses_it_in_a_project(laptop: &mut Laptop, gateway: &Gateway) {
        let id = ProjectId::made_at(1);
        let (name, remote) = ("api".into(), Some("git@github.com:acme/api.git".into()));
        laptop.changes(gateway, Op::Project { id, name });
        laptop.changes(gateway, Op::ProjectRemote { id, remote });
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

    async fn until_nobody_is_asked(gateway: &Gateway) {
        let asked = async || gateway.core().asking_for_tools.under_way.len();
        meh_testing::until(asked, |asked| *asked == 0).await;
    }

    #[tokio::test]
    async fn new_tools_are_asked_for_once_and_known_without_the_device() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (mut one, mut other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        let mut laptop = has_a_connector(gateway);
        assert!(gateway.tools_of(connector()).is_err());
        one.has(gateway, "a", 5);
        one.has(gateway, "a", 6);
        other.has(gateway, "a", 5);
        let order = one.is_asked().await;
        one.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        until_nobody_is_asked(gateway).await;
        other.has(gateway, "a", 7);
        assert!(one.wasnt_asked() && other.wasnt_asked());

        other.has(gateway, "b", 8);
        let order = other.is_asked().await;
        one.has(gateway, "c", 9);
        other.answers(gateway, order, &tools("b"));
        let order = one.is_asked().await;
        one.answers(gateway, order, &tools("c"));
        until_known(gateway, "c").await;

        gateway.unlink(one.id, one.link);
        until_known(gateway, "c").await;
        until_known(&bench.opened_again(), "c").await;

        laptop.changes(gateway, Op::ConnectorGone { id: connector() });
        assert!(gateway.index().connector_tools.is_empty());
        assert!(gateway.tools_of(connector()).is_err());
        assert!(bench.opened_again().index().connector_tools.is_empty());
    }

    #[tokio::test]
    async fn a_device_that_couldnt_answer_isnt_asked_again_until_something_changes() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let mut worker = Worker::joins(gateway, 2);
        has_a_connector(gateway);
        worker.has(gateway, "a", 5);
        worker.is_asked().await;
        gateway.unlink(worker.id, worker.link);
        until_nobody_is_asked(gateway).await;

        (worker.link, worker.orders) = gateway.link(worker.id);
        let mut huge = tools("a");
        huge.tools[0].about = "a".repeat(2 * 1024 * 1024);
        for (sum, answer) in [("a", huge), ("b", tools("z"))] {
            worker.has(gateway, sum, 5);
            let order = worker.is_asked().await;
            worker.answers(gateway, order, &answer);
            until_nobody_is_asked(gateway).await;
            assert!(gateway.index().connector_tools.is_empty());
            worker.has(gateway, sum, 6);
            assert!(gateway.core().asking_for_tools.under_way.is_empty() && worker.wasnt_asked());
        }

        gateway.unlink(worker.id, worker.link);
        (worker.link, worker.orders) = gateway.link(worker.id);
        worker.has(gateway, "b", 6);
        let order = worker.is_asked().await;
        worker.answers(gateway, order, &tools("b"));
        until_known(gateway, "b").await;
    }

    #[tokio::test]
    async fn only_a_device_with_a_reason_says_what_the_tools_are() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (mut one, mut other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        let mut laptop = has_a_connector(gateway);
        uses_it_in_a_project(&mut laptop, gateway);
        let (id, on) = (other.id, false);
        laptop.changes(gateway, Op::DeviceThreads { id, on });
        other.has(gateway, "strange", u64::MAX);
        let strange = other.is_asked().await;
        one.has(gateway, "a", crate::now_ms());
        other.answers(gateway, strange, &tools("strange"));
        let order = one.is_asked().await;
        assert!(
            gateway.index().connector_tools.is_empty(),
            "it has no reason now"
        );
        one.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        until_nobody_is_asked(gateway).await;
        other.has(gateway, "stranger", u64::MAX);
        assert!(gateway.core().asking_for_tools.under_way.is_empty() && other.wasnt_asked());
        until_known(gateway, "a").await;
    }

    #[tokio::test]
    async fn nobody_looks_in_the_future() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (one, other) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        has_a_connector(gateway);
        let looked = |worker: &Worker| {
            gateway.index().workers[&worker.id].connectors[&connector()].looked_ms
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
        assert_eq!(gateway.core().new_tools_of(connector()).unwrap().sum, "b");
        assert_eq!(
            bench.opened_again().index().workers[&one.id].connectors[&connector()].looked_ms,
            again
        );
    }

    #[tokio::test]
    async fn a_server_that_moved_takes_its_tools_along() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let mut worker = Worker::joins(gateway, 2);
        let mut laptop = has_a_connector(gateway);
        let (before, now) = (at("notes").mark(), at("notes-2").mark());
        worker.has_from(&before, gateway, "a", 5);
        let order = worker.is_asked().await;
        worker.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        until_nobody_is_asked(gateway).await;

        worker.has_from(&before, gateway, "b", 6);
        let order = worker.is_asked().await;
        has_it_at(&mut laptop, gateway, "notes-2");
        assert!(gateway.tools_of(connector()).is_err());
        assert!(gateway.index().connector_tools.is_empty());
        worker.answers(gateway, order, &tools("b"));
        until_nobody_is_asked(gateway).await;
        worker.has_from(&before, gateway, "b", 7);
        assert!(gateway.tools_of(connector()).is_err() && worker.wasnt_asked());
        assert!(bench.opened_again().tools_of(connector()).is_err());

        worker.has_from(&now, gateway, "c", 8);
        let order = worker.is_asked().await;
        worker.answers(gateway, order, &tools("c"));
        until_known(gateway, "c").await;
    }

    #[tokio::test]
    async fn an_older_meh_isnt_asked() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (mut worker, mut older) = (Worker::joins(gateway, 2), Worker::joins(gateway, 3));
        has_a_connector(gateway);
        older.has(gateway, "", 9);
        assert!(older.wasnt_asked());
        worker.has(gateway, "a", 5);
        let order = worker.is_asked().await;
        worker.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
        assert!(older.wasnt_asked());
    }
}
