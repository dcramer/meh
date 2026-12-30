use super::{Actor, Done, ON_YOUR_COMPUTER, Standing, ToApp, around, page};
use crate::{
    commands::PageOf,
    panel::{
        self, Click,
        expanded_item::{Large, Opens as OpensThing, ShownId},
        overview::{Around as AroundList, is_only_for_a_computer},
    },
};
use meh_client::{
    actions::Ended,
    client_state::Problem,
    conversation::Came,
    formatting::sentence,
    link::needs_a_newer_mehd,
    query::SAYS_LOADING_AFTER,
    tabs::Key,
    views::{needs_a_newer_gateway, what_opens},
};
use meh_link::api::views::{Clicked, Did};
use meh_proto::{id::ThreadId, shown_item::ShownItemRef};
use serde_json::{Value, json};
use std::sync::PoisonError;

impl Actor {
    pub(super) fn sees_panel(&mut self) {
        if !self.is_looked_at() {
            return;
        }
        let large = self.large.as_ref().and_then(|large| {
            let ShownItemRef { seq, index } = large.its.thing.as_block()?;
            Some((large.its.thread, Key::Block { seq, index }))
        });
        let watched = self.screens.all_watched().map(|(thread, by, id)| {
            let (by, id) = (by.clone(), id.clone());
            (*thread, Key::Screen { by, id })
        });
        for (thread, key) in watched.chain(large).collect::<Vec<_>>() {
            self.sees(thread, &key);
        }
    }

    pub(super) fn sees(&mut self, thread: ThreadId, key: &Key) {
        self.dirty |= self.board.see(thread, key, None);
    }

    fn tell_whats_new(&mut self) {
        let thread = self.page.thread();
        let threads = &self.board.index.threads;
        let listed = thread.and_then(|thread| threads.get(&thread));
        let is_shut_out = matches!(self.standing, Standing::Removed(_) | Standing::Suspended);
        let on = listed
            .filter(|_| !is_shut_out)
            .and_then(|its| its.whats_new.as_ref())
            .is_some_and(|new| {
                let is_new = new.things().iter().any(|its| !is_only_for_a_computer(its));
                is_new || !new.screens().is_empty()
            });
        let said = json!({"heard": "something_new", "thread": thread, "on": on});
        if self.told_new.as_ref() != Some(&said) {
            self.tell(said.clone());
            self.told_new = Some(said);
        }
    }

    pub(super) fn came_for_the_panel(&mut self, came: Came) {
        if let Some(large) = &mut self.large {
            large.page.came(came, &self.board);
        }
        self.dirty = true;
    }

    pub(super) fn draws_once_its_slow(&self) {
        let done = self.done.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(SAYS_LOADING_AFTER).await;
            let _ = done.send(Done::Waited);
        });
    }

    pub(super) fn open_thing(&mut self, opens: OpensThing) {
        let OpensThing { thread, thing } = opens.clone();
        let to = ToApp {
            ear: self.ear.clone(),
            of: Some(PageOf::Thing(thing.clone())),
        };
        let gates = {
            let fence = self.fence.lock().unwrap_or_else(PoisonError::into_inner);
            fence.gates()
        };
        let page = page(to, self.copies.clone(), gates);
        self.large = match thing {
            ShownId::Block(at) => {
                let known = (self.page.thread() == Some(thread))
                    .then(|| self.page.event_at(at.seq))
                    .flatten();
                Large::new(&self.board, opens, known, page)
            }
            ShownId::File(path) => {
                let (mime, size) = self.attachments.file_meta(&path);
                Large::new_file(&self.board, opens, path, mime, size, page)
            }
            ShownId::Gallery(id) => {
                let Some((items, at)) = self.attachments.gallery(&id) else {
                    return;
                };
                let known = if self.page.thread() == Some(thread) {
                    self.page.events_for_gallery(&items)
                } else {
                    vec![]
                };
                Large::new_gallery(&self.board, opens, items, at, known, page)
            }
        };
        if let Some(large) = &mut self.large {
            large.page.set_up(&self.board, around(self.look));
        }
        self.sees_panel();
        self.draws_once_its_slow();
        self.dirty = true;
    }

    fn why_no_panels(&self) -> Option<String> {
        match &self.standing {
            _ if !needs_a_newer_gateway(&self.board.index) => None,
            _ if self.board.cant_ask_for_views() => {
                Some(needs_a_newer_mehd(&self.board.gateway_name()))
            }
            Standing::Connecting | Standing::Online => None,
            _ => Some(self.board.nothing_new()),
        }
    }

    pub(super) fn tell_panel(&mut self) {
        let why_none = self.why_no_panels();
        let (screens, why_no_screens) = match self.panel.overview.of() {
            Some(of) => (self.screens.on(of), self.screens.why_not(of)),
            None => (None, None),
        };
        let around = AroundList {
            board: &self.board,
            connected: self.has_synced && !self.is_disconnected(),
            why_none: why_none.as_deref(),
            screens,
            why_no_screens,
        };
        let said = self.panel.news(&around);
        self.tell_each(said);
        if let Some(said) = self.large.as_mut().and_then(Large::news) {
            self.tell(said);
        }
        self.tell_whats_new();
    }

    pub(super) fn opens_panel(
        &mut self,
        thread: ThreadId,
        what: &str,
        at: Option<&Value>,
        asked: Option<&Value>,
    ) {
        match what_opens(&self.board.index, what) {
            Some(panel) => self.tell(panel::opens(thread, panel, at, asked)),
            None => {
                let why = self.why_no_panels().map(|why| sentence(&why));
                self.toast_cant(why.as_deref().unwrap_or(ON_YOUR_COMPUTER));
            }
        }
    }

    pub(super) fn clicks(&mut self, id: Option<u64>, click: Click) {
        if click.is_clicking(&self.board) {
            return self.reply(id, Ok(Value::Null));
        }
        match click.clicks() {
            Ok(panel::ClickAction::Panel(thread, clicks)) => {
                self.does_then(clicks, move |ended| Done::Clicked(Some(thread), ended));
            }
            Ok(panel::ClickAction::Artifact(clicks)) => {
                self.does_then(clicks, move |ended| Done::Clicked(None, ended));
            }
            Err(why) => return self.reply(id, Err(why)),
        }
        self.tell_panel();
        self.reply(id, Ok(Value::Null));
    }

    pub(super) fn clicked(&mut self, thread: Option<ThreadId>, ended: Option<Ended<Clicked>>) {
        self.dirty = true;
        let clicked = match ended {
            Some(Ok(clicked)) => clicked,
            Some(Err(why)) => {
                let Problem { what, why, .. } = *why.problem;
                return self.toast_failed(&what, &why);
            }
            None => return,
        };
        let Did::Done {
            thread: started,
            says,
            copy,
            ..
        } = &clicked.did
        else {
            return;
        };
        if let Some(text) = copy {
            self.tell(json!({"heard": "copy_text", "text": text}));
        }
        if let Some(says) = says {
            self.toast_done(says);
        } else if copy.is_some() {
            self.toast_done("Copied");
        }
        if let Some(thread) = thread
            && let Some(started) = started.filter(|_| self.page.thread() == Some(thread))
        {
            self.go(started);
        }
    }
}
