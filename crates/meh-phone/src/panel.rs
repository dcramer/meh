pub mod artifact_view;
pub mod expanded_item;
pub mod html_page;
pub mod overview;
mod query;
pub mod serialize;
pub mod space;

use crate::sign_ins;
use html_page::{Source, Visible};
use meh_client::{
    client_state::ClientState,
    files::view_files::the_one_that_saves,
    formatting::sentence,
    now_ms, project_name,
    query::{LiveQueries, LiveQuery, Shows},
    views::{Clicks, Leads, is_being_tried, needs_a_newer_gateway, updated_label},
};
use meh_link::{
    api::{
        Index,
        sign_ins::SignInTo,
        views::{ClickInArtifact, ClickInPanel, LookAtArtifact, LookAtPanel, Looked, Saw},
    },
    shared::ToolOwner,
};
use meh_proto::{
    extension::ExtensionId,
    id::{ArtifactId, ProjectId, ThreadId},
    ui::{Asks, Search, View},
};
use overview::{Around, Overview};
use query::{Now, Step, Where, view_of};
use serde::Deserialize;
use serde_json::{Value, json};
use serialize::{Around as Drawing, MOST_UNFOLDED, Pictures, read, text_of};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::Semaphore;

const PICTURES_AT_ONCE: usize = 8;

#[derive(Debug, Deserialize)]
pub struct OnScreen {
    #[serde(flatten)]
    on: Where,
    #[serde(default)]
    step: u32,
    #[serde(default)]
    at: String,
    #[serde(default)]
    since: String,
    #[serde(default)]
    unfolded: Vec<String>,
    #[serde(default)]
    asked: Option<String>,
    #[serde(default)]
    typed: String,
    #[serde(default)]
    pub again: bool,
    #[serde(default)]
    pub reload: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum ClickTarget {
    Panel {
        thread: ThreadId,
        panel: String,
    },
    Artifact {
        artifact: ArtifactId,
        extension: String,
    },
}

#[derive(Debug, Deserialize)]
pub struct Click {
    #[serde(flatten)]
    pub target: ClickTarget,
    #[serde(default)]
    at: String,
    from: String,
    action: String,
    #[serde(default)]
    typed: Option<String>,
}

pub enum ClickAction {
    Panel(ThreadId, Clicks<ClickInPanel>),
    Artifact(Clicks<ClickInArtifact>),
}

#[derive(Default)]
pub struct Panel {
    on: Option<OnScreen>,
    step: Step,
    unfolded: LiveQueries<LookAtPanel>,
    found: Option<LiveQuery<LookAtPanel>>,
    is_held: bool,
    is_old: bool,
    opening: Option<Opening>,
    told: Option<Told>,
    told_unfolded: BTreeMap<String, Told>,
    told_clicking: Option<bool>,
    turns: Turns,
    pub overview: Overview,
    pub html_problem: Option<&'static str>,
    failed: BTreeSet<String>,
    tried: BTreeMap<String, u32>,
}

struct Opening {
    at: Option<Value>,
    replace: bool,
    step: Step,
    is_told: bool,
}

struct Turns(Arc<Semaphore>);

impl Default for Turns {
    fn default() -> Self {
        Self(Arc::new(Semaphore::new(PICTURES_AT_ONCE)))
    }
}

#[derive(Default)]
struct Told {
    looked: Option<Arc<Looked>>,
    picked: Option<Value>,
    is_old: bool,
    is_reloading: bool,
    trouble: Option<String>,
    is_loading: bool,
    tried: Vec<u32>,
    leads: Vec<Leads>,
    search: Option<Search>,
    typed: String,
}

impl PartialEq for Told {
    fn eq(&self, other: &Self) -> bool {
        let is_same = match (&self.looked, &other.looked) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other) || one == other,
            (one, other) => one.is_none() && other.is_none(),
        };
        is_same
            && self.picked == other.picked
            && self.is_old == other.is_old
            && self.is_reloading == other.is_reloading
            && self.trouble == other.trouble
            && self.is_loading == other.is_loading
            && self.tried == other.tried
            && self.leads == other.leads
            && self.search == other.search
            && self.typed == other.typed
    }
}

