use crate::formatting::sentence;
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const MOST: usize = 3;
pub const TIME_TO_UNDO: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Failed,
    Cant,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Words {
    pub what: String,
    pub more: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Toast<A = ()> {
    pub id: u64,
    pub kind: Kind,
    pub words: Words,
    pub offers: Option<A>,
    pub left: Duration,
    pub leaving: bool,
    expires_unseen: bool,
}

pub struct Toasts<A = ()> {
    last: u64,
    all: Vec<Toast<A>>,
    pub is_front: bool,
    pub is_pointed_at: bool,
}

impl<A> Default for Toasts<A> {
    fn default() -> Self {
        Self {
            last: 0,
            all: Vec::new(),
            is_front: false,
            is_pointed_at: false,
        }
    }
}

impl Words {
    pub fn failed(what: &str, why: &str) -> Self {
        Self {
            what: what.trim_end_matches('.').to_owned(),
            more: Some(sentence(why)),
        }
    }

    pub fn of(all: &str) -> Self {
        let (what, more) = match all.split_once(". ") {
            Some((what, more)) => (what, Some(more.to_owned())),
            None => (all.trim_end_matches('.'), None),
        };
        Self {
            what: what.to_owned(),
            more,
        }
    }

    pub fn letters(&self) -> usize {
        let more = self.more.as_ref().map_or(0, |more| more.chars().count());
        self.what.chars().count() + more
    }
}

impl Kind {
    pub fn icon(self) -> &'static str {
        match self {
            Self::Failed => "x",
            Self::Cant => "minus",
            Self::Done => "check",
        }
    }

    pub fn time_to_read(self, words: &Words) -> Duration {
        let letters = Duration::from_millis(60) * words.letters() as u32;
        let read = Duration::from_millis(1500) + letters;
        match self {
            Self::Cant | Self::Done => read.clamp(Duration::from_secs(3), Duration::from_secs(10)),
            Self::Failed => (read * 2).clamp(Duration::from_secs(8), Duration::from_secs(20)),
        }
    }
}

