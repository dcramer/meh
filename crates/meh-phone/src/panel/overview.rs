use super::drawn;
use crate::arrived::{Arrived, is_only_for_a_computer};
use meh_client::{
    board::Board,
    now_ms,
    outbox::is_starting,
    overview::{
        ASKS_BEFORE_THE_END, NOTHING_YET, Row, SEARCH, icon_of_screens, icon_or_puzzle, made,
        searches, shown_by,
    },
    pleasantries::{Moment, say},
    query::{Fresh, LiveQueries, Shows},
    tabs::{Key, not_on},
    things::ThingsIn,
    views::{needs_a_newer_gateway, places},
    words::{age, sentence},
};
use meh_link::api::{
    Index, OnScreen,
    threads::ThingPage,
    views::{GetPanels, Inside},
};
use meh_proto::{id::ThreadId, thing::At, ui::Glance};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const SLOW: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Listing {
    pub thread: ThreadId,
    #[serde(default)]
    words: Option<String>,
    #[serde(default)]
    at_least: usize,
    #[serde(default)]
    again: bool,
}

#[derive(Default)]
pub struct Overview {
    on: Option<Listing>,
    since: Option<Instant>,
    is_held: bool,
    is_away: bool,
    panels: LiveQueries<GetPanels>,
    newest: LiveQueries<ThingsIn>,
    all: LiveQueries<ThingsIn>,
    told: Value,
    had: Option<(ThreadId, Vec<OnScreen>)>,
}

pub struct Around<'a> {
    pub board: &'a Board,
    pub why_none: Option<&'a str>,
    pub screens: Option<&'a [OnScreen]>,
    pub arrived: &'a Arrived,
}

impl Listing {
    fn all(&self) -> Option<ThingsIn> {
        let words = self.words.as_ref()?.trim().to_owned();
        Some(ThingsIn {
            thread: self.thread,
            words,
            at_least: self.at_least.max(1),
        })
    }

    fn panels(&self) -> GetPanels {
        let thread = self.thread;
        GetPanels { thread, only: None }
    }
}

fn for_a_phone(page: &ThingPage) -> ThingPage {
    let is_shown = |thing: &&meh_proto::thing::Thing| !is_only_for_a_computer(thing);
    let items: Vec<_> = page.items.iter().filter(is_shown).cloned().collect();
    let left_out = page.items.len() - items.len();
    ThingPage {
        total: page.total.saturating_sub(left_out),
        items,
        next: page.next,
    }
}

fn has(row: &Row, words: &str) -> bool {
    let its = format!("{}\n{}", row.tab.name, row.about).to_lowercase();
    let words = words.to_lowercase();
    words.split_whitespace().all(|word| its.contains(word))
}

impl Overview {
    pub fn lists(&mut self, now: Listing) {
        let had = self.on.as_ref();
        if had.is_none_or(|had| had.thread != now.thread) {
            self.leaves();
            self.since = Some(Instant::now());
        }
        let is_the_same = self.on.as_ref() == Some(&now);
        if now.again {
            self.panels.asks_again();
            self.newest.asks_again();
            self.all.asks_again();
        }
        if !is_the_same {
            self.told = Value::Null;
        }
        (self.on, self.is_held) = (Some(now), false);
    }

    pub fn leaves(&mut self) {
        *self = Self {
            had: self.had.take(),
            ..Self::default()
        };
    }

    pub fn of(&self) -> Option<ThreadId> {
        self.on.as_ref().map(|on| on.thread)
    }

    pub fn follows(&mut self, board: &Board, is_looked_at: bool) {
        let has_started = |on: &&Listing| {
            let listed = board.index.threads.get(&on.thread);
            listed.is_some_and(|listed| !is_starting(listed))
        };
        self.is_away = !is_looked_at;
        let on = self.on.as_ref().filter(|_| is_looked_at);
        let on = on.filter(has_started);
        if on.is_some() == self.is_held {
            return;
        }
        self.is_held = on.is_some();
        let has_panels = !needs_a_newer_gateway(&board.index);
        let lists_panels = on.filter(|on| has_panels && on.words.is_none());
        self.panels.are(board, lists_panels.map(Listing::panels));
        self.newest
            .are(board, on.map(|on| ThingsIn::newest(on.thread)));
        self.all.are(board, on.and_then(Listing::all));
    }

