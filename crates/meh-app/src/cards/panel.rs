mod diff_list;
mod pull_request;
mod search;

pub(crate) use self::search::first_that_fits;
use self::search::{Finding, Places, SavedPlace};
use super::{
    CardEvent, CardMenuLine, HEAVY_BYTES, OpenCard, OpenCardArgs, PanelAction, RenderCardCtx,
    WebSurface, watch,
};
use crate::{
    app_state::AppState,
    block_viewer::{BlockViewer, BlockViewerEvent, BlockViewerHost},
    html_page::{Frame, HtmlView, HtmlViewEvent},
    page::{InWindow, Page},
    panel::{
        AROUND, code,
        host::{ClickFn, Clicked, InputsInView, LinkFn, RunFn, Seen, TypedSubscription, ViewHost},
        image_format,
        layout::{self, CardFrame},
        line_scroll::Line,
        prompts::Typed,
        view,
    },
    shell::Shell,
    startup_trace::shown_once_drawn,
    theme::look,
    ui::{self, Hangs as _, Weight, sentence},
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{
    drafts::{Of, Posted},
    files::{
        self, Linked,
        view_files::{ToBring, the_one_that_saves, to_bring},
    },
    html_page::{
        CONTINUE, GATEWAY_IS_AWAY, PAGE_IS_GONE, Page as HtmlPage, PageAction, PageHost,
        PageLocation, RequestRef,
    },
    load_trace::LoadTrace,
    outbox::is_starting,
    project_icon::{self, ProjectIcon},
    query::{Fresh, LiveQueries, LiveQuery, Shows},
    views::{Clicks, FILE, SelectAction, SelectControl, To, needs_a_newer_gateway, what_opens},
};
use meh_link::api::views::{ClickInPanel, LookAtPanel, Looked, Saw};
use meh_proto::{
    cards::Kind,
    event::ReplyTo,
    id::ThreadId,
    pr::{PULL_REQUEST_PANEL, PrId},
    ui::{Around, PromptTarget, Step, View, html_page::sanitize_prompt},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    sync::Arc,
};
use tokio::sync::oneshot;

const MOST_PICTURES_AT_ONCE: usize = 8;

type Picture = Result<Arc<Image>, String>;
type InView = BTreeMap<String, Picture>;

#[derive(Debug, PartialEq, Eq)]
enum Came {
    Nothing,
    View,
    Trouble,
}

#[derive(Default, Serialize, Deserialize)]
struct SavedPanel {
    #[serde(default)]
    looking: Value,
    #[serde(default)]
    places: Vec<SavedPlace>,
    #[serde(default)]
    unfolded: Vec<Value>,
    #[serde(default)]
    diff_nowrap: bool,
}

pub(crate) fn seen_view(looked: &Looked) -> Option<&View> {
    match &looked.is {
        Saw::View(view) => Some(view),
        Saw::Failed(_) => None,
    }
}

pub(crate) fn place_in(panel: &str, looking: &Value) -> Option<Value> {
    match looking.is_null() {
        true => (panel == PULL_REQUEST_PANEL).then(|| json!({ "all": true })),
        false => Some(looking.clone()),
    }
}

fn why_not(now: &Shows<Looked>) -> Option<String> {
    match now {
        Shows::Not { why } => Some(why.clone()),
        Shows::Here { answer, is } if *is != Fresh::Coming => match &answer.is {
            Saw::Failed(why) => Some(why.clone()),
            Saw::View(_) => None,
        },
        Shows::Here { .. } | Shows::Before { .. } | Shows::NotYet { .. } => None,
    }
}

fn cant_show(view: &mut InView, path: String, why: String) {
    if !view.get(&path).is_some_and(Result::is_ok) {
        view.insert(path, Err(why));
    }
}

pub(super) struct PanelView {
    pub(super) thread: ThreadId,
    pub(super) panel: String,
    pub(super) hub: Entity<AppState>,
    title: String,
    look: Option<LiveQuery<LookAtPanel>>,
    pub(super) view: Option<Arc<Looked>>,
    pub(super) around: Around,
    finding: Finding,
    places: Places,
    opening: Option<LoadTrace>,
    pub(super) trouble: Option<String>,
    pub(super) looking: Value,
    pub(super) shown_at: Value,
    line: Line,
    fields: InputsInView,
    dirty_fields: BTreeSet<String>,
    pub(super) turned: BTreeSet<String>,
    pub(super) scroll: ScrollHandle,
    pub(super) unfolded: Vec<Value>,
    pub(super) unfolded_initialized: bool,
    pub(super) unfolded_views: LiveQueries<LookAtPanel>,
    pub(super) unfolded_seen: Option<Seen>,
    pub(super) diff_nowrap: bool,
    pub(super) diff_limit: BTreeMap<String, usize>,
    diff_list: diff_list::DiffList,
    file_view: Option<(String, Entity<BlockViewer>, [Subscription; 2])>,
    files: InView,
    files_to_come: VecDeque<String>,
    html: Option<(Entity<HtmlView>, [Subscription; 2])>,
    pub(super) is_shown: bool,
    pub(super) in_tab: bool,
}

impl EventEmitter<CardEvent> for PanelView {}

impl PanelView {
    fn new(
        thread: ThreadId,
        panel: String,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&args.hub, window, |this, _, window, cx| {
            if this.is_shown {
                this.follow_look(window, cx);
                this.sync_html(window, cx);
            } else if let Some((html, _)) = &this.html {
                let key = html.read(cx).key(cx);
                if key.is_some_and(|key| !key.is_available(&this.hub.read(cx).board)) {
                    html.update(cx, |html, cx| html.unload(cx));
                    this.html = None;
                }
            }
        })
        .detach();
        cx.on_release(|this, cx| this.clear_files(cx)).detach();
        let saved: SavedPanel = args
            .saved
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        let looking = args.initial_at.unwrap_or(saved.looking);
        let places = Places::from_saved(saved.places);
        let unfolded_initialized = !saved.unfolded.is_empty();
        let title = args.tab.map(|tab| tab.name.clone()).unwrap_or_default();
        Self {
            thread,
            panel,
            hub: args.hub,
            title,
            look: None,
            view: None,
            around: Around::default(),
            finding: Finding::default(),
            places,
            opening: None,
            trouble: None,
            looking,
            shown_at: Value::Null,
            line: Line::default(),
            fields: InputsInView::new(),
            dirty_fields: BTreeSet::new(),
            turned: BTreeSet::new(),
            scroll: ScrollHandle::new(),
            unfolded: saved.unfolded,
            unfolded_initialized,
            unfolded_views: LiveQueries::default(),
            unfolded_seen: None,
            diff_nowrap: saved.diff_nowrap,
            diff_limit: BTreeMap::new(),
            diff_list: diff_list::DiffList::default(),
            file_view: None,
            files: InView::new(),
            files_to_come: VecDeque::new(),
            html: None,
            is_shown: false,
            in_tab: args.in_tab,
        }
    }

    pub(super) fn surface_look(&self, cx: &App) -> crate::theme::AppTheme {
        let look = look(cx);
        if self.in_tab { look } else { look.on_panel() }
    }

    pub(super) fn view(&self) -> Option<&View> {
        self.view.as_deref().and_then(seen_view)
    }

    pub(super) fn seen(&self) -> Option<Seen> {
        if let Some(seen) = &self.unfolded_seen {
            return Some(seen.clone());
        }
        let shown = self.view.as_ref()?;
        Some(Seen {
            from: shown.from.clone(),
            at: place_in(&self.panel, &self.shown_at),
        })
    }

    fn is_coming(&self) -> bool {
        let now = self.look.as_ref().map(LiveQuery::without_drawing);
        matches!(now, Some(Shows::Before { .. }))
    }

    fn is_waits(&self, cx: &App) -> bool {
        self.is_coming()
            || self
                .hub
                .read(cx)
                .board
                .is_doing(|its: &Clicks<ClickInPanel>| {
                    its.asked.thread == self.thread && its.asked.panel == self.panel
                })
    }

    fn is_slow(&self) -> bool {
        let now = self.look.as_ref().map(LiveQuery::without_drawing);
        matches!(now, Some(Shows::NotYet { is_slow: true }))
    }

    fn why_old(&self) -> Option<String> {
        self.view.as_ref()?;
        let now = self.look.as_ref()?.without_drawing();
        now.here().and_then(|_| now.why_not())
    }

    fn up(&self) -> Value {
        self.around.up.clone().unwrap_or_default()
    }

    fn leads_back(&self) -> bool {
        let search = self.around.search.as_ref();
        let is_found = search.is_some_and(|its| !its.typed.is_empty()) && self.around.up.is_none();
        let is_lost = self.trouble.is_some() || !is_found;
        !self.looking.is_null() && self.around.trail.is_empty() && is_lost
    }

    fn has_started(&self, cx: &App) -> bool {
        let threads = &self.hub.read(cx).index.threads;
        !threads.get(&self.thread).is_some_and(is_starting)
    }

    fn current_scroll_offset(&self) -> Point<Pixels> {
        if self.uses_diff_list() {
            self.diff_list.scroll_offset()
        } else {
            self.scroll.offset()
        }
    }

    fn takes(&mut self, now: Shows<Looked>) -> Came {
        let is_typing = self.is_typing();
        let was_empty = self.view.is_none();
        let prev_at = self.shown_at.clone();
        let prev_scroll = self.current_scroll_offset();
        let came = takes_in(
            &mut self.view,
            &mut self.around,
            &mut self.trouble,
            &mut self.shown_at,
            &self.looking,
            &mut self.places,
            &mut self.scroll,
            &mut self.line,
            is_typing,
            now,
            || {
                self.unfolded.clear();
                self.unfolded_initialized = false;
                self.unfolded_views = Default::default();
                self.diff_limit.clear();
                self.diff_list.reset_for_navigation();
            },
        );
        if came == Came::View {
            let navigated = !was_empty && prev_at != self.shown_at;
            if navigated {
                self.places.keep(prev_at, prev_scroll);
            }
            if (was_empty || navigated) && !is_typing {
                if self.uses_diff_list() {
                    if let Some(before) = self.places.of(&self.shown_at) {
                        self.diff_list.set_pending_scroll(before);
                    } else {
                        self.diff_list.clear_pending_scroll();
                    }
                } else {
                    self.diff_list.clear_pending_scroll();
                }
            }
        }
        came
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_shown = true;
        if let Some((html, _)) = &self.html {
            html.update(cx, |html, cx| html.resume(cx));
        }
        self.follow_look(window, cx);
        self.sync_html(window, cx);
        cx.notify();
    }

    fn hidden(&mut self, cx: &mut Context<Self>) {
        if self.view.is_some() && self.shown_at == self.looking {
            self.places
                .keep(self.shown_at.clone(), self.current_scroll_offset());
        }
        self.is_shown = false;
        self.look = None;
        self.unfolded_views
            .are(&self.hub.read(cx).board, None::<LookAtPanel>);
        self.diff_list.clear_follow();
        if let Some((html, _)) = &self.html {
            html.update(cx, |html, cx| html.pause(cx));
        }
    }

    fn looks_at(&self, cx: &App) -> Option<LookAtPanel> {
        let can = self.is_shown
            && self.has_started(cx)
            && !needs_a_newer_gateway(&self.hub.read(cx).index);
        can.then(|| LookAtPanel {
            thread: self.thread,
            at: place_in(&self.panel, &self.looking),
            panel: self.panel.clone(),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        })
    }

    pub(super) fn follow_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.looks_at(cx);
        let is_new = next.as_ref() != self.look.as_ref().map(|look| look.of());
        match (&mut self.look, next) {
            _ if !is_new => {}
            (look, None) => *look = None,
            (Some(look), Some(next)) if look.of().panel == next.panel => look.turns_to(next),
            (look, Some(next)) => *look = Some(self.hub.read(cx).board.shows(next)),
        }
        if let Some(look) = self.look.as_ref().filter(|_| is_new) {
            let is_first = self.view.is_none();
            let mut opening = LoadTrace::of_panel(&look.of().panel, is_first);
            if look.without_drawing().here().is_some() {
                opening.was_here(true);
            }
            self.opening = Some(opening);
        }
        self.follow_view(window, cx);
        self.follow_unfolded(cx);
    }

    fn follow_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.look.as_ref().map(|look| look.without_drawing()) else {
            return;
        };
        if let Some(why) = why_not(&now).or_else(|| now.why_not()) {
            let why = sentence(&why);
            self.html_refresh_failed(&why, cx);
            if self.looking != self.shown_at
                && self.html_step_failed(&self.looking.clone(), &why, cx)
            {
                self.looking = self.shown_at.clone();
                return self.follow_look(window, cx);
            }
        }
        match self.takes(now) {
            Came::Nothing => return,
            Came::View => {
                if let Some(opening) = self.opening.take() {
                    shown_once_drawn(opening, window, cx);
                }
            }
            Came::Trouble => {
                if let Some(opening) = self.opening.take() {
                    opening.failed(self.hub.read(cx).fails_as());
                }
            }
        }
        cx.notify();
        if let Some(View::Page { url: Some(url) }) = self.view() {
            let url = url.clone();
            let entity = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = entity.update(cx, |_, cx| cx.emit(CardEvent::OpenPage(url)));
            });
            return;
        }
        self.search_came(window, cx);
        self.follow_files(window, cx);
        self.follow_unfolded(cx);
        self.sync_html(window, cx);
    }

    pub(super) fn show_tool(&mut self, at: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.stops_typing();
        if let Some((html, _)) = &self.html {
            html.update(cx, |html, _| html.history = None);
        }
        self.looking = at;
        self.follow_look(window, cx);
        cx.notify();
    }

    fn clear_files(&mut self, cx: &mut App) {
        for (_, entry) in std::mem::take(&mut self.files) {
            if let Ok(image) = entry {
                image.release_asset(cx);
            }
        }
    }

    fn follow_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(View::File { path }) = self.view()
            && let Some((_, mime)) = files::viewed_kind(path)
            && let Some(link) = self.hub.read(cx).link.clone()
        {
            let path = path.clone();
            let same = self.file_view.as_ref().is_some_and(|(shown, large, _)| {
                shown == &path && !large.read(cx).is_retryable(cx)
            });
            if !same {
                let host = BlockViewerHost {
                    link: &link,
                    thread: self.thread,
                    hub: &self.hub,
                    on_panel: !self.in_tab,
                };
                let large = BlockViewer::new_file(path.clone(), mime, 0, host, window, cx);
                let events = cx.subscribe_in(&large, window, |this, _, event, _, cx| match event {
                    BlockViewerEvent::Wants {
                        page,
                        thread,
                        wants,
                    } => cx.emit(CardEvent::PageWants {
                        page: page.clone(),
                        thread: *thread,
                        wants: wants.clone(),
                    }),
                    BlockViewerEvent::Failed(why) => {
                        this.file_view = None;
                        this.trouble = Some(sentence(why));
                        cx.notify();
                    }
                });
                let changed = cx.observe(&large, |_, _, cx| cx.notify());
                self.file_view = Some((path, large, [events, changed]));
            } else if let Some((_, large, _)) = &self.file_view {
                large.update(cx, |large, cx| large.refresh_file(cx));
            }
            self.clear_files(cx);
            self.files_to_come.clear();
            return;
        }
        self.file_view = None;
        let ToBring { pictures, others } = self.view().map(to_bring).unwrap_or_default();
        let removed: Vec<_> = self
            .files
            .extract_if(.., |path, _| !pictures.contains(path))
            .collect();
        for (_, entry) in removed {
            if let Ok(image) = entry {
                image.release_asset(cx);
            }
        }
        for (path, why) in others {
            if let Some(Ok(old)) = self.files.insert(path, Err(why.to_owned())) {
                old.release_asset(cx);
            }
        }
        self.files_to_come = pictures;
        for _ in 0..MOST_PICTURES_AT_ONCE {
            self.bring_the_next(window, cx);
        }
    }

    fn bring_the_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &self.view else {
            return;
        };
        let shown = Arc::downgrade(shown);
        let Some(path) = self.files_to_come.pop_front() else {
            return;
        };
        let Some(link) = self.hub.read(cx).link.clone() else {
            return;
        };
        let linked = Linked {
            thread: self.thread,
            path: path.clone(),
        };
        let asked = link
            .clone()
            .run(async move { files::whole(&link, linked).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let now = this.view.as_ref().map(Arc::downgrade);
                if !now.is_some_and(|now| now.ptr_eq(&shown)) {
                    return;
                }
                let picture = answer
                    .map_err(|error| this.hub.read(cx).why(&error))
                    .and_then(|bytes| {
                        let format = image_format(&bytes)
                            .ok_or_else(|| "that isn't a picture".to_owned())?;
                        Ok(Arc::new(Image::from_bytes(format, bytes)))
                    });
                match picture {
                    Ok(picture) => {
                        picture.claim_asset(cx);
                        if let Some(Ok(old)) = this.files.insert(path, Ok(picture)) {
                            old.release_asset(cx);
                        }
                    }
                    Err(why) => cant_show(&mut this.files, path, sentence(&why)),
                }
                this.bring_the_next(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let looked = self.view.clone().filter(|_| self.trouble.is_none());
        let has_page = looked.as_ref().is_some_and(|its| its.page.is_some());
        if !has_page {
            if let Some((html, _)) = &self.html {
                html.update(cx, |html, cx| html.unload(cx));
            }
            return;
        }
        let looked = looked.unwrap();
        let location = PageLocation::Thread(self.thread);
        let at = self.shown_at.clone();
        let is_fresh = self
            .look
            .as_ref()
            .is_some_and(|look| matches!(look.without_drawing().is(), Fresh::Now));
        let hub = self.hub.read(cx);
        if hub.link.is_none() || hub.board.has_lost_its_gateway() {
            self.html_refresh_failed(GATEWAY_IS_AWAY, cx);
        }
        let html_entity = self.ensure_html(window, cx);
        let on_panel = !self.in_tab;
        html_entity.update(cx, |html, cx| html.set_on_panel(on_panel, cx));
        if html_entity
            .read(cx)
            .is_the_same(&looked, None, location, &at)
        {
            let key = html_entity.read(cx).key(cx);
            let is_gone = key.is_some_and(|key| !key.is_available(&self.hub.read(cx).board));
            if is_gone {
                html_entity.update(cx, |html, cx| html.unload(cx));
            } else {
                html_entity.update(cx, |html, cx| html.update_look(cx));
            }
            return;
        }
        let board = &self.hub.read(cx).board;
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let page = gateway
            .zip(looked.page.as_deref())
            .and_then(|(gateway, page)| {
                HtmlPage::of(
                    (gateway, &self.panel, None, location),
                    (&looked.from, page),
                    &self.title,
                    Some(&at),
                )
            });
        let page = page.filter(|page| page.key.is_available(board));
        match page {
            Some(page) => {
                let is_shown = self.is_shown;
                html_entity.update(cx, |html, cx| {
                    if !is_shown {
                        html.pause(cx);
                    }
                    html.show(page, (looked, None, location, at), is_fresh, window, cx);
                });
            }
            None => {
                html_entity.update(cx, |html, cx| html.unload(cx));
            }
        }
    }

    fn ensure_html(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<HtmlView> {
        if let Some((html, _)) = &self.html {
            return html.clone();
        }
        let html = HtmlView::new(cx);
        let events = cx.subscribe_in(&html, window, |this, _, event, window, cx| match event {
            HtmlViewEvent::Action { frame, action } => {
                this.handle_html_action(frame.clone(), action, window, cx);
            }
        });
        let changed = cx.observe(&html, |_, _, cx| cx.notify());
        self.html = Some((html.clone(), [events, changed]));
        html
    }

    fn html_step_failed(&mut self, at: &Value, why: &str, cx: &mut Context<Self>) -> bool {
        let Some((html, _)) = self.html.as_ref().map(|(h, _)| (h.clone(), ())) else {
            return false;
        };
        let at = Some(at).filter(|at| !at.is_null());
        let fail = |host: &mut PageHost<InWindow>| host.open_failed(at, why);
        let has_failed = html
            .update(cx, |html, cx| html.with_host(cx, fail))
            .unwrap_or_default();
        if has_failed {
            html.update(cx, |html, _| html.history = html.previous.take());
        }
        has_failed
    }

    fn html_refresh_failed(&mut self, why: &str, cx: &mut Context<Self>) -> bool {
        let Some((html, _)) = self.html.as_ref().map(|(h, _)| (h.clone(), ())) else {
            return false;
        };
        let fail = |host: &mut PageHost<InWindow>| host.refresh_failed(why);
        html.update(cx, |html, cx| html.with_host(cx, fail))
            .unwrap_or_default()
    }

    fn html_back(&self, up: Option<&Value>, cx: &App) -> Option<Option<Value>> {
        let (html, _) = self.html.as_ref()?;
        html.read(cx).back(up, cx).map(|(to, _)| to)
    }

    fn go_back_in_html(&mut self, up: Option<&Value>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((html, _)) = self.html.as_ref().map(|(h, _)| (h.clone(), ())) else {
            return;
        };
        if let Some((Some(to), history)) = html.read(cx).back(up, cx) {
            self.show_tool(to, window, cx);
            html.update(cx, |html, _| html.history = history);
        }
    }

    fn handle_html_action(
        &mut self,
        frame: WeakEntity<Frame>,
        action: &PageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PageAction::OpenStep { at, replace } => {
                let Some((html, _)) = self.html.as_ref().map(|(h, _)| (h.clone(), ())) else {
                    return;
                };
                let from = html.read(cx).at().cloned().unwrap_or_default();
                let history = html.read(cx).history_after((&from, at), *replace, cx);
                let previous = html.update(cx, |html, _| html.history.take());
                self.show_tool(at.clone(), window, cx);
                html.update(cx, |html, _| {
                    (html.history, html.previous) = (history, previous);
                });
            }
            PageAction::Loaded => {
                if let Some((html, _)) = self.html.as_ref().map(|(h, _)| (h.clone(), ())) {
                    html.update(cx, |html, cx| html.focus_once_loaded(cx));
                }
            }
            PageAction::OpenThread(request, thread) => {
                emit_from_page(frame, *request, CardEvent::OpenThread(*thread), cx);
            }
            PageAction::OpenLink(request, url) => {
                emit_from_page(frame, *request, CardEvent::OpenLink(url.clone()), cx);
            }
            PageAction::Copy(request, text) => {
                emit_from_page(frame, *request, CardEvent::Copy(text.clone()), cx);
            }
            PageAction::Refresh => {
                let hub = self.hub.read(cx);
                if hub.link.is_none() || hub.board.has_lost_its_gateway() {
                    self.html_refresh_failed(GATEWAY_IS_AWAY, cx);
                } else if let Some(look) = &self.look {
                    look.asks_again();
                } else {
                    self.html_refresh_failed(PAGE_IS_GONE, cx);
                }
            }
            PageAction::OpenPrompt {
                request,
                text,
                project,
                source,
            } => {
                let prompt = CardEvent::OpenPrompt {
                    text: text.clone(),
                    project: *project,
                    source: source.clone(),
                };
                emit_from_page(frame, *request, prompt, cx);
            }
            PageAction::RunAction {
                request,
                action,
                confirm,
                user_activation,
            } => {
                let Some(clicked) = self.seen() else {
                    let _ = frame.update(cx, |frame, _| {
                        frame.settle(*request, Err(PAGE_IS_GONE.to_owned()));
                    });
                    return;
                };
                let request = *request;
                let action = action.clone();
                let user_activation = *user_activation;
                let Some(question) = confirm.clone() else {
                    let run = CardEvent::RunPanelAction(Box::new(PanelAction {
                        thread: self.thread,
                        panel: self.panel.clone(),
                        at: clicked.at,
                        from: clicked.from,
                        action,
                        said: None,
                        html_reply: Some((frame.clone(), request, user_activation)),
                    }));
                    return emit_from_page(frame, request, run, cx);
                };
                let (sure, is_sure) = oneshot::channel();
                let confirm = CardEvent::Confirm {
                    question,
                    button: CONTINUE.to_owned(),
                    danger: false,
                    reply: RefCell::new(Some(sure)),
                };
                emit_from_page(frame.clone(), request, confirm, cx);
                let thread = self.thread;
                let panel = self.panel.clone();
                cx.spawn_in(window, async move |this, cx| {
                    let is_sure = is_sure.await.is_ok();
                    let _ = this.update(cx, |_, cx| match is_sure {
                        true => cx.emit(CardEvent::RunPanelAction(Box::new(PanelAction {
                            thread,
                            panel,
                            at: clicked.at,
                            from: clicked.from,
                            action,
                            said: None,
                            html_reply: Some((frame, request, user_activation)),
                        }))),
                        false => {
                            let _ = frame.update(cx, |frame, _| frame.cancel(request));
                        }
                    });
                })
                .detach();
            }
            PageAction::ReadThreadDetails { request, read } => {
                cx.emit(CardEvent::ReadThreadDetails {
                    frame,
                    request: *request,
                    read: read.clone(),
                });
            }
            PageAction::KeyDown {
                key,
                ctrl,
                meta,
                alt,
                shift,
            } => {
                cx.emit(CardEvent::PageUsed);
                let modifiers = Modifiers {
                    control: *ctrl,
                    alt: *alt,
                    shift: *shift,
                    platform: *meta,
                    function: false,
                };
                cx.emit(CardEvent::KeyFromPage {
                    panel: self.panel.clone(),
                    key: key.clone(),
                    modifiers,
                });
            }
            PageAction::KeyUp(key) => cx.emit(CardEvent::KeyUpInPage(key.to_lowercase())),
            PageAction::PointerDown => cx.emit(CardEvent::PagePressed),
            PageAction::CoverPressed => {
                cx.emit(CardEvent::PageUsed);
                cx.emit(CardEvent::CoverPressed);
            }
        }
    }

    fn save_button(&self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.trouble.is_some() || ctx.gateway_trouble.is_some() {
            return None;
        }
        let is_picture_file = self
            .file_view
            .as_ref()
            .and_then(|(_, large, _)| large.read(cx).page.read(cx).only().map(Kind::of))
            == Some(Kind::Picture);
        if is_picture_file {
            return None;
        }
        let path = the_one_that_saves(self.view()?)?.to_owned();
        let linked = Linked {
            thread: self.thread,
            path,
        };
        let name = format!("Save {}", linked.name());
        Some(
            ui::icon_button("save-file", "download", name, ctx.holes, cx)
                .occlude()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(CardEvent::SaveFile(linked.clone()));
                }))
                .into_any_element(),
        )
    }

    fn set_in_tab(&mut self, in_tab: bool, cx: &mut Context<Self>) {
        self.in_tab = in_tab;
        let on_panel = !in_tab;
        if let Some((_, large, _)) = &self.file_view {
            let large = large.clone();
            large.update(cx, |large, cx| large.set_on_panel(on_panel, cx));
        }
        if let Some((html, _)) = &self.html {
            let html = html.clone();
            html.update(cx, |html, cx| html.set_on_panel(on_panel, cx));
        }
    }

    fn subbar_parts(&self, cx: &App) -> (Option<Vec<Step>>, Option<Option<Value>>, bool) {
        let up = self.around.up.as_ref();
        let in_html = self.html_back(up, cx);
        let trail = if !self.around.trail.is_empty() {
            Some(self.around.trail.clone())
        } else if in_html.is_none() {
            self.pull_request_trail(cx)
        } else {
            None
        };
        let leads_back = match &in_html {
            Some(to) => to.is_some(),
            None => trail.is_none() && self.leads_back() && self.panel != PULL_REQUEST_PANEL,
        };
        (trail, in_html, leads_back)
    }

    fn has_subbar(&self, cx: &App) -> bool {
        let (trail, _, leads_back) = self.subbar_parts(cx);
        trail.is_some() || leads_back
    }

    fn pull_request_trail(&self, cx: &App) -> Option<Vec<Step>> {
        if !self.leads_back() || self.panel != PULL_REQUEST_PANEL {
            return None;
        }
        let index = &self.hub.read(cx).index;
        let listed = index.threads.get(&self.thread)?;
        let all = listed.summary.pull_requests().count();
        if all <= 1 {
            return None;
        }
        let number = match self.view() {
            Some(View::PullRequest(its)) => its.is.number,
            _ => PrId::deserialize(self.looking.get("pr")?).ok()?.number(),
        };
        Some(vec![
            Step {
                label: format!("All {all}"),
                open: Some(self.up()),
            },
            Step {
                label: format!("#{number}"),
                open: None,
            },
        ])
    }

    fn render_file_alone(&self, path: &str, top_pad: Pixels, cx: &App) -> AnyElement {
        if let Some((shown, large, _)) = &self.file_view
            && shown == path
        {
            let body = large.read(cx).render(cx);
            return if self.in_tab {
                body
            } else {
                div().size_full().pb(px(8.)).child(body).into_any_element()
            };
        }
        match self.files.get(path) {
            Some(Ok(picture)) => in_the_middle(picture),
            Some(Err(_)) => layout::message_with_top(top_pad, self.render_file(path, cx)),
            None => div().into_any_element(),
        }
    }

    pub(super) fn render_file(&self, path: &str, cx: &App) -> AnyElement {
        match self.files.get(path) {
            Some(Ok(picture)) => img(picture.clone())
                .max_w_full()
                .object_fit(ObjectFit::ScaleDown)
                .into_any_element(),
            Some(Err(why)) => view::nothing(path, why, cx).into_any_element(),
            None => div().into_any_element(),
        }
    }

    fn act_with_confirm(&mut self, act: PanelAct, window: &mut Window, cx: &mut Context<Self>) {
        let Some(clicked) = act.clicked else {
            return;
        };
        let thread = self.thread;
        let panel = self.panel.clone();
        let Some(question) = act.confirm else {
            cx.emit(CardEvent::RunPanelAction(Box::new(PanelAction {
                thread,
                panel,
                at: clicked.at,
                from: clicked.from,
                action: act.action,
                said: act.said,
                html_reply: None,
            })));
            return;
        };
        let (sure, is_sure) = oneshot::channel();
        cx.emit(CardEvent::Confirm {
            question,
            button: act.button,
            danger: act.danger,
            reply: RefCell::new(Some(sure)),
        });
        cx.spawn_in(window, async move |this, cx| {
            if is_sure.await.is_ok() {
                let _ = this.update(cx, |_, cx| {
                    cx.emit(CardEvent::RunPanelAction(Box::new(PanelAction {
                        thread,
                        panel,
                        at: clicked.at,
                        from: clicked.from,
                        action: act.action,
                        said: act.said,
                        html_reply: None,
                    })));
                });
            }
        })
        .detach();
    }

    fn send_typed(
        &mut self,
        its: &str,
        typed: &Typed,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.fields.get(its).cloned();
        let Some(field) = field.filter(|_| !self.is_waits(cx)) else {
            return;
        };
        let Some(text) = crate::draft_field::input_text_for_submit(&field, cx) else {
            return;
        };
        let draft = typed.draft_in(Some(self.thread), Some(&self.panel));
        let drafts = self.hub.read(cx).drafts();
        let said = draft.as_ref().and_then(|of| drafts.says(of, &text));
        let action = match typed.sends.takes(&text) {
            Ok(action) => action,
            Err(why) if why.is_empty() => return,
            Err(why) => {
                cx.emit(CardEvent::Cant(format!("{} {why}.", typed.label)));
                return;
            }
        };
        let initial = typed.initial.clone();
        let clicked = clicked.clone();
        let Some(confirm) = typed.confirm.clone() else {
            if draft.is_none() {
                self.dirty_fields.remove(its);
                field.update(cx, |field, cx| field.set_value(initial, window, cx));
            }
            self.act_with_confirm(
                PanelAct {
                    action,
                    said,
                    confirm: None,
                    danger: typed.danger,
                    button: typed.button.clone(),
                    clicked,
                },
                window,
                cx,
            );
            return;
        };
        let (sure, is_sure) = oneshot::channel();
        cx.emit(CardEvent::Confirm {
            question: confirm,
            button: typed.button.clone(),
            danger: typed.danger,
            reply: RefCell::new(Some(sure)),
        });
        let thread = self.thread;
        let panel = self.panel.clone();
        cx.spawn_in(window, async move |this, cx| {
            if is_sure.await.is_ok() {
                let _ = this.update_in(cx, |_, window, cx| {
                    if draft.is_none() {
                        field.update(cx, |field, cx| field.set_value(initial, window, cx));
                    }
                    if let Some(clicked) = clicked {
                        cx.emit(CardEvent::RunPanelAction(Box::new(PanelAction {
                            thread,
                            panel,
                            at: clicked.at,
                            from: clicked.from,
                            action,
                            said,
                            html_reply: None,
                        })));
                    }
                });
            }
        })
        .detach();
    }

    fn render_body(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.title = ctx.title.to_owned();
        if let Some(look) = &self.look {
            look.now();
        }
        self.set_in_tab(ctx.in_tab, cx);
        self.sync_html(window, cx);
        self.marks_whats_chosen(window, cx);
        let look = look(cx);
        let up = self.around.up.clone();
        let (trail, in_html, leads_back) = self.subbar_parts(cx);
        let mut save = (ctx.in_tab || trail.is_some() || leads_back)
            .then(|| self.save_button(ctx, cx))
            .flatten();
        let find = self.render_find(cx);
        let way = trail
            .as_deref()
            .map(|trail| self.render_way(trail, save.take(), ctx.width, cx));
        let back = leads_back.then(|| {
            ui::button("tool-back", "Back", Weight::Quiet, cx)
                .flex_row_reverse()
                .justify_end()
                .hangs_left()
                .text_color(look.quiet)
                .child(ui::icon("arrow-left").text_color(look.quiet))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if in_html.is_some() {
                        return this.go_back_in_html(up.as_ref(), window, cx);
                    }
                    let up = this.up();
                    this.show_tool(up, window, cx);
                }))
        });
        let up_bar = (back.is_some() || save.is_some()).then(|| {
            let right = if save.is_some() { px(10.) } else { px(AROUND) };
            div()
                .flex()
                .flex_none()
                .items_center()
                .pl(px(AROUND))
                .pr(right)
                .children(back)
                .child(div().flex_1())
                .children(save)
        });
        let shown = self.view.clone();
        let trouble = ctx
            .gateway_trouble
            .map(str::to_owned)
            .or_else(|| self.trouble.clone());
        let key = self.panel.clone();
        CardFrame::new(ctx.host())
            .control_some(find)
            .raw_control_some(way)
            .raw_control_some(up_bar)
            .finish_with_top(|body_top| {
                let view = shown.as_deref().and_then(seen_view);
                match (view, trouble) {
                    (None, Some(_)) if ctx.has_trial_trouble => div().into_any_element(),
                    (_, Some(trouble)) if !ctx.has_trial_trouble => {
                        layout::message_with_top(body_top, ui::quiet(trouble, cx))
                    }
                    _ if shown.as_ref().is_some_and(|its| its.page.is_some()) => {
                        match self.html.as_ref().map(|(html, _)| html.read(cx)) {
                            Some(html) => match html.problem(cx) {
                                Some(why) => {
                                    layout::message_with_top(body_top, ui::quiet(sentence(why), cx))
                                }
                                None => html.render(),
                            },
                            None => div().into_any_element(),
                        }
                    }
                    (Some(view), _) => {
                        #[cfg(all(test, target_os = "linux"))]
                        crate::ui_inspector::LAST_DRAWN_VIEW
                            .with_borrow_mut(|last| *last = Some(view.clone()));
                        match view {
                            View::PullRequest(its) => {
                                self.render_pull_request_view(its, body_top, ctx, window, cx)
                            }
                            View::PullRequests { groups } => {
                                self.render_pull_requests_view(groups, body_top, ctx, window, cx)
                            }
                            View::File { path } => self.render_file_alone(path, body_top, cx),
                            _ if self.uses_diff_list() => {
                                let looked = shown.as_ref().unwrap();
                                self.render_diff_list_view(
                                    looked, view, &key, body_top, ctx, window, cx,
                                )
                            }
                            view => {
                                let entity = cx.entity();
                                let rendered = {
                                    let mut host = PanelViewHost::new(
                                        self,
                                        entity,
                                        ctx.holes.clone(),
                                        ctx.spots.clone(),
                                    );
                                    view::render_view(&mut host, view, key, window, cx)
                                };
                                ui::vertical_scroll(
                                    "tool",
                                    &self.scroll,
                                    div()
                                        .px(px(AROUND))
                                        .pt(body_top)
                                        .pb(px(20.))
                                        .child(rendered),
                                )
                                .size_full()
                                .into_any_element()
                            }
                        }
                    }
                    (None, _) => div()
                        .px(px(AROUND))
                        .pt(body_top)
                        .text_color(look.quiet)
                        .text_size(ui::CONTROL)
                        .children(self.is_slow().then(|| ui::busy("Loading", cx)))
                        .into_any_element(),
                }
            })
    }

    fn saved_state(&self) -> Value {
        let mut places = self.places.to_saved();
        if self.view.is_some() && self.shown_at == self.looking {
            let offset = self.current_scroll_offset();
            places.retain(|p| p.at != self.shown_at);
            places.insert(
                0,
                SavedPlace {
                    at: self.shown_at.clone(),
                    x: offset.x.as_f32(),
                    y: offset.y.as_f32(),
                },
            );
        }
        let has_scroll = places.iter().any(|p| p.x != 0. || p.y != 0.);
        if self.looking.is_null() && !has_scroll && self.unfolded.is_empty() && !self.diff_nowrap {
            return Value::Null;
        }
        serde_json::to_value(SavedPanel {
            looking: self.looking.clone(),
            places,
            unfolded: self.unfolded.clone(),
            diff_nowrap: self.diff_nowrap,
        })
        .unwrap_or(Value::Null)
    }
}