impl Told {
    fn of(now: Shows<Looked>) -> Self {
        match now {
            Shows::Here { answer, .. } => match &answer.is {
                Saw::View(_) => Self::shows(answer),
                Saw::Failed(why) => Self::cant(why),
            },
            Shows::Not { why } => Self::cant(&why),
            Shows::Before { is_slow, .. } | Shows::NotYet { is_slow } => Self {
                is_loading: is_slow,
                ..Self::default()
            },
        }
    }

    fn on_a_step(now: Now) -> Self {
        match now {
            Now::Here(looked) => Self::shows(looked),
            Now::Picked {
                before,
                at,
                is_slow,
            } => Self {
                picked: Some(at),
                is_old: is_slow,
                ..Self::shows(before)
            },
            Now::NotYet { is_slow } => Self {
                is_loading: is_slow,
                ..Self::default()
            },
            Now::Failed { before, why } => Self {
                looked: before,
                ..Self::cant(&why)
            },
        }
    }

    fn shows(looked: Arc<Looked>) -> Self {
        Self {
            looked: Some(looked),
            ..Self::default()
        }
    }

    fn cant(why: &str) -> Self {
        Self {
            trouble: Some(sentence(why)),
            ..Self::default()
        }
    }

    fn with(self, index: &Index, tried: &BTreeMap<String, u32>) -> Self {
        let files = self.view().map(View::files).unwrap_or_default();
        let times = |path: &str| tried.get(path).copied().unwrap_or_default();
        let tried = files.into_iter().map(times).collect();
        let leads = self.view().map(|view| serialize::threads_of(view, index));
        Self {
            tried,
            leads: leads.unwrap_or_default(),
            ..self
        }
    }

    fn before(&self) -> Option<&View> {
        view_of(self.looked.as_ref()?)
    }

    fn view(&self) -> Option<&View> {
        self.before().filter(|_| self.trouble.is_none())
    }
}

impl OnScreen {
    fn asks_for(&self, at: &str) -> Option<LookAtPanel> {
        let Where::Panel { thread, panel } = &self.on else {
            return None;
        };
        Some(LookAtPanel {
            thread: *thread,
            panel: panel.clone(),
            at: read(at),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        })
    }

    fn unfolds(&self) -> impl Iterator<Item = &String> {
        let unfolded = self.unfolded.iter().filter(|at| **at != self.at);
        unfolded.take(MOST_UNFOLDED)
    }

    fn is_at_the_start(&self) -> bool {
        read(&self.at).is_none() && self.unfolded.is_empty()
    }

    fn tells(&self, kind: &str, more: Value) -> Value {
        let mut said = json!(self.on);
        said["heard"] = json!(kind);
        if let (Some(said), Value::Object(more)) = (said.as_object_mut(), more) {
            said.extend(more);
        }
        said
    }

