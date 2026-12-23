mod extensions;
mod graph;
mod in_project;
mod its_view;
mod line;
mod live;
mod numbers;
mod overview;
mod permissions;
mod pick;
mod pull_request;
mod remembered;
mod strip;
mod surface;
mod things;
mod trial;
mod typed;

use self::{
    extensions::{Drawn, draw, draw_page, glances, in_order, is_an_extension},
    line::Line,
    remembered::Remembered,
    things::AllThings,
    trial::Trial,
    typed::Typed,
};
pub use self::{
    extensions::{Listed, Loaded, Stands, in_words, is_ours},
    graph::Graphs,
    in_project::{InProjects, WIDEST_TEXT},
    its_view::ItsView,
    permissions::{Permissions, Wants},
    pick::Pick,
    surface::InputsInView,
};
use crate::{
    edge::Edge,
    hub::Status,
    large::Large,
    launching::shown_once_drawn,
    look::{Look, look},
    motion,
    names::{self, InPage, Named as _},
    page::Page,
    preview::Preview,
    rows::{self, group, panel},
    screen::{Did, Screen},
    shell::{At, Shell},
    terminal::Terminal,
    titlebar,
    ui::{self, Hangs as _, Ring as _, Weight, mono, sentence},
    web::Web,
    zoom,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::acts::PressesInPanel;
use meh_client::{
    drafts::Posted,
    files::{self, Linked, Opened},
    link::Link,
    opening::Opening,
    outbox::is_starting,
    query::{LiveQueries, LiveQuery, Shows},
    said::{BlockRef, Opens, ScreenRef},
    tabs::{Key, Tab, Tabs, local_port, read_url},
    things::ThingsIn,
    words,
};
use meh_extensions::{Call, Extension, Say, ThreadInList, ours};
use meh_link::{
    api::{
        OnScreen,
        settings::Change,
        threads::{KeepNote, ListPanels, ReadTrail, ThingPage, UsePanel, WatchFolder},
        usage::GetThreadUsage,
    },
    client::ClientError,
    habitat::HabitatKind,
};
use meh_proto::{
    content::Block,
    extension::is_own,
    folder::Watched,
    id::ThreadId,
    pr::PULL_REQUEST_PANEL,
    thread,
    ui::{Button, Does, Icon, Row, Shown, Tab as Plugin, View},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

const TERMINAL: &str = "terminal";
const AROUND: f32 = 16.;
const WATCHES_AGAIN_AFTER: Duration = Duration::from_secs(5);
const WAITS_TO_HEAR: Duration = Duration::from_millis(600);

pub type Region = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(PartialEq)]
struct DrawnFor {
    thread: extensions::Known,
    on: Vec<(String, String)>,
}

#[derive(Default)]
struct Heard {
    device: bool,
    extensions: bool,
    waited: bool,
}

impl Heard {
    fn is_enough(&self) -> bool {
        self.waited || self.device && self.extensions
    }
}

#[derive(Default)]
pub struct Side {
    thread: Option<ThreadId>,
    plugins: Vec<Plugin>,
    tabs: Tabs,
    things: Arc<ThingPage>,
    newest: LiveQueries<ThingsIn>,
    used: LiveQueries<GetThreadUsage>,
    trails: BTreeMap<ThreadId, LiveQuery<ReadTrail>>,
    all: AllThings,
    view: Option<View>,
    left: BTreeMap<String, (Value, View)>,
    remembered: Remembered,
    trouble: Option<String>,
    looking: Value,
    clicked: Option<String>,
    shown_at: Value,
    line: Line,
    up: Value,
    watched: Vec<Watched>,
    glanced: Vec<Watched>,
    watching: Option<(Vec<Watched>, Task<()>)>,
    drawn_for: Option<DrawnFor>,
    listed: Vec<ThreadInList>,
    pub trial: Trial,
    seen: u64,
    working: Option<thread::Does>,
    there: Option<bool>,
    quiet: bool,
    asking: Option<Task<()>>,
    waiting: bool,
    fields: InputsInView,
    prints: BTreeSet<String>,
    turned: BTreeSet<String>,
    details_scroll: ScrollHandle,
    doing: Option<Button>,
    heard: Heard,
    terminal: Option<Entity<Terminal>>,
    has_an_old_terminal: bool,
    screen: Option<Entity<Screen>>,
    on_screen: Vec<OnScreen>,
    following: Option<Task<()>>,
    pub pages: BTreeMap<Key, Preview>,
    larges: BTreeMap<Key, Large>,
    pictures: BTreeMap<Key, Arc<Image>>,
    pub wide: bool,
    is_brief: bool,
    scroll: ScrollHandle,
    strip: strip::Strip,
}

impl Side {
    pub fn webs(&self, cx: &App) -> Vec<(Rc<Web>, Region)> {
        let pages = self.pages.values();
        let pages = pages.map(|page| (page.web().clone(), page.bounds.clone()));
        let larges = self.larges.values();
        let larges = larges.map(|large| (large.web(cx), large.bounds.clone()));
        pages.chain(larges).collect()
    }

    pub fn names(&self, cx: &App) -> Vec<(InPage, Region, Option<String>)> {
        let tabs = self.tabs.open.iter();
        let shown = tabs.filter_map(|tab| Some((tab, self.larges.get(&tab.key)?)));
        let names = shown.map(|(tab, large)| {
            let names = large.page.read(cx).names();
            (names, large.bounds.clone(), Some(tab.name.clone()))
        });
        names.collect()
    }

    pub fn blocks(&self) -> impl Iterator<Item = &Entity<Page>> {
        self.larges.values().map(|large| &large.page)
    }

    pub fn has_a_thread(&self) -> bool {
        self.thread.is_some()
    }

    pub fn let_go(&self, cx: &App) {
        self.webs(cx).iter().for_each(|(web, _)| web.let_go());
    }

    fn tab_for(&self, url: &str) -> Tab {
        let mut shown = self.things.items.iter();
        let shown = shown.find(|thing| thing.url.as_deref() == Some(url));
        shown.map_or_else(|| Tab::page(url), Tab::thing)
    }

    fn plugin(&self, id: &str) -> Option<&Plugin> {
        self.plugins.iter().find(|plugin| plugin.id == id)
    }

    fn tool(&self) -> Option<String> {
        match &self.tabs.at {
            Some(Key::Tool(id)) => Some(id.clone()),
            Some(_) => None,
            None => {
                let below = self.plugins.iter().find(|plugin| plugin.below);
                below.map(|plugin| plugin.id.clone())
            }
        }
    }

    pub fn shows_threads(&self) -> Vec<ThreadId> {
        self.view.as_ref().map(View::threads).unwrap_or_default()
    }

    fn show(&mut self, view: View) {
        if self.shown_at != self.looking {
            self.shown_at = self.looking.clone();
            self.scroll = ScrollHandle::new();
            self.line = Line::default();
        }
        self.line.show_in(&view);
        self.view = Some(view);
    }

    pub fn wants_file(&mut self, written: String) {
        self.clicked = Some(written);
    }

    pub fn still_wants(&mut self, thread: ThreadId, written: &str) -> bool {
        let is_it = |clicked: &mut String| clicked == written;
        self.thread == Some(thread) && self.clicked.take_if(is_it).is_some()
    }

    fn leave(&mut self) {
        let tool = self.tool();
        let looking = std::mem::take(&mut self.looking);
        self.clicked = None;
        self.line = Line::default();
        self.up = Value::Null;
        self.watched.clear();
        self.trails.clear();
        if let (Some(tool), Some(view)) = (tool, self.view.take())
            && !matches!(view, View::Terminal { .. })
        {
            self.left.insert(tool, (looking, view));
        }
        self.screen = None;
        self.trouble = None;
        self.waiting = false;
        self.quiet = false;
        self.is_brief = false;
        self.scroll = ScrollHandle::new();
    }
}

impl Shell {
    pub fn side_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let thread = match self.at {
            At::Thread(thread) => Some(thread),
            _ => None,
        };
        if self.side.thread == thread {
            return;
        }
        let kept = |thread| self.hub.read(cx).prefs.tabs.get(&thread).cloned();
        let tabs = thread.and_then(kept).unwrap_or_default();
        self.side.go_to(thread, tabs);
        self.follow_trial(window, cx);
        if thread.is_some() {
            self.shut_those_turned_off(window, cx);
            self.things_changed(window, cx);
        }
        if self.has_started(cx) {
            self.ask_plugins(window, cx);
            self.ask_glances(window, cx);
            self.show_tab(window, cx);
        }
    }

    fn has_started(&self, cx: &App) -> bool {
        let threads = &self.hub.read(cx).index.threads;
        let thread = self.side.thread;
        thread.is_some_and(|thread| !threads.get(&thread).is_some_and(is_starting))
    }

    pub fn side_started(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.thread == Some(thread) {
            self.follow_screens(window, cx);
            self.ask_plugins(window, cx);
            self.ask_glances(window, cx);
            self.show_tab(window, cx);
        }
    }

    pub fn side_lost(&mut self) {
        self.side.there = Some(false);
    }

    fn side_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.side.terminal.as_ref();
        let has_one = open.is_some();
        self.side.quiet = !open.is_some_and(|open| open.focus_handle(cx).is_focused(window));
        self.side.has_an_old_terminal = has_one;
        self.load_trial(window, cx);
        self.ask_plugins(window, cx);
        self.ask_glances(window, cx);
        self.side.following = None;
        self.follow_screens(window, cx);
        self.show_tool(self.side.looking.clone(), window, cx);
    }

    fn follow_screens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_started(cx) {
            self.side.following = None;
            return self.see_screens(&[], window, cx);
        }
        let (Some(thread), Some(live)) = (self.side.thread, self.live(cx)) else {
            return;
        };
        if self.side.following.is_some() {
            return;
        }
        self.side.following = Some(cx.spawn_in(window, async move |shell, cx| {
            let mut screens = live.screens(thread);
            while let Some(all) = screens.news.recv().await {
                let seen = shell.update_in(cx, |shell, window, cx| {
                    shell.see_screens(&all, window, cx);
                });
                if seen.is_err() {
                    return;
                }
            }
        }));
    }

    fn icon_of_screens(&self, by: &str, cx: &App) -> String {
        let all = self.extensions(cx);
        let its = all.iter().find(|it| it.id == by);
        let icon = its.and_then(|it| Some(it.is.screens.as_ref()?.icon.clone()));
        icon.unwrap_or_else(|| "app-window".to_owned())
    }

    fn see_screens(&mut self, all: &[OnScreen], window: &mut Window, cx: &mut Context<Self>) {
        let all = all.iter().map(|it| {
            let icon = Some(it.icon.clone()).filter(|icon| ui::has_icon(icon));
            OnScreen {
                icon: icon.unwrap_or_else(|| self.icon_of_screens(&it.by, cx)),
                ..it.clone()
            }
        });
        self.side.on_screen = all.collect();
        if let Some(thread) = self.side.thread {
            let open = self.side.on_screen.iter().map(|it| ScreenRef {
                by: it.by.clone(),
                id: it.id.clone(),
            });
            let open = open.collect();
            self.page.update(cx, |page, _| page.has_open(thread, open));
        }
        for closed in self.side.tabs.shows(&self.side.on_screen) {
            self.shut_tab(&closed, window, cx);
        }
        self.sync_screen(window, cx);
        self.keep_tabs(cx);
        cx.notify();
    }

    fn ask_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_side_open() {
            return;
        }
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        self.follow_usage(cx);
        self.wait_to_hear(thread, window, cx);
        let asked = link.ask(ListPanels { thread });
        self.ask_either(asked, window, cx, move |shell, plugins, window, cx| {
            if shell.side.thread == Some(thread) {
                shell.side.heard.device = true;
                shell.side.doing = None;
            }
            if let (Ok(plugins), true) = (plugins, shell.side.thread == Some(thread)) {
                let is_first = shell.side.plugins.iter().all(|it| !it.below);
                shell.arrange(plugins, is_an_extension);
                shell.shut_what_the_device_lacks(window, cx);
                if is_first && shell.side.tabs.at.is_none() {
                    shell.show_tab(window, cx);
                }
            }
        });
    }

    fn wait_to_hear(&self, thread: ThreadId, window: &Window, cx: &mut Context<Self>) {
        if self.side.heard.is_enough() {
            return;
        }
        let waited = cx.background_executor().timer(WAITS_TO_HEAR);
        cx.spawn_in(window, async move |shell, cx| {
            waited.await;
            let _ = shell.update_in(cx, |shell, _, cx| {
                if shell.side.thread == Some(thread) {
                    shell.side.heard.waited = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn shut_what_the_device_lacks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.side.tabs.open.iter().map(|tab| tab.key.clone());
        let lacks = |key: &Key| match key {
            Key::Tool(id) => !is_an_extension(id) && self.side.plugin(id).is_none(),
            _ => false,
        };
        for key in tabs.filter(lacks).collect::<Vec<_>>() {
            self.shut_tab(&key, window, cx);
        }
    }

    fn arrange(&mut self, new: Vec<Plugin>, stays: impl Fn(&str) -> bool) {
        let before = std::mem::take(&mut self.side.plugins).into_iter();
        let staying = before.filter(|it| stays(&it.id));
        self.side.plugins = in_order(staying.chain(new));
    }

    fn ask_glances(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        let Some(known) = self.known(thread, cx) else {
            return;
        };
        self.side.drawn_for = self.drawn_for(thread, cx);
        let for_open = self.is_side_open();
        let shown = if for_open {
            self.extensions(cx)
        } else {
            self.that_opens("change", cx).into_iter().collect()
        };
        let host = link.clone();
        let asked = link.run(async move { Ok(glances(host, shown, known).await) });
        self.ask_either(asked, window, cx, move |shell, glanced, window, cx| {
            let is_wanted = shell.side.thread == Some(thread) && shell.is_side_open() == for_open;
            shell.side.heard.extensions |= is_wanted && for_open;
            if let (Ok((plugins, watched)), true) = (glanced, is_wanted) {
                let new: Vec<_> = plugins.iter().map(|it| it.id.clone()).collect();
                shell.arrange(plugins, |id| {
                    !is_an_extension(id) || !for_open && !new.iter().any(|new| new == id)
                });
                shell.side.glanced = if for_open { watched } else { vec![] };
                shell.watch_folder(window, cx);
            }
        });
    }

    fn drawn_for(&self, thread: ThreadId, cx: &App) -> Option<DrawnFor> {
        let all = self.extensions(cx);
        Some(DrawnFor {
            thread: self.known(thread, cx)?,
            on: all
                .iter()
                .map(|it| (it.id.clone(), it.mark.clone()))
                .collect(),
        })
    }

    fn watch_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        let mut watched = self.side.watched.clone();
        let more = self.side.glanced.iter().chain(&self.side.trial.files);
        watched.extend(more.filter(|it| !self.side.watched.contains(it)).cloned());
        if watched.is_empty() {
            self.side.watching = None;
            return;
        }
        let is_watched = |(already, _): &(Vec<Watched>, _)| *already == watched;
        if self.side.watching.as_ref().is_some_and(is_watched) {
            return;
        }
        let watch = WatchFolder {
            thread,
            watched: watched.clone(),
        };
        let watching = cx.spawn_in(window, async move |shell, cx| {
            let mut has_missed_some = false;
            let has_changed = loop {
                match link.ask(watch.clone()).await {
                    Ok(false) if !has_missed_some => {}
                    Err(error) if error.is_no_answer() => {
                        has_missed_some = true;
                        cx.background_executor().timer(WATCHES_AGAIN_AFTER).await;
                    }
                    ended => break ended.is_ok(),
                }
            };
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.side.watching = None;
                match has_changed {
                    true if shell.side.trial.is_on() => shell.load_trial(window, cx),
                    true => shell.draw_extensions_again(window, cx),
                    false => {}
                }
            });
        });
        self.side.watching = Some((watched, watching));
    }

    fn shut_those_turned_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_screens(window, cx);
        let on = self.extensions(cx);
        let may_still_load = |id: &str| {
            is_own(id) && self.side.trial.is_loading() || self.is_extension_coming(id, cx)
        };
        let tabs = self.side.tabs.open.iter().map(|tab| tab.key.clone());
        let off = tabs.filter(|key| match key {
            Key::Tool(id) => {
                is_an_extension(id)
                    && !may_still_load(id)
                    && on.iter().all(|on| on.id != *id || !on.has_tab())
            }
            _ => false,
        });
        for key in off.collect::<Vec<_>>() {
            self.shut_tab(&key, window, cx);
        }
    }

    fn draw_extensions_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_those_turned_off(window, cx);
        self.ask_glances(window, cx);
        let shown = self.side.tool();
        if shown.is_some_and(|it| is_an_extension(&it)) && !self.shows_the_last_good_one() {
            self.show_tool(self.side.looking.clone(), window, cx);
        }
    }

    fn that_opens(&self, what: &str, cx: &App) -> Option<Arc<Extension>> {
        let is_it = |it: &Arc<Extension>| it.is.opens.as_deref() == Some(what);
        self.extensions(cx).into_iter().find(is_it)
    }

    fn open_with(&mut self, what: &str, at: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.that_opens(what, cx) else {
            let how = "Add it in Settings, under Extensions.";
            let removed = ours()
                .iter()
                .filter(|it| it.is.opens.as_deref() == Some(what));
            for it in removed {
                self.failed(format!("{} was removed", it.is.shown_as().name), how, cx);
            }
            return;
        };
        let is_here = self.kept.panel_open && self.side.tool().as_ref() == Some(&it.id);
        match is_here && !at.is_null() {
            true => self.show_tool(at, window, cx),
            false => self.open_tool(&it.id, at, window, cx),
        }
    }

    fn open_changes(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = match path {
            "" => Value::Null,
            path => json!({"change": path}),
        };
        self.open_with("change", at, window, cx);
    }

    fn is_a_file(&self, open: &Value, cx: &App) -> Option<String> {
        let path = open["file"].as_str().filter(|path| !path.is_empty())?;
        let shown = self.that_opens("file", cx)?;
        (self.side.tool().as_ref() == Some(&shown.id)).then(|| path.to_owned())
    }

    pub fn show_file(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        match opened {
            Opened::Text { path, line } => {
                let at = match line {
                    Some(line) => json!({"file": path, "line": line}),
                    None => json!({"file": path}),
                };
                self.open_with("file", at, window, cx);
            }
            Opened::Picture { path, .. } => self.open_tab(Tab::picture(&path), window, cx),
            Opened::Saves { .. } => {}
        }
    }

    pub fn side_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        self.follow_trial(window, cx);
        self.things_changed(window, cx);
        self.follow_usage(cx);
        let hub = self.hub.read(cx);
        let worker = hub.index.threads.get(&thread).map(|listed| listed.worker);
        let is_online = worker.is_some_and(|id| hub.index.device(id).is_online());
        let there = hub.status == Status::Online && is_online;
        if self.side.there.replace(there) == Some(false) && there {
            return self.side_back(window, cx);
        }
        let now = self.drawn_for(thread, cx);
        if let Some(was) = &self.side.drawn_for
            && Some(was) != now.as_ref()
        {
            self.draw_extensions_again(window, cx);
        } else if self.lists_something_else(cx) {
            self.show_tool(self.side.looking.clone(), window, cx);
        }
        let Some(listed) = self.hub.read(cx).index.threads.get(&thread) else {
            return;
        };
        let status = &listed.status;
        let working = status.is_running.then_some(status.does);
        let seq = listed.summary.seq;
        let was_working = std::mem::replace(&mut self.side.working, working);
        if !self.is_side_open() {
            if was_working.is_some() && was_working != working {
                self.ask_glances(window, cx);
            }
            return;
        }
        if seq == self.side.seen || self.side.asking.is_some() {
            return;
        }
        self.side.seen = seq;
        self.side.asking = Some(cx.spawn_in(window, async move |shell, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.side.asking = None;
                shell.ask_plugins(window, cx);
                let live = matches!(shell.side.view, Some(View::Terminal { .. }));
                let tool = format!("{}.", shell.side.tool().unwrap_or_default());
                let mut fields = shell.side.fields.iter();
                let typing = fields.any(|(key, field)| {
                    key.starts_with(&tool) && !field.read(cx).value().is_empty()
                });
                let is_drawn_here = shell.side.tool().is_some_and(|it| is_an_extension(&it));
                if !live && !typing && !is_drawn_here {
                    let looking = shell.side.looking.clone();
                    shell.show_tool(looking, window, cx);
                }
                shell.side_changed(window, cx);
            });
        }));
    }

    fn listed_for(&self, it: &Extension, thread: ThreadId, cx: &App) -> Vec<ThreadInList> {
        let threads = &self.hub.read(cx).index.threads;
        match threads.get(&thread).filter(|_| it.is_only_a_page()) {
            Some(its) => self.threads_for(it, its.project, cx),
            None => self.subthreads_for(it, thread, cx),
        }
    }

    fn lists_something_else(&self, cx: &App) -> bool {
        let shown = self.side.tool().filter(|_| self.is_side_open());
        let shown = shown.and_then(|id| self.extensions(cx).into_iter().find(|it| it.id == id));
        let (Some(it), Some(thread)) = (shown, self.side.thread) else {
            return false;
        };
        !self.shows_the_last_good_one() && self.listed_for(&it, thread, cx) != self.side.listed
    }

    fn things_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let newest = ThingsIn::newest(thread);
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
        let is_seen = self.kept.panel_open;
        for shown_again in self.side.tabs.arrive(&self.side.things.items, is_seen) {
            self.side.larges.remove(&shown_again);
            self.side.pictures.remove(&shown_again);
            if let Some(page) = self.side.pages.get(&shown_again) {
                page.web().reload();
            }
        }
        self.newest_things_changed(window, cx);
        self.keep_tabs(cx);
        self.fill_tab(window, cx);
        cx.notify();
    }

    fn newest_things(&self) -> Shows<ThingPage> {
        let mut all = self.side.newest.all();
        all.next()
            .map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    fn follow_usage(&mut self, cx: &App) {
        let thread = self.side.thread.filter(|_| self.is_side_open());
        let its = thread.map(|thread| GetThreadUsage { thread });
        self.side.used.are(&self.hub.read(cx).board, its);
    }

    fn keep_tabs(&self, cx: &mut Context<Self>) {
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

    fn open_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.side.leave();
        self.side.is_brief = !self.kept.panel_open;
        self.side.tabs.open(tab);
        self.show_side(window, cx);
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
        let known = self.side.plugin(id).cloned();
        let plugin = known.unwrap_or_else(|| self.not_heard_of_yet(id, cx));
        if let Some(url) = &plugin.url {
            return self.open_page(url, window, cx);
        }
        let key = Key::Tool(plugin.id.clone());
        let tab = Tab::new(key, &plugin.name, overview::icon_of(&plugin));
        self.side.leave();
        self.side.tabs.open(tab);
        self.side.left.remove(&plugin.id);
        self.side.looking = action;
        self.show_side(window, cx);
    }

    pub fn open_pull_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let listed = self.side.thread.and_then(|it| index.threads.get(&it));
        let pr = listed.and_then(|listed| listed.summary.pr.as_ref());
        match pr.filter(|_| index.state.github_is_off()) {
            Some(pr) => self.open_link(&pr.url.clone(), window, cx),
            None => self.open_tool(PULL_REQUEST_PANEL, Value::Null, window, cx),
        }
    }

    fn not_heard_of_yet(&self, id: &str, cx: &App) -> Plugin {
        let all = self.extensions(cx);
        let its = all.iter().find(|it| it.id == id);
        let its = its.map(|it| it.is.tab());
        let (name, icon) = match its {
            Some(its) => (its.name.clone(), its.icon.clone()),
            None if id == TERMINAL => ("Terminal".to_owned(), "terminal".to_owned()),
            None if id == PULL_REQUEST_PANEL => {
                ("Pull request".to_owned(), "git-pull-request".to_owned())
            }
            None => (sentence(id).trim_end_matches('.').to_owned(), String::new()),
        };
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

    fn open_block(&mut self, at: BlockRef, window: &mut Window, cx: &mut Context<Self>) {
        let block = self.page.read(cx).block(at);
        if let Some(block) = block {
            let tab = Tab::block(at.seq, at.index, &block);
            self.open_tab(tab, window, cx);
        }
    }

    fn pick_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let is_here = self.side.tabs.at.as_ref() == Some(key);
        if is_here && self.side.looking.is_null() {
            return;
        }
        if is_here {
            self.side.is_brief = false;
            return self.show_tool(Value::Null, window, cx);
        }
        let tab = self.side.tabs.open.iter().find(|tab| tab.key == *key);
        if let Some(tab) = tab.cloned() {
            self.open_tab(tab, window, cx);
        }
    }

    fn shut_tab(&mut self, key: &Key, window: &mut Window, cx: &mut Context<Self>) {
        let is_here = self.side.tabs.at.as_ref() == Some(key);
        if is_here {
            self.side.leave();
        }
        if !self.side.tabs.shut(key) {
            return;
        }
        self.side.pages.remove(key);
        self.side.larges.remove(key);
        self.side.pictures.remove(key);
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

    fn open_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.tabs.at.is_some() {
            self.side.leave();
            self.side.tabs.at = None;
            self.ask_plugins(window, cx);
        }
        self.show_side(window, cx);
    }

    fn tell_tool(
        &mut self,
        tool: &str,
        button: Button,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Does::Action(action)) = (self.side.thread, button.does.clone()) else {
            return;
        };
        if self.side.doing.is_some() {
            return;
        }
        self.side.doing = Some(button);
        let asked = UsePanel {
            thread,
            panel: tool.to_owned(),
            action,
        };
        let presses = PressesInPanel { asked, said: None };
        self.does_then(presses, window, cx, move |shell, done, window, cx| {
            if shell.side.thread == Some(thread) {
                if !matches!(done, Some(Ok(_))) || !shell.is_side_open() {
                    shell.side.doing = None;
                }
                shell.ask_plugins(window, cx);
            }
            done.map_or(Ok(()), |done| done.map(drop))
        });
    }

    fn show_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.is_side_open();
        self.keep(cx, |kept| kept.panel_open = true);
        self.side.tabs.seen();
        self.keep_tabs(cx);
        if !was_open && self.has_started(cx) {
            self.ask_plugins(window, cx);
            self.ask_glances(window, cx);
        }
        self.show_tab(window, cx);
    }

    fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.view.is_none()
            && let Some(tool) = self.side.tool()
            && let Some((looking, view)) = self.side.left.remove(&tool)
        {
            let mut opening = Opening::of_panel(&tool, true);
            opening.was_here(true);
            self.side.looking = looking;
            self.side.show(view);
            self.tell_whats_open(window, cx);
            shown_once_drawn(opening, window, cx);
        }
        self.fill_tab(window, cx);
        self.show_tool(self.side.looking.clone(), window, cx);
        cx.notify();
    }

    fn fill_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            Key::Tool(_) => return,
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
                let unsaid = &self.hub.read(cx).prefs.notes;
                let unsaid = unsaid.get(&thread).cloned().unwrap_or_default();
                let holes = self.holes.clone();
                let screen = cx.new(|cx| Screen::new(live, thread, its, unsaid, holes, cx));
                let hears = move |shell: &mut Self,
                                  screen: &Entity<Screen>,
                                  did: &Did,
                                  window: &mut Window,
                                  cx: &mut Context<Self>| match did {
                    Did::Noted(content) => {
                        if shell.says_from_a_screen(thread, content.clone(), window, cx) {
                            screen.update(cx, |screen, cx| screen.was_sent(window, cx));
                            if shell.is_side_alone(window) {
                                shell.done_unseen("Sent", cx);
                            }
                        }
                    }
                    Did::Wrote(text) => shell.hub.update(cx, |hub, cx| {
                        hub.remember(cx, |prefs| prefs.keeps_note(thread, text));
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
            Key::Block { .. } if self.is_shown_large(&at, cx) => return,
            Key::Picture(_) if self.side.pictures.contains_key(&at) => return,
            Key::Picture(path) => {
                let path = path.clone();
                self.fill_picture(link, Linked { thread, path }, window, cx);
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
        large.is_some_and(|large| !large.has_failed(cx))
    }

    pub fn has_waited_for(&mut self, page: &Entity<Page>) {
        let mut larges = self.side.larges.values_mut();
        if let Some(large) = larges.find(|large| large.page == *page) {
            large.has_waited();
        }
    }

    fn fill_picture(
        &mut self,
        link: Link,
        linked: Linked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key, thread) = (Key::Picture(linked.path.clone()), linked.thread);
        let asked = link
            .clone()
            .run(async move { files::whole(&link, linked).await });
        self.ask_either(asked, window, cx, move |shell, picture, _, _| {
            if shell.side.thread != Some(thread) {
                return;
            }
            let picture = picture.and_then(|(_, bytes)| {
                let format = image_format(&bytes).ok_or("that isn't a picture")?;
                Ok(Arc::new(Image::from_bytes(format, bytes)))
            });
            match picture {
                Ok(picture) => drop(shell.side.pictures.insert(key, picture)),
                Err(why) if shell.side.tabs.at == Some(key) => {
                    shell.side.trouble = Some(sentence(&why));
                }
                Err(_) => {}
            }
        });
    }

    fn render_picture(&self, key: &Key, cx: &App) -> AnyElement {
        let Some(picture) = self.side.pictures.get(key) else {
            return div().into_any_element();
        };
        let picture = img(picture.clone())
            .max_w_full()
            .max_h_full()
            .object_fit(ObjectFit::ScaleDown);
        let look = look(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(AROUND))
            .bg(look.ink)
            .child(picture)
            .into_any_element()
    }

    fn file_on_screen(&self, cx: &App) -> Option<Linked> {
        let thread = self.side.thread.filter(|_| self.side.trouble.is_none())?;
        let path = match &self.side.tabs.at {
            Some(Key::Picture(path)) => path.clone(),
            _ if matches!(self.side.view, Some(View::Code { .. })) => {
                self.is_a_file(&self.side.looking, cx)?
            }
            _ => return None,
        };
        Some(Linked { thread, path })
    }

    fn render_save(&self, linked: Linked, cx: &mut Context<Self>) -> AnyElement {
        let name = format!("Save {}", linked.name());
        ui::icon_button("save-file", "download", name, &self.holes, cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.save_file(linked.clone(), window, cx);
            }))
            .into_any_element()
    }

    pub fn web_failed(&mut self, failed: &Weak<Web>, why: &str, cx: &mut Context<Self>) {
        let is_it = |web: &Rc<Web>| std::ptr::eq(Rc::as_ptr(web), failed.as_ptr());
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

    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_skills(cx);
        if self.side.thread.is_none() || self.over.is_some() || self.setup.is_some() {
            return;
        }
        let terminal = Key::Tool(TERMINAL.to_owned());
        if self.kept.panel_open && self.side.tabs.at == Some(terminal) {
            self.close_side(window, cx);
        } else {
            self.open_tool(TERMINAL, Value::Null, window, cx);
        }
    }

    pub fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.leave();
        self.side.wide = false;
        self.side.asking = None;
        self.side.glanced.clear();
        self.keep(cx, |kept| kept.panel_open = false);
        self.watch_folder(window, cx);
        if self.has_started(cx) {
            self.ask_glances(window, cx);
        }
        self.focus_main(window, cx);
    }

    pub fn is_side_open(&self) -> bool {
        self.kept.panel_open && self.side.thread.is_some()
    }

    pub fn is_side_wide(&self) -> bool {
        self.is_side_open() && self.side.wide
    }

    pub fn is_side_brief(&self) -> bool {
        self.is_side_open() && self.side.is_brief
    }

    pub fn render_side_news(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.side.thread.is_none() || self.kept.panel_open {
            return vec![];
        }
        self.side.newest.are_drawn();
        let look = look(cx);
        let news = self.side.tabs.news().map(|tab| {
            let key = tab.key.clone();
            ui::button("shown", tab.name.clone(), Weight::Quiet, cx)
                .occlude()
                .flex_row_reverse()
                .max_w(px(180.))
                .text_color(look.quiet)
                .child(ui::dot(look.news).flex_none())
                .tooltip(ui::tip(tab.name.clone(), &self.holes))
                .on_click(cx.listener(move |shell, _, window, cx| shell.pick_tab(&key, window, cx)))
                .into_any_element()
        });
        let changed = self.that_opens("change", cx);
        let changed = changed.and_then(|it| self.side.plugin(&it.id)?.badge);
        let files = changed.filter(|count| *count > 0).map(|count| {
            let files = words::count(u64::from(count), "file");
            ui::button("changed", files, Weight::Quiet, cx)
                .occlude()
                .text_color(look.quiet)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.open_changes("", window, cx);
                }))
                .into_any_element()
        });
        news.into_iter().chain(files).collect()
    }

    pub fn render_side_toggle(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.side.thread.is_none() || self.kept.panel_open {
            return None;
        }
        let name = "Show the side panel";
        let open = ui::icon_button("side", "panel-right", name, &self.holes, cx)
            .occlude()
            .on_click(cx.listener(|shell, _, window, cx| shell.show_side(window, cx)));
        Some(open.into_any_element())
    }

    fn show_tool(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.side.looking = action.clone();
        self.run_tool(action, None, window, cx);
    }

    fn run_tool(
        &mut self,
        action: Value,
        said: Option<Posted>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tool = self.side.tool().filter(|_| self.kept.panel_open);
        let (Some(thread), Some(tool), Some(link)) = (self.side.thread, tool, self.link(cx)) else {
            return;
        };
        self.side.waiting = true;
        let opening = Opening::of_panel(&tool, self.side.view.is_none());
        let is_a_look = action == self.side.looking;
        if is_an_extension(&tool) {
            let all = self.extensions(cx).into_iter();
            if let Some(it) = all.into_iter().find(|it| it.id == tool) {
                self.run_extension(it, action, said, opening, window, cx);
            }
            return;
        }
        let asked = UsePanel {
            thread,
            panel: tool.clone(),
            action,
        };
        if is_a_look {
            let asked = opening.within(|| link.tell(asked));
            self.ask_either(asked, window, cx, move |shell, shown, window, cx| {
                let is_there = shell.side.thread == Some(thread);
                if is_there && shell.side.tool().as_ref() == Some(&tool) {
                    let why = shown.as_ref().err().cloned();
                    let is_told = shell.tool_shows(shown, opening, window, cx);
                    if let Some(why) = why.filter(|_| !is_told && shell.is_side_open()) {
                        shell.failed("Couldn't do that", &why, cx);
                    }
                }
            });
            return cx.notify();
        }
        let presses = PressesInPanel { asked, said };
        self.does_then(presses, window, cx, move |shell, shown, window, cx| {
            let is_there = shell.side.thread == Some(thread);
            let is_there = is_there && shell.side.tool().as_ref() == Some(&tool);
            let Some(shown) = shown else {
                shell.side.waiting &= !is_there;
                return Ok(());
            };
            if !is_there {
                return shown.map(drop);
            }
            let not_done = shown.as_ref().err().cloned();
            let shown = shown.map(|shown| (*shown).clone());
            let shown = shown.map_err(|why| why.words());
            let is_told = shell.tool_shows(shown, opening, window, cx);
            let Some(why) = not_done.filter(|_| !is_told) else {
                return Ok(());
            };
            if shell.is_side_open() && shell.side.there == Some(true) {
                shell.show_tool(shell.side.looking.clone(), window, cx);
            }
            Err(why)
        });
    }

    fn tool_shows(
        &mut self,
        shown: Result<Shown, String>,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.side.waiting = false;
        if let Ok(Shown {
            toast: Some(toast), ..
        }) = &shown
        {
            self.done_unseen(toast.clone(), cx);
        }
        if !self.is_side_open() {
            return false;
        }
        match shown {
            Ok(shown) => {
                self.side.trouble = None;
                opening.within(|| self.set_view(shown.view, window, cx));
                shown_once_drawn(opening, window, cx);
                true
            }
            Err(why) => {
                opening.failed(self.hub.read(cx).fails_as());
                let has_none = self.side.view.is_none();
                if has_none {
                    self.side.trouble = Some(sentence(&why));
                }
                has_none
            }
        }
    }

    fn leaves_the_draft_once_said<T: 'static>(
        &self,
        asked: impl Future<Output = Result<T, ClientError>> + 'static,
        said: Option<Posted>,
        is_done: impl FnOnce(&T) -> bool + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, ClientError>> {
        let hub = self.hub.clone();
        cx.spawn(async move |_, cx| {
            let answer = asked.await;
            if let Some(said) = said.filter(|_| answer.as_ref().is_ok_and(is_done)) {
                hub.update(cx, |hub, cx| hub.has_said(&said, cx));
            }
            answer
        })
    }

    fn run_extension(
        &mut self,
        it: Arc<Extension>,
        action: Value,
        said: Option<Posted>,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        let Some(known) = self.known(thread, cx) else {
            return;
        };
        let at = self.side.looking.clone();
        let call = match action.get("does").and_then(Value::as_str) {
            Some(does) => Call::Act {
                does: does.to_owned(),
                about: action["about"].clone(),
                at,
            },
            None => Call::Panel { at: action },
        };
        let listed = self.listed_for(&it, thread, cx);
        self.side.listed.clone_from(&listed);
        let project = self.hub.read(cx).index.threads.get(&thread);
        let project = project.and_then(|its| self.known_project(its.project, cx));
        let project = project.filter(|_| it.is_only_a_page());
        let host = link.clone();
        let id = it.id.clone();
        let asked = opening.within(|| {
            link.run(async move {
                let drawn = match (&project, &call) {
                    (Some(project), Call::Panel { at }) => {
                        Drawn::page(draw_page(&it, project, &listed, at.clone()).await)
                    }
                    _ => draw(host, &it, known, listed, call).await,
                };
                Ok(drawn)
            })
        });
        let is_done = |drawn: &Drawn| drawn.view.is_ok();
        let asked = self.leaves_the_draft_once_said(asked, said, is_done, cx);
        self.ask_either(asked, window, cx, move |shell, drawn, window, cx| {
            if shell.side.thread != Some(thread) || shell.side.tool().as_ref() != Some(&id) {
                return;
            }
            shell.side.waiting = false;
            let view = drawn.and_then(|drawn| {
                if shell.is_side_open() {
                    (shell.side.up, shell.side.watched) = (drawn.up, drawn.watched);
                }
                let said = drawn.said.into_iter().filter(|_| drawn.view.is_ok());
                for say in said {
                    shell.said_by(&id, thread, say, window, cx);
                }
                drawn.view
            });
            if shell.side.thread != Some(thread) || !shell.is_side_open() {
                return;
            }
            shell.watch_folder(window, cx);
            match view {
                Ok(view) => {
                    shell.side.trouble = None;
                    opening.within(|| shell.set_view(view, window, cx));
                    shown_once_drawn(opening, window, cx);
                }
                Err(why) => {
                    opening.failed(shell.hub.read(cx).fails_as());
                    shell.side.trouble = Some(sentence(&why));
                }
            }
        });
        cx.notify();
    }

    fn said_by(
        &mut self,
        extension: &str,
        thread: ThreadId,
        say: Say,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let by = extension.to_owned();
        match say {
            Say::Send { text } => {
                self.say_to(thread, vec![Block::text(text)], cx);
            }
            Say::Keep { keep: note } => self.tell(KeepNote { thread, by, note }, cx),
            Say::Choose { choice } => {
                let threads = &self.hub.read(cx).index.threads;
                let Some(project) = threads.get(&thread).map(|it| it.project) else {
                    return;
                };
                let choice = (!choice.is_null()).then_some(choice);
                let choice = Change::ProjectChoice {
                    project,
                    by,
                    choice,
                };
                self.change(choice, cx);
            }
            Say::Start { title, text, keep } => {
                let notes = (!keep.is_null()).then_some((by, keep));
                let notes = notes.into_iter().collect();
                self.start_like(thread, title, text, notes, window, cx);
            }
        }
    }

    fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(live), Some(worker)) = (self.live(cx), self.worker(cx)) else {
            return;
        };
        if let View::Page { url: Some(url) } = &view
            && let Some(at) = self.side.tabs.at.clone()
        {
            self.open_page(url, window, cx);
            return self.shut_tab(&at, window, cx);
        }
        if let View::Terminal { terminal } = &view {
            let is_old = std::mem::take(&mut self.side.has_an_old_terminal);
            let open = self.side.terminal.as_ref().filter(|_| !is_old);
            let same = open.is_some_and(|open| open.read(cx).id == *terminal);
            if !same {
                let open = cx.new(|cx| Terminal::new(&live, worker, terminal.clone(), cx));
                self.side.terminal = Some(open);
            }
            let opened = !same || self.side.view.is_none();
            if opened
                && !std::mem::take(&mut self.side.quiet)
                && let Some(open) = &self.side.terminal
            {
                open.focus_handle(cx).focus(window, cx);
            }
        }
        self.side.show(view);
        self.tell_whats_open(window, cx);
    }

    pub fn open_from_page(
        &mut self,
        name: Opens,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            Opens::Thread => {
                if let Ok(thread) = detail.parse() {
                    self.go(At::Thread(thread), window, cx);
                }
            }
            Opens::Changes => self.open_changes(detail, window, cx),
            Opens::Page => self.open_page(detail, window, cx),
            Opens::File => {
                if let Some(thread) = self.side.thread {
                    self.open_file(thread, detail.to_owned(), window, cx);
                }
            }
            Opens::Attachment => {
                let at = detail
                    .split_once('/')
                    .and_then(|(seq, index)| seq.parse().ok().zip(index.parse().ok()));
                if let Some((seq, index)) = at {
                    self.open_block(BlockRef { seq, index }, window, cx);
                }
            }
        }
    }

    pub fn render_side(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.is_side_open().then(|| self.render_tool(window, cx))
    }

    pub fn room_beside(&self, window: &Window) -> f32 {
        self.widths(window).beside_sidebar()
    }

    pub fn is_side_alone(&self, window: &Window) -> bool {
        let is_tight = !self.widths(window).has_room_for_both();
        self.is_side_open() && (self.side.wide || is_tight)
    }

    fn render_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.side.newest.are_drawn();
        let look = look(cx);
        let width = self.widths(window).panel();
        let wide = self.is_side_alone(window);
        let deep = !self.side.looking.is_null();
        let lone = wide && self.kept.sidebar_hidden;
        let start = if lone {
            zoom::room_for_lights(window, px(10.), cx)
        } else {
            px(10.)
        };
        let end = titlebar::room_for_buttons(window, px(10.));
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(titlebar::HEADER))
            .pl(start)
            .pr(end)
            .children(lone.then(|| self.render_sidebar_toggle(cx)))
            .child(self.render_strip(
                if wide {
                    self.room_beside(window)
                } else {
                    width
                } - f32::from(end - px(10.)),
                cx,
            ));
        let back = deep.then(|| {
            ui::button("tool-back", "Back", Weight::Quiet, cx)
                .flex_row_reverse()
                .justify_end()
                .hangs_left()
                .text_color(look.quiet)
                .child(ui::icon("arrow-left").text_color(look.quiet))
                .on_click(cx.listener(|shell, _, window, cx| {
                    let up = shell.side.up.clone();
                    shell.show_tool(up, window, cx);
                }))
        });
        let save = self.file_on_screen(cx);
        let save = save.map(|linked| self.render_save(linked, cx));
        let up = (back.is_some() || save.is_some()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .px(px(16.))
                .pb(px(6.))
                .children(back)
                .child(div().flex_1())
                .children(save)
        });
        let view = self.side.view.clone();
        let at = self.side.tabs.at.clone();
        let key = self.side.tool().unwrap_or_default();
        let is_said_above = self.has_trial_trouble();
        let body = match (view, &self.side.trouble) {
            _ if at.is_none() => self.render_overview(window, cx),
            _ if at == Some(Key::Things) => self.render_all_things(cx),
            (None, Some(_)) if is_said_above => div().into_any_element(),
            (_, Some(trouble)) if !is_said_above => div()
                .px(px(16.))
                .child(ui::quiet(trouble.clone(), cx))
                .into_any_element(),
            _ if let Some(Key::Page(url)) = &at => self.render_page(url, cx),
            _ if let Some(Key::Block { .. }) = &at => {
                let large = at.as_ref().and_then(|at| self.side.larges.get(at));
                large.map_or_else(|| div().into_any_element(), |large| large.render(cx))
            }
            _ if let Some(key @ Key::Picture(_)) = &at => self.render_picture(key, cx),
            _ if let Some(Key::Screen { by, id }) = &at => self.render_screen(by, id, cx),
            (Some(View::Terminal { .. }), _) => self.render_terminal(cx),
            (Some(View::PullRequest(its)), _) => self.render_pull_request_view(&its, window, cx),
            (Some(view @ View::Graph { .. }), _) => div()
                .size_full()
                .px(px(8.))
                .pb(px(8.))
                .child(self.render_view(&view, key, window, cx))
                .into_any_element(),
            (Some(view), _) => div()
                .id("tool")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.side.scroll)
                .vertical_scrollbar(&self.side.scroll)
                .px(px(AROUND))
                .pb(px(20.))
                .child(self.render_view(&view, key, window, cx))
                .into_any_element(),
            (None, _) => div().into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .map(|panel| {
                if wide {
                    panel.flex_1().min_w_0()
                } else {
                    panel.flex_none().w(px(width))
                }
            })
            .h_full()
            .bg(look.ink)
            .rounded(px(10.))
            .child(head)
            .children(up)
            .children(self.render_trial(cx))
            .child(div().flex_1().min_h_0().child(body))
            .when(!wide, |panel| {
                panel.child(self.render_edge(Edge::Panel, cx))
            })
            .into_any_element()
    }

    fn render_page(&self, url: &str, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let is_here = self.worker(cx).is_some_and(|worker| hub.is_here(worker));
        let opens_elsewhere = is_here || local_port(url).is_none();
        let page = self.side.pages.get(&Key::Page(url.to_owned()));
        page.map_or_else(
            || div().into_any_element(),
            |page| page.render(url, opens_elsewhere, &self.holes, cx),
        )
    }

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(terminal) = self.side.terminal.clone() else {
            return div().into_any_element();
        };
        if !terminal.read(cx).closed {
            return terminal.into_any_element();
        }
        div()
            .p(px(16.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(10.))
            .child(ui::quiet("This terminal closed.", cx))
            .child(
                ui::button("new-terminal", "Open a terminal", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| {
                        shell.side.terminal = None;
                        shell.show_tool(Value::Null, window, cx);
                    }),
                ),
            )
            .into_any_element()
    }

    pub fn render_view(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        match view {
            View::Column { children } => {
                let children = self.render_each(children, &key, window, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(children)
                    .into_any_element()
            }
            View::Heading { text } => ui::label(text.clone(), cx).pt(px(6.)).into_any_element(),
            View::Text { text } => div()
                .text_size(ui::CONTROL)
                .line_height(relative(1.5))
                .child(text.clone())
                .into_any_element(),
            View::Markdown { text } => render_markdown(text, &key, cx),
            View::Quiet { text } => ui::quiet(text.clone(), cx)
                .line_height(relative(1.5))
                .into_any_element(),
            View::Facts { rows, code } => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(ui::CONTROL)
                .children(rows.iter().map(|(name, value)| {
                    let value = if code.contains(name) {
                        mono(value.clone())
                    } else {
                        div().child(value.clone())
                    };
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.))
                                .text_color(look.quiet)
                                .child(name.clone()),
                        )
                        .child(value.flex_1().min_w_0())
                }))
                .into_any_element(),
            View::Rows { rows, find } => {
                let field = find
                    .as_ref()
                    .map(|find| self.find_field(&key, find, window, cx));
                let words = field.as_ref().map(|field| field.read(cx).value());
                let words = words.unwrap_or_default();
                let found = rows.iter().enumerate();
                let found = found.filter(|(_, row)| has_words(row, &words));
                let keyed = found.map(|(at, row)| (row, format!("{key}.{at}")));
                let is_told = |row: &Row| !row.trend.is_empty() || !row.says.is_empty();
                let found: Vec<_> = match rows.iter().any(is_told) {
                    true => {
                        let opens = rows.iter().any(|row| self.leads_to(row, cx).to.is_some());
                        let rows =
                            keyed.map(|(row, key)| self.render_told_row(row, &key, opens, cx));
                        let rows: Vec<_> = rows.collect();
                        (!rows.is_empty())
                            .then(|| group(rows))
                            .into_iter()
                            .collect()
                    }
                    false => keyed
                        .map(|(row, key)| self.render_view_row(row, key, cx))
                        .collect(),
                };
                let none = found.is_empty() && !words.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .children(field.zip(find.clone()).map(|(field, name)| {
                        let input = ui::input(&field).cleanable().aria_label(name.clone());
                        div().pb(px(8.)).child(names::field(name, input))
                    }))
                    .children(found)
                    .when(none, |rows| rows.child(ui::quiet("Nothing matches.", cx)))
                    .into_any_element()
            }
            View::Graph { boxes } => self.render_graph(boxes, &key, window, cx),
            View::Diff { path, text } => render_diff(path, text, &key, &look),
            View::Code {
                path, text, line, ..
            } => {
                let line = line.map(|line| {
                    let shown = Some(&self.side.line).filter(|it| it.is_at(path, line));
                    (line, shown.map(|it| (it, &self.side.scroll)))
                });
                render_code(path, text, line, &key, &look)
            }
            View::Buttons { buttons } => div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(buttons.iter().enumerate().map(|(at, button)| {
                    let key = format!("{key}.{at}");
                    match Typed::asked_by(button) {
                        Some(typed) => {
                            let its = self.render_typed(typed, &key, window, cx);
                            its.into_any_element()
                        }
                        None => self.render_view_button(button, key, cx).into_any_element(),
                    }
                }))
                .into_any_element(),
            View::Input {
                placeholder,
                button,
                action,
            } => {
                let typed = Typed::comment(placeholder, button, action);
                let its = self.render_typed(typed, &key, window, cx);
                its.into_any_element()
            }
            View::Pick { .. } => {
                let pick = Pick::of(view).map(|pick| self.render_pick(pick, key, cx));
                group(pick)
            }
            View::Bars {
                label,
                values,
                first,
                last,
            } => {
                let say = |at: usize| meh_client::words::tokens(values[at].max(0.) as u64);
                render_bars(label, values, [first, last], say, &self.holes, cx)
            }
            View::Meter { label, percent } => {
                render_meter(format!("{:?}.{key}", self.at), label, *percent, cx)
            }
            View::Shares { shares } => numbers::shares(shares, cx),
            View::Table { head, rows } => numbers::table(head, rows, cx),
            View::Nothing {
                title,
                text,
                button,
            } => div()
                .pt(px(48.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .child(ui::quiet(text.clone(), cx).text_center())
                .children(button.as_ref().map(|button| {
                    let key = format!("{key}.button");
                    div()
                        .pt(px(8.))
                        .child(self.render_view_button(button, key, cx))
                }))
                .into_any_element(),
            View::Page { .. } => ui::quiet("Nothing is running.", cx).into_any_element(),
            View::Terminal { .. } | View::PullRequest(_) => div().into_any_element(),
            View::File { .. } | View::Unknown => {
                ui::quiet("Update meh to see this.", cx).into_any_element()
            }
        }
    }

    pub fn render_view_in_rows(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if let View::Column { children } = view {
            let children = children.iter().enumerate();
            let rows = children.flat_map(|(at, child)| {
                self.render_view_in_rows(child, format!("{key}.{at}"), window, cx)
            });
            return rows.collect();
        }
        if let Some(row) = self.render_as_a_row(view, &key, window, cx) {
            return vec![row];
        }
        let its = self.render_view(view, key.clone(), window, cx);
        vec![row_of(its, &key, cx)]
    }

    fn render_as_a_row(
        &mut self,
        view: &View,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if let Some(pick) = Pick::of(view) {
            return Some(self.render_pick(pick, key.to_owned(), cx));
        }
        let View::Buttons { buttons } = view else {
            return None;
        };
        let asks = matches!(&buttons[..], [Button { ask: Some(_), .. }]);
        asks.then(|| {
            let its = self.render_view(view, key.to_owned(), window, cx);
            row_of(its, key, cx)
        })
    }

    fn render_each(
        &mut self,
        children: &[View],
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = vec![];
        let mut rows = vec![];
        for (at, child) in children.iter().enumerate() {
            let key = format!("{key}.{at}");
            if let Some(row) = self.render_as_a_row(child, &key, window, cx) {
                rows.push(row);
                continue;
            }
            if !rows.is_empty() {
                parts.push(group(std::mem::take(&mut rows)));
            }
            parts.push(self.render_view(child, key, window, cx));
        }
        parts.extend((!rows.is_empty()).then(|| group(rows)));
        parts
    }

    fn find_field(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let key = format!("find-{key}");
        if let Some(field) = self.inputs_in_view().get(&key) {
            return field.clone();
        }
        let placeholder = placeholder.to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        cx.subscribe_in(&field, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.inputs_in_view().insert(key, field.clone());
        field
    }

    fn render_view_button(
        &self,
        button: &Button,
        key: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let weight = if button.primary {
            Weight::Main
        } else {
            Weight::Plain
        };
        let (does, confirm, label) = (
            button.does.clone(),
            button.confirm.clone(),
            button.label.clone(),
        );
        let clicked = self.view_now();
        ui::button(
            SharedString::from(format!("does-{key}")),
            label.clone(),
            weight,
            cx,
        )
        .when(self.waits_in_view(), |button| button.opacity(0.6))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match (&does, &confirm) {
                (Does::Link(url), _) => shell.open_link(url, window, cx),
                (Does::Action(_), _) if shell.waits_in_view() => {}
                (Does::Action(action), confirm) => {
                    let (action, confirm) = (action.clone(), confirm.as_deref());
                    shell.acts_once_sure(action, confirm, &label, &clicked, window, cx);
                }
            }
        }))
    }

    fn leads_to(&self, row: &Row, cx: &App) -> Leads {
        let index = &self.hub.read(cx).index;
        let thread = row.thread.as_ref().and_then(|id| id.parse().ok());
        let listed = thread.and_then(|id| Some((id, index.threads.get(&id)?)));
        let mark = row.thread.as_ref().map(|_| {
            let mark = listed.map(|(_, its)| {
                let status = &its.status;
                ui::mark(status.is, status.moves(), &look(cx), cx)
            });
            let place = div().flex().flex_none().justify_center().w(ui::MARK);
            place.children(mark).into_any_element()
        });
        Leads {
            title: listed.map_or_else(|| row.title.clone(), |(_, its)| its.summary.title.clone()),
            mark: mark.or_else(|| row.icon.map(|icon| icon_of(icon, &look(cx)))),
            to: match (listed, row.open.clone()) {
                (Some((thread, _)), _) => Some(To::Thread(thread)),
                (None, open) => open.map(To::View),
            },
        }
    }

    fn follow(&self, to: To, cx: &mut Context<Self>) -> rows::Open {
        let clicked = self.view_now();
        let follow = cx.listener(move |shell, _, window, cx| match &to {
            To::Thread(thread) => shell.go(At::Thread(*thread), window, cx),
            To::View(open) => shell.look_at(open.clone(), &clicked, window, cx),
        });
        Box::new(follow)
    }

    fn render_told_row(
        &self,
        row: &Row,
        key: &str,
        others_open: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Leads { title, mark, to } = self.leads_to(row, cx);
        let is_here = matches!(to, Some(To::Thread(_)));
        let (state, icon) = match row.thread {
            Some(_) => (mark.filter(|_| is_here), None),
            None => (None, mark),
        };
        let buttons = self.buttons_of_row(row, key, cx);
        let trend =
            (!row.trend.is_empty()).then(|| numbers::trend(&row.trend, key, &self.holes, cx));
        let says = (!row.says.is_empty()).then(|| numbers::number(row.says.clone()).flex_none());
        let its = rows::Row::new(title)
            .detail(row.detail.clone())
            .below(
                row.body
                    .clone()
                    .map(|body| ui::quiet(body, cx).into_any_element()),
            )
            .below(buttons.map(IntoElement::into_any_element))
            .show_some(state)
            .show_some(trend)
            .show_some(says)
            .a_thing()
            .others_open(others_open);
        let its = match icon {
            Some(icon) => its.lead(icon),
            None => its,
        };
        match to {
            Some(to) => {
                let open = self.follow(to, cx);
                its.opens(SharedString::from(format!("row-{key}")), open)
            }
            None => its,
        }
        .render(cx)
    }

    fn buttons_of_row(&self, row: &Row, key: &str, cx: &mut Context<Self>) -> Option<Div> {
        (!row.buttons.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pt(px(4.))
                .pb(px(8.))
                .children(row.buttons.iter().enumerate().map(|(at, button)| {
                    self.render_view_button(button, format!("{key}.b{at}"), cx)
                }))
        })
    }

    fn render_view_row(&self, row: &Row, key: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let Leads {
            title: name,
            mark: icon,
            to,
        } = self.leads_to(row, cx);
        let title = if row.mono {
            mono(name.clone())
        } else {
            div().text_size(ui::CONTROL).child(name.clone())
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(28.))
            .children(icon)
            .child(title.flex_1().min_w_0().truncate())
            .when(!row.detail.is_empty(), |head| {
                head.child(
                    div()
                        .flex_none()
                        .text_color(look.faint)
                        .text_size(px(12.))
                        .child(row.detail.clone()),
                )
            })
            .when_some(row.counts, |head, (added, removed)| {
                head.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(6.))
                        .font_family(crate::look::MONO)
                        .text_size(px(12.))
                        .child(div().text_color(look.added).child(format!("+{added}")))
                        .child(div().text_color(look.removed).child(format!("−{removed}"))),
                )
            });
        let buttons = self.buttons_of_row(row, &key, cx);
        let body = row.body.clone().map(|body| {
            div()
                .pb(px(6.))
                .pl(px(22.))
                .text_size(ui::CONTROL)
                .text_color(look.quiet)
                .line_height(relative(1.5))
                .child(body)
        });
        let line = div()
            .id(SharedString::from(format!("row-{key}")))
            .pl(px(row.indent as f32 * 16.))
            .rounded(px(6.))
            .child(head)
            .children(body)
            .children(buttons);
        match to {
            Some(to) => line
                .role(Role::Button)
                .named(name)
                .tab_index(0)
                .mx(px(-8.))
                .px(px(7.))
                .cursor_pointer()
                .hover(|style| style.bg(look.raise_2))
                .ring(look.focus)
                .on_click(self.follow(to, cx))
                .into_any_element(),
            None => line.into_any_element(),
        }
    }
}

