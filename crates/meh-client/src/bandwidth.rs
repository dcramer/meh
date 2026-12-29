use meh_proto::{id::ThreadId, media::BandwidthEstimate};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

const MIN_SAMPLE_BYTES: u64 = 64 * 1024;
const MAX_THREADS: usize = 32;

#[derive(Default)]
struct State {
    by_thread: HashMap<ThreadId, BandwidthEstimate>,
    order: VecDeque<ThreadId>,
}

#[derive(Clone, Default)]
pub struct LinkBandwidth(Arc<Mutex<State>>);

impl LinkBandwidth {
    pub fn record(&self, thread: ThreadId, bytes: u64, elapsed: Duration) {
        if bytes < MIN_SAMPLE_BYTES {
            return;
        }
        let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.order.retain(|id| *id != thread);
        state.order.push_back(thread);
        state
            .by_thread
            .entry(thread)
            .or_default()
            .record(bytes, elapsed_ms);
        while state.by_thread.len() > MAX_THREADS {
            if let Some(oldest) = state.order.pop_front() {
                state.by_thread.remove(&oldest);
            }
        }
    }

    pub fn estimated_bps(&self, thread: ThreadId) -> Option<u64> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_thread
            .get(&thread)
            .and_then(BandwidthEstimate::bps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolates_threads_and_ignores_small_transfers() {
        let bw = LinkBandwidth::default();
        let local = ThreadId::made_at(1);
        let remote = ThreadId::made_at(2);

        bw.record(local, 8 * 1024, Duration::from_millis(50));
        assert_eq!(bw.estimated_bps(local), None);

        bw.record(local, 500_000, Duration::from_millis(500));
        assert_eq!(bw.estimated_bps(local), Some(8_000_000));
        assert_eq!(bw.estimated_bps(remote), None);

        bw.record(remote, 100_000, Duration::from_millis(1000));
        assert_eq!(bw.estimated_bps(remote), Some(800_000));
        assert_eq!(bw.estimated_bps(local), Some(8_000_000));
    }
}