    fn says(
        &self,
        unfolded: Option<&str>,
        told: &Told,
        index: &Index,
        tried: &BTreeMap<String, u32>,
    ) -> Value {
        let at = unfolded.unwrap_or(&self.at);
        let looked = told.looked.as_ref();
        let (before, view) = (told.before(), told.view());
        let (title, subtitle) = match (self.on.place(index), &self.on) {
            (Some(place), Where::Page { page, project, .. }) => {
                let of = match project {
                    Some(project) => project_name(index, *project),
                    None => index.state.extension_name(page),
                };
                (place.name.clone(), Some(of))
            }
            (Some(place), Where::Panel { .. } | Where::Artifact { .. } | Where::Space { .. }) => {
                serialize::title(place, read(at).as_ref(), view)
            }
            (None, Where::Space { panel, .. }) => panel.title(read(at).as_ref()),
            (None, _) => Default::default(),
        };
        let updated_ms = looked.and_then(|looked| looked.around.updated_ms);
        let updated = updated_ms.map(|ms| updated_label(ms, now_ms()));
        let mut said = self.tells(
            "look",
            json!({
                "step": unfolded.is_none().then_some(self.step),
                "at": at,
                "since": self.since,
                "from": looked.map(|looked| &looked.from),
                "title": title,
                "subtitle": subtitle,
                "updated_ms": updated_ms,
                "updated": updated,
                "saves": view.filter(|_| !self.on.is_of_a_space()).and_then(the_one_that_saves),
                "trouble": told.trouble,
                "is_loading": told.is_loading,
                "is_reloading": told.is_reloading,
                "waits": told.picked.is_some(),
                "is_old": told.is_old,
                "search": told.search.as_ref().map(|its| json!({"label": its.label, "typed": told.typed})),
            }),
        );
        if unfolded.is_none()
            && let Some(looked) = looked
            && !looked.around.trail.is_empty()
        {
            let trail: Vec<_> = looked
                .around
                .trail
                .iter()
                .map(|step| {
                    json!({
                        "label": step.label,
                        "open": step.open.as_ref().map(text_of),
                    })
                })
                .collect();
            said["trail"] = json!(trail);
        }
        if looked.is_some_and(|looked| looked.page.is_some()) {
            said["html"] = json!(told.trouble.is_none());
            said["is_old"] = json!(false);
            return said;
        }
        let (Some(looked), Some(before)) = (looked, before) else {
            return said;
        };
        let pictures = self.on.thread().map(|thread| Pictures {
            thread,
            as_of: &looked.as_of,
            tried,
        });
        let around = Drawing::of(before, index, pictures, told.picked.as_ref());
        if unfolded.is_some() {
            said["view"] = json!(view.map(|view| serialize::whole(view, &around)));
            return said;
        }
        let is_a_page = self.on.is_a_page();
        if is_a_page {
            said["picks"] = json!(serialize::picks(before, &around));
        }
        let below = is_a_page.then(|| before.below_the_top());
        let below = below.as_ref().unwrap_or(before);
        let Some(view) = view.map(|_| below) else {
            said["view"] = json!(serialize::still_open(below, &around));
            return said;
        };
        if is_a_page || told.search.is_some() {
            let first = serialize::first(view).filter(|_| !told.typed.is_empty());
            said["first"] = json!(first.map(text_of));
            said["view"] = serialize::whole(view, &around);
            return said;
        }
        if let Where::Artifact { extension, .. } = &self.on {
            let owner = extension.parse().ok().map(ToolOwner::Extension);
            let to = owner.map(|connector| sign_ins::id(SignInTo::Connector { connector }));
            let (body, footer) = serialize::dialog(view, &around, &to.unwrap_or_default());
            said["view"] = body;
            said["footer"] = footer;
            return said;
        }
        let asked = self.asked.as_deref().and_then(read);
        let drawn = serialize::page(view, &around, asked.as_ref());
        let goes_on = drawn.sum.is_none() && !matches!(view, View::Nothing { .. });
        said["view"] = drawn.view;
        said["sum"] = json!(drawn.sum);
        said["goes_on_to"] = json!(self.asked.as_ref().filter(|_| goes_on));
        said
    }
}

impl Panel {
    pub fn prompt_context(
        &self,
        source: Option<String>,
    ) -> (
        Option<ProjectId>,
        Option<ThreadId>,
        Option<(ExtensionId, String)>,
    ) {
        match self.on.as_ref().map(|on| &on.on) {
            Some(Where::Space { thread, .. } | Where::Panel { thread, .. }) => {
                (None, Some(*thread), None)
            }
            Some(Where::Page {
                project: Some(project),
                ..
            }) => (Some(*project), None, None),
            Some(Where::Page {
                page,
                project: None,
                ..
            }) => {
                let source = source
                    .map(|src| src.trim().to_owned())
                    .filter(|src| !src.is_empty())
                    .and_then(|src| page.parse::<ExtensionId>().ok().map(|ext| (ext, src)));
                (None, None, source)
            }
            Some(Where::Artifact { .. }) | None => (None, None, None),
        }
    }
    pub fn looks_at(&mut self, now: OnScreen) {
        let had = self.on.as_ref();
        if had.is_none_or(|had| had.on != now.on) {
            self.looks_away();
        }
        let had = self.on.as_ref();
        let is_there = had.is_some_and(|had| (had.step, &had.at) == (now.step, &now.at));
        let opened = self.opening.take_if(|_| !is_there);
        let opened = opened.filter(|its| its.is_told && its.at == read(&now.at));
        match opened {
            Some(opened) => self.step = opened.step,
            None if had.is_some_and(|had| had.step == now.step) => {}
            None => self.step = Step::default(),
        }
        if had.is_none_or(|had| (had.step, &had.at) != (now.step, &now.at)) {
            (self.found, self.told) = (None, None);
        }
        if now.reload {
            self.step.reload();
            self.found.iter().for_each(LiveQuery::asks_again);
            self.unfolded.asks_again();
            self.tries_pictures_again();
        } else if now.again {
            self.step.asks_again();
            self.found.iter().for_each(LiveQuery::asks_again);
            self.unfolded.asks_again();
            self.tries_pictures_again();
        }
        (self.on, self.is_held, self.is_old) = (Some(now), false, false);
    }

