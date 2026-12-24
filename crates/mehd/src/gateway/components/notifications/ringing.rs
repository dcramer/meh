use super::{MINUTE_MS, Row, State};
use crate::gateway::{Result, Step, View};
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
const GATHER_MS: u64 = MINUTE_MS / 2;

#[derive(Debug, Default, PartialEq)]
pub struct Due {
    pub settled: Vec<ThreadId>,
    pub alerts: Vec<(DeviceId, News)>,
    pub pushes: Vec<(DeviceId, News)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hearing {
    WasSeen,
    MayBeSeen,
    Rings,
}

impl Hearing {
    fn of(came_ms: u64, last_used_ms: u64, now_ms: u64) -> Self {
        if last_used_ms >= came_ms {
            Self::WasSeen
        } else if is_away(last_used_ms, now_ms) {
            Self::Rings
        } else {
            Self::MayBeSeen
        }
    }
}

pub(super) fn is_away(last_used_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_used_ms) >= AWAY_AFTER_MS
}

fn has_a_screen(kind: DeviceKind) -> bool {
    matches!(kind, DeviceKind::App | DeviceKind::Phone)
}

pub(super) fn last_used_ms(state: &State, index: &Index) -> u64 {
    let devices = &index.state.devices;
    let used = state.used.iter();
    let used = used.filter(|(id, _)| devices.get(id).is_some_and(|its| has_a_screen(its.kind)));
    used.map(|(_, at_ms)| *at_ms).max().unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ringing {
    NeedsYou,
    ToSignIn,
    Finished,
    About(DeviceId),
}

fn screens(view: &View) -> Vec<(DeviceId, DeviceKind)> {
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
                .filter(|device| has_a_screen(device.kind) && device.suspended.is_none())?;
            Some((id, device.kind))
        })
        .collect()
}

fn can_ring(view: &View, (id, kind): (DeviceId, DeviceKind), what: Ringing) -> bool {
    let may_answer = &view.index().may_answer;
    let rings = view.mine::<State>().rings.get(&id);
    let rings = rings.copied().unwrap_or(SayWhatRings::ALL);
    match what {
        Ringing::NeedsYou => rings.needs_you,
        Ringing::ToSignIn => {
            let its = view.index().state.devices.get(&id);
            rings.needs_you && its.is_some_and(|its| !its.has_off(Scope::Manage))
        }
        Ringing::Finished => rings.finished,
        Ringing::About(device) => {
            let is_its_own = may_answer.is_empty() && device == id;
            kind == DeviceKind::App && (may_answer.contains(&id) || is_its_own)
        }
    }
}

pub fn who_rings(view: &View, now_ms: u64, what: Ringing) -> Option<DeviceId> {
    let (state, index) = (view.mine::<State>(), view.index());
    let is_away = is_away(last_used_ms(state, index), now_ms);
    let can = screens(view).into_iter();
    let can = can.filter(|its| can_ring(view, *its, what));
    let can = can.map(|(id, kind)| {
        let is_with_you = is_away && kind == DeviceKind::Phone;
        (is_with_you, state.used.get(&id), id)
    });
    can.max().map(|(_, _, id)| id)
}

