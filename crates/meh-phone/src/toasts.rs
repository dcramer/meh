use meh_client::{
    artifact_commands::Undo,
    toasts::{Kind, TIME_TO_UNDO, Toasts, Words},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastAction {
    UndoArtifact(Undo),
    TakeBack(u64),
}

impl ToastAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::UndoArtifact(_) | Self::TakeBack(_) => "Undo",
        }
    }
}

#[derive(Serialize)]
struct Shown<'a> {
    id: u64,
    kind: Kind,
    icon: &'static str,
    what: &'a str,
    more: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<&'static str>,
}

type Snapshot = Vec<(u64, Kind, String, Option<String>, Option<&'static str>)>;

#[derive(Default)]
pub struct PhoneToasts {
    queue: Toasts<ToastAction>,
    ticked_at: Option<Instant>,
    is_visible: bool,
    is_frozen: bool,
    last_told: Snapshot,
}

impl PhoneToasts {
    pub fn set_visible(
        &mut self,
        on: bool,
        frozen: bool,
        now: Instant,
        base_active: bool,
    ) -> Option<Value> {
        self.tick(now, base_active);
        (self.is_visible, self.is_frozen) = (on, frozen);
        self.sync_clock(now, base_active);
        self.take_snapshot()
    }

    pub fn settle(&mut self, now: Instant, base_active: bool) -> Option<Value> {
        self.tick(now, base_active);
        self.sync_clock(now, base_active);
        self.take_snapshot()
    }

    pub fn next_in(&self, now: Instant) -> Option<Duration> {
        let since = self.ticked_at?;
        let expiry = self.queue.next_expiry()?;
        let elapsed = now.saturating_duration_since(since);
        Some(expiry.saturating_sub(elapsed))
    }

    pub fn add(
        &mut self,
        kind: Kind,
        words: Words,
        now: Instant,
        base_active: bool,
    ) -> Option<Value> {
        self.add_with_action(kind, words, None, now, base_active)
    }

    pub fn add_with_action(
        &mut self,
        kind: Kind,
        words: Words,
        action: Option<ToastAction>,
        now: Instant,
        base_active: bool,
    ) -> Option<Value> {
        self.tick(now, base_active);
        let holds_change = matches!(action, Some(ToastAction::TakeBack(_)));
        let id = self.queue.add(kind, words, action);
        if holds_change {
            self.queue.expires_in(id, TIME_TO_UNDO);
        }
        self.sync_clock(now, base_active);
        self.take_snapshot()
    }

    pub fn held_change(&self) -> Option<(u64, u64)> {
        let mut all = self.queue.all().iter();
        all.find_map(|toast| match toast.offers {
            Some(ToastAction::TakeBack(change)) => Some((toast.id, change)),
            _ => None,
        })
    }

    pub fn take_action(
        &mut self,
        id: u64,
        now: Instant,
        base_active: bool,
    ) -> (Option<ToastAction>, Option<Value>) {
        self.tick(now, base_active);
        let found = self
            .queue
            .all()
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.offers.clone());
        self.queue.close(id, Duration::ZERO);
        self.sync_clock(now, base_active);
        (found, self.take_snapshot())
    }

    pub fn failed(
        &mut self,
        what: &str,
        why: &str,
        now: Instant,
        base_active: bool,
    ) -> Option<Value> {
        self.add(Kind::Failed, Words::failed(what, why), now, base_active)
    }

    pub fn cant(&mut self, words: &str, now: Instant, base_active: bool) -> Option<Value> {
        self.add(Kind::Cant, Words::of(words), now, base_active)
    }

    pub fn close(&mut self, id: u64, now: Instant, base_active: bool) -> Option<Value> {
        self.tick(now, base_active);
        self.queue.close(id, Duration::ZERO);
        self.sync_clock(now, base_active);
        self.take_snapshot()
    }

    pub fn clear(&mut self) -> Option<Value> {
        self.queue.clear();
        self.ticked_at = None;
        self.take_snapshot()
    }

    fn tick(&mut self, now: Instant, base_active: bool) {
        let should_tick = base_active && self.is_visible && !self.is_frozen;
        if let Some(since) = self.ticked_at {
            self.queue.is_front = true;
            self.queue
                .pass(now.saturating_duration_since(since), Duration::ZERO);
        }
        self.queue.is_front = should_tick;
    }

    fn sync_clock(&mut self, now: Instant, base_active: bool) {
        let should_tick = base_active && self.is_visible && !self.is_frozen;
        self.queue.is_front = should_tick;
        self.ticked_at = (should_tick && !self.queue.is_empty()).then_some(now);
    }

    fn take_snapshot(&mut self) -> Option<Value> {
        let now: Snapshot = self
            .queue
            .all()
            .iter()
            .map(|toast| {
                (
                    toast.id,
                    toast.kind,
                    toast.words.what.clone(),
                    toast.words.more.clone(),
                    toast.offers.as_ref().map(ToastAction::label),
                )
            })
            .collect();
        if now == self.last_told {
            return None;
        }
        self.last_told = now;
        let shown = self.queue.all().iter().map(|toast| Shown {
            id: toast.id,
            kind: toast.kind,
            icon: toast.kind.icon(),
            what: &toast.words.what,
            more: toast.words.more.as_deref(),
            action: toast.offers.as_ref().map(ToastAction::label),
        });
        Some(json!({"heard": "toasts", "toasts": shown.collect::<Vec<_>>()}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn staggered_toasts_expire_independently_and_unrelated_settles_never_postpone() {
        let start = Instant::now();
        let mut toasts = PhoneToasts::default();
        assert!(toasts.set_visible(true, false, start, true).is_none());

        let t0 = start + 60 * SECOND;
        let first = toasts
            .add(Kind::Done, Words::of("First"), t0, true)
            .expect("first snapshot");
        assert_eq!(first["toasts"].as_array().unwrap().len(), 1);
        assert_eq!(toasts.next_in(t0), Some(3 * SECOND));

        let t1 = t0 + SECOND;
        assert!(toasts.settle(t1, true).is_none());
        assert_eq!(toasts.next_in(t1), Some(2 * SECOND));

        let t2 = t0 + 2 * SECOND;
        let both = toasts
            .add(Kind::Done, Words::of("Second"), t2, true)
            .expect("both snapshot");
        assert_eq!(both["toasts"].as_array().unwrap().len(), 2);
        assert_eq!(toasts.next_in(t2), Some(SECOND));

        let t3 = t0 + 3 * SECOND;
        let only_second = toasts.settle(t3, true).expect("first expired");
        let list = only_second["toasts"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["what"], "Second");
        assert_eq!(toasts.next_in(t3), Some(2 * SECOND));

        let t4 = t2 + 3 * SECOND;
        let empty = toasts.settle(t4, true).expect("second expired");
        assert!(empty["toasts"].as_array().unwrap().is_empty());
        assert_eq!(toasts.next_in(t4), None);
    }

    #[test]
    fn pausing_visibility_or_foreground_freezes_timers_until_resumed() {
        let start = Instant::now();
        let mut toasts = PhoneToasts::default();
        toasts.set_visible(true, false, start, true);
        toasts.add(Kind::Done, Words::of("Copied"), start, true);

        let t1 = start + SECOND;
        assert!(toasts.settle(t1, false).is_none());
        assert_eq!(toasts.next_in(t1), None);

        let t2 = t1 + 120 * SECOND;
        assert!(toasts.settle(t2, true).is_none());
        assert_eq!(toasts.next_in(t2), Some(2 * SECOND));

        assert!(
            toasts
                .set_visible(false, false, t2 + SECOND, true)
                .is_none()
        );
        assert_eq!(toasts.next_in(t2 + SECOND), None);

        let t3 = t2 + 60 * SECOND;
        assert!(toasts.set_visible(true, false, t3, true).is_none());
        assert_eq!(toasts.next_in(t3), Some(SECOND));

        let empty = toasts.settle(t3 + SECOND, true).expect("expired");
        assert!(empty["toasts"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_held_change_can_be_undone_for_as_long_as_on_the_desktop() {
        let now = Instant::now();
        let mut toasts = PhoneToasts::default();
        toasts.set_visible(true, false, now, true);
        let undo = Some(ToastAction::TakeBack(7));
        toasts.add_with_action(Kind::Done, Words::of("Moved to Home"), undo, now, true);
        assert_eq!(toasts.held_change().map(|(_, change)| change), Some(7));
        assert_eq!(toasts.next_in(now), Some(TIME_TO_UNDO));
        toasts.settle(now + TIME_TO_UNDO, true);
        assert_eq!(toasts.held_change(), None);
    }

    #[test]
    fn frozen_mode_keeps_toasts_until_closed_or_cleared() {
        let start = Instant::now();
        let mut toasts = PhoneToasts::default();
        toasts.set_visible(true, true, start, true);
        let said = toasts
            .failed("Couldn't rename", "refused", start, true)
            .expect("snapshot");
        let id = said["toasts"][0]["id"].as_u64().unwrap();
        assert_eq!(toasts.next_in(start), None);
        assert!(toasts.settle(start + 60 * SECOND, true).is_none());

        let closed = toasts.close(id, start + 60 * SECOND, true).expect("closed");
        assert!(closed["toasts"].as_array().unwrap().is_empty());
    }
}
