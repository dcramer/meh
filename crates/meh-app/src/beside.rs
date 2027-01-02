use crate::{
    composer::Composer,
    page::{Page, PageEvent},
    panel::Region,
    shell::{At, Shell},
    theme::look,
    ui::Spots,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    path,
    tabs::{Key, Pane, root_of},
};
use meh_proto::id::ThreadId;
use std::{cell::Cell, rc::Rc};

pub struct Beside {
    pub thread: Option<ThreadId>,
    pub page: Option<Entity<Page>>,
    pub composer: Composer,
    pub region: Region,
    pub page_failed: Option<String>,
    watching: Vec<Subscription>,
}

impl Beside {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self {
            thread: None,
            page: None,
            composer: Composer::new(Pane::Split, window, cx),
            region: Region::default(),
            page_failed: None,
            watching: vec![],
        }
    }

    pub fn leave(&mut self) {
        (self.thread, self.page, self.page_failed) = (None, None, None);
        self.watching.clear();
    }
}

pub struct PlacedPage {
    page: Entity<Page>,
    region: Region,
    under: Rc<Cell<Pixels>>,
    can_join: bool,
    is_strip: bool,
}

impl PlacedPage {
    pub fn place(self, holes: &[Bounds<Pixels>], scale: f32, zoom: f32, cx: &mut App) {
        self.page.update(cx, |page, _| {
            page.set_inset(self.under.get().into(), self.can_join);
            if self.is_strip {
                page.set_strip(true);
            }
            page.web().place(self.region.get(), holes, scale, zoom);
            if !self.is_strip {
                page.set_strip(false);
            }
        });
    }
}

impl Shell {
    pub fn page_failed_in(&self, pane: Pane) -> Option<&String> {
        match pane {
            Pane::Main => self.page_failed.as_ref(),
            Pane::Split => self.beside.page_failed.as_ref(),
        }
    }

    pub fn at_in(&self, pane: Pane) -> At {
        match pane {
            Pane::Main => self.at,
            Pane::Split => self.beside.thread.map_or(At::Nothing, At::Thread),
        }
    }

    pub fn composer_in(&self, pane: Pane) -> &Composer {
        match pane {
            Pane::Main => &self.composer,
            Pane::Split => &self.beside.composer,
        }
    }

    pub fn composer_in_mut(&mut self, pane: Pane) -> &mut Composer {
        match pane {
            Pane::Main => &mut self.composer,
            Pane::Split => &mut self.beside.composer,
        }
    }

    pub fn page_in(&self, pane: Pane) -> Option<Entity<Page>> {
        match pane {
            Pane::Main => Some(self.page.clone()),
            Pane::Split => self.beside.page.clone(),
        }
    }

    pub fn region_in(&self, pane: Pane) -> Region {
        match pane {
            Pane::Main => self.region.clone(),
            Pane::Split => self.beside.region.clone(),
        }
    }

    pub fn conversation_pages(&self) -> impl Iterator<Item = &Entity<Page>> {
        std::iter::once(&self.page).chain(&self.beside.page)
    }

    pub fn placed_pages(&self, is_strip: bool) -> Vec<PlacedPage> {
        let placed = |pane: Pane| {
            let composer = self.composer_in(pane);
            Some(PlacedPage {
                page: self.page_in(pane)?,
                region: self.region_in(pane),
                under: composer.under.clone(),
                can_join: composer.can_join,
                is_strip: is_strip && pane == Pane::Main,
            })
        };
        [Pane::Main, Pane::Split]
            .into_iter()
            .filter_map(placed)
            .collect()
    }

    pub fn pane_of_thread(&self, thread: ThreadId) -> Option<Pane> {
        [Pane::Main, Pane::Split]
            .into_iter()
            .find(|pane| self.at_in(*pane) == At::Thread(thread))
    }

    pub fn composing(&self) -> Pane {
        match self.beside.thread {
            Some(_) => self.composing,
            None => Pane::Main,
        }
    }

    pub fn composer_spots(&self) -> &Spots {
        &self.composer_in(self.composing()).spots
    }

    pub fn focus_composer_of(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.pane_of_thread(thread).unwrap_or(Pane::Main);
        self.composes_in(pane);
        self.focus_composer(pane, window, cx);
    }

    pub fn composes_in(&mut self, pane: Pane) {
        self.composing = pane;
        if pane == Pane::Split {
            self.side.used_pane = Pane::Split;
        } else if self.beside.thread.is_some() {
            self.side.used_pane = Pane::Main;
        }
    }

