use super::{following::follow_thread, reading, screens, terminals::follow_terminal};
use crate::gateway::{
    Gateway, Result,
    shared::{
        access::Caller,
        api::{Routes, ThreadRelay, tells_again_if_cut_off, where_it_runs},
    },
};
use meh_link::{
    answer::Failure,
    api::{
        ThreadCommand, agents, order,
        terminals::{CloseTerminal, FollowTerminal, ResizeTerminal, TypeInTerminal},
        threads::{
            ActOnSuggestion, AnswerQuestion, ArchiveAndDrop, ArchiveThread, CallInlineApp,
            CancelWait, ChooseModel, DontResume, DropFolder, FetchFromPort, FollowThread, GetBlob,
            KeepNote, KeepThread, LetTrialRun, ListPanels, ListScreens, ListUnsaved, LookInFolder,
            MoveMessage, PinThread, RenameThread, SayTried, StopTask, StopThread, StopTrial,
            UseScreen, WatchFolder,
        },
    },
    place,
};
use std::time::Duration;

const CHOOSES_WITHIN: Duration = Duration::from_secs(2 * 60);
const FOR_SOMETHING_NEW: Duration = Duration::from_secs(40);
const FOR_LONG_WORK: Duration = Duration::from_secs(15 * 60);

macro_rules! relays {
    ($($request:ident $(waits $waits:ident)?),* $(,)?) => {
        $(impl ThreadRelay for $request {
            $(const WAITS: Duration = $waits;)?
        })*

        fn relays() -> Routes {
            Routes::default()$(.relay::<$request, _>())*
        }

        #[cfg(test)]
        fn waits() -> Vec<(&'static str, Duration)> {
            vec![$((
                <$request as meh_link::api::Endpoint>::NAME,
                <$request as ThreadRelay>::WAITS,
            )),*]
        }
    };
}

relays![
    ActOnSuggestion,
    AnswerQuestion,
    ArchiveAndDrop waits FOR_LONG_WORK,
    ArchiveThread waits FOR_LONG_WORK,
    CallInlineApp waits FOR_LONG_WORK,
    CancelWait,
    DontResume,
    DropFolder,
    FetchFromPort,
    KeepNote,
    KeepThread,
    LetTrialRun,
    ListPanels,
    ListScreens waits FOR_SOMETHING_NEW,
    ListUnsaved,
    LookInFolder,
    MoveMessage,
    PinThread,
    RenameThread,
    SayTried,
    StopTask,
    StopThread,
    StopTrial,
    UseScreen,
    WatchFolder waits FOR_SOMETHING_NEW,
];

pub async fn choose_model(gateway: Gateway, caller: Caller, asked: ChooseModel) -> Result<()> {
    let ChooseModel { thread, choice } = asked;
    let (device, choice) = gateway.with(|core| {
        let view = core.view();
        let index = view.index();
        let device = where_it_runs(&view, thread)?;
        let profile = index.threads[&thread].summary.profile;
        place::takes_model(index, device, profile, &choice.model).map_err(Failure::from)?;
        Result::Ok((device, agents::resolved(index, device, profile, choice)))
    })?;
    let command = ThreadCommand::Choose { choice };
    let what = order::Thread::new(thread, command).into();
    let told = tells_again_if_cut_off(&gateway, &caller, device, what, CHOOSES_WITHIN);
    told.await.map(drop)
}

pub fn routes() -> Routes {
    relays()
        .on(choose_model)
        .on(reading::list_threads)
        .on(reading::get_thread)
        .on(reading::search_titles)
        .on(reading::list_turns)
        .on(reading::read_turn)
        .on(reading::read_trail)
        .on(reading::list_events)
        .file::<GetBlob, _, _>(reading::get_blob)
        .live::<FollowThread, _, _, _>(follow_thread)
        .live::<FollowTerminal, _, _, _>(follow_terminal)
        .passed_on(screens::follow)
        .relay::<TypeInTerminal, _>()
        .relay::<ResizeTerminal, _>()
        .relay::<CloseTerminal, _>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_that_waits_for_news_isnt_told_as_slow() {
        for (name, waits) in waits() {
            let is_for_news = waits == FOR_SOMETHING_NEW;
            assert_eq!(meh_telemetry::waits_for_news(name), is_for_news, "{name}");
        }
    }
}
