use std::{sync::mpsc, time::Duration};

const ANSWERS_WITHIN: Duration = Duration::from_secs(2);

pub fn soon<T: Send + 'static>(ask: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || tell.send(ask()));
    told.recv_timeout(ANSWERS_WITHIN).ok()
}
