use std::{fmt::Debug, panic::Location, time::Duration};
use tokio::time::{Instant, sleep, timeout};

const IS_STUCK: Duration = Duration::from_secs(60);
const LEAST_BETWEEN_LOOKS: Duration = Duration::from_millis(10);

#[track_caller]
pub fn soon<T>(what: impl Future<Output = T>) -> impl Future<Output = T> {
    let asked_at = Location::caller();
    async move {
        let ended = timeout(IS_STUCK, what).await;
        ended.unwrap_or_else(|_| panic!("what {asked_at} waits for never came"))
    }
}

#[track_caller]
pub fn until<T: Debug>(
    mut look: impl AsyncFnMut() -> T,
    mut is_wanted: impl FnMut(&T) -> bool,
) -> impl Future<Output = T> {
    let asked_at = Location::caller();
    async move {
        let mut last = None;
        let looks = async {
            loop {
                let began = Instant::now();
                let seen = look().await;
                let as_long_as_it_took = began.elapsed();
                if is_wanted(&seen) {
                    return seen;
                }
                last = Some(seen);
                sleep(as_long_as_it_took.max(LEAST_BETWEEN_LOOKS)).await;
            }
        };
        let found = timeout(IS_STUCK, looks).await;
        found.unwrap_or_else(|_| panic!("what {asked_at} waits for never came. Last: {last:#?}"))
    }
}

#[track_caller]
pub fn hears<T: Debug>(
    so_far: &mut T,
    mut next: impl AsyncFnMut(&mut T),
    mut is_wanted: impl FnMut(&T) -> bool,
) -> impl Future<Output = ()> {
    let asked_at = Location::caller();
    async move {
        while !is_wanted(so_far) {
            if timeout(IS_STUCK, next(so_far)).await.is_err() {
                panic!("what {asked_at} waits for never came. So far: {so_far:#?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use tokio::{runtime::Builder, sync::mpsc::unbounded_channel};

    fn why(waits: impl Future<Output = ()>) -> String {
        let mut clock = Builder::new_current_thread();
        let clock = clock.enable_time().start_paused(true).build().unwrap();
        let failed = catch_unwind(AssertUnwindSafe(|| clock.block_on(waits)));
        *failed.unwrap_err().downcast::<String>().unwrap()
    }

    #[test]
    fn a_wait_that_fails_says_where_it_is_and_what_it_last_saw() {
        let mut looks = 0;
        let count = async || {
            looks += 1;
            looks.min(7)
        };
        let said = why(async { assert_eq!(until(count, |looks| *looks == 8).await, 8) });
        assert!(said.contains("lib.rs:"), "{said}");
        assert!(said.ends_with("Last: Some(\n    7,\n)"), "{said}");

        let (say, mut told) = unbounded_channel();
        say.send("one").unwrap();
        let next = async |heard: &mut Vec<_>| heard.extend(told.recv().await);
        let mut heard = vec![];
        let said = why(hears(&mut heard, next, |heard| heard.len() == 2));
        assert!(said.contains("lib.rs:"), "{said}");
        assert!(said.ends_with("So far: [\n    \"one\",\n]"), "{said}");
    }

    #[tokio::test(start_paused = true)]
    async fn news_that_keeps_coming_is_waited_for() {
        let next = async |minutes: &mut u32| {
            sleep(IS_STUCK - LEAST_BETWEEN_LOOKS).await;
            *minutes += 1;
        };
        hears(&mut 0, next, |minutes| *minutes == 10).await;
    }
}
