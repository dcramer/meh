use crate::{
    composer::attach,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    answers::Answer,
    board::{Changed, Problem},
    outbox::{To, Unsent},
};
use meh_proto::{
    content::Block,
    id::{ProjectId, ThreadId},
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
        if self.at != At::Thread(thread) {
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

    pub fn answered(&mut self, answer: &Answer, window: &mut Window, cx: &mut Context<Self>) {
        let words = answer.typed.as_ref().filter(|_| answer.is_back);
        if let Some(words) = words.filter(|_| self.is_mine(answer, window, cx)) {
            self.take_words(At::Thread(answer.thread), words, window, cx);
            self.keep_now(cx);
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
        if let Some(words) = answer.typed.clone() {
            self.put_back(At::Thread(answer.thread), &words, vec![], window, cx);
            self.keep_now(cx);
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
            Changed::NeverStarted(project) => self.leave_unstarted(thread, *project, window, cx),
            Changed::GoesBack(unsent) => self.change_start(unsent, window, cx),
        }
    }

    fn change_start(&mut self, unsent: &Unsent, window: &mut Window, cx: &mut Context<Self>) {
        let To::NewThread(start) = &unsent.to else {
            return;
        };
        let (mut text, mut attached) = (vec![], vec![]);
        for block in unsent.content.clone() {
            match block {
                Block::Text { text: its } => text.push(its),
                block => attached.push(attach(block)),
            }
        }
        self.leave_unstarted(unsent.thread(), start.project, window, cx);
        self.composer.start.profile = Some(start.profile);
        self.composer.start.on = Some(unsent.chosen.clone().unwrap_or_else(|| start.on.clone()));
        self.composer.choice = Some(start.choice.clone());
        let at = At::New(Some(start.project));
        self.put_back(at, &text.join("\n\n"), attached, window, cx);
        self.keep_now(cx);
        self.hub.update(cx, |hub, cx| hub.went_back(unsent.id, cx));
    }

    fn leave_unstarted(
        &mut self,
        thread: ThreadId,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at == At::Thread(thread) {
            self.go_back_to(At::New(Some(project)), window, cx);
        }
    }
}
