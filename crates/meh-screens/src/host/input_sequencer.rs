use meh_link::api::InTurn;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::watch, time::timeout};

const MOST_VIEWERS: usize = 32;
const EARLIER_COMES_WITHIN: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct InputSequencer(Mutex<VecDeque<(u64, Arc<watch::Sender<u64>>)>>);

impl InputSequencer {
    fn of(&self, InTurn { viewer, number }: InTurn) -> Arc<watch::Sender<u64>> {
        let mut all = self.0.lock().unwrap();
        let known = all.iter().position(|(its, _)| *its == viewer);
        let known = known.and_then(|at| all.remove(at));
        let (_, next) = known.unwrap_or_else(|| (viewer, Arc::new(watch::Sender::new(number))));
        all.push_back((viewer, next.clone()));
        if all.len() > MOST_VIEWERS {
            all.pop_front();
        }
        next
    }

    pub async fn once<T>(&self, turn: InTurn, does: impl FnOnce() -> T) -> Option<T> {
        let next = self.of(turn);
        let mut news = next.subscribe();
        let earlier_came = news.wait_for(|next| *next >= turn.number);
        let _ = timeout(EARLIER_COMES_WITHIN, earlier_came).await;
        let mut done = None;
        next.send_if_modified(|next| {
            let is_new = turn.number >= *next;
            if is_new {
                done = Some(does());
                *next = turn.number.saturating_add(1);
            }
            is_new
        });
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(number: u64) -> InTurn {
        InTurn { viewer: 7, number }
    }

    async fn all_in(order: &[u64]) -> Vec<u64> {
        let turns = Arc::new(InputSequencer::default());
        let done = Arc::new(Mutex::new(vec![]));
        let mut all = vec![];
        for number in order.iter().copied() {
            let (turns, done) = (turns.clone(), done.clone());
            all.push(tokio::spawn(async move {
                let does = || done.lock().unwrap().push(number);
                turns.once(turn(number), does).await;
            }));
            meh_testing::comes_to_rest().await;
        }
        for one in all {
            one.await.unwrap();
        }
        let done = done.lock().unwrap();
        done.clone()
    }

    #[tokio::test]
    async fn what_overtook_waits_for_what_came_before_it() {
        assert_eq!(all_in(&[1, 3, 4, 2]).await, [1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn what_is_sent_again_is_done_once() {
        assert_eq!(all_in(&[1, 2, 2, 1, 3]).await, [1, 2, 3]);
    }

    #[tokio::test]
    async fn what_never_comes_holds_nothing_up() {
        let turns = InputSequencer::default();
        assert_eq!(turns.once(turn(1), || "one").await, Some("one"));
        let third = turns.once(turn(3), || "three");
        assert_eq!(meh_testing::quickly(third).await, Some("three"));
        assert_eq!(turns.once(turn(2), || "two").await, None);
    }
}
