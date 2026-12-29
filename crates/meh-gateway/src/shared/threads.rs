use meh_link::api::Listed;
use meh_proto::{id::ThreadId, thread::Summary};

#[derive(Clone)]
pub struct Turned {
    pub thread: ThreadId,
    pub before: Option<Listed>,
    pub now: Listed,
}

impl Turned {
    pub fn was(&self) -> Option<&Summary> {
        self.before.as_ref().map(|before| &before.summary)
    }

    pub fn was_put_away(&self) -> bool {
        let was_archived = self.was().is_some_and(|was| was.archived.is_some());
        self.now.summary.archived.is_some() && !was_archived
    }
}