impl<A> Toasts<A> {
    pub fn all(&self) -> &[Toast<A>] {
        &self.all
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn add(&mut self, kind: Kind, words: Words, offers: Option<A>) -> u64 {
        self.all.retain(|toast| toast.words != words);
        if self.all.len() == MOST {
            let least = self.all.iter().position(|toast| toast.kind != Kind::Failed);
            self.all.remove(least.unwrap_or(0));
        }
        self.last += 1;
        let id = self.last;
        self.all.push(Toast {
            id,
            kind,
            left: kind.time_to_read(&words),
            words,
            offers,
            leaving: false,
            expires_unseen: false,
        });
        id
    }

    pub fn expires_in(&mut self, id: u64, time: Duration) {
        for toast in self.all.iter_mut().filter(|toast| toast.id == id) {
            (toast.left, toast.expires_unseen) = (time, true);
        }
    }

    fn is_passing(&self, toast: &Toast<A>) -> bool {
        let is_read = self.is_front && self.is_pointed_at;
        toast.leaving || !is_read && (self.is_front || toast.expires_unseen)
    }

    pub fn shows(&self, id: u64) -> bool {
        self.all
            .iter()
            .any(|toast| toast.id == id && !toast.leaving)
    }

    pub fn pass(&mut self, time: Duration, leaving: Duration) -> bool {
        let before: Vec<_> = self.all.iter().map(|t| (t.id, t.leaving)).collect();
        let passing: Vec<_> = self.all.iter().map(|it| self.is_passing(it)).collect();
        for (toast, is_passing) in self.all.iter_mut().zip(passing) {
            if is_passing {
                toast.left = toast.left.saturating_sub(time);
            }
        }
        self.all
            .retain(|toast| !(toast.leaving && toast.left.is_zero()));
        for toast in &mut self.all {
            if !toast.leaving && toast.left.is_zero() {
                (toast.leaving, toast.left) = (true, leaving);
            }
        }
        self.all
            .retain(|toast| !(toast.leaving && toast.left.is_zero()));
        let after = self.all.iter().map(|t| (t.id, t.leaving));
        !before.into_iter().eq(after)
    }

    pub fn next_expiry(&self) -> Option<Duration> {
        self.all
            .iter()
            .filter(|toast| self.is_passing(toast))
            .map(|toast| toast.left)
            .min()
    }

    pub fn close(&mut self, id: u64, leaving: Duration) -> bool {
        self.is_pointed_at = false;
        if leaving.is_zero() {
            let before = self.all.len();
            self.all.retain(|toast| toast.id != id);
            return self.all.len() != before;
        }
        let mut changed = false;
        for toast in self.all.iter_mut().filter(|toast| toast.id == id) {
            if !toast.leaving {
                changed = true;
            }
            (toast.leaving, toast.left) = (true, leaving);
        }
        changed
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.all.is_empty();
        self.all.clear();
        self.is_pointed_at = false;
        had
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn toasts(all: &[(Kind, &'static str)]) -> Toasts {
        let mut toasts = Toasts {
            is_front: true,
            ..Toasts::default()
        };
        for (kind, words) in all {
            toasts.add(*kind, Words::of(words), None);
        }
        toasts
    }

    fn says(toasts: &Toasts) -> Vec<&str> {
        toasts
            .all()
            .iter()
            .map(|toast| toast.words.what.as_str())
            .collect()
    }

    #[test]
    fn what_takes_longer_to_read_stays_longer_and_a_failure_longest() {
        let long = Words::of("studio is offline. Your message is still here, so try again later.");
        let short = Kind::Done.time_to_read(&Words::of("Copied the link"));
        assert_eq!(short, 3 * SECOND);
        assert!(Kind::Done.time_to_read(&long) > short);
        assert!(Kind::Failed.time_to_read(&Words::of("No")) >= 8 * SECOND);
        assert!(Kind::Failed.time_to_read(&long) > Kind::Done.time_to_read(&long));
    }

    #[test]
    fn what_happened_stands_above_why() {
        let words = Words::failed("Couldn't archive “a”", "can't reach atlas");
        assert_eq!(words.what, "Couldn't archive “a”");
        assert_eq!(words.more.as_deref(), Some("Can't reach atlas."));
        let words = Words::of("studio is offline. Your message stays here.");
        assert_eq!(words.what, "studio is offline");
        assert_eq!(words.more.as_deref(), Some("Your message stays here."));
        assert_eq!(Words::of("Copied the link").more, None);
    }

    #[test]
    fn it_leaves_once_there_was_time_to_read_it() {
        let mut toasts = toasts(&[(Kind::Done, "Copied the link")]);
        assert!(!toasts.pass(2 * SECOND, SECOND));
        assert!(!toasts.all()[0].leaving);
        assert!(toasts.pass(SECOND, SECOND));
        assert!(toasts.all()[0].leaving);
        assert!(toasts.pass(SECOND, SECOND));
        assert!(toasts.is_empty());
    }

    #[test]
    fn one_with_a_deadline_expires_also_while_nobody_sees_it() {
        let mut toasts = toasts(&[(Kind::Done, "Copied the link")]);
        let id = toasts.add(Kind::Done, Words::of("Moved to Launch"), None);
        toasts.expires_in(id, 8 * SECOND);
        toasts.is_pointed_at = true;
        toasts.pass(60 * SECOND, SECOND);
        (toasts.is_front, toasts.is_pointed_at) = (false, false);
        toasts.pass(7 * SECOND, SECOND);
        assert!(toasts.shows(id));
        assert_eq!(toasts.next_expiry(), Some(SECOND));
        toasts.pass(SECOND, SECOND);
        assert!(!toasts.shows(id), "it's leaving");
        toasts.pass(SECOND, SECOND);
        assert_eq!(says(&toasts), ["Copied the link"]);
    }

    #[test]
    fn zero_leaving_removes_expired_and_closed_toasts_at_once() {
        let mut toasts = toasts(&[(Kind::Done, "Copied the link")]);
        assert_eq!(toasts.next_expiry(), Some(3 * SECOND));
        assert!(!toasts.pass(2 * SECOND, Duration::ZERO));
        assert_eq!(toasts.next_expiry(), Some(SECOND));
        assert!(toasts.pass(SECOND, Duration::ZERO));
        assert!(toasts.is_empty());
        assert_eq!(toasts.next_expiry(), None);

        let id = toasts.add(Kind::Failed, Words::of("Nope"), None);
        assert!(toasts.close(id, Duration::ZERO));
        assert!(toasts.is_empty());
        assert!(!toasts.close(id, Duration::ZERO));
    }

    #[test]
    fn time_stands_still_while_nobody_sees_it_or_you_point_at_it() {
        let mut toasts = toasts(&[(Kind::Failed, "Couldn't archive “a”.")]);
        toasts.is_front = false;
        assert_eq!(toasts.next_expiry(), None);
        toasts.pass(60 * SECOND, SECOND);
        (toasts.is_front, toasts.is_pointed_at) = (true, true);
        assert_eq!(toasts.next_expiry(), None);
        toasts.pass(60 * SECOND, SECOND);
        assert!(!toasts.all()[0].leaving);
        let id = toasts.all()[0].id;
        toasts.close(id, SECOND);
        assert_eq!(toasts.next_expiry(), Some(SECOND));
        toasts.pass(SECOND, SECOND);
        assert!(toasts.is_empty());
    }

    #[test]
    fn the_same_again_isnt_said_twice_and_failures_are_the_last_to_make_room() {
        let mut toasts = toasts(&[(Kind::Failed, "a"), (Kind::Done, "b"), (Kind::Failed, "c")]);
        toasts.add(Kind::Failed, Words::of("a"), None);
        assert_eq!(says(&toasts), ["b", "c", "a"]);
        toasts.add(Kind::Failed, Words::of("d"), None);
        assert_eq!(says(&toasts), ["c", "a", "d"]);
        toasts.add(Kind::Done, Words::of("e"), None);
        assert_eq!(says(&toasts), ["a", "d", "e"]);
    }

    #[test]
    fn clear_keeps_ids_monotonic() {
        let mut toasts = toasts(&[(Kind::Failed, "first")]);
        let first = toasts.all()[0].id;
        assert!(toasts.clear());
        assert!(!toasts.clear());
        let second = toasts.add(Kind::Failed, Words::of("second"), None);
        assert!(second > first);
        assert!(!toasts.close(first, Duration::ZERO));
        assert_eq!(says(&toasts), ["second"]);
    }
}
