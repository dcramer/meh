use super::{MINUTE_MS, Row, State};
use crate::gateway::{Result, Step, View};
use meh_link::{
    api::{Index, News, Why, notifications::Happened},
    pairing::DeviceKind,
    shared::Device,
};
use meh_proto::id::{DeviceId, ProfileId, ThreadId};
use std::collections::BTreeSet;

const AWAY_AFTER_MS: u64 = 5 * MINUTE_MS;
const GATHER_MS: u64 = MINUTE_MS / 2;

#[derive(Debug, Default, PartialEq)]
pub struct Due {
    pub settled: Vec<ThreadId>,
    pub alerts: Vec<(DeviceId, News)>,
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

fn has_a_screen(device: &Device) -> bool {
    matches!(device.kind, DeviceKind::App | DeviceKind::Phone)
}

pub(super) fn last_used_ms(state: &State, index: &Index) -> u64 {
    let devices = &index.state.devices;
    let used = state.used.iter();
    let used = used.filter(|(id, _)| devices.get(id).is_some_and(has_a_screen));
    used.map(|(_, at_ms)| *at_ms).max().unwrap_or_default()
}

fn who_rings(view: &mut View, now_ms: u64) -> Option<DeviceId> {
    let open: Vec<_> = view.devices().open_apps().copied().collect();
    let (state, index) = (view.mine::<State>(), view.index());
    let is_away = is_away(last_used_ms(state, index), now_ms);
    let connected = open.into_iter().filter_map(|id| {
        let device = index.state.devices.get(&id);
        let device = device.filter(|device| has_a_screen(device))?;
        let is_with_you = is_away && device.kind == DeviceKind::Phone;
        Some((is_with_you, state.used.get(&id), id))
    });
    connected.max().map(|(_, _, id)| id)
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

type Account = Option<(DeviceId, ProfileId)>;

fn account(index: &Index, thread: ThreadId) -> Account {
    let listed = index.threads.get(&thread)?;
    Some((listed.worker, listed.summary.profile))
}

fn is_sign_in(what: &Happened) -> bool {
    matches!(what, Happened::NeedsYou { sign_in: true, .. })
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

pub fn due(view: &mut View, now_ms: u64) -> Due {
    let app = who_rings(view, now_ms);
    let (state, index) = (view.mine::<State>(), view.index());
    let rows = state.unread.values();
    let came = rows.filter(|row| !row.rang && row.is.came_ms <= now_ms);
    let (finished, others): (Vec<_>, Vec<_>) =
        came.partition(|row| row.is.what == Happened::Finished);
    let mut due = Due::default();
    others_due(&mut due, state, index, app, &others);
    finished_due(&mut due, state, index, app, (&finished, now_ms));
    due
}

fn others_due(due: &mut Due, state: &State, index: &Index, app: Option<DeviceId>, rows: &[&Row]) {
    let rung = state.unread.values().filter(|row| row.rang);
    let rung = rung.filter(|row| is_sign_in(&row.is.what));
    let mut told: BTreeSet<Account> = rung.map(|row| account(index, row.is.thread)).collect();
    for is in rows.iter().map(|row| &row.is) {
        let its = account(index, is.thread);
        if !(is_sign_in(&is.what) && told.contains(&its)) {
            let Some(app) = app else { continue };
            let (why, text) = match &is.what {
                Happened::NeedsYou { text, .. } => (Why::NeedsYou, text),
                Happened::Failed { text } | Happened::Unread { text, .. } => (Why::Failed, text),
                Happened::Finished | Happened::Archived { .. } | Happened::Unknown => continue,
            };
            due.alerts
                .push((app, alert(why, text.clone(), &[is.thread])));
            if is_sign_in(&is.what) {
                told.insert(its);
            }
        }
        due.settled.push(is.thread);
    }
}

fn finished_due(
    due: &mut Due,
    state: &State,
    index: &Index,
    app: Option<DeviceId>,
    (rows, now_ms): (&[&Row], u64),
) {
    let last_used_ms = last_used_ms(state, index);
    let heard = |hearing| {
        let is_it = move |row: &&&Row| {
            let its = Hearing::of(row.is.came_ms, last_used_ms, now_ms);
            its == hearing
        };
        rows.iter().filter(is_it)
    };
    let seen = heard(Hearing::WasSeen).map(|row| row.is.thread);
    due.settled.extend(seen);
    let since = heard(Hearing::Rings).map(|row| row.is.came_ms).min();
    let has_gathered = since.is_some_and(|since| now_ms.saturating_sub(since) >= GATHER_MS);
    let Some(app) = app.filter(|_| has_gathered) else {
        return;
    };
    let threads: Vec<_> = heard(Hearing::Rings).map(|row| row.is.thread).collect();
    let text = finished_words(index, &threads);
    due.alerts.push((app, alert(Why::Finished, text, &threads)));
    due.settled.extend(threads);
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

#[cfg(test)]
mod tests;