struct PanelAct {
    action: Value,
    said: Option<Posted>,
    confirm: Option<String>,
    danger: bool,
    button: String,
    clicked: Clicked,
}

pub(super) struct PanelViewHost<'a> {
    panel: &'a mut PanelView,
    entity: Entity<PanelView>,
    holes: ui::Holes,
    spots: ui::Spots,
}

impl<'a> PanelViewHost<'a> {
    pub(super) fn new(
        panel: &'a mut PanelView,
        entity: Entity<PanelView>,
        holes: ui::Holes,
        spots: ui::Spots,
    ) -> Self {
        Self {
            panel,
            entity,
            holes,
            spots,
        }
    }
}

impl ViewHost for PanelViewHost<'_> {
    fn hub(&self) -> Entity<AppState> {
        self.panel.hub.clone()
    }

    fn holes(&self) -> ui::Holes {
        self.holes.clone()
    }

    fn spots(&self) -> ui::Spots {
        self.spots.clone()
    }

    fn meter_scope(&self) -> String {
        format!("panel:{}:{}", self.panel.thread, self.panel.panel)
    }

    fn view_now(&self) -> Clicked {
        self.panel.seen()
    }

    fn project_icon(&self, cx: &App) -> Option<ProjectIcon> {
        let index = &self.panel.hub.read(cx).index;
        let target = index.threads.get(&self.panel.thread)?.target;
        project_icon::of_target(&index.state.projects, target)
    }

    fn waits_in_view(&self, cx: &App) -> bool {
        self.panel.is_waits(cx)
    }

    fn on_panel_ground(&self) -> bool {
        !self.panel.in_tab
    }

    fn inputs_in_view(&mut self) -> &mut InputsInView {
        &mut self.panel.fields
    }

    fn draft_of_typed(&self, typed: &Typed) -> Option<Of> {
        typed.draft_in(Some(self.panel.thread), Some(&self.panel.panel))
    }

    fn on_open(&self, to: To, _clicked: Clicked) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            let to = to.clone();
            entity.update(cx, |this, cx| match to {
                To::Thread(thread) => cx.emit(CardEvent::OpenThread(thread)),
                To::View(open) => this.show_tool(open, window, cx),
                To::Destination(_) => {}
            });
        })
    }

    fn on_open_link(&self, url: String) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            entity.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url.clone())));
        })
    }

    fn on_open_link_url(&self) -> LinkFn {
        let entity = self.entity.downgrade();
        Box::new(move |url, _, cx| {
            let _ = entity.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url.to_owned())));
        })
    }

    fn on_copy(&self, text: String) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            entity.update(cx, |_, cx| {
                cx.emit(CardEvent::Copy(text.clone()));
                cx.emit(CardEvent::Done("Copied".into()));
            });
        })
    }

    fn on_open_prompt(&self, prompt: PromptTarget) -> ClickFn {
        let entity = self.entity.clone();
        let thread = self.panel.thread;
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            let text = sanitize_prompt(&prompt.text);
            if text.trim().is_empty() {
                return;
            }
            entity.update(cx, |this, cx| {
                let project = this
                    .hub
                    .read(cx)
                    .index
                    .threads
                    .get(&thread)
                    .and_then(|listed| meh_client::id_across_versions(listed.target));
                cx.emit(CardEvent::OpenPrompt {
                    text,
                    project,
                    source: None,
                });
            });
        })
    }

    fn on_act(
        &self,
        action: Value,
        confirm: Option<String>,
        danger: bool,
        label: String,
        clicked: Clicked,
    ) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            cx.stop_propagation();
            entity.update(cx, |this, cx| {
                if !this.is_waits(cx) {
                    this.act_with_confirm(
                        PanelAct {
                            action: action.clone(),
                            said: None,
                            confirm: confirm.clone(),
                            danger,
                            button: label.clone(),
                            clicked: clicked.clone(),
                        },
                        window,
                        cx,
                    );
                }
            });
        })
    }

    fn on_pick_menu(
        &self,
        id: SharedString,
        its: SelectControl,
        _key: String,
        chosen: Option<Value>,
        clicked: Clicked,
    ) -> ClickFn {
        let entity = self.entity.clone();
        let spots = self.spots.clone();
        Box::new(move |_, _, cx| {
            let at = spots.menu(id.clone());
            let (its, chosen, clicked) = (its.clone(), chosen.clone(), clicked.clone());
            entity.update(cx, |this, cx| {
                if this.is_waits(cx) {
                    return;
                }
                let entity = cx.entity();
                let lines = its
                    .lines(chosen.as_ref())
                    .into_iter()
                    .map(|line| {
                        let entity = entity.clone();
                        let then = line.then;
                        let clicked = clicked.clone();
                        CardMenuLine {
                            label: line.label,
                            icon: line.icon,
                            project_icon: None,
                            on: line.is_on,
                            danger: false,
                            run: Rc::new(move |window, cx| {
                                let (then, clicked) = (then.clone(), clicked.clone());
                                entity.update(cx, |this, cx| match then {
                                    SelectAction::Does(action) => {
                                        this.act_with_confirm(
                                            PanelAct {
                                                action,
                                                said: None,
                                                confirm: None,
                                                danger: false,
                                                button: String::new(),
                                                clicked,
                                            },
                                            window,
                                            cx,
                                        );
                                    }
                                    SelectAction::Opens(at) => {
                                        this.show_tool(at.unwrap_or_default(), window, cx);
                                    }
                                });
                            }),
                        }
                    })
                    .collect();
                cx.emit(CardEvent::ShowMenu {
                    title: "",
                    at,
                    lines,
                });
            });
        })
    }

    fn on_send_typed(&self, its: String, typed: Rc<Typed>, clicked: Clicked) -> RunFn {
        let entity = self.entity.clone();
        Box::new(move |window, cx| {
            entity.update(cx, |this, cx| {
                this.send_typed(&its, &typed, &clicked, window, cx);
            });
        })
    }

    fn subscribe_input_change(
        &self,
        field: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let entity = self.entity.downgrade();
        window
            .subscribe(field, cx, move |_, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let _ = entity.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
    }

    fn subscribe_typed(&self, sub: TypedSubscription<'_>, window: &mut Window, cx: &mut App) {
        let entity = self.entity.downgrade();
        let hub = self.panel.hub.clone();
        let TypedSubscription {
            field,
            its,
            typed,
            clicked,
            draft,
        } = sub;
        window
            .subscribe(field, cx, move |field, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let _ = entity.update(cx, |this, cx| {
                        this.send_typed(&its, &typed, &clicked, window, cx);
                    });
                }
                if matches!(event, InputEvent::Change) {
                    if let Some(draft) = draft.as_ref() {
                        crate::draft_field::sync_input_to_draft(&field, draft, &hub, cx);
                    } else {
                        let is_dirty = field.read(cx).value().as_str() != typed.initial.as_str();
                        let key = its.clone();
                        let _ = entity.update(cx, |this, _| {
                            if is_dirty {
                                this.dirty_fields.insert(key);
                            } else {
                                this.dirty_fields.remove(&key);
                            }
                        });
                    }
                }
            })
            .detach();
    }

    fn render_panel_diff(
        &mut self,
        path: &str,
        text: &str,
        key: &str,
        cx: &App,
    ) -> Option<AnyElement> {
        let look = self.panel.surface_look(cx);
        let wrap = !self.panel.diff_nowrap;
        let limit = self.panel.diff_limit_for(key);
        let expand_key = key.to_owned();
        let entity = self.entity.clone();
        let on_reply = self.reply_menu_handler();
        if self.panel.unfolded_seen.is_some() {
            return Some(code::diff_body(
                code::DiffBody {
                    path,
                    text,
                    key,
                    wrap,
                    limit,
                    on_show_more: Box::new(move |_, _, cx| {
                        entity.update(cx, |this, cx| {
                            this.show_more_diff_lines(expand_key.clone());
                            cx.notify();
                        });
                    }),
                    on_reply,
                    holes: &self.holes,
                },
                &look,
            ));
        }
        let open_path = path.to_owned();
        let open_entity = self.entity.clone();
        let on_open_file = what_opens(&self.panel.hub.read(cx).index, FILE).map(|_| {
            Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                open_entity.update(cx, |_, cx| {
                    cx.emit(CardEvent::OpenFile(open_path.clone()));
                });
            }) as code::ClickHandler
        });
        let wrap_entity = self.entity.clone();
        Some(code::diff(
            code::StandaloneDiff {
                path,
                text,
                key,
                wrap,
                limit,
                on_toggle_wrap: Box::new(move |_, _, cx| {
                    wrap_entity.update(cx, |this, cx| {
                        this.diff_nowrap = !this.diff_nowrap;
                        cx.notify();
                    });
                }),
                on_open_file,
                on_show_more: Box::new(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.show_more_diff_lines(expand_key.clone());
                        cx.notify();
                    });
                }),
                on_reply,
                holes: &self.holes,
            },
            &look,
        ))
    }

    fn code_highlight(&self, path: &str, line: u32) -> Option<(&Line, &ScrollHandle)> {
        self.panel
            .line
            .is_at(path, line)
            .then_some((&self.panel.line, &self.panel.scroll))
    }

    fn trail_last_label(&self) -> Option<&str> {
        self.panel.around.trail.last().map(|s| s.label.as_str())
    }

    fn is_marked(&self, open: Option<&Value>) -> bool {
        self.panel.is_marked(open)
    }

    fn brings_marked_into_view(&self) -> Option<AnyElement> {
        self.panel.brings_marked_into_view()
    }

    fn render_file(&self, path: &str, cx: &App) -> AnyElement {
        self.panel.render_file(path, cx)
    }

    fn reply_menu_handler(&self) -> Option<code::ReplyMenuTarget> {
        let entity = self.entity.clone();
        let owner = entity.entity_id();
        let thread = self.panel.thread;
        Some(code::ReplyMenuTarget {
            owner,
            on_reply: Rc::new(move |at, reply_to, copy, _, cx| {
                let reply_entity = entity.clone();
                let copy_entity = entity.clone();
                let lines = crate::panel::reply_menu::menu_lines(
                    reply_to,
                    copy,
                    move |reply_to, _, cx| {
                        reply_entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::ReplyTo { thread, reply_to });
                        });
                    },
                    move |text, _, cx| {
                        copy_entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::Copy(text));
                        });
                    },
                );
                entity.update(cx, |_, cx| {
                    cx.emit(CardEvent::ShowMenu {
                        title: "",
                        at,
                        lines,
                    });
                });
            }),
        })
    }
}

