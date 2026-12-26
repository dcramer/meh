use super::{Side, TERMINAL, things::AllThings};
use crate::{
    hub::Status,
    large::Large,
    page::Page,
    preview::Preview,
    screen::{Did, Screen},
    shell::Shell,
    ui::sentence,
    web::Web,
};
use gpui_kit::*;
use meh_client::{
    drafts::Of,
    files,
    overview::icon_or_puzzle,
    query::Fresh,
    said::BlockRef,
    tabs::{Key, Tab, Tabs, local_port, read_url},
    views::{needs_a_newer_gateway, place},
};
use meh_link::{
    api::{
        Index, OnScreen, ScreenRef,
        views::{Inside, Panels},
    },
    habitat::HabitatKind,
};
use meh_proto::{
    extension::is_own,
    id::ThreadId,
    pr::{PULL_REQUEST_PANEL, PrId, drawn::Drawn},
    ui::Tab as Plugin,
};
use serde_json::{Value, json};
use std::rc::{Rc, Weak};

impl Side {
    pub(super) fn tab_for(&self, url: &str) -> Tab {
        let mut shown = self.things.items.iter();
        let shown = shown.find(|thing| thing.url.as_deref() == Some(url));
        shown.map_or_else(|| Tab::page(url), Tab::thing)
    }
}

