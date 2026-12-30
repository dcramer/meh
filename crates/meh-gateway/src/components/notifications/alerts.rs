use super::{MINUTE_MS, Row, State};
use crate::{Result, Step, View, shared::space_clients};
use meh_link::{
    api::{
        Index, News, Scope, Why,
        notifications::{About, Happened, SayWhatRings},
    },
    pairing::DeviceKind,
};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeSet;

const AWAY_AFTER_MS: u64 = 5 * MINUTE_MS;
const BATCH_WINDOW_MS: u64 = MINUTE_MS / 2;

#[derive(Debug, Default, PartialEq)]
pub struct DueAlerts {
    pub settled: Vec<ThreadId>,
    pub alerts: Vec<(DeviceId, News)>,
    pub pushes: Vec<(DeviceId, News)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FinishedStatus {
    ActiveSinceArrival,
    WaitingForInactivity,
    EligibleForBatch,
}

impl FinishedStatus {
    fn of(came_ms: u64, last_used_ms: u64, now_ms: u64) -> Self {
        if last_used_ms >= came_ms {
            Self::ActiveSinceArrival
        } else if is_away(last_used_ms, now_ms) {
            Self::EligibleForBatch
        } else {
            Self::WaitingForInactivity
        }
    }
}

pub(super) fn is_away(last_used_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_used_ms) >= AWAY_AFTER_MS
}

fn has_screen(kind: DeviceKind) -> bool {
    matches!(kind, DeviceKind::App | DeviceKind::Phone)
}

pub(super) fn last_used_ms(state: &State, index: &Index) -> u64 {
    let devices = &index.state.devices;
    let used = state.used.iter();
    let used = used.filter(|(id, _)| {
        devices
            .get(id)
            .is_some_and(|device| has_screen(device.kind))
    });
    used.map(|(_, at_ms)| *at_ms).max().unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    NeedsYou,
    ToSignIn,
    Finished,
    AboutDevice(DeviceId),
}

fn reachable_screens(view: &View) -> Vec<(DeviceId, DeviceKind)> {
    let devices = &view.index().state.devices;
    let mut found: BTreeSet<DeviceId> = view.devices().open_apps().copied().collect();
    if !view.index().state.no_push_relay {
        found.extend(view.mine::<State>().push.keys().copied());
    }
    found
        .into_iter()
        .filter_map(|id| {
            let device = devices
                .get(&id)
                .filter(|device| has_screen(device.kind) && device.suspended.is_none())?;
            Some((id, device.kind))
        })
        .collect()
}

fn accepts_alert(
    view: &View,
    (id, kind): (DeviceId, DeviceKind),
    kind_of_alert: AlertKind,
) -> bool {
    let may_answer = &view.index().may_answer;
    let prefs = view.mine::<State>().rings.get(&id);
    let prefs = prefs.copied().unwrap_or(SayWhatRings::ALL);
    match kind_of_alert {
        AlertKind::NeedsYou => prefs.needs_you,
        AlertKind::ToSignIn => {
            let device = view.index().state.devices.get(&id);
            prefs.needs_you && device.is_some_and(|device| !device.has_off(Scope::Manage))
        }
        AlertKind::Finished => prefs.finished,
        AlertKind::AboutDevice(device) => {
            let is_own_device = may_answer.is_empty() && device == id;
            kind == DeviceKind::App && (may_answer.contains(&id) || is_own_device)
        }
    }
}

pub fn pick_alert_target(view: &View, now_ms: u64, kind_of_alert: AlertKind) -> Option<DeviceId> {
    pick_screen(view, now_ms, kind_of_alert, |_| true)
}

fn pick_screen(
    view: &View,
    now_ms: u64,
    kind_of_alert: AlertKind,
    can_show: impl Fn(DeviceId) -> bool,
) -> Option<DeviceId> {
    let (state, index) = (view.mine::<State>(), view.index());
    let away = is_away(last_used_ms(state, index), now_ms);
    let eligible = reachable_screens(view).into_iter();
    let eligible =
        eligible.filter(|screen| can_show(screen.0) && accepts_alert(view, *screen, kind_of_alert));
    let eligible = eligible.map(|(id, kind)| {
        let prefer_phone = away && kind == DeviceKind::Phone;
        (prefer_phone, state.used.get(&id), id)
    });
    eligible.max().map(|(_, _, id)| id)
}

fn build_thread_alert(why: Why, text: String, threads: &[ThreadId]) -> News {
    News::Alert {
        thread: threads[0],
        why,
        text,
        threads: match threads {
            [_] => vec![],
            several => several.to_vec(),
        },
    }
}

