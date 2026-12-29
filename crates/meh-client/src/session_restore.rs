use crate::{
    client_state::ClientState,
    drafts::Of,
    sidebar::{is_archived, is_in_a_hidden_space},
};
use meh_link::api::{Index, LastHere};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::ThreadTarget,
};
use std::time::{Duration, Instant};

const AWAY_MS: u64 = 30 * 60 * 1000;
const WAITS: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Left {
    pub at_ms: u64,
    pub used_ms: u64,
    pub was_over: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Thread(ThreadId),
    New(ThreadTarget),
}

pub fn is_a_while_ago(at_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(at_ms) >= AWAY_MS
}

pub fn to_reopen(
    index: &Index,
    open: Option<ThreadId>,
    before: Option<ThreadId>,
) -> Option<ThreadId> {
    open.or(before.filter(|thread| !is_archived(index, *thread)))
}

fn place(index: &Index, own: DeviceId, left: Left, open: Option<ThreadId>) -> Option<Place> {
    let is_since = |last: &LastHere| last.device != own && last.at_ms > left.used_ms;
    let elsewhere = index.last_here.filter(is_since);
    let last = elsewhere.map(|last| last.thread).or(open)?;
    let listed = index.threads.get(&last)?;
    if is_in_a_hidden_space(index, listed.target) {
        return None;
    }
    let summary = &listed.summary;
    if summary.archived.is_none() {
        return (open != Some(last)).then_some(Place::Thread(last));
    }
    let was_over = match elsewhere {
        Some(last) => summary.archived_at_ms.is_none_or(|at| at < last.at_ms),
        None => left.was_over,
    };
    let target = listed.target;
    let is_there = target.space().is_none() && index.state.has_target(target);
    (!was_over && is_there).then_some(Place::New(target))
}

pub struct SessionRestore {
    left: Left,
    is_fresh: bool,
    since: Option<Instant>,
}

impl SessionRestore {
    pub fn after(left: Left, now_ms: u64) -> Option<Self> {
        is_a_while_ago(left.at_ms, now_ms).then_some(Self {
            left,
            is_fresh: false,
            since: None,
        })
    }

    pub fn has_a_fresh_list(&mut self) {
        self.is_fresh = true;
    }

    pub fn goes_to(
        this: &mut Option<Self>,
        board: &ClientState,
        own: DeviceId,
        open: Option<ThreadId>,
        now: Instant,
    ) -> Option<Place> {
        let returning = this.as_mut()?;
        let since = *returning.since.get_or_insert(now);
        let writes = open.map_or(Of::New, Of::Thread);
        let drafts = board.drafts();
        let has_draft = !drafts.text(&writes).is_empty() || !drafts.attached(&writes).is_empty();
        let stays = has_draft || now.duration_since(since) >= WAITS;
        if !stays && !returning.is_fresh {
            return None;
        }
        let left = this.take()?.left;
        place(&board.index, own, left, open).filter(|_| !stays)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{client_state::Stores, sidebar::tests::Bench};
    use meh_proto::{event::Archived, thread::Summary};

    const MINUTE: u64 = 60 * 1000;
    const NOW: u64 = 1_000 * MINUTE;
    const LEFT: Left = Left {
        at_ms: NOW - 40 * MINUTE,
        used_ms: NOW - 60 * MINUTE,
        was_over: false,
    };

    fn ago(minutes: u64) -> u64 {
        NOW - minutes * MINUTE
    }

    #[test]
    fn you_go_to_what_you_used_on_another_device_since() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the login", |_| {});
        let [own, other] = [7, 8].map(DeviceId::made_at);
        let went = |bench: &Bench| place(&bench.index, own, LEFT, None);
        assert_eq!(went(&bench), None, "nobody said");
        let mut last = LastHere {
            thread,
            device: other,
            at_ms: ago(50),
        };
        bench.index.last_here = Some(last);
        assert_eq!(went(&bench), Some(Place::Thread(thread)));
        assert_eq!(place(&bench.index, own, LEFT, Some(thread)), None);
        last.at_ms = ago(70);
        bench.index.last_here = Some(last);
        assert_eq!(went(&bench), None, "you used this one since");
        (last.at_ms, last.device) = (ago(50), own);
        bench.index.last_here = Some(last);
        assert_eq!(went(&bench), None, "it was here");
        last.device = other;
        bench.index.last_here = Some(last);
        bench.index.threads.clear();
        assert_eq!(went(&bench), None, "it's gone");
    }

    #[test]
    fn you_dont_go_to_a_space_while_spaces_are_off() {
        let mut bench = Bench::new();
        let (_, thread) = bench.space("Home");
        let [own, other] = [7, 8].map(DeviceId::made_at);
        bench.index.last_here = Some(LastHere {
            thread,
            device: other,
            at_ms: ago(50),
        });
        assert_eq!(place(&bench.index, own, LEFT, None), None);
        bench.index.state.advanced.spaces = true;
        let goes = place(&bench.index, own, LEFT, None);
        assert_eq!(goes, Some(Place::Thread(thread)));
    }

