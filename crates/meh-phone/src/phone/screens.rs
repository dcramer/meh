use super::{Actor, Done};
use crate::screens::Which;
use meh_client::{drafts::Of, outbox::is_starting};
use meh_link::{
    api::{InTurn, Input, OnScreen, Said, ScreenRef, screen::FollowScreen, threads::UseScreen},
    client::ClientError,
};
use meh_proto::id::ThreadId;
use serde_json::json;

impl Actor {
    pub(super) fn has_open(&mut self, thread: ThreadId, open: Vec<OnScreen>) {
        let refs = open.iter().map(OnScreen::which).collect();
        self.page.has_open(thread, refs);
        self.screens.glass().has_open(thread, &open);
        self.tell(json!({"heard": "glass"}));
        self.dirty = true;
        self.screens.are(thread, open);
        self.lacks = self.what_screens_lack();
        self.tell_screens();
    }

    fn open_screens(&self) -> Option<(ThreadId, &[OnScreen])> {
        let thread = self.screens.of()?;
        Some((thread, self.screens.on(thread)?))
    }

    pub(super) fn what_screens_lack(&self) -> Vec<Option<String>> {
        let index = &self.board.index;
        let (thread, all) = self.open_screens().unzip();
        let lacks = |its: &OnScreen| index.what_a_screen_lacks(thread?, &its.by);
        all.into_iter().flatten().map(lacks).collect()
    }

    pub(super) fn tell_screens(&self) {
        #[derive(serde::Serialize)]
        struct Shown<'a> {
            #[serde(flatten)]
            its: &'a OnScreen,
            #[serde(skip_serializing_if = "Option::is_none")]
            lacks: &'a Option<String>,
        }
        let Some((thread, all)) = self.open_screens() else {
            return;
        };
        let shown = all
            .iter()
            .zip(&self.lacks)
            .map(|(its, lacks)| Shown { its, lacks });
        let open: Vec<_> = shown.collect();
        self.tell(json!({"heard": "screens", "thread": thread, "open": open}));
    }

    pub(super) fn follow_screens(&mut self) {
        let has_some = |thread: &ThreadId| {
            self.panel.overview.lists_screens_of() == Some(*thread)
                || self.screens.watched(*thread).next().is_some()
                || self.page.shows_a_screen()
        };
        let threads = &self.board.index.threads;
        let sees = self
            .page
            .thread()
            .filter(|_| self.is_looked_at())
            .filter(has_some)
            .filter(|thread| !threads.get(thread).is_some_and(is_starting));
        if sees != self.screens.of() {
            self.screens.follow(sees.zip(self.board.live()));
        }
    }

    pub(super) fn use_screen(&self, which: Which, inputs: Option<(InTurn, Vec<Input>)>) {
        let (Some((in_turn, inputs)), Some(live)) = (inputs, self.board.live()) else {
            return;
        };
        let (thread, by, id) = which.clone();
        let about = meh_screens::viewer::asks_what_is_at(&inputs);
        let sent = live.uses(UseScreen {
            thread,
            by,
            id,
            inputs,
            in_turn: Some(in_turn),
        });
        let done = self.done.clone();
        self.runtime.spawn(async move {
            let _ = done.send(Done::UsedScreen(which, in_turn, about, sent.await));
        });
    }

    pub(super) fn watch_screen(
        &mut self,
        watching: u64,
        thread: ThreadId,
        screen: ScreenRef,
        takes_video: bool,
    ) {
        let eye = self.eye.clone();
        let ScreenRef { by, id: its } = screen;
        let screen = FollowScreen {
            thread,
            by,
            id: its,
            takes_video,
            takes_agent: true,
            watch: None,
        };
        let Some(live) = self.board.live() else {
            return;
        };
        let ear = self.ear.clone();
        let redraws = move || ear(json!({"heard": "glass"}).to_string());
        self.screens
            .watch(&self.runtime, &live, watching, screen, eye, redraws);
        self.sees_panel();
    }

    pub(super) fn used_screen(
        &mut self,
        which: Which,
        in_turn: InTurn,
        about: Option<meh_screens::view::Side>,
        answer: Result<Option<Said>, ClientError>,
    ) {
        if let Err(error) = &answer {
            tracing::warn!("couldn't use a screen: {error}");
        }
        let more = self.screens.arrived(&which, in_turn, answer.is_ok());
        self.use_screen(which.clone(), more);
        match (answer, about) {
            (Ok(said), Some(at)) => {
                let unsaid = self.board.drafts().text(&Of::note(which.0));
                let said = said.map(Said::pointed);
                self.screens.glass().found(&which, at, said, unsaid);
                self.tell(json!({"heard": "glass"}));
            }
            (Ok(Some(text)), None) => {
                self.tell(json!({"heard": "copy", "text": text.words()}));
            }
            _ => {}
        }
    }
}