fn finished_summary(index: &Index, threads: &[ThreadId]) -> String {
    let title = |id| index.threads.get(id).map(|listed| &*listed.summary.title);
    match threads {
        [_] => "Finished".to_owned(),
        several => {
            let titles: Vec<_> = several.iter().filter_map(title).collect();
            titles.join(", ")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FinishedTarget {
    Device(DeviceId),
    Suppressed,
    Wait,
}

fn finished_target(
    view: &View,
    now_ms: u64,
    can_show: impl Fn(DeviceId) -> bool,
) -> FinishedTarget {
    match pick_screen(view, now_ms, AlertKind::Finished, can_show) {
        Some(app) => FinishedTarget::Device(app),
        None if reachable_screens(view).is_empty() => FinishedTarget::Wait,
        None => FinishedTarget::Suppressed,
    }
}

fn is_subthread(index: &Index, thread: ThreadId) -> bool {
    index
        .threads
        .get(&thread)
        .is_some_and(|listed| listed.summary.parent.is_some())
}

fn is_hidden_automation(index: &Index, thread: ThreadId) -> bool {
    index
        .threads
        .get(&thread)
        .is_some_and(meh_link::api::Listed::is_hidden_automation)
}

pub(super) fn is_in_space(index: &Index, thread: ThreadId) -> bool {
    index
        .threads
        .get(&thread)
        .is_some_and(|listed| listed.target.space().is_some())
}

pub fn due_alerts(view: &View, now_ms: u64) -> DueAlerts {
    let (state, index) = (view.mine::<State>(), view.index());
    let is_open = |id| view.devices().is_open_app(id);
    let shows_spaces = |id| match is_open(id) {
        true => space_clients::knows_spaces(view, id),
        false => state.push.get(&id).is_some_and(|its| its.knows_spaces),
    };
    let targets = |only_with_spaces: bool| {
        let can_show = |id| !only_with_spaces || shows_spaces(id);
        let app = pick_screen(view, now_ms, AlertKind::NeedsYou, can_show);
        (app, finished_target(view, now_ms, can_show))
    };
    let usual = targets(false);
    let for_spaces = index.state.advanced.spaces.then(|| targets(true));
    let rows = state.unread.values();
    let arrived = rows.filter(|row| {
        !row.rang && row.is.came_ms <= now_ms && !is_hidden_automation(index, row.is.thread)
    });
    let (apart, together): (Vec<_>, Vec<_>) =
        arrived.partition(|row| Some(usual) != for_spaces && is_in_space(index, row.is.thread));
    let mut due = DueAlerts::default();
    for (rows, targets) in [(together, Some(usual)), (apart, for_spaces)] {
        let Some((app, target)) = targets else {
            due.settled.extend(rows.iter().map(|row| row.is.thread));
            continue;
        };
        let (finished, others): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .partition(|row| row.is.what == Happened::Finished);
        collect_immediate_alerts(&mut due, index, app, &others, is_open);
        collect_finished_alerts(&mut due, state, index, target, (&finished, now_ms), is_open);
    }
    due
}

fn collect_immediate_alerts(
    due: &mut DueAlerts,
    index: &Index,
    app: Option<DeviceId>,
    rows: &[&Row],
    is_open: impl Fn(DeviceId) -> bool,
) {
    for notification in rows.iter().map(|row| &row.is) {
        let is_child = is_subthread(index, notification.thread);
        let (why, text) = match &notification.what {
            Happened::NeedsYou { text, .. } => (Why::NeedsYou, text),
            Happened::Failed { .. } | Happened::Unread { .. } if is_child => {
                due.settled.push(notification.thread);
                continue;
            }
            Happened::Unread {
                about: About::Held, ..
            } => {
                due.settled.push(notification.thread);
                continue;
            }
            Happened::Failed { text } | Happened::Unread { text, .. } => (Why::Failed, text),
            Happened::Finished | Happened::Archived { .. } | Happened::Unknown => continue,
        };
        let Some(app) = app else { continue };
        let news = build_thread_alert(why, text.clone(), &[notification.thread]);
        if is_open(app) {
            due.alerts.push((app, news));
            due.settled.push(notification.thread);
        } else {
            due.pushes.push((app, news));
        }
    }
}

fn collect_finished_alerts(
    due: &mut DueAlerts,
    state: &State,
    index: &Index,
    target: FinishedTarget,
    (rows, now_ms): (&[&Row], u64),
    is_open: impl Fn(DeviceId) -> bool,
) {
    let (children, roots): (Vec<_>, Vec<_>) = rows
        .iter()
        .copied()
        .partition(|row| is_subthread(index, row.is.thread));
    due.settled.extend(children.iter().map(|row| row.is.thread));
    let last_used_ms = last_used_ms(state, index);
    let with_status = |status| {
        let matches = move |row: &&&Row| {
            let current = FinishedStatus::of(row.is.came_ms, last_used_ms, now_ms);
            current == status
        };
        roots.iter().filter(matches)
    };
    let seen = with_status(FinishedStatus::ActiveSinceArrival).map(|row| row.is.thread);
    due.settled.extend(seen);
    let earliest_ms = with_status(FinishedStatus::EligibleForBatch)
        .map(|row| row.is.came_ms)
        .min();
    let batch_ready =
        earliest_ms.is_some_and(|since| now_ms.saturating_sub(since) >= BATCH_WINDOW_MS);
    if !batch_ready {
        return;
    }
    let threads: Vec<_> = with_status(FinishedStatus::EligibleForBatch)
        .map(|row| row.is.thread)
        .collect();
    match target {
        FinishedTarget::Device(app) => {
            let news =
                build_thread_alert(Why::Finished, finished_summary(index, &threads), &threads);
            if is_open(app) {
                due.alerts.push((app, news));
                due.settled.extend(threads);
            } else {
                due.pushes.push((app, news));
            }
        }
        FinishedTarget::Suppressed => {
            due.settled.extend(threads);
        }
        FinishedTarget::Wait => {}
    }
}

pub fn settle_alerts(step: &mut Step, threads: &[ThreadId]) -> Result<()> {
    let state = step.mine::<State>();
    for row in threads.iter().filter_map(|id| state.unread.get(id)) {
        let row = Row {
            rang: true,
            ..row.clone()
        };
        super::keep(step, row)?;
    }
    Ok(())
}

pub fn settle_on_device_paired(step: &mut Step, kind: DeviceKind) -> Result<()> {
    if !has_screen(kind) {
        return Ok(());
    }
    let now_ms = step.now_ms();
    let rows = step.mine::<State>().unread.values();
    let arrived = rows.filter(|row| !row.rang && row.is.came_ms <= now_ms);
    let arrived: Vec<_> = arrived.map(|row| row.is.thread).collect();
    settle_alerts(step, &arrived)
}

#[cfg(test)]
mod tests;
