use crate::{files::name_of, frames};
use meh_link::api::OnScreen;
use meh_proto::{
    content::{Block, MODEL},
    event::{Event, EventKind},
};
use serde::{Deserialize, Serialize};

const AT_ONCE: usize = 5;
const UNTITLED: &str = "untitled";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Tool(String),
    Page(String),
    Block { seq: u64, index: usize },
    Picture(String),
    Screen { by: String, id: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub key: Key,
    pub name: String,
    pub icon: String,
    #[serde(default)]
    pub news: bool,
}

impl Tab {
    pub fn screen(its: &OnScreen) -> Self {
        Self {
            key: Key::Screen {
                by: its.by.clone(),
                id: its.id.clone(),
            },
            name: its.title.clone(),
            icon: its.icon.clone(),
            news: false,
        }
    }

    pub fn page(url: &str) -> Self {
        Self {
            key: Key::Page(url.to_owned()),
            name: address(url).to_owned(),
            icon: Kind::Page.icon().to_owned(),
            news: false,
        }
    }

    pub fn picture(path: &str) -> Self {
        Self {
            key: Key::Picture(path.to_owned()),
            name: name_of(path),
            icon: Kind::Picture.icon().to_owned(),
            news: false,
        }
    }

    pub fn block(seq: u64, index: usize, block: &Block) -> Self {
        Self {
            key: Key::Block { seq, index },
            name: frames::name(block),
            icon: Kind::of(block).icon().to_owned(),
            news: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Page,
    Drawing,
    Table,
    Chart,
    Text,
    Picture,
    File,
}

impl Kind {
    fn of(block: &Block) -> Self {
        let mime = match block {
            Block::ResourceLink { .. } => return Self::Page,
            Block::Image { .. } => return Self::Picture,
            Block::App { .. } => return Self::Drawing,
            Block::Structured { .. } => return Self::Table,
            Block::Text { .. } => return Self::Text,
            Block::Audio { .. } => return Self::File,
            Block::Resource { mime, .. } => mime.split(';').next().unwrap_or_default(),
        };
        match mime {
            "text/html" | MODEL => Self::Drawing,
            "text/csv" => Self::Table,
            "application/vnd.meh.chart+json" => Self::Chart,
            mime if mime.starts_with("image/") => Self::Picture,
            mime if mime.starts_with("text/") => Self::Text,
            _ => Self::File,
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Page => "globe",
            Self::Drawing | Self::Picture => "image",
            Self::Table => "table",
            Self::Chart => "chart-column",
            Self::Text => "file-text",
            Self::File => "file",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Page => "Page",
            Self::Drawing => "Drawing",
            Self::Picture => "Picture",
            Self::Table => "Table",
            Self::Chart => "Chart",
            Self::Text => "Text",
            Self::File => "File",
        }
    }

    fn gets_a_tab(self) -> bool {
        matches!(self, Self::Page | Self::Drawing)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub tab: Tab,
    pub kind: Kind,
    pub seq: u64,
    pub at_ms: u64,
    pub used: Option<Used>,
    titled: bool,
    earlier: Vec<Key>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub by: String,
    pub id: String,
    pub about: String,
}

impl Used {
    fn is_on(&self, its: &OnScreen) -> bool {
        (&self.by, &self.id) == (&its.by, &its.id)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Things {
    newest_last: Vec<Thing>,
    first: u64,
    read: u64,
}

impl Things {
    pub fn read(&mut self, events: &[Event]) {
        let first = events.first().map_or(self.first, |event| event.seq);
        if first < self.first {
            *self = Self::default();
        }
        self.first = first;
        let from = events.partition_point(|event| event.seq <= self.read);
        for event in &events[from..] {
            self.read = event.seq;
            match &event.kind {
                EventKind::Shown { content, .. } => {
                    for (index, block) in content.iter().enumerate() {
                        self.add(event, index, block);
                    }
                }
                EventKind::ScreenUsed {
                    by,
                    id,
                    title,
                    about,
                    content,
                } => {
                    if let Some(block) = content.first() {
                        let used = Used {
                            by: by.clone(),
                            id: id.clone(),
                            about: about.clone(),
                        };
                        self.add_used(event, block, title, used);
                    }
                }
                _ => {}
            }
        }
    }

    fn add(&mut self, event: &Event, index: usize, block: &Block) {
        let kind = Kind::of(block);
        let mut tab = Tab::block(event.seq, index, block);
        if let Block::ResourceLink { uri, name, .. } = block {
            tab = Tab::page(uri);
            if name != uri && !name.is_empty() {
                tab.name.clone_from(name);
            }
        }
        let titled = tab.name != UNTITLED;
        if !titled {
            tab.name = kind.word().to_owned();
        }
        let is_same = |thing: &Thing| {
            thing.tab.key == tab.key
                || (kind != Kind::Page
                    && (titled, kind, &tab.name) == (thing.titled, thing.kind, &thing.tab.name)
                    && titled)
        };
        let mut earlier = vec![];
        if let Some(at) = self.newest_last.iter().position(is_same) {
            let before = self.newest_last.remove(at);
            earlier = before.earlier;
            earlier.push(before.tab.key);
        }
        self.newest_last.push(Thing {
            tab,
            kind,
            seq: event.seq,
            at_ms: event.at_ms,
            used: None,
            titled,
            earlier,
        });
    }

    fn add_used(&mut self, event: &Event, block: &Block, title: &str, used: Used) {
        let mut tab = Tab::block(event.seq, 0, block);
        title.clone_into(&mut tab.name);
        self.newest_last.retain(|thing| {
            let is_same =
                |its: &Used| its.by == used.by && (its.id == used.id || thing.tab.name == title);
            !thing.used.as_ref().is_some_and(is_same)
        });
        self.newest_last.push(Thing {
            tab,
            kind: Kind::of(block),
            seq: event.seq,
            at_ms: event.at_ms,
            used: Some(used),
            titled: false,
            earlier: vec![],
        });
    }

    pub fn not_on(&self, screens: &[OnScreen]) -> impl Iterator<Item = &Thing> {
        self.newest_first().filter(move |thing| {
            let used = thing.used.as_ref();
            !used.is_some_and(|used| screens.iter().any(|its| used.is_on(its)))
        })
    }

    pub fn newest_first(&self) -> impl Iterator<Item = &Thing> {
        self.newest_last.iter().rev()
    }

    pub fn is_empty(&self) -> bool {
        self.newest_last.is_empty()
    }

    pub fn of(&self, key: &Key) -> Option<&Thing> {
        self.newest_last.iter().find(|thing| thing.tab.key == *key)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tabs {
    pub open: Vec<Tab>,
    pub at: Option<Key>,
    looked: u64,
    tried: u64,
    met: Vec<Key>,
}

impl Tabs {
    pub fn current(&self) -> Option<&Tab> {
        let at = self.at.as_ref()?;
        self.open.iter().find(|tab| tab.key == *at)
    }

    pub fn open(&mut self, tab: Tab) {
        self.at = Some(tab.key.clone());
        match self.open.iter_mut().find(|open| open.key == tab.key) {
            Some(open) => open.news = false,
            None => self.open.push(Tab { news: false, ..tab }),
        }
    }

    pub fn seen(&mut self) {
        let at = self.at.as_ref();
        for tab in self.open.iter_mut().filter(|tab| at == Some(&tab.key)) {
            tab.news = false;
        }
    }

    pub fn shut(&mut self, key: &Key) -> bool {
        let Some(at) = self.open.iter().position(|tab| tab.key == *key) else {
            return false;
        };
        self.open.remove(at);
        if self.at.as_ref() == Some(key) {
            let beside = self.open.get(at.saturating_sub(1));
            self.at = beside.map(|tab| tab.key.clone());
            self.seen();
        }
        true
    }

    pub fn went(&mut self, from: &Key, to: Tab) {
        if self.open.iter().any(|tab| tab.key == to.key) {
            self.shut(from);
            return self.open(to);
        }
        if let Some(tab) = self.open.iter_mut().find(|tab| tab.key == *from) {
            self.at = Some(to.key.clone());
            *tab = to;
        }
    }

    pub fn arrive(&mut self, things: &Things, is_seen: bool) -> Vec<Key> {
        let looked = self.looked;
        let mut new: Vec<_> = things
            .newest_first()
            .take_while(|thing| thing.seq > looked)
            .filter(|thing| thing.kind.gets_a_tab())
            .take(AT_ONCE)
            .collect();
        new.reverse();
        self.looked = things.newest_first().next().map_or(looked, |it| it.seq);
        let mut again = vec![];
        for thing in new {
            let is_it = |key: &Key| *key == thing.tab.key || thing.earlier.contains(key);
            let is_here = self.at.as_ref().is_some_and(is_it);
            let tab = Tab {
                news: !(is_here && is_seen),
                ..thing.tab.clone()
            };
            if is_here {
                self.at = Some(tab.key.clone());
            }
            match self.open.iter_mut().find(|open| is_it(&open.key)) {
                Some(open) => {
                    again.push(open.key.clone());
                    *open = tab;
                }
                None => self.open.push(tab),
            }
        }
        again
    }

    pub fn tries(&mut self, tab: Tab, since: u64) {
        if let Some(open) = self.open.iter_mut().find(|open| open.key == tab.key) {
            (open.name, open.icon) = (tab.name, tab.icon);
        } else if since > self.tried {
            self.open.push(Tab { news: true, ..tab });
        }
        self.tried = self.tried.max(since);
    }

    pub fn shows(&mut self, screens: &[OnScreen]) -> Vec<Key> {
        let screens: Vec<_> = screens.iter().map(Tab::screen).collect();
        for tab in &screens {
            if let Some(open) = self.open.iter_mut().find(|open| open.key == tab.key) {
                (open.name, open.icon) = (tab.name.clone(), tab.icon.clone());
            } else if !self.met.contains(&tab.key) {
                self.open.push(Tab {
                    news: true,
                    ..tab.clone()
                });
            }
        }
        self.met = screens.into_iter().map(|tab| tab.key).collect();
        let keys = self.open.iter().map(|tab| &tab.key);
        let closed =
            keys.filter(|key| matches!(key, Key::Screen { .. }) && !self.met.contains(key));
        closed.cloned().collect()
    }

    pub fn news(&self) -> Option<&Tab> {
        self.open.iter().rev().find(|tab| tab.news)
    }
}

pub fn address(url: &str) -> &str {
    let bare = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    bare.unwrap_or(url).trim_end_matches('/')
}

pub fn read_url(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let (port, path) = typed.split_once('/').unwrap_or((typed, ""));
    if port.parse::<u16>().is_ok() {
        return Some(format!("http://localhost:{port}/{path}"));
    }
    if typed.starts_with("http://") || typed.starts_with("https://") {
        return Some(typed.to_owned());
    }
    if typed.contains("://") || typed.starts_with("javascript:") || typed.starts_with("data:") {
        return None;
    }
    let local = ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|host| typed.starts_with(host));
    Some(format!(
        "{}://{typed}",
        if local { "http" } else { "https" }
    ))
}

pub fn local_port(url: &str) -> Option<u16> {
    let rest = url.strip_prefix("http://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) if !port.ends_with(']') => (name, port.parse().ok()?),
        _ => (host, 80),
    };
    ["localhost", "127.0.0.1", "0.0.0.0", "[::1]"]
        .contains(&name)
        .then_some(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::content::Data;

    #[test]
    fn a_port_or_a_bare_name_is_an_address_and_what_runs_in_a_page_is_not() {
        assert_eq!(read_url("5173").as_deref(), Some("http://localhost:5173/"));
        for typed in ["localhost:5173/a", "5173/a"] {
            assert_eq!(read_url(typed).as_deref(), Some("http://localhost:5173/a"));
        }
        assert_eq!(
            read_url("example.com").as_deref(),
            Some("https://example.com")
        );
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "meh://page/",
        ] {
            assert_eq!(read_url(bad), None, "{bad}");
        }
    }

    fn event(seq: u64, block: Block) -> Event {
        let by = "show".to_owned();
        let content = vec![block];
        Event {
            seq,
            at_ms: seq * 1000,
            kind: EventKind::Shown { content, by },
        }
    }

    fn drawing(seq: u64, title: &str) -> Event {
        shown(seq, title, "text/html")
    }

    fn shown(seq: u64, title: &str, mime: &str) -> Event {
        let uri = format!("meh://shown/{title}");
        let (mime, data) = (mime.to_owned(), Data::Text(String::new()));
        event(seq, Block::Resource { uri, mime, data })
    }

    fn page(seq: u64, url: &str, name: &str) -> Event {
        let (uri, name) = (url.to_owned(), name.to_owned());
        event(
            seq,
            Block::ResourceLink {
                uri,
                name,
                mime: None,
                bytes: None,
            },
        )
    }

    fn things(events: &[Event]) -> Things {
        let mut things = Things::default();
        things.read(events);
        things
    }

    fn names(tabs: &Tabs) -> Vec<&str> {
        tabs.open.iter().map(|tab| tab.name.as_str()).collect()
    }

    fn tool(id: &str) -> Tab {
        Tab {
            key: Key::Tool(id.into()),
            name: id.into(),
            icon: String::new(),
            news: false,
        }
    }

    const DOCS: &str = "http://localhost:5173/";

    #[test]
    fn an_extension_that_is_tried_gets_a_tab_once_and_keeps_its_name_up_to_date() {
        let mut tabs = Tabs::default();
        let called = |name: &str| Tab {
            name: name.into(),
            ..tool("own:coverage")
        };
        tabs.tries(called("Coverage"), 7);
        assert_eq!((tabs.at.as_ref(), names(&tabs)), (None, vec!["Coverage"]));
        assert_eq!(tabs.news().unwrap().name, "Coverage");
        tabs.tries(called("Test coverage"), 7);
        assert_eq!(names(&tabs), ["Test coverage"]);
        tabs.shut(&Key::Tool("own:coverage".into()));
        tabs.tries(called("Coverage"), 7);
        assert!(tabs.open.is_empty());
        tabs.tries(called("Coverage"), 9);
        assert_eq!(names(&tabs), ["Coverage"]);
    }

    #[test]
    fn each_thing_on_screen_has_a_tab_until_it_closes_and_one_you_shut_stays_shut() {
        let on = |id: &str, title: &str| OnScreen {
            by: "own:browser".into(),
            id: id.into(),
            title: title.into(),
            icon: "globe".into(),
            ..OnScreen::default()
        };
        let key = |id: &str| Tab::screen(&on(id, "")).key;
        let mut tabs = Tabs::default();
        tabs.open(tool("changes"));
        assert!(tabs.shows(&[on("a", "To-dos"), on("b", "Docs")]).is_empty());
        assert_eq!(names(&tabs), ["changes", "To-dos", "Docs"]);
        assert_eq!(tabs.at, Some(Key::Tool("changes".into())));
        assert_eq!(tabs.news().unwrap().name, "Docs");
        tabs.shut(&key("b"));
        assert!(
            tabs.shows(&[on("a", "2 to-dos"), on("b", "Docs")])
                .is_empty()
        );
        assert_eq!(names(&tabs), ["changes", "2 to-dos"]);
        assert_eq!(tabs.shows(&[on("b", "Docs")]), [key("a")]);
        assert!(tabs.shut(&key("a")));
        tabs.shows(&[]);
        tabs.shows(&[on("b", "Docs")]);
        assert_eq!(names(&tabs), ["changes", "Docs"]);
    }

    #[test]
    fn what_the_agent_shows_gets_a_tab_and_you_stay_where_you_are() {
        let mut tabs = Tabs::default();
        tabs.open(tool("changes"));
        let again = tabs.arrive(
            &things(&[page(3, DOCS, "Docs"), drawing(5, "Tray icon")]),
            true,
        );
        assert_eq!(names(&tabs), ["changes", "Docs", "Tray icon"]);
        assert_eq!(tabs.at, Some(Key::Tool("changes".into())));
        assert!(again.is_empty());
        assert_eq!(tabs.news().unwrap().name, "Tray icon");
        tabs.open(tabs.open[2].clone());
        assert_eq!(tabs.news().unwrap().name, "Docs");
    }

    fn used(seq: u64, id: &str, title: &str) -> Event {
        Event {
            seq,
            at_ms: seq * 1000,
            kind: EventKind::ScreenUsed {
                by: "browser".into(),
                id: id.into(),
                title: title.into(),
                about: "localhost:3000".into(),
                content: vec![Block::Image {
                    mime: "image/jpeg".into(),
                    data: Data::Base64(String::new()),
                    name: Some(title.into()),
                    size: None,
                }],
            },
        }
    }

    #[test]
    fn what_an_agent_used_stays_listed_once_its_closed_and_opens_its_last_picture() {
        let all = things(&[
            used(1, "a", "To-dos"),
            drawing(2, "Logo"),
            used(3, "b", "Docs"),
            used(4, "a", "2 to-dos"),
        ]);
        let on = |id: &str| OnScreen {
            by: "browser".into(),
            id: id.into(),
            ..OnScreen::default()
        };
        let listed = |screens: &[OnScreen]| -> Vec<String> {
            let all = all.not_on(screens);
            all.map(|it| it.tab.name.clone()).collect()
        };
        assert_eq!(listed(&[]), ["2 to-dos", "Docs", "Logo"]);
        assert_eq!(listed(&[on("a")]), ["Docs", "Logo"]);
        assert_eq!(listed(&[on("a"), on("b")]), ["Logo"]);
        let closed = all.not_on(&[]).next().unwrap();
        assert_eq!(closed.tab.key, Key::Block { seq: 4, index: 0 });
        assert_eq!(closed.used.as_ref().unwrap().about, "localhost:3000");
    }

    #[test]
    fn a_page_an_agent_opens_over_and_over_is_listed_once() {
        let mut events = vec![used(1, "a", "To-dos"), used(2, "b", "To-dos")];
        events.push(shown(3, "To-dos", "image/png"));
        let all = things(&events);
        let listed: Vec<_> = all.newest_first().map(|it| (it.seq, &it.used)).collect();
        assert_eq!(listed.len(), 2);
        assert!(listed[0].1.is_none() && listed[1].0 == 2);
        let mut tabs = Tabs::default();
        tabs.arrive(&all, true);
        assert!(tabs.open.is_empty(), "its card says so");
    }

    #[test]
    fn what_was_shown_in_older_turns_is_listed_before_the_rest() {
        let mut events = vec![drawing(5, "Logo"), page(6, DOCS, "Docs")];
        let mut all = things(&events);
        events.insert(0, drawing(2, "Tray icon"));
        all.read(&events);
        let listed: Vec<_> = all.newest_first().map(|it| it.tab.name.as_str()).collect();
        assert_eq!(listed, ["Docs", "Logo", "Tray icon"]);
    }

    #[test]
    fn tables_and_words_wait_on_the_overview() {
        let mut tabs = Tabs::default();
        let all = things(&[
            shown(1, "Costs", "text/csv"),
            shown(2, "Plan", "text/markdown"),
        ]);
        tabs.arrive(&all, true);
        assert!(tabs.open.is_empty());
        let listed: Vec<_> = all.newest_first().map(|it| it.tab.name.as_str()).collect();
        assert_eq!(listed, ["Plan", "Costs"]);
    }

    #[test]
    fn a_tab_you_shut_stays_shut_until_its_shown_again() {
        let mut tabs = Tabs::default();
        let mut events = vec![page(3, DOCS, "Docs")];
        tabs.arrive(&things(&events), true);
        tabs.shut(&Key::Page(DOCS.into()));
        tabs.arrive(&things(&events), true);
        assert!(tabs.open.is_empty());
        events.push(page(9, DOCS, "Docs"));
        tabs.arrive(&things(&events), true);
        assert_eq!(names(&tabs), ["Docs"]);
    }

    #[test]
    fn a_newer_drawing_takes_the_place_of_the_one_before() {
        let mut tabs = Tabs::default();
        let mut events = vec![drawing(2, "Tray icon"), drawing(3, "Logo")];
        tabs.arrive(&things(&events), true);
        tabs.open(tabs.open[0].clone());
        events.push(drawing(7, "Tray icon"));
        let again = tabs.arrive(&things(&events), true);
        assert_eq!(names(&tabs), ["Tray icon", "Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 7, index: 0 }));
        assert_eq!(again, [Key::Block { seq: 2, index: 0 }]);
        assert!(!tabs.open[0].news, "it's what you were looking at");
        events.push(drawing(9, "Tray icon"));
        tabs.arrive(&things(&events), false);
        assert!(tabs.open[0].news, "nobody was looking");
    }

    #[test]
    fn drawings_without_a_title_are_not_the_same_one() {
        let all = things(&[drawing(1, "untitled"), drawing(2, "untitled")]);
        let named: Vec<_> = all.newest_first().map(|it| it.tab.name.as_str()).collect();
        assert_eq!(named, ["Drawing", "Drawing"]);
    }

    #[test]
    fn a_thread_with_a_lot_to_show_opens_only_the_latest() {
        let events: Vec<_> = (1..=30)
            .map(|seq| drawing(seq, &format!("Drawing {seq}")))
            .collect();
        let mut tabs = Tabs::default();
        tabs.arrive(&things(&events), false);
        assert_eq!(names(&tabs).len(), AT_ONCE);
        assert_eq!(names(&tabs)[AT_ONCE - 1], "Drawing 30");
    }

    #[test]
    fn shutting_a_tab_goes_to_the_one_beside_it() {
        let mut tabs = Tabs::default();
        for id in ["changes", "files", "usage"] {
            tabs.open(tool(id));
        }
        tabs.shut(&Key::Tool("usage".into()));
        assert_eq!(tabs.current().unwrap().name, "files");
        tabs.shut(&Key::Tool("changes".into()));
        assert_eq!(tabs.current().unwrap().name, "files");
        tabs.shut(&Key::Tool("files".into()));
        assert_eq!((&tabs.at, tabs.open.len()), (&None, 0));
        tabs.arrive(&things(&[page(3, DOCS, "Docs")]), true);
        tabs.open(tool("files"));
        tabs.shut(&Key::Tool("files".into()));
        assert_eq!(tabs.current().unwrap().name, "Docs");
        assert!(tabs.news().is_none(), "you're looking at it now");
    }

    #[test]
    fn a_page_that_goes_somewhere_else_keeps_its_tab() {
        let mut tabs = Tabs::default();
        tabs.open(Tab::page(DOCS));
        tabs.open(tool("changes"));
        tabs.went(
            &Key::Page(DOCS.into()),
            Tab::page("http://localhost:5173/a/"),
        );
        assert_eq!(names(&tabs), ["localhost:5173/a", "changes"]);
        tabs.open(Tab::page(DOCS));
        tabs.went(
            &Key::Page(DOCS.into()),
            Tab::page("http://localhost:5173/a/"),
        );
        assert_eq!(names(&tabs), ["localhost:5173/a", "changes"]);
        assert_eq!(tabs.current().unwrap().name, "localhost:5173/a");
    }

    #[test]
    fn only_this_computers_own_pages_are_local() {
        assert_eq!(local_port("http://localhost:5173/a?b"), Some(5173));
        assert_eq!(local_port("http://[::1]:80"), Some(80));
        assert_eq!(local_port("http://127.0.0.1"), Some(80));
        assert_eq!(local_port("http://localhost.evil.dev/"), None);
        assert_eq!(local_port("https://example.com:443/"), None);
    }

    #[test]
    fn tabs_are_the_same_after_a_restart() {
        let mut tabs = Tabs::default();
        tabs.arrive(&things(&[page(3, DOCS, "Docs"), drawing(5, "Logo")]), true);
        tabs.open(tool("changes"));
        let json = serde_json::to_string(&tabs).unwrap();
        assert_eq!(serde_json::from_str::<Tabs>(&json).unwrap(), tabs);
    }
}
