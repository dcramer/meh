use crate::shell::{At, Shell};
use gpui_kit::*;
use meh_client::{
    answers::Answer,
    client_state::{Changed, FilledIn, Problem},
};
use meh_proto::{
    id::{MessageId, ThreadId},
    thread::ThreadTarget,
};

impl Shell {
    pub fn see_if_it_started(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let started = self.page.update(cx, |page, _| page.has_started());
        if let Some(thread) = started {
            self.side_started(thread, window, cx);
        }
    }

    pub fn say_it_wasnt_sent(
        &mut self,
        thread: ThreadId,
        Problem { what, why, .. }: &Problem,
        cx: &mut Context<Self>,
    ) {
        if self.pane_of_thread(thread).is_none() {
            self.failed(what.clone(), why, cx);
        }
    }

    fn is_mine(&self, answer: &Answer, window: &Window, cx: &App) -> bool {
        let from = self.hub.read(cx).answered_in.get(&answer.question).copied();
        let is_open = |id: &WindowId| cx.windows().iter().any(|it| it.window_id() == *id);
        match from.filter(is_open) {
            Some(from) => from == window.window_handle().window_id(),
            None => self.is_the_last_used(window, cx),
        }
    }

    pub fn answer_failed(
        &mut self,
        answer: &Answer,
        problem: &Problem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_mine(answer, window, cx) {
            return;
        }
        self.show_problem(problem, cx);
    }

    pub fn unsent_changed(
        &mut self,
        thread: ThreadId,
        changed: &Changed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match changed {
            Changed::Stays => {}
            Changed::NeverStarted(target) => self.leave_unstarted(thread, *target, window, cx),
            Changed::GoesBack(message) => self.change_start(*message, window, cx),
        }
    }

    fn change_start(&mut self, message: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let back = self.hub.update(cx, |hub, cx| hub.takes_back(message, cx));
        let Some(FilledIn {
            thread,
            target,
            start,
            ..
        }) = back
        else {
            return;
        };
        self.leave_unstarted(thread, target, window, cx);
        self.start_with(|its| *its = start, window, cx);
    }

    fn leave_unstarted(
        &mut self,
        thread: ThreadId,
        target: ThreadTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at == At::Thread(thread) {
            self.go_back_to(At::New(Some(target)), window, cx);
        }
    }
}
