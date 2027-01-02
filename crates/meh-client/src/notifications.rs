mod security;

pub use security::{Mark, Proof, Security, Text};

use crate::{
    NONE, Named, active_updates,
    client_state::ClientState,
    extensions, formatting,
    query::LiveQueries,
    todos::{self, Logo},
};
use meh_link::api::{
    Index, Threads,
    flags::{FlagEntry, MOST_UNREAD_SHOWN},
    notifications::{
        About, FinishedUpdate, Happened, ListNotifications, Notification, NotificationPage,
        Notifications, Updated,
    },
};
use meh_link::{release::name as version_name, shared::Device};
use meh_proto::{
    event::{Archived, PrStatus},
    id::{DeviceId, ThreadId},
    pr::display::{self, Tone},
    thread::State,
};
use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const PAGE: usize = 50;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    pub id: String,
    pub thread: Option<ThreadId>,
    pub title: String,
    pub version: Option<String>,
    pub within: Option<String>,
    pub what: String,
    pub words: Option<String>,
    pub detail: String,
    pub icon: &'static str,
    #[serde(skip)]
    pub logo: Option<Logo>,
    pub tone: Option<Tone>,
    pub when: String,
    pub state: State,
    pub can_read: bool,
    pub can_put_back: bool,
    pub can_restore: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security: Option<Security>,
}

impl Line {
    pub fn takes_a_click(&self) -> bool {
        let can = |its: &Security| its.can_open || self.can_read;
        self.security.as_ref().is_some_and(can)
    }

    fn folded(mut self) -> Self {
        if let Some(its) = &mut self.security {
            its.proof.clear();
        }
        self
    }

    pub fn is_unread(&self) -> bool {
        self.state != State::Quiet
    }

    pub fn aloud(&self) -> String {
        if self.thread.is_none() && self.security.is_none() {
            let words = self.words.as_deref().unwrap_or_default();
            let version = self.version.as_deref().unwrap_or_default();
            let said = [&*self.title, version, words, &*self.detail, &*self.when].into_iter();
            let said = said.filter(|said| !said.is_empty());
            return said.collect::<Vec<_>>().join(", ");
        }
        let state = match self.state {
            State::NeedsYou => ", needs you",
            State::Failed => ", failed, unread",
            State::Unread => ", unread",
            _ => "",
        };
        let says = self.words.as_ref().unwrap_or(&self.what);
        let within = self.within.as_ref();
        let within = within.map(|title| format!(", in {title}"));
        let within = within.unwrap_or_default();
        format!("{}{state}, {says}{within}, {}", self.title, self.when)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Day {
    pub name: String,
    pub lines: Vec<Line>,
}

pub fn unread(index: &Index, now: u64) -> Vec<Line> {
    let named = || Named::new(index, &NONE);
    let threads = index.notifications.unread.values().filter_map(|is| {
        let line = line(named(), is, short(is.at_ms, now))?;
        Some((is.at_ms, line))
    });
    let flags = unread_flags(&index.notifications).map(|is| {
        let line = security::line(index, named(), is, short(is.at_ms, now), now);
        (is.at_ms, line)
    });
    let mut all: Vec<_> = threads.chain(flags).collect();
    all.sort_by_key(|(at_ms, _)| Reverse(*at_ms));
    all.into_iter().map(|(_, line)| line).collect()
}

fn unread_flags(all: &Notifications) -> impl Iterator<Item = &FlagEntry> {
    all.flags.iter().filter(|is| is.read_ms.is_none())
}

fn state_of(is: &FlagEntry) -> State {
    match is.read_ms {
        Some(_) => State::Quiet,
        None => State::Unread,
    }
}

pub fn many_finished(many: usize) -> String {
    format!("{many} threads finished")
}

pub fn can_be_read<'a>(lines: impl IntoIterator<Item = &'a Line>) -> Vec<String> {
    let can = lines.into_iter().filter(|line| line.can_read);
    can.map(|line| line.id.clone()).collect()
}

pub fn can_be_cleared<'a>(lines: impl IntoIterator<Item = &'a Line>) -> bool {
    let stays = |line: &Line| line.security.is_some() && line.is_unread();
    let mut others = lines.into_iter().filter(|line| !stays(line));
    others.any(|line| line.can_read || !line.is_unread())
}

pub fn news(index: &Index, own: DeviceId) -> Option<State> {
    let all = &index.notifications;
    let new = all.unread.values().filter(|is| is.came_ms > all.seen_ms);
    let new = new.filter(|is| Named::new(index, &NONE).shown(is.thread).is_some());
    let newest = todos::newest_ms(index, own);
    let todo = newest.filter(|since| *since > all.seen_ms);
    let mut flags = unread_flags(all).filter(|is| is.at_ms > all.seen_ms);
    new.map(state)
        .chain(flags.next().map(state_of))
        .chain(todo.map(|_| State::NeedsYou))
        .min_by_key(|state| match state {
            State::NeedsYou => 0,
            State::Failed => 1,
            _ => 2,
        })
}

fn state(is: &Notification) -> State {
    match is.what {
        _ if is.read_ms.is_some() => State::Quiet,
        Happened::NeedsYou { .. } => State::NeedsYou,
        Happened::Failed { .. } => State::Failed,
        _ => State::Unread,
    }
}

fn line(named: Named, is: &Notification, when: String) -> Option<Line> {
    let summary = &named.shown(is.thread)?.summary;
    let is_archived = summary.archived.is_some();
    let state = state(is);
    let needs_you = is.what.needs_you();
    Some(Line {
        id: is.id.clone(),
        thread: Some(is.thread),
        title: summary.title.clone(),
        version: None,
        within: named.parent(is.thread).map(|(_, title)| title),
        what: what(&is.what, is_archived),
        words: words_of(&is.what),
        detail: match is.what {
            Happened::Archived { pr: Some(pr), .. } => format!("#{pr}"),
            _ => String::new(),
        },
        icon: icon(&is.what),
        logo: None,
        tone: match is.what {
            Happened::Archived {
                why: Archived::Merged,
                ..
            } => Some(Tone::Merged),
            Happened::Archived {
                why: Archived::Closed,
                ..
            } => Some(Tone::Quiet),
            _ => None,
        },
        when,
        state,
        can_read: state != State::Quiet && !needs_you,
        can_put_back: state == State::Quiet && !needs_you && summary.parent.is_none(),
        can_restore: is_archived
            && !summary.has_expired()
            && matches!(is.what, Happened::Archived { .. }),
        security: None,
    })
}

