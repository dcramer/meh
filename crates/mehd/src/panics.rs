use std::{future::poll_fn, task::Poll, time::Duration};
use tokio::{
    task::JoinHandle,
    time::{Instant, interval, sleep},
};

const MOST: usize = 3;
const WITHIN: Duration = Duration::from_secs(10 * 60);
const LOOK: Duration = Duration::from_secs(5);
const SHORTEST: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(30 * 60);

pub async fn panicked<T>(task: JoinHandle<T>) -> bool {
    task.await.is_err_and(|error| error.is_panic())
}

#[derive(Default)]
pub struct Panics(Vec<Instant>);

impl Panics {
    pub fn can_go_on(&mut self) -> bool {
        self.0.retain(|at| at.elapsed() < WITHIN);
        self.0.push(Instant::now());
        self.0.len() <= MOST
    }
}

pub fn keep<F>(what: &'static str, start: impl Fn() -> F + Send + 'static)
where
    F: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut wait = Duration::ZERO;
        loop {
            let started = Instant::now();
            if !panicked(tokio::spawn(start())).await {
                return;
            }
            if started.elapsed() >= WITHIN {
                wait = Duration::ZERO;
            }
            tracing::warn!("{what} crashed, and starts again in {} s", wait.as_secs());
            sleep(wait).await;
            wait = (wait * 4).clamp(SHORTEST, LONGEST);
        }
    });
}

pub async fn until(is_so: impl Fn() -> bool) {
    let mut look = interval(LOOK);
    poll_fn(|cx| {
        while look.poll_tick(cx).is_ready() {}
        if is_so() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn keep_counting(panics: usize) -> Arc<AtomicUsize> {
        let starts = Arc::<AtomicUsize>::default();
        let counted = starts.clone();
        keep("counting", move || {
            let nth = counted.fetch_add(1, Ordering::Relaxed);
            async move {
                assert!(nth >= panics, "on purpose");
                std::future::pending().await
            }
        });
        starts
    }

    #[tokio::test(start_paused = true)]
    async fn a_loop_that_panics_once_starts_again_at_once() {
        let starts = keep_counting(1);
        sleep(Duration::from_millis(1)).await;
        assert_eq!(starts.load(Ordering::Relaxed), 2);
        sleep(WITHIN).await;
        assert_eq!(starts.load(Ordering::Relaxed), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_loop_that_keeps_panicking_is_tried_less_and_less() {
        let starts = keep_counting(usize::MAX);
        sleep(Duration::from_secs(60 * 60)).await;
        let in_the_first_hour = starts.load(Ordering::Relaxed);
        assert!((5..10).contains(&in_the_first_hour), "{in_the_first_hour}");
        sleep(Duration::from_secs(60 * 60)).await;
        assert_eq!(starts.load(Ordering::Relaxed), in_the_first_hour + 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_loop_that_ends_isnt_started_again() {
        let starts = Arc::<AtomicUsize>::default();
        let counted = starts.clone();
        keep("counting", move || {
            counted.fetch_add(1, Ordering::Relaxed);
            async {}
        });
        sleep(WITHIN).await;
        assert_eq!(starts.load(Ordering::Relaxed), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn what_broke_is_noticed_by_itself_and_before_anything_else_runs() {
        let is_broken = std::cell::Cell::new(false);
        let breaks = async {
            sleep(LOOK / 2).await;
            is_broken.set(true);
            std::future::pending::<()>().await;
        };
        tokio::select! {
            biased;
            () = until(|| is_broken.get()) => {}
            () = breaks => unreachable!(),
            () = sleep(LOOK * 2) => panic!("it wasn't noticed"),
        }

        tokio::select! {
            biased;
            () = until(|| is_broken.get()) => {}
            () = async { panic!("it ran first") } => {}
        }
    }

    #[tokio::test(start_paused = true)]
    async fn panics_from_long_ago_dont_count() {
        let mut panics = Panics::default();
        for _ in 0..MOST * 3 {
            assert!(panics.can_go_on());
            sleep(WITHIN / 2).await;
        }
    }
}