    pub fn newest(&self) -> Option<std::sync::Arc<ThingPage>> {
        let newest = ThingsIn::newest(self.of()?);
        self.newest.without_drawing(&newest).here().cloned()
    }

    pub fn news(&mut self, around: &Around) -> Option<Value> {
        let on = self.on.as_ref().filter(|_| !self.is_away)?;
        if let Some(screens) = around.screens {
            self.had = Some((on.thread, screens.to_vec()));
        }
        let had = self.had.as_ref().filter(|(of, _)| *of == on.thread);
        let had = had.map(|(_, screens)| screens.as_slice());
        let is_new = |key: &Key| {
            let mut new = around.arrived.new_in(on.thread).iter();
            new.any(|tab| tab.key == *key)
        };
        let is_slow = self.since.is_some_and(|since| since.elapsed() >= SLOW);
        let screens = had.or(is_slow.then_some(&[]));
        let now = match on.all() {
            None => self.overview(on, around, screens, is_new),
            Some(asked) => self.everything(on, &asked, around, screens, is_new),
        };
        (self.told != now).then(|| {
            self.told.clone_from(&now);
            now
        })
    }

    fn things(&self, on: &Listing) -> Shows<ThingPage> {
        self.newest.now(&ThingsIn::newest(on.thread))
    }

    fn overview(
        &self,
        on: &Listing,
        around: &Around,
        screens: Option<&[OnScreen]>,
        is_new: impl Fn(&Key) -> bool,
    ) -> Value {
        let index = &around.board.index;
        let things = self.things(on);
        let page = things.answer().map(|page| for_a_phone(page));
        let icon = |by: &str| icon_of_screens(index.state.extensions.get(by));
        let shown = page
            .as_ref()
            .zip(screens)
            .map(|(page, screens)| made(page, screens, |_| false, icon));
        let is_here = shown.is_some();
        let made = shown.unwrap_or_default();
        let (panels, has_said) = self.panels(on, index);
        let is_nothing = is_here && made.live.is_empty() && made.things.is_empty();
        let why = around.why_none.map(sentence);
        let why = why.or_else(|| things.why_not().map(|why| sentence(&why)));
        let nothing = (is_nothing && !has_said).then(|| NOTHING_YET.to_owned());
        let shown_keys: Vec<_> = made.things.iter().map(|row| row.tab.key.clone()).collect();
        let news = around.arrived.new_in(on.thread).iter();
        let mut older = news.filter(|tab| !matches!(tab.key, Key::Screen { .. }));
        let has_older_news = older.any(|tab| !shown_keys.contains(&tab.key));
        json!({
            "heard": "overview",
            "thread": on.thread,
            "panels": panels,
            "from": from(index, on.thread),
            "live": rows(&made.live, icon, &is_new),
            "things": rows(&made.things, icon, &is_new),
            "all": made.all,
            "all_has_news": made.all.is_some() && has_older_news,
            "says": why.or(nothing),
            "is_loading": matches!(things, Shows::NotYet { is_slow: true }),
        })
    }

    fn panels(&self, on: &Listing, index: &Index) -> (Vec<Value>, bool) {
        let said = self.panels.now(&on.panels());
        let tabs = said.answer().map_or(&[][..], |panels| &panels.tabs);
        let mut has_said = false;
        let there = places(index, Inside::Thread).filter(|its| drawn::can_show(its));
        let rows = there.map(|its| {
            let tab = tabs.iter().find(|tab| tab.id == its.extension);
            let glance = tab.and_then(|tab| tab.glance.clone());
            has_said |= glance.is_some();
            let Glance {
                says,
                counts,
                more,
                failed,
            } = glance.unwrap_or_default();
            json!({
                "panel": its.extension,
                "name": its.name,
                "icon": icon_or_puzzle(&its.icon),
                "about": more,
                "says": says,
                "counts": counts,
                "failed": failed,
            })
        });
        (rows.collect(), has_said)
    }