fn emit_from_page(
    frame: WeakEntity<Frame>,
    request: RequestRef,
    event: CardEvent,
    cx: &mut Context<PanelView>,
) {
    let event = Box::new(event);
    cx.emit(CardEvent::FromPage {
        frame,
        request,
        event,
    });
}

fn in_the_middle(picture: &Arc<Image>) -> AnyElement {
    let picture = img(picture.clone())
        .max_w_full()
        .max_h_full()
        .object_fit(ObjectFit::ScaleDown);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(AROUND))
        .child(picture)
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal state transition helper"
)]
fn show_in(
    view: &mut Option<Arc<Looked>>,
    around: &mut Around,
    shown_at: &mut Value,
    looking: &Value,
    places: &mut Places,
    scroll: &mut ScrollHandle,
    line: &mut Line,
    is_typing: bool,
    looked: Arc<Looked>,
    reset_unfolded: impl FnOnce(),
) {
    if view.is_none() {
        *shown_at = looking.clone();
        *scroll = ScrollHandle::new();
        let before = places.of(shown_at);
        if let Some(before) = before.filter(|_| !is_typing) {
            scroll.set_offset(before);
        }
        *line = Line::default();
    } else if shown_at != looking {
        let left = std::mem::replace(shown_at, looking.clone());
        places.keep(left, scroll.offset());
        *scroll = ScrollHandle::new();
        let before = places.of(shown_at);
        if let Some(before) = before.filter(|_| !is_typing) {
            scroll.set_offset(before);
        }
        *line = Line::default();
        reset_unfolded();
    }
    if let Saw::View(v) = &looked.is {
        line.show_in(v);
    }
    *around = looked.around.clone();
    *view = Some(looked);
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal state transition helper"
)]
fn takes_in(
    view: &mut Option<Arc<Looked>>,
    around: &mut Around,
    trouble: &mut Option<String>,
    shown_at: &mut Value,
    looking: &Value,
    places: &mut Places,
    scroll: &mut ScrollHandle,
    line: &mut Line,
    is_typing: bool,
    now: Shows<Looked>,
    reset_unfolded: impl FnOnce(),
) -> Came {
    let (next_view, next_trouble) = match now {
        Shows::Before { .. } => return Came::Nothing,
        Shows::NotYet { .. } if view.is_some() => return Came::Nothing,
        Shows::NotYet { .. } => (None, None),
        Shows::Here { answer, .. } => match &answer.is {
            Saw::View(_) => (Some(answer), None),
            Saw::Failed(why) => (None, Some(sentence(why))),
        },
        Shows::Not { why } => (None, Some(sentence(&why))),
    };
    let is_shown = match (&next_view, &*view) {
        (Some(next_view), Some(shown)) => Arc::ptr_eq(next_view, shown),
        (next_view, shown) => next_view.is_none() && shown.is_none(),
    };
    if is_shown && next_trouble == *trouble {
        return Came::Nothing;
    }
    *trouble = next_trouble;
    match (next_view, trouble.as_ref()) {
        (Some(next_view), _) => {
            show_in(
                view,
                around,
                shown_at,
                looking,
                places,
                scroll,
                line,
                is_typing,
                next_view,
                reset_unfolded,
            );
            Came::View
        }
        (None, trouble) => {
            *view = None;
            *around = Around {
                search: around.search.take(),
                ..Around::default()
            };
            match trouble {
                Some(_) => Came::Trouble,
                None => Came::Nothing,
            }
        }
    }
}

