use crate::{files::name_of, said::GalleryItem};
use meh_link::api::{
    InPanel, Listed, OnScreen, threads::NEWEST, views::BeingTried, whats_new::is_the_same_page,
};
use meh_proto::{
    cards::Kind as CardKind,
    content::Block,
    pr::{PULL_REQUEST_PANEL, PrId},
    thing::{At, Kind, Thing},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Tool(String),
    Page(String),
    Block { seq: u64, index: usize },
    Picture(String),
    File(String),
    Gallery(Vec<GalleryItem>),
    Screen { by: String, id: String },
    Things,
    PullRequest(PrId),
}

impl Key {
    pub fn tool(&self) -> Option<&str> {
        match self {
            Self::Tool(id) => Some(id),
            Self::PullRequest(_) => Some(PULL_REQUEST_PANEL),
            _ => None,
        }
    }

    pub fn new_in(&self, listed: &Listed, tried: Option<&BeingTried>) -> Option<InPanel> {
        let new = listed.whats_new.as_ref()?;
        let thing = |is_it: &dyn Fn(&Thing) -> bool| {
            let its = new.things().iter().rfind(|its| is_it(its))?;
            Some(InPanel::Thing(its.at))
        };
        match self {
            Self::Page(url) => {
                let is_there = |its: &String| is_the_same_page(its, url);
                thing(&|its| its.url.as_ref().is_some_and(is_there))
            }
            Self::Block { seq, index } => {
                let at = At {
                    seq: *seq,
                    index: *index,
                };
                thing(&|its| its.at == at)
            }
            Self::Screen { by, id } => {
                let mut all = new.screens().iter();
                let its = all.find(|its| (&its.by, &its.id) == (by, id))?;
                Some(InPanel::Screen(its.clone()))
            }
            Self::Tool(id) => {
                let since = tried.filter(|its| its.extension == *id)?.since;
                let its = InPanel::Trial { since };
                listed.new_trial().filter(|new| *new == its)
            }
            Self::Picture(_)
            | Self::File(_)
            | Self::Gallery(_)
            | Self::Things
            | Self::PullRequest(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub key: Key,
    pub name: String,
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shows: Option<Kind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

impl Tab {
    pub fn new(key: Key, name: impl Into<String>, icon: impl Into<String>) -> Self {
        Self {
            key,
            name: name.into(),
            icon: icon.into(),
            shows: None,
            mime: None,
        }
    }

    pub fn screen(its: &OnScreen) -> Self {
        let key = Key::Screen {
            by: its.by.clone(),
            id: its.id.clone(),
        };
        Self::new(key, &its.title, &its.icon)
    }

    pub fn pull_request(id: PrId, title: &str) -> Self {
        let name = format!("#{} {title}", id.number());
        Self::new(Key::PullRequest(id), name, "git-pull-request")
    }

    pub fn page(url: &str) -> Self {
        Self::new(Key::Page(url.to_owned()), address(url), icon_of(Kind::Page))
    }

    pub fn file(path: &str, kind: CardKind, mime: Option<String>) -> Self {
        let key = Key::File(path.to_owned());
        Self {
            mime,
            ..Self::new(key, name_of(path), icon_of(kind.thing()))
        }
    }

    pub fn gallery(items: Vec<GalleryItem>) -> Self {
        let name = format!("{} images", items.len());
        Self::new(Key::Gallery(items), name, icon_of(Kind::Picture))
    }

    pub fn block(seq: u64, index: usize, block: &Block) -> Self {
        let its = Thing {
            url: None,
            ..Thing::shown(At { seq, index }, 0, block)
        };
        Self::thing(&its)
    }

    pub fn thing(its: &Thing) -> Self {
        let At { seq, index } = its.at;
        let (key, unnamed) = match &its.url {
            Some(url) => (Key::Page(url.clone()), address(url)),
            None => (Key::Block { seq, index }, its.kind.word()),
        };
        let name = its.title.as_deref().unwrap_or(unnamed);
        let is_the_same_by_its_title = its.url.is_none() && its.used.is_none();
        let shows = its.title.as_ref().filter(|_| is_the_same_by_its_title);
        Self {
            shows: shows.map(|_| its.kind),
            ..Self::new(key, name, icon_of(its.kind))
        }
    }

    fn is_an_earlier(&self, tab: &Self) -> bool {
        let is_block = matches!(self.key, Key::Block { .. });
        self.key == tab.key
            || is_block
                && self.shows.is_some()
                && (self.shows, &self.name) == (tab.shows, &tab.name)
    }
}

pub fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Page => "globe",
        Kind::Drawing | Kind::Picture => "image",
        Kind::Table => "table",
        Kind::Chart => "chart-column",
        Kind::Text => "file-text",
        Kind::File => "file",
    }
}

pub fn not_on<'a>(things: &'a [Thing], screens: &[OnScreen]) -> impl Iterator<Item = &'a Thing> {
    things.iter().filter(move |thing| {
        let used = thing.used.as_ref();
        !used.is_some_and(|used| {
            let is_it = |its: &OnScreen| (&used.by, &used.id) == (&its.by, &its.id);
            screens.iter().any(is_it)
        })
    })
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tabs {
    pub open: Vec<Tab>,
    pub at: Option<Key>,
    looked: u64,
    tried: u64,
    met: Vec<Key>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pull_requests: Vec<KeptPullRequest>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    kept_tabs: Vec<KeptTab>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptPullRequest {
    id: PrId,
    name: String,
    place: usize,
    is_here: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptTab {
    tab: Tab,
    place: usize,
    is_here: bool,
}

impl Tabs {
    pub fn current(&self) -> Option<&Tab> {
        let at = self.at.as_ref()?;
        self.open.iter().find(|tab| tab.key == *at)
    }

    pub fn open(&mut self, tab: Tab) {
        self.at = Some(tab.key.clone());
        if !self.open.iter().any(|open| open.key == tab.key) {
            self.open.push(tab);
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

    pub fn arrive(&mut self, newest_first: &[Thing]) -> Vec<Key> {
        let looked = self.looked;
        let mut new: Vec<_> = newest_first
            .iter()
            .take_while(|thing| thing.at.seq > looked)
            .filter(|thing| thing.is_opened_for_you())
            .take(NEWEST)
            .map(Tab::thing)
            .collect();
        new.reverse();
        self.looked = newest_first
            .first()
            .map_or(looked, |it| it.at.seq.max(looked));
        let mut again = vec![];
        for tab in new {
            let is_here = self.current().is_some_and(|at| at.is_an_earlier(&tab));
            if is_here {
                self.at = Some(tab.key.clone());
            }
            match self.open.iter_mut().find(|open| open.is_an_earlier(&tab)) {
                Some(open) => {
                    again.push(open.key.clone());
                    *open = tab;
                }
                None => self.open.push(tab),
            }
        }
        again
    }

    pub fn kept(&self) -> Self {
        let mut kept = self.clone();
        kept.open.retain(|tab| tab.key != Key::Things);
        kept.at.take_if(|at| *at == Key::Things);
        let own = kept.open.iter().enumerate().filter_map(|(place, tab)| {
            let Key::PullRequest(id) = &tab.key else {
                return None;
            };
            Some(KeptPullRequest {
                id: id.clone(),
                name: tab.name.clone(),
                place,
                is_here: kept.at.as_ref() == Some(&tab.key),
            })
        });
        kept.pull_requests = own.collect();
        let extra = kept
            .open
            .iter()
            .enumerate()
            .filter(|(_, tab)| matches!(tab.key, Key::File(_) | Key::Gallery(_)))
            .map(|(place, tab)| KeptTab {
                tab: tab.clone(),
                place,
                is_here: kept.at.as_ref() == Some(&tab.key),
            });
        kept.kept_tabs = extra.collect();
        let is_own =
            |key: &Key| matches!(key, Key::PullRequest(_) | Key::File(_) | Key::Gallery(_));
        kept.open.retain(|tab| !is_own(&tab.key));
        kept.at.take_if(|at| is_own(at));
        kept
    }

    pub fn restored(mut self) -> Self {
        for tab in &mut self.open {
            if let Key::Picture(path) = &tab.key {
                tab.key = Key::File(path.clone());
            }
        }
        if let Some(Key::Picture(path)) = &self.at {
            self.at = Some(Key::File(path.clone()));
        }
        let mut extras: Vec<(usize, Tab, bool)> = std::mem::take(&mut self.pull_requests)
            .into_iter()
            .map(|its| {
                let mut tab = Tab::pull_request(its.id, "");
                tab.name = its.name;
                (its.place, tab, its.is_here)
            })
            .chain(
                std::mem::take(&mut self.kept_tabs)
                    .into_iter()
                    .map(|its| (its.place, its.tab, its.is_here)),
            )
            .collect();
        extras.sort_by_key(|(place, _, _)| *place);
        for (place, tab, is_here) in extras {
            if is_here {
                self.at = Some(tab.key.clone());
            }
            self.open.insert(place.min(self.open.len()), tab);
        }
        self
    }

    pub fn tries(&mut self, tab: Tab, since: u64) {
        if let Some(open) = self.open.iter_mut().find(|open| open.key == tab.key) {
            (open.name, open.icon) = (tab.name, tab.icon);
        } else if since > self.tried {
            self.open.push(tab);
        }
        self.tried = self.tried.max(since);
    }

    pub fn shows(&mut self, screens: &[OnScreen]) -> Vec<Key> {
        let screens: Vec<_> = screens.iter().map(Tab::screen).collect();
        for tab in &screens {
            if let Some(open) = self.open.iter_mut().find(|open| open.key == tab.key) {
                (open.name, open.icon) = (tab.name.clone(), tab.icon.clone());
            } else if !self.met.contains(&tab.key) {
                self.open.push(tab.clone());
            }
        }
        self.met = screens.into_iter().map(|tab| tab.key).collect();
        let keys = self.open.iter().map(|tab| &tab.key);
        let closed =
            keys.filter(|key| matches!(key, Key::Screen { .. }) && !self.met.contains(key));
        closed.cloned().collect()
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
    use crate::{sidebar::tests::Bench, things::in_events};
    use meh_link::api::{ScreenRef, There};
    use meh_proto::content::Looks;
    use meh_proto::{
        content::Data,
        event::{Event, EventKind},
    };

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

    #[test]
    fn a_pull_request_in_its_own_tab_is_kept_where_an_older_app_can_read_the_rest() {
        let pr = |number| Tab::pull_request(PrId::new("acme/api", number).unwrap(), "Retry");
        let mut tabs = Tabs::default();
        for tab in [pr(482), Tab::page("http://localhost/"), pr(480)] {
            tabs.open(tab);
        }
        tabs.at = Some(pr(482).key);
        let kept = tabs.kept();
        assert_eq!(kept.open, [Tab::page("http://localhost/")]);
        assert_eq!(kept.at, None);
        let json = serde_json::to_string(&kept).unwrap();
        let again: Tabs = serde_json::from_str(&json).unwrap();
        assert_eq!(again, kept);
        assert_eq!(again.restored(), tabs);
    }

    fn event(seq: u64, block: Block) -> Event {
        let by = "show".to_owned();
        let content = vec![block];
        Event {
            seq,
            at_ms: seq * 1000,
            kind: EventKind::Shown {
                content,
                by,
                title: None,
            },
        }
    }

    fn drawing(seq: u64, title: &str) -> Event {
        shown(seq, title, "text/html")
    }

    fn shown(seq: u64, title: &str, mime: &str) -> Event {
        let uri = format!("meh://shown/{title}");
        let (mime, data) = (mime.to_owned(), Data::Text(String::new()));
        event(
            seq,
            Block::Resource {
                uri,
                mime,
                data,
                looks: Looks::default(),
                card: None,
            },
        )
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

    fn things(events: &[Event]) -> Vec<Thing> {
        in_events(events)
    }

    fn listed(things: &[Thing]) -> Vec<String> {
        things.iter().map(|it| Tab::thing(it).name).collect()
    }

    fn names(tabs: &Tabs) -> Vec<&str> {
        tabs.open.iter().map(|tab| tab.name.as_str()).collect()
    }

    fn tool(id: &str) -> Tab {
        Tab::new(Key::Tool(id.into()), id, "")
    }

    const DOCS: &str = "http://localhost:5173/";

    impl Bench {
        fn listed(mut self, newest: &[Thing], screens: &[ScreenRef]) -> Listed {
            let thread = self.thread("a", |_| {});
            let there = There {
                newest: newest.to_vec(),
                screens: screens.to_vec(),
                ..There::default()
            };
            self.index
                .threads
                .remove(&thread)
                .unwrap()
                .with(there, false)
        }
    }

    #[test]
    fn an_extension_that_is_tried_gets_a_tab_once_and_keeps_its_name_up_to_date() {
        let mut tabs = Tabs::default();
        let called = |name: &str| Tab {
            name: name.into(),
            ..tool("own:coverage")
        };
        tabs.tries(called("Coverage"), 7);
        assert_eq!((tabs.at.as_ref(), names(&tabs)), (None, vec!["Coverage"]));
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
    fn a_dot_is_there_for_what_the_gateway_says_is_new() {
        let on = OnScreen {
            by: "browser".into(),
            id: "a".into(),
            ..OnScreen::default()
        };
        let all = things(&[page(2, DOCS, "Docs"), page(3, DOCS, "Docs again")]);
        let mut listed = Bench::new().listed(&all, &[on.which()]);
        let thing = |seq| InPanel::Thing(At { seq, index: 0 });
        let same = Key::Page("HTTP://localhost:5173".into());
        assert_eq!(same.new_in(&listed, None), Some(thing(3)), "the same page");
        let screen = Tab::screen(&on).key;
        assert_eq!(
            screen.new_in(&listed, None),
            Some(InPanel::Screen(on.which()))
        );
        let kind = EventKind::Trying {
            folder: Some("coverage".into()),
            agreed: None,
        };
        listed.happens(vec![kind], 1);
        let its = Key::Tool("own:coverage".into());
        let tried = |extension: &str, since: u64| -> BeingTried {
            let tried = serde_json::json!({"extension": extension, "since": since});
            serde_json::from_value(tried).unwrap()
        };
        let since = listed.summary.trying.as_ref().unwrap().since;
        let on_screen = tried("own:coverage", since);
        let is_new = |tried: Option<&BeingTried>| its.new_in(&listed, tried).is_some();
        assert!(is_new(Some(&on_screen)));
        assert!(!is_new(None) && !is_new(Some(&tried("own:other", since))));
        let older = tried("own:coverage", since - 1);
        assert!(!is_new(Some(&older)), "the panel still has the one before");

        listed.whats_new = None;
        for key in [same, screen, its] {
            let its = key.new_in(&listed, Some(&on_screen));
            assert_eq!(its, None, "an older gateway says nothing");
        }
    }

    #[test]
    fn what_the_agent_shows_gets_a_tab_and_you_stay_where_you_are() {
        let mut tabs = Tabs::default();
        tabs.open(tool("changes"));
        let all = things(&[page(3, DOCS, "Docs"), drawing(5, "Tray icon")]);
        let again = tabs.arrive(&all);
        assert_eq!(names(&tabs), ["changes", "Docs", "Tray icon"]);
        assert_eq!(tabs.at, Some(Key::Tool("changes".into())));
        assert!(again.is_empty());
        let mut listed = Bench::new().listed(&all, &[]);
        let is_new = |tabs: &Tabs, listed: &Listed| -> Vec<bool> {
            let all = tabs.open.iter();
            all.map(|tab| tab.key.new_in(listed, None).is_some())
                .collect()
        };
        assert_eq!(is_new(&tabs, &listed), [false, true, true]);
        listed.sees(&tabs.open[2].key.new_in(&listed, None).unwrap());
        assert_eq!(is_new(&tabs, &listed), [false, true, false]);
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
                    looks: Looks::default(),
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
            not_on(&all, screens)
                .map(|it| Tab::thing(it).name)
                .collect()
        };
        assert_eq!(listed(&[]), ["2 to-dos", "Docs", "Logo"]);
        assert_eq!(listed(&[on("a")]), ["Docs", "Logo"]);
        assert_eq!(listed(&[on("a"), on("b")]), ["Logo"]);
        let closed = &all[0];
        assert_eq!(Tab::thing(closed).key, Key::Block { seq: 4, index: 0 });
        assert_eq!(closed.used.as_ref().unwrap().about, "localhost:3000");
    }

    #[test]
    fn a_page_an_agent_opens_over_and_over_is_listed_once() {
        let mut events = vec![used(1, "a", "To-dos"), used(2, "b", "To-dos")];
        events.push(shown(3, "To-dos", "image/png"));
        let all = things(&events);
        assert_eq!(all.len(), 2);
        assert!(all[0].used.is_none() && all[1].at.seq == 2);
        let mut tabs = Tabs::default();
        tabs.arrive(&all);
        assert!(tabs.open.is_empty(), "its card says so");
    }

    #[test]
    fn an_answer_from_before_opens_nothing_again() {
        let mut tabs = Tabs::default();
        let events = [page(3, DOCS, "Docs"), drawing(5, "Logo")];
        tabs.arrive(&things(&events));
        tabs.shut(&Key::Block { seq: 5, index: 0 });
        tabs.arrive(&things(&events[..1]));
        tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Docs"]);
    }

    #[test]
    fn a_picture_with_a_drawings_name_keeps_its_tab() {
        let mut tabs = Tabs::default();
        let mut events = vec![shown(2, "Logo", "image/png")];
        tabs.open(Tab::thing(&things(&events)[0]));
        events.push(drawing(4, "Logo"));
        tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Logo", "Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 2, index: 0 }));
    }

    #[test]
    fn a_drawing_opened_from_its_card_is_redrawn_in_its_tab() {
        let mut tabs = Tabs::default();
        let mut events = vec![drawing(2, "Logo")];
        let EventKind::Shown { content, .. } = &events[0].kind else {
            unreachable!()
        };
        tabs.open(Tab::block(2, 0, &content[0]));
        events.push(drawing(4, "Logo"));
        tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 4, index: 0 }));
    }

    #[test]
    fn the_whole_list_isnt_open_after_a_restart() {
        let mut tabs = Tabs::default();
        tabs.open(tool("changes"));
        tabs.open(Tab::new(Key::Things, "From Claude", "list"));
        let kept = tabs.kept();
        assert_eq!((names(&kept), &kept.at), (vec!["changes"], &None));
    }

    #[test]
    fn tables_and_words_wait_on_the_overview() {
        let mut tabs = Tabs::default();
        let all = things(&[
            shown(1, "Costs", "text/csv"),
            shown(2, "Plan", "text/markdown"),
        ]);
        tabs.arrive(&all);
        assert!(tabs.open.is_empty());
        assert_eq!(listed(&all), ["Plan", "Costs"]);
    }

    #[test]
    fn a_tab_you_shut_stays_shut_until_its_shown_again() {
        let mut tabs = Tabs::default();
        let mut events = vec![page(3, DOCS, "Docs")];
        tabs.arrive(&things(&events));
        tabs.shut(&Key::Page(DOCS.into()));
        tabs.arrive(&things(&events));
        assert!(tabs.open.is_empty());
        events.push(page(9, DOCS, "Docs"));
        tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Docs"]);
    }

    #[test]
    fn a_newer_drawing_takes_the_place_of_the_one_before() {
        let mut tabs = Tabs::default();
        let mut events = vec![drawing(2, "Tray icon"), drawing(3, "Logo")];
        tabs.arrive(&things(&events));
        tabs.open(tabs.open[0].clone());
        events.push(drawing(7, "Tray icon"));
        let again = tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Tray icon", "Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 7, index: 0 }));
        assert_eq!(again, [Key::Block { seq: 2, index: 0 }]);
        events.push(drawing(9, "Tray icon"));
        tabs.arrive(&things(&events));
        assert_eq!(tabs.open[0].key, Key::Block { seq: 9, index: 0 });
    }

    #[test]
    fn drawings_without_a_title_are_not_the_same_one() {
        let all = things(&[drawing(1, "untitled"), drawing(2, "untitled")]);
        assert_eq!(listed(&all), ["Drawing", "Drawing"]);
    }

    #[test]
    fn a_thread_with_a_lot_to_show_opens_only_the_latest() {
        let events: Vec<_> = (1..=30)
            .map(|seq| drawing(seq, &format!("Drawing {seq}")))
            .collect();
        let mut tabs = Tabs::default();
        tabs.arrive(&things(&events));
        assert_eq!(names(&tabs).len(), NEWEST);
        assert_eq!(names(&tabs)[NEWEST - 1], "Drawing 30");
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
        tabs.arrive(&things(&[page(3, DOCS, "Docs")]));
        tabs.open(tool("files"));
        tabs.shut(&Key::Tool("files".into()));
        assert_eq!(tabs.current().unwrap().name, "Docs");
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
        tabs.arrive(&things(&[page(3, DOCS, "Docs"), drawing(5, "Logo")]));
        tabs.open(tool("changes"));
        let json = serde_json::to_string(&tabs).unwrap();
        assert_eq!(serde_json::from_str::<Tabs>(&json).unwrap(), tabs);
    }

    #[test]
    fn file_and_gallery_tabs_round_trip_and_preserve_legacy_picture_keys_until_restored() {
        let items = vec![
            GalleryItem::File {
                path: "/tmp/a.jpg".into(),
                mime: Some("image/jpeg".into()),
                bytes: Some(100),
            },
            GalleryItem::File {
                path: "/tmp/b.jpg".into(),
                mime: Some("image/jpeg".into()),
                bytes: Some(200),
            },
        ];
        let mut tabs = Tabs::default();
        tabs.open(Tab::file(
            "/tmp/model.bin",
            CardKind::Model,
            Some("model/gltf-binary".into()),
        ));
        tabs.open(Tab::page(DOCS));
        tabs.open(Tab::gallery(items.clone()));
        let kept = tabs.kept();
        assert_eq!(kept.open, [Tab::page(DOCS)]);
        assert_eq!(kept.at, None);
        let json = serde_json::to_string(&kept).unwrap();
        let again: Tabs = serde_json::from_str(&json).unwrap();
        let restored = again.restored();
        assert_eq!(restored, tabs);
        assert_eq!(restored.open[0].mime.as_deref(), Some("model/gltf-binary"));

        let legacy = serde_json::json!({
            "open": [{"key": {"picture": "/tmp/shot.png"}, "name": "shot.png", "icon": "image"}],
            "at": {"picture": "/tmp/shot.png"}
        });
        let loaded: Tabs = serde_json::from_value(legacy).unwrap();
        let resaved = serde_json::to_string(&loaded).unwrap();
        assert!(resaved.contains(r#""picture":"/tmp/shot.png""#));
        assert!(!resaved.contains(r#""file""#));
        let migrated = loaded.restored();
        assert_eq!(migrated.at, Some(Key::File("/tmp/shot.png".into())));
        assert_eq!(migrated.open[0].key, Key::File("/tmp/shot.png".into()));
        let kept_migrated = migrated.kept();
        assert!(kept_migrated.open.is_empty());
        assert_eq!(kept_migrated.at, None);
        assert_eq!(kept_migrated.restored(), migrated);
    }
}
