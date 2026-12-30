use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const REPORT_AFTER: Duration = Duration::from_secs(1);
pub const REFRESH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncNote {
    Updating,
    Offline { as_of: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshedBy {
    Request(u64),
    ConversationPage,
}

#[derive(Default)]
pub struct SyncStatus {
    is_list_outdated: bool,
    outdated_since: Option<Instant>,
    note: Option<SyncNote>,
    refreshes: Vec<(RefreshedBy, Instant)>,
}

impl SyncStatus {
    pub fn is_list_outdated(&self) -> bool {
        self.is_list_outdated
    }

    pub fn set_list_outdated(&mut self, is_outdated: bool) {
        self.is_list_outdated = is_outdated;
    }

    pub fn start_refresh(&mut self, by: RefreshedBy, now: Instant) {
        self.refreshes.push((by, now + REFRESH_TIMEOUT));
    }

    pub fn take_finished_refreshes(
        &mut self,
        is_catching_up: bool,
        now: Instant,
    ) -> Vec<RefreshedBy> {
        let finished =
            |(_, deadline): &mut (RefreshedBy, Instant)| !is_catching_up || *deadline <= now;
        let finished = self.refreshes.extract_if(.., finished);
        finished.map(|(by, _)| by).collect()
    }

    pub fn update_note(
        &mut self,
        is_catching_up: bool,
        offline_as_of: Option<String>,
        now: Instant,
    ) -> Option<Value> {
        let note = match offline_as_of {
            Some(as_of) => {
                self.outdated_since = None;
                Some(SyncNote::Offline { as_of })
            }
            None if is_catching_up => {
                let since = *self.outdated_since.get_or_insert(now);
                match now.duration_since(since) >= REPORT_AFTER {
                    true => Some(SyncNote::Updating),
                    false => self.note.clone(),
                }
            }
            None => {
                self.outdated_since = None;
                None
            }
        };
        if note == self.note {
            return None;
        }
        self.note = note;
        Some(self.message())
    }

    fn message(&self) -> Value {
        let words = self.note.as_ref().map(|note| match note {
            SyncNote::Updating => "Updating",
            SyncNote::Offline { as_of } => as_of,
        });
        let is_updating = self.note == Some(SyncNote::Updating);
        json!({"heard": "sync_note", "words": words, "is_updating": is_updating})
    }

    pub fn next_change_in(&self, now: Instant) -> Option<Duration> {
        let is_noted = self.note == Some(SyncNote::Updating);
        let report = self.outdated_since.filter(|_| !is_noted);
        let report = report.map(|since| since + REPORT_AFTER);
        let deadlines = self.refreshes.iter().map(|(_, deadline)| *deadline);
        let next = report.into_iter().chain(deadlines).min()?;
        Some(next.saturating_duration_since(now))
    }
}
