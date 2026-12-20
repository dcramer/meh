use super::screens;
use crate::gateway::{
    Gateway, GatewayError, Result,
    shared::{
        access::Caller,
        api::{Routes, ThreadRelay, words_for},
    },
};
use meh_link::{
    answer::{Failure, read},
    api::{
        ThreadCommand, agents, order,
        threads::{ChooseModel, PinThread, RenameThread},
    },
    place,
};
use meh_proto::id::ThreadId;
use std::time::Duration;

const CHOOSE_WAITS: Duration = Duration::from_secs(2 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(choose_model)
        .relay::<RenameThread, _>()
        .relay::<PinThread, _>()
        .passed_on(screens::follow)
}

pub async fn choose_model(gateway: Gateway, caller: Caller, asked: ChooseModel) -> Result<()> {
    let thread = asked.thread;
    let (worker, words, command) = gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let listed = index.threads.get(&thread).ok_or(GatewayError::NoThread)?;
        let (worker, profile) = (listed.worker, listed.summary.profile);
        place::takes_model(index, worker, profile, &asked.choice.model).map_err(Failure::from)?;
        let choice = agents::resolved(index, worker, profile, asked.choice);
        let command = ThreadCommand::Choose { choice }.into();
        let words = words_for(index, thread, &command);
        Result::Ok((worker, words, command))
    })?;
    let what = order::Thread {
        thread,
        command,
        parcel: None,
    }
    .into();
    let told = gateway.ask_device(&caller, worker, words, what, CHOOSE_WAITS);
    read::<ThreadCommand>(told.await?)?;
    Ok(())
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