pub(crate) fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        _ => None,
    }
}

enum To {
    Thread(ThreadId),
    View(Value),
}

struct Leads {
    title: String,
    mark: Option<AnyElement>,
    to: Option<To>,
}

fn icon_of(icon: Icon, look: &Look) -> AnyElement {
    let (name, colour) = match icon {
        Icon::Folder => ("folder", look.quiet),
        Icon::File => ("file", look.faint),
        Icon::Passed => ("check", look.quiet),
        Icon::Failed => ("x", look.failed),
        Icon::Running => ("loader-circle", look.quiet),
        Icon::Skipped => ("minus", look.faint),
        Icon::Person => ("user", look.quiet),
        Icon::Unknown => ("puzzle", look.faint),
    };
    let icon = ui::icon(name).size(px(14.)).text_color(colour);
    icon.into_any_element()
}

fn has_words(row: &Row, words: &str) -> bool {
    let text = format!("{} {}", row.title, row.detail).to_lowercase();
    words
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn row_of(its: AnyElement, key: &str, cx: &App) -> Stateful<Div> {
    let id = SharedString::from(format!("row-{key}"));
    let its = div().flex_1().min_w_0().child(its);
    panel(cx).min_h(px(52.)).id(id).child(its)
}

fn render_markdown(text: &str, key: &str, cx: &mut Context<Shell>) -> AnyElement {
    let shell = cx.weak_entity();
    let id = SharedString::from(format!("text-{key}"));
    let follow = move |url: &str, window: &mut Window, cx: &mut App| {
        let _ = shell.update(cx, |shell, cx| shell.open_link(url, window, cx));
    };
    let under_code = Some(look(cx).raise_2);
    ui::markdown(id, text.to_owned(), |_| ui::CONTROL, under_code, cx, follow)
}

fn render_diff(path: &str, text: &str, key: &str, look: &Look) -> AnyElement {
    let mut header = true;
    let lines: Vec<_> = text
        .lines()
        .filter_map(|line| {
            if line.starts_with("@@") {
                header = false;
            } else if header {
                return None;
            }
            let (back, front) = match line.bytes().next() {
                Some(b'+') => (Some(look.added_row), look.text),
                Some(b'-') => (Some(look.removed_row), look.text),
                Some(b'@') => (None, look.faint),
                Some(b'\\') => (None, look.faint),
                _ => (None, look.code),
            };
            Some((line.replace('\t', "    "), back, front))
        })
        .collect();
    let empty = lines.is_empty();
    code_box(path, key, look)
        .when(empty, |lines_| {
            lines_.child(
                div()
                    .px(px(12.))
                    .text_color(look.quiet)
                    .child("Can't show this one. It may be a binary file."),
            )
        })
        .child(line_list(key, lines))
        .into_any_element()
}

fn render_code(
    path: &str,
    text: &str,
    line: Option<(u32, Option<(&Line, &ScrollHandle)>)>,
    key: &str,
    look: &Look,
) -> AnyElement {
    let marked = line.map(|(line, _)| line as usize);
    let lines: Vec<_> = text
        .lines()
        .zip(1..)
        .map(|(line, number)| {
            let is_marked = Some(number) == marked;
            let (back, front) = match is_marked {
                true => (Some(look.raise_2), look.text),
                false => (None, look.code),
            };
            (line.replace('\t', "    "), back, front)
        })
        .collect();
    let shown = line.and_then(|(_, shown)| shown);
    let goes = shown.and_then(|(line, panel)| line.brings_into_view(lines.len(), panel));
    let list =
        line_list(key, lines).when_some(shown, |list, (line, _)| list.track_scroll(&line.list));
    code_box(path, key, look)
        .child(div().relative().children(goes).child(list))
        .into_any_element()
}

fn code_box(path: &str, key: &str, look: &Look) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("code-{key}")))
        .flex()
        .flex_col()
        .mx(px(-16.))
        .child(
            mono(path.to_owned())
                .px(px(16.))
                .pb(px(8.))
                .text_color(look.quiet),
        )
}