    fn everything(
        &self,
        on: &Listing,
        asked: &ThingsIn,
        around: &Around,
        screens: Option<&[OnScreen]>,
        is_new: impl Fn(&Key) -> bool,
    ) -> Value {
        let index = &around.board.index;
        let newest = self.things(on);
        let found = match self.all.now(asked) {
            Shows::NotYet { .. } if asked.words.is_empty() => self.things(on),
            found => found,
        };
        let icon = |by: &str| icon_of_screens(index.state.extensions.get(by));
        let page = found.answer().map(|page| for_a_phone(page));
        let all = page.as_ref().zip(screens).map(|(page, screens)| {
            let live = screens.iter().map(Row::live);
            let live = live.filter(|row| has(row, &asked.words));
            let things = not_on(&page.items, screens);
            let things = things.map(|its| Row::thing(its, icon));
            live.chain(things).collect::<Vec<_>>()
        });
        let is_over = matches!(found.is(), Fresh::Now | Fresh::AsOf(_));
        let is_nothing = is_over && all.as_ref().is_some_and(Vec::is_empty);
        let nothing = is_nothing.then(|| match asked.words.as_str() {
            "" => NOTHING_YET,
            _ => say(Moment::NothingFound, now_ms()),
        });
        let why = found.why_not().map(|why| sentence(&why));
        let more = match &found {
            Shows::Here {
                answer,
                is: Fresh::Now,
            } if answer.next.is_some() => Some(answer.items.len() + 1),
            _ => None,
        };
        let whole = newest.answer().or_else(|| {
            let all = found.answer();
            all.filter(|_| asked.words.is_empty())
        });
        let search = whole.map_or_else(
            || SEARCH.to_owned(),
            |page| searches(for_a_phone(page).total),
        );
        let all = all.unwrap_or_default();
        json!({
            "heard": "things",
            "thread": on.thread,
            "words": asked.words,
            "from": from(index, on.thread),
            "search": search,
            "rows": rows(&all, icon, &is_new),
            "asks_from": all.len().saturating_sub(ASKS_BEFORE_THE_END),
            "at_least": more,
            "says": why.or_else(|| nothing.map(str::to_owned)),
            "is_loading": matches!(found, Shows::NotYet { is_slow: true }),
        })
    }
}

fn from(index: &Index, thread: ThreadId) -> String {
    let profile = index.threads.get(&thread).map(|its| its.summary.profile);
    shown_by(profile.and_then(|profile| index.state.profiles.get(&profile)))
}

fn rows(
    all: &[Row],
    icon_of_screens: impl Fn(&str) -> String,
    is_new: impl Fn(&Key) -> bool,
) -> Vec<Value> {
    let rows = all.iter().map(|row| {
        let Row { tab, about, .. } = row;
        let mut icon = tab.icon.clone();
        let opens = match &tab.key {
            Key::Screen { by, id } => {
                if icon.is_empty() {
                    icon = icon_of_screens(by);
                }
                json!({"screen": {"by": by, "id": id}})
            }
            Key::Page(url) => json!({"url": url}),
            Key::Block { seq, index } => json!({"thing": At { seq: *seq, index: *index }}),
            Key::Tool(_) | Key::Picture(_) | Key::Things => Value::Null,
        };
        json!({
            "id": serde_json::to_string(&tab.key).unwrap_or_default(),
            "name": tab.name,
            "icon": icon,
            "about": about,
            "when": row.when(age),
            "is_new": is_new(&tab.key),
            "opens": opens,
        })
    });
    rows.collect()
}
