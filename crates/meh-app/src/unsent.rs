use crate::{
    composer::attach,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    outbox::{NotSent, To, is_starting},
    said::Said,
};
use meh_proto::{
    content::Block,
    id::{MessageId, ProjectId, ThreadId},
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

    pub fn say_it_wasnt_sent(&mut self, thread: ThreadId, why: &NotSent, cx: &mut Context<Self>) {
        if self.at == At::Thread(thread) {
            return;
        }
        let index = &self.hub.read(cx).index;
        let title = match meh_client::path(index, thread) {
            Some((_, title)) => format!("“{title}”"),
            None => "a thread".to_owned(),
        };
        let what = format!("Couldn't send your message to {title}");
        self.failed(what, &why.why(), cx);
    }

    pub fn change_unsent(
        &mut self,
        thread: ThreadId,
        said: &Said,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = match said {
            Said::EditMessage { message, .. }
            | Said::RemoveMessage { message }
            | Said::SendNow { message }
            | Said::TakeBack { message } => *message,
            _ => return false,
        };
        let outbox = self.hub.read(cx).outbox();
        let changes_words = matches!(said, Said::EditMessage { .. } | Said::RemoveMessage { .. });
        let is_its_to_do = outbox.is_unsent(id) || (changes_words && outbox.holds(id));
        let Some(unsent) = outbox.get(id).filter(|_| is_its_to_do) else {
            return false;
        };
        let starts_in = match &unsent.to {
            To::NewThread(start) => Some(start.project),
            To::Thread { .. } => None,
        };
        if let Said::TakeBack { .. } = said {
            self.change_start(id, window, cx);
            return true;
        }
        let now = meh_client::now_ms();
        let hub = self.hub.clone();
        hub.update(cx, |hub, cx| {
            hub.change_unsent(cx, |outbox, index| match said {
                Said::EditMessage { text, .. } => outbox.reword(id, text, now),
                Said::SendNow { .. } => outbox.send_now(id, index, now),
                _ => outbox.remove(id, now),
            });
        });
        let is_gone = !self.hub.read(cx).outbox().holds(id);
        if let Some(project) = starts_in.filter(|_| is_gone) {
            self.leave_unstarted(thread, project, window, cx);
        }
        self.tell_unsent(cx);
        true
    }

    fn change_start(&mut self, id: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        let outbox = self.hub.read(cx).outbox();
        let Some(unsent) = outbox.get(id).filter(|_| !outbox.is_going(id)).cloned() else {
            return;
        };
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
        self.hub.update(cx, |hub, cx| {
            hub.change_unsent(cx, |outbox, _| outbox.remove(id, meh_client::now_ms()));
        });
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