    pub fn sync_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self
            .shown_split_key(window)
            .and_then(Key::subthread)
            .filter(|thread| self.hub.read(cx).index.threads.contains_key(thread));
        let mut kept = self.side.tabs.split.iter();
        let has_others = kept.any(|tab| tab.key.subthread().is_some());
        if wanted.is_none() && !has_others {
            self.beside.page = None;
            self.beside.watching.clear();
        }
        if self.beside.thread == wanted {
            if wanted.is_some() && self.composing == Pane::Main && self.is_split_alone(window) {
                self.composing = Pane::Split;
                if self.composer.is_focused(window, cx) {
                    self.beside.composer.focus(window, cx);
                }
            }
            return;
        }
        if self.composing() == Pane::Split {
            self.close_skills(cx);
            self.stop_talking(cx);
        }
        let was_typing = self.beside.composer.is_focused(window, cx);
        self.beside.thread = wanted;
        self.beside.composer.skills.forget();
        match wanted {
            Some(thread) => {
                let page = self.page_beside(window, cx);
                let place = self.hub.read(cx).prefs.places.get(&thread).cloned();
                page.update(cx, |page, cx| page.open(thread, place, cx));
                self.fill_composer(Pane::Split, window, cx);
                self.tell_pages_whats_around(cx);
            }
            None => {
                if let Some(page) = &self.beside.page {
                    page.update(cx, |page, _| page.close());
                }
                self.composing = Pane::Main;
                if was_typing {
                    self.focus_main(window, cx);
                }
            }
        }
        self.tell_whats_open(window, cx);
        self.see_if_its_front(window, cx);
        cx.defer_in(window, |shell, window, cx| shell.read_open(window, cx));
        cx.notify();
    }

    fn page_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Page> {
        if let Some(page) = &self.beside.page {
            return page.clone();
        }
        let (hub, copies) = (self.hub.clone(), self.hub.read(cx).copies.clone());
        let page = Page::new(hub, copies, window, cx);
        self.beside.page_failed = None;
        self.beside.watching = Self::watch_page(&page, Pane::Split, window, cx);
        self.beside.page = Some(page.clone());
        page
    }

    pub fn watch_page(
        page: &Entity<Page>,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let events = cx.subscribe_in(
            page,
            window,
            move |shell, page, event, window, cx| match event {
                PageEvent::Wants(thread, wants) => {
                    shell.page_wants(page, *thread, wants, window, cx);
                }
                PageEvent::OpenArtifact(thread, artifact) => {
                    shell.open_artifact_from_tool(*thread, *artifact, window, cx);
                }
                PageEvent::Failed(why) => {
                    let failed = match pane {
                        Pane::Main => &mut shell.page_failed,
                        Pane::Split => &mut shell.beside.page_failed,
                    };
                    *failed = Some(why.clone());
                    cx.notify();
                }
            },
        );
        vec![cx.observe(page, |_, _, cx| cx.notify()), events]
    }

    pub fn open_subthread_beside(
        &mut self,
        thread: ThreadId,
        slot: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = root_of(&self.hub.read(cx).index, thread);
        if thread == root {
            return;
        }
        self.update_thread_tabs(root, |tabs| tabs.close_subthread(thread), cx);
        if self.at == At::Thread(thread) {
            self.go_to_conversation(root, window, cx);
        }
        let title = path(&self.hub.read(cx).index, thread);
        let title = title.map_or_else(String::new, |(_, title)| title);
        let at = slot.unwrap_or(self.side.tabs.split.len());
        self.side.tabs.zoom_split(false);
        let key = self.side.tabs.open_beside(thread, &title, at);
        self.tab_opened(key, None, window, cx);
        self.focus_beside(window, cx);
    }

    pub fn focus_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_beside(window, cx);
        self.composes_in(Pane::Split);
        self.focus_main(window, cx);
    }

    pub fn open_beside_as_tab(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.side.tabs.close_tab(&Key::Subthread(thread));
        self.keep_tabs(cx);
        self.go_to_conversation(thread, window, cx);
    }

    pub fn render_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(thread) = self.beside.thread else {
            return div().into_any_element();
        };
        let room = self.beside.composer.room.clone();
        let conversation = self.render_thread(Pane::Split, thread, cx);
        let floats = self.is_page_shown(Pane::Split, cx);
        let composer = self.render_floating_composer(Pane::Split, floats, window, cx);
        div()
            .id("beside")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look(cx).ink)
            .child(
                canvas(
                    move |bounds, _, _| room.set(bounds.size.width),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(div().flex_1().min_h_0().w_full().child(conversation))
            .child(composer)
            .into_any_element()
    }

    pub fn render_floating_composer(
        &mut self,
        pane: Pane,
        floats: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let under = self.composer_in(pane).under.clone();
        let is_centred = matches!(self.at_in(pane), At::New(_));
        let keeps_inset = pane == Pane::Main && self.is_conversation_covered(window);
        let composer = self.render_composer(pane, window, cx);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .when(!is_centred, |bottom| bottom.flex_none())
            .w_full()
            .when(floats, |over| over.absolute().left_0().bottom_0())
            .child(
                canvas(
                    move |bounds, _, _| {
                        if floats {
                            under.set(bounds.size.height);
                        } else if !keeps_inset {
                            under.set(px(0.));
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(composer)
    }
}
