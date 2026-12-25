use super::requests::{REPORTS_WITHIN, get_debug_report, get_load};
use crate::gateway::{
    Gateway, GatewayError, Result,
    bench::{Bench, Laptop, Worker},
    together::reports::has_measured,
};
use meh_link::{
    api::{
        Report, Scope, What,
        ask::Measured,
        devices::{GetDebugReport, GetLoad},
        for_worker::WorkerCommand,
        order,
    },
    load::{Load, LoadReport, Moment, moment_of},
};
use meh_proto::id::{DeviceId, ThreadId};

fn busy(cores: u32) -> Measured {
    let moment = Moment {
        at_ms: moment_of(crate::now_ms()),
        cpu_percent: 20,
        ..Moment::default()
    };
    Measured {
        load: Load {
            cores,
            ..Load::default()
        },
        moments: vec![moment],
        memory: [(ThreadId::made_at(1), 5)].into(),
        cpu: None,
        taken: Some(
            [(
                ThreadId::made_at(1),
                meh_link::disk::Taken::by_a_worktree(7),
            )]
            .into(),
        ),
        own: None,
        cleaned: None,
    }
}

fn says(gateway: &Gateway, device: DeviceId, its: &Measured) -> Result<()> {
    gateway.with(|core| has_measured(core, device, its))
}

async fn load_of(gateway: &Gateway, device: DeviceId) -> LoadReport {
    let caller = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
    let asked = GetLoad { device };
    get_load(gateway.clone(), caller, asked).await.unwrap()
}

#[tokio::test]
async fn how_busy_a_device_was_is_saved_whole_and_there_after_a_restart() {
    let bench = Bench::new();
    let worker = Worker::joins(&bench.gateway, 2);
    let its = busy(8);
    let refused = bench.refused_at_each_write(|| says(&bench.gateway, worker.id, &its));
    assert_eq!(refused, 2, "the last one, and its moment");
    let before = bench.everything();
    says(&bench.gateway, worker.id, &its).unwrap();
    assert_eq!(bench.everything(), before, "sent twice");
    let shown = load_of(&bench.gateway, worker.id).await;
    assert_eq!((&shown.load, &shown.moments), (&its.load, &its.moments));
    assert_eq!(shown.threads, [], "that one runs elsewhere");
    assert_eq!(load_of(&bench.opened_again(), worker.id).await, shown);

    bench.gateway.freeze("hermes").unwrap();
    let while_it_moves = says(&bench.gateway, worker.id, &its);
    let is_kept_there = matches!(while_it_moves, Err(GatewayError::Moving(_)));
    assert!(is_kept_there, "the gateway after this one gets it");
}

#[test]
fn only_a_device_that_runs_threads_says_how_busy_it_is() {
    let bench = Bench::new();
    let (app, stranger) = (Laptop::joins(&bench.gateway).id, DeviceId::made_at(9));
    let before = bench.everything();
    for device in [app, stranger] {
        let refused = says(&bench.gateway, device, &busy(8));
        assert!(matches!(refused, Err(GatewayError::NotPaired)));
    }
    assert_eq!(bench.everything(), before);
}

fn wants_a_report(what: &What) -> bool {
    let What::Worker(order::Worker { command }) = what else {
        return false;
    };
    matches!(command, WorkerCommand::DebugReport(_))
}

#[tokio::test(start_paused = true)]
async fn a_debug_report_names_who_is_off_and_who_is_slow_and_has_the_rest() {
    let bench = Bench::new();
    let gateway = bench.gateway.clone();
    let [mut fine, mut slow, off] = [2, 3, 4].map(|at| Worker::joins(&gateway, at));
    for worker in [&fine, &slow, &off] {
        let hello = Report::Hello {
            info: Default::default(),
            threads: Default::default(),
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        };
        worker.reports(&gateway, hello);
    }
    gateway.unlink(off.id, off.link);
    let caller = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
    let asking = get_debug_report(gateway.clone(), caller, GetDebugReport {});
    let asking = tokio::spawn(asking);
    let order = fine.is_asked(wants_a_report).await;
    slow.is_asked(wants_a_report).await;
    fine.answers(&gateway, order, "all is well");
    tokio::time::advance(REPORTS_WITHIN).await;
    let report = asking.await.unwrap().unwrap();
    let parts: Vec<_> = report.split("\n\n").collect();
    let told = "== gpu-3\nNo report: gpu-3 took too long to answer";
    assert!(parts[0].starts_with("meh gateway "), "{report}");
    assert_eq!(parts.last().unwrap(), &"== gpu-4\nOffline");
    assert!(parts.contains(&"== gpu-2\nall is well"), "{report}");
    assert!(parts.iter().any(|part| part.starts_with(told)), "{report}");
}
