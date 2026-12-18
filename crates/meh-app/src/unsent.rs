use crate::{
    composer::attach,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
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

    pub fn answer_failed(
        &mut self,
        thread: ThreadId,
        problem: &Problem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.answering.remove(&thread);
        let again = problem.again.clone().filter(|_| typed.is_none());
        let is_ours = typed.is_some() || self.is_the_last_used(window, cx);
        if let Some(typed) = typed {
            self.put_back(At::Thread(thread), typed, vec![], window, cx);
            self.keep_now(cx);
        }
        if is_ours {
            let problem = Problem {
                again,
                ..problem.clone()
            };
            self.show_problem(&problem, cx);
        }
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
        self.put_back(at, text.join("\n\n"), attached, window, cx);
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
