use crate::panel::space::{details, panel_rows, root_space};
use meh_client::{
    client_state::ClientState,
    context_usage,
    empty_states::{Moment, say},
    formatting::{age, sentence},
    now_ms,
    outbox::is_starting,
    overview::{
        ASKS_BEFORE_THE_END, NOTHING_YET, Row, SEARCH, icon_or_puzzle, made, searches, shown_by,
    },
    query::{Fresh, LiveQueries, LiveQuery, SAYS_LOADING_AFTER, Shows},
    spaces::Memory,
    subthreads,
    tabs::{Key, Tab, not_on},
    thread_artifacts::ThreadArtifacts,
    views::{FILE, is_in_thread, needs_a_newer_gateway, places, what_opens},
};
use meh_link::{
    api::{
        Index, Listed, OnScreen, UnseenItems,
        devices::DeviceIs,
        spaces::{GetSpaceBrief, GetSpaceMemory},
        threads::ThingPage,
        views::{GetPanels, Inside},
    },
    thread_search,
};
use meh_proto::{
    id::{SpaceId, ThreadId},
    shown_item::{Kind, ShownItem, ShownItemRef},
    ui::Glance,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Instant};
use url::{Host, Url};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Listing {
    pub thread: ThreadId,
    #[serde(default)]
    words: Option<String>,
    #[serde(default)]
    at_least: usize,
    #[serde(default)]
    subthreads: bool,
}

#[derive(Clone, PartialEq)]
struct Held {
    has_panels: bool,
    newest: ThreadArtifacts,
    all: Option<ThreadArtifacts>,
}

#[derive(Default)]
pub struct Overview {
    on: Option<Listing>,
    since: Option<Instant>,
    held: Option<Held>,
    held_space: Option<SpaceId>,
    is_away: bool,
    panels: LiveQueries<GetPanels>,
    newest: LiveQueries<ThreadArtifacts>,
    all: LiveQueries<ThreadArtifacts>,
    space_brief: LiveQueries<GetSpaceBrief>,
    space_memory: LiveQueries<GetSpaceMemory>,
    told: Value,
    had: Option<(ThreadId, Vec<OnScreen>)>,
}

pub struct Around<'a> {
    pub board: &'a ClientState,
    pub why_none: Option<&'a str>,
    pub screens: Option<&'a [OnScreen]>,
    pub why_no_screens: Option<&'a str>,
    pub connected: bool,
}

impl Around<'_> {
    fn can_reach_screens(&self, listed: &Listed) -> bool {
        let device = self.board.index.device(listed.worker);
        let is_away = matches!(device.is, DeviceIs::Offline | DeviceIs::Suspended);
        self.connected && self.why_no_screens.is_none() && !is_away
    }
}

impl Listing {
    fn all(&self) -> Option<ThreadArtifacts> {
        let words = self.words.as_ref()?.trim().to_owned();
        Some(ThreadArtifacts {
            thread: self.thread,
            words,
            at_least: self.at_least,
        })
    }

    fn panels(&self) -> GetPanels {
        let thread = self.thread;
        GetPanels { thread, only: None }
    }
}

pub fn is_only_for_a_computer(thing: &ShownItem) -> bool {
    let Key::Page(url) = Tab::thing(thing).key else {
        return false;
    };
    names_no_file(&url) || thing.kind == Kind::Page && is_local(&url)
}

fn names_no_file(url: &str) -> bool {
    url.starts_with("file:")
}

fn is_local(url: &str) -> bool {
    let url = Url::parse(url).ok();
    match url.as_ref().and_then(Url::host) {
        Some(Host::Domain(name)) => name.trim_end_matches('.') == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => false,
    }
}

fn for_a_phone(page: &ThingPage) -> ThingPage {
    let is_shown = |thing: &&ShownItem| !is_only_for_a_computer(thing);
    let items: Vec<_> = page.items.iter().filter(is_shown).cloned().collect();
    let left_out = page.items.len() - items.len();
    ThingPage {
        total: page.total.saturating_sub(left_out),
        items,
        next: page.next,
    }
}