fn line_of_update(index: &Index, is: &FinishedUpdate, when: String) -> Option<Line> {
    let version = is.version.clone();
    let (logo, title, version) = match &is.what {
        Updated::Meh => {
            let logo = Logo::Extension(crate::icons::MEH.to_owned());
            (
                logo,
                "meh".to_owned(),
                version.map(|its| version_name(&its)),
            )
        }
        Updated::Agent { agent } => (Logo::Agent(*agent), agent.name().to_owned(), version),
        Updated::Extension { extension } => {
            let logo = Logo::Extension(extensions::icon_of(&index.state, extension));
            (logo, index.state.extension_name(extension), version)
        }
        Updated::Skills { from } => {
            let logo = todos::logo_of_skills(index, from);
            (logo, active_updates::source_name(index, from), version)
        }
        Updated::Unknown => return None,
    };
    Some(Line {
        id: is.id.clone(),
        thread: None,
        title,
        version,
        within: None,
        what: active_updates::DONE.into(),
        words: None,
        detail: active_updates::DONE.into(),
        icon: "circle-check",
        logo: Some(logo),
        tone: None,
        when,
        state: State::Quiet,
        can_read: false,
        can_put_back: false,
        can_restore: false,
        security: None,
    })
}

fn icon(what: &Happened) -> &'static str {
    match what {
        Happened::NeedsYou { .. } => "message-circle-question-mark",
        Happened::Failed { .. } | Happened::Unread { .. } => "circle-alert",
        Happened::Finished => "circle-check",
        Happened::Archived { why, .. } => match why {
            Archived::Merged => display::icon(PrStatus::Merged),
            Archived::Closed => display::icon(PrStatus::Closed),
            Archived::Empty
            | Archived::Unused
            | Archived::ByHand
            | Archived::WithParent
            | Archived::ByThread
            | Archived::Unknown => "archive",
        },
        Happened::Unknown => crate::icons::NOTIFICATIONS,
    }
}

fn what(what: &Happened, is_archived: bool) -> String {
    match what {
        Happened::NeedsYou { .. } => "Needs you".into(),
        Happened::Failed { .. } => "Failed".into(),
        Happened::Unread { about, .. } => match about {
            About::PullRequest => "Pull request needs a fix".into(),
            About::Held => "Waiting for a message".into(),
            About::Other => "Unread".into(),
        },
        Happened::Finished => "Finished".into(),
        Happened::Archived { why, pr } => {
            let of = pr.map(|pr| format!(" #{pr}")).unwrap_or_default();
            let now = if is_archived { "archived" } else { "restored" };
            match why {
                Archived::Merged => format!("Merged{of}, {now}"),
                Archived::Closed => format!("Closed{of}, {now}"),
                _ if is_archived => "Archived".into(),
                _ => "Restored".into(),
            }
        }
        Happened::Unknown => "Something happened".into(),
    }
}

