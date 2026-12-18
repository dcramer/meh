use crate::{
    composer::attach,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    board::{Changed, Problem},
    outbox::{To, Unsent, is_starting},
    said::Said,
};
use meh_proto::{
    content::Block,
    id::{ProjectId, ThreadId},
    thread::Summary,
};

impl Shell {
    pub fn starting(&self, thread: ThreadId, cx: &App) -> Option<Summary> {
        let listed = self.hub.read(cx).index.threads.get(&thread);
        let starting = listed.filter(|listed| is_starting(listed));
        starting.map(|listed| listed.summary.clone())
    }

    pub fn see_if_it_started(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let At::Thread(thread) = self.at else { return };
        let listed = self.hub.read(cx).index.threads.get(&thread);
        let is_there = listed.is_some_and(|listed| !is_starting(listed));
        let Some(page) = self.page.clone().filter(|_| is_there) else {
            return;
        };
        if page.update(cx, |page, cx| page.started(thread, cx)) {
            self.side_started(thread, window, cx);
        }
    }

    pub fn tell_unsent(&self, cx: &mut Context<Self>) {
        let (Some(page), At::Thread(thread)) = (&self.page, self.at) else {
            return;
        };
        let hub = self.hub.clone();
        page.update(cx, |page, cx| {
            let hub = hub.read(cx);
            page.set_unsent(thread, hub.unsent(thread), hub.outbox());
        });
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

    pub fn change_unsent(
        &mut self,
        thread: ThreadId,
        said: &Said,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.hub.update(cx, |hub, cx| hub.change_unsent(said, cx));
        match changed {
            None => return false,
            Some(Changed::Stays) => {}
            Some(Changed::NeverStarted(project)) => {
                self.leave_unstarted(thread, project, window, cx);
            }
            Some(Changed::GoesBack(unsent)) => self.change_start(*unsent, window, cx),
        }
        self.tell_unsent(cx);
        true
    }

    fn change_start(&mut self, unsent: Unsent, window: &mut Window, cx: &mut Context<Self>) {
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
        self.composer.start.on = Some(unsent.chosen.unwrap_or_else(|| start.on.clone()));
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
