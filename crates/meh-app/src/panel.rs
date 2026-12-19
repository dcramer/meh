mod extensions;
mod line;
mod overview;
mod permissions;
mod strip;
mod trial;

pub use self::{
    extensions::Loaded,
    permissions::{Permissions, names},
    trial::Agreed,
};
use self::{
    extensions::{draw, glances, in_order, is_an_extension, place_of, services},
    line::Line,
    trial::Trial,
};
use crate::{
    edge::Edge,
    large::Large,
    launching::shown_once_drawn,
    look::{Look, look},
    motion,
    names::{self, Named as _},
    over::then,
    page::Page,
    preview::{Preview, read_url},
    screen::Screen,
    shell::{At, Shell},
    terminal::Terminal,
    ui::{self, Ring as _, Weight, mono, sentence},
    web::Web,
    zoom,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        input::{Input, InputEvent, InputState},
        text::{TextView, TextViewStyle},
    },
    *,
};
use meh_client::{
    connectors::{self, Missing},
    conversation::Waiting,
    opening::Opening,
    outbox::is_starting,
    said::{BlockRef, Opens},
    sidebar::Page as Settings,
    tabs::{Key, Tab, Tabs, Things, local_port},
    words,
};
use meh_extensions::{Call, Extension, Say, ours};
use meh_link::{
    api::{OnScreen, ThreadCommand},
    popular::{Needs, service_name},
    shared::Op,
};
use meh_proto::{
    content::Block,
    extension::is_own,
    folder::Watched,
    id::ThreadId,
    thread::Work,
    ui::{Button, Does, Icon, Row, Shown, Tab as Plugin, View},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};

const TERMINAL: &str = "terminal";
const ASKS_AGAIN_AFTER: Duration = Duration::from_secs(60);

pub type Region = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(PartialEq)]
struct DrawnFor {
    thread: extensions::Known,
    on: Vec<String>,
    missing: Vec<(String, Missing)>,
}

#[derive(Default)]
pub struct Side {
    thread: Option<ThreadId>,
    plugins: Vec<Plugin>,
    tabs: Tabs,
    things: Things,
    view: Option<View>,
    left: BTreeMap<String, (Value, View)>,
    trouble: Option<String>,
    looking: Value,
    clicked: Option<String>,
    shown_at: Value,
    line: Line,
    up: Value,
    missing: Option<(String, Missing)>,
    watched: Vec<Watched>,
    glanced: Vec<Watched>,
    watching: Option<(Vec<Watched>, Task<()>)>,
    drawn_for: Option<DrawnFor>,
    pub trial: Trial,
    seen: u64,
    working: Option<Work>,
    there: Option<bool>,
    quiet: bool,
    asking: Option<Task<()>>,
    waiting: bool,
    asking_again: Option<Task<()>>,
    fields: BTreeMap<String, Entity<InputState>>,
    address: Option<Entity<InputState>>,
    terminal: Option<Entity<Terminal>>,
    screen: Option<Entity<Screen>>,
    on_screen: Vec<OnScreen>,
    following: Option<Task<()>>,
    pub pages: BTreeMap<Key, Preview>,
    larges: BTreeMap<Key, Large>,
    pub wide: bool,
    is_brief: bool,
    scroll: ScrollHandle,
}

