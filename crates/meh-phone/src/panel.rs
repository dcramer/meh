mod drawn;
pub mod large;
pub mod overview;

use drawn::{MOST_UNFOLDED, Pictures, read, text_of};
use meh_client::{
    board::Board,
    files::in_view::the_one_that_saves,
    query::{LiveQueries, LiveQuery, Shows},
    views::{Clicks, needs_a_newer_gateway, place},
    words::sentence,
};
use meh_link::api::{
    threads::ThingPage,
    views::{ClickInPanel, Inside, LookAtPanel, Looked, Place, Saw},
};
use meh_proto::{
    id::ThreadId,
    ui::{Asks, Search, View},
};
use overview::{Around, Overview};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::Semaphore;

const PICTURES_AT_ONCE: usize = 8;

#[derive(Debug, Deserialize)]
pub struct OnScreen {
    thread: ThreadId,
    panel: String,
    #[serde(default)]
    at: String,
    #[serde(default)]
    unfolded: Vec<String>,
    #[serde(default)]
    asked: Option<String>,
    #[serde(default)]
    typed: String,
    #[serde(default)]
    again: bool,
}

#[derive(Debug, Deserialize)]
pub struct Click {
    pub thread: ThreadId,
    pub panel: String,
    #[serde(default)]
    at: String,
    from: String,
    action: String,
    #[serde(default)]
    typed: Option<String>,
}

#[derive(Default)]
pub struct Panel {
    on: Option<OnScreen>,
    page: LiveQueries<LookAtPanel>,
    unfolded: LiveQueries<LookAtPanel>,
    found: Option<LiveQuery<LookAtPanel>>,
    is_held: bool,
    told: BTreeMap<String, Told>,
    from: String,
    told_clicking: Option<bool>,
    turns: Turns,
    pub overview: Overview,
    failed: BTreeSet<String>,
    tried: BTreeMap<String, u32>,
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
    trouble: Option<String>,
    is_loading: bool,
    tried: Vec<u32>,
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
            && self.trouble == other.trouble
            && self.is_loading == other.is_loading
            && self.tried == other.tried
            && self.search == other.search
            && self.typed == other.typed
    }
}

impl Told {
    fn of(now: Shows<Looked>, tried: &BTreeMap<String, u32>) -> Self {
        let (looked, trouble, is_loading) = match now {
            Shows::Here { answer, .. } => match &answer.is {
                Saw::View(_) => (Some(answer), None, false),
                Saw::Failed(why) => (None, Some(sentence(why)), false),
            },
            Shows::Not { why } => (None, Some(sentence(&why)), false),
            Shows::Before { is_slow, .. } | Shows::NotYet { is_slow } => (None, None, is_slow),
        };
        let mut told = Self {
            looked,
            trouble,
            is_loading,
            ..Self::default()
        };
        let files = told.view().map(View::files).unwrap_or_default();
        let times = |path: &str| tried.get(path).copied().unwrap_or_default();
        told.tried = files.into_iter().map(times).collect();
        told
    }

    fn cant(why: &str) -> Self {
        Self {
            trouble: Some(sentence(why)),
            ..Self::default()
        }
    }

    fn view(&self) -> Option<&View> {
        match &self.looked.as_ref()?.is {
            Saw::View(view) => Some(view),
            Saw::Failed(_) => None,
        }
    }
}

impl OnScreen {
    fn asks_for(&self, at: &str) -> LookAtPanel {
        LookAtPanel {
            thread: self.thread,
            panel: self.panel.clone(),
            at: read(at),
        }
    }

    fn unfolds(&self) -> impl Iterator<Item = &String> {
        let unfolded = self.unfolded.iter().filter(|at| **at != self.at);
        unfolded.take(MOST_UNFOLDED)
    }

