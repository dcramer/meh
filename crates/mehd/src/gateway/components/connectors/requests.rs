use super::{
    adding::add_connector,
    icons::{get_icon, look_for_icons},
    keys::{remove_connector_key, set_connector_key},
    offers::get_offers,
    serving,
    skills::{get_connector_skill, get_connector_skill_file, is_there, turn_connector_skill},
    state::Known,
    store, tools_of,
    trying::{again, try_connector},
    was_removed,
};
use crate::{
    gateway::{
        Gateway, Result, View,
        shared::{access::Caller, account, api::Routes, settings::set, sign_ins},
    },
    mcp::shortened,
    now_ms,
    store::connector_calls,
};
use meh_link::{
    answer::read,
    api::{
        calls::{
            Call, ConnectorCalls, Did, GetConnectorCalls, LONGEST_ERROR, LONGEST_TOOL, MOST,
            OnADevice,
        },
        connectors::{ChangeConnector, ConnectorPage, FinishSignIn, GetConnector, RemoveConnector},
        extensions::{WriteToAccount, Written},
        order::CallsOfConnector,
        tools::{ConnectorTools, GetConnectorTools},
    },
    seen,
    shared::Whose,
};
use meh_proto::id::{ConnectorId, DeviceId};
use std::{cmp::Reverse, time::Duration};
use tokio::task::JoinSet;
use tracing::Instrument;

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
const MOST_BYTES_IN_A_CHARACTER: usize = 4;

pub fn routes() -> Routes {
    Routes::default()
        .on(get_connector)
        .on(get_connector_calls)
        .on(get_connector_tools)
        .on(get_connector_skill)
        .on(get_connector_skill_file)
        .on(turn_connector_skill)
        .on(write_to_account)
        .on(add_connector)
        .on(get_offers)
        .on(set_connector_key)
        .on(remove_connector_key)
        .on(sign_ins::start)
        .on(finish)
        .on(sign_ins::sign_out)
        .on(try_connector)
        .on(look_for_icons)
        .file(get_icon)
        .on(set::<ChangeConnector>)
        .on(set::<RemoveConnector>)
}

pub(super) async fn write_to_account(
    gateway: Gateway,
    _: Caller,
    asked: WriteToAccount,
) -> Result<Written> {
    let id = asked.extension;
    let keeps = |did: &Did| {
        serving::called(&gateway, id.into(), |db| {
            store::put_from_settings(db, id, did)
        });
    };
    account::write(&gateway, asked, keeps).await
}

async fn finish(gateway: Gateway, caller: Caller, asked: FinishSignIn) -> Result<()> {
    sign_ins::finish(gateway, caller, asked, again).await
}

pub async fn get_connector(
    gateway: Gateway,
    _: Caller,
    asked: GetConnector,
) -> Result<ConnectorPage> {
    let id = asked.connector;
    gateway.with(|core| {
        let mut view = core.view();
        is_there(&view.index().state, id)?;
        serving::counts_again(&mut view)?;
        Ok(Known::of(&view).page(id))
    })
}

pub async fn get_connector_tools(
    gateway: Gateway,
    _: Caller,
    GetConnectorTools { connector }: GetConnectorTools,
) -> Result<ConnectorTools> {
    gateway.with(|core| tools_there(&core.view(), connector))
}

pub(super) fn tools_there(view: &View, whose: Whose) -> Result<ConnectorTools> {
    match whose {
        Whose::Connector(id) => tools_of(view, id),
        Whose::Extension(_) => serving::described(view, whose),
    }
}

fn who_called(view: &View, connector: ConnectorId) -> Result<Vec<DeviceId>> {
    is_there(&view.index().state, connector.into())?;
    let workers = view.index().workers.iter();
    let called = workers.filter(|(_, info)| {
        let its = info.connectors.used.get(&connector);
        its.is_some_and(|its| its.called_ms.is_some())
    });
    Ok(called.map(|(worker, _)| *worker).collect())
}

