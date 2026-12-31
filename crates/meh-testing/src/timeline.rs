use crate::IS_STUCK;
use std::{fmt::Debug, panic::Location, pin::pin, sync::Arc, thread::JoinHandle, time::Duration};
use tokio::{
    runtime::{Builder, Handle, Runtime},
    sync::oneshot,
    task::yield_now,
    time::{Instant, pause, resume, sleep},
};

const STEP: Duration = Duration::from_millis(100);
const TURNS_FOR_WHATS_READY: u32 = 32;
const FOR_OTHER_THREADS: Duration = Duration::from_millis(1);

async fn whats_ready_is_done() {
    for _ in 0..TURNS_FOR_WHATS_READY {
        yield_now().await;
    }
    sleep(FOR_OTHER_THREADS).await;
}

async fn a_step_passes_once_nothing_blocks() {
    pause();
    sleep(STEP).await;
    resume();
}

pub async fn comes_to_rest() {
    whats_ready_is_done().await;
    a_step_passes_once_nothing_blocks().await;
}

pub async fn comes_to_rest_while_paused() {
    sleep(FOR_OTHER_THREADS).await;
}

pub async fn lives_through(time: Duration) {
    let over = Instant::now() + time;
    while Instant::now() < over {
        comes_to_rest().await;
    }
}

#[track_caller]
pub fn quickly<T>(what: impl Future<Output = T>) -> impl Future<Output = T> {
    quickly_within(IS_STUCK, what)
}

#[track_caller]
fn quickly_within<T>(limit: Duration, what: impl Future<Output = T>) -> impl Future<Output = T> {
    let asked_at = Location::caller();
    async move {
        let mut what = pin!(what);
        let began = std::time::Instant::now();
        while began.elapsed() < limit {
            tokio::select! {
                biased;
                done = &mut what => return done,
                () = whats_ready_is_done() => {}
            }
            a_step_passes_once_nothing_blocks().await;
        }
        panic!("what {asked_at} waits for never came")
    }
}

pub struct Timeline {
    runtime: Arc<Runtime>,
    ends: Option<oneshot::Sender<()>>,
    turns: Option<JoinHandle<()>>,
    began: (Instant, std::time::Instant),
}

impl Default for Timeline {
    fn default() -> Self {
        let runtime = Builder::new_current_thread().enable_all().build();
        let runtime = Arc::new(runtime.unwrap());
        let began = {
            let _its = runtime.enter();
            (Instant::now(), std::time::Instant::now())
        };
        let (ends, ended) = oneshot::channel();
        let its = runtime.clone();
        let turns = std::thread::spawn(move || drop(its.block_on(ended)));
        Self {
            runtime,
            ends: Some(ends),
            turns: Some(turns),
            began,
        }
    }
}

impl Timeline {
    pub fn handle(&self) -> &Handle {
        self.runtime.handle()
    }

    pub fn block_on<T>(&self, what: impl Future<Output = T>) -> T {
        self.runtime.block_on(what)
    }

    pub fn passes(&self, time: Duration) {
        let passed = self.runtime.spawn(lives_through(time));
        self.block_on(passed).unwrap();
    }

    pub fn is_ahead_by(&self) -> Duration {
        let _its = self.runtime.enter();
        let (its, real) = self.began;
        its.elapsed().saturating_sub(real.elapsed())
    }

    #[track_caller]
    pub fn until<T: Debug>(
        &self,
        mut look: impl FnMut() -> T,
        mut is_wanted: impl FnMut(&T) -> bool,
    ) -> T {
        let began = std::time::Instant::now();
        loop {
            let seen = look();
            if is_wanted(&seen) {
                return seen;
            }
            assert!(
                began.elapsed() < IS_STUCK,
                "what {} waits for never came. Last: {seen:#?}",
                Location::caller()
            );
            self.passes(STEP);
        }
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        drop(self.ends.take());
        let _ = self.turns.take().map(JoinHandle::join);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pretend_it_takes, tests::why};
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::{TcpListener, TcpStream},
        task::spawn_blocking,
        time::timeout,
    };

    async fn passed_on(mut from: TcpStream, times: u8) {
        from.set_nodelay(true).unwrap();
        for _ in 0..times {
            let byte = from.read_u8().await.unwrap();
            from.write_u8(byte + 1).await.unwrap();
        }
    }

    #[tokio::test]
    async fn what_is_on_its_way_arrives_before_a_limit_is_over() {
        const TIMES: u8 = 100;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { passed_on(listener.accept().await.unwrap().0, TIMES).await });
        let there_and_back = async {
            let mut socket = TcpStream::connect(address).await.unwrap();
            socket.set_nodelay(true).unwrap();
            for byte in 0..TIMES {
                socket.write_u8(byte).await.unwrap();
                assert_eq!(socket.read_u8().await.unwrap(), byte + 1);
            }
        };
        quickly(timeout(Duration::from_secs(3), there_and_back))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_minute_passes_in_less_and_all_thats_due_happens_in_order() {
        let began = std::time::Instant::now();
        let (say, mut told) = tokio::sync::mpsc::unbounded_channel();
        for seconds in [30, 10, 20] {
            let say = say.clone();
            tokio::spawn(async move {
                pretend_it_takes(Duration::from_secs(seconds)).await;
                say.send(seconds).unwrap();
            });
        }
        lives_through(Duration::from_secs(60)).await;
        assert!(began.elapsed() < Duration::from_secs(60));
        let heard: Vec<_> = std::iter::from_fn(|| told.try_recv().ok()).collect();
        assert_eq!(heard, [10, 20, 30]);
    }

    #[tokio::test]
    #[expect(clippy::disallowed_methods, reason = "nobody reads its trace")]
    async fn no_time_passes_while_other_threads_are_at_work() {
        quickly(async {
            let works = spawn_blocking(|| std::thread::sleep(Duration::from_millis(300)));
            timeout(Duration::from_secs(1), works).await
        })
        .await
        .unwrap()
        .unwrap();
    }

    #[tokio::test]
    #[expect(clippy::disallowed_methods, reason = "nobody reads its trace")]
    async fn what_another_thread_works_on_is_done_once_it_comes_to_rest() {
        let does = tokio::spawn(async {
            for _ in 0..3 {
                let works = spawn_blocking(|| std::process::Command::new("true").status());
                works.await.unwrap().unwrap();
            }
        });
        let waits = tokio::spawn(std::future::pending::<()>());
        comes_to_rest().await;
        assert!(does.is_finished() && !waits.is_finished());
    }

    #[test]
    fn what_never_comes_says_where_it_was_waited_for() {
        let runtime = Builder::new_current_thread().enable_all().build();
        let never = quickly_within(STEP * 2, std::future::pending());
        let said = why(&runtime.unwrap(), never);
        assert!(said.contains("timeline.rs:"), "{said}");
        assert!(said.ends_with("never came"), "{said}");
    }

    #[test]
    fn a_test_that_blocks_moves_the_time_by_looking() {
        let (time, began) = (Timeline::default(), std::time::Instant::now());
        let takes_long = pretend_it_takes(Duration::from_secs(30));
        let done = time.handle().spawn(takes_long);
        time.until(|| done.is_finished(), |is_done| *is_done);
        let passed = time.is_ahead_by() + began.elapsed();
        assert!(passed >= Duration::from_secs(30), "{passed:?}");
        assert!(began.elapsed() < Duration::from_secs(30));
    }
}