fn alert(why: Why, text: String, threads: &[ThreadId]) -> News {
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

fn finished_words(index: &Index, threads: &[ThreadId]) -> String {
    let title = |id| index.threads.get(id).map(|its| &*its.summary.title);
    match threads {
        [_] => "Finished".to_owned(),
        several => {
            let titles: Vec<_> = several.iter().filter_map(title).collect();
            titles.join(", ")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Finishes {
    Ring(DeviceId),
    AreQuiet,
    Wait,
}

fn finishes(view: &View, now_ms: u64) -> Finishes {
    match who_rings(view, now_ms, Ringing::Finished) {
        Some(app) => Finishes::Ring(app),
        None if screens(view).is_empty() => Finishes::Wait,
        None => Finishes::AreQuiet,
    }
}

fn is_subthread(index: &Index, thread: ThreadId) -> bool {
    index
        .threads
        .get(&thread)
        .is_some_and(|its| its.summary.parent.is_some())
}

pub fn due(view: &View, now_ms: u64) -> Due {
    let app = who_rings(view, now_ms, Ringing::NeedsYou);
    let finishes = finishes(view, now_ms);
    let (state, index) = (view.mine::<State>(), view.index());
    let rows = state.unread.values();
    let came = rows.filter(|row| !row.rang && row.is.came_ms <= now_ms);
    let (finished, others): (Vec<_>, Vec<_>) =
        came.partition(|row| row.is.what == Happened::Finished);
    let mut due = Due::default();
    let is_open = |id| view.devices().is_open_app(id);
    others_due(&mut due, index, app, &others, is_open);
    finished_due(
        &mut due,
        state,
        index,
        finishes,
        (&finished, now_ms),
        is_open,
    );
    due
}

fn others_due(
    due: &mut Due,
    index: &Index,
    app: Option<DeviceId>,
    rows: &[&Row],
    is_open: impl Fn(DeviceId) -> bool,
) {
    for is in rows.iter().map(|row| &row.is) {
        let is_child = is_subthread(index, is.thread);
        let (why, text) = match &is.what {
            Happened::NeedsYou { text, .. } => (Why::NeedsYou, text),
            Happened::Failed { .. } | Happened::Unread { .. } if is_child => {
                due.settled.push(is.thread);
                continue;
            }
            Happened::Unread {
                about: About::Held, ..
            } => {
                due.settled.push(is.thread);
                continue;
            }
            Happened::Failed { text } | Happened::Unread { text, .. } => (Why::Failed, text),
            Happened::Finished | Happened::Archived { .. } | Happened::Unknown => continue,
        };
        let Some(app) = app else { continue };
        let news = alert(why, text.clone(), &[is.thread]);
        if is_open(app) {
            due.alerts.push((app, news));
            due.settled.push(is.thread);
        } else {
            due.pushes.push((app, news));
        }
    }
}

fn finished_due(
    due: &mut Due,
    state: &State,
    index: &Index,
    finishes: Finishes,
    (rows, now_ms): (&[&Row], u64),
    is_open: impl Fn(DeviceId) -> bool,
) {
    let (children, roots): (Vec<_>, Vec<_>) = rows
        .iter()
        .copied()
        .partition(|row| is_subthread(index, row.is.thread));
    due.settled.extend(children.iter().map(|row| row.is.thread));
    let last_used_ms = last_used_ms(state, index);
    let heard = |hearing| {
        let is_it = move |row: &&&Row| {
            let its = Hearing::of(row.is.came_ms, last_used_ms, now_ms);
            its == hearing
        };
        roots.iter().filter(is_it)
    };
    let seen = heard(Hearing::WasSeen).map(|row| row.is.thread);
    due.settled.extend(seen);
    let since = heard(Hearing::Rings).map(|row| row.is.came_ms).min();
    let has_gathered = since.is_some_and(|since| now_ms.saturating_sub(since) >= GATHER_MS);
    if !has_gathered || finishes == Finishes::Wait {
        return;
    }
    let threads: Vec<_> = heard(Hearing::Rings).map(|row| row.is.thread).collect();
    match finishes {
        Finishes::Ring(app) if is_open(app) => {
            let text = finished_words(index, &threads);
            due.alerts.push((app, alert(Why::Finished, text, &threads)));
            due.settled.extend(threads);
        }
        Finishes::Ring(app) => {
            let text = finished_words(index, &threads);
            due.pushes.push((app, alert(Why::Finished, text, &threads)));
        }
        Finishes::AreQuiet => {
            due.settled.extend(threads);
        }
        Finishes::Wait => {}
    }
}

pub fn settle(step: &mut Step, threads: &[ThreadId]) -> Result<()> {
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

pub fn was_paired(step: &mut Step, kind: DeviceKind) -> Result<()> {
    if !has_a_screen(kind) {
        return Ok(());
    }
    let now_ms = step.now_ms();
    let rows = step.mine::<State>().unread.values();
    let came = rows.filter(|row| !row.rang && row.is.came_ms <= now_ms);
    let came: Vec<_> = came.map(|row| row.is.thread).collect();
    settle(step, &came)
}

#[cfg(test)]
mod tests;
