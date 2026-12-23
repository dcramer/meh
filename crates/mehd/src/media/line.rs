use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum For {
    ANewMessage,
    WhoAsked,
}

#[derive(Default)]
struct Waiting {
    is_taken: bool,
    new: VecDeque<oneshot::Sender<Turn>>,
    asked: VecDeque<oneshot::Sender<Turn>>,
}

#[derive(Clone, Default)]
pub struct Line(Arc<Mutex<Waiting>>);

pub struct Turn(Line);

impl Line {
    fn all(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn turn(&self, what: For) -> Turn {
        let comes = {
            let mut all = self.all();
            if !all.is_taken {
                all.is_taken = true;
                return Turn(self.clone());
            }
            let (turn, comes) = oneshot::channel();
            match what {
                For::ANewMessage => all.new.push_back(turn),
                For::WhoAsked => all.asked.push_back(turn),
            }
            comes
        };
        comes.await.expect("whoever has the turn passes it on")
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let next = {
            let mut all = self.0.all();
            let next = all.new.pop_front().or_else(|| all.asked.pop_front());
            all.is_taken = next.is_some();
            next
        };
        if let Some(next) = next {
            let _ = next.send(Self(self.0.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn new_messages_go_first_and_whoever_left_is_passed_over() {
        let line = Line::default();
        let first = line.turn(For::WhoAsked).await;
        let (say, mut said) = mpsc::unbounded_channel();
        let waits = |name: &'static str, what| {
            let (line, say) = (line.clone(), say.clone());
            tokio::spawn(async move {
                let _turn = line.turn(what).await;
                say.send(name).unwrap();
            })
        };
        waits("old", For::WhoAsked);
        meh_testing::comes_to_rest().await;
        {
            let mut left = pin!(line.turn(For::ANewMessage));
            assert!(futures_poll(left.as_mut()).await);
        }
        waits("new", For::ANewMessage);
        meh_testing::comes_to_rest().await;
        assert!(said.try_recv().is_err());
        drop(first);
        assert_eq!(said.recv().await, Some("new"));
        assert_eq!(said.recv().await, Some("old"));
        meh_testing::comes_to_rest().await;
        assert!(!line.all().is_taken);
    }

    async fn futures_poll(mut waits: std::pin::Pin<&mut impl Future>) -> bool {
        std::future::poll_fn(|cx| std::task::Poll::Ready(waits.as_mut().poll(cx).is_pending()))
            .await
    }
}
