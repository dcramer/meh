use super::{files, reading, screens, terminals::follow_terminal};
use crate::shared::{
    api::{Routes, ThreadRelay},
    streams::tunnel::connect,
};
use meh_link::api::{
    SuggestionAct,
    terminals::{CloseTerminal, FollowTerminal, ResizeTerminal, TypeInTerminal},
    threads::{
        ActOnSuggestion, CallInlineApp, DrewScreen, FetchFromPort, GiveSecret, InterruptThread,
        KeepThread, LetTrialRun, ListPanels, ListScreens, LookInFolder, MoveMessage, OpenResource,
        SayTried, StopTask, StopThread, StopTrial, UseScreen, WatchFolder,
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
        fn waits() -> Vec<(String, Duration)> {
            use meh_link::api::Endpoint;
            vec![$((
                format!("{} {}", $request::METHOD, $request::PATH),
                <$request as ThreadRelay>::WAITS,
            )),*]
        }
    };
}

relays![
    CallInlineApp waits FOR_LONG_WORK,
    DrewScreen,
    FetchFromPort,
    InterruptThread,
    KeepThread,
    ListPanels,
    ListScreens waits FOR_SOMETHING_NEW,
    LookInFolder,
    MoveMessage,
    OpenResource waits FOR_LONG_WORK,
    SayTried,
    StopTask,
    StopThread,
    StopTrial,
    UseScreen,
    WatchFolder waits FOR_SOMETHING_NEW,
];

impl ThreadRelay for LetTrialRun {
    fn needs_beyond_doubt(&self) -> bool {
        true
    }
}

impl ThreadRelay for GiveSecret {
    fn needs_its_agent(&self) -> bool {
        true
    }
}

impl ThreadRelay for ActOnSuggestion {
    const WAITS: Duration = FOR_LONG_WORK;

    fn needs_its_agent(&self) -> bool {
        self.act != SuggestionAct::Dismiss
    }
}

pub fn routes() -> Routes {
    relays()
        .relay::<LetTrialRun, _>()
        .relay::<ActOnSuggestion, _>()
        .relay::<GiveSecret, _>()
        .on(reading::list_threads)
        .on(reading::get_thread)
        .on(reading::search_titles)
        .on(reading::read_turn)
        .on(reading::read_trail)
        .on(reading::list_things)
        .on(reading::find_in_thread)
        .sends(files::get_blob)
        .sends(files::get_version)
        .sends(files::get_file)
        .sends(files::get_video)
        .live::<FollowTerminal, _, _, _>(follow_terminal)
        .passed_on(screens::follow)
        .tunnel(connect)
        .relay::<TypeInTerminal, _>()
        .relay::<ResizeTerminal, _>()
        .relay::<CloseTerminal, _>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_request_that_waits_for_news_starts_no_trace() {
        for (name, waits) in waits() {
            let is_for_news = waits == FOR_SOMETHING_NEW;
            assert_eq!(meh_telemetry::is_untraced(&name), is_for_news, "{name}");
        }
    }
}