    pub fn looks_away(&mut self) {
        *self = Self {
            overview: std::mem::take(&mut self.overview),
            ..Self::default()
        };
    }

    pub fn open_html_step(&mut self, board: &ClientState, at: Value, replace: bool) {
        let Some(on) = self.on.as_ref().filter(|_| self.is_held) else {
            return;
        };
        let at = Some(at).filter(|at| !at.is_null());
        let mut step = Step::default();
        step.looks(board, &on.on, at.clone());
        self.opening = Some(Opening {
            at,
            replace,
            step,
            is_told: false,
        });
    }

    pub fn visible_page(&mut self, board: &ClientState) -> Visible {
        let Some(on) = self.on.as_ref().filter(|_| !self.is_old) else {
            return Visible::Nothing;
        };
        let (place, at) = (on.on.clone(), read(&on.at));
        if !self.is_held {
            return Visible::Loading(place);
        }
        match self.step.now(board) {
            Now::Here(looked) if looked.page.is_some() => Visible::Page(Source {
                place,
                at,
                looked,
                is_fresh: self.step.is_fresh(),
            }),
            Now::Picked { .. } | Now::NotYet { .. } => Visible::Loading(place),
            Now::Here(_) | Now::Failed { .. } => Visible::Nothing,
        }
    }

    pub fn refresh_html(&mut self) -> bool {
        if !self.is_held || self.on.is_none() {
            return false;
        }
        self.step.asks_again();
        true
    }

    pub fn failed_html_refresh(&self) -> Option<String> {
        self.step.why_failed()
    }

    pub fn failed_html_step(&mut self, board: &ClientState) -> Option<(Option<Value>, String)> {
        let opening = self.opening.as_mut().filter(|its| !its.is_told)?;
        let Now::Failed { why, .. } = opening.step.now(board) else {
            return None;
        };
        let opening = self.opening.take()?;
        Some((opening.at, why))
    }

    fn opened_html_step(&mut self, board: &ClientState) -> Option<Value> {
        let on = self.on.as_ref()?;
        let opening = self.opening.as_mut().filter(|its| !its.is_told)?;
        let Now::Here(_) = opening.step.now(board) else {
            return None;
        };
        opening.is_told = true;
        let at = opening.at.as_ref().map(text_of).unwrap_or_default();
        let opens = json!({"step": on.step, "at": at, "replace": opening.replace});
        Some(on.tells("open_html_step", opens))
    }

    pub fn html_action(&self, action: Value) -> Option<Clicks<ClickInPanel>> {
        let on = self.on.as_ref()?;
        let from = self.step.looked()?.from.clone();
        Some(Clicks::in_panel(on.asks_for(&on.at)?, from, action))
    }

    pub fn project(&self) -> Option<ProjectId> {
        match &self.on.as_ref()?.on {
            Where::Page { project, .. } => *project,
            Where::Space { .. } | Where::Panel { .. } | Where::Artifact { .. } => None,
        }
    }

    pub fn picture_in_space(&self, thread: ThreadId, path: &str) -> Option<Vec<u8>> {
        let on = &self.on.as_ref()?.on;
        let is_open = on.is_of_a_space() && on.thread() == Some(thread);
        self.step.picture_in_space(path).filter(|_| is_open)
    }

    fn is_from_another(&self, index: &Index) -> bool {
        let Some(on) = self.on.as_ref().filter(|on| !on.since.is_empty()) else {
            return false;
        };
        let its = on.on.place(index);
        its.is_none_or(|its| its.from != on.since)
    }

    fn is_answered_by_another(&self, index: &Index) -> bool {
        let Some(on) = self.on.as_ref().filter(|on| !on.since.is_empty()) else {
            return false;
        };
        let is_tried = match &on.on {
            Where::Panel { thread, panel } => is_being_tried(index, *thread, panel),
            Where::Space { .. } | Where::Artifact { .. } | Where::Page { .. } => false,
        };
        if is_tried {
            return false;
        }
        let step = self.step.here().filter(|_| !on.is_at_the_start());
        let unfolded = on.unfolds().filter_map(|at| on.asks_for(at));
        let unfolded = unfolded.map(|look| self.unfolded.without_drawing(&look));
        let found = self.found.iter().map(LiveQuery::without_drawing);
        let beside = unfolded.chain(found).filter_map(|now| now.here().cloned());
        let mut all = step.into_iter().chain(beside);
        all.any(|looked| !looked.from.is_empty() && looked.from != on.since)
    }

