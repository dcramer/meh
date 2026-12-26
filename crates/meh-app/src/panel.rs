mod clicks;
mod code;
mod files;
mod finding;
mod html_page;
mod in_project;
mod its_view;
mod line;
mod live;
mod looks;
mod numbers;
mod opens;
mod overview;
#[cfg(all(test, target_os = "linux"))]
mod parts;
mod pick;
mod pull_request;
mod remembered;
mod strip;
mod surface;
mod tabs;
mod terminal;
mod things;
mod trial;
mod typed;
mod unfolding;
mod view;

pub(crate) use self::{files::image_format, numbers::meter};
use self::{
    finding::{Finding, Places},
    line::Line,
    remembered::{Left, Remembered},
    surface::Seen,
    things::AllThings,
};
pub use self::{
    in_project::{InProjects, WIDEST_TEXT},
    its_view::ItsView,
    surface::InputsInView,
};
use crate::{
    edge::Edge,
    hub::Status,
    large::Large,
    look::look,
    names::InPage,
    page::Page,
    preview::Preview,
    screen::Screen,
    shell::{At, Shell},
    terminal::Terminal,
    titlebar,
    ui::{self, Hangs as _, Weight},
    web::Web,
    zoom,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    opening::Opening,
    outbox::is_starting,
    query::{LiveQueries, LiveQuery, Shows},
    tabs::{Key, Tabs},
    things::ThingsIn,
    views::CHANGE,
    words,
};
use meh_link::api::{
    OnScreen,
    threads::ThingPage,
    usage::GetThreadUsage,
    views::{GetPanels, LookAtPanel, Looked, Panels},
};
use meh_proto::{
    id::ThreadId,
    ui::{Around, TERMINAL_PANEL as TERMINAL, View},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

const AROUND: f32 = 16.;

pub type Region = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Default)]
pub struct Side {
    thread: Option<ThreadId>,
    panels: LiveQueries<GetPanels>,
    there: Arc<Panels>,
    tabs: Tabs,
    things: Arc<ThingPage>,
    newest: LiveQueries<ThingsIn>,
    used: LiveQueries<GetThreadUsage>,
    all: AllThings,
    look: Option<LiveQuery<LookAtPanel>>,
    view: Option<Arc<Looked>>,
    around: Around,
    finding: Finding,
    places: Places,
    opening: Option<Opening>,
    left: Left,
    remembered: Remembered,
    trouble: Option<String>,
    looking: Value,
    shown_at: Value,
    clicked: Option<String>,
    line: Line,
    is_there: Option<bool>,
    quiet: bool,
    starting: Option<Task<()>>,
    fields: InputsInView,
    prints: BTreeSet<String>,
    turned: BTreeSet<String>,
    details_scroll: ScrollHandle,
    doing: Option<clicks::Doing>,
    terminal: Option<Entity<Terminal>>,
    has_an_old_terminal: bool,
    screen: Option<Entity<Screen>>,
    on_screen: Vec<OnScreen>,
    following: Option<Task<()>>,
    pub pages: BTreeMap<Key, Preview>,
    larges: BTreeMap<Key, Large>,
    file_view: Option<(String, Large)>,
    file_meta: BTreeMap<String, (String, u64)>,
    gallery_at: BTreeMap<Key, usize>,
    files: files::InView,
    files_to_come: VecDeque<String>,
    tries: Option<u64>,
    pub wide: bool,
    is_brief: bool,
    scroll: ScrollHandle,
    strip: strip::Strip,
    unfolded: Vec<Value>,
    unfolded_initialized: bool,
    unfolded_views: LiveQueries<LookAtPanel>,
    unfolded_seen: Option<Seen>,
    diff_nowrap: bool,
    diff_limit: BTreeMap<String, usize>,
}

impl Side {
    pub fn webs(&self, cx: &App) -> Vec<(Rc<Web>, Region)> {
        let pages = self.pages.values();
        let pages = pages.map(|page| (page.web().clone(), page.bounds.clone()));
        let larges = self
            .larges
            .values()
            .chain(self.file_view.as_ref().map(|(_, large)| large));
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
        let file = self.file_view.as_ref().map(|(path, large)| {
            let names = large.page.read(cx).names();
            (
                names,
                large.bounds.clone(),
                Some(meh_client::files::name_of(path)),
            )
        });
        names.chain(file).collect()
    }

    pub fn blocks(&self) -> impl Iterator<Item = &Entity<Page>> {
        self.larges
            .values()
            .chain(self.file_view.as_ref().map(|(_, large)| large))
            .map(|large| &large.page)
    }

