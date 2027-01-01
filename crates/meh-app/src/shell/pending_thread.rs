use super::{At, Shell, TabFocus};
use crate::app_state::Status;
use gpui_kit::*;
use meh_client::{
    client_state::Brought,
    session_restore::{Left, Place, SessionRestore},
    tabs::{Pane, Tab},
};
use meh_desktop::prefs::Prefs;
use meh_proto::id::ThreadId;
use std::{collections::BTreeSet, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum By {
    Someone,
    Itself,
}

pub(super) struct Coming {
    thread: ThreadId,
    by: By,
    focus: TabFocus,
    finds: Option<(u64, Vec<String>)>,
    opens: Option<(Tab, bool)>,
}

impl Coming {
    pub(super) fn set_opens(&mut self, tab: Tab, expanded: bool) {
        self.opens = Some((tab, expanded));
    }
}

pub(super) fn returning_to(prefs: &Prefs) -> Option<SessionRestore> {
    let used_ms = prefs.used_ms?;
    let left = Left {
        at_ms: used_ms,
        used_ms,
        was_over: prefs.was_over,
    };
    SessionRestore::after(left, meh_client::now_ms())
}

impl Shell {
    pub(super) fn chooses(&mut self, at: At, cx: &mut Context<Self>) {
        self.returning = None;
        if let At::Thread(thread) = at {
            self.hub.update(cx, |hub, _| hub.you.chooses(thread));
        }
    }

    pub(super) fn finds_your_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let coming = self.coming.as_ref().map(|coming| coming.thread);
        let open = self.at.thread().or(coming);
        let Some(returning) = self.returning.as_mut().filter(|_| self.wanted.is_none()) else {
            return;
        };
        let hub = self.hub.read(cx);
        if hub.board.is_up_to_date() {
            returning.has_a_fresh_list();
        }
        let now = Instant::now();
        let to = SessionRestore::goes_to(&mut self.returning, &hub.board, hub.device, open, now);
        match to {
            Some(Place::Thread(thread)) => self.moves_to(At::Thread(thread), window, cx),
            Some(Place::New(target)) => self.moves_to(At::New(Some(target)), window, cx),
            None => {}
        }
    }

    pub(super) fn waits_for(
        &mut self,
        thread: ThreadId,
        by: By,
        focus: TabFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_over(window, cx);
        self.coming = Some(Coming {
            thread,
            by,
            focus,
            finds: None,
            opens: None,
        });
        self.tell_whats_open(window, cx);
        self.hub
            .update(cx, |hub, _| hub.board.asks_again_for(thread));
        self.see_if_it_came(window, cx);
        cx.notify();
    }

    pub(super) fn see_if_it_came(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.coming.as_ref().map(|coming| coming.thread) else {
            return;
        };
        let hub = self.hub.read(cx);
        let cut_off = || format!("can't reach {}", hub.gateway_name());
        let (is_gone, why) = match (hub.brought(thread), &hub.status) {
            (Brought::Here, _) => return self.it_came(window, cx),
            (Brought::NotThere, _) => (true, "it was deleted".into()),
            (Brought::Failed(error), _) => (false, hub.why(error)),
            (Brought::Coming, Status::Connecting | Status::Online) => return,
            (Brought::Coming, _) => (false, cut_off()),
        };
        let Some(coming) = self.coming.take() else {
            return;
        };
        if is_gone {
            self.back.retain(|at| *at != At::Thread(thread));
        }
        self.tell_whats_open(window, cx);
        match coming.by {
            By::Someone => self.failed("Couldn't open that thread", &why, cx),
            By::Itself => {}
        }
    }

    fn it_came(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Coming {
            thread,
            by,
            focus,
            finds,
            opens,
        }) = self.coming.take()
        else {
            return;
        };
        let focus = if finds.is_some() {
            TabFocus::Conversation
        } else {
            focus
        };
        match (by, opens) {
            (By::Someone, Some((tab, expanded))) => {
                self.go_with_tab(thread, tab, expanded, window, cx)
            }
            (By::Itself, Some((tab, expanded))) => {
                self.moves_to_with(At::Thread(thread), Some((tab, expanded)), window, cx);
            }
            (By::Someone, None) => self.go_with_focus(At::Thread(thread), focus, window, cx),
            (By::Itself, None) => {
                self.moves_to_with_focus(At::Thread(thread), None, focus, window, cx);
            }
        }
        if let Some((seq, words)) = finds {
            self.page
                .update(cx, |page, _| page.find(thread, seq, words));
        }
    }

    pub fn go_and_open(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_with_tab(thread, tab, expanded, window, cx);
    }

    pub fn go_and_find(
        &mut self,
        thread: ThreadId,
        seq: u64,
        words: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_conversation(thread, window, cx);
        if let Some(Pane::Split) = self.pane_of_thread(thread)
            && let Some(page) = self.page_in(Pane::Split)
        {
            return page.update(cx, |page, _| page.find(thread, seq, words));
        }
        match &mut self.coming {
            Some(coming) => coming.finds = Some((seq, words)),
            None => self
                .page
                .update(cx, |page, _| page.find(thread, seq, words)),
        }
    }

    pub fn tell_whats_open(&self, window: &Window, cx: &mut Context<Self>) {
        let coming = self.coming.as_ref().map(|coming| coming.thread);
        let last = self.back.iter().rev().find_map(|at| at.thread());
        let open = [
            self.at.thread(),
            self.beside.thread,
            self.tab_row_root,
            coming,
            last,
        ];
        let drawn = self.card_threads(cx);
        let open: BTreeSet<_> = open.into_iter().flatten().chain(drawn).collect();
        let window = window.window_handle().window_id();
        self.hub
            .update(cx, |hub, cx| hub.has_open(window, open, cx));
    }
}
