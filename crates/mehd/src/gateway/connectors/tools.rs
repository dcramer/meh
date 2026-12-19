use super::super::{Core, Gateway, GatewayError, Result, store::Store};
use meh_link::api::{News, order, tools::ConnectorTools};
use meh_proto::id::{ConnectorId, DeviceId};
use serde::Deserialize;
use std::collections::BTreeMap;

const KIND: &str = "connector_tools";
const MOST_BYTES: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
struct ItsSum {
    sum: String,
}

pub(in crate::gateway) fn kept(store: &Store) -> Result<BTreeMap<ConnectorId, String>> {
    let kept = store.kept_or_dropped::<ConnectorId, ItsSum>(KIND)?;
    Ok(kept.into_iter().map(|(id, its)| (id, its.sum)).collect())
}

#[derive(Clone, PartialEq)]
struct New {
    connector: ConnectorId,
    worker: DeviceId,
    sum: String,
}

impl Core {
    fn new_tools(&self) -> Vec<New> {
        let connectors = self.index.state.connectors.keys();
        let new = connectors.filter_map(|connector| self.new_tools_of(*connector));
        new.collect()
    }

    fn new_tools_of(&self, connector: ConnectorId) -> Option<New> {
        let workers = self.index.workers.iter();
        let looked = workers.filter_map(|(worker, info)| {
            let its = info.connectors.get(&connector)?;
            (!its.described.is_empty()).then_some((worker, its))
        });
        let (worker, its) = looked.max_by_key(|(_, its)| its.looked_ms)?;
        let is_known = self.index.connector_tools.get(&connector) == Some(&its.described);
        (!is_known).then(|| New {
            connector,
            worker: *worker,
            sum: its.described.clone(),
        })
    }

    fn keep_tools(&mut self, connector: ConnectorId, its: &ConnectorTools) -> bool {
        let is_there = self.index.state.connectors.contains_key(&connector);
        let is_small = serde_json::to_vec(its).is_ok_and(|its| its.len() <= MOST_BYTES);
        if !is_there || !is_small {
            return false;
        }
        if let Err(error) = self.store.keep(KIND, &connector, Some(its)) {
            meh_telemetry::report!(error, "couldn't save what a connector's tools do");
            return false;
        }
        let all = &mut self.index.index_mut().connector_tools;
        all.insert(connector, its.sum.clone());
        true
    }
}

impl Gateway {
    pub(in crate::gateway) fn ask_for_new_tools(&self, core: &mut Core) {
        for new in core.new_tools() {
            let is_online = core.links.get(&new.worker).is_some();
            if is_online && core.asking_for_tools.insert(new.connector) {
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
            match answer {
                Ok(its) => {
                    if core.keep_tools(connector, &its) {
                        self.tell_tools(&mut core);
                    }
                }
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't get what a connector's tools do");
                }
            }
            let next = core.new_tools_of(connector).filter(|next| *next != new);
            let Some(next) = next.filter(|next| core.links.get(&next.worker).is_some()) else {
                core.asking_for_tools.remove(&connector);
                return;
            };
            new = next;
        }
    }

    pub(in crate::gateway) fn forget_unused_tools(&self, core: &mut Core) {
        let connectors = &core.index.state.connectors;
        let known = core.index.connector_tools.keys();
        let gone: Vec<_> = known
            .filter(|id| !connectors.contains_key(id))
            .copied()
            .collect();
        for id in &gone {
            if let Err(error) = core.store.keep(KIND, id, None::<&()>) {
                meh_telemetry::report!(error, "couldn't forget what a connector's tools do");
            }
            core.index.index_mut().connector_tools.remove(id);
        }
        if !gone.is_empty() {
            self.tell_tools(core);
        }
    }

    fn tell_tools(&self, core: &mut Core) {
        let connector_tools = core.index.connector_tools.clone();
        core.index.show(News::ConnectorTools { connector_tools });
    }

    pub fn tools_of(&self, connector: ConnectorId) -> Result<ConnectorTools> {
        let its = self.core().store.kept_one(KIND, &connector)?;
        its.ok_or_else(|| GatewayError::Worker("nobody has looked at its tools yet".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::Bench;
    use meh_link::{
        api::{ConnectorUse, Order, Report, What, WorkerInfo, tools::ConnectorTool},
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
        shared::{Change, McpServer, Op, Signed},
    };
    use meh_proto::hlc::Clock;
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
            let its = ConnectorUse {
                looked_ms,
                described: described.into(),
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

    struct Laptop(DeviceId, DeviceKey, Clock);

    impl Laptop {
        fn joins(gateway: &Gateway) -> Self {
            let (id, key) = (DeviceId::made_at(9), DeviceKey::generate());
            let device = Introduction {
                id,
                key: key.public(),
                name: "laptop".into(),
                kind: DeviceKind::App,
            };
            gateway.set(Op::Device { device }).unwrap();
            Self(id, key, Clock::new(id))
        }

        fn changes(&mut self, gateway: &Gateway, op: Op) {
            let stamp = self.2.tick(crate::now_ms());
            let signed = Signed::new(&Change { stamp, op }, &self.1);
            gateway.change(self.0, &[signed]).unwrap();
        }
    }

    fn has_a_connector(gateway: &Gateway) -> Laptop {
        let mut laptop = Laptop::joins(gateway);
        let server = McpServer::Command {
            command: "notes".into(),
            args: vec![],
            secrets: vec![],
        };
        let (id, name) = (connector(), "Notes".into());
        laptop.changes(gateway, Op::Connector { id, name, server });
        laptop
    }

    fn tools(sum: &str) -> ConnectorTools {
        let tool = ConnectorTool {
            name: format!("find-{sum}"),
            ..ConnectorTool::default()
        };
        ConnectorTools {
            sum: sum.into(),
            tools: vec![tool],
        }
    }

    async fn until_known(gateway: &Gateway, sum: &str) {
        let known = async || gateway.index().connector_tools.get(&connector()).cloned();
        meh_testing::until(known, |known| known.as_deref() == Some(sum)).await;
        assert_eq!(gateway.tools_of(connector()).unwrap(), tools(sum));
    }

    async fn until_nobody_is_asked(gateway: &Gateway) {
        let asked = async || gateway.core().asking_for_tools.len();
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
    async fn a_device_that_leaves_or_says_too_much_is_asked_again_when_it_reports() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let mut worker = Worker::joins(gateway, 2);
        has_a_connector(gateway);
        worker.has(gateway, "", 5);
        assert!(worker.wasnt_asked(), "it's an older meh");
        worker.has(gateway, "a", 5);
        worker.is_asked().await;
        gateway.unlink(worker.id, worker.link);
        until_nobody_is_asked(gateway).await;

        (worker.link, worker.orders) = gateway.link(worker.id);
        worker.has(gateway, "a", 5);
        let order = worker.is_asked().await;
        let mut huge = tools("a");
        huge.tools[0].about = "a".repeat(MOST_BYTES);
        worker.answers(gateway, order, &huge);
        until_nobody_is_asked(gateway).await;
        assert!(gateway.index().connector_tools.is_empty());

        worker.has(gateway, "a", 5);
        let order = worker.is_asked().await;
        worker.answers(gateway, order, &tools("a"));
        until_known(gateway, "a").await;
    }
}