    pub fn has_a_thread(&self) -> bool {
        self.thread.is_some()
    }

    pub fn let_go(&self, cx: &App) {
        self.webs(cx).iter().for_each(|(web, _)| web.let_go());
    }

    pub fn shows_threads(&self) -> Vec<ThreadId> {
        self.view().map(View::threads).unwrap_or_default()
    }

    fn seen(&self) -> Option<Seen> {
        if let Some(seen) = &self.unfolded_seen {
            return Some(seen.clone());
        }
        let shown = self.view.as_ref()?;
        Some(Seen {
            from: shown.from.clone(),
            at: looks::place_in(&self.tool()?, &self.shown_at),
        })
    }

    fn is_coming(&self) -> bool {
        let now = self.look.as_ref().map(LiveQuery::without_drawing);
        matches!(now, Some(Shows::Before { .. }))
    }

    fn own_pull_request(&self) -> Option<Value> {
        match &self.tabs.at {
            Some(Key::PullRequest(id)) => Some(json!({ "pr": id })),
            _ => None,
        }
    }

    fn leads_back(&self) -> bool {
        let search = self.around.search.as_ref();
        let is_found = search.is_some_and(|its| !its.typed.is_empty()) && self.around.up.is_none();
        let is_lost = self.trouble.is_some() || !is_found;
        let has_a_start = self.own_pull_request().is_none();
        has_a_start && !self.looking.is_null() && self.around.trail.is_empty() && is_lost
    }

    fn leave(&mut self) {
        let looking = std::mem::take(&mut self.looking);
        let is_kept = !looking.is_null() && self.own_pull_request().is_none();
        if let Some(tool) = self.tool().filter(|_| is_kept) {
            self.left.insert(tool, looking);
        }
        self.look = None;
        self.view = None;
        self.around = Around::default();
        self.finding = Finding::default();
        self.places = Places::default();
        self.opening = None;
        self.starting = None;
        self.shown_at = Value::Null;
        self.clicked = None;
        self.line = Line::default();
        self.file_view = None;
        self.files.clear();
        self.files_to_come.clear();
        self.screen = None;
        self.trouble = None;
        self.quiet = false;
        self.is_brief = false;
        self.scroll = ScrollHandle::new();
        self.reset_unfolded();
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
        let tabs = thread.and_then(kept).unwrap_or_default().restored();
        self.side.go_to(thread, tabs);
        if thread.is_some() {
            self.follow_screens(window, cx);
            self.follow_panels(window, cx);
            self.follow_usage(cx);
            self.things_changed(window, cx);
        }
        if self.has_started(cx) {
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
            self.follow_panels(window, cx);
            self.show_tab(window, cx);
        }
    }

    pub fn side_left(&mut self) {
        self.side.go_to(None, Tabs::default());
    }

    pub fn side_lost(&mut self) {
        self.side.is_there = Some(false);
    }

