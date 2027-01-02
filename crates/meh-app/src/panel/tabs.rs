use super::{Side, TERMINAL};
use crate::{
    app_state::{AppState, Status},
    cards::{CardCtx, OpenCard},
    overlays::Overlay,
    shell::{At, Shell, TabFocus},
    ui::sentence,
};
use gpui_kit::{component::Root, *};
use meh_client::{
    cards::{Card as _, CardId, Cards},
    overview::icon_or_puzzle,
    query::{Fresh, LiveQuery, Shows},
    tabs::{
        Key, Pane, SpacePanel, SplitOpen, Tab, Tabs, is_passive_preview, is_same_key, local_port,
        news, read_url, root_of, thread_row_entries,
    },
    thread_artifacts::ThreadArtifacts,
    views::{is_in_thread, needs_a_newer_gateway, place},
    webview_inbound::BlockRef,
};
use meh_link::api::{
    Index, ScreenRef,
    threads::ThingPage,
    views::{Inside, Panels},
};
use meh_proto::{
    extension::is_own,
    id::ThreadId,
    pr::{PULL_REQUEST_PANEL, PrId},
    ui::Tab as Plugin,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Instant};

impl Side {
    pub(super) fn tab_for(&self, url: &str) -> Tab {
        let mut shown = self.things.items.iter();
        let shown = shown.find(|thing| thing.url.as_deref() == Some(url));
        shown.map_or_else(|| Tab::page(url), Tab::thing)
    }
}

fn default_split_mode(key: &Key) -> SplitOpen {
    if is_passive_preview(key) {
        SplitOpen::Preview
    } else {
        SplitOpen::Pinned
    }
}

pub(crate) struct SiblingTab {
    owner: ThreadId,
    key: Key,
}

fn is_cross_thread_shared_key(key: &Key) -> bool {
    match key {
        Key::Artifact(_) | Key::Automation(_) | Key::Space(_) | Key::PullRequest(_) => true,
        Key::Page(url) => local_port(url).is_none(),
        Key::File(path) | Key::Picture(path) => path.trim().starts_with('/'),
        _ => false,
    }
}

fn is_in_use(cards: &Cards<Box<dyn OpenCard>>, id: &CardId, cx: &App) -> bool {
    let card = cards.get(id);
    card.is_some_and(|card| !card.as_ref().can_reopen(cx))
}