fn of_a_service(view: &View, connector: Whose, most: usize) -> Option<Result<ConnectorCalls>> {
    serving::has_calls(&view.index().state, connector).then_some(())?;
    let kept = view.read(|db| {
        let calls = connector_calls::of(db, connector, most)?;
        Ok((calls, store::from_settings(db, connector, most)?))
    });
    let now = now_ms();
    let told = |call: Call| {
        let worker = view.index().threads.get(&call.thread)?.worker;
        cleaned(view, worker, call, now)
    };
    Some(kept.map(|(calls, from_settings)| {
        let calls: Vec<_> = calls.into_iter().filter_map(told).collect();
        ConnectorCalls {
            not_on_the_list: view.not_on_the_list(calls.iter().map(|its| its.call.thread)),
            calls,
            silent: vec![],
            from_settings,
        }
    }))
}

fn cleaned(view: &View, worker: DeviceId, call: Call, now: u64) -> Option<OnADevice> {
    let clean =
        |text: &str, most| shortened(&seen::on_one_line(text), most * MOST_BYTES_IN_A_CHARACTER);
    let listed = view.index().threads.get(&call.thread)?;
    let call = Call {
        did: Did {
            tool: clean(&call.did.tool, LONGEST_TOOL),
            error: call.did.error.map(|error| clean(&error, LONGEST_ERROR)),
            at_ms: call.did.at_ms.min(now),
            ..call.did
        },
        ..call
    };
    (listed.worker == worker).then_some(OnADevice { worker, call })
}

