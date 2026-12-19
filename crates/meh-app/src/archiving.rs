use crate::{
    over::{Also, then},
    shell::Shell,
};
use gpui_kit::{Context, Window};
use meh_client::{folders, outbox::is_starting, sidebar};
use meh_link::api::{ThreadCommand, UnsavedFolder};
use meh_proto::id::ThreadId;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

#[derive(Default)]
pub struct Archiving(BTreeMap<ThreadId, Looked>);

#[derive(Default)]
struct Looked {
    unsaved: Option<Vec<UnsavedFolder>>,
    is_wanted: bool,
}

impl Archiving {
    pub fn is_wanted(&self, thread: ThreadId) -> bool {
        self.0.get(&thread).is_some_and(|looked| looked.is_wanted)
    }

    fn begin(&mut self, thread: ThreadId) {
        self.0.retain(|_, looked| looked.is_wanted);
        self.0.entry(thread).or_default();
    }

    fn want(&mut self, thread: ThreadId) {
        if let Some(looked) = self.0.get_mut(&thread) {
            looked.is_wanted = true;
        }
    }

    fn found(&mut self, thread: ThreadId, unsaved: Vec<UnsavedFolder>) {
        if let Some(looked) = self.0.get_mut(&thread) {
            looked.unsaved = Some(unsaved);
        }
    }

    fn take_ready(&mut self, thread: ThreadId) -> Option<Vec<UnsavedFolder>> {
        let looked = self.0.get(&thread)?;
        if !looked.is_wanted || looked.unsaved.is_none() {
            return None;
        }
        self.0.remove(&thread)?.unsaved
    }
}

impl Shell {
    pub fn look_before_archiving(
        &mut self,
        thread: ThreadId,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.archiving.begin(thread);
        let index = &self.hub.read(cx).index;
        let listed = index.threads.get(&thread);
        let started = listed.filter(|listed| !is_starting(listed));
        let is_online = started.is_some_and(|listed| sidebar::is_online(index, listed));
        let Some(link) = self.link(cx).filter(|_| is_online) else {
            return self.archiving.found(thread, vec![]);
        };
        let asked = link.unsaved_folders(thread);
        self.ask_either(asked, window, cx, move |shell, unsaved, window, cx| {
            let unsaved = unsaved.unwrap_or_else(|error| {
                tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "couldn't ask about unsaved work before archiving");
                vec![]
            });
            shell.archiving.found(thread, unsaved);
            shell.archive_once_known(thread, window, cx);
        });
    }

    pub fn archive_or_ask(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.archiving.0.contains_key(&thread) {
            self.look_before_archiving(thread, window, cx);
        }
        self.archiving.want(thread);
        self.archive_once_known(thread, window, cx);
        cx.notify();
    }

    fn archive_once_known(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(unsaved) = self.archiving.take_ready(thread) else {
            return;
        };
        let index = &self.hub.read(cx).index;
        let Some(asks) = folders::before_archiving(index, thread, &unsaved) else {
            let archive = ThreadCommand::Archive {
                drop_folders: vec![],
            };
            return self.put_away(thread, archive, window, cx);
        };
        let starts_ticked = asks.folders.as_ref().is_some_and(|it| it.starts_ticked);
        let deletes_folders = Rc::new(Cell::new(starts_ticked));
        let is_ticked = deletes_folders.clone();
        let archive = then(move |shell, window, cx| {
            let drop_folders = if is_ticked.get() {
                unsaved.clone()
            } else {
                vec![]
            };
            let archive = ThreadCommand::Archive { drop_folders };
            shell.put_away(thread, archive, window, cx);
        });
        self.confirm(asks.title, asks.text, asks.button, archive, window, cx);
        if let Some(folders) = asks.folders {
            self.also_offer(Also {
                label: folders.label,
                text: folders.text,
                on: deletes_folders,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_on_once_its_wanted_and_the_answer_is_there_whichever_comes_first() {
        let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(1));
        let mut archiving = Archiving::default();
        archiving.begin(one);
        archiving.want(one);
        assert_eq!(archiving.take_ready(one), None);
        archiving.begin(other);
        assert!(archiving.is_wanted(one), "another menu doesn't stop it");
        archiving.found(one, vec![]);
        assert_eq!(archiving.take_ready(one), Some(vec![]));

        archiving.found(other, vec![]);
        assert_eq!(
            archiving.take_ready(other),
            None,
            "only its menu was opened"
        );
        archiving.want(other);
        assert_eq!(archiving.take_ready(other), Some(vec![]));
        archiving.found(other, vec![]);
        assert_eq!(archiving.take_ready(other), None, "it's asked once");
    }
}
