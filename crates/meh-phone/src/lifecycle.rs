use crate::session_state::Last;
use meh_client::{
    client_state::ClientState,
    id_across_versions,
    presence::PresenceTracker,
    session_restore::{Place, SessionRestore, is_a_while_ago},
};
use meh_link::api::Index;
use meh_proto::id::{DeviceId, ThreadId};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct You {
    is_in_front: bool,
    is_covered: bool,
    is_placed: bool,
    was_seen: bool,
    here: PresenceTracker,
    returning: Option<SessionRestore>,
    chose_ms: Option<u64>,
    brings: Option<ThreadId>,
    left_unread: Option<ThreadId>,
    last: Last,
}

impl You {
    pub fn were_in(last: Last) -> Self {
        Self {
            last,
            ..Self::default()
        }
    }

    pub fn remembers(&mut self, last: Last) {
        self.last = last;
    }

    pub fn last(&self) -> &Last {
        &self.last
    }

    pub fn set_shows_transcript(&mut self, on: bool) {
        self.last.set_shows_transcript(on);
    }

    pub fn forgets(&mut self) {
        self.last.forget();
    }

    pub fn leaves_its_gateway(&mut self) {
        (self.here, self.returning, self.brings) = (PresenceTracker::default(), None, None);
        (self.is_placed, self.chose_ms) = (false, None);
    }

    pub fn is_in_front(&self) -> bool {
        self.is_in_front
    }

    pub fn is_covered(&self) -> bool {
        self.is_covered
    }

    pub fn comes_to_front(&mut self, now_ms: u64) -> bool {
        let needs_a_fresh_list = !self.is_in_front && self.comes_back(now_ms);
        self.is_in_front = true;
        needs_a_fresh_list
    }

    fn comes_back(&mut self, now_ms: u64) -> bool {
        self.here.comes_back();
        let chose = self.chose_ms;
        let has_chosen = chose.is_some_and(|at_ms| !is_a_while_ago(at_ms, now_ms));
        if has_chosen || self.returning.is_some() {
            return false;
        }
        let left = self.last.left();
        self.returning = left.and_then(|left| SessionRestore::after(left, now_ms));
        self.returning.is_some()
    }

    pub fn goes_to_back(
        &mut self,
        index: &Index,
        open: Option<ThreadId>,
        is_kept: bool,
        now_ms: u64,
    ) {
        self.is_in_front = false;
        if !std::mem::take(&mut self.was_seen) {
            return;
        }
        (self.chose_ms, self.returning) = (None, None);
        if is_kept {
            self.last.leaves(index, open, self.is_covered, now_ms);
        }
    }

    pub fn falls_asleep(&mut self) -> bool {
        if !self.is_in_front {
            self.returning = None;
        }
        !self.is_in_front
    }

    pub fn covers(&mut self, on: bool) {
        self.is_covered = on;
        self.left_unread = None;
    }

    pub fn chooses(&mut self, thread: Option<ThreadId>, now_ms: u64) {
        (self.chose_ms, self.returning, self.brings) = (Some(now_ms), None, None);
        if let Some(thread) = thread {
            if self.left_unread == Some(thread) {
                self.left_unread = None;
            }
            self.here.chooses(thread);
        }
    }

    pub fn opens(&mut self, thread: ThreadId, before: Option<ThreadId>, now_ms: u64) {
        self.left_unread = None;
        let is_brought = self.brings.take() == Some(thread);
        let was_placed = std::mem::replace(&mut self.is_placed, true);
        if self.is_in_front && was_placed && before != Some(thread) && !is_brought {
            self.chooses(Some(thread), now_ms);
        }
    }

    pub fn closes(&mut self, before: Option<ThreadId>, now_ms: u64) {
        if self.is_in_front && before.is_some() {
            self.chooses(None, now_ms);
        }
        self.is_placed = true;
    }

    pub fn is_written_in(&mut self, thread: ThreadId) {
        self.here.is_written_in(thread);
        self.returning = None;
    }

    pub fn uses(&mut self) {
        self.here.is_used();
        self.returning = None;
    }

    pub fn scrolls(&mut self, now: Instant) {
        self.here.is_scrolled(now);
    }

    pub fn leaves_unread(&mut self, thread: ThreadId) {
        self.left_unread = Some(thread);
    }

    pub fn reads(&self, open: Option<ThreadId>, is_looked_at: bool) -> Option<ThreadId> {
        let open = open.filter(|_| is_looked_at && !self.is_covered);
        open.filter(|thread| self.left_unread != Some(*thread))
    }

    pub fn has_a_fresh_list(&mut self) {
        if let Some(returning) = &mut self.returning {
            returning.has_a_fresh_list();
        }
    }

    pub fn says_in(&self, now: Instant) -> Option<Duration> {
        self.here.says_in(now)
    }

    pub fn says(
        &mut self,
        open: Option<ThreadId>,
        is_looked_at: bool,
        (now, now_ms): (Instant, u64),
    ) -> Option<ThreadId> {
        self.was_seen |= is_looked_at;
        let is_seen = is_looked_at && !self.is_covered;
        self.here.shows(open.filter(|_| is_seen), now);
        let thread = self.here.says(now)?;
        self.last.is_used(now_ms);
        Some(thread)
    }

    pub fn finds_your_place(
        &mut self,
        board: &ClientState,
        own: DeviceId,
        from: Option<ThreadId>,
        now: Instant,
    ) -> Option<Value> {
        if !self.is_placed {
            return None;
        }
        let to = SessionRestore::goes_to(&mut self.returning, board, own, from, now)?;
        let (thread, project) = match to {
            Place::Thread(thread) => (Some(thread), None),
            Place::New(target) => (None, id_across_versions(target)),
        };
        self.brings = thread;
        Some(json!({"heard": "went_on", "thread": thread, "project": project, "from": from}))
    }
}