impl Side {
    pub fn webs(&self, cx: &App) -> Vec<(Rc<Web>, Region)> {
        let pages = self.pages.values();
        let pages = pages.map(|page| (page.web().clone(), page.bounds.clone()));
        let larges = self.larges.values();
        let larges = larges.map(|large| (large.web(cx), large.bounds.clone()));
        pages.chain(larges).collect()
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
        let key = Key::Page(url.to_owned());
        let shown = self.things.of(&key).map(|thing| thing.tab.clone());
        shown.unwrap_or_else(|| Tab::page(url))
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

    fn show(&mut self, view: View) {
        if self.shown_at != self.looking {
            self.shown_at = self.looking.clone();
            self.scroll = ScrollHandle::new();
            self.line = Line::default();
        }
        self.line.show_in(&view);
        self.view = Some(view);
    }

    fn leave(&mut self) {
        let tool = self.tool();
        let looking = std::mem::take(&mut self.looking);
        self.clicked = None;
        self.line = Line::default();
        self.up = Value::Null;
        self.missing = None;
        self.watched.clear();
        if let (Some(tool), Some(view)) = (tool, self.view.take())
            && !matches!(view, View::Terminal { .. })
        {
            self.left.insert(tool, (looking, view));
        }
        self.screen = None;
        self.trouble = None;
        self.waiting = false;
        self.asking_again = None;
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
        self.side = Side {
            thread,
            tabs: thread.and_then(kept).unwrap_or_default(),
            quiet: true,
            ..Side::default()
        };
        self.follow_trial(window, cx);
        if thread.is_some() {
            self.shut_those_turned_off(window, cx);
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
        let open = self.side.terminal.take();
        self.side.quiet = !open.is_some_and(|open| open.focus_handle(cx).is_focused(window));
        self.load_trial(window, cx);
        self.ask_plugins(window, cx);
        self.ask_glances(window, cx);
        self.side.following = None;
        self.follow_screens(window, cx);
        self.show_tool(self.side.looking.clone(), window, cx);
    }

    fn follow_screens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.extensions(cx);
        if all.iter().all(|it| it.is.screens.is_none()) || !self.has_started(cx) {
            self.side.following = None;
            return self.see_screens(&[], window, cx);
        }
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        if self.side.following.is_some() {
            return;
        }
        self.side.following = Some(cx.spawn_in(window, async move |shell, cx| {
            let mut after = 0;
            loop {
                let Ok(open) = link.see_screens(thread, after).await else {
                    let timer = cx.background_executor().timer(ASKS_AGAIN_AFTER);
                    timer.await;
                    continue;
                };
                if after == open.at {
                    continue;
                }
                after = open.at;
                let seen = shell.update_in(cx, |shell, window, cx| {
                    shell.see_screens(&open.all, window, cx);
                });
                if seen.is_err() {
                    return;
                }
            }
        }));
    }

    fn see_screens(&mut self, all: &[OnScreen], window: &mut Window, cx: &mut Context<Self>) {
        let on = self.extensions(cx);
        let icon_of = |by: &str| {
            let its = on.iter().find(|it| it.id == by)?;
            Some(its.is.screens.as_ref()?.icon.clone())
        };
        let all = all.iter().filter_map(|it| {
            let usual = icon_of(&it.by)?;
            let icon = Some(it.icon.clone()).filter(|icon| ui::has_icon(icon));
            Some(OnScreen {
                icon: icon.unwrap_or(usual),
                ..it.clone()
            })
        });
        self.side.on_screen = all.collect();
        for closed in self.side.tabs.shows(&self.side.on_screen) {
            self.shut_tab(&closed, window, cx);
        }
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
        let asked = link.tabs(thread);
        self.ask_either(asked, window, cx, move |shell, plugins, window, cx| {
            if let (Ok(plugins), true) = (plugins, shell.side.thread == Some(thread)) {
                let is_first = shell.side.plugins.iter().all(|it| !it.below);
                shell.arrange(plugins, is_an_extension);
                if is_first && shell.side.tabs.at.is_none() {
                    shell.show_tab(window, cx);
                }
            }
        });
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
            on: all.iter().map(|it| it.id.clone()).collect(),
            missing: all
                .iter()
                .filter_map(|it| self.missing_for(it, thread, cx))
                .collect(),
        })
    }

    fn missing_for(&self, it: &Extension, thread: ThreadId, cx: &App) -> Option<(String, Missing)> {
        let index = &self.hub.read(cx).index;
        let project = index.threads.get(&thread)?.project;
        let mut asks = it.is.may.ask.iter();
        asks.find_map(|to| Some((to.clone(), connectors::missing(index, project, to)?)))
    }

    fn render_missing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opens = |name: &'static str, words: &'static str, at: At, cx: &mut Context<Self>| {
            ui::button(name, words, Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, window, cx| shell.go(at, window, cx)))
                .into_any_element()
        };
        let button = match self.side.missing.as_ref()?.1 {
            Missing::GitHub => ui::button("sign-in-to-github", "Sign in", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.sign_in_to_github(window, cx)))
                .into_any_element(),
            Missing::SignIn(id) => self.connector_sign_in(id, cx).into_any_element(),
            Missing::New(it) => {
                let index = &self.hub.read(cx).index;
                let listed = self.side.thread.and_then(|it| index.threads.get(&it));
                let project = listed.and_then(|it| index.state.projects.get(&it.project));
                let group = project.and_then(|it| it.group.clone());
                self.render_connect_to(it, group, cx)
            }
            Missing::Token => opens("open-github", "GitHub", At::GitHub, cx),
            Missing::GitHubInThisBuild => return None,
            Missing::OtherGroup | Missing::Unknown => {
                let at = At::Settings(Settings::Connectors);
                opens("open-connectors", "Connectors", at, cx)
            }
        };
        let row = div().flex().justify_center().pt(px(14.)).child(button);
        Some(row.into_any_element())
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
        let watch = watched.clone();
        let watching = cx.spawn_in(window, async move |shell, cx| {
            let has_changed = loop {
                match link.watch(thread, watch.clone()).await {
                    Ok(false) => {}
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
        let has_tab = |it: &Extension| it.is.panel.is_some() || it.trial.is_some();
        let may_still_load = |id: &str| is_own(id) && self.side.trial.is_loading();
        let tabs = self.side.tabs.open.iter().map(|tab| tab.key.clone());
        let off = tabs.filter(|key| match key {
            Key::Tool(id) => {
                is_an_extension(id)
                    && !may_still_load(id)
                    && on.iter().all(|on| on.id != *id || !has_tab(on))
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

    fn open_with(&mut self, what: &str, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.that_opens(what, cx) else {
            let how = "Turn it on in Settings, under Extensions.";
            let off = ours()
                .iter()
                .filter(|it| it.is.opens.as_deref() == Some(what));
            for it in off {
                self.failed(format!("{} is off", it.is.shown_as().name), how, cx);
            }
            return;
        };
        let at = match path {
            "" => Value::Null,
            path => json!({ what: path }),
        };
        let clicked = (what == "file").then(|| path.to_owned());
        self.open_clicked(&it.id, at, clicked, window, cx);
    }

    pub fn side_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        self.follow_trial(window, cx);
        let hub = self.hub.read(cx);
        let worker = hub.index.threads.get(&thread).map(|listed| listed.worker);
        let info = worker.and_then(|worker| hub.index.workers.get(&worker));
        let there = hub.cut_off().is_none() && info.is_some_and(|info| info.online);
        if self.side.there.replace(there) == Some(false) && there {
            return self.side_back(window, cx);
        }
        let now = self.drawn_for(thread, cx);
        if let Some(was) = &self.side.drawn_for
            && Some(was) != now.as_ref()
        {
            let is_connected = now.is_some_and(|now| now.missing != was.missing);
            if is_connected && self.side.trial.is_on() {
                self.load_trial(window, cx);
            }
            self.draw_extensions_again(window, cx);
        }
        let Some(listed) = self.hub.read(cx).index.threads.get(&thread) else {
            return;
        };
        let (seq, working) = (listed.summary.seq, listed.summary.now().work());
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

    pub fn things_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page.read(cx);
        let is_loaded = page.thread() == self.side.thread && page.waiting() == Waiting::No;
        if self.side.thread.is_none() || !is_loaded {
            return;
        }
        page.read_things(&mut self.side.things);
        let is_seen = self.kept.panel_open;
        for shown_again in self.side.tabs.arrive(&self.side.things, is_seen) {
            self.side.larges.remove(&shown_again);
            if let Some(page) = self.side.pages.get(&shown_again) {
                page.web().reload();
            }
        }
        self.keep_tabs(cx);
        self.fill_tab(window, cx);
    }

    fn keep_tabs(&self, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let tabs = &self.side.tabs;
        let kept = &self.hub.read(cx).prefs.tabs;
        let is_kept = kept.get(&thread).unwrap_or(&Tabs::default()) == tabs;
        if !is_kept {
            let tabs = tabs.clone();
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
        self.open_clicked(id, action, None, window, cx);
    }

    fn open_clicked(
        &mut self,
        id: &str,
        action: Value,
        clicked: Option<String>,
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
        let tab = Tab {
            key: Key::Tool(plugin.id.clone()),
            icon: overview::icon_of(&plugin).to_owned(),
            name: plugin.name,
            news: false,
        };
        self.side.leave();
        self.side.tabs.open(tab);
        self.side.left.remove(&plugin.id);
        self.side.looking = action;
        self.side.clicked = clicked;
        self.show_side(window, cx);
    }

    fn not_heard_of_yet(&self, id: &str, cx: &App) -> Plugin {
        let all = self.extensions(cx);
        let its = all.iter().find(|it| it.id == id);
        let its = its.map(|it| it.is.shown_as());
        let (name, icon) = match its {
            Some(its) => (its.name.clone(), its.icon.clone()),
            None if id == TERMINAL => ("Terminal".to_owned(), "terminal".to_owned()),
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

    pub fn go_to_page(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(url), Some(from)) = (read_url(typed), self.side.tabs.at.clone()) else {
            return;
        };
        let to = self.side.tab_for(&url);
        if to.key != from
            && let Some(page) = self.side.pages.remove(&from)
        {
            self.side.pages.entry(to.key.clone()).or_insert(page);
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
        }
        self.show_side(window, cx);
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
            self.side.looking = looking;
            self.side.show(view);
        }
        self.fill_tab(window, cx);
        self.show_tool(self.side.looking.clone(), window, cx);
        cx.notify();
    }

    fn fill_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.kept.panel_open {
            return;
        }
        let (Some(at), Some(link), Some(thread)) =
            (self.side.tabs.at.clone(), self.link(cx), self.side.thread)
        else {
            return;
        };
        match &at {
            Key::Tool(_) => return,
            Key::Screen { .. } if self.side.screen.is_some() => return,
            Key::Screen { by, id } => {
                let (by, id) = (by.clone(), id.clone());
                let name = self.side.tabs.current().map(|tab| tab.name.clone());
                let name = name.unwrap_or_default();
                let screen = cx.new(|cx| Screen::new(link, thread, by, id, name, cx));
                self.side.screen = Some(screen);
            }
            Key::Page(_) if self.side.pages.contains_key(&at) => return,
            Key::Block { .. } if self.side.larges.contains_key(&at) => return,
            Key::Page(url) => {
                let page = Preview::new(link, thread, url, window, cx);
                self.side.pages.insert(at, page);
            }
            Key::Block { seq, index } => {
                let block = BlockRef {
                    seq: *seq,
                    index: *index,
                };
                let large = Large::new(block, self, window, cx);
                self.side.larges.extend(large.map(|large| (at, large)));
            }
        }
        self.tell_pages_whats_around(cx);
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

    pub fn render_side_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.side.thread.is_none() || self.kept.panel_open {
            return vec![];
        }
        let look = look(cx);
        let news = self.side.tabs.news().map(|tab| {
            let key = tab.key.clone();
            ui::button("shown", tab.name.clone(), Weight::Quiet, cx)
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
                .text_color(look.quiet)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.open_with("change", "", window, cx);
                }))
                .into_any_element()
        });
        let name = "Show the side panel";
        let open = ui::icon_button("side", "panel-right", name, &self.holes, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.show_side(window, cx)))
            .into_any_element();
        news.into_iter().chain(files).chain([open]).collect()
    }

    fn show_tool(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.looking != action {
            self.side.clicked = None;
        }
        self.side.looking = action.clone();
        self.run_tool(action, window, cx);
    }

    fn run_tool(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        let tool = self.side.tool().filter(|_| self.kept.panel_open);
        let (Some(thread), Some(tool), Some(link)) = (self.side.thread, tool, self.link(cx)) else {
            return;
        };
        self.side.waiting = true;
        let opening = Opening::of_panel(&tool, self.side.view.is_none());
        if is_an_extension(&tool) {
            let all = self.extensions(cx).into_iter();
            if let Some(it) = all.into_iter().find(|it| it.id == tool) {
                self.run_extension(it, action, opening, window, cx);
            }
            return;
        }
        let asked = opening.within(|| link.panel(thread, tool.clone(), action));
        self.ask_either(asked, window, cx, move |shell, shown, window, cx| {
            if shell.side.thread != Some(thread) || shell.side.tool().as_ref() != Some(&tool) {
                return;
            }
            shell.side.waiting = false;
            if let Ok(Shown {
                toast: Some(toast), ..
            }) = &shown
            {
                shell.done_unseen(toast.clone(), cx);
            }
            if !shell.is_side_open() {
                return;
            }
            match shown {
                Ok(shown) => {
                    shell.side.trouble = None;
                    opening.within(|| shell.set_view(shown.view, window, cx));
                    shown_once_drawn(opening, window);
                }
                Err(error) => {
                    opening.failed("refused");
                    if shell.side.view.is_some() {
                        shell.failed("Couldn't do that", &error, cx);
                    } else {
                        shell.side.trouble = Some(sentence(&error));
                    }
                }
            }
        });
        cx.notify();
    }

    fn run_extension(
        &mut self,
        it: Arc<Extension>,
        action: Value,
        opening: Opening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        if self.side.missing.take().is_some() {
            self.side.view = None;
        }
        if it.waits() {
            self.side.waiting = false;
            let view = View::Nothing {
                title: format!("Let it use {}?", services(&it.is.may)),
                text: "It can then read all that you can see there. It never gets your sign-in."
                    .into(),
            };
            self.set_view(view, window, cx);
            return shown_once_drawn(opening, window);
        }
        if let Some((host, missing)) = self.missing_for(&it, thread, cx) {
            self.side.waiting = false;
            let view = what_it_misses(service_name(&host), missing);
            self.side.missing = Some((host, missing));
            self.set_view(view, window, cx);
            return shown_once_drawn(opening, window);
        }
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
        let host = link.clone();
        let id = it.id.clone();
        let clicked = self.side.clicked.clone();
        let written = clicked.clone();
        let asked = opening.within(|| {
            link.run(async move {
                let call = match written {
                    Some(written) => match place_of(&host, thread, written).await {
                        Ok(at) => Call::Panel { at },
                        Err(why) => return Ok(Err(why)),
                    },
                    None => call,
                };
                let drawn = draw(host, &it, known, call.clone()).await;
                Ok(Ok((call, drawn)))
            })
        });
        self.ask_either(asked, window, cx, move |shell, drawn, window, cx| {
            if shell.side.thread != Some(thread) || shell.side.tool().as_ref() != Some(&id) {
                return;
            }
            if clicked.is_some() && shell.side.clicked != clicked {
                return;
            }
            shell.side.waiting = false;
            let view = drawn.flatten().and_then(|(call, drawn)| {
                if let (Some(_), Call::Panel { at }) = (shell.side.clicked.take(), call) {
                    shell.side.looking = at;
                }
                if shell.is_side_open() {
                    (shell.side.up, shell.side.watched) = (drawn.up, drawn.watched);
                    shell.side.asking_again = drawn.asked.then(|| ask_again(window, cx));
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
                    shown_once_drawn(opening, window);
                }
                Err(why) => {
                    opening.failed("refused");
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
            Say::Keep { keep } => self.tell(thread, ThreadCommand::Note { by, note: keep }, cx),
            Say::Choose { choice } => {
                let threads = &self.hub.read(cx).index.threads;
                let Some(id) = threads.get(&thread).map(|it| it.project) else {
                    return;
                };
                let choice = (!choice.is_null()).then_some(choice);
                self.change(Op::ProjectChoice { id, by, choice }, cx);
            }
            Say::Start { title, text, keep } => {
                let notes = (!keep.is_null()).then_some((by, keep));
                let notes = notes.into_iter().collect();
                self.start_like(thread, title, text, notes, window, cx);
            }
        }
    }

    fn set_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(link), Some(worker)) = (self.link(cx), self.worker(cx)) else {
            return;
        };
        if let View::Page { url: Some(url) } = &view
            && let Some(at) = self.side.tabs.at.clone()
        {
            self.open_page(url, window, cx);
            return self.shut_tab(&at, window, cx);
        }
        if let View::Terminal { terminal } = &view {
            let open = self.side.terminal.as_ref();
            let same = open.is_some_and(|open| open.read(cx).id == *terminal);
            if !same {
                let open = cx.new(|cx| Terminal::new(link, worker, terminal.clone(), cx));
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
            Opens::Changes => self.open_with("change", detail, window, cx),
            Opens::Page => self.open_page(detail, window, cx),
            Opens::File => self.open_with("file", detail, window, cx),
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
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(48.))
            .pl(start)
            .pr(px(10.))
            .children(lone.then(|| self.render_sidebar_toggle(cx)))
            .child(self.render_strip(
                if wide {
                    self.room_beside(window)
                } else {
                    width
                },
                cx,
            ));
        let up = deep.then(|| {
            div().flex().flex_none().px(px(10.)).pb(px(6.)).child(
                ui::button("tool-back", "Back", Weight::Quiet, cx)
                    .flex_row_reverse()
                    .justify_end()
                    .px(px(6.))
                    .text_color(look.quiet)
                    .child(ui::icon("arrow-left").text_color(look.quiet))
                    .on_click(cx.listener(|shell, _, window, cx| {
                        let up = shell.side.up.clone();
                        shell.show_tool(up, window, cx);
                    })),
            )
        });
        let view = self.side.view.clone();
        let is_usage = self.side.tabs.at == Some(Key::Tool("usage".to_owned()));
        let profile = self.profile(cx).filter(|_| is_usage).and_then(|id| {
            let profiles = &self.hub.read(cx).index.state.profiles;
            Some((id, format!("Everything {} used", profiles.get(&id)?.name)))
        });
        let at = self.side.tabs.at.clone();
        let key = self.side.tool().unwrap_or_default();
        let is_said_above = self.has_trial_trouble();
        let body = match (view, &self.side.trouble) {
            _ if at.is_none() => self.render_overview(window, cx),
            (None, Some(_)) if is_said_above => div().into_any_element(),
            (_, Some(trouble)) if !is_said_above => div()
                .px(px(16.))
                .child(ui::quiet(trouble.clone(), cx))
                .into_any_element(),
            _ if let Some(Key::Page(url)) = &at => self.render_page(url, cx),
            _ if let Some(Key::Block { .. }) = &at => {
                let large = at.as_ref().and_then(|at| self.side.larges.get(at));
                large.map_or_else(|| div().into_any_element(), Large::render)
            }
            _ if let Some(Key::Screen { .. }) = &at => div()
                .size_full()
                .px(px(12.))
                .pb(px(12.))
                .children(self.side.screen.clone())
                .into_any_element(),
            (Some(View::Terminal { .. }), _) => self.render_terminal(cx),
            (Some(view), _) => div()
                .id("tool")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.side.scroll)
                .vertical_scrollbar(&self.side.scroll)
                .px(px(16.))
                .pb(px(20.))
                .child(self.render_view(&view, key, window, cx))
                .children(self.render_missing(cx))
                .when_some(profile, |body, (profile, words)| {
                    body.child(
                        div().flex().pt(px(18.)).ml(px(-4.)).child(
                            div()
                                .id("all-usage")
                                .role(Role::Link)
                                .named(words.clone())
                                .tab_index(0)
                                .px(px(3.))
                                .rounded(px(6.))
                                .ring(look.focus)
                                .text_size(px(13.))
                                .text_color(look.quiet)
                                .underline()
                                .cursor_pointer()
                                .hover(|style| style.text_color(look.text))
                                .child(words)
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    shell.go(At::Profile(profile), window, cx);
                                })),
                        ),
                    )
                })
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

    fn render_view(
        &mut self,
        view: &View,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        match view {
            View::Column { children } => {
                let children: Vec<_> = children
                    .iter()
                    .enumerate()
                    .map(|(at, child)| self.render_view(child, format!("{key}.{at}"), window, cx))
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(children)
                    .into_any_element()
            }
            View::Heading { text } => ui::label(text.clone(), cx).pt(px(6.)).into_any_element(),
            View::Text { text } => div()
                .text_size(px(13.))
                .line_height(relative(1.5))
                .child(text.clone())
                .into_any_element(),
            View::Markdown { text } => render_markdown(text, &key, &look, cx),
            View::Quiet { text } => ui::quiet(text.clone(), cx)
                .line_height(relative(1.5))
                .into_any_element(),
            View::Facts { rows } => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_size(px(13.))
                .children(rows.iter().map(|(name, value)| {
                    let is_code = name == "Branch" || name == "Folder";
                    let value = if is_code {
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
                let found: Vec<_> = found
                    .filter(|(_, row)| has_words(row, &words))
                    .map(|(at, row)| self.render_view_row(row, format!("{key}.{at}"), cx))
                    .collect();
                let none = found.is_empty() && !words.is_empty();
                div()
                    .flex()
                    .flex_col()
                    .children(field.zip(find.clone()).map(|(field, name)| {
                        let input = Input::new(&field).cleanable(true).aria_label(name.clone());
                        div().pb(px(8.)).child(names::field(name, input))
                    }))
                    .children(found)
                    .when(none, |rows| rows.child(ui::quiet("Nothing matches.", cx)))
                    .into_any_element()
            }
            View::Diff { path, text } => render_diff(path, text, &key, &look),
            View::Code { path, text, line } => {
                let line = line.map(|line| {
                    let shown = Some(&self.side.line).filter(|it| it.is_at(path, line));
                    (line, shown.map(|it| (it, &self.side.scroll)))
                });
                render_code(path, text, line, &key, &look)
            }
            View::Buttons { buttons } => {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(buttons.iter().enumerate().map(|(at, button)| {
                        self.render_view_button(button, format!("{key}.{at}"), cx)
                    }))
                    .into_any_element()
            }
            View::Input {
                placeholder,
                button,
                action,
            } => {
                let field = self.view_field(&key, placeholder, action, window, cx);
                let send = (key.clone(), action.clone());
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&field)))
                    .child(
                        ui::button(
                            SharedString::from(format!("send-{key}")),
                            button.clone(),
                            Weight::Plain,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |shell, _, window, cx| {
                                shell.send_field(&send.0, &send.1, window, cx)
                            },
                        )),
                    )
                    .into_any_element()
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
            View::Nothing { title, text } => div()
                .pt(px(48.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .child(ui::quiet(text.clone(), cx).text_center())
                .into_any_element(),
            View::Page { .. } => ui::quiet("Nothing is running.", cx).into_any_element(),
            View::Terminal { .. } => div().into_any_element(),
            View::Unknown => ui::quiet("Update meh to see this.", cx).into_any_element(),
        }
    }

    fn find_field(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let key = format!("find-{key}");
        if let Some(field) = self.side.fields.get(&key) {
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
        self.side.fields.insert(key, field.clone());
        field
    }

    fn view_field(
        &mut self,
        key: &str,
        placeholder: &str,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = self.side.fields.get(key) {
            return field.clone();
        }
        let placeholder = placeholder.to_owned();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let send = (key.to_owned(), action.clone());
        cx.subscribe_in(&field, window, move |shell, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                shell.send_field(&send.0, &send.1, window, cx);
            }
        })
        .detach();
        self.side.fields.insert(key.to_owned(), field.clone());
        field
    }

    fn send_field(
        &mut self,
        key: &str,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.side.fields.get(key).cloned() else {
            return;
        };
        let text = field.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let mut action = action.clone();
        action["text"] = Value::String(text);
        field.update(cx, |field, cx| field.set_value("", window, cx));
        self.run_tool(action, window, cx);
    }

    fn render_view_button(
        &self,
        button: &Button,
        key: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        ui::button(
            SharedString::from(format!("does-{key}")),
            label.clone(),
            weight,
            cx,
        )
        .when(self.side.waiting, |button| button.opacity(0.6))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            match (&does, &confirm) {
                (Does::Link(url), _) => shell.open_link(url, window, cx),
                (Does::Action(_), _) if shell.side.waiting => {}
                (Does::Action(action), None) => shell.run_tool(action.clone(), window, cx),
                (Does::Action(action), Some(question)) => {
                    let action = action.clone();
                    let run = then(
                        move |shell: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                            shell.run_tool(action.clone(), window, cx);
                        },
                    );
                    shell.confirm(question.clone(), "", &label, run, window, cx);
                }
            }
        }))
        .into_any_element()
    }

    fn render_view_row(&self, row: &Row, key: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let icon = row.icon.map(|icon| {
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
            ui::icon(name).size(px(14.)).text_color(colour)
        });
        let title = if row.mono {
            mono(row.title.clone())
        } else {
            div().text_size(px(13.)).child(row.title.clone())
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
        let buttons = (!row.buttons.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pt(px(4.))
                .pb(px(8.))
                .children(row.buttons.iter().enumerate().map(|(at, button)| {
                    self.render_view_button(button, format!("{key}.b{at}"), cx)
                }))
        });
        let body = row.body.clone().map(|body| {
            div()
                .pb(px(6.))
                .pl(px(22.))
                .text_size(px(13.))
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
        match row.open.clone() {
            Some(open) => line
                .role(Role::Button)
                .named(row.title.clone())
                .tab_index(0)
                .mx(px(-8.))
                .px(px(7.))
                .cursor_pointer()
                .hover(|style| style.bg(look.raise_2))
                .ring(look.focus)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.show_tool(open.clone(), window, cx)
                }))
                .into_any_element(),
            None => line.into_any_element(),
        }
    }
}

