use super::{Side, TERMINAL};
use crate::{
    app_state::{AppState, Status},
    panel::subthreads::AllSubthreads,
    shell::{At, Shell},
    ui::sentence,
};
use gpui_kit::*;
use meh_client::{
    cards::CardId,
    overview::icon_or_puzzle,
    query::{Fresh, LiveQuery, Shows},
    tabs::{
        Key, NarrowTab, OpenedIn, RowTab, SpacePanel, SplitOpen, Tab, Tabs, is_passive_preview,
        is_same_key, local_port, narrow_row_entries, news, read_url, root_of, row_entries,
        step_row,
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

pub(crate) enum ExistingSiblingTab {
    Main(RowTab),
    Split { owner: ThreadId, key: Key },
}

fn is_cross_thread_shared_key(key: &Key) -> bool {
    match key {
        Key::Artifact(_)
        | Key::Automation(_)
        | Key::Space(_)
        | Key::Page(_)
        | Key::PullRequest(_) => true,
        Key::File(path) | Key::Picture(path) => path.trim().starts_with('/'),
        _ => false,
    }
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
        let split_things = self
            .side
            .tabs
            .split
            .iter()
            .find(|tab| tab.key == Key::Things)
            .cloned();
        let main_things = self
            .side
            .tabs
            .main
            .iter()
            .find(|tab| tab.key == Key::Things)
            .cloned();
        self.side.tabs.split = next.split;
        if let Some(things) = split_things {
            self.side.tabs.split.push(things);
        }
        self.side.tabs.main = next.main;
        if let Some(things) = main_things {
            self.side.tabs.main.push(things);
        }
        self.side.tabs.subthreads = next.subthreads;
        self.side.tabs.preview = next.preview;
        let split_closed = self
            .side
            .tabs
            .split_at
            .as_ref()
            .is_some_and(|at| !self.side.tabs.has_split_key(at));
        if split_closed {
            self.side.tabs.split_at = self.side.tabs.split.first().map(|t| t.key.clone());
        }
        let main_closed = self
            .side
            .tabs
            .main_at
            .as_ref()
            .is_some_and(|at| !self.side.tabs.has_main(at));
        if main_closed {
            self.side.tabs.main_at = None;
        }
        if !self.side.tabs.has_split() {
            self.side.temp_right_open = false;
        }
        if split_closed && self.side.tabs.split_active_key().is_none() {
            self.side.narrow_pane_open = false;
        }
        if split_closed || main_closed {
            self.side.covers_main = self.is_side_alone(window);
            self.show_tab(window, cx);
            self.see_if_its_front(window, cx);
            if !self.is_side_alone(window) {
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

    pub(crate) fn row_tabs(&self, cx: &App) -> Option<(ThreadId, Vec<RowTab>)> {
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
        let entries = row_entries(
            root,
            root_tabs,
            |id| self.tabs_of_thread(id, hub),
            |id| index.threads.contains_key(&id) && root_of(index, id) == root,
        );
        Some((root, entries))
    }

    pub(crate) fn current_row_tab(&self) -> Option<RowTab> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        if let Some(tab) = self.side.tabs.main_current() {
            return Some(RowTab::Item {
                owner: thread,
                key: tab.key.clone(),
            });
        }
        Some(RowTab::Thread(thread))
    }

    pub(crate) fn select_row_tab(
        &mut self,
        target: RowTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            RowTab::Thread(thread) => {
                if self.at == At::Thread(thread) {
                    self.select_main_tab(None, window, cx);
                } else {
                    self.go_to_conversation(thread, window, cx);
                }
            }
            RowTab::Item { owner, key } => {
                if self.at == At::Thread(owner) {
                    self.select_main_tab(Some(key), window, cx);
                } else {
                    self.go_with_main_key(owner, key, window, cx);
                }
            }
        }
    }

    pub(crate) fn close_row_tab(
        &mut self,
        target: &RowTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match target {
            RowTab::Item { owner, key } => {
                if self.side.thread == Some(*owner) {
                    let had = self.side.tabs.has_main(key);
                    self.close_main_tab(key, window, cx);
                    had
                } else {
                    self.clear_suppressed_ambient_for_tab(*owner, key, cx);
                    let removed =
                        self.update_thread_tabs(*owner, |tabs| tabs.close_main(key).is_some(), cx);
                    if removed {
                        cx.notify();
                    }
                    removed
                }
            }
            RowTab::Thread(sub) => {
                let root = root_of(&self.hub.read(cx).index, *sub);
                if root == *sub {
                    return false;
                }
                let removed = self.update_thread_tabs(root, |tabs| tabs.close_subthread(*sub), cx);
                if self.at == At::Thread(*sub) {
                    self.return_to_without_back(
                        At::Thread(root),
                        |at| *at == At::Thread(*sub),
                        window,
                        cx,
                    );
                    return true;
                }
                if removed {
                    cx.notify();
                }
                removed
            }
        }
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
    ) -> Option<ExistingSiblingTab> {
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
            let Some(tabs) = self.tabs_of_thread(owner, hub) else {
                continue;
            };
            if let Some(tab) = tabs.main.iter().find(|t| is_same_key(&t.key, key)) {
                return Some(ExistingSiblingTab::Main(RowTab::Item {
                    owner,
                    key: tab.key.clone(),
                }));
            }
            if let Some(tab) = tabs.split.iter().find(|t| is_same_key(&t.key, key)) {
                return Some(ExistingSiblingTab::Split {
                    owner,
                    key: tab.key.clone(),
                });
            }
        }
        None
    }

    pub(crate) fn existing_sibling_tab(&self, key: &Key, cx: &App) -> Option<ExistingSiblingTab> {
        let current = self.side.thread?;
        self.existing_tab_in_family(current, key, Some(current), cx)
    }

    pub(crate) fn activate_sibling_tab(
        &mut self,
        existing: ExistingSiblingTab,
        initial_at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_card = match existing {
            ExistingSiblingTab::Main(row) => {
                let id = match &row {
                    RowTab::Item { owner, key } => Some(CardId::new(*owner, key.clone())),
                    RowTab::Thread(_) => None,
                };
                self.select_row_tab(row, window, cx);
                id
            }
            ExistingSiblingTab::Split { owner, key } => {
                let id = CardId::new(owner, key.clone());
                self.go_to_conversation(owner, window, cx);
                self.select_split_tab(&key, window, cx);
                Some(id)
            }
        };
        if let (Some(id), Some(at)) = (target_card, initial_at)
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
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !in_tab {
            if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
                self.activate_sibling_tab(existing, initial_at, window, cx);
                return;
            }
            if self.side.tabs.has_main(&tab.key) {
                self.open_main_tab_at(tab, initial_at, window, cx);
                return;
            }
            if self.side.tabs.has_split_key(&tab.key) {
                self.open_split_tab_at(tab, initial_at, mode, window, cx);
                return;
            }
        }
        if in_tab || self.is_on_main_tab() {
            self.open_main_tab_at(tab, initial_at, window, cx);
        } else {
            self.open_split_tab_at(tab, initial_at, mode, window, cx);
        }
    }

    pub(crate) fn open_tab_where(
        &mut self,
        tab: Tab,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = default_split_mode(&tab.key);
        self.open_where(tab, None, mode, in_tab, window, cx);
    }

    pub(crate) fn go_and_open_in_split(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.hub.read(cx).shut_out().is_some() {
            return;
        }
        let key = tab.key.clone();
        if !self.is_there(At::Thread(thread), cx) {
            self.go_and_open(thread, tab, false, window, cx);
            return;
        }
        let same_family = self.side.thread.is_some_and(|cur| {
            let index = &self.hub.read(cx).index;
            root_of(index, cur) == root_of(index, thread)
        });
        if !self.shows_trouble && same_family {
            if self.side.tabs.has_main(&key) {
                self.move_main_tab_to_split(&key, None, window, cx);
                return;
            }
            if self.side.tabs.has_split_key(&key) {
                self.open_split_tab(tab, SplitOpen::Pinned, window, cx);
                return;
            }
        }
        let target = match self.existing_tab_in_family(thread, &key, None, cx) {
            Some(ExistingSiblingTab::Main(RowTab::Item { owner, .. }))
            | Some(ExistingSiblingTab::Split { owner, .. }) => owner,
            _ => thread,
        };
        if self.at != At::Thread(target) || self.shows_trouble {
            self.go_to_conversation(target, window, cx);
        }
        if self.side.thread != Some(target) {
            return;
        }
        if self.side.tabs.has_main(&key) {
            self.move_main_tab_to_split(&key, None, window, cx);
            return;
        }
        self.open_split_tab(tab, SplitOpen::Pinned, window, cx);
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
        if self.is_on_main_tab()
            || self.is_narrow_workspace(window)
            || self.side.tabs.has_main(&tab.key)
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
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_space_document_at(panel, edit, false, in_tab, window, cx);
    }

    pub(crate) fn open_space_document_at(
        &mut self,
        panel: SpacePanel,
        edit: bool,
        preview: bool,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = Some(json!({ "edit": edit, "preview": preview }));
        self.open_where(
            Tab::space(panel),
            initial,
            SplitOpen::Pinned,
            in_tab,
            window,
            cx,
        );
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn open_space_files(
        &mut self,
        path: Option<String>,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_space_files_at(path, None, in_tab, window, cx);
    }

    pub(crate) fn open_space_files_at(
        &mut self,
        path: Option<String>,
        lines: Option<(u32, u32)>,
        in_tab: bool,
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
            in_tab,
            window,
            cx,
        );
    }

    fn open_main_tab_at(
        &mut self,
        tab: Tab,
        initial_at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
            match existing {
                ExistingSiblingTab::Main(_) => {
                    self.activate_sibling_tab(existing, initial_at, window, cx);
                    return;
                }
                ExistingSiblingTab::Split { owner, key } => {
                    self.update_thread_tabs(owner, |tabs| drop(tabs.move_split_to_main(&key)), cx);
                    self.go_with_main_key(owner, key.clone(), window, cx);
                    if let Some(at) = initial_at
                        && let Some(card) = self.cards.get_mut(&CardId::new(owner, key))
                    {
                        card.open_at(at, window, cx);
                    }
                    return;
                }
            }
        }
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        let key = self.side.tabs.open_in_main(tab);
        if !self.side.tabs.has_split() {
            self.side.temp_right_open = false;
            self.side.narrow_pane_open = false;
        }
        if let Some(thread) = self.side.thread {
            let id = CardId::new(thread, key);
            self.ensure_card(&id, initial_at, false, window, cx);
            if let Some(card) = self.cards.get_mut(&id) {
                card.set_quiet(false, cx);
            }
        }
        self.let_go_of_page(cx);
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
    }

    fn open_split_tab_at(
        &mut self,
        tab: Tab,
        initial_at: Option<Value>,
        mode: SplitOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self.existing_sibling_tab(&tab.key, cx) {
            self.activate_sibling_tab(existing, initial_at, window, cx);
            return;
        }
        let was_on_main = self.is_on_main_tab();
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        let narrow = self.is_narrow_workspace(window);
        let opened = self.side.tabs.open_split(tab, mode);
        match opened {
            OpenedIn::Main(key) => {
                if let Some(thread) = self.side.thread {
                    let id = CardId::new(thread, key);
                    self.ensure_card(&id, initial_at, false, window, cx);
                    if let Some(card) = self.cards.get_mut(&id) {
                        card.set_quiet(false, cx);
                    }
                }
                self.let_go_of_page(cx);
            }
            OpenedIn::Split(key) => {
                if !self.kept.panel_open {
                    self.side.temp_right_open = true;
                }
                if narrow {
                    self.side.narrow_pane_open = true;
                }
                if let Some(thread) = self.side.thread {
                    let id = CardId::new(thread, key);
                    self.ensure_card(&id, initial_at, false, window, cx);
                    if let Some(card) = self.cards.get_mut(&id) {
                        card.set_quiet(false, cx);
                    }
                }
                if self.is_side_alone(window) {
                    self.let_go_of_page(cx);
                }
            }
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if was_on_main && !self.is_side_alone(window) {
            self.read_open(window, cx);
        }
    }

    pub(crate) fn open_tab_in(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side.thread == Some(thread) {
            self.open_tab_where(tab, in_tab, window, cx);
        }
    }

    pub fn select_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        self.side.tabs.select_split(None);
        if self.is_narrow_workspace(window) {
            self.side.narrow_pane_open = true;
            self.let_go_of_page(cx);
        } else if !self.kept.panel_open && !self.side.temp_right_open {
            self.keep(cx, |kept| kept.panel_open = true);
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_side_alone(window) {
            self.read_open(window, cx);
        }
    }

    pub fn select_split_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let narrow = self.is_narrow_workspace(window);
        let changed = self.side.tabs.select_split(Some(key));
        let flipped_narrow = narrow && !self.side.narrow_pane_open;
        let opened_right = !narrow && !self.is_right_pane_open();
        if !self.kept.panel_open {
            self.side.temp_right_open = true;
        }
        if narrow {
            self.side.narrow_pane_open = true;
        }
        if !changed && !flipped_narrow && !opened_right {
            return;
        }
        if self.is_side_alone(window) {
            self.let_go_of_page(cx);
        }
        self.keep_tabs(cx);
        if let Some(thread) = self.side.thread
            && let Some(key) = self.side.tabs.split_active_key().cloned()
        {
            let id = CardId::new(thread, key);
            self.ensure_card(&id, None, false, window, cx);
            if let Some(card) = self.cards.get_mut(&id) {
                card.set_quiet(false, cx);
            }
        }
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
    }

    pub fn select_main_tab(
        &mut self,
        key: Option<Key>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_narrow_panel = self.side.narrow_pane_open;
        let changed = self.side.tabs.select_main(key.clone());
        if key.is_none() {
            self.side.narrow_pane_open = false;
        }
        if !changed && (key.is_some() || !was_narrow_panel) {
            return;
        }
        if key.is_some() {
            self.let_go_of_page(cx);
            if let Some(thread) = self.side.thread
                && let Some(active) = self.side.tabs.main_current()
            {
                let id = CardId::new(thread, active.key.clone());
                self.ensure_card(&id, None, false, window, cx);
                if let Some(card) = self.cards.get_mut(&id) {
                    card.set_quiet(false, cx);
                }
            }
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_side_alone(window) {
            self.read_open(window, cx);
            self.focus_main(window, cx);
        }
    }

    pub fn show_narrow_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_main = self.side.tabs.select_main(None);
        let was_narrow = std::mem::replace(&mut self.side.narrow_pane_open, false);
        if !was_narrow && !was_main {
            return;
        }
        if was_main {
            self.keep_tabs(cx);
        }
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        self.read_open(window, cx);
        self.focus_main(window, cx);
    }

    pub fn pin_preview_tab(&mut self, key: &Key, cx: &mut Context<Self>) {
        if self.side.tabs.pin_preview(key) {
            self.keep_tabs(cx);
            cx.notify();
        }
    }

    pub fn pin_active_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.side.tabs.split_active_key().cloned() {
            self.pin_preview_tab(&key, cx);
        }
    }

    pub fn move_split_to_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let Some(moved) = self.side.tabs.move_split_to_main(key) else {
            return;
        };
        if !self.side.tabs.has_split() {
            self.side.temp_right_open = false;
            self.side.narrow_pane_open = false;
        }
        if let Some(thread) = self.side.thread {
            let id = CardId::new(thread, moved);
            self.ensure_card(&id, None, false, window, cx);
            if let Some(card) = self.cards.get_mut(&id) {
                card.set_in_tab(true, cx);
            }
        }
        self.let_go_of_page(cx);
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
    }

    pub fn move_main_tab_to_split(
        &mut self,
        key: &Key,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(moved) = self.side.tabs.move_main_to_split(key, at) else {
            return;
        };
        let narrow = self.is_narrow_workspace(window);
        if !self.kept.panel_open {
            self.side.temp_right_open = true;
        }
        if narrow {
            self.side.narrow_pane_open = true;
        }
        if let Some(thread) = self.side.thread {
            let id = CardId::new(thread, moved);
            self.ensure_card(&id, None, false, window, cx);
            if let Some(card) = self.cards.get_mut(&id) {
                card.set_in_tab(narrow, cx);
            }
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_side_alone(window) {
            self.read_open(window, cx);
        }
    }

    pub fn close_split_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            self.clear_suppressed_ambient_for_tab(thread, key, cx);
        }
        if self.side.tabs.close_split(key).is_none() {
            return;
        }
        if !self.side.tabs.has_split() {
            self.side.temp_right_open = false;
            self.side.narrow_pane_open = false;
        }
        self.let_go_of_page(cx);
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_side_alone(window) {
            self.read_open(window, cx);
        }
    }

    pub fn close_main_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            self.clear_suppressed_ambient_for_tab(thread, key, cx);
        }
        let was_active = self
            .side
            .tabs
            .main_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, key));
        if self.side.tabs.close_main(key).is_none() {
            return;
        }
        if was_active {
            self.side.narrow_pane_open = false;
        }
        self.let_go_of_page(cx);
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_side_alone(window) {
            self.read_open(window, cx);
            if was_active {
                self.focus_main(window, cx);
            }
        }
    }

    pub fn select_tab(&mut self, key: Option<Key>, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            Some(key) if self.side.tabs.has_main(&key) => {
                self.select_main_tab(Some(key), window, cx);
            }
            Some(key) => {
                self.select_split_tab(&key, window, cx);
            }
            None => {
                self.select_main_tab(None, window, cx);
            }
        }
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_on_main_tab()
            && let Some(key) = self.side.tabs.main_at.clone()
        {
            self.close_main_tab(&key, window, cx);
            self.last_tab_closed_at = Some(Instant::now());
            return true;
        }
        if self.is_narrow_workspace(window) {
            if let Some(key) = self.narrow_split_key().cloned() {
                self.close_split_tab(&key, window, cx);
                self.last_tab_closed_at = Some(Instant::now());
                return true;
            }
            if self.is_narrow_overview() {
                self.show_narrow_chat(window, cx);
                self.last_tab_closed_at = Some(Instant::now());
                return true;
            }
        }
        if self.is_right_pane_visible(window)
            && let Some(key) = self.side.tabs.split_active_key().cloned()
        {
            self.close_split_tab(&key, window, cx);
            self.last_tab_closed_at = Some(Instant::now());
            return true;
        }
        if let At::Thread(thread) = self.at
            && root_of(&self.hub.read(cx).index, thread) != thread
        {
            let closed = self.close_row_tab(&RowTab::Thread(thread), window, cx);
            if closed {
                self.last_tab_closed_at = Some(Instant::now());
            }
            return closed;
        }
        if self.is_right_pane_visible(window) {
            self.close_right_pane(window, cx);
            self.last_tab_closed_at = Some(Instant::now());
            return true;
        }
        false
    }

    pub fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let At::Thread(current_thread) = self.at else {
            return;
        };
        if self.is_narrow_workspace(window) {
            let narrow = {
                let hub = self.hub.read(cx);
                let index = &hub.index;
                if !index.threads.contains_key(&current_thread) {
                    return;
                }
                let root = root_of(index, current_thread);
                let empty = Tabs::default();
                let root_tabs = self.tabs_of_thread(root, hub).unwrap_or(&empty);
                narrow_row_entries(root, current_thread, root_tabs, &self.side.tabs, |id| {
                    index.threads.contains_key(&id) && root_of(index, id) == root
                })
            };
            if narrow.tabs.len() <= 1 {
                return;
            }
            let current_pos = if let Some(main_tab) = self.side.tabs.main_current() {
                narrow.tabs.iter().position(
                    |t| matches!(t, NarrowTab::MainItem(k) if is_same_key(k, &main_tab.key)),
                )
            } else if !self.side.narrow_pane_open {
                Some(0)
            } else if let Some(key) = self.side.tabs.split_active_key() {
                narrow
                    .tabs
                    .iter()
                    .position(|t| matches!(t, NarrowTab::SplitItem(k) if is_same_key(k, key)))
            } else {
                Some(1)
            }
            .unwrap_or(0);
            let next_pos = if forward {
                (current_pos + 1) % narrow.tabs.len()
            } else {
                (current_pos + narrow.tabs.len() - 1) % narrow.tabs.len()
            };
            match &narrow.tabs[next_pos] {
                NarrowTab::Thread(_) => self.show_narrow_chat(window, cx),
                NarrowTab::Overview => self.select_overview(window, cx),
                NarrowTab::SplitItem(key) => self.select_split_tab(key, window, cx),
                NarrowTab::MainItem(key) => self.select_main_tab(Some(key.clone()), window, cx),
            }
            return;
        }
        let Some((_, entries)) = self.row_tabs(cx) else {
            return;
        };
        if entries.len() <= 1 {
            if self.is_right_pane_visible(window) && self.side.tabs.step_split(forward) {
                self.keep_tabs(cx);
                if let Some(id) = self.split_card_id() {
                    self.ensure_card(&id, None, false, window, cx);
                }
                self.show_tab(window, cx);
                self.see_if_its_front(window, cx);
            }
            return;
        }
        let Some(current) = self.current_row_tab() else {
            return;
        };
        if let Some(next) = step_row(&entries, &current, forward) {
            self.select_row_tab(next, window, cx);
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

    pub fn open_tool_pinned(
        &mut self,
        id: &str,
        action: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = self.side.tabs.has_any(&Key::Tool(id.to_owned()));
        let initial_at = (already_open || !action.is_null()).then_some(action);
        self.open_tool_inner(id, initial_at, false, window, cx);
    }

    pub fn open_tool_where(
        &mut self,
        id: &str,
        action: Value,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = self.side.tabs.has_any(&Key::Tool(id.to_owned()));
        let initial_at = (already_open || !action.is_null()).then_some(action);
        self.open_tool_inner(id, initial_at, in_tab, window, cx);
    }

    fn open_tool_inner(
        &mut self,
        id: &str,
        initial_at: Option<Value>,
        in_tab: bool,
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
            return self.open_page_where(url, in_tab, window, cx);
        }
        let key = Key::Tool(plugin.id.clone());
        let tab = Tab::new(key, &plugin.name, icon_or_puzzle(&plugin.icon));
        self.open_where(tab, initial_at, SplitOpen::Pinned, in_tab, window, cx);
    }

    pub fn open_pull_requests_where(
        &mut self,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let pr = listed.and_then(|listed| listed.summary.pr.as_ref());
        match pr.filter(|_| index.state.github_is_off()) {
            Some(pr) => self.open_link(&pr.url.clone(), window, cx),
            None => self.open_tool_inner(PULL_REQUEST_PANEL, Some(Value::Null), in_tab, window, cx),
        }
    }

    pub fn open_pull_request(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_pull_request_where(url, false, window, cx);
    }

    pub fn open_pull_request_where(
        &mut self,
        url: &str,
        in_tab: bool,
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
                self.open_tool_where(PULL_REQUEST_PANEL, json!({ "pr": id }), in_tab, window, cx);
            }
            _ if is_leading => self.open_pull_requests_where(in_tab, window, cx),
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

    pub fn open_page_where(
        &mut self,
        typed: &str,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(url) = read_url(typed).filter(|_| self.side.thread.is_some()) else {
            return;
        };
        let tab = self.side.tab_for(&url);
        self.open_tab_where(tab, in_tab, window, cx);
    }

    pub fn open_screen(
        &mut self,
        ScreenRef { by, id }: &ScreenRef,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut open = self.side.on_screen.iter();
        if let Some(its) = open.find(|its| (&its.by, &its.id) == (by, id)) {
            self.open_tab_where(Tab::screen(its), in_tab, window, cx);
        }
    }

    pub(super) fn go_to_page_from(
        &mut self,
        from: &Key,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(url), Some(thread)) = (read_url(typed), self.side.thread) else {
            return;
        };
        let to = self.side.tab_for(&url);
        let from_id = self
            .cards
            .find_same(&CardId::new(thread, from.clone()))
            .unwrap_or_else(|| CardId::new(thread, from.clone()));
        let to_id = CardId::new(thread, to.key.clone());
        let was_at_side = self
            .side
            .tabs
            .at
            .as_ref()
            .is_some_and(|at| is_same_key(at, &from_id.key));
        let dest_exists = to_id != from_id
            && (self.side.tabs.has_any(&to.key)
                || self
                    .side
                    .tabs
                    .at
                    .as_ref()
                    .is_some_and(|at| is_same_key(at, &to.key)));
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
        if was_at_side && self.side.tabs.at.is_some() {
            self.show_side(window, cx);
        } else {
            self.keep_tabs(cx);
            self.show_tab(window, cx);
            self.see_if_its_front(window, cx);
        }
    }

    pub(super) fn open_block(
        &mut self,
        at: BlockRef,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_block_named(at, None, None, in_tab, window, cx);
    }

    pub(super) fn open_block_named(
        &mut self,
        at: BlockRef,
        name: Option<&str>,
        icon: Option<&str>,
        in_tab: bool,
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
        self.open_tab_where(tab, in_tab, window, cx);
    }

    pub(super) fn open_all_things(
        &mut self,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        self.open_tab_where(tab, in_tab, window, cx);
    }

    pub(super) fn leave_closed(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            self.clear_suppressed_ambient_for_tab(thread, key, cx);
            self.cards.forget(&CardId::new(thread, key.clone()));
        }
        if let Key::File(path) | Key::Picture(path) = key {
            self.side.file_meta.remove(path);
        }
        let was_active_main = self
            .side
            .tabs
            .main_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, key));
        let closed_split = self.side.tabs.close_split(key).is_some();
        let closed_main = self.side.tabs.close_main(key).is_some();
        if !closed_split && !closed_main {
            return;
        }
        if !self.side.tabs.has_split() {
            self.side.temp_right_open = false;
            self.side.narrow_pane_open = false;
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if was_active_main && !self.is_side_alone(window) {
            self.read_open(window, cx);
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn open_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_overview(window, cx);
    }

    pub(crate) fn show_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_narrow_workspace(window) {
            self.side.narrow_pane_open = true;
        } else {
            self.side.temp_right_open = false;
            self.keep(cx, |kept| kept.panel_open = true);
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
    }

    pub(crate) fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.covers_main = self.is_side_alone(window);
        self.sync_visible_cards(window, cx);
        self.follow_usage(cx);
        self.follow_space_documents(cx);
        self.follow_info(cx);
        self.see_panel(window, cx);
        cx.notify();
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
        for shown_again in self.side.tabs.arrive(&self.side.things.items) {
            let id = CardId::new(thread, shown_again.clone());
            if matches!(shown_again, Key::Page(_)) {
                if let Some(existing) = self.cards.find_same(&id)
                    && let Some(card) = self.cards.get_mut(&existing)
                {
                    card.open_at(Value::Null, window, cx);
                }
            } else {
                self.cards.forget(&id);
            }
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
    }

    pub(super) fn newest_things(&self) -> Shows<ThingPage> {
        let mut all = self.side.newest.all();
        all.next()
            .map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    pub(super) fn side_news(&self, cx: &App) -> Vec<Tab> {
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
        if let Some(id) = self.active_card_id(window) {
            self.see_tab(&id.key, cx);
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
                .filter(|(id, _)| id.thread == thread)
                .filter_map(|(id, _)| {
                    let tool = id.key.tool()?;
                    is_gone(&hub.index, &tried, tabs.map(|it| &**it), (thread, tool))
                        .then(|| id.key.clone())
                })
                .collect();
            for key in self
                .side
                .tabs
                .at
                .iter()
                .chain(self.side.tabs.split.iter().map(|tab| &tab.key))
                .chain(self.side.tabs.main.iter().map(|tab| &tab.key))
            {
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::views::Place;
    use meh_proto::extension::{InstalledExtension, Package};
    use std::prelude::v1::test;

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
                let (at, main_at) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.side.tabs.main_at.clone())
                });
                assert_eq!(at, At::Thread(root));
                assert_eq!(main_at, Some(changes.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(other), window, cx);
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, main_at) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.side.tabs.main_at.clone())
                });
                assert_eq!(at, At::Thread(root));
                assert_eq!(main_at, Some(changes.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.shows_trouble = true;
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (shows_trouble, main_at) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.shows_trouble, s.side.tabs.main_at.clone())
                });
                assert!(!shows_trouble);
                assert_eq!(main_at, Some(changes.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let main_at = cx.update(|cx| shell.read(cx).side.tabs.main_at.clone());
                assert_eq!(
                    main_at,
                    Some(changes.clone()),
                    "re-entering via go keeps the active full-width tab"
                );

                run(&shell, window, cx, |shell, window, cx| {
                    shell.select_tab(None, window, cx);
                    let on_screen = shell.thread_on_screen(cx);
                    assert_eq!(on_screen, Some(root));
                    shell.hub.update(cx, |hub, _| {
                        hub.you.shows(on_screen, std::time::Instant::now());
                    });
                });
                draws(2, window, cx).await;
                let (on_main, has_chosen) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_on_main_tab(),
                        s.hub
                            .read(cx)
                            .you
                            .says_in(std::time::Instant::now())
                            .is_some(),
                    )
                });
                assert!(!on_main);
                assert!(has_chosen);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(sub), window, cx);
                    shell.open_tool_where("files", Value::Null, true, window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, main_at) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.side.tabs.main_at.clone())
                });
                assert_eq!(at, At::Thread(sub));
                assert_eq!(main_at, Some(files.clone()));

                run(&shell, window, cx, |shell, window, cx| {
                    shell.select_row_tab(RowTab::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, on_main) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_on_main_tab())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!on_main);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(sub), window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.set_goal(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, on_main) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_on_main_tab())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!on_main);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.go_to_conversation(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, on_main) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_on_main_tab())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!on_main);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.keep(cx, |kept| kept.panel_open = false);
                    shell.close_main_tab(&changes, window, cx);
                    shell.open_tool_where("files", Value::Null, false, window, cx);
                    assert!(shell.side.tabs.has_split_key(&files));
                    assert!(!shell.side.tabs.is_preview(&files), "tools open pinned");
                    assert!(shell.is_right_pane_open());
                    shell.turn_sidebar(window, cx);
                    assert!(
                        shell.is_right_pane_visible(window),
                        "widening past 740px shows the item opened while narrow"
                    );
                    shell.turn_sidebar(window, cx);
                    let doc = Tab::file("readme.md", meh_proto::cards::Kind::Code, None);
                    let doc_key = doc.key.clone();
                    shell.open_tab_where(doc, false, window, cx);
                    assert!(
                        shell.side.tabs.is_preview(&doc_key),
                        "passive files open in preview slot"
                    );
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                    assert!(shell.is_on_main_tab());
                    shell.handle_card_event(&crate::cards::CardEvent::PageUsed, window, cx);
                    assert!(
                        shell.side.tabs.is_preview(&doc_key),
                        "using a full-width tab must not pin an unseen right-pane preview"
                    );
                    shell.close_main_tab(&changes, window, cx);
                    shell.move_split_to_tab(&doc_key, window, cx);
                    assert!(shell.side.tabs.has_main(&doc_key));
                    assert!(!shell.side.tabs.has_split_key(&doc_key));
                    assert!(shell.is_on_main_tab());
                    shell.move_main_tab_to_split(&doc_key, None, window, cx);
                    assert!(!shell.side.tabs.has_main(&doc_key));
                    assert!(shell.side.tabs.has_split_key(&doc_key));
                    assert!(!shell.is_on_main_tab());
                    shell.go(At::Thread(sub), window, cx);
                    shell.select_row_tab(RowTab::Thread(root), window, cx);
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

                run(&shell, window, cx, |shell, _, cx| {
                    let terminal = Key::Tool(TERMINAL.to_owned());
                    let page = Key::Page("https://example.com".to_owned());
                    assert!(shell.card_trouble(&terminal, cx).is_none());
                    assert!(shell.card_trouble(&page, cx).is_none());
                });
            },
        );
    }
}