pub async fn get_connector_calls(
    gateway: Gateway,
    caller: Caller,
    asked: GetConnectorCalls,
) -> Result<ConnectorCalls> {
    let GetConnectorCalls { connector, most } = asked;
    let most = most.min(MOST);
    if let Some(calls) = gateway.with(|core| of_a_service(&core.view(), connector, most)) {
        return calls;
    }
    let connector = connector.connector().ok_or_else(was_removed)?;
    let workers = gateway.with(|core| who_called(&core.view(), connector))?;
    let mut asking = JoinSet::new();
    for worker in workers {
        let (gateway, caller) = (gateway.clone(), caller.clone());
        let what = CallsOfConnector { connector, most };
        let asks = async move {
            let answer = gateway.ask_device(&caller, worker, None, what.into(), ANSWERS_WITHIN);
            let answer = answer.await.ok();
            (
                worker,
                answer.and_then(|it| read::<CallsOfConnector>(it).ok()),
            )
        };
        asking.spawn(asks.in_current_span());
    }
    let answers = asking.join_all().await;
    let now = now_ms();
    Ok(gateway.with(|core| {
        let view = core.view();
        let mut all = ConnectorCalls::default();
        for (worker, answer) in answers {
            match answer {
                Some(calls) => {
                    let calls = calls.into_iter().take(most);
                    let calls = calls.filter_map(|call| cleaned(&view, worker, call, now));
                    all.calls.extend(calls);
                }
                None => all.silent.push(worker),
            }
        }
        all.calls.sort_by_key(|its| Reverse(its.call.did.at_ms));
        all.calls.truncate(most);
        all.silent.sort();
        all.not_on_the_list = view.not_on_the_list(all.calls.iter().map(|its| its.call.thread));
        all
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Adds, Bench, Laptop, Worker, connector};
    use meh_link::{
        api::{ConnectorUse, ConnectorsThere, Report, Scope, What, WorkerInfo},
        shared::McpServer,
    };
    use meh_proto::{
        event::{Event, EventKind, ModelChoice},
        id::{ProfileId, ProjectId, ThreadId},
        thread::Summary,
    };

    fn has_called(worker: &Worker, gateway: &Gateway, called_ms: Option<u64>) {
        let its = ConnectorUse {
            called_ms,
            ..ConnectorUse::default()
        };
        let info = WorkerInfo {
            connectors: ConnectorsThere {
                used: [(connector(), its)].into(),
            },
            ..WorkerInfo::default()
        };
        worker.reports(gateway, Report::Info { info });
    }

    fn runs_a_thread(worker: &Worker, gateway: &Gateway) -> ThreadId {
        let thread = ThreadId::made_at(1);
        let kind = EventKind::Created {
            title: "Fix race".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: None,
            is_sandboxed: false,
        };
        let created = Event {
            seq: 1,
            at_ms: 1,
            kind,
        };
        let project = ProjectId::made_at(1);
        let summary = Summary::start(&created).unwrap().into();
        let report = Report::Thread {
            thread,
            project,
            summary,
        };
        worker.reports(gateway, report);
        thread
    }

    fn call(thread: ThreadId, at_ms: u64) -> Call {
        Call {
            thread,
            did: Did {
                tool: "find".into(),
                at_ms,
                took_ms: 5,
                error: None,
            },
        }
    }

    async fn is_asked(worker: &mut Worker) -> u64 {
        let asks = |what: &What| matches!(what, What::CallsOfConnector(_));
        worker.is_asked(asks).await
    }

    #[tokio::test]
    async fn calls_come_from_each_device_that_made_some_newest_first() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let server = McpServer::Command {
            command: "notes".into(),
            args: vec![],
            secrets: vec![],
        };
        let (id, name) = (connector(), "Notes".into());
        Laptop::joins(gateway);
        gateway.set(Adds::Connector { id, name, server }).unwrap();
        let mut all: Vec<_> = (2..=4).map(|at| Worker::joins(gateway, at)).collect();
        let (mut never, mut other, mut one) =
            (all.pop().unwrap(), all.pop().unwrap(), all.pop().unwrap());
        has_called(&never, gateway, None);
        has_called(&one, gateway, Some(9));
        has_called(&other, gateway, Some(9));
        let (its, others) = (runs_a_thread(&one, gateway), runs_a_thread(&other, gateway));

        let ask = || {
            let (connector, most) = (connector().into(), 3);
            let asked = GetConnectorCalls { connector, most };
            let itself = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
            tokio::spawn(get_connector_calls(gateway.clone(), itself, asked))
        };
        let asked = ask();
        let strange = Call {
            did: Did {
                tool: "a\u{200b}\nb".into(),
                error: Some("x".repeat(LONGEST_ERROR * 9)),
                ..call(its, u64::MAX).did
            },
            thread: its,
        };
        let order = is_asked(&mut one).await;
        one.answers(
            gateway,
            order,
            &[strange, call(others, 8), call(its, 3), call(its, 1)],
        );
        let order = is_asked(&mut other).await;
        other.answers(
            gateway,
            order,
            &[call(others, 7), call(ThreadId::made_at(1), 6)],
        );
        let ConnectorCalls { calls, silent, .. } = asked.await.unwrap().unwrap();
        let from: Vec<_> = calls
            .iter()
            .map(|its| (its.worker, its.call.thread))
            .collect();
        assert_eq!(from, [(one.id, its), (other.id, others), (one.id, its)]);
        assert!(calls[0].call.did.at_ms <= now_ms());
        assert_eq!(calls[0].call.did.tool, "a b");
        assert!(calls[0].call.did.error.as_ref().unwrap().len() < LONGEST_ERROR * 5);
        assert_eq!(silent, []);
        assert!(never.wasnt_asked(|what| matches!(what, What::CallsOfConnector(_))));

        gateway.unlink(other.id, other.link);
        let asked = ask();
        let order = is_asked(&mut one).await;
        one.answers(gateway, order, &[call(its, 3)]);
        let ConnectorCalls { calls, silent, .. } = asked.await.unwrap().unwrap();
        assert_eq!((calls.len(), silent), (1, vec![other.id]));

        let asked = ask();
        is_asked(&mut one).await;
        meh_testing::passes(ANSWERS_WITHIN).await;
        let mut silent = meh_testing::soon(asked).await.unwrap().unwrap().silent;
        silent.sort_by_key(|id| *id != one.id);
        assert_eq!(silent, [one.id, other.id], "one that takes too long");
    }
}
