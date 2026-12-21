use crate::{
    look::look,
    motion,
    over::{Also, then},
    shell::{At, Shell},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{folders, outbox::is_starting, sidebar, to_thread::ToThread};
use meh_link::api::{
    UnsavedFolder,
    threads::{ArchiveAndDrop, ArchiveThread, ListUnsaved},
};
use meh_proto::id::ThreadId;
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Duration};

const BEFORE_IT_COVERS: Duration = Duration::from_millis(500);
const UNDER_THE_COVER: f32 = 0.28;

#[derive(Default)]
pub struct Archiving(BTreeMap<ThreadId, Looked>);

#[derive(Default)]
struct Looked {
    unsaved: Option<Vec<UnsavedFolder>>,
    is_wanted: bool,
    is_slow: bool,
    until_slow: Option<Task<()>>,
}

impl Archiving {
    pub fn is_wanted(&self, thread: ThreadId) -> bool {
        self.0.get(&thread).is_some_and(|looked| looked.is_wanted)
    }

    pub fn is_slow(&self, thread: ThreadId) -> bool {
        self.0.get(&thread).is_some_and(|looked| looked.is_slow)
    }

    fn slows(&mut self, thread: ThreadId) {
        if let Some(looked) = self.0.get_mut(&thread) {
            looked.is_slow = true;
        }
    }

    fn give_up(&mut self, thread: ThreadId) {
        self.0.remove(&thread);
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
        let is_folder = listed.is_some_and(|listed| index.state.is_folder(listed.project));
        let Some(link) = self.link(cx).filter(|_| is_online && !is_folder) else {
            return self.archiving.found(thread, vec![]);
        };
        let asked = link.ask(ListUnsaved { thread });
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
        if self.archiving.is_wanted(thread) {
            return;
        }
        if !self.archiving.0.contains_key(&thread) {
            self.look_before_archiving(thread, window, cx);
        }
        self.archiving.want(thread);
        self.archive_once_known(thread, window, cx);
        if let Some(looked) = self.archiving.0.get_mut(&thread) {
            looked.until_slow = Some(cx.spawn_in(window, async move |shell, cx| {
                cx.background_executor().timer(BEFORE_IT_COVERS).await;
                let _ = shell.update_in(cx, |shell, window, cx| {
                    shell.archiving.slows(thread);
                    shell.cover_changed(thread, window, cx);
                });
            }));
        }
        cx.notify();
    }

    pub fn covered(&self) -> Option<ThreadId> {
        match self.at {
            At::Thread(thread) if self.archiving.is_slow(thread) => Some(thread),
            _ => None,
        }
    }

    fn cover_changed(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if self.at == At::Thread(thread) && self.over.is_none() {
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    pub fn dont_archive(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.archiving.give_up(thread);
        self.cover_changed(thread, window, cx);
    }

    fn archive_unchecked(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.archiving.found(thread, vec![]);
        self.archive_once_known(thread, window, cx);
        cx.notify();
    }

    pub fn render_cover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let thread = self.covered()?;
        let look = look(cx);
        let says = folders::while_checking(&self.hub.read(cx).index, thread);
        let cancel = ui::button("dont-archive", "Cancel", Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.dont_archive(thread, window, cx)),
        );
        let archive = ui::button("archive-unchecked", says.button, Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.archive_unchecked(thread, window, cx)),
        );
        let card = ui::popup(cx)
            .id("checking")
            .role(Role::Dialog)
            .w(px(340.))
            .max_w_full()
            .p(px(14.))
            .gap(px(14.))
            .child(ui::busy(says.text, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.))
                    .child(cancel)
                    .child(archive),
            );
        let opened = SharedString::from(format!("checking-{thread}"));
        let card = motion::arrive(card, opened, motion::QUICK, cx);
        let card = div().relative().child(self.holes.record()).child(card);
        let faded = Rgba {
            a: 1. - UNDER_THE_COVER,
            ..look.ink
        };
        let cover = div()
            .id("cover")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .bg(faded)
            .child(card);
        Some(cover.into_any_element())
    }

    fn archive_once_known(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_covered = self.covered() == Some(thread);
        let Some(unsaved) = self.archiving.take_ready(thread) else {
            return;
        };
        if was_covered {
            self.cover_changed(thread, window, cx);
        }
        let index = &self.hub.read(cx).index;
        let Some(asks) = folders::before_archiving(index, thread, &unsaved) else {
            return self.put_away(ArchiveThread { thread }, window, cx);
        };
        let starts_ticked = asks.folders.as_ref().is_some_and(|it| it.starts_ticked);
        let deletes_folders = Rc::new(Cell::new(starts_ticked));
        let is_ticked = deletes_folders.clone();
        let archive = then(move |shell, window, cx| {
            let folders = unsaved.clone();
            let archive: ToThread = match is_ticked.get() && !folders.is_empty() {
                true => ArchiveAndDrop { thread, folders }.into(),
                false => ArchiveThread { thread }.into(),
            };
            shell.put_away(archive, window, cx);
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
    use std::prelude::v1::test;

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

    #[test]
    fn once_given_up_a_late_answer_archives_nothing() {
        let thread = ThreadId::made_at(1);
        let mut archiving = Archiving::default();
        archiving.slows(thread);
        assert!(!archiving.is_slow(thread), "nobody asked");
        archiving.begin(thread);
        archiving.want(thread);
        archiving.slows(thread);
        assert!(archiving.is_slow(thread));
        archiving.give_up(thread);
        archiving.found(thread, vec![]);
        assert_eq!(archiving.take_ready(thread), None);
        assert!(!archiving.is_slow(thread) && !archiving.is_wanted(thread));
    }
}
