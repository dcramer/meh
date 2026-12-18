use meh_proto::id::ThreadId;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

#[derive(Default)]
pub struct OneEach(Mutex<HashMap<ThreadId, Weak<tokio::sync::Mutex<()>>>>);

impl OneEach {
    pub fn of(&self, thread: ThreadId) -> Arc<tokio::sync::Mutex<()>> {
        let mut all = self.0.lock().unwrap();
        all.retain(|_, one| one.strong_count() > 0);
        let known = all.get(&thread).and_then(Weak::upgrade);
        known.unwrap_or_else(|| {
            let one = Arc::default();
            all.insert(thread, Arc::downgrade(&one));
            one
        })
    }
}