    fn all(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.at).chain(self.unfolds())
    }

    fn says(
        &self,
        at: &str,
        told: &Told,
        place: Option<&Place>,
        tried: &BTreeMap<String, u32>,
    ) -> Value {
        let (its, view) = (read(at), told.view());
        let looked = told.looked.as_ref();
        let (title, subtitle) = match place {
            Some(place) => drawn::title(place, its.as_ref(), view),
            None => Default::default(),
        };
        let asked = self.asked.as_deref().and_then(read);
        let mut said = json!({
            "heard": "look",
            "thread": self.thread,
            "panel": self.panel,
            "at": at,
            "from": looked.map(|looked| &looked.from),
            "title": title,
            "subtitle": subtitle,
            "saves": view.and_then(the_one_that_saves),
            "trouble": told.trouble,
            "is_loading": told.is_loading,
            "search": told.search.as_ref().map(|its| json!({"label": its.label, "typed": told.typed})),
        });
        let (Some(looked), Some(view)) = (looked, view) else {
            return said;
        };
        let pictures = Pictures {
            thread: self.thread,
            as_of: &looked.as_of,
            tried,
        };
        if at != self.at {
            said["view"] = drawn::whole(view, &pictures);
            return said;
        }
        if told.search.is_some() {
            let first = drawn::first(view).filter(|_| !told.typed.is_empty());
            said["first"] = json!(first.map(text_of));
            said["view"] = drawn::whole(view, &pictures);
            return said;
        }
        let drawn = drawn::page(view, &pictures, asked.as_ref());
        let goes_on = drawn.sum.is_none() && !matches!(view, View::Nothing { .. });
        said["view"] = drawn.view;
        said["sum"] = json!(drawn.sum);
        said["goes_on_to"] = json!(self.asked.as_ref().filter(|_| goes_on));
        said
    }
}

impl Panel {
    pub fn looks_at(&mut self, now: OnScreen) {
        let had = self.on.as_ref();
        let is_same = had.is_some_and(|had| (had.thread, &had.panel) == (now.thread, &now.panel));
        if !is_same {
            self.looks_away();
        }
        if had_another_page(self.on.as_ref(), &now) {
            self.told.remove(&now.at);
            self.found = None;
        }
        if now.again {
            self.page.asks_again();
            self.found.iter().for_each(LiveQuery::asks_again);
            self.unfolded.asks_again();
            self.tries_pictures_again();
        }
        (self.on, self.is_held) = (Some(now), false);
    }

    pub fn looks_away(&mut self) {
        *self = Self {
            overview: std::mem::take(&mut self.overview),
            ..Self::default()
        };
    }

    pub fn lists(&self) -> Option<ThreadId> {
        self.overview.of()
    }

    pub fn newest(&self) -> Option<Arc<ThingPage>> {
        self.overview.newest()
    }

    pub fn follows(&mut self, board: &Board, is_looked_at: bool) {
        self.overview.follows(board, is_looked_at);
        let is_wanted = is_looked_at && !needs_a_newer_gateway(&board.index);
        let on = self.on.as_ref().filter(|_| is_wanted);
        if on.is_some() == self.is_held {
            return self.finds(board);
        }
        self.is_held = on.is_some();
        self.page.are(board, on.map(|on| on.asks_for(&on.at)));
        let unfolded = on.into_iter().flat_map(|on| {
            let all = on.unfolds();
            all.map(|at| on.asks_for(at))
        });
        self.unfolded.are(board, unfolded);
        self.finds(board);
    }

    fn search(&self, on: &OnScreen) -> Option<Search> {
        let its = self.page.without_drawing(&on.asks_for(&on.at));
        its.answer()?.around.search.clone()
    }

    fn finds(&mut self, board: &Board) {
        let on = self.on.as_ref();
        let on = on.filter(|on| self.is_held && !on.typed.trim().is_empty());
        let next = on.and_then(|on| {
            let at = self.search(on)?.at(&on.typed);
            Some(LookAtPanel {
                at: Some(at),
                ..on.asks_for("")
            })
        });
        match (&mut self.found, next) {
            (found, None) => *found = None,
            (Some(found), Some(next)) if *found.of() == next => {}
            (Some(found), Some(next)) => found.turns_to(next),
            (found, Some(next)) => *found = Some(board.shows(next)),
        }
    }

