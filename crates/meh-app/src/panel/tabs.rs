use super::{Side, TERMINAL};
use crate::{
    app_state::{AppState, Status},
    pane_resize::WorkspaceTier,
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
        Key, RowTab, SpacePanel, SplitOpen, Tab, Tabs, is_same_key, local_port, news, read_url,
        root_of, step_row, thread_row_entries,
    },
    thread_artifacts::ThreadArtifacts,
    views::{needs_a_newer_gateway, place},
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
use std::sync::Arc;

impl Side {
    pub(super) fn tab_for(&self, url: &str) -> Tab {
        let mut shown = self.things.items.iter();
        let shown = shown.find(|thing| thing.url.as_deref() == Some(url));
        shown.map_or_else(|| Tab::page(url), Tab::thing)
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
        let things = self
            .side
            .tabs
            .main
            .iter()
            .find(|tab| tab.key == Key::Things)
            .cloned();
        self.side.tabs.main = next.main;
        if let Some(things) = things {
            self.side.tabs.main.push(things);
        }
        self.side.tabs.subthreads = next.subthreads;
        self.side.tabs.preview = next.preview;
        self.side.tabs.split_zoomed = next.split_zoomed && !self.side.tabs.main.is_empty();
        let main_closed = self
            .side
            .tabs
            .main_at
            .as_ref()
            .is_some_and(|at| !self.side.tabs.has_main(at));
        if main_closed {
            self.side.tabs.main_at = self.side.tabs.main.first().map(|t| t.key.clone());
        }
        if main_closed {
            self.side.covers_main = self.is_split_full_width(window);
            self.show_tab(window, cx);
            self.see_if_its_front(window, cx);
            if !self.is_split_full_width(window) {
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
        let entries = thread_row_entries(root, root_tabs, |id| {
            index.threads.contains_key(&id) && root_of(index, id) == root
        })
        .into_iter()
        .map(RowTab::Thread)
        .collect();
        Some((root, entries))
    }

    pub(crate) fn current_row_tab(&self) -> Option<RowTab> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        Some(RowTab::Thread(thread))
    }

    pub(crate) fn select_row_tab(
        &mut self,
        target: RowTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.side.overview_overlay = false;
        match target {
            RowTab::Thread(thread) => {
                if self.at == At::Thread(thread) {
                    if self.is_split_zoomed() {
                        self.unzoom_split(window, cx);
                    } else if self.is_narrow_split(window) {
                        self.show_narrow_chat(window, cx);
                    }
                } else {
                    self.go_to_conversation(thread, window, cx);
                }
            }
            RowTab::Item { owner, key } => {
                if self.at == At::Thread(owner) {
                    self.select_split_tab(&key, window, cx);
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
                    self.close_tab(key, window, cx);
                    had
                } else {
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

    pub(super) fn open_tab_where(
        &mut self,
        tab: Tab,
        zoomed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = if zoomed {
            SplitOpen::Zoomed
        } else {
            SplitOpen::Preview
        };
        self.open_split_tab(tab, mode, window, cx);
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

    pub(crate) fn open_space_document(
        &mut self,
        panel: SpacePanel,
        edit: bool,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = if in_tab {
            SplitOpen::Zoomed
        } else {
            SplitOpen::Preview
        };
        self.open_split_tab_at(
            Tab::space(panel),
            Some(json!({ "edit": edit })),
            mode,
            window,
            cx,
        );
    }

    pub(crate) fn open_space_files(
        &mut self,
        path: Option<String>,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = if in_tab {
            SplitOpen::Zoomed
        } else {
            SplitOpen::Preview
        };
        let at = path.map(|path| json!({ "path": path }));
        self.open_split_tab_at(Tab::space(SpacePanel::Files), at, mode, window, cx);
    }

    fn open_split_tab_at(
        &mut self,
        tab: Tab,
        initial_at: Option<Value>,
        mode: SplitOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        self.side.overview_overlay = false;
        let tier = self.widths(window).tier();
        let key = self.side.tabs.open_split(tab, mode);
        if tier == WorkspaceTier::Narrow {
            self.side.narrow_shows_split = true;
        }
        if let Some(thread) = self.side.thread {
            self.ensure_card(&CardId::new(thread, key), initial_at, false, window, cx);
        }
        if self.is_split_full_width(window) {
            self.let_go_of_page(cx);
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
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

    pub fn select_split_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        self.side.overview_overlay = false;
        let changed = self.side.tabs.select_split(key);
        let narrow = self.widths(window).tier() == WorkspaceTier::Narrow;
        let flipped_narrow = narrow && !self.side.narrow_shows_split;
        if narrow {
            self.side.narrow_shows_split = true;
        }
        if !changed && !flipped_narrow {
            return;
        }
        if self.is_split_full_width(window) {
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

    pub fn show_narrow_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.overview_overlay = false;
        let was_zoomed = self.side.tabs.set_split_zoomed(false);
        let was_narrow = std::mem::replace(&mut self.side.narrow_shows_split, false);
        if !was_narrow && !was_zoomed {
            return;
        }
        if was_zoomed {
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

    pub fn toggle_split_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side.tabs.toggle_split_zoom() {
            return;
        }
        self.side.overview_overlay = false;
        if self.is_split_zoomed() {
            self.let_go_of_page(cx);
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_split_full_width(window) {
            self.read_open(window, cx);
        }
    }

    pub fn unzoom_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side.tabs.set_split_zoomed(false) {
            return;
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_split_full_width(window) {
            self.read_open(window, cx);
        }
    }

    pub fn close_split_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread
            && let Some(card) = self.cards.get(&CardId::new(thread, key.clone()))
            && let Some(ambient) = card.ambient_reply(cx)
        {
            self.clear_suppressed_ambient_for(thread, &ambient.to);
        }
        if self.side.tabs.close_split(key).is_none() {
            return;
        }
        if !self.side.tabs.has_split() {
            self.side.narrow_shows_split = false;
        }
        self.let_go_of_page(cx);
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if !self.is_split_full_width(window) {
            self.read_open(window, cx);
        }
    }

    pub fn select_tab(&mut self, key: Option<Key>, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            Some(key) => self.select_split_tab(&key, window, cx),
            None => {
                if self.is_split_zoomed() {
                    self.unzoom_split(window, cx);
                } else if self.is_narrow_split(window) {
                    self.show_narrow_chat(window, cx);
                }
            }
        }
    }

    pub fn close_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        self.close_split_tab(key, window, cx);
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_split_visible(window)
            && let Some(key) = self.side.tabs.split_active_key().cloned()
        {
            self.close_split_tab(&key, window, cx);
            return true;
        }
        if let At::Thread(thread) = self.at
            && root_of(&self.hub.read(cx).index, thread) != thread
        {
            return self.close_row_tab(&RowTab::Thread(thread), window, cx);
        }
        false
    }

    pub fn step_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let At::Thread(current_thread) = self.at else {
            return;
        };
        let hub = self.hub.read(cx);
        let index = &hub.index;
        if !index.threads.contains_key(&current_thread) {
            return;
        }
        let root = root_of(index, current_thread);
        let empty = Tabs::default();
        let root_tabs = self.tabs_of_thread(root, hub).unwrap_or(&empty);
        let entries = meh_client::tabs::row_entries(
            root,
            root_tabs,
            |id| self.tabs_of_thread(id, hub),
            |id| index.threads.contains_key(&id) && root_of(index, id) == root,
        );
        let current = if self.is_split_visible(window)
            && let Some(key) = self.side.tabs.split_active_key()
        {
            RowTab::Item {
                owner: current_thread,
                key: key.clone(),
            }
        } else {
            RowTab::Thread(current_thread)
        };
        if let Some(next) = step_row(&entries, &current, forward) {
            match next {
                RowTab::Thread(thread) => {
                    if self.at == At::Thread(thread) {
                        if self.is_split_zoomed() {
                            self.unzoom_split(window, cx);
                        } else if self.is_narrow_split(window) {
                            self.show_narrow_chat(window, cx);
                        } else if let Some(after) =
                            step_row(&entries, &RowTab::Thread(thread), forward)
                        {
                            self.select_row_tab(after, window, cx);
                        }
                    } else {
                        self.go_to_conversation(thread, window, cx);
                    }
                }
                item @ RowTab::Item { .. } => self.select_row_tab(item, window, cx),
            }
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
        let already_open = self.side.tabs.has_main(&Key::Tool(id.to_owned()));
        let initial_at = (already_open || !action.is_null()).then_some(action);
        self.open_tool_inner(id, initial_at, SplitOpen::Pinned, window, cx);
    }

    pub fn open_tool_where(
        &mut self,
        id: &str,
        action: Value,
        zoomed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = self.side.tabs.has_main(&Key::Tool(id.to_owned()));
        let initial_at = (already_open || !action.is_null()).then_some(action);
        let mode = if zoomed {
            SplitOpen::Zoomed
        } else {
            SplitOpen::Preview
        };
        self.open_tool_inner(id, initial_at, mode, window, cx);
    }

    fn open_tool_inner(
        &mut self,
        id: &str,
        initial_at: Option<Value>,
        mode: SplitOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.side.thread else {
            return;
        };
        self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
        let known = self.side.plugin(id).cloned();
        let plugin = known.unwrap_or_else(|| self.not_heard_of_yet(id, cx));
        if let Some(url) = &plugin.url {
            return self.open_page_where(url, mode == SplitOpen::Zoomed, window, cx);
        }
        let key = Key::Tool(plugin.id.clone());
        let tab = Tab::new(key.clone(), &plugin.name, icon_or_puzzle(&plugin.icon));
        let tier = self.widths(window).tier();
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        self.side.overview_overlay = false;
        let key = self.side.tabs.open_split(tab, mode);
        if tier == WorkspaceTier::Narrow {
            self.side.narrow_shows_split = true;
        }
        let card_id = CardId::new(thread, key);
        self.ensure_card(&card_id, initial_at, false, window, cx);
        if let Some(card) = self.cards.get_mut(&card_id) {
            card.set_quiet(false, cx);
        }
        if self.is_split_full_width(window) {
            self.let_go_of_page(cx);
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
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
        let mode = if in_tab {
            SplitOpen::Zoomed
        } else {
            SplitOpen::Preview
        };
        match pr.filter(|_| index.state.github_is_off()) {
            Some(pr) => self.open_link(&pr.url.clone(), window, cx),
            None => self.open_tool_inner(PULL_REQUEST_PANEL, Some(Value::Null), mode, window, cx),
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
            && (self.side.tabs.has_main(&to.key)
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
        let was_main = self.side.tabs.close_split(key).is_some();
        if !was_main {
            return;
        }
        if !self.side.tabs.has_split() {
            self.side.narrow_shows_split = false;
        }
        self.keep_tabs(cx);
        self.show_tab(window, cx);
        self.see_if_its_front(window, cx);
        if was_active_main && !self.is_split_full_width(window) {
            self.read_open(window, cx);
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        self.show_side(window, cx);
    }

    pub(crate) fn show_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let can_dock = self.can_dock_overview(window);
        if can_dock {
            self.side.overview_overlay = false;
            self.keep(cx, |kept| kept.panel_open = true);
        } else {
            self.side.overview_overlay = true;
        }
        self.keep_tabs(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
    }

    pub(crate) fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.covers_main = self.is_split_full_width(window);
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
        if self.is_split_visible(window)
            && let Some(at) = self.side.tabs.split_active_key()
        {
            self.see_tab(at, cx);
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
                    is_gone(&hub.index, &tried, tabs.map(|it| &**it), tool).then(|| id.key.clone())
                })
                .collect();
            for key in self
                .side
                .tabs
                .at
                .iter()
                .chain(self.side.tabs.main.iter().map(|tab| &tab.key))
            {
                if key
                    .tool()
                    .is_some_and(|id| is_gone(&hub.index, &tried, tabs.map(|it| &**it), id))
                    && !gone.contains(key)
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

fn is_gone(index: &Index, tried: &Tried, there: Option<&Panels>, id: &str) -> bool {
    let is_an_extension = is_own(id) || index.state.has_extension(id);
    match tried {
        _ if !is_an_extension => {
            there.is_some_and(|there| there.tabs.iter().all(|tab| tab.id != id))
        }
        Tried::NotKnownYet if is_own(id) => false,
        Tried::Is(Some(tried)) if *tried == id => false,
        _ => place(index, id, None, Inside::Thread).is_none(),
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
        let nobody = Tried::Is(None);
        assert!(!is_gone(&index, &nobody, None, "notes"));
        assert!(is_gone(&index, &nobody, None, "own:toy"), "it's off");
        assert!(is_gone(&index, &nobody, None, "own:other"), "it's removed");
        let tried = Tried::Is(Some("own:toy"));
        assert!(!is_gone(&index, &tried, None, "own:toy"));
        assert!(is_gone(&index, &tried, None, "own:other"));
        assert!(!is_gone(&index, &Tried::NotKnownYet, None, "own:toy"));
    }

    #[test]
    fn one_of_mehs_own_goes_only_when_the_device_says_it_isnt_there() {
        let index = index(&[], &[]);
        let there = Panels {
            tabs: vec![Plugin {
                id: TERMINAL.to_owned(),
                ..Plugin::default()
            }],
            ..Panels::default()
        };
        let nobody = Tried::Is(None);
        assert!(!is_gone(&index, &nobody, None, "preview"));
        assert!(is_gone(&index, &nobody, Some(&there), "preview"));
        assert!(!is_gone(&index, &nobody, Some(&there), TERMINAL));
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
                    "re-entering via go keeps the active tab"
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
                let (zoomed, main_at, has_chosen) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (
                        s.is_split_zoomed(),
                        s.side.tabs.main_at.clone(),
                        s.hub
                            .read(cx)
                            .you
                            .says_in(std::time::Instant::now())
                            .is_some(),
                    )
                });
                assert!(
                    !zoomed,
                    "unzooming reveals the conversation beside the split"
                );
                assert_eq!(main_at, Some(changes.clone()));
                assert!(
                    has_chosen,
                    "returning to a thread with a zoomed tab preserves Here::chooses until conversation is revealed"
                );

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(sub), window, cx);
                    shell.open_tool_where("files", Value::Null, true, window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.go(At::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, main_at, zoomed) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.side.tabs.main_at.clone(), s.is_split_zoomed())
                });
                assert_eq!(at, At::Thread(sub));
                assert_eq!(main_at, Some(files.clone()));
                assert!(zoomed);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.select_row_tab(RowTab::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let (at, zoomed) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_split_zoomed())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!zoomed);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.go(At::Thread(sub), window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.set_goal(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, zoomed) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_split_zoomed())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!zoomed);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                    shell.go(At::Thread(other), window, cx);
                    shell.go_to_conversation(root, window, cx);
                });
                draws(2, window, cx).await;
                let (at, zoomed) = cx.update(|cx| {
                    let s = shell.read(cx);
                    (s.at, s.is_split_zoomed())
                });
                assert_eq!(at, At::Thread(root));
                assert!(!zoomed);

                run(&shell, window, cx, |shell, window, cx| {
                    shell.open_tool_pinned("changes", Value::Null, window, cx);
                    shell.open_tool_where("files", Value::Null, false, window, cx);
                    assert!(shell.side.tabs.is_preview(&files));
                    shell.handle_card_event(&crate::cards::CardEvent::PageUsed, window, cx);
                    assert!(!shell.side.tabs.is_preview(&files));
                    assert_eq!(shell.side.tabs.split_active_key(), Some(&files));
                    shell.go(At::Thread(sub), window, cx);
                    shell.select_row_tab(RowTab::Thread(root), window, cx);
                });
                draws(2, window, cx).await;
                let active_after_sub =
                    cx.update(|cx| shell.read(cx).side.tabs.split_active_key().cloned());
                assert_eq!(
                    active_after_sub,
                    Some(files.clone()),
                    "visiting a subthread preserves the root thread's active split tab"
                );

                run(&shell, window, cx, |shell, window, cx| {
                    shell.open_tool_where("changes", Value::Null, true, window, cx);
                    shell.show_narrow_chat(window, cx);
                    assert!(!shell.is_split_zoomed());
                    assert!(!shell.side.narrow_shows_split);
                    assert_eq!(shell.thread_on_screen(cx), Some(root));
                });

                run(&shell, window, cx, |shell, window, cx| {
                    shell.keep(cx, |kept| kept.panel_open = true);
                    shell.open_tool_where("files", Value::Null, false, window, cx);
                    assert!(shell.kept.panel_open);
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
}