impl Shell {
    pub(crate) fn tabs_of_thread<'a>(
        &'a self,
        thread: ThreadId,
        hub: &'a AppState,
    ) -> Option<&'a Tabs> {
        if self.side.thread == Some(thread) {
            return Some(&self.side.tabs);
        }
        hub.prefs.tabs.get(&thread)
    }

    pub(crate) fn restored_tabs_of(&self, thread: ThreadId, cx: &App) -> Option<Tabs> {
        let tabs = self.tabs_of_thread(thread, self.hub.read(cx))?.clone();
        Some(match self.side.thread == Some(thread) {
            true => tabs,
            false => tabs.restored(),
        })
    }

    pub(crate) fn sync_tabs_from_prefs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let stored = self.hub.read(cx).prefs.tabs.get(&thread).cloned();
        if stored == self.side.last_kept_tabs {
            return;
        }
        self.side.last_kept_tabs = stored.clone();
        let mut next = stored.unwrap_or_default().restored();
        next.absorb_legacy_side();
        let before: Vec<Key> = self.side.tabs.all().map(|tab| tab.key.clone()).collect();
        let shows_another = self.side.tabs.take_from_another_window(next);
        for key in before {
            if !self.side.tabs.has_tab(&key) {
                self.end_page(&key, window, cx);
            }
        }
        self.side.narrow_pane_open &= self.side.tabs.has_split();
        if shows_another {
            self.side.covers_main = self.is_conversation_covered(window);
            self.show_tab(window, cx);
            self.see_if_its_front(window, cx);
            if !self.is_conversation_covered(window) {
                self.read_open(window, cx);
            }
        }
    }

    pub(crate) fn update_thread_tabs<R>(
        &mut self,
        thread: ThreadId,
        f: impl FnOnce(&mut Tabs) -> R,
        cx: &mut Context<Self>,
    ) -> R {
        if self.side.thread == Some(thread) {
            let out = f(&mut self.side.tabs);
            self.keep_tabs(cx);
            return out;
        }
        let prev = self.hub.read(cx).prefs.tabs.get(&thread).cloned();
        let mut tabs = prev.clone().unwrap_or_default().restored();
        let out = f(&mut tabs);
        let kept = tabs.kept();
        let already = *prev.as_ref().unwrap_or(&Tabs::default()) == kept;
        if !already {
            self.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| drop(prefs.tabs.insert(thread, kept)));
            });
        }
        out
    }

    pub(crate) fn thread_row(&self, cx: &App) -> Option<(ThreadId, Vec<ThreadId>)> {
        let At::Thread(current) = self.at else {
            return None;
        };
        let hub = self.hub.read(cx);
        let index = &hub.index;
        if !index.threads.contains_key(&current) {
            return None;
        }
        let root = root_of(index, current);
        let empty = Tabs::default();
        let root_tabs = self.tabs_of_thread(root, hub).unwrap_or(&empty);
        let mut entries = thread_row_entries(root, root_tabs, |id| {
            index.threads.contains_key(&id) && root_of(index, id) == root
        });
        if !entries.contains(&current) {
            entries.push(current);
        }
        Some((root, entries))
    }

    pub(crate) fn select_thread_tab(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at == At::Thread(thread) {
            self.show_conversation(window, cx);
        } else {
            self.go_to_conversation(thread, window, cx);
        }
    }

    pub(crate) fn close_subthread_tab(
        &mut self,
        sub: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let root = root_of(&self.hub.read(cx).index, sub);
        if root == sub {
            return false;
        }
        let removed = self.update_thread_tabs(root, |tabs| tabs.close_subthread(sub), cx);
        if self.at == At::Thread(sub) {
            self.return_to_without_back(At::Thread(root), |at| *at == At::Thread(sub), window, cx);
            return true;
        }
        if removed {
            cx.notify();
        }
        removed
    }

    pub(crate) fn keep_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let tabs = self.side.tabs.kept();
        let existing = self.hub.read(cx).prefs.tabs.get(&thread).cloned();
        let is_kept = *existing.as_ref().unwrap_or(&Tabs::default()) == tabs;
        if is_kept {
            self.side.last_kept_tabs = existing;
            return;
        }
        self.side.last_kept_tabs = Some(tabs.clone());
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| drop(prefs.tabs.insert(thread, tabs)));
        });
    }

    fn existing_tab_in_family(
        &self,
        thread: ThreadId,
        key: &Key,
        skip: Option<ThreadId>,
        cx: &App,
    ) -> Option<SiblingTab> {
        if !is_cross_thread_shared_key(key) {
            return None;
        }
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let root = root_of(index, thread);
        let empty = Tabs::default();
        let root_tabs = self.tabs_of_thread(root, hub).unwrap_or(&empty);
        let mut threads = vec![root];
        for sub in &root_tabs.subthreads {
            if sub.thread != root
                && index.threads.contains_key(&sub.thread)
                && root_of(index, sub.thread) == root
                && !threads.contains(&sub.thread)
            {
                threads.push(sub.thread);
            }
        }
        if let Some(cur) = self.side.thread
            && index.threads.contains_key(&cur)
            && root_of(index, cur) == root
            && !threads.contains(&cur)
        {
            threads.push(cur);
        }
        for owner in threads {
            if skip == Some(owner) {
                continue;
            }
            let Some(tabs) = self.restored_tabs_of(owner, cx) else {
                continue;
            };
            if let Some(tab) = tabs.all().find(|tab| is_same_key(&tab.key, key)) {
                let key = tab.key.clone();
                return Some(SiblingTab { owner, key });
            }
        }
        None
    }

    pub(crate) fn existing_sibling_tab(&self, key: &Key, cx: &App) -> Option<SiblingTab> {
        let current = self.side.thread?;
        self.existing_tab_in_family(current, key, Some(current), cx)
    }

    pub(crate) fn activate_sibling_tab(
        &mut self,
        SiblingTab { owner, key }: SiblingTab,
        initial_at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = CardId::new(owner, key.clone());
        self.go_to_split_tab(owner, key, window, cx);
        if let Some(at) = initial_at
            && let Some(card) = self.cards.get_mut(&id)
        {
            card.open_at(at, window, cx);
        }
    }

    pub(super) fn open_where(
        &mut self,
        tab: Tab,
        initial_at: Option<Value>,
        mode: SplitOpen,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
            self.activate_sibling_tab(existing, initial_at, window, cx);
        } else {
            self.open_split_tab_at(tab, initial_at, mode, window, cx);
        }
        if expanded {
            self.expand_active_tab(window, cx);
        }
    }

    pub(crate) fn open_beside_conversation(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = tab.key.clone();
        self.go_and_open_split_tab(thread, tab, false, window, cx);
        if self.side.tabs.has_main_key(&key) {
            self.move_tab(&key, Pane::Split, window, cx);
        }
    }

    pub(crate) fn expand_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.side.used_pane {
            Pane::Main => self.show_split(false, window, cx),
            Pane::Split => self.expand_split(window, cx),
        }
    }

    pub(crate) fn move_tab(
        &mut self,
        key: &Key,
        to: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.side.tabs.all().find(|tab| tab.key == *key).cloned() else {
            return;
        };
        if let Some(thread) = key.subthread().filter(|_| to == Pane::Main) {
            return self.open_beside_as_tab(thread, window, cx);
        }
        let last = self.side.tabs.of(to).len();
        let key = match to {
            Pane::Main => self.side.tabs.open_main_at(tab, last),
            Pane::Split => self.side.tabs.open_split_at(tab, last),
        };
        self.tab_opened(key, None, window, cx);
    }

    pub(crate) fn open_tab_where(
        &mut self,
        tab: Tab,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = match expanded {
            true => SplitOpen::Pinned,
            false => default_split_mode(&tab.key),
        };
        self.open_where(tab, None, mode, expanded, window, cx);
    }

    pub(crate) fn go_and_open_split_tab(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let is_open_here = |here: &ThreadId| {
            let is_its = *here == thread || is_cross_thread_shared_key(&tab.key);
            is_its
                && root_of(index, *here) == root_of(index, thread)
                && self.side.tabs.has_tab(&tab.key)
        };
        let here = self.side.thread.filter(is_open_here);
        let owner = here.unwrap_or_else(|| {
            let existing = self.existing_tab_in_family(thread, &tab.key, None, cx);
            existing.map_or(thread, |existing| existing.owner)
        });
        self.go_with_tab(owner, tab, expanded, window, cx);
        if !expanded && self.at == At::Thread(owner) {
            self.restore_split(window, cx);
        }
    }

    pub(crate) fn open_split_tab(
        &mut self,
        tab: Tab,
        mode: SplitOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_split_tab_at(tab, None, mode, window, cx);
    }

    pub(crate) fn open_auto_split_tab(
        &mut self,
        tab: Tab,
        mode: SplitOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_tab_alone =
            self.is_conversation_covered(window) && !self.is_right_pane_visible(window);
        if is_tab_alone
            || self.is_narrow_workspace(window)
            || self.existing_sibling_tab(&tab.key, cx).is_some()
        {
            return;
        }
        self.open_split_tab(tab, mode, window, cx);
    }

    pub(crate) fn open_space_document(
        &mut self,
        panel: SpacePanel,
        edit: bool,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_space_document_at(panel, edit, false, expanded, window, cx);
    }

    pub(crate) fn open_space_document_at(
        &mut self,
        panel: SpacePanel,
        edit: bool,
        preview: bool,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = Some(json!({ "edit": edit, "preview": preview }));
        self.open_where(
            Tab::space(panel),
            initial,
            SplitOpen::Pinned,
            expanded,
            window,
            cx,
        );
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn open_space_files(
        &mut self,
        path: Option<String>,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_space_files_at(path, None, expanded, window, cx);
    }

    pub(crate) fn open_space_files_at(
        &mut self,
        path: Option<String>,
        lines: Option<(u32, u32)>,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = path.map(|path| match lines {
            Some((from, to)) => json!({ "path": path, "line": from, "to": to }),
            None => json!({ "path": path }),
        });
        self.open_where(
            Tab::space(SpacePanel::Files),
            at,
            SplitOpen::Pinned,
            expanded,
            window,
            cx,
        );
    }

    fn open_split_tab_at(
        &mut self,
        tab: Tab,
        initial_at: Option<Value>,
        mode: SplitOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.side.tabs.open_split(tab, mode);
        self.tab_opened(key, initial_at, window, cx);
    }

    pub(crate) fn tab_opened(
        &mut self,
        key: Key,
        initial_at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_overview_popover(window, cx);
        self.side.clicked = None;
        self.uses_pane_of(&key, window);
        self.show_card(key, initial_at, window, cx);
        self.follow_panels(window, cx);
        self.split_changed(window, cx);
    }

    fn show_card(
        &mut self,
        key: Key,
        initial_at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let id = CardId::new(thread, key);
        self.ensure_card(&id, initial_at, false, window, cx);
        if let Some(card) = self.cards.get_mut(&id) {
            card.set_quiet(false, cx);
        }
    }

    fn split_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_alone = self.is_conversation_covered(window);
        if is_alone {
            self.let_go_of_page(cx);
        }
        let was_alone = self.side.covers_main;
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if was_alone && !is_alone {
            self.read_open(window, cx);
        }
    }

    pub(crate) fn open_tab_in(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side.thread == Some(thread) {
            self.open_tab_where(tab, expanded, window, cx);
        }
    }

    fn uses_pane_of(&mut self, key: &Key, window: &Window) {
        self.side.used_pane = self.side.tabs.pane_of(key).unwrap_or_default();
        let is_narrow = self.is_narrow_workspace(window);
        self.side.narrow_pane_open = is_narrow && self.side.used_pane == Pane::Split;
    }

    pub fn select_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let had_open = self.side.narrow_pane_open;
        let changed = self.side.tabs.select_main(key) || self.side.tabs.select_split(key);
        if !self.side.tabs.has_tab(key) {
            return;
        }
        self.uses_pane_of(key, window);
        if changed || self.side.narrow_pane_open != had_open {
            self.show_card(key.clone(), None, window, cx);
            self.split_changed(window, cx);
        }
        self.types_in_tab(key, window, cx);
    }

    fn types_in_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if key.subthread().is_some() {
            self.focus_beside(window, cx);
        }
    }

    pub fn show_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_covered = self.side.tabs.show_conversation();
        let was_narrow = std::mem::replace(&mut self.side.narrow_pane_open, false);
        let was_beside = self.composing() == Pane::Split;
        self.composes_in(Pane::Main);
        if was_covered || was_narrow {
            self.split_changed(window, cx);
        } else if !was_beside {
            return;
        }
        self.focus_main(window, cx);
    }

    pub fn expand_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.tabs.zoom_split(true) {
            self.split_changed(window, cx);
            if let Some(key) = self.side.tabs.split_active_key().cloned() {
                self.types_in_tab(&key, window, cx);
            }
        }
    }

    pub fn restore_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.tabs.zoom_split(false) {
            self.side.narrow_pane_open = self.is_narrow_workspace(window);
            self.split_changed(window, cx);
            if self.composing() == Pane::Split {
                self.focus_beside(window, cx);
            }
        }
    }

    pub fn show_split(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side.tabs.show_split(shown) {
            return;
        }
        self.follow_panels(window, cx);
        self.split_changed(window, cx);
        if !shown {
            self.focus_main(window, cx);
        }
    }

    pub fn pin_preview_tab(&mut self, key: &Key, cx: &mut Context<Self>) {
        if self.side.tabs.pin_preview(key) {
            self.keep_tabs(cx);
            cx.notify();
        }
    }

    pub fn pin_active_preview(&mut self, cx: &mut Context<Self>) {
        let pane = self.side.used_pane;
        let active = match pane {
            Pane::Main => self.side.tabs.main_active_key(),
            Pane::Split => self.side.tabs.split_active_key(),
        };
        if let Some(key) = active.cloned() {
            self.pin_preview_tab(&key, cx);
        }
    }

    fn end_page(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.card_id(Some(key)) else {
            return;
        };
        let ctx = CardCtx { window, cx };
        if self
            .cards
            .get(&id)
            .is_some_and(|card| card.memory_bytes(&ctx) > 0)
        {
            self.cards.evict(&id, &ctx);
        }
    }

    pub fn close_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            self.clear_suppressed_ambient_for_tab(thread, key, cx);
        }
        let was_covered = self.is_conversation_covered(window);
        if self.side.tabs.close_tab(key).is_none() {
            return;
        }
        self.end_page(key, window, cx);
        if *key == Key::Overview {
            self.keep(cx, |kept| kept.overview_hidden = true);
        }
        self.side.narrow_pane_open &= self.side.tabs.has_split();
        self.let_go_of_page(cx);
        self.follow_panels(window, cx);
        self.split_changed(window, cx);
        if was_covered && !self.is_conversation_covered(window) {
            self.focus_main(window, cx);
        }
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let closed = if matches!(
            self.over,
            Some(Overlay::Icons(_) | Overlay::List(_) | Overlay::Overview(_))
        ) {
            self.dismiss(window, cx);
            true
        } else if let Some(key) = self.active_key(window).cloned() {
            self.close_tab(&key, window, cx);
            true
        } else {
            let thread = self.at.thread();
            thread.is_some_and(|thread| self.close_subthread_tab(thread, window, cx))
        };
        if closed {
            self.last_tab_closed_at = Some(Instant::now());
        }
        closed
    }

    pub fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let At::Thread(current_thread) = self.at else {
            return;
        };
        let is_narrow = self.is_narrow_workspace(window);
        let Some((_, threads)) = self.thread_row(cx) else {
            return;
        };
        let stops = match is_narrow {
            true => stops_of(current_thread, Some(&self.side.tabs), true),
            false => {
                let stops = threads.into_iter().flat_map(|thread| {
                    let tabs = self.restored_tabs_of(thread, cx);
                    let has_split = tabs.as_ref().is_some_and(Tabs::steps_expanded);
                    stops_of(thread, tabs.as_ref(), has_split)
                });
                stops.collect()
            }
        };
        if stops.len() <= 1 {
            if self.is_right_pane_visible(window) && self.side.tabs.step_split(forward) {
                let stepped_to = self.side.tabs.split_active_key().cloned();
                if let Some(key) = stepped_to.clone() {
                    self.show_card(key, None, window, cx);
                }
                self.split_changed(window, cx);
                if let Some(key) = stepped_to {
                    self.types_in_tab(&key, window, cx);
                }
            }
            return;
        }
        let split = self.shown_split_key(window);
        let split = split.filter(|_| self.is_split_alone(window));
        let shown = self.shown_main_key(window).or(split);
        let is_current = |(thread, key): &(ThreadId, Option<Key>)| {
            *thread == current_thread
                && match (key, shown) {
                    (Some(key), Some(shown)) => is_same_key(key, shown),
                    (key, shown) => key.is_none() && shown.is_none(),
                }
        };
        let current = stops.iter().position(is_current).unwrap_or(0);
        let step = if forward { 1 } else { stops.len() - 1 };
        let (thread, key) = stops[(current + step) % stops.len()].clone();
        let Some(key) = key else {
            return self.step_to_conversation(thread, window, cx);
        };
        if is_narrow {
            return self.select_tab(&key, window, cx);
        }
        let selects = |tabs: &mut Tabs| {
            if tabs.has_main_key(&key) {
                tabs.step_to_main(&key);
            } else {
                tabs.select_split(&key);
                tabs.zoom_split(true);
            }
        };
        self.update_thread_tabs(thread, selects, cx);
        if thread == current_thread {
            self.uses_pane_of(&key, window);
            self.show_card(key.clone(), None, window, cx);
            self.split_changed(window, cx);
            self.types_in_tab(&key, window, cx);
        } else {
            self.go_with_focus(At::Thread(thread), TabFocus::Tab(key), window, cx);
        }
    }

    fn step_to_conversation(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_expanded = {
            let tabs = self.restored_tabs_of(thread, cx);
            tabs.is_some_and(|tabs| tabs.steps_expanded())
        };
        self.select_thread_tab(thread, window, cx);
        if was_expanded && self.side.thread == Some(thread) {
            self.side.tabs.step_to_conversation();
            self.keep_tabs(cx);
        }
    }

    pub fn open_tool(
        &mut self,
        id: &str,
        action: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tool_where(id, action, false, window, cx);
    }

    pub fn open_tool_where(
        &mut self,
        id: &str,
        action: Value,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = self.side.tabs.has_tab(&Key::Tool(id.to_owned()));
        let initial_at = (already_open || !action.is_null()).then_some(action);
        self.open_tool_inner(id, initial_at, expanded, window, cx);
    }

    fn open_tool_inner(
        &mut self,
        id: &str,
        initial_at: Option<Value>,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side.thread.is_none() {
            return;
        }
        self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
        let known = self.side.plugin(id).cloned();
        let plugin = known.unwrap_or_else(|| self.not_heard_of_yet(id, cx));
        if let Some(url) = &plugin.url {
            return self.open_page_where(url, expanded, window, cx);
        }
        let key = Key::Tool(plugin.id.clone());
        let tab = Tab::new(key, &plugin.name, icon_or_puzzle(&plugin.icon));
        self.open_where(tab, initial_at, SplitOpen::Pinned, expanded, window, cx);
    }

    pub fn open_pull_requests_where(
        &mut self,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let pr = listed.and_then(|listed| listed.summary.pr.as_ref());
        match pr.filter(|_| index.state.github_is_off()) {
            Some(pr) => self.open_link(&pr.url.clone(), window, cx),
            None => {
                self.open_tool_inner(PULL_REQUEST_PANEL, Some(Value::Null), expanded, window, cx)
            }
        }
    }

    pub fn open_pull_request(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_pull_request_where(url, false, window, cx);
    }

    pub fn open_pull_request_where(
        &mut self,
        url: &str,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let leads = listed.and_then(|listed| listed.summary.pr.as_ref());
        let has_several = listed.is_some_and(|it| it.summary.pull_requests().nth(1).is_some());
        let is_leading = leads.is_some_and(|pr| pr.url == url);
        let id = PrId::of_url(url).filter(|_| self.has_each_pull_request(cx));
        match id {
            Some(id) if has_several => {
                self.open_tool_where(
                    PULL_REQUEST_PANEL,
                    json!({ "pr": id }),
                    expanded,
                    window,
                    cx,
                );
            }
            _ if is_leading => self.open_pull_requests_where(expanded, window, cx),
            _ => self.open_link(url, window, cx),
        }
    }

    pub fn has_each_pull_request(&self, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let worker = listed.and_then(|listed| index.workers.get(&listed.worker));
        !index.state.github_is_off() && worker.is_some_and(|it| it.threads.follows_several_prs)
    }

    fn not_heard_of_yet(&self, id: &str, cx: &App) -> Plugin {
        let index = &self.hub.read(cx).index;
        let place = place(index, id, None, Inside::Thread);
        let tried = || {
            let its = self.tried(cx).filter(|its| its.extension == id)?;
            let tab = its.tab.as_ref()?;
            Some((tab.name.clone(), tab.icon.clone()))
        };
        let its = place.map(|its| (its.name.clone(), its.icon.clone()));
        let (name, icon) = its.or_else(tried).unwrap_or_else(|| match id {
            TERMINAL => ("Terminal".to_owned(), "terminal".to_owned()),
            PULL_REQUEST_PANEL => ("Pull request".to_owned(), "git-pull-request".to_owned()),
            _ => (sentence(id).trim_end_matches('.').to_owned(), String::new()),
        });
        Plugin {
            id: id.to_owned(),
            name,
            icon,
            ..Plugin::default()
        }
    }

    pub fn open_page(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_page_where(typed, false, window, cx);
    }

    pub(crate) fn read_page(&self, typed: &str, cx: &App) -> Option<String> {
        self.local_host(cx)
            .map_or_else(|| read_url(typed), |host| host.read_url(typed))
    }

    pub fn open_page_where(
        &mut self,
        typed: &str,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(url) = self
            .read_page(typed, cx)
            .filter(|_| self.side.thread.is_some())
        else {
            return;
        };
        let tab = self.side.tab_for(&url);
        self.open_tab_where(tab, expanded, window, cx);
    }

    pub fn open_screen(
        &mut self,
        ScreenRef { by, id }: &ScreenRef,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut open = self.side.on_screen.iter();
        if let Some(its) = open.find(|its| (&its.by, &its.id) == (by, id)) {
            self.open_tab_where(Tab::screen(its), expanded, window, cx);
        }
    }

    pub(super) fn go_to_page_from(
        &mut self,
        from: &Key,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(url), Some(thread)) = (self.read_page(typed, cx), self.side.thread) else {
            return;
        };
        let to = self.side.tab_for(&url);
        let from_id = self
            .cards
            .find_same(&CardId::new(thread, from.clone()))
            .unwrap_or_else(|| CardId::new(thread, from.clone()));
        let to_id = CardId::new(thread, to.key.clone());
        let dest_exists = to_id != from_id && self.side.tabs.has_tab(&to.key);
        if to_id != from_id {
            self.side.tabs.went(&from_id.key, to.clone());
            if dest_exists {
                self.cards.forget(&from_id);
            } else {
                let port = |key: &Key| match key {
                    Key::Page(url) => local_port(url),
                    _ => None,
                };
                if port(&from_id.key) == port(&to.key) {
                    self.cards.rekey(&from_id, to_id.clone());
                } else {
                    self.cards.forget(&from_id);
                }
                if let Some(card) = self.cards.get_mut(&to_id) {
                    card.open_at(json!(url), window, cx);
                }
            }
        } else if let Some(card) = self.cards.get_mut(&to_id) {
            card.open_at(json!(url), window, cx);
        }
        self.split_changed(window, cx);
    }

    pub(super) fn open_block(
        &mut self,
        at: BlockRef,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_block_named(at, None, None, expanded, window, cx);
    }

    pub(super) fn open_block_named(
        &mut self,
        at: BlockRef,
        name: Option<&str>,
        icon: Option<&str>,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let block = self.page.read(cx).block(at).or_else(|| {
            self.card_blocks(cx)
                .into_iter()
                .find_map(|page| page.read(cx).block(at))
        });
        let tab = match block {
            Some(block) => Tab::block(at.seq, at.index, &block),
            None => Tab::new(
                Key::Block {
                    seq: at.seq,
                    index: at.index,
                },
                name.unwrap_or("File"),
                icon.unwrap_or("file"),
            ),
        };
        self.open_tab_where(tab, expanded, window, cx);
    }

    pub(super) fn open_all_things(
        &mut self,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        self.open_tab_where(tab, expanded, window, cx);
    }

    pub(super) fn leave_closed(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            self.clear_suppressed_ambient_for_tab(thread, key, cx);
            self.cards.forget(&CardId::new(thread, key.clone()));
        }
        if let Key::File(path) | Key::Picture(path) = key {
            self.side.file_meta.remove(path);
        }
        let was_alone = self.is_conversation_covered(window);
        if self.side.tabs.close_tab(key).is_none() {
            return;
        }
        self.side.narrow_pane_open &= self.side.tabs.has_split();
        self.split_changed(window, cx);
        if was_alone && !self.is_conversation_covered(window) {
            self.focus_main(window, cx);
        }
    }

    pub(crate) fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.covers_main = self.is_conversation_covered(window);
        self.sync_overview(window, cx);
        self.sync_visible_cards(window, cx);
        self.follow_usage(cx);
        self.follow_space_documents(cx);
        self.follow_info(cx);
        self.see_panel(window, cx);
        cx.notify();
    }

    pub(crate) fn is_in_use_in_another_window(id: &CardId, cx: &App) -> bool {
        let roots = cx
            .windows()
            .into_iter()
            .filter_map(|it| it.downcast::<Root>());
        roots.filter_map(|root| root.read(cx).ok()).any(|root| {
            let shell = root.view().clone().downcast::<Shell>();
            shell.is_ok_and(|shell| is_in_use(&shell.read(cx).cards, id, cx))
        })
    }

    pub(super) fn things_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let newest = ThreadArtifacts::newest(thread);
        let board = &self.hub.read(cx).board;
        let has_started = self.has_started(cx);
        let its = has_started.then(|| newest.clone());
        self.side.newest.are(board, its);
        let is_new = |page: &&Arc<ThingPage>| !Arc::ptr_eq(page, &self.side.things);
        let seen = self.side.newest.without_drawing(&newest);
        let Some(things) = seen.here().filter(is_new).cloned() else {
            return;
        };
        self.side.things = things;
        let cards = &self.cards;
        let is_in_use = |key: &Key| {
            let id = CardId::new(thread, key.clone());
            is_in_use(cards, &id, cx) || Self::is_in_use_in_another_window(&id, cx)
        };
        let replaced = self.side.tabs.arrive(&self.side.things.items, is_in_use);
        for replaced in replaced {
            self.cards.forget(&CardId::new(thread, replaced));
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
    }

    pub(super) fn newest_things(&self) -> Shows<ThingPage> {
        let mut all = self.side.newest.all();
        all.next()
            .map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    pub(crate) fn side_news(&self, cx: &App) -> Vec<Tab> {
        let threads = &self.hub.read(cx).index.threads;
        let Some(listed) = self.side.thread.and_then(|thread| threads.get(&thread)) else {
            return vec![];
        };
        news(listed, &self.side.on_screen, self.tried(cx), |by| {
            self.icon_of_screens(by, cx)
        })
    }

    fn see_tab(&self, key: &Key, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            let tried = self.tried(cx).cloned();
            self.hub
                .update(cx, |hub, cx| hub.see(thread, key, tried.as_ref(), cx));
        }
    }

    pub fn see_panel(&self, window: &Window, cx: &mut Context<Self>) {
        let showing_thread = !self.shows_trouble
            && !self.is_covered(cx)
            && self.side.thread.is_some()
            && self.at.thread() == self.side.thread;
        if !showing_thread || !window.is_window_active() {
            return;
        }
        let keys: Vec<_> = self.shown_keys(window).into_iter().cloned().collect();
        for key in keys
            .iter()
            .filter(|key| **key != Key::Overview && key.subthread().is_none())
        {
            self.see_tab(key, cx);
        }
    }

    pub(super) fn shut_whats_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gone_tools: Vec<Key> = {
            let hub = self.hub.read(cx);
            if hub.status != Status::Online || needs_a_newer_gateway(&hub.index) {
                return;
            }
            let tried = match (self.trying(cx), self.tried(cx)) {
                (Some(_), None) => Tried::NotKnownYet,
                (_, tried) => Tried::Is(tried.map(|its| its.extension.as_str())),
            };
            let now = self.side.panels();
            let tabs = now.here().filter(|there| {
                let is_all = self.side.panels.all().all(|its| its.of().only.is_none());
                is_all && now.is() == Fresh::Now && !there.is_away
            });
            let Some(thread) = self.side.thread else {
                return;
            };
            let mut gone: Vec<Key> = self
                .cards
                .iter()
                .filter(|(id, _)| id.thread == Some(thread))
                .filter_map(|(id, _)| {
                    let tool = id.key.tool()?;
                    is_gone(&hub.index, &tried, tabs.map(|it| &**it), (thread, tool))
                        .then(|| id.key.clone())
                })
                .collect();
            for key in self.side.tabs.all().map(|tab| &tab.key) {
                if key.tool().is_some_and(|id| {
                    is_gone(&hub.index, &tried, tabs.map(|it| &**it), (thread, id))
                }) && !gone.contains(key)
                {
                    gone.push(key.clone());
                }
            }
            gone
        };
        for key in gone_tools {
            self.leave_closed(&key, window, cx);
        }
    }
}