    pub fn follows(&mut self, board: &ClientState, is_looked_at: bool) {
        self.overview.follows(board, is_looked_at);
        let index = &board.index;
        let is_there = |on: &&OnScreen| {
            let is_stale = self.is_old || self.is_from_another(index) && !on.is_at_the_start();
            let is_answered = on.on.is_of_a_space() || !needs_a_newer_gateway(index);
            is_looked_at && is_answered && !is_stale
        };
        let on = self.on.as_ref().filter(is_there);
        if on.is_some() == self.is_held {
            return self.finds(board);
        }
        self.is_held = on.is_some();
        match on {
            Some(on) => self.step.looks(board, &on.on, read(&on.at)),
            None => self.step.looks_away(),
        }
        let unfolded = on.into_iter().flat_map(|on| {
            let all = on.unfolds();
            all.filter_map(|at| on.asks_for(at))
        });
        self.unfolded.are(board, unfolded);
        self.finds(board);
    }

    fn finds(&mut self, board: &ClientState) {
        let on = self.on.as_ref();
        let on = on.filter(|on| self.is_held && !on.typed.trim().is_empty());
        let next = on.and_then(|on| {
            let at = self.step.here()?.around.search.as_ref()?.at(&on.typed);
            let at = Some(at);
            Some(LookAtPanel {
                at,
                ..on.asks_for("")?
            })
        });
        match (&mut self.found, next) {
            (found, None) => *found = None,
            (Some(found), Some(next)) if *found.of() == next => {}
            (Some(found), Some(next)) => found.turns_to(next),
            (found, Some(next)) => *found = Some(board.shows(next)),
        }
    }

    fn told_on(&mut self, board: &ClientState) -> Option<Told> {
        let index = &board.index;
        let typed = self.on.as_ref()?.typed.clone();
        let page = Told::on_a_step(self.step.now(board));
        let fills_the_page = page.view().is_some_and(serialize::fills_the_page);
        let search = self.step.here().filter(|_| !fills_the_page);
        let search = search.and_then(|its| its.around.search.clone());
        let (now, typed) = match self.found.as_ref().map(LiveQuery::now) {
            None => (page, String::new()),
            Some(Shows::Before { .. } | Shows::NotYet { .. }) => {
                if self.told.is_some() {
                    return None;
                }
                (page, String::new())
            }
            Some(found) => (Told::of(found), typed),
        };
        let has_page = now.looked.as_ref().is_some_and(|its| its.page.is_some());
        let trouble = self.html_problem.filter(|_| has_page).map(sentence);
        let is_reloading = self.step.is_reloading();
        Some(Told {
            search,
            typed,
            is_reloading,
            trouble: trouble.or_else(|| now.trouble.clone()),
            ..now.with(index, &self.tried)
        })
    }

    pub fn takes_turns(&self) -> Arc<Semaphore> {
        self.turns.0.clone()
    }

    pub fn picture_failed(&mut self, thread: ThreadId, path: String) {
        let on = self.on.as_ref().and_then(|on| on.on.thread());
        if on == Some(thread) {
            self.failed.insert(path);
        }
    }

    pub fn tries_pictures_again(&mut self) {
        for path in std::mem::take(&mut self.failed) {
            *self.tried.entry(path).or_default() += 1;
        }
    }

