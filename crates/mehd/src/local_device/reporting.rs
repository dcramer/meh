mod parts;

use super::LocalDevice;
use crate::{log_error, runner::Runtime, store::ends_a_turn, worker::Update};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{ErrorCode, Report, TerminalChunk, WorkerRequest},
    pairing::Bytes,
    rpc::RpcResult,
    shared::Profile,
};
use meh_proto::{
    event::EventKind,
    id::{ProfileId, ThreadId},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::sync::{Notify, broadcast, mpsc};

const BETWEEN_HELLOS: Duration = Duration::from_secs(2);
const LINKS_WITHIN: Duration = Duration::from_secs(5);
const MOST_ANSWERS: usize = 1024;
const MOST_REPORTS: usize = 1024;

type Watched = Mutex<HashSet<ThreadId>>;

pub(super) struct Reporting {
    reports: broadcast::Sender<Report>,
    watched: Mutex<Vec<Weak<Watched>>>,
    gateways: Mutex<Vec<mpsc::WeakSender<Report>>>,
    linked: Notify,
    heard: Mutex<Weak<Watched>>,
    refused: Mutex<Option<Refused>>,
}

impl Reporting {
    pub(super) fn new(runtime: &dyn Runtime) -> Self {
        let (reports, _) = broadcast::channel(MOST_REPORTS);
        if let Some(chunks) = runtime.terminal_output() {
            tokio::spawn(tell_what_terminals_say(chunks, reports.clone()));
        }
        Self {
            reports,
            watched: Mutex::default(),
            gateways: Mutex::default(),
            linked: Notify::new(),
            heard: Mutex::default(),
            refused: Mutex::default(),
        }
    }

    pub(super) fn is_broken(&self) -> bool {
        self.watched.is_poisoned() || self.gateways.is_poisoned()
    }

    #[cfg(test)]
    pub(super) fn listen(&self) -> broadcast::Receiver<Report> {
        self.reports.subscribe()
    }
}

async fn tell_what_terminals_say(
    mut chunks: broadcast::Receiver<(String, u64, Bytes)>,
    tell: broadcast::Sender<Report>,
) {
    loop {
        match chunks.recv().await {
            Ok((terminal, at, bytes)) => {
                let _ = tell.send(Report::Terminal {
                    terminal,
                    chunk: TerminalChunk { at, bytes },
                });
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

pub(super) struct Line(mpsc::Sender<Report>);

impl Line {
    pub(super) async fn asks(&self, ask: u64, what: WorkerRequest) -> bool {
        self.0.send(Report::Ask { ask, what }).await.is_ok()
    }

    pub(super) async fn closed(&self) {
        self.0.closed().await;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refused {
    pub code: ErrorCode,
    pub message: String,
}

impl Refused {
    pub fn way_back(&self) -> Option<&'static str> {
        let has_to_join_again = self.code == ErrorCode::NotPaired;
        has_to_join_again.then_some("meh setup reset, and then meh setup join <address>")
    }
}

impl LocalDevice {
    pub fn report(&self, report: Report) {
        let _ = self.0.reporting.reports.send(report);
    }

    pub fn is_open(&self, thread: ThreadId) -> bool {
        let all = self.0.reporting.watched.lock().unwrap();
        all.iter()
            .filter_map(Weak::upgrade)
            .any(|set| set.lock().unwrap().contains(&thread))
    }

    pub fn was_refused(&self, refused: Option<Refused>) {
        *self.0.reporting.refused.lock().unwrap() = refused;
    }

    pub fn refused(&self) -> Option<Refused> {
        self.0.reporting.refused.lock().unwrap().clone()
    }

    pub fn is_linked(&self) -> bool {
        self.0.reporting.heard.lock().unwrap().strong_count() > 0
    }

    pub(super) fn line(&self) -> Option<Line> {
        let gateways = self.0.reporting.gateways.lock().unwrap();
        gateways
            .iter()
            .filter_map(mpsc::WeakSender::upgrade)
            .find(|gateway| !gateway.is_closed())
            .map(Line)
    }

    pub fn reaches_gateway(&self) -> bool {
        self.line().is_some()
    }

    pub async fn wait_until_linked(&self) {
        let _ = tokio::time::timeout(LINKS_WITHIN, async {
            loop {
                let notified = self.0.reporting.linked.notified();
                if self.reaches_gateway() {
                    return;
                }
                notified.await;
            }
        })
        .await;
    }

    fn hello(&self, at_once: Option<usize>) -> Result<Vec<Report>, String> {
        let its_projects = self.0.worker.projects().map_err(error_string)?;
        let held = self.0.held.lock().unwrap();
        let (info, there) = (held.device_info.current().clone(), held.folders.clone());
        let projects = its_projects
            .into_iter()
            .filter_map(|id| Some((id, held.knows(id)?)))
            .collect();
        let is_signed_in_here = |profile: &Profile| {
            !profile.account.is_shared() && held.places.iter().any(|place| place.is_for(profile))
        };
        let profiles = held.settings.known_profiles().iter();
        let profiles = profiles
            .filter(|(_, profile)| is_signed_in_here(profile))
            .map(|(id, profile)| (*id, profile.clone()))
            .collect::<BTreeMap<_, _>>();
        drop(held);
        let (mut reports, last) =
            parts::of(self.0.worker.all().map_err(error_string)?, there, at_once);
        reports.push(Report::Hello {
            info,
            threads: last.threads,
            projects,
            profiles: profiles.into(),
            there: last.there,
            parts: reports.len(),
        });
        reports.extend(self.all_artifacts().map_err(error_string)?);
        Ok(reports)
    }

    pub async fn open(&self, threads_at_once: Option<usize>) -> (Session, mpsc::Receiver<Report>) {
        self.looks_at_its_hardware().await;
        self.report_space_folders();
        self.0
            .held
            .lock()
            .unwrap()
            .settings
            .may_come_from_another_gateway();
        let (out, received) = mpsc::channel(256);
        let watched = Arc::<Watched>::default();
        {
            let mut all = self.0.reporting.watched.lock().unwrap();
            all.retain(|watched| watched.strong_count() > 0);
            all.push(Arc::downgrade(&watched));
            let mut gateways = self.0.reporting.gateways.lock().unwrap();
            gateways.retain(|gateway| gateway.upgrade().is_some());
            gateways.push(out.downgrade());
        }
        self.0.reporting.linked.notify_waiters();
        log_error(
            "couldn't tell other devices what they missed",
            self.0.worker.try_letters_now(),
        );
        let (answers, given) = mpsc::channel(MOST_ANSWERS);
        let session = Session {
            local_device: self.clone(),
            out: out.clone(),
            answers,
            watched: watched.clone(),
        };
        let local_device = self.clone();
        let from = Sources {
            updates: self.0.worker.updates(),
            extra: self.0.reporting.reports.subscribe(),
            answers: given,
            threads_at_once,
        };
        let (handing_over, gateway) = (self.clone(), out.clone());
        tokio::spawn(async move {
            let all = async {
                tokio::join!(
                    handing_over.hand_over_usage(),
                    handing_over.hand_over_mismatches(),
                    handing_over.hand_over_load(),
                    handing_over.hand_over_space_memories(),
                )
            };
            tokio::select! {
                _ = all => {}
                () = gateway.closed() => {}
            }
        });
        tokio::spawn(async move {
            if let Err(error) = local_device.forward(&out, &watched, from).await {
                meh_telemetry::report!(error, "stopped reporting to a gateway");
            }
        });
        (session, received)
    }

    async fn forward(
        &self,
        out: &mpsc::Sender<Report>,
        watched: &Watched,
        Sources {
            mut updates,
            mut extra,
            mut answers,
            threads_at_once,
        }: Sources,
    ) -> Result<(), String> {
        let (mut say_hello, mut after_it) = (true, AfterIt::default());
        let mut said_last: Option<tokio::time::Instant> = None;
        loop {
            if std::mem::take(&mut say_hello) {
                if let Some(last) = said_last {
                    let sources = (&mut extra, &mut answers);
                    if !pauses(last + BETWEEN_HELLOS, out, sources, &mut after_it).await {
                        return Ok(());
                    }
                    updates = updates.resubscribe();
                }
                after_it.adds_all(&mut extra);
                let hello = self.hello(threads_at_once)?;
                let (load, models, quotas) = {
                    let held = self.0.held.lock().unwrap();
                    let is_there = |id: &ProfileId| {
                        !held.settings.have_been_heard() || held.settings.state().has_profile(*id)
                    };
                    let quotas = self.0.worker.quotas_of(is_there);
                    (held.load.clone(), held.models.clone(), quotas)
                };
                let load = load.map(|load| Report::Load { load });
                let models = models.map(|models| Report::Models { models });
                let quotas = quotas.into_iter();
                let quotas = quotas.map(|(profile, readings)| Report::Quota { profile, readings });
                let hello = hello.into_iter().chain(load).chain(models).chain(quotas);
                for report in hello.chain(after_it.take()) {
                    if out.send(report).await.is_err() {
                        return Ok(());
                    }
                }
                said_last = Some(tokio::time::Instant::now());
            }
            let reports = tokio::select! {
                biased;
                () = out.closed() => return Ok(()),
                Some(answer) = answers.recv() => {
                    let (mut reports, mut fell_behind) = self.what_happened(&mut updates, watched);
                    for _ in 0..extra.len() {
                        match extra.try_recv() {
                            Ok(report) => reports.push(report),
                            Err(broadcast::error::TryRecvError::Lagged(_)) => fell_behind = true,
                            Err(_) => break,
                        }
                    }
                    say_hello = fell_behind;
                    match fell_behind {
                        true => after_it.answers.push(answer),
                        false => reports.push(answer),
                    }
                    reports
                }
                update = updates.recv() => match update {
                    Ok(update) => self.describe(update, watched),
                    Err(broadcast::error::RecvError::Lagged(_)) => { say_hello = true; vec![] }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                report = extra.recv() => match report {
                    Ok(report) => {
                        let (mut reports, fell_behind) = self.what_happened(&mut updates, watched);
                        say_hello = fell_behind;
                        match fell_behind {
                            true => after_it.adds(report),
                            false => reports.push(report),
                        }
                        reports
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => { say_hello = true; vec![] }
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
            };
            for report in reports {
                if out.send(report).await.is_err() {
                    return Ok(());
                }
            }
        }
    }

    fn what_happened(
        &self,
        updates: &mut broadcast::Receiver<Update>,
        watched: &Watched,
    ) -> (Vec<Report>, bool) {
        let mut reports = vec![];
        for _ in 0..updates.len() {
            match updates.try_recv() {
                Ok(update) => reports.extend(self.describe(update, watched)),
                Err(broadcast::error::TryRecvError::Lagged(_)) => return (reports, true),
                Err(_) => break,
            }
        }
        (reports, false)
    }

    fn describe(&self, update: Update, watched: &Watched) -> Vec<Report> {
        let watching = |thread| watched.lock().unwrap().contains(&thread);
        match update {
            Update::Event {
                thread,
                target,
                event,
                summary,
            } => {
                let is_in_the_summary = matches!(event.kind, EventKind::ContextUsed(_));
                if event.kind.is_a_measurement() && !is_in_the_summary {
                    let event = watching(thread).then_some(Report::Event { thread, event });
                    return event.into_iter().collect();
                }
                let mut reports = vec![Report::Thread {
                    thread,
                    target,
                    summary,
                }];
                let has_trail = ends_a_turn(&event.kind).then(|| self.0.worker.trail(thread));
                let trail = has_trail.and_then(Result::ok).map(Box::new);
                reports.extend(trail.map(|trail| Report::Trail { thread, trail }));
                if watching(thread) {
                    reports.push(Report::Event { thread, event });
                }
                reports
            }
            Update::Summary {
                thread,
                target,
                summary,
            } => vec![Report::Thread {
                thread,
                target,
                summary,
            }],
            Update::Live { thread, live } if watching(thread) => {
                vec![Report::Live { thread, live }]
            }
            Update::Live { .. } => vec![],
            Update::Quota { profile, readings } => {
                vec![Report::Quota { profile, readings }]
            }
            Update::SignIn { .. }
            | Update::NeedsTitle { .. }
            | Update::BranchNamed { .. }
            | Update::SetupsChanged => vec![],
            Update::Gone { thread } => vec![Report::ThreadGone { thread }],
            Update::CommitsCounted => vec![],
        }
    }
}

struct Sources {
    updates: broadcast::Receiver<Update>,
    extra: broadcast::Receiver<Report>,
    answers: mpsc::Receiver<Report>,
    threads_at_once: Option<usize>,
}

async fn pauses(
    until: tokio::time::Instant,
    out: &mpsc::Sender<Report>,
    (extra, answers): (
        &mut broadcast::Receiver<Report>,
        &mut mpsc::Receiver<Report>,
    ),
    after_it: &mut AfterIt,
) -> bool {
    loop {
        let has_room = after_it.answers.len() < MOST_ANSWERS;
        tokio::select! {
            biased;
            () = out.closed() => return false,
            () = tokio::time::sleep_until(until) => return true,
            Some(answer) = answers.recv(), if has_room => after_it.answers.push(answer),
            report = extra.recv() => match report {
                Ok(output @ Report::Terminal { .. }) => {
                    if out.send(output).await.is_err() {
                        return false;
                    }
                }
                Ok(report) => after_it.adds(report),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return false,
            },
        }
    }
}

fn is_in_a_hello(report: &Report) -> bool {
    matches!(
        report,
        Report::Thread { .. }
            | Report::ThreadGone { .. }
            | Report::There { .. }
            | Report::Info { .. }
            | Report::Load { .. }
            | Report::Models { .. }
    )
}

#[derive(Default)]
struct AfterIt {
    reports: VecDeque<Report>,
    answers: Vec<Report>,
}

impl AfterIt {
    fn adds(&mut self, report: Report) {
        if is_in_a_hello(&report) {
            return;
        }
        if self.reports.len() == MOST_REPORTS {
            self.reports.pop_front();
        }
        self.reports.push_back(report);
    }

    fn adds_all(&mut self, extra: &mut broadcast::Receiver<Report>) {
        for _ in 0..extra.len() {
            if let Ok(report) = extra.try_recv() {
                self.adds(report);
            }
        }
    }

    fn take(&mut self) -> impl Iterator<Item = Report> + use<> {
        let Self { reports, answers } = std::mem::take(self);
        reports.into_iter().chain(answers)
    }
}

#[derive(Clone)]
pub struct Session {
    local_device: LocalDevice,
    out: mpsc::Sender<Report>,
    answers: mpsc::Sender<Report>,
    watched: Arc<Watched>,
}

impl Session {
    pub(super) fn local_device(&self) -> &LocalDevice {
        &self.local_device
    }

    pub fn was_heard(&self) {
        *self.local_device.0.reporting.heard.lock().unwrap() = Arc::downgrade(&self.watched);
    }

    pub(super) async fn watches(&self, thread: ThreadId, is_open: bool) {
        {
            let mut watched = self.watched.lock().unwrap();
            match is_open {
                true => watched.insert(thread),
                false => watched.remove(&thread),
            };
        }
        if is_open && let Some(live) = self.local_device.0.worker.live_status(thread) {
            let _ = self.out.send(Report::Live { thread, live }).await;
        }
    }

    pub(super) async fn answer(&self, order: u64, result: RpcResult) {
        let after_what_it_changed = Report::Answer { order, result };
        if let Err(mpsc::error::SendError(answer)) = self.answers.send(after_what_it_changed).await
        {
            let _ = self.out.send(answer).await;
        }
    }
}

#[cfg(test)]
mod tests;