fn words_of(what: &Happened) -> Option<String> {
    let (Happened::NeedsYou { text, .. }
    | Happened::Failed { text }
    | Happened::Unread { text, .. }) = what
    else {
        return None;
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn short(at_ms: u64, now: u64) -> String {
    const MINUTE: u64 = 60_000;
    let past = now.saturating_sub(at_ms) / MINUTE;
    match past {
        0 => "now".into(),
        1..60 => format!("{past}m"),
        60..1440 => format!("{}h", past / 60),
        _ => format!("{}d", past / 1440),
    }
}

#[derive(Default)]
pub struct History {
    is_security: bool,
    opened: BTreeMap<String, bool>,
    pages: LiveQueries<ListNotifications>,
    all: Vec<Notification>,
    updates: Vec<FinishedUpdate>,
    flags: Vec<FlagEntry>,
    besides: Threads,
    newest: Option<Arc<NotificationPage>>,
    paged: BTreeSet<String>,
    about: BTreeMap<String, String>,
    next: Option<String>,
    is_reaching_back: bool,
    cleared_ms: Option<u64>,
    was_cleared_after_ms: Option<u64>,
}

impl History {
    pub fn of(is_security: bool) -> Self {
        Self {
            is_security,
            ..Self::default()
        }
    }

    pub fn is_security(&self) -> bool {
        self.is_security
    }

    pub fn opens(&mut self, id: &str) {
        self.opened.insert(id.to_owned(), true);
    }

    pub fn turns(&mut self, id: &str) -> bool {
        let its = self.flags.iter().find(|is| is.id == id);
        let is_open = its.is_some_and(|is| self.is_open(is));
        let is_unread = its.is_none_or(|is| is.read_ms.is_none());
        self.opened.insert(id.to_owned(), !is_open);
        is_unread
    }

    pub fn shows(&self, todo: &todos::Row) -> bool {
        !self.is_security || todo.copied_key().is_some()
    }

    pub fn shown_ms(&self, ids: &[String]) -> Option<u64> {
        let its = self.flags.iter().filter(|is| ids.contains(&is.id));
        its.map(|is| is.at_ms).max()
    }

    fn is_open(&self, is: &FlagEntry) -> bool {
        let is_new = self.is_security && is.read_ms.is_none();
        self.opened.get(&is.id).copied().unwrap_or(is_new)
    }

    pub fn copied_key(&self, device: DeviceId, now: u64) -> Vec<Proof> {
        let newest = self.newest.as_ref();
        let its = newest.and_then(|page| page.copied_keys.get(&device));
        its.map(|its| security::proof(its, now)).unwrap_or_default()
    }

    fn page_after(&self, after: Option<String>) -> ListNotifications {
        ListNotifications {
            after,
            limit: Some(PAGE),
            flags: true,
            only_security: self.is_security,
            latest: !self.is_security,
            knows_spaces: true,
            knows_chats: true,
        }
    }

    fn newest(&self) -> ListNotifications {
        self.page_after(None)
    }

    pub fn follow(&mut self, board: &ClientState, now_ms: u64) {
        self.asks(board);
        if let Some(page) = self.pages.without_drawing(&self.newest()).here() {
            self.starts_with(page.clone());
        }
        self.asks(board);
        while let Some(older) = self.reaches() {
            let Some(page) = self.pages.without_drawing(&older).here().cloned() else {
                break;
            };
            self.is_reaching_back = false;
            self.add(&page);
        }
        self.forgets_devices_but(&board.index.state.devices);
        self.learn(&board.index.notifications, now_ms);
    }

    fn asks(&mut self, board: &ClientState) {
        let all = [self.newest()].into_iter().chain(self.reaches());
        self.pages.are(board, all);
    }

    fn reaches(&self) -> Option<ListNotifications> {
        self.older().filter(|_| self.is_reaching_back)
    }

    pub fn is_drawn(&self) {
        self.pages.are_drawn();
    }

    pub fn reach_back(&mut self) {
        self.is_reaching_back = !self.is_complete();
    }

    pub fn ends_with(&self, is_empty: bool) -> Option<String> {
        if self.is_complete() {
            let words = match self.is_security {
                true => "No security notifications.",
                false => "No notifications.",
            };
            return is_empty.then(|| words.to_owned());
        }
        let asked = self.older().unwrap_or_else(|| self.newest());
        self.pages.without_drawing(&asked).why_not()
    }

    fn starts_with(&mut self, newest: Arc<NotificationPage>) {
        let has_it = |its: &Arc<NotificationPage>| Arc::ptr_eq(its, &newest);
        if self.newest.as_ref().is_some_and(has_it) {
            return;
        }
        let threads = newest.items.iter().map(|is| (is.at_ms, &is.id));
        let updates = newest.updates.iter().map(|is| (is.at_ms, &is.id));
        let flags = newest.flags.iter().map(|is| (is.at_ms, &is.id));
        let oldest = threads.chain(updates).chain(flags).min();
        let joins = oldest.is_some_and(|(_, oldest)| self.paged.contains(oldest));
        let next = self.next.take();
        if !joins {
            self.all.retain(|is| is.read_ms.is_none());
            self.updates.clear();
            let opened = &self.opened;
            self.flags.retain(|is| opened.contains_key(&is.id));
            self.paged.clear();
            self.about.clear();
        }
        self.add(&newest);
        if joins {
            self.next = next;
        }
        self.newest = Some(newest);
    }

    fn learn(&mut self, now: &Notifications, now_ms: u64) {
        let unread = &now.unread;
        let had = self.cleared_ms.replace(now.cleared_ms);
        let had = had.unwrap_or(now.cleared_ms);
        if now.cleared_ms > had {
            self.was_cleared_after_ms = Some(had);
        }
        let is_current =
            |is: &Notification| unread.get(&is.thread).is_some_and(|its| its.id == is.id);
        self.learn_flags(now, now_ms.max(had + 1), had);
        if self.is_security {
            return;
        }
        self.all.retain_mut(|is| {
            if is_current(is) {
                is.read_ms = None;
                return true;
            }
            let was_replaced = is.read_ms.is_none() && unread.contains_key(&is.thread);
            let read_ms = is.read_ms.get_or_insert(now_ms.max(had + 1));
            if now.cleared_ms > had {
                *read_ms = (*read_ms).min(had + 1);
            }
            !was_replaced
        });
        let known: BTreeSet<_> = self.all.iter().map(|is| is.id.clone()).collect();
        let new = unread.values().filter(|is| !known.contains(&is.id));
        self.all.extend(new.cloned());
        let came = unread.values();
        let came = came.map(|is| (is.id.clone(), is.thread.to_string()));
        self.about.extend(came);
        self.sort();
    }

    fn replaced(&self) -> BTreeSet<&str> {
        let cleared_ms = self.cleared_ms.unwrap_or_default();
        let threads = self.all.iter().map(|is| (is.at_ms, &is.id, is.read_ms));
        let updates = self.updates.iter();
        let updates = updates.map(|is| (is.at_ms, &is.id, Some(is.at_ms)));
        let flags = self.flags.iter().map(|is| (is.at_ms, &is.id, is.read_ms));
        let mut latest = BTreeMap::new();
        let mut read = vec![];
        for (at_ms, id, read_ms) in threads.chain(updates).chain(flags) {
            let Some(about) = self.about.get(id) else {
                continue;
            };
            if read_ms.is_none_or(|at| at > cleared_ms) {
                let newest = latest.entry(about).or_insert((at_ms, id));
                *newest = (*newest).max((at_ms, id));
            }
            if read_ms.is_some() && !self.opened.contains_key(id) {
                read.push((about, (at_ms, id)));
            }
        }
        let is_old = |(about, its): &(_, _)| latest.get(about).is_some_and(|newest| its < newest);
        let old = read.into_iter().filter(is_old);
        old.map(|(_, (_, id))| id.as_str()).collect()
    }

    fn forgets_devices_but(&mut self, devices: &BTreeMap<DeviceId, Device>) {
        let gone = |is: &&mut FlagEntry| !devices.contains_key(&is.flag.on);
        for is in self.flags.iter_mut().filter(gone) {
            is.flag.forgets_places();
        }
    }

    fn learn_flags(&mut self, now: &Notifications, read_ms: u64, had: u64) {
        let has_all = now.flags.len() < MOST_UNREAD_SHOWN;
        for is in &mut self.flags {
            match now.flags.iter().find(|its| its.id == is.id) {
                Some(its) => is.read_ms = its.read_ms,
                None if has_all => is.read_ms = is.read_ms.or(Some(read_ms)),
                None => {}
            }
            if now.cleared_ms > had {
                is.read_ms = is.read_ms.map(|at| at.min(had + 1));
            }
        }
    }

    fn add(&mut self, page: &NotificationPage) {
        self.besides.extend(page.not_on_the_list.clone());
        self.about.extend(page.about.clone());
        for is in &page.flags {
            let had = self.flags.iter().find(|own| own.id == is.id);
            if had.is_some_and(|had| had.at_ms < is.at_ms) {
                self.opened.remove(&is.id);
            }
            self.flags.retain(|own| own.id != is.id);
            self.flags.push(is.clone());
            self.paged.insert(is.id.clone());
        }
        let has_others = !page.items.is_empty() || !page.updates.is_empty();
        let knows_no_security = self.is_security && has_others;
        self.next = page.next.clone().filter(|_| !knows_no_security);
        if self.is_security {
            return;
        }
        for is in &page.items {
            self.all.retain(|own| own.id != is.id);
            self.all.push(is.clone());
            self.paged.insert(is.id.clone());
        }
        for is in &page.updates {
            self.updates.retain(|own| own.id != is.id);
            self.updates.push(is.clone());
            self.paged.insert(is.id.clone());
        }
        self.sort();
    }

    fn sort(&mut self) {
        let key = |is: &Notification| Reverse((is.at_ms, is.id.clone()));
        self.all.sort_by_cached_key(key);
        let key = |is: &FinishedUpdate| Reverse((is.at_ms, is.id.clone()));
        self.updates.sort_by_cached_key(key);
    }

    fn older(&self) -> Option<ListNotifications> {
        let after = self.next.clone().filter(|_| !self.is_complete());
        after.map(|after| self.page_after(Some(after)))
    }

    pub fn is_complete(&self) -> bool {
        let was_after = self.was_cleared_after_ms.filter(|_| !self.is_security);
        let is_cleared = was_after.is_some_and(|had| self.cleared_ms > Some(had));
        let has_all = self.newest.is_some() && self.next.is_none();
        has_all || is_cleared
    }

    fn lines(&self, index: &Index, now: u64) -> Vec<(u64, Line)> {
        let today = formatting::start_of_day(now);
        let cleared_ms = self.cleared_ms.unwrap_or_default();
        let when = |at_ms| match formatting::start_of_day(at_ms) == today {
            true => short(at_ms, now),
            false => formatting::clock(at_ms),
        };
        let mut lines = vec![];
        let mut had = BTreeSet::new();
        for is in &self.all {
            let Some(mut line) = line(Named::new(index, &self.besides), is, when(is.at_ms)) else {
                continue;
            };
            let is_its_newest = had.insert(is.thread);
            if is.read_ms.is_some_and(|at| at <= cleared_ms) {
                continue;
            }
            line.can_put_back &= is_its_newest;
            line.can_restore &= is_its_newest;
            lines.push((is.at_ms, line));
        }
        let updates = self.updates.iter().filter(|is| is.at_ms > cleared_ms);
        lines.extend(updates.filter_map(|is| {
            let line = line_of_update(index, is, when(is.at_ms))?;
            Some((is.at_ms, line))
        }));
        let is_gone = |is: &FlagEntry| is.read_ms.is_some_and(|at| at <= cleared_ms);
        let flags = self.flags.iter();
        let flags = flags.filter(|is| self.is_security || !is_gone(is));
        lines.extend(flags.map(|is| {
            let named = Named::new(index, &self.besides);
            let line = security::line(index, named, is, when(is.at_ms), now);
            let line = match self.is_open(is) {
                true => line,
                false => line.folded(),
            };
            (is.at_ms, line)
        }));
        let replaced = self.replaced();
        lines.retain(|(_, line)| !replaced.contains(&*line.id));
        lines.sort_by_key(|(at_ms, _)| Reverse(*at_ms));
        lines
    }

    pub fn days(&self, index: &Index, now: u64) -> Vec<Day> {
        let today = formatting::start_of_day(now);
        let mut days: Vec<(u64, Day)> = vec![];
        for (at_ms, line) in self.lines(index, now) {
            let day = formatting::start_of_day(at_ms);
            match days.last_mut().filter(|(at, _)| *at == day) {
                Some((_, last)) => last.lines.push(line),
                None => {
                    let name = name_of_day(day, today);
                    let lines = vec![line];
                    days.push((day, Day { name, lines }));
                }
            }
        }
        days.into_iter().map(|(_, day)| day).collect()
    }
}

fn name_of_day(day: u64, today: u64) -> String {
    let past = (formatting::local(today).date() - formatting::local(day).date()).get_days();
    match past {
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => formatting::local(day).strftime("%A %-d %B").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use meh_link::api::flags::{Evidence, Flag, Icon};
    use meh_proto::profile::Harness;

    const HOUR: u64 = 3_600_000;
    const NOW: u64 = 1_790_000_000_000;

    fn note(thread: ThreadId, at_ms: u64, what: Happened) -> Notification {
        Notification {
            id: format!("{thread} {at_ms}"),
            thread,
            at_ms,
            came_ms: at_ms,
            read_ms: None,
            what,
        }
    }

    fn asks() -> Happened {
        Happened::NeedsYou {
            text: "Which?".into(),
            sign_in: false,
        }
    }

    fn merged() -> Happened {
        Happened::Archived {
            why: Archived::Merged,
            pr: Some(65),
        }
    }

    fn is_told(bench: &mut Bench, is: &Notification) {
        let unread = &mut bench.index.notifications.unread;
        unread.insert(is.thread, is.clone());
    }

    #[test]
    fn the_newest_is_first_also_before_what_needs_you() {
        let mut bench = Bench::new();
        let done = bench.thread("Fix the menus", |_| {});
        let gone = bench.thread("Add breadcrumbs", |s| s.archived = Some(Archived::Merged));
        let waits = bench.thread("Limit the key", |_| {});
        is_told(&mut bench, &note(done, NOW - HOUR, Happened::Finished));
        is_told(&mut bench, &note(gone, NOW - 12 * 60_000, merged()));
        is_told(&mut bench, &note(waits, NOW - 9 * HOUR, asks()));
        let lines = unread(&bench.index, NOW);
        let said: Vec<_> = lines
            .iter()
            .map(|line| format!("{}: {} ({})", line.title, line.what, line.when))
            .collect();
        assert_eq!(
            said,
            [
                "Add breadcrumbs: Merged #65, archived (12m)",
                "Fix the menus: Finished (1h)",
                "Limit the key: Needs you (9h)"
            ]
        );
        assert_eq!(can_be_read(&lines).len(), 2, "a question needs an answer");
        assert!(lines[0].can_restore && !lines[1].can_restore);
        assert_eq!(
            lines[1].aloud(),
            "Fix the menus, unread, Finished, 1h",
            "the mark isn't only a colour"
        );

        let subthread = bench.thread("Helper", |s| s.parent = Some(done));
        let mut read_sub = note(subthread, NOW - 2 * HOUR, Happened::Finished);
        read_sub.read_ms = Some(NOW - HOUR);
        let sub_line = line(Named::new(&bench.index, &NONE), &read_sub, "2h".into()).unwrap();
        assert!(
            !sub_line.can_put_back,
            "subthreads cannot be marked unread from notification history"
        );
    }

    #[test]
    fn the_bell_is_lit_by_what_came_since_you_looked() {
        let mut bench = Bench::new();
        let (one, two) = (bench.thread("a", |_| {}), bench.thread("b", |_| {}));
        assert_eq!(news(&bench.index, DeviceId::made_at(9)), None);
        is_told(&mut bench, &note(one, 10, asks()));
        assert_eq!(
            news(&bench.index, DeviceId::made_at(9)),
            Some(State::NeedsYou)
        );
        bench.index.notifications.seen_ms = 10;
        assert_eq!(news(&bench.index, DeviceId::made_at(9)), None);
        is_told(&mut bench, &note(two, 11, Happened::Finished));
        assert_eq!(
            news(&bench.index, DeviceId::made_at(9)),
            Some(State::Unread)
        );
    }

    #[test]
    fn nothing_of_a_deleting_space_is_told() {
        let mut bench = Bench::new();
        let (space, thread) = bench.space("Home");
        is_told(&mut bench, &note(thread, 10, asks()));
        let own = DeviceId::made_at(9);
        assert_eq!(news(&bench.index, own), Some(State::NeedsYou));
        assert_eq!(unread(&bench.index, NOW)[0].title, "Home");
        bench.index.spaces.get_mut(&space).unwrap().deleting = true;
        assert_eq!(news(&bench.index, own), None);
        assert!(unread(&bench.index, NOW).is_empty());
    }

    #[test]
    fn everything_is_by_day_and_keeps_up_with_what_you_read() {
        let mut bench = Bench::new();
        let one = bench.thread("a", |_| {});
        let two = bench.thread("b", |s| s.archived = Some(Archived::Merged));
        let yesterday = formatting::start_of_day(NOW) - HOUR;
        let old = note(one, yesterday, Happened::Finished);
        let gone = note(two, yesterday - HOUR, merged());
        let mut history = History::default();
        history.starts_with(Arc::new(NotificationPage {
            items: vec![old.clone(), gone.clone()],
            next: Some(gone.id.clone()),
            ..NotificationPage::default()
        }));
        assert_eq!(history.older().unwrap().after, Some(gone.id.clone()));
        history.add(&NotificationPage::default());
        assert!(history.is_complete() && history.older().is_none());

        is_told(&mut bench, &old);
        history.learn(&bench.index.notifications, NOW);
        let days = history.days(&bench.index, NOW);
        assert_eq!((days.len(), &*days[0].name), (1, "Yesterday"));
        let states: Vec<_> = days[0].lines.iter().map(|line| line.state).collect();
        assert_eq!(states, [State::Unread, State::Quiet]);
        assert!(days[0].lines[1].can_put_back && days[0].lines[1].can_restore);

        let newer = note(one, NOW, Happened::Finished);
        is_told(&mut bench, &newer);
        history.learn(&bench.index.notifications, NOW);
        let days = history.days(&bench.index, NOW);
        assert_eq!((&*days[0].name, days[1].lines.len()), ("Today", 1));
        bench.index.notifications.unread.clear();
        history.learn(&bench.index.notifications, NOW);
        let days = history.days(&bench.index, NOW);
        assert!(!days[0].lines[0].is_unread(), "it's still there");
    }

    #[test]
    fn the_newest_page_joins_what_was_read_or_starts_over_after_a_gap() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let is = |hour| Notification {
            read_ms: Some(NOW),
            ..note(thread, NOW - hour * HOUR, Happened::Finished)
        };
        let page = |hours: [u64; 2]| {
            let items = hours.map(is).to_vec();
            let next = Some(items[1].id.clone());
            Arc::new(NotificationPage {
                items,
                next,
                ..NotificationPage::default()
            })
        };
        let goes_on_after = |history: &History| history.older().unwrap().after;
        let mut history = History::default();
        history.starts_with(page([9, 10]));
        history.add(&page([11, 12]));
        history.starts_with(page([8, 9]));
        assert_eq!(history.all.len(), 5);
        assert_eq!(goes_on_after(&history), Some(is(12).id));

        history.starts_with(page([2, 3]));
        assert_eq!(history.all.len(), 2, "some between them may be missing");
        assert_eq!(goes_on_after(&history), Some(is(3).id));
    }

    #[test]
    fn only_the_latest_about_the_same_thing_stays_but_nothing_unread_goes() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let is_read = |is: Notification| Notification {
            read_ms: Some(is.at_ms),
            ..is
        };
        let asked = is_read(note(thread, NOW - 5 * HOUR, asks()));
        let update = |id: &str, at_ms| FinishedUpdate {
            id: id.into(),
            at_ms,
            what: Updated::Meh,
            on: BTreeSet::new(),
            version: Some(id.into()),
        };
        let about = |its: &[(&str, &str)]| {
            let its = its.iter();
            its.map(|(id, about)| ((*id).into(), (*about).into()))
                .collect()
        };
        let page = NotificationPage {
            items: vec![asked],
            updates: vec![update("0.4.4", NOW - 4 * HOUR)],
            flags: vec![
                flagged("seen", NOW - 3 * HOUR, Some(NOW)),
                flagged("not seen", NOW - 3 * HOUR, None),
            ],
            about: about(&[
                (&format!("{thread} {}", NOW - 5 * HOUR), &thread.to_string()),
                ("0.4.4", "meh"),
                ("seen", "x"),
                ("not seen", "y"),
            ]),
            next: Some("older".into()),
            ..NotificationPage::default()
        };
        let not_seen = page.flags[1].clone();
        bench.index.notifications.flags = vec![not_seen.clone()];
        let mut history = History::default();
        history.starts_with(Arc::new(page.clone()));
        let shown = |history: &mut History, bench: &Bench| -> Vec<_> {
            history.learn(&bench.index.notifications, NOW);
            let days = history.days(&bench.index, NOW).into_iter();
            let lines = days.flat_map(|day| day.lines);
            lines.map(|line| line.id).collect()
        };
        assert_eq!(shown(&mut history, &bench).len(), 4);

        let finished = note(thread, NOW, Happened::Finished);
        is_told(&mut bench, &finished);
        let newer = NotificationPage {
            updates: vec![update("0.4.5", NOW - HOUR), page.updates[0].clone()],
            flags: vec![
                flagged("x again", NOW - 2 * HOUR, Some(NOW)),
                flagged("y again", NOW - 2 * HOUR + 1, Some(NOW)),
            ],
            about: about(&[
                ("0.4.5", "meh"),
                ("0.4.4", "meh"),
                ("x again", "x"),
                ("y again", "y"),
            ]),
            ..page
        };
        history.add(&newer);
        let left = [&*finished.id, "0.4.5", "y again", "x again", "not seen"];
        assert_eq!(shown(&mut history, &bench), left);

        history.turns("not seen");
        bench.index.notifications.flags.clear();
        assert_eq!(shown(&mut history, &bench), left, "you're reading it");
        history.opened.clear();
        assert_eq!(shown(&mut history, &bench), left[..4]);
        bench.index.notifications.flags = vec![not_seen];
        assert_eq!(shown(&mut history, &bench), left, "the gateway refused it");

        history.turns("not seen");
        bench.index.notifications.flags.clear();
        let mut again = newer;
        again.updates.push(update("before it all", NOW - 9 * HOUR));
        history.starts_with(Arc::new(again));
        let is_there = shown(&mut history, &bench).contains(&"not seen".to_owned());
        assert!(is_there, "also once the first page reaches further");
    }

    #[test]
    fn an_older_gateway_sends_all_of_them_and_none_goes_missing() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let is = |hour| Notification {
            read_ms: Some(NOW),
            ..note(thread, NOW - hour * HOUR, asks())
        };
        let mut history = History::default();
        history.starts_with(Arc::new(NotificationPage {
            items: vec![is(1), is(2)],
            ..NotificationPage::default()
        }));
        history.learn(&bench.index.notifications, NOW);
        let days = history.days(&bench.index, NOW).into_iter();
        let many = days.map(|day| day.lines.len()).sum::<usize>();
        assert_eq!(many, 2, "phones ask for more once there are more");
    }

    #[test]
    fn clearing_empties_the_list_but_for_what_needs_you() {
        let mut bench = Bench::new();
        let threads = ["a", "b", "c"].map(|title| bench.thread(title, |_| {}));
        let [asked, finished, old] = threads;
        let is_read = |is: Notification| Notification {
            read_ms: Some(is.at_ms),
            ..is
        };
        let page = NotificationPage {
            items: vec![is_read(note(old, NOW - 2 * HOUR, Happened::Finished))],
            next: Some("older".into()),
            ..NotificationPage::default()
        };
        is_told(&mut bench, &note(asked, NOW - HOUR, asks()));
        is_told(&mut bench, &note(finished, NOW - HOUR, Happened::Finished));
        bench.index.notifications.cleared_ms = NOW - 3 * HOUR;
        let mut history = History::default();
        history.learn(&bench.index.notifications, NOW);
        history.starts_with(Arc::new(page));
        let shown = |history: &mut History, bench: &Bench, now| -> Vec<_> {
            history.learn(&bench.index.notifications, now);
            let days = history.days(&bench.index, now);
            let lines = days.into_iter().flat_map(|day| day.lines);
            lines.map(|line| line.title).collect()
        };
        assert_eq!(shown(&mut history, &bench, NOW).len(), 3);
        assert!(!history.is_complete());

        let before = bench.index.notifications.clone();
        bench.index.notifications.unread.remove(&finished);
        bench.index.notifications.cleared_ms += 1;
        assert_eq!(shown(&mut history, &bench, NOW), ["a"]);
        assert!(history.is_complete(), "nothing older is left either");

        let early = std::mem::replace(&mut bench.index.notifications, before);
        assert_eq!(shown(&mut history, &bench, NOW).len(), 3, "it was refused");
        assert!(!history.is_complete());

        bench.index.notifications = early;
        shown(&mut history, &bench, NOW);
        bench.index.notifications.cleared_ms = NOW + HOUR;
        assert_eq!(shown(&mut history, &bench, NOW), ["a"]);

        bench.index.notifications.unread.clear();
        let after = shown(&mut history, &bench, NOW);
        assert_eq!(after, ["a"], "answered later, on a clock that's behind");
        is_told(&mut bench, &note(old, NOW - 2 * HOUR, Happened::Finished));
        assert_eq!(
            shown(&mut history, &bench, NOW).len(),
            2,
            "marked as unread"
        );
    }

    #[test]
    fn only_a_question_leaves_nothing_to_clear() {
        let mut bench = Bench::new();
        let (one, two) = (bench.thread("a", |_| {}), bench.thread("b", |_| {}));
        is_told(&mut bench, &note(one, NOW, asks()));
        assert!(!can_be_cleared(&unread(&bench.index, NOW)));
        is_told(&mut bench, &note(two, NOW, Happened::Finished));
        assert!(can_be_cleared(&unread(&bench.index, NOW)));
    }

    #[test]
    fn what_ended_never_looks_like_a_question() {
        let mut bench = Bench::new();
        let archived = |why| Happened::Archived { why, pr: None };
        let failed = Happened::Failed {
            text: String::new(),
        };
        let kinds = [
            asks(),
            failed,
            Happened::Finished,
            merged(),
            archived(Archived::Closed),
        ];
        let many = kinds.len();
        for (at, what) in kinds.into_iter().enumerate() {
            let thread = bench.thread("a", |_| {});
            is_told(&mut bench, &note(thread, NOW - at as u64, what));
        }
        let lines = unread(&bench.index, NOW);
        let icons: BTreeSet<_> = lines.iter().map(|line| line.icon).collect();
        assert_eq!(icons.len(), many, "{icons:?}");
    }

    #[test]
    fn one_you_restored_says_so() {
        assert_eq!(what(&merged(), true), "Merged #65, archived");
        assert_eq!(what(&merged(), false), "Merged #65, restored");
    }

    #[test]
    fn a_row_adds_only_what_its_icon_cant_say() {
        let mut bench = Bench::new();
        let top = bench.thread("Clear the backlog", |_| {});
        let child = |s: &mut meh_proto::thread::Summary| s.parent = Some(top);
        let landed = bench.thread("Fix the race", |s| {
            child(s);
            s.archived = Some(Archived::Merged);
        });
        let asked = bench.thread("Check it on a Mac", child);
        for (thread, what) in [
            (top, Happened::Finished),
            (landed, merged()),
            (asked, asks()),
        ] {
            is_told(&mut bench, &note(thread, NOW, what));
        }
        let lines = unread(&bench.index, NOW);
        let of = |thread| {
            lines
                .iter()
                .find(|line| line.thread == Some(thread))
                .unwrap()
        };
        let adds = |thread| {
            let line = of(thread);
            (line.within.as_deref(), line.words.as_deref(), &*line.detail)
        };
        let within = Some("Clear the backlog");
        assert_eq!(adds(top), (None, None, ""));
        assert_eq!(adds(landed), (within, None, "#65"));
        assert_eq!(adds(asked), (within, Some("Which?"), ""));
        assert_eq!(
            of(landed).aloud(),
            "Fix the race, unread, Merged #65, archived, in Clear the backlog, now"
        );
        assert_eq!(
            of(asked).aloud(),
            "Check it on a Mac, needs you, Which?, in Clear the backlog, now"
        );
    }

    #[test]
    fn finished_updates_are_read_lines_between_the_threads() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the menus", |_| {});
        let update = |id: &str, at_ms, what, version: Option<&str>| FinishedUpdate {
            id: id.into(),
            at_ms,
            what,
            on: BTreeSet::new(),
            version: version.map(str::to_owned),
        };
        let agent = Harness::Codex;
        let page = NotificationPage {
            items: vec![Notification {
                read_ms: Some(NOW - 2 * HOUR),
                ..note(thread, NOW - 2 * HOUR, Happened::Finished)
            }],
            updates: vec![
                update("meh", NOW - HOUR, Updated::Meh, Some("0.4.4")),
                update("codex", NOW - 3 * HOUR, Updated::Agent { agent }, None),
                update("later", NOW, Updated::Unknown, None),
            ],
            ..NotificationPage::default()
        };
        let mut history = History::default();
        history.starts_with(Arc::new(page));
        history.learn(&bench.index.notifications, NOW);
        let days = history.days(&bench.index, NOW);
        let lines: Vec<_> = days.iter().flat_map(|day| &day.lines).collect();
        let titles: Vec<_> = lines.iter().map(|line| &*line.title).collect();
        let its = &*bench.index.threads[&thread].summary.title;
        assert_eq!(titles, ["meh", its, "Codex"]);
        assert!(lines.iter().all(|line| !line.is_unread()));
        assert_eq!(lines[0].thread, None);
        assert!(!lines[0].can_put_back && can_be_cleared(&[lines[0].clone()]));
        let when = &lines[0].when;
        assert_eq!(lines[0].aloud(), format!("meh, 0.4.4, Updated, {when}"));

        bench.index.notifications.cleared_ms = NOW - HOUR;
        history.learn(&bench.index.notifications, NOW);
        assert_eq!(history.days(&bench.index, NOW), []);
    }

    fn flagged(id: &str, at_ms: u64, read_ms: Option<u64>) -> FlagEntry {
        FlagEntry {
            id: id.into(),
            at_ms,
            read_ms,
            times: 1,
            flag: Flag {
                title: id.into(),
                of: None,
                did: None,
                icon: Icon::Files,
                on: DeviceId::made_at(1),
                thread: None,
                evidence: vec![],
                has_more: false,
            },
        }
    }

    fn titles(history: &History, bench: &Bench) -> Vec<(String, bool)> {
        let days = history.days(&bench.index, NOW).into_iter();
        let lines = days.flat_map(|day| day.lines);
        lines
            .map(|line| (line.title.clone(), line.is_unread()))
            .collect()
    }

    #[test]
    fn security_is_the_same_list_without_the_rest_and_nothing_clears_it() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let new = flagged("new", NOW, None);
        let old = flagged("old", NOW - 2 * HOUR, Some(NOW - 2 * HOUR));
        let finished = Notification {
            read_ms: Some(NOW - HOUR),
            ..note(thread, NOW - HOUR, Happened::Finished)
        };
        let page = NotificationPage {
            items: vec![finished],
            flags: vec![new.clone(), old],
            ..NotificationPage::default()
        };
        bench.index.notifications.flags = vec![new.clone()];
        let [mut all, mut security] = [false, true].map(|only| {
            let mut history = History::of(only);
            history.learn(&bench.index.notifications, NOW);
            history.starts_with(Arc::new(page.clone()));
            history.learn(&bench.index.notifications, NOW);
            history
        });
        let is = |title: &str, is_new| (title.to_owned(), is_new);
        let (first, last) = (is("new", true), is("old", false));
        let expected = [first.clone(), is("a", false), last.clone()];
        assert_eq!(titles(&all, &bench), expected);
        assert_eq!(titles(&security, &bench), [first.clone(), last.clone()]);
        assert_eq!(
            news(&bench.index, DeviceId::made_at(9)),
            Some(State::Unread)
        );

        bench.index.notifications.cleared_ms = NOW;
        for history in [&mut all, &mut security] {
            history.learn(&bench.index.notifications, NOW);
        }
        let left = std::slice::from_ref(&first);
        assert_eq!(titles(&all, &bench), left, "nobody has read it");
        bench.index.notifications.flags[0].read_ms = Some(NOW);
        for history in [&mut all, &mut security] {
            history.learn(&bench.index.notifications, NOW);
        }
        assert_eq!(titles(&all, &bench), []);
        assert_eq!(titles(&security, &bench), [is("new", false), last]);
    }

    #[test]
    fn an_entry_is_open_while_its_new_in_security_and_else_once_you_open_it() {
        let bench = Bench::new();
        let evidence = Evidence {
            name: "a.md".into(),
            word: "Changed".into(),
            at_ms: None,
            text: vec![],
        };
        let [mut new, mut old] =
            [("new", None), ("old", Some(NOW))].map(|(id, read_ms)| flagged(id, NOW, read_ms));
        new.flag.evidence = vec![evidence.clone()];
        old.flag.evidence = vec![evidence];
        let again = FlagEntry {
            at_ms: NOW + 1,
            ..new.clone()
        };
        let page = Arc::new(NotificationPage {
            flags: vec![new, old],
            ..NotificationPage::default()
        });
        let open = |history: &History| {
            let days = history.days(&bench.index, NOW).into_iter();
            let lines = days.flat_map(|day| day.lines);
            let open = lines.filter(|line| {
                let its = line.security.as_ref().unwrap();
                assert!(its.can_open);
                its.is_open()
            });
            let mut open: Vec<_> = open.map(|line| line.id).collect();
            open.sort();
            open
        };
        let [mut all, mut security] = [false, true].map(|only| {
            let mut history = History::of(only);
            history.starts_with(page.clone());
            history
        });
        assert_eq!(open(&all), [""; 0]);
        assert_eq!(open(&security), ["new"]);
        all.turns("old");
        assert_eq!(open(&all), ["old"]);
        for id in ["old", "new"] {
            security.turns(id);
        }
        assert_eq!(open(&security), ["old"]);
        security.opens("old");
        assert_eq!(open(&security), ["old"], "from the bell it only opens");
        security.add(&NotificationPage {
            flags: vec![again],
            ..NotificationPage::default()
        });
        assert_eq!(open(&security), ["new", "old"], "it happened again");
    }

    #[test]
    fn whats_beyond_the_newest_unread_ones_stays_as_the_gateway_said() {
        let mut bench = Bench::new();
        let newest = (0..MOST_UNREAD_SHOWN as u64).map(|n| flagged(&format!("{n}"), NOW - n, None));
        bench.index.notifications.flags = newest.collect();
        let older = flagged("older", NOW - HOUR, None);
        let mut history = History::of(true);
        history.starts_with(Arc::new(NotificationPage {
            flags: vec![older],
            ..NotificationPage::default()
        }));
        history.learn(&bench.index.notifications, NOW);
        assert_eq!(titles(&history, &bench), [("older".to_owned(), true)]);
        bench.index.notifications.flags.pop();
        history.learn(&bench.index.notifications, NOW);
        assert_eq!(titles(&history, &bench), [("older".to_owned(), false)]);
    }

    #[test]
    fn a_read_goes_for_what_was_shown_and_a_removed_device_has_been_nowhere() {
        let place = Evidence {
            name: "192.0.2.7".into(),
            word: "Signed in".into(),
            at_ms: Some(NOW),
            text: vec![],
        };
        let mut its = flagged("key", NOW, None);
        its.flag.evidence = vec![place];
        let mut history = History::of(true);
        history.add(&NotificationPage {
            flags: vec![its],
            ..NotificationPage::default()
        });
        assert_eq!(history.shown_ms(&["key".to_owned()]), Some(NOW));
        assert_eq!(history.shown_ms(&["another".to_owned()]), None);
        history.forgets_devices_but(&BTreeMap::new());
        assert_eq!(history.flags[0].flag.evidence, []);
    }

    #[test]
    fn an_older_gateway_has_no_security_to_page_through() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let mut history = History::of(true);
        history.starts_with(Arc::new(NotificationPage {
            items: vec![note(thread, NOW, Happened::Finished)],
            next: Some("more".into()),
            ..NotificationPage::default()
        }));
        history.learn(&bench.index.notifications, NOW);
        assert_eq!(titles(&history, &bench), []);
        assert!(history.is_complete());
        let says = history.ends_with(true);
        assert_eq!(says.as_deref(), Some("No security notifications."));
    }
}
