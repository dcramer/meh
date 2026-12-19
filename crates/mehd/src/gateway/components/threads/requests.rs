use crate::gateway::{
    Result,
    shared::api::{Routes, ThreadRelay},
};
use meh_link::{
    answer::Failure,
    api::{
        Index, Listed, ThreadCommand,
        threads::{ChooseModel, PinThread, RenameThread},
    },
    place,
};
use meh_proto::id::ThreadId;

pub fn routes() -> Routes {
    Routes::default()
        .relay::<ChooseModel, _>()
        .relay::<RenameThread, _>()
        .relay::<PinThread, _>()
}

impl ThreadRelay for ChooseModel {
    type Command = ThreadCommand;

    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn fits(&self, index: &Index, listed: &Listed) -> Result<()> {
        let (worker, profile) = (listed.worker, listed.summary.profile);
        let takes = place::takes_model(index, worker, profile, &self.choice.model);
        Ok(takes.map_err(Failure::from)?)
    }

    fn command(&self) -> ThreadCommand {
        let choice = self.choice.clone();
        ThreadCommand::Choose { choice }
    }
}

impl ThreadRelay for RenameThread {
    type Command = ThreadCommand;

    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn command(&self) -> ThreadCommand {
        let title = self.title.clone();
        ThreadCommand::Rename { title }
    }
}

impl ThreadRelay for PinThread {
    type Command = ThreadCommand;

    fn thread(&self) -> ThreadId {
        self.thread
    }

    fn command(&self) -> ThreadCommand {
        let pinned = self.pinned;
        ThreadCommand::Pin { pinned }
    }
}