fn what_it_misses(service: &str, missing: Missing) -> View {
    let (title, text) = match missing {
        Missing::GitHub | Missing::SignIn(_) => (
            format!("Sign in to {service}"),
            "This panel never gets your sign-in.".to_owned(),
        ),
        Missing::GitHubInThisBuild => (
            "This build of meh can't sign in to GitHub".to_owned(),
            "This panel needs that.".to_owned(),
        ),
        Missing::New(it) if it.is.needs == Needs::SignIn => (
            format!("Sign in to {service}"),
            "Your agents can then use it too. This panel never gets your sign-in.".to_owned(),
        ),
        Missing::New(_) => (
            format!("Add {service}"),
            "Your agents can then use it too.".to_owned(),
        ),
        Missing::Token => (
            format!("{service} needs a token"),
            "This panel never gets it.".to_owned(),
        ),
        Missing::OtherGroup => (
            format!("{service} is in another group"),
            "Only projects in that group can use it.".to_owned(),
        ),
        Missing::Unknown => (
            format!("Add {service} first"),
            "This panel needs that connector.".to_owned(),
        ),
    };
    View::Nothing { title, text }
}

fn ask_again(window: &mut Window, cx: &mut Context<Shell>) -> Task<()> {
    cx.spawn_in(window, async move |shell, cx| {
        cx.background_executor().timer(ASKS_AGAIN_AFTER).await;
        let _ = shell.update_in(cx, |shell, window, cx| {
            if !window.is_window_active() {
                shell.side.asking_again = Some(ask_again(window, cx));
                return;
            }
            shell.show_tool(shell.side.looking.clone(), window, cx);
        });
    })
}

fn has_words(row: &Row, words: &str) -> bool {
    let text = format!("{} {}", row.title, row.detail).to_lowercase();
    words
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn render_markdown(text: &str, key: &str, look: &Look, cx: &mut Context<Shell>) -> AnyElement {
    let shell = cx.weak_entity();
    let style = TextViewStyle::default()
        .heading_font_size(|_, _| px(13.))
        .table_head(StyleRefinement::default().text_color(look.quiet));
    TextView::markdown(SharedString::from(format!("text-{key}")), text.to_owned())
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
        .style(style)
        .on_link_click(move |url, _, window, cx| {
            let _ = shell.update(cx, |shell, cx| shell.open_link(url, window, cx));
        })
        .selectable(true)
        .text_size(px(13.))
        .line_height(relative(1.5))
        .text_color(look.text)
        .into_any_element()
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
    .h(height)
    .w_full()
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
        .child(div().text_size(px(13.)).child(label.to_owned()))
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
