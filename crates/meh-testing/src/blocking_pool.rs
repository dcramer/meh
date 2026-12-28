use crate::soon;
use std::sync::{Mutex, mpsc};
use tokio::{runtime::Builder, task::spawn_blocking};

pub struct BlockingPool(Mutex<Option<mpsc::Sender<()>>>);

impl BlockingPool {
    #[expect(
        clippy::disallowed_methods,
        reason = "it takes the only thread there is, and nobody reads its trace"
    )]
    pub fn stalls(&self) {
        let (goes_on, waits) = mpsc::channel::<()>();
        *self.0.lock().unwrap() = Some(goes_on);
        spawn_blocking(move || waits.recv());
    }

    pub fn goes_on(&self) {
        *self.0.lock().unwrap() = None;
    }
}

#[track_caller]
pub fn with_stalled_blocking_pool(test: impl AsyncFnOnce(&BlockingPool)) {
    let mut runtime = Builder::new_current_thread();
    let runtime = runtime.enable_all().max_blocking_threads(1).build();
    let (runtime, disk) = (runtime.unwrap(), BlockingPool(Mutex::new(None)));
    runtime.block_on(soon(test(&disk)));
}
