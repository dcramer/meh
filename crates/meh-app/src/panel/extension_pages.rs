use super::host::Seen;
use crate::cards::panel::seen_view as seen;
use crate::{
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Unavailable as _, Weight,
        rows::{Row, group},
        sentence,
    },
};
use gpui_kit::*;
use meh_client::{
    actions::Ended,
    client_state::ClientState,
    connectors,
    query::{Fresh, LiveQuery, SAYS_LOADING_AFTER, Shows},
    sidebar::Page,
    views::{Clicks, PageHistory, place, places},
};
use meh_link::api::{
    exports::SetExport,
    views::{Clicked, Did, Inside, LookAtPage, LookAtSettings, Looked, PageOf, Saw, SettingsIn},
};
use meh_proto::{
    extension::{ExtensionId, PageId},
    ui::{Step, View},
};
use serde_json::Value;
use std::{rc::Rc, sync::Arc};

#[derive(Default)]
pub struct AccountPageNav {
    pub(crate) history: PageHistory<f32>,
    pub(crate) pending_at: Option<Option<Value>>,
    pub(crate) pending_step: Option<bool>,
    pub(crate) pending_scroll: Option<f32>,
}

impl AccountPageNav {
    pub fn clear(&mut self) {
        self.history.clear();
        self.pending_at = None;
        self.pending_step = None;
        self.pending_scroll = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Settings,
    Page(Option<PageId>),
}

impl Part {
    fn inside(self) -> Inside {
        match self {
            Self::Settings => Inside::Settings,
            Self::Page(_) => Inside::Account,
        }
    }