    pub fn news(&mut self, around: &Around) -> Vec<Value> {
        let Around {
            board, why_none, ..
        } = *around;
        let index = &*board.index;
        let mut news: Vec<_> = self.overview.news(around).into_iter().collect();
        let is_from_another = self.is_from_another(index);
        let Some(on) = self.on.as_mut().filter(|_| !self.is_old) else {
            return news;
        };
        let is_of_a_space = on.on.is_of_a_space();
        let why_none = why_none.filter(|_| !is_of_a_space);
        let its = on.on.place(index);
        let is_answered = is_of_a_space || !needs_a_newer_gateway(index);
        let is_gone = is_answered && !on.on.is_there(index);
        if is_gone || is_from_another {
            news.push(on.tells("looks_are_old", json!({"is_gone": is_gone})));
            (self.told, self.told_unfolded) = (None, BTreeMap::new());
        }
        if is_gone {
            self.looks_away();
            return news;
        }
        if is_from_another && !on.is_at_the_start() {
            self.is_old = true;
            return news;
        }
        on.since = its.map(|its| its.from.clone()).unwrap_or_default();
        let is_clicking = match &on.on {
            Where::Panel { thread, panel } => is_clicking(board, *thread, panel),
            Where::Artifact {
                artifact,
                extension,
            } => is_clicking_artifact(board, *artifact, extension),
            Where::Space { .. } | Where::Page { .. } => false,
        };
        if self.told_clicking.replace(is_clicking) != Some(is_clicking) {
            news.push(on.tells("clicking", json!({"on": is_clicking})));
        }
        if is_from_another {
            self.step.forgets();
        }
        if !self.is_held && why_none.is_none() {
            return news;
        }
        if self.is_answered_by_another(index) {
            let on = self.on.iter();
            news.extend(on.map(|on| on.tells("looks_are_old", json!({"is_gone": false}))));
            (self.told, self.told_unfolded, self.is_old) = (None, BTreeMap::new(), true);
            return news;
        }
        news.extend(self.opened_html_step(board));
        let page = match why_none {
            Some(why) => Some(Told::cant(why)),
            None => self.told_on(board),
        };
        let Some(on) = &self.on else {
            return news;
        };
        if let Some(now) = page.filter(|now| self.told.as_ref() != Some(now)) {
            news.push(on.says(None, &now, index, &self.tried));
            self.told = Some(now);
        }
        let mut told = std::mem::take(&mut self.told_unfolded);
        for at in on.unfolds() {
            let look = on.asks_for(at).filter(|_| why_none.is_none());
            let now = match (why_none, look) {
                (Some(why), _) => Told::cant(why),
                (None, Some(look)) => Told::of(self.unfolded.now(&look)).with(index, &self.tried),
                (None, None) => continue,
            };
            if told.remove(at).as_ref() != Some(&now) {
                news.push(on.says(Some(at), &now, index, &self.tried));
            }
            self.told_unfolded.insert(at.clone(), now);
        }
        news
    }
}

pub fn is_clicking(board: &ClientState, thread: ThreadId, panel: &str) -> bool {
    board.is_doing(|its: &Clicks<ClickInPanel>| {
        its.asked.thread == thread && its.asked.panel == panel
    })
}

pub fn is_clicking_artifact(board: &ClientState, artifact: ArtifactId, extension: &str) -> bool {
    board.is_doing(|its: &Clicks<ClickInArtifact>| {
        its.asked.artifact == artifact && its.asked.extension == extension
    })
}

impl Click {
    pub fn is_clicking(&self, board: &ClientState) -> bool {
        match &self.target {
            ClickTarget::Panel { thread, panel } => is_clicking(board, *thread, panel),
            ClickTarget::Artifact {
                artifact,
                extension,
            } => is_clicking_artifact(board, *artifact, extension),
        }
    }

    pub fn clicks(self) -> Result<ClickAction, String> {
        let mut action = serde_json::from_str::<Value>(&self.action)
            .map_err(|error| format!("This button's action is invalid: {error}"))?;
        if let Some(typed) = &self.typed {
            let text = Asks::takes(typed)
                .ok_or_else(|| format!("Type 1 to {} characters", Asks::LONGEST))?;
            action = Asks::says(&action, text);
        }
        Ok(match self.target {
            ClickTarget::Panel { thread, panel } => {
                let seen = LookAtPanel {
                    thread,
                    panel,
                    at: read(&self.at),
                    page_hash: None,
                    supports_prompt: false,
                    supports_copy: false,
                };
                ClickAction::Panel(thread, Clicks::in_panel(seen, self.from, action))
            }
            ClickTarget::Artifact {
                artifact,
                extension,
            } => {
                let seen = LookAtArtifact {
                    artifact,
                    extension,
                    at: read(&self.at),
                };
                ClickAction::Artifact(Clicks::in_artifact(seen, self.from, action))
            }
        })
    }
}

pub fn opens(thread: ThreadId, panel: &str, at: Option<&Value>, asked: Option<&Value>) -> Value {
    json!({
        "heard": "open_panel",
        "thread": thread,
        "panel": panel,
        "at": at.map(text_of),
        "asked": asked.map(text_of),
    })
}
