use super::{Result, Worker};
use meh_proto::{id::ThreadId, thread::Trail};
use std::sync::Mutex;

const KEPT: usize = 48;

#[derive(Default)]
pub struct Trails(Mutex<Vec<(ThreadId, Trail)>>);

impl Worker {
    pub fn trail(&self, thread: ThreadId) -> Result<Trail> {
        let mut kept = self.shared.trails.0.lock().unwrap();
        let known = kept.iter().position(|(its, _)| *its == thread);
        let mut trail = known.map_or_else(Trail::default, |at| kept.remove(at).1);
        self.look_up(|reads| reads.brings_up_to_date(thread, &mut trail))?;
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push((thread, trail.clone()));
        Ok(trail)
    }
}