fn lacks_rows(page: &ThingPage) -> bool {
    let shown = page.items.iter().filter(|it| !is_only_for_a_computer(it));
    page.next.is_some() && shown.count() < ASKS_BEFORE_THE_END
}

fn with_enough(
    asked: ThreadArtifacts,
    had: Option<&ThreadArtifacts>,
    things: &LiveQueries<ThreadArtifacts>,
) -> ThreadArtifacts {
    let had = had.filter(|had| (had.thread, &had.words) == (asked.thread, &asked.words));
    let at_least = had.map_or(0, |had| had.at_least).max(asked.at_least);
    let asked = ThreadArtifacts { at_least, ..asked };
    match things.without_drawing(&asked) {
        Shows::Here { answer, is } if is == Fresh::Now && lacks_rows(&answer) => ThreadArtifacts {
            at_least: answer.items.len() + 1,
            ..asked
        },
        _ => asked,
    }
}

fn known(things: &Shows<ThingPage>) -> Option<ThingPage> {
    let is_coming = things.is() == Fresh::Coming;
    let page = things
        .answer()
        .filter(|page| !is_coming || !lacks_rows(page));
    page.map(|page| for_a_phone(page))
}

fn has(row: &Row, words: &str) -> bool {
    let its = format!("{}\n{}", row.tab.name, row.about);
    thread_search::score(words, &its, "").is_some()
}

