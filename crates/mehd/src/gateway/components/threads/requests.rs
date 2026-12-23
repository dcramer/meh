use super::{files, following::follow_thread, reading, screens, terminals::follow_terminal};
use crate::gateway::shared::api::{Routes, ThreadRelay};
use meh_link::api::{
    SuggestionAct,
    terminals::{CloseTerminal, FollowTerminal, ResizeTerminal, TypeInTerminal},
    threads::{
        ActOnSuggestion, CallInlineApp, FetchFromPort, FollowThread, GiveSecret, InterruptThread,
        KeepThread, LetTrialRun, ListPanels, ListScreens, LookInFolder, MoveMessage, SayTried,
        StopTask, StopThread, StopTrial, UseScreen, WatchFolder,
    },
};
use std::time::Duration;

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
    CallInlineApp waits FOR_LONG_WORK,
    FetchFromPort,
    InterruptThread,
    KeepThread,
    LetTrialRun,
    ListPanels,
    LookInFolder,
    MoveMessage,
    SayTried,
    StopTask,
    StopThread,
    StopTrial,
    UseScreen,
    WatchFolder waits FOR_SOMETHING_NEW,
];

impl ThreadRelay for ListScreens {
    const WAITS: Duration = FOR_SOMETHING_NEW;
}

impl ThreadRelay for GiveSecret {
    fn needs_its_agent(&self) -> bool {
        true
    }
}

impl ThreadRelay for ActOnSuggestion {
    fn needs_its_agent(&self) -> bool {
        self.act != SuggestionAct::Dismiss
    }
}

pub fn routes() -> Routes {
    relays()
        .relay::<ActOnSuggestion, _>()
        .relay::<GiveSecret, _>()
        .on(screens::list)
        .on(reading::list_threads)
        .on(reading::get_thread)
        .on(reading::search_titles)
        .on(reading::list_turns)
        .on(reading::read_turn)
        .on(reading::read_trail)
        .on(reading::list_things)
        .on(reading::list_events)
        .sends(files::get_blob)
        .sends(files::get_version)
        .sends(files::get_file)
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
    use meh_link::api::Endpoint as _;

    #[test]
    fn a_request_that_waits_for_news_isnt_told_as_slow() {
        let screens = (ListScreens::NAME, ListScreens::WAITS);
        for (name, waits) in waits().into_iter().chain([screens]) {
            let is_for_news = waits == FOR_SOMETHING_NEW;
            assert_eq!(meh_telemetry::waits_for_news(name), is_for_news, "{name}");
        }
    }
}
