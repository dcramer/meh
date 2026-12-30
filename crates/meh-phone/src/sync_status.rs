use std::time::{Duration, Instant};

pub const REPORT_AFTER: Duration = Duration::from_secs(1);
pub const REFRESH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct SyncStatus {
    is_list_outdated: bool,
    outdated_since: Option<Instant>,
    is_reported: bool,
    refreshes: Vec<(u64, Instant)>,
}

impl SyncStatus {
    pub fn is_list_outdated(&self) -> bool {
        self.is_list_outdated
    }

    pub fn set_list_outdated(&mut self, is_outdated: bool) {
        self.is_list_outdated = is_outdated;
    }

    pub fn start_refresh(&mut self, request: u64, now: Instant) {
        self.refreshes.push((request, now + REFRESH_TIMEOUT));
    }

    pub fn take_finished_refreshes(&mut self, is_catching_up: bool, now: Instant) -> Vec<u64> {
        let finished = |(_, deadline): &mut (u64, Instant)| !is_catching_up || *deadline <= now;
        let finished = self.refreshes.extract_if(.., finished);
        finished.map(|(request, _)| request).collect()
    }

    pub fn report(&mut self, is_catching_up: bool, now: Instant) -> Option<bool> {
        if !is_catching_up {
            self.outdated_since = None;
            return std::mem::take(&mut self.is_reported).then_some(false);
        }
        let since = *self.outdated_since.get_or_insert(now);
        let is_due = !self.is_reported && now.duration_since(since) >= REPORT_AFTER;
        self.is_reported |= is_due;
        is_due.then_some(true)
    }

    pub fn next_change_in(&self, now: Instant) -> Option<Duration> {
        let report = self.outdated_since.filter(|_| !self.is_reported);
        let report = report.map(|since| since + REPORT_AFTER);
        let deadlines = self.refreshes.iter().map(|(_, deadline)| *deadline);
        let next = report.into_iter().chain(deadlines).min()?;
        Some(next.saturating_duration_since(now))
    }
}
