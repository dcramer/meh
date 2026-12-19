use crate::gateway::{
    Result,
    shared::api::{Routes, ThreadRelay},
};
use meh_link::{
    answer::Failure,
    api::{
        ForThread, Index, Listed, ThreadCommand,
        threads::{ChooseModel, PinThread, RenameThread},
    },
    place,
};
use meh_proto::id::ThreadId;

pub fn routes() -> Routes {
    Routes::default()
        .relay::<ChooseModel>()
        .relay::<RenameThread>()
        .relay::<PinThread>()
}

impl ThreadRelay for ChooseModel {
    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn fits(&self, index: &Index, listed: &Listed) -> Result<()> {
        let (worker, profile) = (listed.worker, listed.summary.profile);
        let takes = place::takes_model(index, worker, profile, &self.choice.model);
        Ok(takes.map_err(Failure::from)?)
    }

    fn command(&self) -> ForThread {
        let choice = self.choice.clone();
        ThreadCommand::Choose { choice }.into()
    }
}

impl ThreadRelay for RenameThread {
    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn command(&self) -> ForThread {
        let title = self.title.clone();
        ThreadCommand::Rename { title }.into()
    }
}

impl ThreadRelay for PinThread {
    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn command(&self) -> ForThread {
        let pinned = self.pinned;
        ThreadCommand::Pin { pinned }.into()
    }
}