enum Tried<'a> {
    NotKnownYet,
    Is(Option<&'a str>),
}

fn is_gone(
    index: &Index,
    tried: &Tried,
    there: Option<&Panels>,
    (thread, id): (ThreadId, &str),
) -> bool {
    let is_an_extension = is_own(id) || index.state.has_extension(id);
    match tried {
        _ if !is_an_extension => {
            there.is_some_and(|there| there.tabs.iter().all(|tab| tab.id != id))
        }
        Tried::NotKnownYet if is_own(id) => false,
        Tried::Is(Some(tried)) if *tried == id => false,
        _ => place(index, id, None, Inside::Thread).is_none() || !is_in_thread(index, thread, id),
    }
}

fn stops_of(
    thread: ThreadId,
    tabs: Option<&Tabs>,
    has_split: bool,
) -> Vec<(ThreadId, Option<Key>)> {
    let keys = tabs.into_iter().flat_map(|tabs| {
        let split = tabs.split.iter().filter(move |_| has_split);
        tabs.main.iter().chain(split)
    });
    let tabs = keys.map(|tab| (thread, Some(tab.key.clone())));
    std::iter::once((thread, None)).chain(tabs).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::views::Place;
    use meh_proto::extension::{InstalledExtension, Package};
    use std::prelude::v1::test;

    #[cfg(target_os = "linux")]
    impl Shell {
        fn expanded_key(&self) -> Option<Key> {
            let is_expanded = self.is_split_expanded();
            let key = is_expanded.then(|| self.side.tabs.split_active_key());
            key.flatten().cloned()
        }
    }

    fn index(there: &[&str], kept: &[&str]) -> Index {
        let mut index = Index::default();
        for id in kept {
            let kept = InstalledExtension::without_files(&Package::new("{}", ""));
            index.state.extensions.insert((*id).to_owned(), kept);
        }
        let places = there.iter().map(|id| Place {
            extension: (*id).to_owned(),
            page: None,
            inside: Inside::Thread,
            name: (*id).to_owned(),
            icon: String::new(),
            picture: None,
            from: "a".to_owned(),
            opens: vec![],
        });
        index.views = Some(places.collect());
        index
    }

    #[test]
    fn a_tab_goes_with_its_extension_unless_its_being_tried() {
        let index = index(&["notes"], &["notes", "own:toy"]);
        let thread = ThreadId::made_at(1);
        let nobody = Tried::Is(None);
        assert!(!is_gone(&index, &nobody, None, (thread, "notes")));
        assert!(
            is_gone(&index, &nobody, None, (thread, "own:toy")),
            "it's off"
        );
        assert!(
            is_gone(&index, &nobody, None, (thread, "own:other")),
            "it's removed"
        );
        let tried = Tried::Is(Some("own:toy"));
        assert!(!is_gone(&index, &tried, None, (thread, "own:toy")));
        assert!(is_gone(&index, &tried, None, (thread, "own:other")));
        assert!(!is_gone(
            &index,
            &Tried::NotKnownYet,
            None,
            (thread, "own:toy")
        ));
    }

    #[test]
    fn one_of_mehs_own_goes_only_when_the_device_says_it_isnt_there() {
        let index = index(&[], &[]);
        let thread = ThreadId::made_at(1);
        let there = Panels {
            tabs: vec![Plugin {
                id: TERMINAL.to_owned(),
                ..Plugin::default()
            }],
            ..Panels::default()
        };
        let nobody = Tried::Is(None);
        assert!(!is_gone(&index, &nobody, None, (thread, "preview")));
        assert!(is_gone(&index, &nobody, Some(&there), (thread, "preview")));
        assert!(!is_gone(&index, &nobody, Some(&there), (thread, TERMINAL)));
    }

    #[test]
    fn space_extension_tabs_follow_linked_project_resources_and_skip_changes() {
        use meh_link::{
            api::{Listed, SpaceSummary},
            shared::{Project, ProjectScope, SignedIn},
        };
        use meh_proto::{
            extension::ExtensionId,
            id::{DeviceId, ProfileId, ProjectId, SpaceId},
            thread::ThreadTarget,
        };

        let mut index = index(&["dibs", "graph", "changes"], &[]);
        let project = ProjectId::made_at(1);
        let space = SpaceId::made_at(2);
        let thread = ThreadId::made_at(3);
        index.state.projects.insert(
            project,
            Project {
                name: "api".into(),
                remote: Some("github.com/acme/api".into()),
                ..Project::default()
            },
        );
        index.spaces.insert(
            space,
            SpaceSummary {
                thread_id: thread,
                owner_device_id: DeviceId::made_at(4),
                name: "Launch".into(),
                group: None,
                icon: None,
                linked_projects: [project].into(),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting: false,
                memory_hash: None,
                files_rev: 0,
            },
        );
        index.state.spaces = meh_link::api::spaces::refs(&index.spaces);
        let summary = meh_testing::thread_summary("Launch", ProfileId::made_at(1), 1);
        index.threads.insert(
            thread,
            Listed::new(DeviceId::made_at(4), ThreadTarget::Space(space), summary),
        );
        let account = json!({
            "authorize": "https://dibs.example/a",
            "token": "https://dibs.example/t",
            "client": "meh",
            "hosts": {"dibs.example": "Bearer"}
        });
        for (id, manifest) in [
            (
                "dibs",
                json!({"name": "dibs", "extensions": {"tools.meh": {
                    "api": 21, "name": "dibs", "opt_in": true,
                    "panel": {"name": "dibs", "icon": "armchair"},
                    "resources": {"board": "dibs://board/{repository}"},
                    "account": account
                }}}),
            ),
            (
                "graph",
                json!({"name": "graph", "extensions": {"tools.meh": {
                    "api": 17, "panel": {"name": "Graph", "icon": "network"}
                }}}),
            ),
            (
                "changes",
                json!({"name": "changes", "extensions": {"tools.meh": {
                    "api": 11, "scopes": {"changes": true},
                    "panel": {"name": "Changes", "icon": "diff"}
                }}}),
            ),
        ] {
            index.state.extensions.insert(
                id.to_owned(),
                InstalledExtension::without_files(&Package::new(manifest.to_string(), "")),
            );
        }
        let dibs_id: ExtensionId = "dibs".parse().unwrap();
        index.state.accounts.insert(
            dibs_id,
            SignedIn {
                installation: None,
                since_ms: 1,
                is_over: false,
            },
        );
        let only_project: ProjectScope =
            serde_json::from_value(json!({"project": project})).unwrap();
        index
            .state
            .extensions_used_in
            .insert("dibs".to_owned(), only_project);

        let nobody = Tried::Is(None);
        assert!(!is_gone(&index, &nobody, None, (thread, "dibs")));
        assert!(!is_gone(&index, &nobody, None, (thread, "graph")));
        assert!(is_gone(&index, &nobody, None, (thread, "changes")));

        index
            .spaces
            .get_mut(&space)
            .unwrap()
            .linked_projects
            .clear();
        index.state.spaces = meh_link::api::spaces::refs(&index.spaces);
        assert!(is_gone(&index, &nobody, None, (thread, "dibs")));
        assert!(!is_gone(&index, &nobody, None, (thread, "graph")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn returning_to_a_thread_restores_its_active_tab() {
        use crate::linux::mock_shell::{draws, runs_in_a_window, until};
        use meh_client_mock::Scenario;

        runs_in_a_window(
            "panel::tabs::tests::returning_to_a_thread_restores_its_active_tab",
            Scenario::default(),
            async |shell, window, cx| {
                let (root, sub, other) = until(cx, "threads with a subthread", |cx| {
                    let index = &shell.read(cx).hub.read(cx).index;
                    let (&sub, _) = index
                        .threads
                        .iter()
                        .find(|(_, its)| its.summary.parent.is_some())?;
                    let root = root_of(index, sub);
                    let (&other, _) = index.threads.iter().find(|(id, its)| {
                        **id != root
                            && root_of(index, **id) == **id
                            && !its.summary.has_expired()
                            && its.summary.archived.is_none()
                    })?;
                    Some((root, sub, other))
                })
                .await;

                fn run(
                    shell: &Entity<Shell>,
                    window: AnyWindowHandle,
                    cx: &mut AsyncApp,
                    f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
                ) {
                    let shell = shell.clone();
                    window
                        .update(cx, |_, window, cx| {
                            shell.update(cx, |shell, cx| f(shell, window, cx));
                        })
                        .unwrap();
                }

                let changes = Key::Tool("changes".to_owned());
                let files = Key::Tool("files".to_owned());

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(root), window, cx);
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                });
                draws(2, window, cx).await;
                let (at, expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.expanded_key())
                });
                assert_eq!(at, At::Thread(root));
                assert_eq!(expanded, Some(changes.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(other), window, cx);
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.expanded_key())
                });
                assert_eq!(at, At::Thread(root));
                assert_eq!(expanded, Some(changes.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.shows_trouble = true;
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (shows_trouble, expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.shows_trouble, s.expanded_key())
                });
                assert!(!shows_trouble);
                assert_eq!(expanded, Some(changes.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let expanded = cx.update(|cx| shell.read(cx).expanded_key());
                assert_eq!(
                    expanded,
                    Some(changes.clone()),
                    "re-entering via go keeps the tab expanded"
                );

                run(&shell, window, cx, |shell, window, cx| {
                    shell.show_conversation(window, cx);
                    let on_screen = shell.thread_on_screen(cx);
                    assert_eq!(on_screen, Some(root));
                    shell.hub.update(cx, |hub, _| {
                        hub.you.shows(on_screen, std::time::Instant::now());
                    });
                });
                draws(2, window, cx).await;
                let (is_expanded, has_chosen) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_expanded(),
                        s.hub
                            .read(cx)
                            .you
                            .says_in(std::time::Instant::now())
                            .is_some(),
                    )
                });
                assert!(!is_expanded);
                assert!(has_chosen);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(sub), window, cx);
                    shell.open_tool_where("files", Value::Null, true, window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.expanded_key())
                });
                assert_eq!(at, At::Thread(sub));
                assert_eq!(expanded, Some(files.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.select_thread_tab(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, is_expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_split_expanded())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!is_expanded);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(sub), window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.set_goal(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, is_expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_split_expanded())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!is_expanded);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.go_to_conversation(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, is_expanded) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_split_expanded())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!is_expanded);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.close_tab(&changes, window, cx);
                    shell.open_tool_where("files", Value::Null, false, window, cx);
                    assert!(shell.side.tabs.has_split_key(&files));
                    assert!(!shell.side.tabs.is_preview(&files), "tools open pinned");
                    assert!(shell.is_right_pane_open());
                    let doc = Tab::file("readme.md", meh_proto::cards::Kind::Code, None);
                    let doc_key = doc.key.clone();
                    shell.open_tab_where(doc, false, window, cx);
                    assert!(
                        shell.side.tabs.is_preview(&doc_key),
                        "passive files open in preview slot"
                    );
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                    assert!(shell.is_split_expanded());
                    shell.handle_card_event(&crate::cards::CardEvent::PageUsed, window, cx);
                    assert!(
                        shell.side.tabs.is_preview(&doc_key),
                        "using one tab must not pin the preview of another"
                    );
                    shell.close_tab(&changes, window, cx);
                    shell.restore_split(window, cx);
                    assert!(shell.side.tabs.has_split_key(&doc_key));
                    assert!(!shell.is_split_expanded());
                    shell.select_tab(&doc_key, window, cx);
                    shell.go(At::Thread(sub), window, cx);
                    shell.select_thread_tab(root, window, cx);
                });
                draws(2, window, cx).await;
                let (active_after_sub, right_open_after_sub) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.side.tabs.split_active_key().cloned(),
                        s.is_right_pane_open(),
                    )
                });
                assert_eq!(
                    active_after_sub,
                    Some(Key::File("readme.md".to_owned())),
                    "visiting a subthread preserves the root thread's active split tab"
                );
                assert!(
                    right_open_after_sub,
                    "returning to a thread with an active split tab keeps the right pane open"
                );

                run(&shell, window, cx, |shell, window, cx| {
                    let file = |name| Tab::file(name, meh_proto::cards::Kind::Code, None);
                    shell.open_tab_where(file("preview.md"), false, window, cx);
                    for name in ["first.md", "second.md"] {
                        shell.open_tab_where(file(name), true, window, cx);
                    }
                    for name in ["preview.md", "first.md", "second.md"] {
                        let key = file(name).key;
                        assert!(shell.side.tabs.has_split_key(&key), "{name} stays open");
                    }
                });

                run(&shell, window, cx, |shell, _, cx| {
                    let terminal = Key::Tool(TERMINAL.to_owned());
                    let page = Key::Page("https://example.com".to_owned());
                    assert!(shell.card_trouble(&terminal, cx).is_none());
                    assert!(shell.card_trouble(&page, cx).is_none());
                });
            },
        );
    }

    #[test]
    fn a_page_on_a_device_belongs_to_its_own_thread() {
        let page = |url: &str| Key::Page(url.to_owned());
        assert!(!is_cross_thread_shared_key(&page("http://localhost:5173/")));
        assert!(is_cross_thread_shared_key(&page("https://acme.dev/")));
    }
}