impl Shell {
    pub(super) fn keep_tabs(&self, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let tabs = self.side.tabs.kept();
        let kept = &self.hub.read(cx).prefs.tabs;
        let is_kept = *kept.get(&thread).unwrap_or(&Tabs::default()) == tabs;
        if !is_kept {
            self.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| drop(prefs.tabs.insert(thread, tabs)));
            });
        }
    }

    pub(super) fn open_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.side.leave();
        self.side.is_brief = !self.kept.panel_open;
        self.side.tabs.open(tab);
        self.show_side(window, cx);
    }

    pub(crate) fn open_tab_in(
        &mut self,
        thread: ThreadId,
        tab: Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side.thread == Some(thread) {
            self.open_tab(tab, window, cx);
        }
    }

    pub fn open_tool(
        &mut self,
        id: &str,
        action: Value,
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
            return self.open_page(url, window, cx);
        }
        let key = Key::Tool(plugin.id.clone());
        let tab = Tab::new(key, &plugin.name, icon_or_puzzle(&plugin.icon));
        self.side.leave();
        self.side.tabs.open(tab);
        self.side.left.remove(&plugin.id);
        self.side.looking = action;
        self.show_side(window, cx);
    }

    pub fn open_pull_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let pr = listed.and_then(|listed| listed.summary.pr.as_ref());
        match pr.filter(|_| index.state.github_is_off()) {
            Some(pr) => self.open_link(&pr.url.clone(), window, cx),
            None => self.open_tool(PULL_REQUEST_PANEL, Value::Null, window, cx),
        }
    }

    pub fn open_pull_request(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let leads = listed.and_then(|listed| listed.summary.pr.as_ref());
        let has_several = listed.is_some_and(|it| it.summary.pull_requests().nth(1).is_some());
        let is_leading = leads.is_some_and(|pr| pr.url == url);
        let id = PrId::of_url(url).filter(|_| self.has_each_pull_request(cx));
        match id {
            Some(id) if has_several => {
                self.open_tool(PULL_REQUEST_PANEL, json!({ "pr": id }), window, cx);
            }
            _ if is_leading => self.open_pull_requests(window, cx),
            _ => self.open_link(url, window, cx),
        }
    }

    pub(super) fn open_pull_request_apart(
        &mut self,
        pr: &Drawn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = PrId::of_url(&pr.url).filter(|_| self.has_each_pull_request(cx));
        match id {
            Some(id) => self.open_tab(Tab::pull_request(id, &pr.title), window, cx),
            None => self.open_link(&pr.url, window, cx),
        }
    }

    pub fn has_each_pull_request(&self, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let worker = listed.and_then(|listed| index.workers.get(&listed.worker));
        !index.state.github_is_off() && worker.is_some_and(|it| it.threads.follows_several_prs)
    }

    pub(super) fn how_many_pull_requests(&self, cx: &App) -> Option<usize> {
        let is_here = self.side.tool().as_deref() == Some(PULL_REQUEST_PANEL);
        let index = &self.hub.read(cx).index;
        let listed = index.threads.get(&self.side.thread.filter(|_| is_here)?)?;
        Some(listed.summary.pull_requests().count())
    }

    fn not_heard_of_yet(&self, id: &str, cx: &App) -> Plugin {
        let index = &self.hub.read(cx).index;
        let place = place(index, id, Inside::Thread);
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
        let Some(url) = read_url(typed).filter(|_| self.side.thread.is_some()) else {
            return;
        };
        let tab = self.side.tab_for(&url);
        self.open_tab(tab, window, cx);
    }

    pub fn open_screen(
        &mut self,
        ScreenRef { by, id }: &ScreenRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut open = self.side.on_screen.iter();
        if let Some(its) = open.find(|its| (&its.by, &its.id) == (by, id)) {
            self.open_tab(Tab::screen(its), window, cx);
        }
    }

    pub fn go_to_page(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(url), Some(from)) = (read_url(typed), self.side.tabs.at.clone()) else {
            return;
        };
        let to = self.side.tab_for(&url);
        if to.key != from
            && let Some(page) = self.side.pages.remove(&from)
        {
            let port = |key: &Key| match key {
                Key::Page(url) => local_port(url),
                _ => None,
            };
            if port(&from) == port(&to.key) {
                self.side.pages.entry(to.key.clone()).or_insert(page);
            }
            self.side.tabs.went(&from, to);
        }
        if let Some(page) = self
            .side
            .tabs
            .at
            .as_ref()
            .and_then(|at| self.side.pages.get(at))
        {
            page.go(&url, window, cx);
        }
        self.show_side(window, cx);
    }

    pub(super) fn open_block(&mut self, at: BlockRef, window: &mut Window, cx: &mut Context<Self>) {
        let block = self.page.read(cx).block(at).or_else(|| {
            self.side
                .larges
                .values()
                .find_map(|large| large.page.read(cx).block(at))
        });
        if let Some(block) = block {
            let tab = Tab::block(at.seq, at.index, &block);
            self.open_tab(tab, window, cx);
        }
    }

    pub(super) fn pick_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let is_here = self.is_side_open() && self.side.tabs.at.as_ref() == Some(key);
        let is_at_its_start = self.side.looking.is_null() || self.side.own_pull_request().is_some();
        if is_here && is_at_its_start {
            return;
        }
        if is_here {
            self.side.is_brief = false;
            return self.show_tool(Value::Null, window, cx);
        }
        let tab = self.side.tabs.open.iter().find(|tab| tab.key == *key);
        if let Some(tab) = tab.cloned() {
            if let Key::Tool(id) = key {
                self.hub.update(cx, |hub, cx| hub.note_opened(id, cx));
            }
            self.open_tab(tab, window, cx);
        }
    }

    pub(super) fn shut_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let is_here = self.side.tabs.at.as_ref() == Some(key);
        if is_here {
            self.side.leave();
        }
        if !self.side.tabs.shut(key) {
            return;
        }
        self.side.pages.remove(key);
        self.side.larges.remove(key);
        self.side.gallery_at.remove(key);
        if let Key::File(path) | Key::Picture(path) = key {
            self.side.file_meta.remove(path);
        }
        if *key == Key::Things {
            self.side.all = AllThings::default();
        }
        if let Key::Tool(id) = key {
            self.side.left.remove(id);
        }
        self.keep_tabs(cx);
        if is_here {
            self.show_tab(window, cx);
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.tabs.at.is_some() {
            self.side.leave();
            self.side.tabs.at = None;
        }
        self.show_side(window, cx);
    }

    pub(super) fn show_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx, |kept| kept.panel_open = true);
        self.keep_tabs(cx);
        self.follow_usage(cx);
        self.follow_panels(window, cx);
        self.show_tab(window, cx);
    }

    pub(super) fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(own) = self.side.own_pull_request() {
            self.side.looking = own;
        } else if let Some(tool) = self.side.tool().filter(|_| self.side.view.is_none())
            && let Some(looking) = self.side.left.remove(&tool)
        {
            self.side.looking = looking;
        }
        self.fill_tab(window, cx);
        if self.is_terminal_shown() && self.side.view.is_none() {
            self.start_terminal(window, cx);
        }
        self.follow_look(window, cx);
        self.see_panel(window, cx);
        cx.notify();
    }

    pub(super) fn has_news(&self, key: &Key, cx: &App) -> bool {
        let threads = &self.hub.read(cx).index.threads;
        let listed = self.side.thread.and_then(|thread| threads.get(&thread));
        listed.is_some_and(|listed| key.new_in(listed, self.tried(cx)).is_some())
    }

    fn see_tab(&self, key: &Key, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            let tried = self.tried(cx).cloned();
            self.hub
                .update(cx, |hub, cx| hub.see(thread, key, tried.as_ref(), cx));
        }
    }

    pub fn see_panel(&self, window: &Window, cx: &mut Context<Self>) {
        let is_on_screen = self.is_side_open() && self.thread_on_screen(cx) == self.side.thread;
        if let Some(at) = &self.side.tabs.at
            && is_on_screen
            && window.is_window_active()
        {
            self.see_tab(at, cx);
        }
    }

    pub(super) fn close_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        self.see_tab(key, cx);
        self.shut_tab(key, window, cx);
    }

    pub(super) fn fill_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.kept.panel_open {
            return;
        }
        let (Some(at), Some(thread)) = (self.side.tabs.at.clone(), self.side.thread) else {
            return;
        };
        let (Some(link), Some(live)) = (self.link(cx), self.live(cx)) else {
            return;
        };
        match &at {
            Key::Tool(_) | Key::PullRequest(_) => return,
            Key::Things => return self.fill_all_things(window, cx),
            Key::Screen { .. } if self.side.screen.is_some() => return,
            Key::Screen { by, id } => {
                let (by, id) = (by.clone(), id.clone());
                let title = self.side.tabs.current().map(|tab| tab.name.clone());
                let its = OnScreen {
                    by,
                    id,
                    title: title.unwrap_or_default(),
                    ..OnScreen::default()
                };
                let of = Of::note(thread);
                let unsaid = self.hub.read(cx).board.drafts().text(&of).to_owned();
                let holes = self.holes.clone();
                let screen = cx.new(|cx| Screen::new(live, thread, its, unsaid, holes, cx));
                let hears = move |shell: &mut Self,
                                  screen: &Entity<Screen>,
                                  did: &Did,
                                  window: &mut Window,
                                  cx: &mut Context<Self>| match did {
                    Did::Noted(things, text) => {
                        if shell.says_from_a_screen(thread, things, text, window, cx) {
                            screen.update(cx, |screen, cx| screen.was_sent(window, cx));
                            if shell.is_side_alone(window) {
                                shell.done_unseen("Sent", cx);
                            }
                        }
                    }
                    Did::Wrote(text) => shell.hub.update(cx, |hub, cx| {
                        hub.types(&of, text, cx);
                    }),
                    Did::Pictured(picture) => {
                        shell.side.wide = false;
                        shell.attach_picture(picture, window, cx);
                    }
                };
                cx.subscribe_in(&screen, window, hears).detach();
                self.side.screen = Some(screen);
                self.sync_screen(window, cx);
            }
            Key::Page(_) if self.side.pages.contains_key(&at) => return,
            Key::Block { .. } | Key::File(_) | Key::Picture(_) | Key::Gallery(_)
                if self.is_shown_large(&at, cx) =>
            {
                return;
            }
            Key::File(path) | Key::Picture(path) => {
                let (mime, size) = self.side.file_meta.get(path).cloned().unwrap_or_else(|| {
                    let mime = self
                        .side
                        .tabs
                        .current()
                        .and_then(|tab| tab.mime.clone())
                        .or_else(|| files::viewed_kind(path).map(|(_, mime)| mime))
                        .unwrap_or_else(|| "application/octet-stream".to_owned());
                    (mime, 0)
                });
                let large =
                    Large::new_file(path.clone(), mime, size, (&link, thread), self, window, cx);
                self.side.larges.insert(at, large);
            }
            Key::Gallery(items) => {
                let index = self.side.gallery_at.remove(&at).unwrap_or(0);
                let large =
                    Large::new_gallery(items.clone(), index, (&link, thread), self, window, cx);
                self.side.larges.insert(at, large);
            }
            Key::Page(url) => {
                let lives_in = self.hub.read(cx).index.lives_in(thread);
                let only_leads_out = lives_in != Some(HabitatKind::Worktree);
                let page = Preview::new(live, thread, url, only_leads_out, window, cx);
                self.side.pages.insert(at, page);
            }
            Key::Block { seq, index } => {
                let block = BlockRef {
                    seq: *seq,
                    index: *index,
                };
                let large = Large::new(block, (&link, thread), self, window, cx);
                self.side.larges.insert(at, large);
            }
        }
        self.tell_pages_whats_around(cx);
    }

    fn is_shown_large(&self, at: &Key, cx: &App) -> bool {
        let large = self.side.larges.get(at);
        large.is_some_and(|large| !large.is_retryable(cx))
    }

    pub fn has_waited_for(&mut self, page: &Entity<Page>) {
        let mut larges = self
            .side
            .larges
            .values_mut()
            .chain(self.side.file_view.as_mut().map(|(_, large)| large));
        if let Some(large) = larges.find(|large| large.page == *page) {
            large.has_waited();
        }
    }

    pub fn web_failed(&mut self, failed: &Weak<Web>, why: &str, cx: &mut Context<Self>) {
        let is_it = |web: &Rc<Web>| std::ptr::eq(Rc::as_ptr(web), failed.as_ptr());
        if self
            .side
            .file_view
            .as_ref()
            .is_some_and(|(_, large)| is_it(&large.web(cx)))
        {
            self.side.file_view = None;
            self.side.trouble = Some(sentence(why));
            cx.notify();
            return;
        }
        let mut pages = self.side.pages.iter();
        let mut larges = self.side.larges.iter();
        let key = pages
            .find_map(|(key, page)| is_it(page.web()).then(|| key.clone()))
            .or_else(|| larges.find_map(|(key, large)| is_it(&large.web(cx)).then(|| key.clone())));
        let Some(key) = key else { return };
        self.side.pages.remove(&key);
        self.side.larges.remove(&key);
        if self.side.tabs.at == Some(key) {
            self.side.trouble = Some(sentence(why));
        }
        cx.notify();
    }

    pub(super) fn shut_whats_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let open = self.side.tabs.open.iter().map(|tab| &tab.key);
        let gone = open.filter(|key| {
            let tool = key.tool();
            tool.is_some_and(|id| is_gone(&hub.index, &tried, tabs.map(|it| &**it), id))
        });
        let gone: Vec<_> = gone.cloned().collect();
        for key in gone {
            self.shut_tab(&key, window, cx);
        }
    }

    pub(super) fn render_page(&self, url: &str, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let is_here = self.worker(cx).is_some_and(|worker| hub.is_here(worker));
        let opens_elsewhere = is_here || local_port(url).is_none();
        let page = self.side.pages.get(&Key::Page(url.to_owned()));
        page.map_or_else(
            || div().into_any_element(),
            |page| page.render(url, opens_elsewhere, &self.holes, cx),
        )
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
        _ => place(index, id, Inside::Thread).is_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::views::Place;
    use meh_proto::extension::{Kept, Package};
    use std::prelude::v1::test;

    fn index(there: &[&str], kept: &[&str]) -> Index {
        let mut index = Index::default();
        for id in kept {
            let kept = Kept::without_files(&Package::new("{}", ""));
            index.state.extensions.insert((*id).to_owned(), kept);
        }
        let places = there.iter().map(|id| Place {
            extension: (*id).to_owned(),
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
}