    fn told_on(&self, on: &OnScreen) -> Option<Told> {
        let page = Told::of(self.page.now(&on.asks_for(&on.at)), &self.tried);
        let fills_the_page = page.view().is_some_and(drawn::fills_the_page);
        let search = self.search(on).filter(|_| !fills_the_page);
        let (now, typed) = match self.found.as_ref().map(LiveQuery::now) {
            None => (page, String::new()),
            Some(Shows::Before { .. } | Shows::NotYet { .. }) => {
                if self.told.contains_key(&on.at) {
                    return None;
                }
                (page, String::new())
            }
            Some(found) => (Told::of(found, &self.tried), on.typed.clone()),
        };
        Some(Told {
            search,
            typed,
            ..now
        })
    }

    pub fn takes_turns(&self) -> Arc<Semaphore> {
        self.turns.0.clone()
    }

    pub fn picture_failed(&mut self, thread: ThreadId, path: String) {
        if self.on.as_ref().is_some_and(|on| on.thread == thread) {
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
        let mut news: Vec<_> = self.overview.news(around).into_iter().collect();
        let Some(on) = &self.on else {
            return news;
        };
        let its = place(&board.index, &on.panel, Inside::Thread);
        let is_gone = its.is_none() && !needs_a_newer_gateway(&board.index);
        let from = its.map(|its| its.from.as_str()).unwrap_or_default();
        if is_gone || (!self.from.is_empty() && self.from != from) {
            news.push(json!({
                "heard": "looks_are_old",
                "panel": on.panel,
                "is_gone": is_gone,
            }));
            self.told.clear();
        }
        if is_gone {
            self.looks_away();
            return news;
        }
        self.from = from.to_owned();
        let is_clicking = is_clicking(board, on.thread, &on.panel);
        if self.told_clicking.replace(is_clicking) != Some(is_clicking) {
            news.push(json!({"heard": "clicking", "panel": on.panel, "on": is_clicking}));
        }
        if !self.is_held && why_none.is_none() {
            return news;
        }
        let its_page = why_none.is_none().then(|| self.told_on(on));
        let mut its_page = its_page.flatten();
        let mut told = std::mem::take(&mut self.told);
        for at in on.all() {
            let now = match why_none {
                Some(why) => Told::cant(why),
                None if *at == on.at => match its_page.take() {
                    Some(now) => now,
                    None => {
                        let had = told.remove(at).map(|had| (at.clone(), had));
                        self.told.extend(had);
                        continue;
                    }
                },
                None => Told::of(self.unfolded.now(&on.asks_for(at)), &self.tried),
            };
            let had = told.remove(at);
            if had.as_ref() != Some(&now) {
                news.push(on.says(at, &now, its, &self.tried));
            }
            self.told.insert(at.clone(), now);
        }
        news
    }
}

fn had_another_page(had: Option<&OnScreen>, now: &OnScreen) -> bool {
    had.is_none_or(|had| (&had.at, &had.asked) != (&now.at, &now.asked))
}

pub fn is_clicking(board: &Board, thread: ThreadId, panel: &str) -> bool {
    board.is_doing(|its: &Clicks<ClickInPanel>| {
        its.asked.thread == thread && its.asked.panel == panel
    })
}

impl Click {
    pub fn clicks(self) -> Result<Clicks<ClickInPanel>, String> {
        let mut action = serde_json::from_str::<Value>(&self.action)
            .map_err(|error| format!("That button says something odd: {error}"))?;
        if let Some(typed) = &self.typed {
            let text = Asks::takes(typed)
                .ok_or_else(|| format!("Type 1 to {} characters", Asks::LONGEST))?;
            action = Asks::says(&action, text);
        }
        let seen = LookAtPanel {
            thread: self.thread,
            panel: self.panel,
            at: read(&self.at),
        };
        Ok(Clicks::in_panel(seen, self.from, action))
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