    fn page(self) -> Option<PageId> {
        match self {
            Self::Settings => None,
            Self::Page(page) => page,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Of {
    id: ExtensionId,
    part: Part,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DrawnFor {
    from: String,
    sign_in: String,
    signed_in: bool,
}

enum Look {
    Settings(LiveQuery<LookAtSettings>),
    Page(LiveQuery<LookAtPage>),
}

fn settings(extension: ExtensionId, at: Option<Value>) -> LookAtSettings {
    LookAtSettings {
        extension,
        at,
        supports_copy: false,
    }
}

fn page(extension: ExtensionId, page: Option<PageId>, at: Option<Value>) -> LookAtPage {
    LookAtPage {
        extension: extension.to_string(),
        page,
        of: PageOf::Account,
        at,
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: false,
        reload: false,
    }
}

impl Look {
    fn new(board: &ClientState, Of { id, part }: Of, at: Option<Value>) -> Self {
        match part {
            Part::Settings => Self::Settings(board.shows(settings(id, at))),
            Part::Page(its) => Self::Page(board.shows(page(id, its, at))),
        }
    }

    fn is_at(&self, at: Option<&Value>) -> bool {
        let is = match self {
            Self::Settings(shown) => &shown.of().at,
            Self::Page(shown) => &shown.of().at,
        };
        is.as_ref() == at
    }

    fn now(&self) -> Shows<Looked> {
        match self {
            Self::Settings(shown) => shown.now(),
            Self::Page(shown) => shown.now(),
        }
    }

    fn without_drawing(&self) -> Shows<Looked> {
        match self {
            Self::Settings(shown) => shown.without_drawing(),
            Self::Page(shown) => shown.without_drawing(),
        }
    }

    fn asks_again(&self) {
        match self {
            Self::Settings(shown) => shown.asks_again(),
            Self::Page(shown) => shown.asks_again(),
        }
    }

    fn reload(&self) {
        match self {
            Self::Settings(shown) => shown.asks_again(),
            Self::Page(shown) => shown.reload(),
        }
    }

    fn is_reloading(&self) -> bool {
        match self {
            Self::Settings(_) => false,
            Self::Page(shown) => shown.is_reloading(),
        }
    }
}

struct Good {
    its: Arc<Looked>,
    at: Option<Value>,
    is_a_step: bool,
}

impl Good {
    fn view(&self) -> Option<&View> {
        seen(&self.its)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Picked {
    key: String,
    value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
struct Trouble {
    why: String,
    at: Option<Value>,
    picked: Option<Picked>,
}

#[derive(Default)]
pub struct ItsView {
    of: Option<Of>,
    good: Option<Good>,
    trouble: Option<Trouble>,
    looking: Option<Value>,
    look: Option<Look>,
    is_awaited: bool,
    drawn: Option<Arc<Looked>>,
    takes_a_step: bool,
    before_a_new_one: Option<Option<Value>>,
    drawn_for: Option<DrawnFor>,
    picked: Option<Picked>,
    acting: Option<Rc<()>>,
    is_outdated: bool,
    slow: Option<Task<()>>,
    is_slow: bool,
}

pub(super) struct Rendered {
    pub view: Option<View>,
    pub picks_view: Option<View>,
    pub row: Option<Stateful<Div>>,
    pub says: Option<String>,
    pub up: Option<Value>,
    pub trail: Vec<Step>,
    pub updated_ms: Option<u64>,
}

impl ItsView {
    fn starts_over_for(&mut self, its: Option<&(Of, DrawnFor)>) -> bool {
        let of = its.map(|(of, _)| *of);
        let is_elses = its.is_some_and(|(of, now)| self.is_somebody_elses(of.part, now));
        let starts_over = self.of != of || is_elses;
        if starts_over {
            *self = Self {
                of,
                ..Self::default()
            };
        }
        starts_over
    }

    fn is_somebody_elses(&self, part: Part, now: &DrawnFor) -> bool {
        self.drawn_for.as_ref().is_some_and(|was| match part {
            Part::Page(_) => was != now,
            Part::Settings => was.signed_in && was.sign_in != now.sign_in,
        })
    }

    pub fn seen(&self) -> Option<Seen> {
        let good = self.good.as_ref()?;
        let at = self.before_a_new_one.as_ref().unwrap_or(&good.at);
        Some(Seen {
            from: good.its.from.clone(),
            at: at.clone(),
        })
    }

    pub fn waits(&self) -> bool {
        self.acting.is_some() || self.picked.is_some() || self.is_outdated
    }

    pub fn waits_for_action(&self) -> bool {
        self.acting.is_some() || self.is_outdated
    }

    pub fn is_reloading(&self) -> bool {
        self.look.as_ref().is_some_and(Look::is_reloading)
    }

    pub fn looking_at(&self) -> Option<&Value> {
        self.looking.as_ref()
    }

    pub fn current_up(&self) -> Option<Value> {
        self.up()
    }

    pub fn has_trouble(&self) -> bool {
        self.trouble.is_some()
    }

    pub fn is_taking_a_step(&self) -> bool {
        self.good
            .as_ref()
            .map_or(self.takes_a_step, |good| good.is_a_step)
    }

    pub(super) fn set_takes_a_step(&mut self, takes_a_step: bool) {
        self.takes_a_step = takes_a_step;
    }

    fn prepare_reload(&mut self, board: &ClientState, of: Of) -> bool {
        if self.look.is_none() {
            return false;
        }
        let target = self.looking.clone();
        let look = match self.look.take_if(|look| look.is_at(target.as_ref())) {
            Some(look) => {
                look.reload();
                look
            }
            None => {
                let look = Look::new(board, of, target);
                look.reload();
                look
            }
        };
        self.look = Some(look);
        self.awaits();
        true
    }

    pub fn is_slow(&self) -> bool {
        self.is_slow
    }

    pub fn view(&self) -> Option<&View> {
        self.good.as_ref().and_then(Good::view)
    }

    pub fn shown(&self) -> Option<(Arc<Looked>, Value)> {
        let good = self.good.as_ref()?;
        Some((good.its.clone(), good.at.clone().unwrap_or_default()))
    }

    pub fn is_awaiting(&self) -> bool {
        self.is_awaited
    }

    pub fn is_slow_to_open(&self) -> bool {
        self.is_slow && self.picked.is_none()
    }

    pub fn picked_in(&self, key: &str) -> Option<Option<&Value>> {
        let failed = || self.trouble.as_ref()?.picked.as_ref();
        let picked = self.picked.as_ref().or_else(failed);
        let picked = picked.filter(|picked| picked.key == key);
        picked.map(|picked| picked.value.as_ref())
    }

    pub fn active_picked_in(&self, key: &str) -> Option<Option<&Value>> {
        let picked = self.picked.as_ref().filter(|picked| picked.key == key)?;
        Some(picked.value.as_ref())
    }

    fn opens(&mut self, at: Option<&Value>) {
        if self.picked.is_none() {
            self.takes_a_step = at.is_some_and(|at| !at.is_null());
        }
    }

    fn up(&self) -> Option<Value> {
        let good = self.good.as_ref()?;
        let up = good.its.around.up.clone().unwrap_or_default();
        (good.is_a_step || !up.is_null()).then_some(up)
    }

    fn awaits(&mut self) {
        (self.is_awaited, self.drawn) = (true, None);
    }

    fn follows(&mut self) -> bool {
        let now = self.look.as_ref().map(Look::without_drawing);
        now.is_some_and(|now| self.takes(now))
    }

    fn takes(&mut self, now: Shows<Looked>) -> bool {
        if self.acting.is_some() {
            return false;
        }
        let its = now.here().cloned();
        let is_new = |its: &Arc<Looked>| {
            let had = self.drawn.as_ref();
            had.is_none_or(|had| !Arc::ptr_eq(had, its))
        };
        match (its, now.is()) {
            (None, Fresh::Failed(why)) if !self.is_awaited => self.fails_otherwise(&why),
            (its, Fresh::Failed(why)) if self.is_awaited => {
                if let Some(last) = its {
                    self.shows_the_last(last);
                }
                self.drew(Err(why));
                true
            }
            (Some(its), Fresh::Coming) if self.is_awaited => self.shows_the_last(its),
            (_, Fresh::AsOf(_)) if self.is_outdated => false,
            (Some(its), Fresh::Now | Fresh::AsOf(_)) if self.is_awaited || is_new(&its) => {
                self.takes_a_new_one(its)
            }
            _ => false,
        }
    }

    fn fails_otherwise(&mut self, why: &str) -> bool {
        let trouble = self.trouble.as_mut().filter(|its| its.why != why);
        trouble.is_some_and(|its| {
            its.why = why.to_owned();
            true
        })
    }

    fn is_coming_again(&self) -> bool {
        let now = self.look.as_ref().map(Look::without_drawing);
        !self.is_awaited && now.is_some_and(|now| now.is() == Fresh::Coming)
    }

    fn takes_a_new_one(&mut self, its: Arc<Looked>) -> bool {
        self.drawn = Some(its.clone());
        match (&its.is, &self.trouble) {
            (Saw::Failed(why), _) => {
                let is_awaited = self.is_awaited;
                if is_awaited {
                    self.drew(Err(why.clone()));
                }
                return is_awaited || self.fails_otherwise(why);
            }
            (Saw::View(_), _) if self.is_awaited => {}
            (Saw::View(_), Some(trouble)) => self.looking = trouble.at.clone(),
            (Saw::View(_), None) => {
                if let Some(good) = &mut self.good {
                    good.its = its;
                }
                return true;
            }
        }
        self.drew(Ok(its));
        true
    }

    fn shows_the_last(&mut self, last: Arc<Looked>) -> bool {
        let is_good = seen(&last).is_some() && self.good.is_none();
        if is_good {
            self.good = Some(Good {
                its: last,
                at: self.looking.clone(),
                is_a_step: false,
            });
        }
        is_good
    }

    fn has_ended(&mut self) {
        self.picked = None;
        self.slow = None;
        self.is_slow = false;
    }

    fn is_outdated_until_drawn(&mut self) {
        self.is_outdated = self.is_awaited;
    }

    fn should_draw(&mut self, now: &DrawnFor) -> bool {
        if self.acting.is_some() || self.drawn_for.as_ref() == Some(now) {
            return false;
        }
        let is_first = self.drawn_for.replace(now.clone()).is_none();
        let has_it = |good: &Good| good.its.from == now.from;
        if !is_first && self.good.as_ref().is_some_and(has_it) {
            return false;
        }
        if let Some(trouble) = self.trouble.as_ref().filter(|_| self.is_outdated) {
            self.looking = trouble.at.clone();
        }
        true
    }

    fn leaves_the_new_one(&mut self) {
        if let Some(before) = self.before_a_new_one.take() {
            self.looking = before;
        }
    }

    fn page_views(&self, is_page: bool) -> (Option<View>, Option<View>) {
        let is_instead = is_page && self.failed_elsewhere();
        let picks_view = self.view().cloned();
        let view = picks_view.as_ref().filter(|_| !is_instead).cloned();
        (view, picks_view)
    }

    fn failed_elsewhere(&self) -> bool {
        let both = self.good.as_ref().zip(self.trouble.as_ref());
        both.is_some_and(|(good, trouble)| good.at != trouble.at)
    }

    fn why_old(&self) -> Option<String> {
        self.good.as_ref()?;
        match &self.trouble {
            Some(_) if self.failed_elsewhere() => None,
            Some(trouble) => Some(trouble.why.clone()),
            None => {
                let now = self.look.as_ref()?.without_drawing();
                now.here().and_then(|_| now.why_not())
            }
        }
    }

    fn drew(&mut self, drawn: Result<Arc<Looked>, String>) {
        let picked = self.picked.take();
        self.has_ended();
        self.is_awaited = false;
        let Some(now) = &self.drawn_for else { return };
        let at = self.looking.clone();
        match drawn {
            Ok(its) => {
                self.trouble = None;
                self.is_outdated = false;
                let shown_before = self.good.take().and_then(|good| good.at);
                let before = self.before_a_new_one.take().unwrap_or(shown_before);
                let view = seen(&its);
                let makes_one = view.is_some_and(View::makes_a_new_one);
                let is_on_top = |at: &Value| view.is_some_and(|view| view.is_chosen_on_top(at));
                let is_picked = at.as_ref().is_some_and(is_on_top);
                self.before_a_new_one = makes_one.then_some(before);
                self.good = Some(Good {
                    at,
                    is_a_step: self.takes_a_step && !is_picked,
                    its,
                });
            }
            Err(why) => {
                let before = self.trouble.take().filter(|its| its.at == at);
                let picked = picked.or_else(|| before?.picked);
                self.good.take_if(|good| good.its.from != now.from);
                self.trouble = Some(Trouble { why, at, picked });
                if let Some(good) = &self.good {
                    self.looking = good.at.clone();
                    self.takes_a_step = good.is_a_step;
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Went {
    Done,
    DidNothing,
    MayHaveWorked,
    Not,
}

impl Went {
    fn of(ended: &Ended<Clicked>) -> Self {
        match ended {
            Ok(clicked) if matches!(clicked.did, Did::Done { nothing: true, .. }) => {
                Self::DidNothing
            }
            Ok(_) => Self::Done,
            Err(why) if why.may_have_arrived => Self::MayHaveWorked,
            Err(_) => Self::Not,
        }
    }

    fn may_have_changed_something(self) -> bool {
        matches!(self, Self::Done | Self::MayHaveWorked)
    }
}

struct Chose {
    went: Went,
    in_general: bool,
    was: String,
    now: Option<String>,
    picked_nothing: bool,
    had_a_destination: bool,
}

impl Chose {
    fn is_elsewhere(&self) -> bool {
        self.now.as_ref() != Some(&self.was)
    }

    fn may_have_moved_threads(&self) -> bool {
        self.went.may_have_changed_something() && (self.in_general || self.is_elsewhere())
    }

    fn ended_them(&self) -> bool {
        let is_off = self.now.is_some() && self.is_elsewhere() || !self.had_a_destination;
        self.went == Went::Done && self.in_general && self.picked_nothing && is_off
    }
}

impl Shell {
    fn drawn_for(&self, Of { id, part }: Of, cx: &App) -> Option<DrawnFor> {
        let index = &self.hub.read(cx).index;
        let its = place(index, id.as_str(), part.page(), part.inside())?;
        Some(DrawnFor {
            from: its.from.clone(),
            sign_in: index.state.drawn_for(id).unwrap_or_default(),
            signed_in: connectors::is_signed_in(index, id),
        })
    }

    fn what_is_here_of_an_account(&self, cx: &App) -> Option<Of> {
        let (id, part) = match self.at {
            At::ExtensionSettings(id) => (id, Part::Settings),
            At::Settings(Page::Advanced) => (self.picks_where_threads_go(cx)?, Part::Settings),
            At::PageOfAccount(id, page) => (id, Part::Page(page)),
            _ => return None,
        };
        Some(Of { id, part })
    }

    fn draws_settings_ahead(&self, cx: &App) {
        let is_opening = self.fields.its_view.looking.is_none();
        let here = self.what_is_here_of_an_account(cx);
        let here = here.filter(|of| is_opening && of.part == Part::Settings);
        let hub = self.hub.read(cx);
        let all = places(&hub.index, Inside::Settings);
        let all = all.filter_map(|its| its.extension.parse().ok());
        for id in all.filter(|id| here.is_none_or(|of| of.id != *id)) {
            hub.board.brings(&settings(id, None));
        }
    }

    pub fn its_view_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draws_settings_ahead(cx);
        let its = self.what_is_here_of_an_account(cx);
        let its = its.and_then(|of| Some((of, self.drawn_for(of, cx)?)));
        if let (At::PageOfAccount(..), None) = (self.at, &its) {
            return self.leaves_a_page_thats_gone(window, cx);
        }
        if self.fields.its_view.starts_over_for(its.as_ref()) {
            self.fields.in_view.clear();
            if let At::PageOfAccount(..) = self.at {
                if let Some(at) = self.fields.account_nav.pending_at.take() {
                    self.fields.its_view.looking = at;
                }
                if let Some(takes_a_step) = self.fields.account_nav.pending_step.take() {
                    self.fields.its_view.set_takes_a_step(takes_a_step);
                }
                self.fields.scroll.set_offset(Point::default());
            }
        }
        let Some((of, now)) = its else { return };
        if self.fields.its_view.should_draw(&now) {
            self.draw_its_view(false, cx);
        }
        self.follows_its_view(of, cx);
    }

    pub(super) fn reload_account_page(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(of) = self.what_is_here_of_an_account(cx) else {
            return false;
        };
        if !matches!(of.part, Part::Page(_)) {
            return false;
        }
        let board = &self.hub.read(cx).board;
        if !self.fields.its_view.prepare_reload(board, of) {
            return false;
        }
        self.waits_for_its_view(None, cx);
        cx.notify();
        true
    }

    pub(super) fn draw_its_view(&mut self, asks_again: bool, cx: &mut Context<Self>) {
        let Some(of) = self.what_is_here_of_an_account(cx) else {
            return;
        };
        let its = &mut self.fields.its_view;
        match its.look.take_if(|look| look.is_at(its.looking.as_ref())) {
            Some(look) => {
                if asks_again {
                    look.asks_again();
                }
                its.look = Some(look);
            }
            None => {
                let board = &self.hub.read(cx).board;
                its.look = Some(Look::new(board, of, its.looking.clone()));
            }
        }
        its.awaits();
        cx.notify();
    }

    fn follows_its_view(&mut self, of: Of, cx: &mut Context<Self>) {
        let its = &mut self.fields.its_view;
        let was_at = its.good.as_ref().map(|good| good.at.clone());
        if !its.follows() {
            return;
        }
        let is_at = its.good.as_ref().map(|good| good.at.clone());
        let trouble = its.trouble.as_ref().map(|its| sentence(&its.why));
        let failed = its.trouble.as_ref().filter(|_| its.failed_elsewhere());
        let failed = failed.map(|its| (its.at.clone().unwrap_or_default(), sentence(&its.why)));
        if let Some(why) = trouble {
            self.html_refresh_failed(&why, cx);
        }
        if failed.is_some_and(|(at, why)| self.html_step_failed(&at, &why, cx)) {
            self.fields.its_view.trouble = None;
        }
        if matches!(of.part, Part::Page(_)) {
            if let Some(scroll) = self
                .fields
                .its_view
                .good
                .as_ref()
                .and_then(|_| self.fields.account_nav.pending_scroll.take())
            {
                self.fields.scroll.set_offset(point(px(0.), px(scroll)));
            } else if was_at.is_some() && was_at != is_at {
                self.fields.scroll.set_offset(Point::default());
            }
        }
        cx.notify();
    }

    fn is_still_in(&mut self, clicked: Option<&Seen>, cx: &mut Context<Self>) -> bool {
        let now = self.fields.its_view.seen();
        let is_it =
            clicked.is_some() && clicked.map(|it| &it.from) == now.as_ref().map(|it| &it.from);
        if !is_it {
            self.fields.its_view.has_ended();
            self.failed("Couldn't do that", "This page changed. Try again", cx);
        }
        is_it
    }

    pub fn looks_in_its_view(
        &mut self,
        at: Option<Value>,
        clicked: Option<&Seen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_still_in(clicked, cx) {
            return false;
        }
        let at = at.filter(|at| !at.is_null());
        self.fields.its_view.opens(at.as_ref());
        self.waits_for_its_view(None, cx);
        self.look_in_its_view(at, window, cx);
        true
    }

    pub(super) fn replaces_in_its_view(
        &mut self,
        at: Value,
        clicked: Option<&Seen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_still_in(clicked, cx) {
            return false;
        }
        let at = (!at.is_null()).then_some(at);
        self.waits_for_its_view(None, cx);
        self.look_in_its_view(at, window, cx);
        true
    }

    pub(super) fn look_in_its_view(
        &mut self,
        at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fields.in_view.clear();
        self.fields.its_view.looking = at;
        self.draw_its_view(true, cx);
        self.its_view_changed(window, cx);
    }

    pub fn shows_as_picked(&mut self, key: &str, value: Option<Value>, cx: &mut Context<Self>) {
        let key = key.to_owned();
        self.waits_for_its_view(Some(Picked { key, value }), cx);
    }

    fn waits_for_its_view(&mut self, picked: Option<Picked>, cx: &mut Context<Self>) {
        let its = &mut self.fields.its_view;
        let picked = picked.or(its.picked.take());
        its.has_ended();
        its.picked = picked;
        its.slow = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(SAYS_LOADING_AFTER).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.its_view.is_slow = true;
                cx.notify();
            });
        }));
    }

    pub fn act_in_its_settings(
        &mut self,
        action: Value,
        clicked: Option<&Seen>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of = self.what_is_here_of_an_account(cx);
        let id = of.filter(|of| of.part == Part::Settings).map(|of| of.id);
        let (Some(id), Some(clicked)) = (id, clicked.cloned()) else {
            return self.fields.its_view.has_ended();
        };
        let mine = Rc::new(());
        let its = &mut self.fields.its_view;
        its.acting = Some(mine.clone());
        let picked = its.picked.as_ref();
        let picked_nothing = picked.is_some_and(|picked| picked.value.is_none());
        let inside = match self.at {
            At::Settings(Page::Advanced) => SettingsIn::Export,
            _ => SettingsIn::Its,
        };
        let went_to = self.where_threads_went(cx);
        let state = &self.hub.read(cx).index.state;
        let had_a_destination = state.destinations.contains_key(&id);
        let sends_threads = state.about(id.as_str()).is_some_and(|its| its.may_export);
        let was = clicked.from.clone();
        let clicks = Clicks::in_settings(settings(id, clicked.at), inside, clicked.from, action);
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            let its = &mut shell.fields.its_view;
            let is_here = its.acting.take_if(|now| Rc::ptr_eq(now, &mine)).is_some();
            let Some(ended) = ended else {
                if is_here {
                    its.has_ended();
                    shell.its_view_changed(window, cx);
                }
                return Ok(());
            };
            let now = ended.as_ref().ok().and_then(|clicked| clicked.now.as_ref());
            let chose = Chose {
                went: Went::of(&ended),
                in_general: inside == SettingsIn::Export,
                was,
                now: now.map(|now| now.from.clone()),
                picked_nothing,
                had_a_destination,
            };
            if is_here {
                shell.after_a_click(chose.went, now.is_some(), window, cx);
            }
            if sends_threads && chose.may_have_moved_threads() {
                shell.stops(|_: &SetExport| true, cx);
            }
            if sends_threads && chose.ended_them() {
                shell.threads_go_nowhere_now(went_to, window, cx);
            }
            ended.map(drop)
        });
        cx.notify();
    }

    fn after_a_click(
        &mut self,
        went: Went,
        has_come: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let its = &mut self.fields.its_view;
        if matches!(went, Went::Not | Went::MayHaveWorked) {
            its.has_ended();
        }
        if went.may_have_changed_something() {
            its.leaves_the_new_one();
        }
        if went != Went::Not {
            self.fields.in_view.clear();
        }
        let is_still_making_one = went == Went::DidNothing && its.before_a_new_one.is_some();
        self.draw_its_view(!has_come || is_still_making_one, cx);
        self.fields.its_view.is_outdated_until_drawn();
        self.its_view_changed(window, cx);
    }

    fn drawn_of(&self, of: Of, cx: &mut Context<Self>) -> Option<Rendered> {
        self.drawn_for(of, cx)?;
        let its = &self.fields.its_view;
        if let Some(look) = &its.look {
            drop(look.now());
        }
        let is_page = matches!(of.part, Part::Page(_));
        let is_instead = is_page && its.failed_elsewhere();
        let (view, picks_view) = its.page_views(is_page);
        let is_cut_off = self.hub.read(cx).board.cut_off_since_ms().is_some();
        let trouble = its.trouble.clone();
        let (says, trouble) = match trouble {
            Some(trouble) if is_instead && (is_cut_off || its.is_coming_again()) => {
                (Some(sentence(&trouble.why)), None)
            }
            trouble => (None, trouble),
        };
        let row = match trouble {
            Some(trouble) => Some(self.couldnt_draw(trouble, view.is_none(), cx)),
            None if view.is_none() && says.is_none() && of.part == Part::Settings => {
                let row = Row::new("Loading").lead(ui::spinner(&look(cx)));
                Some(row.render(cx))
            }
            None => None,
        };
        let up = its.up();
        let trail = its
            .good
            .as_ref()
            .map(|good| good.its.around.trail.clone())
            .unwrap_or_default();
        let updated_ms = its
            .good
            .as_ref()
            .and_then(|good| good.its.around.updated_ms);
        Some(Rendered {
            view,
            picks_view,
            row,
            says,
            up,
            trail,
            updated_ms,
        })
    }

    pub fn why_page_is_old(&self) -> Option<String> {
        let why = match self.at {
            At::PageOfAccount(..) => self.fields.its_view.why_old(),
            At::Extension(..) => self.why_in_project_is_old(),
            _ => None,
        };
        why.map(|why| sentence(&why))
    }

    pub(super) fn drawn_page(
        &self,
        id: ExtensionId,
        page: Option<PageId>,
        cx: &mut Context<Self>,
    ) -> Option<Rendered> {
        let part = Part::Page(page);
        self.drawn_of(Of { id, part }, cx)
    }

    pub fn render_its_view(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let part = Part::Settings;
        let Rendered { view, row, .. } = self.drawn_of(Of { id, part }, cx)?;
        let view = view.map(|view| self.render_view(&view, id.to_string(), window, cx));
        let row = row.map(|row| group([row]));
        let all = div().w_full().flex().flex_col().gap(px(12.));
        Some(all.children(view).children(row).into_any_element())
    }

    pub fn its_view_in_rows(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let part = Part::Settings;
        let Some(Rendered { view, row, .. }) = self.drawn_of(Of { id, part }, cx) else {
            return vec![];
        };
        let view = view.map(|view| self.render_view_in_rows(&view, id.to_string(), window, cx));
        view.into_iter().flatten().chain(row).collect()
    }

    fn couldnt_draw(
        &self,
        Trouble { why, at, .. }: Trouble,
        is_all_there_is: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_trying = self.fields.its_view.is_awaited;
        let back = (is_all_there_is && at.is_some()).then(|| {
            ui::button("draw-first", "Back", Weight::Plain, cx).on_click(
                cx.listener(|shell, _, window, cx| shell.look_in_its_view(None, window, cx)),
            )
        });
        let again = ui::button("draw-again", "Try again", Weight::Plain, cx)
            .unavailable(is_trying, Weight::Plain, cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                if !shell.fields.its_view.is_awaited {
                    shell.look_in_its_view(at.clone(), window, cx);
                }
            }));
        Row::new("Couldn't load page")
            .detail(sentence(&why))
            .refused(true)
            .show_some(back)
            .control(again)
            .render(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::ui::{Around, Choice};
    use serde_json::json;
    use std::prelude::v1::test;

    fn drawn_for(from: &str) -> DrawnFor {
        DrawnFor {
            from: from.to_owned(),
            sign_in: "dana".to_owned(),
            signed_in: true,
        }
    }

    fn text(says: &str) -> View {
        let text = says.to_owned();
        View::Text { text }
    }

    fn looked(is: Saw, up: Option<Value>) -> Arc<Looked> {
        Arc::new(Looked {
            is,
            around: Around {
                up,
                ..Around::default()
            },
            from: "a".to_owned(),
            as_of: String::new(),
            page: None,
        })
    }

    fn drawn(view: View) -> Arc<Looked> {
        looked(Saw::View(Box::new(view)), None)
    }

    fn shows(says: &str, is: Fresh) -> Shows<Looked> {
        let answer = drawn(text(says));
        Shows::Here { answer, is }
    }

    fn failed() -> Fresh {
        Fresh::Failed("It answered 503.".to_owned())
    }

    fn view_for(from: &str) -> ItsView {
        ItsView {
            drawn_for: Some(drawn_for(from)),
            ..ItsView::default()
        }
    }

    #[test]
    fn an_error_keeps_the_last_good_view_and_the_way_back_to_it() {
        let mut its = view_for("a");
        its.looking = Some(json!("acme"));
        its.drew(Ok(drawn(text("acme"))));
        its.looking = Some(json!("berlin"));
        its.drew(Err("it answered 503".to_owned()));
        assert_eq!(its.view(), Some(&text("acme")));
        assert_eq!(its.looking, Some(json!("acme")));
        assert_eq!(its.trouble.as_ref().unwrap().at, Some(json!("berlin")));

        its.drawn_for = Some(drawn_for("b"));
        its.drew(Err("it answered 503".to_owned()));
        assert!(its.good.is_none(), "it's no longer true");
        assert_eq!(its.looking, Some(json!("acme")));
    }

    #[test]
    fn what_was_drawn_last_shows_until_its_drawn_again() {
        let mut its = view_for("a");
        its.awaits();
        assert!(its.takes(shows("acme", Fresh::Coming)));
        assert_eq!(its.view(), Some(&text("acme")));
        assert!(
            !its.takes(shows("acme", Fresh::Coming)),
            "no new permissions"
        );
        assert!(its.is_awaited && !its.waits(), "it may have changed since");
        assert!(its.takes(shows("acme", failed())));
        assert_eq!(its.view(), Some(&text("acme")));
        assert!(its.trouble.is_some() && !its.is_awaited);
        assert!(its.takes(shows("berlin", Fresh::Now)));
        assert_eq!(its.view(), Some(&text("berlin")));
        assert!(its.trouble.is_none());
    }

    #[test]
    fn what_the_extension_couldnt_draw_is_said_only_if_it_was_waited_for() {
        let broke = || Shows::Here {
            answer: looked(Saw::Failed("it broke".to_owned()), None),
            is: Fresh::Now,
        };
        let mut its = view_for("a");
        its.awaits();
        assert!(its.takes(broke()));
        assert_eq!(its.trouble.as_ref().unwrap().why, "it broke");
        assert!(its.view().is_none());
        assert!(its.takes(shows("acme", Fresh::Now)));
        assert!(!its.takes(broke()), "it was drawn again by itself");
        assert_eq!(its.view(), Some(&text("acme")));
        assert!(its.trouble.is_none());
    }

    #[test]
    fn whats_drawn_again_by_itself_keeps_the_step_its_at() {
        let mut its = view_for("a");
        its.takes_a_step = true;
        its.looking = Some(json!("a model"));
        its.awaits();
        let first = shows("one", Fresh::Now);
        let same = first.here().cloned().unwrap();
        assert!(its.takes(first));
        let up = its.up();
        assert!(up.is_some());
        let is = Fresh::Now;
        assert!(
            !its.takes(Shows::Here { answer: same, is }),
            "no new permissions"
        );
        assert!(its.takes(shows("two", Fresh::Now)));
        assert_eq!((its.view(), its.up()), (Some(&text("two")), up));
    }

    #[test]
    fn nobody_sees_what_was_drawn_for_somebody_else() {
        let of = |part| Of {
            id: "acme".parse().unwrap(),
            part,
        };
        let danas = drawn_for("a");
        let robins = DrawnFor {
            sign_in: "robin".to_owned(),
            ..drawn_for("b")
        };
        let signed_out = DrawnFor {
            sign_in: String::new(),
            signed_in: false,
            ..drawn_for("c")
        };
        let shows = |part, was: &DrawnFor| {
            let mut its = ItsView {
                of: Some(of(part)),
                looking: Some(json!("a model")),
                ..ItsView::default()
            };
            its.drawn_for = Some(was.clone());
            its.drew(Ok(drawn(text("Dana's"))));
            its.awaits();
            its
        };
        for (now, on_a_page, in_settings) in [
            (danas.clone(), false, false),
            (robins, true, true),
            (signed_out.clone(), true, true),
            (drawn_for("its next version"), true, false),
        ] {
            for (part, starts_over) in
                [(Part::Page(None), on_a_page), (Part::Settings, in_settings)]
            {
                let mut its = shows(part, &danas);
                let did = its.starts_over_for(Some(&(of(part), now.clone())));
                let what = (part, &now);
                assert_eq!(did, starts_over, "{what:?}");
                assert_eq!(its.view().is_none(), starts_over, "{what:?}");
                let looks_away = its.looking.is_none() && !its.is_awaited;
                assert_eq!(looks_away, starts_over, "{what:?}");
                if starts_over {
                    its.drew(Ok(drawn(text("Dana's"))));
                    assert!(its.view().is_none(), "it was asked for before: {what:?}");
                    assert!(its.should_draw(&now));
                }
            }
        }
        let mut its = shows(Part::Settings, &signed_out);
        let signs_in = Some((of(Part::Settings), danas));
        assert!(!its.starts_over_for(signs_in.as_ref()), "it was nobody's");
    }

    #[test]
    fn a_row_opens_a_step_and_a_choice_doesnt() {
        let mut its = view_for("a");
        let looks = |its: &mut ItsView, at: Option<Value>, up: Option<Value>| {
            its.opens(at.as_ref());
            its.looking = at;
            its.drew(Ok(looked(Saw::View(Box::new(text("a page"))), up)));
            its.up()
        };
        assert_eq!(looks(&mut its, None, None), None);
        let picked = |value: Value| Picked {
            key: String::new(),
            value: Some(value),
        };
        its.picked = Some(picked(json!(90)));
        assert_eq!(looks(&mut its, Some(json!(90)), None), None);
        let row = Some(json!("a model"));
        assert_eq!(looks(&mut its, row, None), Some(Value::Null));
        its.picked = Some(picked(json!("another")));
        let another = Some(json!("another"));
        assert_eq!(looks(&mut its, another, None), Some(Value::Null));
        assert_eq!(looks(&mut its, Some(Value::Null), None), None);
        let under = looks(&mut its, None, Some(json!(90)));
        assert_eq!(under, Some(json!(90)));

        let chosen = Some(json!("a project"));
        let on_top = View::Pick {
            label: "Project".to_owned(),
            choices: vec![],
            chosen: chosen.clone(),
            does: None,
            none: None,
            create: None,
            detail: None,
        };
        its.opens(chosen.as_ref());
        its.looking = chosen;
        its.drew(Ok(drawn(View::Column {
            children: vec![on_top],
        })));
        assert_eq!(its.up(), None, "the same as picking it on top");
        looks(&mut its, None, Some(json!(90)));

        its.opens(Some(&json!("broken")));
        its.looking = Some(json!("broken"));
        let before = its.up();
        its.drew(Err("it answered 503".to_owned()));
        assert_eq!(its.up(), before, "it still shows what was there");
        assert_eq!(its.takes_a_step, its.good.as_ref().unwrap().is_a_step);
    }

    #[test]
    fn what_was_picked_stays_picked_when_it_couldnt_be_drawn() {
        let mut its = view_for("a");
        its.drew(Ok(drawn(text("30 days"))));
        let is_picked = |its: &ItsView| its.picked_in("range").flatten().cloned();
        let months = Some(json!("3 months"));
        its.picked = Some(Picked {
            key: "range".to_owned(),
            value: months.clone(),
        });
        its.looking = months.clone();
        its.awaits();
        assert!(its.takes(Shows::Not {
            why: "Can't reach atlas.".to_owned()
        }));
        assert_eq!(is_picked(&its), months);
        assert!(its.failed_elsewhere());
        let (body_view, picks_view) = its.page_views(true);
        assert!(body_view.is_none());
        assert_eq!(picks_view, Some(text("30 days")));
        assert_eq!(its.why_old(), None, "what's shown isn't what failed");
        assert!(!its.waits(), "something else can be picked");

        let refused = || Shows::Not {
            why: "It answered 503.".to_owned(),
        };
        assert!(its.takes(refused()), "the gateway is back, and says no");
        assert_eq!(its.trouble.as_ref().unwrap().why, "It answered 503.");
        assert!(!its.takes(refused()));
        its.looking = months.clone();
        its.awaits();
        assert!(its.takes(refused()), "it was tried again");
        assert_eq!(is_picked(&its), months);

        assert!(its.takes(shows("3 months", Fresh::Now)));
        assert_eq!(is_picked(&its), None);
        assert!(!its.failed_elsewhere());

        its.awaits();
        its.drew(Err("it answered 503".to_owned()));
        assert!(!its.failed_elsewhere());
        assert_eq!(its.why_old().unwrap(), "it answered 503");
    }

    #[test]
    fn what_a_click_changed_cant_be_clicked_again_until_its_drawn() {
        let mut its = view_for("a");
        its.awaits();
        assert!(!its.waits(), "drawing by itself keeps nobody waiting");
        its.is_outdated_until_drawn();
        assert!(its.waits());
        its.takes(shows("acme", Fresh::AsOf("As of 1 minute ago".to_owned())));
        assert!(its.waits(), "that's from before the click");
        its.drew(Err("it answered 503".to_owned()));
        assert!(its.waits(), "it still shows what was there before");
        its.drew(Ok(drawn(text("acme"))));
        assert!(!its.waits());
        its.is_outdated_until_drawn();
        assert!(!its.waits(), "nothing would end it");
    }

    #[test]
    fn what_couldnt_be_drawn_shows_once_it_can() {
        let mut its = view_for("a");
        its.looking = Some(json!("its team"));
        its.awaits();
        assert!(its.takes(shows("its team", Fresh::Now)));
        its.looking = Some(json!("acme"));
        its.awaits();
        let why = "Can't reach atlas.".to_owned();
        assert!(its.takes(Shows::Not { why: why.clone() }));
        assert_eq!(its.looking, Some(json!("its team")));
        assert!(!its.takes(Shows::Not { why }), "it said so");
        assert!(!its.should_draw(&drawn_for("a")), "the store tries again");
        its.acting = Some(Rc::new(()));
        assert!(!its.takes(shows("acme", Fresh::Now)), "a click draws it");
        its.acting = None;
        assert!(its.takes(shows("acme", Fresh::Now)));
        assert_eq!(its.view(), Some(&text("acme")));
        assert_eq!(its.looking, Some(json!("acme")));
        assert!(its.trouble.is_none());
    }

    #[test]
    fn its_drawn_once_more_when_another_answers_unless_a_click_already_did() {
        let mut its = view_for("before the click");
        its.drew(Ok(drawn(text("after it"))));
        assert!(!its.should_draw(&drawn_for("a")), "the click drew it");
        assert!(its.should_draw(&drawn_for("b")));
        assert!(!its.should_draw(&drawn_for("b")));
    }

    #[test]
    fn once_a_new_one_is_made_its_back_where_it_was_picked() {
        let making = |at: &str| {
            let create = Choice {
                label: "New".to_owned(),
                value: json!("new"),
            };
            let its = View::Pick {
                label: at.to_owned(),
                choices: vec![],
                chosen: Some(json!("new")),
                does: None,
                none: None,
                create: Some(create),
                detail: None,
            };
            View::Column {
                children: vec![its],
            }
        };
        let mut its = view_for("a");
        its.looking = Some(json!("acme"));
        its.drew(Ok(drawn(text("acme"))));
        for at in ["new", "its team"] {
            its.looking = Some(json!(at));
            its.drew(Ok(drawn(making(at))));
        }
        let clicked = its.seen().unwrap();
        assert_eq!(clicked.at, Some(json!("acme")), "that's what comes next");
        its.leaves_the_new_one();
        assert_eq!(its.looking, Some(json!("acme")));

        its.looking = Some(json!("new"));
        its.drew(Ok(drawn(making("new"))));
        its.looking = Some(json!("berlin"));
        its.drew(Ok(drawn(text("berlin"))));
        its.leaves_the_new_one();
        assert_eq!(its.looking, Some(json!("berlin")), "it was left before");
    }

    #[test]
    fn a_click_that_chose_where_threads_go_is_told_from_one_that_didnt() {
        let chose = |went, in_general, now: Option<&str>| Chose {
            went,
            in_general,
            was: "a".to_owned(),
            now: now.map(str::to_owned),
            picked_nothing: true,
            had_a_destination: true,
        };
        for (its, moved, ended) in [
            (chose(Went::Done, false, Some("a")), false, false),
            (chose(Went::Done, false, Some("b")), true, false),
            (chose(Went::Done, true, Some("a")), true, false),
            (chose(Went::Done, true, Some("b")), true, true),
            (chose(Went::Done, true, None), true, false),
            (chose(Went::MayHaveWorked, false, None), true, false),
            (chose(Went::MayHaveWorked, true, None), true, false),
            (chose(Went::Not, true, None), false, false),
            (chose(Went::DidNothing, true, Some("b")), false, false),
        ] {
            let what = (its.went, its.in_general, &its.now);
            assert_eq!(its.may_have_moved_threads(), moved, "{what:?}");
            assert_eq!(its.ended_them(), ended, "{what:?}");
        }
        let nothing_was_there = Chose {
            had_a_destination: false,
            ..chose(Went::Done, true, Some("a"))
        };
        assert!(nothing_was_there.ended_them());
        let picked_one = Chose {
            picked_nothing: false,
            ..chose(Went::Done, true, Some("b"))
        };
        assert!(!picked_one.ended_them());
    }

    #[test]
    fn account_reload_after_failed_pick_reloads_confirmed_target_not_failed_target() {
        let (board, _rx) = ClientState::new(meh_client::client_state::Stores::memory());
        let of = Of {
            id: "sentry".parse().unwrap(),
            part: Part::Page(None),
        };
        let mut its = view_for("a");
        its.of = Some(of);
        its.looking = Some(json!({"range": "24h"}));
        its.look = Some(Look::new(&board, of, its.looking.clone()));
        its.awaits();
        assert!(its.takes(shows("24h body", Fresh::Now)));
        assert_eq!(its.looking, Some(json!({"range": "24h"})));

        its.picked = Some(Picked {
            key: "top.0".into(),
            value: Some(json!({"range": "7d"})),
        });
        its.looking = Some(json!({"range": "7d"}));
        its.look = Some(Look::new(&board, of, its.looking.clone()));
        its.awaits();
        assert!(its.takes(Shows::Not {
            why: "Gateway 503".into(),
        }));
        assert!(its.failed_elsewhere());
        assert_eq!(its.looking, Some(json!({"range": "24h"})));
        assert_eq!(
            its.active_picked_in("top.0"),
            None,
            "active selection resets to confirmed 24h on failure"
        );
        assert!(
            its.look
                .as_ref()
                .is_some_and(|look| look.is_at(Some(&json!({"range": "7d"}))))
        );

        assert!(its.prepare_reload(&board, of));
        assert!(
            its.look
                .as_ref()
                .is_some_and(|look| look.is_at(Some(&json!({"range": "24h"})))),
            "reload must target confirmed 24h, never failed 7d"
        );
        assert!(its.takes(shows("24h refreshed", Fresh::Now)));
        assert!(!its.has_trouble());
        assert_eq!(its.view(), Some(&text("24h refreshed")));
        assert_eq!(its.good.as_ref().unwrap().at, Some(json!({"range": "24h"})));
    }

    #[test]
    fn reselecting_confirmed_target_after_failed_pick_clears_error_and_restores_body() {
        let mut its = view_for("a");
        its.looking = Some(json!({"range": "24h"}));
        its.drew(Ok(drawn(text("24h body"))));

        its.picked = Some(Picked {
            key: "top.0".into(),
            value: Some(json!({"range": "7d"})),
        });
        its.looking = Some(json!({"range": "7d"}));
        its.drew(Err("503".into()));
        assert!(its.failed_elsewhere());
        assert!(its.has_trouble());
        assert_eq!(its.page_views(true).0, None);
        assert_eq!(its.active_picked_in("top.0"), None);

        its.looking = Some(json!({"range": "24h"}));
        its.awaits();
        assert!(its.takes(shows("24h body", Fresh::Now)));
        assert!(!its.has_trouble());
        assert_eq!(its.page_views(true).0, Some(text("24h body")));
    }

    #[test]
    fn restoring_takes_a_step_preserves_host_generated_back_on_account_detail() {
        let mut its = view_for("a");
        its.opens(Some(&json!({"id": "ISSUE-1"})));
        its.looking = Some(json!({"id": "ISSUE-1"}));
        its.drew(Ok(drawn(text("Issue detail"))));
        assert!(its.is_taking_a_step());
        assert_eq!(its.up(), Some(Value::Null));

        let saved_step = its.is_taking_a_step();
        let mut restored = view_for("a");
        restored.looking = Some(json!({"id": "ISSUE-1"}));
        restored.set_takes_a_step(saved_step);
        restored.drew(Ok(drawn(text("Issue detail"))));
        assert!(restored.is_taking_a_step());
        assert_eq!(
            restored.up(),
            Some(Value::Null),
            "host-generated Back must survive cross-page round trip"
        );
    }
}
