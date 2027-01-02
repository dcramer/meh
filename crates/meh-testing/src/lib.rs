mod blocking_pool;
mod event_server;
mod fixtures;
mod generated_file;
mod git_server;
pub mod media;
mod proptest_config;
mod requirements;
mod signer;
mod stub_bin;
mod temp_dir;
mod timeline;
mod webhook_relay;

pub use blocking_pool::{BlockingPool, with_stalled_blocking_pool};
pub use event_server::{
    EventServer, EventServerState, PollFailure, ReceivedPoll, ReceivedSubscribe, polled_event,
    webhook_event,
};
pub use fixtures::{PatchSummary, created_event, thread_summary};
pub use generated_file::generated_file_is_current;
pub use git_server::{Committed, GitQuery, GitReply, GitServer};
pub use proptest_config::proptest_config;
pub use requirements::{Requirement, require};
pub use signer::Signer;
use std::{
    fmt::Debug,
    panic::Location,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};
#[cfg(unix)]
pub use stub_bin::write_stub_script;
pub use stub_bin::{run_command, sleep_script};
pub use temp_dir::{Scoped, TestDir};
pub use timeline::{Timeline, comes_to_rest, lives_through, quickly};
use tokio::time::{Instant, advance, pause, resume, sleep, timeout};
pub use webhook_relay::{
    ReceivedConnect, RelayFailure, WebhookAnswer, WebhookRelay, webhook_address,
};

const IS_STUCK: Duration = Duration::from_secs(60);
const LEAST_BETWEEN_LOOKS: Duration = Duration::from_millis(10);

#[track_caller]
pub fn soon<T>(what: impl Future<Output = T>) -> impl Future<Output = T> {
    soon_or_say(what, || "nothing more is known")
}

#[track_caller]
pub fn soon_or_say<T, S: Debug>(
    what: impl Future<Output = T>,
    state: impl FnOnce() -> S,
) -> impl Future<Output = T> {
    let asked_at = Location::caller();
    async move {
        let ended = timeout(IS_STUCK, what).await;
        ended.unwrap_or_else(|_| panic!("what {asked_at} waits for never came: {:#?}", state()))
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
pub fn blocks_until<T: Debug>(
    mut look: impl FnMut() -> T,
    mut is_wanted: impl FnMut(&T) -> bool,
) -> T {
    let began = Instant::now();
    loop {
        let seen = look();
        if is_wanted(&seen) {
            return seen;
        }
        let asked_at = Location::caller();
        assert!(
            began.elapsed() < IS_STUCK,
            "what {asked_at} waits for never came. Last: {seen:#?}"
        );
        std::thread::sleep(LEAST_BETWEEN_LOOKS);
    }
}

#[track_caller]
pub fn next_from<T>(told: &Receiver<T>) -> T {
    let asked_at = Location::caller();
    told.recv_timeout(IS_STUCK).unwrap_or_else(|why| {
        let why = match why {
            RecvTimeoutError::Timeout => "never came",
            RecvTimeoutError::Disconnected => "ended before it came",
        };
        panic!("what {asked_at} waits for {why}")
    })
}

#[track_caller]
pub fn hears<T: Debug>(
    so_far: &mut T,
    mut next: impl AsyncFnMut(&mut T) -> Option<()>,
    mut is_wanted: impl FnMut(&T) -> bool,
) -> impl Future<Output = ()> {
    let asked_at = Location::caller();
    async move {
        let why = timeout(IS_STUCK, async {
            while !is_wanted(so_far) {
                if next(so_far).await.is_none() {
                    return "ended before it came";
                }
            }
            ""
        });
        let why = why.await.unwrap_or("never came");
        assert!(
            why.is_empty(),
            "what {asked_at} waits for {why}. So far: {so_far:#?}"
        );
    }
}

pub async fn passes(time: Duration) {
    pause();
    advance(time).await;
    resume();
}

pub async fn pretend_it_takes(time: Duration) {
    sleep(time).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use tokio::{
        runtime::{Builder, Runtime},
        sync::mpsc::unbounded_channel,
    };

    pub(crate) fn why(runtime: &Runtime, waits: impl Future<Output = ()>) -> String {
        let failed = catch_unwind(AssertUnwindSafe(|| runtime.block_on(waits)));
        *failed.unwrap_err().downcast::<String>().unwrap()
    }

    fn at_once() -> Runtime {
        let mut runtime = Builder::new_current_thread();
        runtime.enable_time().start_paused(true).build().unwrap()
    }

    #[test]
    fn a_wait_that_fails_says_where_it_is_and_what_it_last_saw() {
        let mut looks = 0;
        let count = async || {
            looks += 1;
            looks.min(7)
        };
        let said = why(&at_once(), async {
            assert_eq!(until(count, |looks| *looks == 8).await, 8)
        });
        assert!(said.contains("lib.rs:"), "{said}");
        assert!(said.ends_with("Last: Some(\n    7,\n)"), "{said}");

        let (say, mut told) = unbounded_channel();
        say.send("one").unwrap();
        let mut heard = vec![];
        let mut next = async |heard: &mut Vec<_>| told.recv().await.map(|word| heard.push(word));
        let said = why(
            &at_once(),
            hears(&mut heard, &mut next, |heard| heard.len() == 2),
        );
        assert!(said.contains("lib.rs:"), "{said}");
        assert!(
            said.ends_with("never came. So far: [\n    \"one\",\n]"),
            "{said}"
        );

        drop(say);
        let said = why(
            &at_once(),
            hears(&mut heard, next, |heard| heard.len() == 2),
        );
        assert!(said.contains("ended before it came. So far: ["), "{said}");
    }

    #[test]
    fn what_another_thread_says_is_waited_for_until_it_cant_come() {
        let (say, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || say.send("one").unwrap());
        assert_eq!(next_from(&told), "one");
        let said = why(&at_once(), async {
            next_from(&told);
        });
        assert!(said.contains("lib.rs:"), "{said}");
        assert!(said.ends_with("ended before it came"), "{said}");
    }

    #[test]
    fn what_goes_to_disk_in_the_background_waits_while_it_stalls() {
        with_stalled_blocking_pool(async |disk| {
            let here = std::env::current_dir().unwrap();
            disk.stalls();
            let looks = tokio::spawn(tokio::fs::metadata(here));
            pretend_it_takes(LEAST_BETWEEN_LOOKS).await;
            assert!(!looks.is_finished());
            disk.goes_on();
            assert!(looks.await.unwrap().unwrap().is_dir());
        });
    }

    #[test]
    fn news_that_never_says_it_doesnt_keep_a_wait_going() {
        let next = async |ticks: &mut u32| {
            pretend_it_takes(IS_STUCK / 3 + LEAST_BETWEEN_LOOKS).await;
            *ticks += 1;
            Some(())
        };
        let said = why(&at_once(), async { hears(&mut 0, next, |_| false).await });
        assert!(said.ends_with("never came. So far: 2"), "{said}");
    }
}