pub(crate) struct PanelCard {
    entity: Entity<PanelView>,
    _watching: [Subscription; 2],
}

impl PanelCard {
    pub(crate) fn open(
        thread: ThreadId,
        panel: String,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx.new(|cx| PanelView::new(thread, panel, args, window, cx));
        let _watching = watch(&entity, window, cx);
        Self { entity, _watching }
    }
}

impl OpenCard for PanelCard {
    fn state(&self, cx: &App) -> Value {
        self.entity.read(cx).saved_state()
    }

    fn can_reopen(&self, cx: &App) -> bool {
        let view = self.entity.read(cx);
        !view
            .dirty_fields
            .iter()
            .any(|key| view.fields.contains_key(key))
    }

    fn memory_bytes(&self, cx: &App) -> usize {
        let view = self.entity.read(cx);
        let has_html = view
            .html
            .as_ref()
            .is_some_and(|(html, _)| html.read(cx).has_host());
        if has_html || view.file_view.is_some() {
            HEAVY_BYTES
        } else {
            0
        }
    }

    fn shown(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(window, cx));
    }

    fn hidden(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.hidden(cx));
    }

    fn set_in_tab(&mut self, in_tab: bool, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.set_in_tab(in_tab, cx));
    }

    fn render(&mut self, ctx: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        self.entity
            .update(cx, |view, cx| view.render_body(ctx, window, cx))
    }

    fn header_action(&self, ctx: &RenderCardCtx<'_>, cx: &mut App) -> Option<AnyElement> {
        self.entity.update(cx, |view, cx| {
            (!view.has_subbar(cx))
                .then(|| view.save_button(ctx, cx))
                .flatten()
        })
    }

    fn set_covered(&mut self, is_covered: bool, scrim: Option<String>, cx: &mut App) {
        if let Some((html, _)) = &self.entity.read(cx).html {
            let html = html.clone();
            html.update(cx, |html, cx| html.set_covered(is_covered, scrim, cx));
        }
    }

    fn surface(&self, cx: &App) -> Option<WebSurface> {
        let view = self.entity.read(cx);
        if let Some((path, large, _)) = &view.file_view {
            let large = large.read(cx);
            let names = large.page.read(cx).names();
            return Some(WebSurface {
                web: large.web(cx),
                bounds: large.bounds.clone(),
                names: Some((names, Some(meh_client::files::name_of(path)))),
            });
        }
        let (html, _) = view.html.as_ref()?;
        let html = html.read(cx);
        let (web, bounds) = html.webs(cx)?;
        let names = html.names(cx).map(|(names, _, label)| (names, label));
        Some(WebSurface { web, bounds, names })
    }

    fn why_old(&self, cx: &App) -> Option<String> {
        self.entity.read(cx).why_old()
    }

    fn block_page(&self, cx: &App) -> Option<Entity<Page>> {
        self.entity
            .read(cx)
            .file_view
            .as_ref()
            .map(|(_, large, _)| large.read(cx).page.clone())
    }

    fn ambient_reply(&self, cx: &App) -> Option<ReplyTo> {
        let view = self.entity.read(cx);
        if let Some((path, _, _)) = &view.file_view {
            return Some(ReplyTo::open_file(path.clone(), files::name_of(path)));
        }
        let path = match view.view()? {
            View::File { path } | View::Diff { path, .. } => path.as_str(),
            View::Code { path, .. } => view
                .looking
                .get("file")
                .or_else(|| view.looking.get("change"))
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .unwrap_or(path.as_str()),
            _ => return None,
        };
        (!path.is_empty()).then(|| ReplyTo::open_file(path.to_owned(), files::name_of(path)))
    }

    fn shows_threads(&self, cx: &App) -> Vec<ThreadId> {
        self.entity
            .read(cx)
            .view()
            .map(View::threads)
            .unwrap_or_default()
    }

    fn open_at(&mut self, at: Value, window: &mut Window, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.show_tool(at, window, cx));
    }

    fn focus_find(&mut self, window: &mut Window, cx: &mut App) -> bool {
        self.entity
            .update(cx, |view, cx| view.focus_find(window, cx))
    }

    fn reconnected(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, _| {
            if let Some(look) = &view.look {
                look.asks_again();
            }
            view.unfolded_views.asks_again();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::ui::{Row, Search};
    use std::prelude::v1::test;

    fn text(says: &str) -> View {
        View::Text {
            text: says.to_owned(),
        }
    }

    fn looked(is: Saw) -> Arc<Looked> {
        Arc::new(Looked {
            is,
            around: Around {
                up: Some(json!({"file": "src"})),
                ..Around::default()
            },
            from: "a".to_owned(),
            as_of: "1".to_owned(),
            page: None,
        })
    }

    fn drawn(says: &str) -> Arc<Looked> {
        looked(Saw::View(Box::new(text(says))))
    }

    fn here(answer: Arc<Looked>) -> Shows<Looked> {
        Shows::Here {
            answer,
            is: Fresh::Now,
        }
    }

    #[test]
    fn cant_show_keeps_already_loaded_picture_when_refresh_fails() {
        let mut view = InView::new();
        cant_show(&mut view, "a.png".to_owned(), "No answer.".to_owned());
        assert!(view["a.png"].is_err());
        let picture = Image::from_bytes(ImageFormat::Png, vec![]);
        view.insert("a.png".to_owned(), Ok(Arc::new(picture)));
        cant_show(&mut view, "a.png".to_owned(), "No answer.".to_owned());
        assert!(view["a.png"].is_ok());
    }

    #[test]
    fn saved_panel_roundtrips_location_scroll_and_unfolded() {
        let mut places = Places::default();
        places.keep(json!({"file": "src/main.rs"}), point(px(0.), px(-120.)));
        let saved = SavedPanel {
            looking: json!({"file": "src/main.rs"}),
            places: places.to_saved(),
            unfolded: vec![json!({"change": "src/lib.rs"})],
            diff_nowrap: true,
        };
        let value = serde_json::to_value(&saved).unwrap();
        let restored: SavedPanel = serde_json::from_value(value).unwrap();
        assert_eq!(restored.looking, json!({"file": "src/main.rs"}));
        let restored_places = Places::from_saved(restored.places);
        assert_eq!(
            restored_places.of(&json!({"file": "src/main.rs"})),
            Some(point(px(0.), px(-120.)))
        );
        assert_eq!(restored.unfolded, vec![json!({"change": "src/lib.rs"})]);
        assert!(restored.diff_nowrap);
    }

    #[derive(Default)]
    struct TestState {
        view: Option<Arc<Looked>>,
        around: Around,
        trouble: Option<String>,
        shown_at: Value,
        looking: Value,
        places: Places,
        scroll: ScrollHandle,
        line: Line,
    }

    impl TestState {
        fn takes(&mut self, now: Shows<Looked>) -> Came {
            takes_in(
                &mut self.view,
                &mut self.around,
                &mut self.trouble,
                &mut self.shown_at,
                &self.looking,
                &mut self.places,
                &mut self.scroll,
                &mut self.line,
                false,
                now,
                || {},
            )
        }
    }

    #[test]
    fn panel_refresh_with_not_yet_preserves_retained_view_search_and_scroll() {
        let mut state = TestState::default();
        let search = Search {
            label: "Find".into(),
            typed: "calc".into(),
            open: Some(json!({"file": "src"})),
        };
        let mut ans = (*drawn("results")).clone();
        ans.around.search = Some(search.clone());
        let rows = View::rows(vec![Row {
            open: Some(json!("src/calc.rs")),
            ..Row::default()
        }]);
        ans.is = Saw::View(Box::new(rows));
        let ans = Arc::new(ans);

        state.looking = search.at("calc");
        assert_eq!(state.takes(here(ans)), Came::View);
        state.scroll.set_offset(point(px(0.), px(-140.)));

        assert_eq!(state.takes(Shows::NotYet { is_slow: false }), Came::Nothing);
        assert!(state.view.is_some(), "retained view survives NotYet");
        assert_eq!(state.scroll.offset().y, px(-140.), "scroll preserved");
        assert_eq!(
            state.around.search.as_ref().map(|s| s.typed.as_str()),
            Some("calc"),
            "search preserved"
        );
    }

    #[test]
    fn whats_drawn_again_keeps_scroll_and_another_place_restores_saved_scroll() {
        let mut state = TestState::default();
        assert_eq!(state.takes(here(drawn("one"))), Came::View);
        state.scroll.set_offset(point(px(0.), px(-90.)));
        assert_eq!(state.takes(here(drawn("one again"))), Came::View);
        assert_eq!(state.scroll.offset().y, px(-90.));

        state.looking = json!({"file": "src"});
        assert_eq!(state.takes(here(drawn("two"))), Came::View);
        assert_eq!(state.scroll.offset().y, px(0.));

        state.looking = Value::Null;
        assert_eq!(state.takes(here(drawn("one"))), Came::View);
        assert_eq!(state.scroll.offset().y, px(-90.));
    }

    #[test]
    fn saved_unfolded_state_survives_initial_view_load_and_resets_on_navigation() {
        let mut state = TestState::default();
        let mut unfolded = vec![json!({"change": "src/lib.rs"})];
        let mut reset_count = 0;

        assert_eq!(
            takes_in(
                &mut state.view,
                &mut state.around,
                &mut state.trouble,
                &mut state.shown_at,
                &state.looking,
                &mut state.places,
                &mut state.scroll,
                &mut state.line,
                false,
                here(drawn("initial")),
                || {
                    unfolded.clear();
                    reset_count += 1;
                },
            ),
            Came::View
        );
        assert_eq!(
            reset_count, 0,
            "initial view load preserves restored unfolded state"
        );
        assert_eq!(unfolded, vec![json!({"change": "src/lib.rs"})]);

        state.looking = json!({"file": "src/main.rs"});
        assert_eq!(
            takes_in(
                &mut state.view,
                &mut state.around,
                &mut state.trouble,
                &mut state.shown_at,
                &state.looking,
                &mut state.places,
                &mut state.scroll,
                &mut state.line,
                false,
                here(drawn("navigated")),
                || {
                    unfolded.clear();
                    reset_count += 1;
                },
            ),
            Came::View
        );
        assert_eq!(
            reset_count, 1,
            "navigating to a different place resets unfolded state"
        );
        assert!(unfolded.is_empty());
    }
}