impl Overview {
    pub fn lists(&mut self, now: Listing) {
        let had = self.on.as_ref();
        if had.is_none_or(|had| had.thread != now.thread) {
            self.leaves();
            self.since = Some(Instant::now());
        }
        if self.on.as_ref() != Some(&now) {
            self.told = Value::Null;
        }
        self.on = Some(now);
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

    pub fn lists_screens_of(&self) -> Option<ThreadId> {
        let on = self.on.as_ref().filter(|on| !on.subthreads);
        on.map(|on| on.thread)
    }

    pub fn follows(&mut self, board: &ClientState, is_looked_at: bool) {
        let has_started = |on: &&Listing| {
            let listed = board.index.threads.get(&on.thread);
            listed.is_some_and(|listed| !is_starting(listed))
        };
        self.is_away = !is_looked_at;
        let active_overview = self
            .on
            .as_ref()
            .filter(|on| is_looked_at && !on.subthreads && on.words.is_none());
        let space = active_overview
            .and_then(|on| root_space(&board.index, on.thread))
            .map(|(space, _)| space);
        if space != self.held_space {
            self.space_brief
                .are(board, space.map(|space| GetSpaceBrief { space }));
            self.space_memory
                .are(board, space.map(|space| GetSpaceMemory { space }));
            self.held_space = space;
        }
        let on = self.on.as_ref().filter(|_| is_looked_at);
        let on = on.filter(|on| !on.subthreads).filter(has_started);
        let had = self.held.as_ref();
        let held = on.map(|on| {
            let (newest, all) = (ThreadArtifacts::newest(on.thread), on.all());
            let had_all = had.and_then(|had| had.all.as_ref());
            Held {
                has_panels: on.words.is_none() && !needs_a_newer_gateway(&board.index),
                newest: with_enough(newest, had.map(|had| &had.newest), &self.newest),
                all: all.map(|all| with_enough(all, had_all, &self.all)),
            }
        });
        if held == self.held {
            return;
        }
        let its = held.as_ref();
        let panels = on.filter(|_| its.is_some_and(|its| its.has_panels));
        self.panels.are(board, panels.map(Listing::panels));
        self.newest.are(board, its.map(|its| its.newest.clone()));
        self.all.are(board, its.and_then(|its| its.all.clone()));
        self.held = held;
    }

    pub fn news(&mut self, around: &Around) -> Option<Value> {
        let on = self.on.as_ref().filter(|_| !self.is_away)?;
        let threads = &around.board.index.threads;
        let listed = threads.get(&on.thread)?;
        if on.subthreads {
            let now = self.all_subthreads(on, around);
            return (self.told != now).then(|| {
                self.told.clone_from(&now);
                now
            });
        }
        if let Some(screens) = around.screens {
            self.had = Some((on.thread, screens.to_vec()));
        }
        let had = self.had.as_ref().filter(|(of, _)| *of == on.thread);
        let had = had.map(|(_, screens)| screens.as_slice());
        let has_none = around.why_no_screens.is_some() || around.board.as_of().is_some();
        let screens = had.or(has_none.then_some(&[]));
        let all = self.held.as_ref().and_then(|held| held.all.clone());
        let now = match all.or_else(|| on.all()) {
            None => self.overview(on, around, screens, listed),
            Some(asked) => self.everything(on, &asked, around, screens, listed),
        };
        (self.told != now).then(|| {
            self.told.clone_from(&now);
            now
        })
    }

    fn things_of(&self, is_empty: bool) -> Shows<ThingPage> {
        match is_empty {
            true => Shows::Here {
                answer: Arc::default(),
                is: Fresh::Now,
            },
            false => self.things(),
        }
    }

    fn things(&self) -> Shows<ThingPage> {
        match &self.held {
            Some(held) => self.newest.now(&held.newest),
            None => Shows::NotYet { is_slow: false },
        }
    }

    fn is_loading(&self, things: &Shows<ThingPage>) -> bool {
        match things {
            Shows::NotYet { is_slow } if self.held.is_some() => *is_slow,
            _ => self
                .since
                .is_some_and(|since| since.elapsed() >= SAYS_LOADING_AFTER),
        }
    }

    fn overview(
        &self,
        on: &Listing,
        around: &Around,
        screens: Option<&[OnScreen]>,
        listed: &Listed,
    ) -> Value {
        let index = &around.board.index;
        let space = root_space(index, on.thread);
        let is_an_empty_space =
            space.is_some() && index.threads.get(&on.thread).is_some_and(is_starting);
        let things = self.things_of(is_an_empty_space);
        let screens = screens.or(is_an_empty_space.then_some(&[]));
        let why_no_things = things.why_not().map(|why| sentence(&why));
        let page = known(&things).or_else(|| why_no_things.as_ref().map(|_| ThingPage::default()));
        let icon = |by: &str| index.state.icon_of_screens(by);
        let shown = page
            .as_ref()
            .zip(screens)
            .map(|(page, screens)| made(page, screens, |_| false, icon));
        let is_here = shown.is_some();
        let made = shown.unwrap_or_default();
        let space_has_files_panel = space.is_some_and(|(_, its)| !its.unavailable);
        let (panels, are_panels_known) = match is_an_empty_space {
            true => (vec![], true),
            false => self.panels(on, index, space_has_files_panel),
        };
        let of_space = space
            .map(|(space_id, its)| panel_rows(index, space_id, its))
            .into_iter()
            .flatten();
        let panels: Vec<_> = of_space.chain(panels).collect();
        let unsent = around.board.not_sent();
        let is_live = around.connected;
        let subthreads = listed_subthreads(index, on.thread, &unsent, is_live);
        let why = around.why_none.filter(|_| !is_an_empty_space);
        let why = why.map(sentence);
        let why_not = why_no_things.or_else(|| around.why_no_screens.map(str::to_owned));
        let why = why.or(why_not.filter(|_| is_here));
        let shown_keys: Vec<_> = made.things.iter().map(|row| row.tab.key.clone()).collect();
        let new = listed.whats_new.as_ref();
        let new = new.map_or(&[][..], UnseenItems::things).iter();
        let mut new = new.filter(|its| !is_only_for_a_computer(its));
        let all_artifacts =
            meh_client::artifact_store::thread_artifacts_filtered(index, on.thread, true);
        let archived_artifacts_count = all_artifacts
            .iter()
            .filter(|s| s.archived_at_ms.is_some())
            .count();
        let artifacts: Vec<Value> = all_artifacts
            .into_iter()
            .map(|summary| {
                json!({
                    "id": summary.id,
                    "name": summary.name,
                    "icon": summary.icon.as_deref().unwrap_or("layout-grid"),
                    "scope": "",
                    "version": summary.latest_version,
                    "has_errors": summary.has_errors,
                    "archived": summary.archived_at_ms.is_some(),
                    "when": age(summary.updated_at_ms, now_ms()),
                })
            })
            .collect();
        let context = context_usage::of_thread(&listed.summary);
        let has_rows = !(panels.is_empty()
            && artifacts.is_empty()
            && made.live.is_empty()
            && made.things.is_empty());
        let is_nothing = is_here
            && are_panels_known
            && !has_rows
            && made.all.is_none()
            && subthreads.is_none()
            && space.is_none()
            && context.is_none()
            && !listed.status.moves();
        let nothing = is_nothing.then(|| NOTHING_YET.to_owned());
        let can_reach_screens = around.can_reach_screens(listed);
        let has_older_news = new.any(|its| !shown_keys.contains(&Tab::thing(its).key));
        let space_details = space.map(|(space_id, its)| {
            let brief = self
                .space_brief
                .all()
                .find(|live| live.of().space == space_id)
                .map(LiveQuery::now);
            let memory = self
                .space_memory
                .all()
                .find(|live| live.of().space == space_id)
                .map(|live| Memory::now(index, live));
            details(index, its, listed, brief, memory)
        });
        json!({
            "heard": "overview",
            "thread": on.thread,
            "context": context,
            "panels": panels,
            "space": space_details,
            "subthreads": subthreads,
            "artifacts": artifacts,
            "archived_artifacts_count": archived_artifacts_count,
            "from": from(index, listed),
            "live": rows(&made.live, listed, can_reach_screens),
            "things": rows(&made.things, listed, can_reach_screens),
            "all": made.all,
            "all_has_news": made.all.is_some() && has_older_news,
            "says": why.or(nothing),
            "is_loading": !is_here && self.is_loading(&things),
        })
    }

    fn all_subthreads(&self, on: &Listing, around: &Around) -> Value {
        let index = &around.board.index;
        let unsent = around.board.not_sent();
        let is_live = around.connected;
        let words = on.words.as_deref().unwrap_or("").trim();
        let listed = subthreads::all(index, on.thread, &unsent, words, now_ms());
        let groups: Vec<Value> = listed
            .groups
            .into_iter()
            .map(|group| {
                json!({
                    "name": group.name,
                    "count": group.rows.len(),
                    "rows": subthread_rows(&group.rows, is_live),
                })
            })
            .collect();
        json!({
            "heard": "subthreads",
            "thread": on.thread,
            "words": words,
            "search": listed.search,
            "groups": groups,
            "says": listed.says,
        })
    }

    fn panels(
        &self,
        on: &Listing,
        index: &Index,
        space_has_files_panel: bool,
    ) -> (Vec<Value>, bool) {
        let said = self.panels.now(&on.panels());
        let tabs = said.answer().map_or(&[][..], |panels| &panels.tabs);
        let is_heard = !matches!(said, Shows::NotYet { .. } | Shows::Before { .. });
        let is_shown = |id: &str| match said.answer().filter(|its| !its.is_away) {
            Some(_) => tabs.iter().any(|tab| tab.id == id),
            None => true,
        };
        let hidden_file_tool = space_has_files_panel
            .then(|| what_opens(index, FILE))
            .flatten();
        let there = places(index, Inside::Thread).filter(|its| {
            Some(its.extension.as_str()) != hidden_file_tool
                && is_shown(&its.extension)
                && is_in_thread(index, on.thread, &its.extension)
        });
        let rows = there.map(|its| {
            let tab = tabs.iter().find(|tab| tab.id == its.extension);
            let glance = tab.and_then(|tab| tab.glance.clone());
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
        let rows = rows.collect();
        (rows, is_heard)
    }

    fn everything(
        &self,
        on: &Listing,
        asked: &ThreadArtifacts,
        around: &Around,
        screens: Option<&[OnScreen]>,
        listed: &Listed,
    ) -> Value {
        let index = &around.board.index;
        let newest = self.things();
        let found = match self.all.now(asked) {
            Shows::NotYet { .. } if asked.words.is_empty() => self.things(),
            found => found,
        };
        let why_no_things = found.why_not().map(|why| sentence(&why));
        let icon = |by: &str| index.state.icon_of_screens(by);
        let page = known(&found).or_else(|| why_no_things.as_ref().map(|_| ThingPage::default()));
        let all = page.as_ref().zip(screens).map(|(page, screens)| {
            let live = screens.iter().map(|its| Row::live(its, icon));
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
        let why = why_no_things.or_else(|| around.why_no_screens.map(str::to_owned));
        let why = why.filter(|_| all.is_some());
        let is_loading = all.is_none() && self.is_loading(&found);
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
            "from": from(index, listed),
            "search": search,
            "rows": rows(&all, listed, around.can_reach_screens(listed)),
            "asks_from": all.len().saturating_sub(ASKS_BEFORE_THE_END),
            "at_least": more,
            "says": why.or_else(|| nothing.map(str::to_owned)),
            "is_loading": is_loading,
        })
    }
}

fn listed_subthreads(
    index: &Index,
    parent: ThreadId,
    unsent: &BTreeSet<ThreadId>,
    is_live: bool,
) -> Option<Value> {
    let section = subthreads::space_section(index, parent, unsent, now_ms())?;
    let shown: Vec<_> = section
        .groups
        .into_iter()
        .flat_map(|group| group.rows)
        .collect();
    (!shown.is_empty()).then(|| {
        json!({
            "rows": subthread_rows(&shown, is_live),
            "total": section.total,
            "all": section.all,
        })
    })
}

fn subthread_rows(all: &[subthreads::Row], is_live: bool) -> Vec<Value> {
    all.iter()
        .map(|row| {
            json!({
                "thread": row.thread,
                "title": row.title,
                "group": row.group.key(),
                "state": row.state,
                "working": row.state == meh_proto::thread::State::Working && is_live,
                "says": row.says,
                "asks": row.asks,
                "age": row.age,
                "pr": row.pr,
            })
        })
        .collect()
}

pub fn news_key(listed: &Listed, key: &Key) -> Key {
    let of_file = |its: &&ShownItem| Tab::thing(its).key == *key;
    let new = listed
        .whats_new
        .as_ref()
        .filter(|_| matches!(key, Key::File(_)));
    new.and_then(|new| new.things().iter().find(of_file)?.url.clone())
        .map_or_else(|| key.clone(), Key::Page)
}

fn from(index: &Index, listed: &Listed) -> String {
    shown_by(index.state.profiles.get(&listed.summary.profile))
}

fn rows(all: &[Row], listed: &Listed, can_reach_screens: bool) -> Vec<Value> {
    let rows = all.iter().map(|row| {
        let Row { tab, about, .. } = row;
        let opens = match &tab.key {
            Key::Screen { by, id } => json!({"screen": {"by": by, "id": id}}),
            Key::Page(url) => json!({"url": url}),
            Key::Block { seq, index } => {
                json!({"thing": ShownItemRef { seq: *seq, index: *index }})
            }
            Key::Artifact(id) => json!({"artifact": id}),
            Key::File(path) | Key::Picture(path) => json!({"file": path}),
            Key::Tool(_)
            | Key::Gallery(_)
            | Key::Things
            | Key::PullRequest(_)
            | Key::Space(_)
            | Key::Automation(_) => Value::Null,
        };
        let when = match &tab.key {
            Key::Screen { .. } if !can_reach_screens => "Offline".to_owned(),
            _ => row.when(age),
        };
        json!({
            "id": serde_json::to_string(&tab.key).unwrap_or_default(),
            "name": tab.name,
            "icon": tab.icon,
            "about": about,
            "when": when,
            "is_new": news_key(listed, &tab.key).new_in(listed, None).is_some(),
            "opens": opens,
        })
    });
    rows.collect()
}