    #[test]
    fn a_thread_that_was_archived_since_makes_way_for_a_new_one() {
        let own = DeviceId::made_at(7);
        for why in [Archived::Merged, Archived::ByHand, Archived::WithParent] {
            let mut bench = Bench::new();
            let open = bench.thread("Fix the login", |s| s.last_active_ms = ago(20));
            let goes = |bench: &Bench, left| place(&bench.index, own, left, Some(open));
            assert_eq!(goes(&bench, LEFT), None, "it's open");
            let listed = bench.index.threads.get_mut(&open).unwrap();
            listed.summary.archived = Some(why);
            let new = Place::New(listed.target);
            assert_eq!(goes(&bench, LEFT), Some(new), "{why:?}");
            let was_over = Left {
                was_over: true,
                ..LEFT
            };
            assert_eq!(goes(&bench, was_over), None, "you went there to read it");
            bench.index.state.projects.clear();
            assert_eq!(goes(&bench, LEFT), None, "its project is gone");
        }
    }

    #[test]
    fn a_chat_that_was_archived_since_makes_way_for_a_new_chat() {
        let mut bench = Bench::new();
        let room = bench.chats_in(None);
        let open = bench.chat(room, "Plan the trip");
        let listed = bench.index.threads.get_mut(&open).unwrap();
        listed.summary.archived = Some(Archived::ByHand);
        let goes = place(&bench.index, DeviceId::made_at(7), LEFT, Some(open));
        assert_eq!(goes, Some(Place::New(room.into())));
    }

    #[test]
    fn only_the_last_thread_you_used_on_any_device_counts() {
        let mut bench = Bench::new();
        let over = |at| {
            move |s: &mut Summary| {
                (s.archived, s.archived_at_ms) = (Some(Archived::Merged), Some(ago(at)));
            }
        };
        let here = bench.thread("Fix the login", over(30));
        let open = bench.thread("Add a filter", |_| {});
        let [merged, read] = [10, 25].map(|at| bench.thread("Write the docs", over(at)));
        let new = Place::New(bench.index.threads[&merged].target);
        let mut goes = |last, from| {
            bench.index.last_here = Some(LastHere {
                thread: last,
                device: DeviceId::made_at(8),
                at_ms: ago(20),
            });
            place(&bench.index, DeviceId::made_at(7), LEFT, Some(from))
        };
        assert_eq!(goes(open, here), Some(Place::Thread(open)));
        assert_eq!(goes(merged, open), Some(new), "it was archived since");
        assert_eq!(goes(merged, merged), Some(new));
        assert_eq!(goes(read, open), None, "you read an archived one there");
        assert_eq!(goes(read, here), None, "you were elsewhere since");
    }

    #[test]
    fn only_an_archived_thread_you_were_on_opens_again() {
        let mut bench = Bench::new();
        let open = bench.thread("Fix the login", |_| {});
        let over = bench.thread("Add a filter", |s| s.archived = Some(Archived::ByHand));
        let reopens = |now, before| to_reopen(&bench.index, now, before);
        assert_eq!(reopens(None, Some(open)), Some(open), "from the settings");
        assert_eq!(reopens(None, Some(over)), None, "you left it");
        assert_eq!(reopens(Some(over), Some(open)), Some(over));
    }

    #[test]
    fn an_app_moves_once_and_only_right_after_a_long_while() {
        let left = |minutes| Left {
            at_ms: ago(minutes),
            used_ms: 1,
            was_over: false,
        };
        assert!(SessionRestore::after(left(29), NOW).is_none());
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the login", |_| {});
        let [own, other] = [7, 8].map(DeviceId::made_at);
        bench.index.last_here = Some(LastHere {
            thread,
            device: other,
            at_ms: NOW,
        });
        let (mut board, _happened) = ClientState::new(Stores::memory());
        let index = bench.index.clone();
        board.index.beneath(|its| *its = index);
        let start = Instant::now();
        let goes = |returning: &mut Option<SessionRestore>, open, after| {
            SessionRestore::goes_to(returning, &board, own, open, start + after)
        };
        let returns = || SessionRestore::after(left(30), NOW);

        let mut slow = returns();
        assert_eq!(goes(&mut slow, None, Duration::ZERO), None, "an old list");
        slow.as_mut().unwrap().has_a_fresh_list();
        assert_eq!(goes(&mut slow, None, WAITS), None, "too late");
        assert!(slow.is_none());

        let mut quick = returns();
        assert_eq!(goes(&mut quick, None, Duration::ZERO), None);
        quick.as_mut().unwrap().has_a_fresh_list();
        let soon = Duration::from_millis(900);
        assert_eq!(goes(&mut quick, None, soon), Some(Place::Thread(thread)));
        assert_eq!(goes(&mut quick, None, soon), None, "once");

        let mut there = returns();
        there.as_mut().unwrap().has_a_fresh_list();
        assert_eq!(goes(&mut there, Some(thread), soon), None, "it's open");
        assert!(there.is_none());
    }
}