    fn side_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.side.terminal.as_ref();
        let has_one = open.is_some();
        self.side.quiet = !open.is_some_and(|open| open.focus_handle(cx).is_focused(window));
        self.side.has_an_old_terminal = has_one;
        self.side.panels.asks_again();
        if let Some(look) = &self.side.look {
            look.asks_again();
        }
        self.side.unfolded_views.asks_again();
        self.side.following = None;
        self.follow_screens(window, cx);
        if self.is_terminal_shown() {
            self.start_terminal(window, cx);
        }
    }

    pub fn side_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        self.things_changed(window, cx);
        self.follow_usage(cx);
        let hub = self.hub.read(cx);
        let worker = hub.index.threads.get(&thread).map(|listed| listed.worker);
        let is_online = worker.is_some_and(|id| hub.index.device(id).is_online());
        let is_there = hub.status == Status::Online && is_online;
        if self.side.is_there.replace(is_there) == Some(false) && is_there {
            self.side_back(window, cx);
        }
        self.follow_screens(window, cx);
        self.follow_panels(window, cx);
        self.follow_look(window, cx);
        self.follow_unfolded(cx);
        self.see_panel(window, cx);
    }

    fn follow_usage(&mut self, cx: &App) {
        let thread = self.side.thread.filter(|_| self.is_side_open());
        let its = thread.map(|thread| GetThreadUsage { thread });
        self.side.used.are(&self.hub.read(cx).board, its);
    }

    pub fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.leave();
        self.side.wide = false;
        self.keep(cx, |kept| kept.panel_open = false);
        self.follow_usage(cx);
        self.follow_panels(window, cx);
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
        self.side.panels.are_drawn();
        let look = look(cx);
        let mut newest = self.side.tabs.open.iter().rev();
        let news = newest.find(|tab| self.has_news(&tab.key, cx)).map(|tab| {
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
        let changed = self.that_opens(CHANGE, cx);
        let changed = changed.and_then(|it| self.side.plugin(&it)?.badge);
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
        self.side.panels.are_drawn();
        if let Some(look) = &self.side.look {
            look.now();
        }
        let look = look(cx);
        let width = self.widths(window).panel();
        let wide = self.is_side_alone(window);
        let across = match wide {
            true => self.room_beside(window),
            false => width,
        };
        self.marks_whats_chosen(window, cx);
        let lone = wide && self.is_sidebar_hidden(window);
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
            .children(lone.then(|| self.render_sidebar_toggle(window, cx)))
            .child(self.render_strip(across - f32::from(end - px(10.)), cx));
        let up = self.side.around.up.clone();
        let in_html = self.html_back(up.as_ref(), cx);
        let leads_back = match &in_html {
            Some(to) => to.is_some(),
            None => self.side.leads_back(),
        };
        let back = leads_back.then(|| {
            let all = self.how_many_pull_requests(cx);
            let back = all.map_or_else(|| "Back".to_owned(), |all| format!("All {all}"));
            ui::button("tool-back", back, Weight::Quiet, cx)
                .flex_row_reverse()
                .justify_end()
                .hangs_left()
                .text_color(look.quiet)
                .child(ui::icon("arrow-left").text_color(look.quiet))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if in_html.is_some() {
                        return shell.go_back_in_html(up.as_ref(), window, cx);
                    }
                    let up = shell.side.up();
                    shell.show_tool(up, window, cx);
                }))
        });
        let save = self.save_on_screen(cx);
        let mut save = save.map(|action| self.render_save_action(action, cx));
        let find = self.render_find(cx);
        let has_a_way = !self.side.around.trail.is_empty();
        let way = has_a_way.then(|| self.render_way(save.take(), across, cx));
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
        let shown = self.side.view.clone();
        let view = shown.as_deref().and_then(looks::seen);
        let at = self.side.tabs.at.clone();
        let key = self.side.tool().unwrap_or_default();
        let is_said_above = self.has_trial_trouble(cx);
        let body = match (view, self.side_trouble(cx)) {
            _ if at.is_none() => self.render_overview(window, cx),
            _ if at == Some(Key::Things) => self.render_all_things(cx),
            (None, Some(_)) if is_said_above => div().into_any_element(),
            (_, Some(trouble)) if !is_said_above => div()
                .px(px(16.))
                .child(ui::quiet(trouble, cx))
                .into_any_element(),
            _ if let Some(Key::Page(url)) = &at => self.render_page(url, cx),
            _ if matches!(
                &at,
                Some(Key::Block { .. } | Key::File(_) | Key::Picture(_) | Key::Gallery(_))
            ) =>
            {
                let large = at.as_ref().and_then(|at| self.side.larges.get(at));
                large.map_or_else(|| div().into_any_element(), |large| large.render(cx))
            }
            _ if let Some(Key::Screen { by, id }) = &at => self.render_screen(by, id, cx),
            _ if Self::is_html_page(shown.as_ref()) => self.render_html_page(cx),
            (Some(View::Terminal { .. }), _) => self.render_terminal(cx),
            (Some(View::PullRequest(its)), _) => self.render_pull_request_view(its, window, cx),
            (Some(View::PullRequests { groups }), _) => {
                self.render_pull_requests_view(groups, window, cx)
            }
            (Some(View::File { path }), _) => self.render_file_alone(path, cx),
            (Some(view), _) => div()
                .id("tool")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.side.scroll)
                .vertical_scrollbar(&self.side.scroll)
                .px(px(AROUND))
                .pb(px(20.))
                .child(self.render_view(view, key, window, cx))
                .into_any_element(),
            (None, _) => div()
                .px(px(16.))
                .text_color(look.quiet)
                .text_size(ui::CONTROL)
                .children(self.side.is_slow().then(|| ui::busy("Loading", cx)))
                .into_any_element(),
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
            .children(find)
            .children(way)
            .children(up)
            .children(self.render_trial(cx))
            .child(div().flex_1().min_h_0().child(body))
            .when(!wide, |panel| {
                panel.child(self.render_edge(Edge::Panel, cx))
            })
            .into_any_element()
    }
}