fn line_list(key: &str, lines: Vec<(String, Option<Rgba>, Rgba)>) -> UniformList {
    let count = lines.len();
    let longest = longest(lines.iter().map(|(text, ..)| text.as_str()));
    let lines = Rc::new(lines);
    let height = px((count as f32 * line::HEIGHT).min(2400.));
    uniform_list(
        SharedString::from(format!("lines-{key}")),
        count,
        move |range, _, _| {
            range
                .map(|at| {
                    let (text, back, front) = &lines[at];
                    div()
                        .h(px(line::HEIGHT))
                        .px(px(16.))
                        .whitespace_nowrap()
                        .font_family(crate::look::MONO)
                        .text_size(px(12.))
                        .text_color(*front)
                        .when_some(*back, |line, back| line.bg(back))
                        .child(text.clone())
                })
                .collect()
        },
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(longest)
    .h(height)
    .w_full()
}

fn longest<'a>(lines: impl Iterator<Item = &'a str>) -> Option<usize> {
    let widths = lines.map(|line| line.chars().count()).enumerate();
    widths.max_by_key(|(_, width)| *width).map(|(at, _)| at)
}

pub fn render_bars(
    label: &str,
    values: &[f64],
    [first, last]: [&str; 2],
    say: impl Fn(usize) -> String,
    holes: &ui::Holes,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let most = values
        .iter()
        .copied()
        .fold(0., f64::max)
        .max(f64::MIN_POSITIVE);
    let latest = values.len().saturating_sub(1);
    let bars = values.iter().enumerate().map(|(at, value)| {
        let share = (value / most).clamp(0., 1.) as f32;
        let colour = if at == latest { look.quiet } else { look.bar };
        div()
            .id(("bar", at))
            .group("bar")
            .flex_1()
            .h_full()
            .flex()
            .items_end()
            .tooltip(ui::tip(say(at), holes))
            .child(
                div()
                    .w_full()
                    .h(relative(share.max(0.02)))
                    .rounded_t(px(3.))
                    .bg(colour)
                    .group_hover("bar", |bar| bar.bg(look.text)),
            )
    });
    div()
        .max_w(px(values.len() as f32 * 50.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(ui::label(label.to_owned(), cx).whitespace_nowrap())
        .child(
            div()
                .h(px(84.))
                .flex()
                .items_end()
                .gap(px(4.))
                .children(bars),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .child(ui::quiet(first.to_owned(), cx).text_size(px(12.)))
                .child(ui::quiet(last.to_owned(), cx).text_size(px(12.))),
        )
        .into_any_element()
}

pub fn render_meter(
    id: impl Into<SharedString>,
    label: &str,
    percent: f64,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let share = (percent / 100.).clamp(0., 1.) as f32;
    div()
        .id(id.into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .role(Role::Meter)
        .aria_label(label.to_owned())
        .child(div().text_size(ui::CONTROL).child(label.to_owned()))
        .child(
            div()
                .h(px(6.))
                .rounded_full()
                .bg(look.raise_3)
                .child(motion::follow(
                    div().h_full().rounded_full().bg(look.quiet),
                    "level",
                    share,
                    |level, share| level.w(relative(share)),
                    cx,
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::longest;

    #[test]
    fn code_is_as_wide_as_its_longest_line() {
        let diff = [
            "@@ -1 +1 @@",
            "-let short = 1;",
            "+let much_longer = 1;",
            "",
        ];
        assert_eq!(longest(diff.into_iter()), Some(2));
        assert_eq!(longest([].into_iter()), None);
    }
}
