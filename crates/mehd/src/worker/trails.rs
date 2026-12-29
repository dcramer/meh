use super::{Result, Worker};
use meh_proto::{id::ThreadId, thread::ActivityLog};
use std::sync::Mutex;

const KEPT: usize = 48;

#[derive(Default)]
pub struct Trails(Mutex<Vec<(ThreadId, ActivityLog)>>);

impl Worker {
    pub fn trail(&self, thread: ThreadId) -> Result<ActivityLog> {
        let mut kept = self.shared.trails.0.lock().unwrap();
        let known = kept.iter().position(|(its, _)| *its == thread);
        let mut trail = known.map_or_else(ActivityLog::default, |at| kept.remove(at).1);
        self.look_up(|reads| reads.advance_trail(thread, &mut trail))?;
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push((thread, trail.clone()));
        Ok(trail)
    }
}
