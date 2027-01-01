use crate::{cards::MOST_OPEN, files::name_of, overview::Row, webview_inbound::GalleryItem};
use meh_link::api::{
    Index, Listed, OnScreen, PanelItem, ancestors, automations::AutomationSummary,
    panel_unseen::is_the_same_page, views::BeingTried,
};
use meh_proto::{
    artifact::ArtifactSummary,
    cards::Kind as CardKind,
    content::Block,
    id::{ArtifactId, AutomationId, ThreadId},
    pr::{PULL_REQUEST_PANEL, PrId},
    shown_item::{Kind, ShownItem, ShownItemRef},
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
    Space(SpacePanel),
    Artifact(ArtifactId),
    Automation(AutomationId),
    Overview,
    Subthread(ThreadId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpacePanel {
    Brief,
    Memory,
    Files,
    Settings,
}

impl SpacePanel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Brief => "Brief",
            Self::Memory => "Memory",
            Self::Files => "Files",
            Self::Settings => "Settings",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Brief => "file-text",
            Self::Memory => "brain",
            Self::Files => "folder",
            Self::Settings => "settings-2",
        }
    }
}

impl Key {
    pub fn tool(&self) -> Option<&str> {
        match self {
            Self::Tool(id) => Some(id),
            Self::PullRequest(_) => Some(PULL_REQUEST_PANEL),
            _ => None,
        }
    }

    pub fn subthread(&self) -> Option<ThreadId> {
        match self {
            Self::Subthread(thread) => Some(*thread),
            _ => None,
        }
    }

    pub fn new_in(&self, listed: &Listed, tried: Option<&BeingTried>) -> Option<PanelItem> {
        let new = listed.whats_new.as_ref()?;
        let thing = |is_it: &dyn Fn(&ShownItem) -> bool| {
            let its = new.things().iter().rfind(|its| is_it(its))?;
            Some(PanelItem::Thing(its.at))
        };
        match self {
            Self::Page(url) => {
                let is_there = |its: &String| is_the_same_page(its, url);
                thing(&|its| its.url.as_ref().is_some_and(is_there))
            }
            Self::Block { seq, index } => {
                let at = ShownItemRef {
                    seq: *seq,
                    index: *index,
                };
                thing(&|its| its.at == at)
            }
            Self::Screen { by, id } => {
                let mut all = new.screens().iter();
                let its = all.find(|its| (&its.by, &its.id) == (by, id))?;
                Some(PanelItem::Screen(its.clone()))
            }
            Self::Tool(id) => {
                let since = tried.filter(|its| its.extension == *id)?.since;
                let its = PanelItem::Trial { since };
                listed.new_trial().filter(|new| *new == its)
            }
            Self::Picture(_)
            | Self::File(_)
            | Self::Gallery(_)
            | Self::Things
            | Self::PullRequest(_)
            | Self::Space(_)
            | Self::Artifact(_)
            | Self::Automation(_)
            | Self::Overview
            | Self::Subthread(_) => None,
        }
    }
}

fn normalize_file_path(raw: &str) -> String {
    let mut path = raw.trim();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    let mut out = String::with_capacity(path.len());
    let mut prev_slash = false;
    for ch in path.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

fn file_url_path(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("file://localhost")
        .or_else(|| url.strip_prefix("file://"))?;
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    if path.is_empty() {
        return None;
    }
    Some(normalize_file_path(path))
}

pub fn is_same_key(one: &Key, other: &Key) -> bool {
    match (one, other) {
        (Key::Page(a), Key::Page(b)) => is_the_same_page(a, b),
        (Key::File(a) | Key::Picture(a), Key::File(b) | Key::Picture(b)) => {
            normalize_file_path(a) == normalize_file_path(b)
        }
        (Key::Page(u), Key::File(p) | Key::Picture(p))
        | (Key::File(p) | Key::Picture(p), Key::Page(u)) => {
            file_url_path(u).is_some_and(|path| path == normalize_file_path(p))
        }
        _ => one == other,
    }
}

pub fn news(
    listed: &Listed,
    screens: &[OnScreen],
    tried: Option<&BeingTried>,
    icon_of: impl Fn(&str) -> String,
) -> Vec<Tab> {
    let Some(new) = listed.whats_new.as_ref() else {
        return vec![];
    };
    let mut tabs: Vec<Tab> = vec![];
    let mut push = |tab: Tab| {
        tabs.retain(|had| !is_same_key(&had.key, &tab.key));
        tabs.push(tab);
    };
    for thing in not_on(new.things(), screens) {
        push(Row::thing(thing, &icon_of).tab);
    }
    for its in new.screens() {
        let on = screens
            .iter()
            .find(|screen| (&screen.by, &screen.id) == (&its.by, &its.id));
        if let Some(on) = on {
            push(Row::live(on, &icon_of).tab);
        }
    }
    if let Some(PanelItem::Trial { since }) = listed.new_trial()
        && let Some(tried) = tried.filter(|tried| tried.since == since)
        && let Some(its) = &tried.tab
    {
        let key = Key::Tool(tried.extension.clone());
        push(Tab::new(key, &its.name, &its.icon));
    }
    tabs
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

    pub fn space(panel: SpacePanel) -> Self {
        Self::new(Key::Space(panel), panel.name(), panel.icon())
    }

    pub fn overview() -> Self {
        Self::new(Key::Overview, "Overview", "layout-grid")
    }

    pub fn subthread(thread: ThreadId, title: &str) -> Self {
        Self::new(Key::Subthread(thread), title, "messages-square")
    }

    pub fn artifact(summary: &ArtifactSummary) -> Self {
        let icon = summary.icon.as_deref().unwrap_or("layout-grid");
        Self::new(Key::Artifact(summary.id), &summary.name, icon)
    }

    pub fn automation(summary: &AutomationSummary) -> Self {
        Self::new(
            Key::Automation(summary.id),
            &summary.name,
            crate::icons::AUTOMATIONS,
        )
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
        let its = ShownItem {
            url: None,
            ..ShownItem::shown(ShownItemRef { seq, index }, 0, block)
        };
        Self::thing(&its)
    }

    pub fn thing(its: &ShownItem) -> Self {
        let ShownItemRef { seq, index } = its.at;
        let (key, unnamed) = match &its.url {
            Some(url) => match file_url_path(url) {
                Some(path) => (Key::File(path.clone()), name_of(&path)),
                None => (Key::Page(url.clone()), address(url).to_owned()),
            },
            None => (Key::Block { seq, index }, its.kind.word().to_owned()),
        };
        let name = its.title.as_deref().unwrap_or(&unnamed);
        let is_the_same_by_its_title = its.url.is_none() && its.used.is_none();
        let shows = its.title.as_ref().filter(|_| is_the_same_by_its_title);
        Self {
            shows: shows.map(|_| its.kind),
            ..Self::new(key, name, icon_of(its.kind))
        }
    }

    fn is_an_earlier(&self, tab: &Self) -> bool {
        let is_block = matches!(self.key, Key::Block { .. });
        is_same_key(&self.key, &tab.key)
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
        Kind::Chart => crate::icons::CHART,
        Kind::Text => "file-text",
        Kind::File => "file",
    }
}

pub fn not_on<'a>(
    things: &'a [ShownItem],
    screens: &[OnScreen],
) -> impl Iterator<Item = &'a ShownItem> {
    things.iter().filter(move |thing| {
        let used = thing.used.as_ref();
        !used.is_some_and(|used| {
            let is_it = |its: &OnScreen| (&used.by, &used.id) == (&its.by, &its.id);
            screens.iter().any(is_it)
        })
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSubthread {
    pub thread: ThreadId,
    #[serde(default)]
    pub place: usize,
}

pub fn root_of(index: &Index, thread: ThreadId) -> ThreadId {
    if index
        .threads
        .get(&thread)
        .is_some_and(crate::automations::is_unpromoted_run)
    {
        return thread;
    }
    let parent = |id| index.threads.get(&id)?.summary.parent;
    std::iter::once(thread)
        .chain(ancestors(thread, parent))
        .filter(|id| {
            index
                .threads
                .get(id)
                .is_some_and(|it| crate::spaces::is_shown(index, it.target))
        })
        .last()
        .unwrap_or(thread)
}

pub fn is_passive_preview(key: &Key) -> bool {
    matches!(
        key,
        Key::File(_)
            | Key::Picture(_)
            | Key::Gallery(_)
            | Key::Block { .. }
            | Key::Page(_)
            | Key::Things
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    Main,
    #[default]
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitOpen {
    Preview,
    Pinned,
}

pub fn thread_row_entries(
    root: ThreadId,
    root_tabs: &Tabs,
    valid_subthread: impl Fn(ThreadId) -> bool,
) -> Vec<ThreadId> {
    let mut entries = vec![root];
    for sub in &root_tabs.subthreads {
        if sub.thread != root && valid_subthread(sub.thread) && !entries.contains(&sub.thread) {
            entries.push(sub.thread);
        }
    }
    entries
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tabs {
    pub open: Vec<Tab>,
    pub at: Option<Key>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub main: Vec<Tab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split: Vec<Tab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_at: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Key>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    split_zoomed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    split_hidden: bool,
    #[serde(skip)]
    steps_expanded: bool,
    #[serde(skip)]
    overview_is_default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subthreads: Vec<OpenSubthread>,
    #[serde(skip_serializing_if = "Option::is_none")]
    main_at: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_subthread: Option<ThreadId>,
    looked: u64,
    tried: u64,
    met: Vec<Key>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pull_requests: Vec<KeptPullRequest>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    kept_tabs: Vec<KeptTab>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    space_tabs: Vec<KeptSpaceTab>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    artifact_tabs: Vec<KeptArtifactTab>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    automation_tabs: Vec<KeptAutomationTab>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview_tab: Option<KeptOverview>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    subthread_tabs: Vec<KeptSubthreadTab>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabLayout {
    pub visible: Vec<usize>,
    pub overflow: Vec<usize>,
}

pub fn layout_tabs(
    available: f32,
    thread_width: f32,
    tab_widths: &[f32],
    active: Option<usize>,
    gap: f32,
    more_width: f32,
    drag_reserve: f32,
) -> TabLayout {
    let budget = (available - drag_reserve).max(0.0);
    let all_width = thread_width + tab_widths.iter().map(|w| gap + *w).sum::<f32>();
    if all_width <= budget || tab_widths.is_empty() {
        return TabLayout {
            visible: (0..tab_widths.len()).collect(),
            overflow: vec![],
        };
    }
    let active = active.filter(|idx| *idx < tab_widths.len());
    let mut used = thread_width + gap + more_width;
    let mut visible = vec![];
    if let Some(idx) = active {
        used += gap + tab_widths[idx];
        visible.push(idx);
    }
    let mut overflow = vec![];
    for (idx, &width) in tab_widths.iter().enumerate() {
        if active == Some(idx) {
            continue;
        }
        if used + gap + width <= budget {
            used += gap + width;
            visible.push(idx);
        } else {
            overflow.push(idx);
        }
    }
    visible.sort_unstable();
    TabLayout { visible, overflow }
}

pub fn insert_index(visible: &[usize], dragged: Option<usize>, slot: usize, total: usize) -> usize {
    let adjust = |index: usize| match dragged {
        Some(from) if from < index => index - 1,
        _ => index,
    };
    let remaining_total = match dragged {
        Some(from) if from < total => total - 1,
        _ => total,
    };
    let prev_vis = slot.checked_sub(1).and_then(|i| visible.get(i).copied());
    let next_vis = visible.get(slot).copied();
    if let Some(from) = dragged
        && prev_vis.is_none_or(|prev| prev < from)
        && next_vis.is_none_or(|next| from < next)
    {
        return from.min(remaining_total);
    }
    if let Some(next) = next_vis {
        return adjust(next).min(remaining_total);
    }
    match prev_vis {
        Some(prev) => (adjust(prev) + 1).min(remaining_total),
        None => 0,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptPullRequest {
    id: PrId,
    name: String,
    place: usize,
    is_here: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptSpaceTab {
    panel: SpacePanel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<usize>,
    #[serde(default)]
    is_here: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    in_split: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptArtifactTab {
    id: ArtifactId,
    name: String,
    icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<usize>,
    #[serde(default)]
    is_here: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    in_split: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptAutomationTab {
    id: AutomationId,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<usize>,
    #[serde(default)]
    is_here: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_preview: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    in_split: bool,
}

struct RestoredTab {
    tab: Tab,
    place: Option<usize>,
    is_here: bool,
    is_preview: bool,
    in_split: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct KeptOverview {
    place: usize,
    is_here: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    in_main: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptSubthreadTab {
    thread: ThreadId,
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

    fn split_position(&self, key: &Key) -> Option<usize> {
        self.split.iter().position(|tab| is_same_key(&tab.key, key))
    }

    fn main_position(&self, key: &Key) -> Option<usize> {
        self.main.iter().position(|tab| is_same_key(&tab.key, key))
    }

    pub fn all(&self) -> impl Iterator<Item = &Tab> {
        self.main.iter().chain(&self.split)
    }

    pub fn of(&self, pane: Pane) -> &[Tab] {
        match pane {
            Pane::Main => &self.main,
            Pane::Split => &self.split,
        }
    }

    pub fn pane_of(&self, key: &Key) -> Option<Pane> {
        if self.main_position(key).is_some() {
            return Some(Pane::Main);
        }
        self.split_position(key).map(|_| Pane::Split)
    }

    pub fn has_tab(&self, key: &Key) -> bool {
        self.pane_of(key).is_some()
    }

    pub fn has_main_key(&self, key: &Key) -> bool {
        self.main_position(key).is_some()
    }

    pub fn main_active(&self) -> Option<&Tab> {
        let at = self.main_at.as_ref()?;
        self.main.get(self.main_position(at)?)
    }

    pub fn main_active_key(&self) -> Option<&Key> {
        self.main_active().map(|tab| &tab.key)
    }

    pub fn select_main(&mut self, key: &Key) -> bool {
        let Some(pos) = self.main_position(key) else {
            return false;
        };
        let next = Some(self.main[pos].key.clone());
        let changed = self.main_at != next || self.is_split_zoomed();
        self.active_subthread = None;
        if changed {
            self.main_at = next;
            self.zoom_split(false);
        }
        changed
    }

    pub fn step_to_main(&mut self, key: &Key) {
        let steps_expanded = self.steps_expanded();
        self.select_main(key);
        self.steps_expanded = steps_expanded;
    }

    pub fn show_conversation(&mut self) -> bool {
        let had_a_tab = self.main_active().is_some();
        self.main_at = None;
        self.zoom_split(false) || had_a_tab
    }

    pub fn open_main_at(&mut self, tab: Tab, at: usize) -> Key {
        self.go_home_from(&tab.key);
        let tab = self.take_tab(&tab.key).unwrap_or(tab);
        let key = tab.key.clone();
        self.main.insert(at.min(self.main.len()), tab);
        self.pin_preview(&key);
        self.select_main(&key);
        key
    }

    pub fn move_main(&mut self, key: &Key, to: usize) -> bool {
        let Some(from) = self.main_position(key) else {
            return false;
        };
        let tab = self.main.remove(from);
        let dest = to.min(self.main.len());
        self.main.insert(dest, tab);
        dest != from
    }

    fn take_tab(&mut self, key: &Key) -> Option<Tab> {
        if let Some(pos) = self.main_position(key) {
            return Some(self.remove_main_at(pos));
        }
        self.split_position(key)
            .map(|pos| self.remove_split_at(pos))
    }

    pub fn close_tab(&mut self, key: &Key) -> Option<Key> {
        self.take_tab(key).map(|tab| tab.key)
    }

    fn remove_main_at(&mut self, pos: usize) -> Tab {
        let removed = self.main.remove(pos);
        if self
            .main_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, &removed.key))
        {
            self.main_at = None;
        }
        removed
    }

    fn has_default_overview(&self) -> bool {
        self.overview_is_default
            && !self.split_zoomed
            && matches!(self.split.as_slice(), [tab] if tab.key == Key::Overview)
    }

    pub fn sync_default_overview(&mut self, is_wanted: bool) -> bool {
        self.overview_is_default = self.has_default_overview();
        if is_wanted && !self.has_split() && !self.has_main_key(&Key::Overview) {
            self.split.push(Tab::overview());
            self.split_at = Some(Key::Overview);
            self.overview_is_default = true;
            return true;
        }
        if !is_wanted && self.overview_is_default {
            self.close_tab(&Key::Overview);
            self.overview_is_default = false;
            return true;
        }
        false
    }

    pub fn has_split_key(&self, key: &Key) -> bool {
        self.split_position(key).is_some()
    }

    pub fn has_split(&self) -> bool {
        !self.split.is_empty()
    }

    pub fn split_active(&self) -> Option<&Tab> {
        let at = self.split_at.as_ref()?;
        self.split.get(self.split_position(at)?)
    }

    pub fn split_active_key(&self) -> Option<&Key> {
        self.split_active().map(|tab| &tab.key)
    }

    pub fn is_split_shown(&self) -> bool {
        !self.split_hidden && self.split_active().is_some()
    }

    pub fn show_split(&mut self, shown: bool) -> bool {
        let before = self.is_split_shown();
        self.split_hidden = !shown && self.has_split();
        self.overview_is_default &= shown;
        self.split_zoomed &= shown;
        self.steps_expanded = false;
        self.is_split_shown() != before
    }

    pub fn is_split_zoomed(&self) -> bool {
        self.split_zoomed && self.is_split_shown()
    }

    pub fn zoom_split(&mut self, zoomed: bool) -> bool {
        let before = self.is_split_zoomed();
        self.split_zoomed = zoomed && self.has_split();
        self.split_hidden &= !zoomed;
        self.steps_expanded = false;
        self.is_split_zoomed() != before
    }

    pub fn steps_expanded(&self) -> bool {
        self.has_split() && (self.is_split_zoomed() || self.steps_expanded)
    }

    pub fn step_to_conversation(&mut self) {
        self.zoom_split(false);
        self.steps_expanded = self.has_split();
    }

    pub fn is_preview(&self, key: &Key) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|preview| is_same_key(preview, key))
    }

    pub fn pin_preview(&mut self, key: &Key) -> bool {
        if self.is_preview(key) {
            self.preview = None;
            return true;
        }
        false
    }

    fn go_home_from(&mut self, key: &Key) {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, key)) {
            self.go_home();
        }
    }

    fn activate_split(&mut self, key: Key) -> Key {
        self.split_at = Some(key.clone());
        self.split_hidden = false;
        self.steps_expanded = false;
        self.active_subthread = None;
        key
    }

    fn remove_split_at(&mut self, pos: usize) -> Tab {
        let removed = self.split.remove(pos);
        self.pin_preview(&removed.key);
        if self
            .split_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, &removed.key))
        {
            self.split_at = self
                .split
                .get(pos.saturating_sub(1))
                .map(|tab| tab.key.clone());
        }
        if self.split.is_empty() {
            self.split_zoomed = false;
            self.split_hidden = false;
        }
        removed
    }

    pub fn open_split(&mut self, tab: Tab, mode: SplitOpen) -> Key {
        self.go_home_from(&tab.key);
        if let Some(pos) = self.main_position(&tab.key) {
            let key = self.main[pos].key.clone();
            self.select_main(&key);
            return key;
        }
        if let Some(pos) = self.split_position(&tab.key) {
            let key = self.split[pos].key.clone();
            if mode == SplitOpen::Pinned {
                self.pin_preview(&key);
            }
            return self.activate_split(key);
        }
        let key = tab.key.clone();
        let replaced = self
            .preview
            .clone()
            .filter(|_| mode == SplitOpen::Preview)
            .and_then(|preview| self.split_position(&preview));
        match replaced {
            Some(pos) => self.split[pos] = tab,
            None => self.split.push(tab),
        }
        if mode == SplitOpen::Preview {
            self.preview = Some(key.clone());
        }
        self.activate_split(key)
    }

    pub fn open_split_at(&mut self, tab: Tab, at: usize) -> Key {
        self.go_home_from(&tab.key);
        let tab = self.take_tab(&tab.key).unwrap_or(tab);
        let key = tab.key.clone();
        self.split.insert(at.min(self.split.len()), tab);
        self.pin_preview(&key);
        self.activate_split(key)
    }

    pub fn move_split(&mut self, key: &Key, to: usize) -> bool {
        let Some(from) = self.split_position(key) else {
            return false;
        };
        let tab = self.split.remove(from);
        let dest = to.min(self.split.len());
        self.split.insert(dest, tab);
        self.pin_preview(key);
        dest != from
    }

    pub fn select_split(&mut self, key: &Key) -> bool {
        let Some(pos) = self.split_position(key) else {
            return false;
        };
        let next = self.split[pos].key.clone();
        let changed = self.split_at.as_ref() != Some(&next) || self.split_hidden;
        self.activate_split(next);
        changed
    }

    pub fn step_split(&mut self, forward: bool) -> bool {
        let total = self.split.len();
        if total < 2 {
            return false;
        }
        let current = self
            .split_at
            .as_ref()
            .and_then(|at| self.split_position(at))
            .unwrap_or(0);
        let step = if forward { 1 } else { total - 1 };
        let next = self.split[(current + step) % total].key.clone();
        self.activate_split(next);
        true
    }

    pub fn take_from_another_window(&mut self, stored: Self) -> bool {
        let shown = |tabs: &Self| {
            let main = tabs.main_active_key().cloned();
            (main, tabs.split_active_key().cloned())
        };
        let before = shown(self);
        let things = |tabs: &[Tab]| tabs.iter().find(|tab| tab.key == Key::Things).cloned();
        let (main_things, split_things) = (things(&self.main), things(&self.split));
        self.main = stored.main;
        self.main.extend(main_things);
        self.split = stored.split;
        self.split.extend(split_things);
        self.subthreads = stored.subthreads;
        self.preview = stored.preview;
        if self.split_active().is_none() {
            let first = || self.split.first().map(|tab| tab.key.clone());
            let theirs = stored.split_at.filter(|key| self.has_split_key(key));
            self.split_at = theirs.or_else(first);
        }
        if !self.has_split() {
            self.split_zoomed = false;
            self.split_hidden = false;
        }
        if self.main_active().is_none() {
            self.main_at = None;
        }
        shown(self) != before
    }

    pub fn absorb_legacy_side(&mut self) -> bool {
        let Some(tab) = self.current().cloned() else {
            return false;
        };
        self.go_home();
        if self.has_main_key(&tab.key) {
            return true;
        }
        let key = match self.split_position(&tab.key) {
            Some(pos) => self.split[pos].key.clone(),
            None => {
                let key = tab.key.clone();
                self.split.push(tab);
                key
            }
        };
        self.split_at = Some(key);
        true
    }

    pub fn open(&mut self, tab: Tab) {
        if self.select_main(&tab.key) || self.has_main_key(&tab.key) {
            return;
        }
        if let Some(pos) = self.split_position(&tab.key) {
            let key = self.split[pos].key.clone();
            self.activate_split(key);
            return;
        }
        self.at = Some(tab.key.clone());
        self.open = vec![tab];
    }

    pub fn has_subthread(&self, thread: ThreadId) -> bool {
        self.subthreads.iter().any(|sub| sub.thread == thread)
    }

    pub fn open_subthread(&mut self, thread: ThreadId) -> bool {
        self.close_tab(&Key::Subthread(thread));
        if self.has_subthread(thread) {
            return false;
        }
        self.subthreads.push(OpenSubthread { thread, place: 0 });
        self.trim_open_subthreads(Some(thread));
        true
    }

    fn trim_open_subthreads(&mut self, keep: Option<ThreadId>) {
        while self.subthreads.len() > MOST_OPEN {
            let Some(pos) = self
                .subthreads
                .iter()
                .position(|sub| Some(sub.thread) != keep)
            else {
                break;
            };
            self.subthreads.remove(pos);
        }
        self.clear_missing_active_subthread();
    }

    pub fn close_subthread(&mut self, thread: ThreadId) -> bool {
        let before = self.subthreads.len();
        self.subthreads.retain(|sub| sub.thread != thread);
        let cleared = self.clear_missing_active_subthread();
        self.subthreads.len() != before || cleared
    }

    pub fn move_subthread(&mut self, thread: ThreadId, to: usize) -> bool {
        let Some(from) = self.subthreads.iter().position(|it| it.thread == thread) else {
            return false;
        };
        let item = self.subthreads.remove(from);
        let dest = to.min(self.subthreads.len());
        self.subthreads.insert(dest, item);
        dest != from
    }

    pub fn prune_subthreads(&mut self, keep: impl Fn(ThreadId) -> bool) -> bool {
        let before = self.subthreads.len();
        self.subthreads.retain(|sub| keep(sub.thread));
        let cleared = self.clear_missing_active_subthread();
        let gone: Vec<_> = self.threads_beside().filter(|id| !keep(*id)).collect();
        for thread in &gone {
            self.close_tab(&Key::Subthread(*thread));
        }
        self.subthreads.len() != before || cleared || !gone.is_empty()
    }

    pub fn threads_beside(&self) -> impl Iterator<Item = ThreadId> {
        self.split.iter().filter_map(|tab| tab.key.subthread())
    }

    pub fn has_threads_beside(&self) -> bool {
        !self.subthread_tabs.is_empty() || self.threads_beside().next().is_some()
    }

    pub fn open_beside(&mut self, thread: ThreadId, title: &str, at: usize) -> Key {
        self.close_subthread(thread);
        self.open_split_at(Tab::subthread(thread, title), at)
    }

    pub fn thread_beside(&self) -> Option<ThreadId> {
        self.split_active_key()?.subthread()
    }

    pub fn set_active_subthread(&mut self, thread: Option<ThreadId>) -> bool {
        match thread {
            None => self.active_subthread.take().is_some(),
            Some(sub) => {
                if !self.has_subthread(sub) {
                    return false;
                }
                let changed = self.active_subthread != Some(sub);
                self.active_subthread = Some(sub);
                changed
            }
        }
    }

    pub fn active_subthread_in(
        &self,
        root: ThreadId,
        valid_subthread: impl Fn(ThreadId) -> bool,
    ) -> Option<ThreadId> {
        self.active_subthread
            .filter(|&sub| sub != root && self.has_subthread(sub) && valid_subthread(sub))
    }

    fn clear_missing_active_subthread(&mut self) -> bool {
        if self
            .active_subthread
            .is_some_and(|sub| !self.has_subthread(sub))
        {
            self.active_subthread = None;
            return true;
        }
        false
    }

    pub fn go_home(&mut self) {
        self.at = None;
        self.open.clear();
    }

    pub fn went(&mut self, from: &Key, to: Tab) {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, from)) {
            self.at = Some(to.key.clone());
            self.open = vec![to];
            return;
        }
        if !self.has_tab(from) {
            return;
        }
        self.go_home_from(&to.key);
        let was_active = self.is_active(from);
        let next = self.replace_tab(from, to);
        match self.pane_of(&next).filter(|_| was_active) {
            Some(Pane::Split) => drop(self.activate_split(next)),
            Some(Pane::Main) => self.main_at = Some(next),
            None => {}
        }
    }

    fn is_active(&self, key: &Key) -> bool {
        let at = |at: &Option<Key>| at.as_ref().is_some_and(|at| is_same_key(at, key));
        at(&self.main_at) || at(&self.split_at)
    }

    fn replace_tab(&mut self, old: &Key, tab: Tab) -> Key {
        let other = self.all().find(|it| is_same_key(&it.key, &tab.key));
        let other = other.map(|it| it.key.clone());
        if let Some(keep) = other.filter(|_| !is_same_key(old, &tab.key)) {
            self.close_tab(old);
            return keep;
        }
        let key = tab.key.clone();
        if self.is_preview(old) {
            self.preview = Some(key.clone());
        }
        if let Some(pos) = self.main_position(old) {
            if self.main_at.as_ref() == Some(&self.main[pos].key) {
                self.main_at = Some(key.clone());
            }
            self.main[pos] = tab;
        } else if let Some(pos) = self.split_position(old) {
            if self.split_at.as_ref() == Some(&self.split[pos].key) {
                self.split_at = Some(key.clone());
            }
            self.split[pos] = tab;
        }
        key
    }

    pub fn restore_pull_request(
        &mut self,
        name: &str,
        has_pr: impl Fn(&PrId) -> bool,
    ) -> Option<PrId> {
        let Some(Key::PullRequest(id)) = self.at.clone() else {
            return None;
        };
        if has_pr(&id) {
            let key = Key::Tool(PULL_REQUEST_PANEL.to_owned());
            if self.has_tab(&key) {
                self.go_home();
            } else {
                self.open(Tab::new(key, name, "git-pull-request"));
            }
            Some(id)
        } else {
            self.go_home();
            None
        }
    }

    pub fn arrive(
        &mut self,
        newest_first: &[ShownItem],
        is_in_use: impl Fn(&Key) -> bool,
    ) -> Vec<Key> {
        let looked = self.looked;
        let mut new: Vec<_> = newest_first
            .iter()
            .take_while(|thing| thing.at.seq > looked)
            .map(Tab::thing)
            .collect();
        new.reverse();
        self.looked = newest_first
            .first()
            .map_or(looked, |it| it.at.seq.max(looked));
        let mut replaced = vec![];
        for tab in new {
            if let Some(current) = self.open.first_mut()
                && self.at.as_ref() == Some(&current.key)
                && current.is_an_earlier(&tab)
            {
                if matches!(current.key, Key::Page(_)) {
                    (current.name, current.icon) = (tab.name, tab.icon);
                } else if !is_in_use(&current.key) {
                    replaced.push(current.key.clone());
                    self.at = Some(tab.key.clone());
                    *current = tab;
                }
                continue;
            }
            let mut open = self.main.iter_mut().chain(&mut self.split);
            if let Some(open) = open.find(|open| open.is_an_earlier(&tab)) {
                let old = open.key.clone();
                if matches!(old, Key::Page(_)) {
                    (open.name, open.icon) = (tab.name, tab.icon);
                } else if !is_in_use(&old) {
                    let was_at = self.split_at.as_ref() == Some(&old);
                    let next = self.replace_tab(&old, tab);
                    if was_at && self.has_split_key(&next) {
                        self.split_at = Some(next);
                    }
                    replaced.push(old);
                }
            }
        }
        replaced
    }

    pub fn kept(&self) -> Self {
        let mut kept = Self::default();
        let split: &[Tab] = match self.has_default_overview() {
            true => &[],
            false => &self.split,
        };
        for (pane, tabs) in [(Pane::Main, self.main.as_slice()), (Pane::Split, split)] {
            for (place, tab) in tabs.iter().enumerate() {
                self.keep_tab(tab, pane, place, &mut kept);
            }
        }
        let known = |tabs: &[Tab], key: &Option<Key>| {
            let key = key.as_ref()?;
            let tab = tabs.iter().find(|tab| is_same_key(&tab.key, key))?;
            Some(tab.key.clone())
        };
        kept = Self {
            looked: self.looked,
            tried: self.tried,
            met: self.met.clone(),
            main_at: known(&kept.main, &self.main_at),
            split_at: known(&kept.split, &self.split_at),
            preview: known(&kept.split, &self.preview),
            split_zoomed: self.split_zoomed,
            split_hidden: self.split_hidden,
            steps_expanded: self.steps_expanded,
            subthreads: self.subthreads.clone(),
            active_subthread: self.active_subthread.filter(|sub| self.has_subthread(*sub)),
            ..kept
        };
        let Some(current) = self.current().filter(|tab| tab.key != Key::Things) else {
            return kept;
        };
        match &current.key {
            Key::PullRequest(id) => {
                kept.pull_requests.push(KeptPullRequest {
                    id: id.clone(),
                    name: current.name.clone(),
                    place: 0,
                    is_here: true,
                });
            }
            Key::Space(panel) => {
                let (panel, place) = (*panel, None);
                kept.space_tabs.push(KeptSpaceTab {
                    panel,
                    place,
                    is_here: true,
                    is_preview: false,
                    in_split: false,
                });
            }
            Key::Artifact(id) => {
                kept.artifact_tabs.push(KeptArtifactTab {
                    id: *id,
                    name: current.name.clone(),
                    icon: current.icon.clone(),
                    place: None,
                    is_here: true,
                    is_preview: false,
                    in_split: false,
                });
            }
            Key::Automation(id) => {
                kept.automation_tabs.push(KeptAutomationTab {
                    id: *id,
                    name: current.name.clone(),
                    place: None,
                    is_here: true,
                    is_preview: false,
                    in_split: false,
                });
            }
            Key::Overview | Key::Subthread(_) => {}
            Key::File(_) | Key::Gallery(_) => {
                kept.kept_tabs.push(KeptTab {
                    tab: current.clone(),
                    place: 0,
                    is_here: true,
                });
            }
            _ => {
                kept.at = Some(current.key.clone());
                kept.open.push(current.clone());
            }
        }
        kept
    }

    fn keep_tab(&self, tab: &Tab, pane: Pane, index: usize, kept: &mut Self) {
        let place = Some(index);
        let in_split = pane == Pane::Split;
        let at = match pane {
            Pane::Main => &self.main_at,
            Pane::Split => &self.split_at,
        };
        let is_here = at.as_ref() == Some(&tab.key);
        let is_preview = self.is_preview(&tab.key);
        match tab.key {
            Key::Things => {}
            Key::Overview => {
                kept.overview_tab = Some(KeptOverview {
                    place: index,
                    is_here,
                    in_main: !in_split,
                })
            }
            Key::Subthread(thread) => kept.subthread_tabs.push(KeptSubthreadTab {
                thread,
                name: tab.name.clone(),
                place: index,
                is_here,
            }),
            Key::Space(panel) => kept.space_tabs.push(KeptSpaceTab {
                panel,
                place,
                is_here,
                is_preview,
                in_split,
            }),
            Key::Artifact(id) => kept.artifact_tabs.push(KeptArtifactTab {
                id,
                name: tab.name.clone(),
                icon: tab.icon.clone(),
                place,
                is_here,
                is_preview,
                in_split,
            }),
            Key::Automation(id) => kept.automation_tabs.push(KeptAutomationTab {
                id,
                name: tab.name.clone(),
                place,
                is_here,
                is_preview,
                in_split,
            }),
            _ if in_split => kept.split.push(tab.clone()),
            _ => kept.main.push(tab.clone()),
        }
    }

    pub fn restored(self) -> Self {
        self.restored_from(false)
    }

    pub fn restored_from(mut self, was_panel_open: bool) -> Self {
        for tab in &mut self.open {
            if let Key::Picture(path) = &tab.key {
                tab.key = Key::File(path.clone());
            }
        }
        if let Some(Key::Picture(path)) = &self.at {
            self.at = Some(Key::File(path.clone()));
        }
        if let Some(Key::Picture(path)) = &self.main_at {
            self.main_at = Some(Key::File(path.clone()));
        }
        if let Some(Key::Picture(path)) = &self.split_at {
            self.split_at = Some(Key::File(path.clone()));
        }
        if let Some(Key::Picture(path)) = &self.preview {
            self.preview = Some(Key::File(path.clone()));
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
        if let Some(at) = self.at.clone()
            && let Some(tab) = self.open.into_iter().find(|tab| tab.key == at)
        {
            self.open = vec![tab];
        } else {
            self.open = vec![];
            self.at = None;
        }
        self.restore_subthreads();
        self.restore_split(was_panel_open);
        self
    }

    fn restore_subthreads(&mut self) {
        let old = std::mem::take(&mut self.subthreads);
        let active = self.active_subthread.take();
        for sub in old {
            self.open_subthread(sub.thread);
        }
        self.set_active_subthread(active);
    }

    fn restore_split(&mut self, was_panel_open: bool) {
        let (mut split_at, mut preview) = (self.split_at.take(), self.preview.take());
        let zoomed = std::mem::take(&mut self.split_zoomed);
        for tab in std::mem::take(&mut self.split) {
            let end = self.split.len();
            self.restore_split_tab(tab, end);
        }
        let mut main_at = self.main_at.take();
        for tab in std::mem::take(&mut self.main) {
            let end = self.main.len();
            self.restore_main_tab(tab, end);
        }
        let mut kept = self.take_kept_tabs();
        kept.sort_by_key(|its| its.place.unwrap_or(usize::MAX));
        for its in kept {
            let key = its.tab.key.clone();
            match its.place {
                Some(place) if its.in_split => {
                    self.restore_split_tab(its.tab, place);
                    if its.is_here {
                        split_at = Some(key.clone());
                    }
                    if its.is_preview {
                        preview = Some(key);
                    }
                }
                Some(place) => {
                    self.restore_main_tab(its.tab, place);
                    if its.is_here {
                        main_at = Some(key);
                    }
                }
                None if !self.has_tab(&key) => self.open(its.tab),
                None => {}
            }
        }
        let known = |key: Option<Key>| {
            let tab = self.split.get(self.split_position(&key?)?)?;
            Some(tab.key.clone())
        };
        let split_at = known(split_at);
        let preview = known(preview);
        let was_at_overview = split_at.is_none() && self.has_split();
        if was_at_overview && !self.has_tab(&Key::Overview) {
            self.split.insert(0, Tab::overview());
        }
        let split_at = split_at.or_else(|| self.split.first().map(|tab| tab.key.clone()));
        self.split_at = split_at;
        self.preview = preview;
        self.main_at = main_at;
        self.main_at = self.main_active_key().cloned();
        self.split_zoomed = zoomed && self.has_split();
        self.split_hidden |= was_at_overview && !was_panel_open;
        self.split_hidden &= self.has_split();
    }

    fn restore_main_tab(&mut self, tab: Tab, place: usize) {
        if let Some(tab) = self.tab_to_restore(tab) {
            self.main.insert(place.min(self.main.len()), tab);
        }
    }

    fn restore_split_tab(&mut self, tab: Tab, place: usize) {
        if let Some(tab) = self.tab_to_restore(tab) {
            self.split.insert(place.min(self.split.len()), tab);
        }
    }

    fn tab_to_restore(&self, mut tab: Tab) -> Option<Tab> {
        if let Key::Picture(path) = &tab.key {
            tab.key = Key::File(path.clone());
        }
        let is_elsewhere = self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key));
        (tab.key != Key::Things && !is_elsewhere && !self.has_tab(&tab.key)).then_some(tab)
    }

    fn take_kept_tabs(&mut self) -> Vec<RestoredTab> {
        let spaces = std::mem::take(&mut self.space_tabs);
        let artifacts = std::mem::take(&mut self.artifact_tabs);
        let automations = std::mem::take(&mut self.automation_tabs);
        let overview = self.overview_tab.take();
        let spaces = spaces.into_iter().map(|its| RestoredTab {
            tab: Tab::space(its.panel),
            place: its.place,
            is_here: its.is_here,
            is_preview: its.is_preview,
            in_split: its.in_split,
        });
        let artifacts = artifacts.into_iter().map(|its| RestoredTab {
            tab: Tab::new(Key::Artifact(its.id), its.name, its.icon),
            place: its.place,
            is_here: its.is_here,
            is_preview: its.is_preview,
            in_split: its.in_split,
        });
        let automations = automations.into_iter().map(|its| RestoredTab {
            tab: Tab::new(Key::Automation(its.id), its.name, "clock"),
            place: its.place,
            is_here: its.is_here,
            is_preview: its.is_preview,
            in_split: its.in_split,
        });
        let overview = overview.map(|its| RestoredTab {
            tab: Tab::overview(),
            place: Some(its.place),
            is_here: its.is_here,
            is_preview: false,
            in_split: !its.in_main,
        });
        let subthreads = std::mem::take(&mut self.subthread_tabs);
        let subthreads = subthreads.into_iter().map(|its| RestoredTab {
            tab: Tab::subthread(its.thread, &its.name),
            place: Some(its.place),
            is_here: its.is_here,
            is_preview: false,
            in_split: true,
        });
        let all = spaces.chain(artifacts).chain(automations).chain(overview);
        all.chain(subthreads).collect()
    }

    pub fn tries(&mut self, tab: Tab, since: u64) {
        if let Some(open) = self.open.first_mut()
            && open.key == tab.key
        {
            (open.name, open.icon) = (tab.name.clone(), tab.icon.clone());
        }
        let mut all = self.main.iter_mut().chain(&mut self.split);
        if let Some(open) = all.find(|open| open.key == tab.key) {
            (open.name, open.icon) = (tab.name, tab.icon);
        }
        self.tried = self.tried.max(since);
    }

    pub fn shows(&mut self, screens: &[OnScreen]) -> Vec<Key> {
        let screens: Vec<_> = screens.iter().map(Tab::screen).collect();
        self.met = screens.iter().map(|tab| tab.key.clone()).collect();
        let mut closed = vec![];
        if let Some(at) = self.at.clone()
            && matches!(at, Key::Screen { .. })
        {
            match screens.iter().find(|tab| tab.key == at) {
                Some(tab) => {
                    if let Some(open) = self.open.first_mut() {
                        (open.name, open.icon) = (tab.name.clone(), tab.icon.clone());
                    }
                }
                None => closed.push(at),
            }
        }
        for tab in self.main.iter_mut().chain(&mut self.split) {
            if !matches!(tab.key, Key::Screen { .. }) {
                continue;
            }
            match screens.iter().find(|live| live.key == tab.key) {
                Some(live) => {
                    (tab.name, tab.icon) = (live.name.clone(), live.icon.clone());
                }
                None => closed.push(tab.key.clone()),
            }
        }
        closed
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
    use crate::{sidebar::tests::Bench, thread_artifacts::in_events as things};
    use meh_link::api::{ScreenRef, There};
    use meh_proto::content::Looks;
    use meh_proto::{
        content::Data,
        event::{Event, EventKind},
    };

    #[test]
    fn artifact_tabs_restore_without_breaking_older_clients() {
        let (one, two) = (ArtifactId::made_at(10), ArtifactId::made_at(11));
        let mut tabs = Tabs::default();
        for (id, name) in [(one, "City Map"), (two, "Resources")] {
            tabs.open_split(Tab::new(Key::Artifact(id), name, "map"), SplitOpen::Pinned);
        }
        let kept = serde_json::to_value(tabs.kept()).unwrap();
        let known = |of: &str| kept[of].to_string();
        for of in ["open", "split", "at", "split_at", "preview", "kept_tabs"] {
            assert!(!known(of).contains("artifact"), "{of}: {}", known(of));
        }
        let restored = serde_json::from_value::<Tabs>(kept).unwrap().restored();
        assert_eq!(restored.split_at, Some(Key::Artifact(two)));
        assert_eq!(split_keys(&restored), split_keys(&tabs));
    }

    #[test]
    fn opening_same_artifact_or_file_variants_never_duplicates_tabs() {
        let mut tabs = Tabs::default();
        let art = ArtifactId::made_at(42);
        tabs.open_split(
            Tab::new(Key::Artifact(art), "City Map", "map"),
            SplitOpen::Pinned,
        );
        tabs.open_split(
            Tab::new(Key::Artifact(art), "City Map", "map"),
            SplitOpen::Pinned,
        );
        assert_eq!(tabs.split.len(), 1);

        tabs.open(Tab::new(Key::Artifact(art), "City Map", "map"));
        assert!(tabs.open.is_empty());
        assert_eq!(tabs.split.len(), 1);

        let mut file_tabs = Tabs::default();
        file_tabs.open_split(
            Tab::file("./maps/build-map.html", CardKind::Code, None),
            SplitOpen::Pinned,
        );
        file_tabs.open_split(
            Tab::file("maps//build-map.html", CardKind::Code, None),
            SplitOpen::Pinned,
        );
        file_tabs.open_split(
            Tab::new(Key::Picture("maps/build-map.html".into()), "Map", "image"),
            SplitOpen::Pinned,
        );
        file_tabs.open_split(
            Tab::new(
                Key::Page("file://maps/build-map.html".into()),
                "Map",
                "globe",
            ),
            SplitOpen::Pinned,
        );
        assert_eq!(file_tabs.split.len(), 1);
    }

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
    fn old_saved_multi_tab_and_pull_request_prefs_restore_cleanly() {
        let old = serde_json::json!({
            "open": [
                {"key": {"tool": "changes"}, "name": "Changes", "icon": "file-diff"},
                {"key": {"page": "http://localhost:5173/"}, "name": "localhost:5173", "icon": "globe"}
            ],
            "at": {"page": "http://localhost:5173/"},
            "pull_requests": [
                {"id": "acme/api#482", "name": "#482 Retry", "place": 0, "is_here": false}
            ],
            "kept_tabs": [
                {"tab": {"key": {"file": "/tmp/a.pdf"}, "name": "a.pdf", "icon": "file"}, "place": 1, "is_here": false}
            ]
        });
        let loaded: Tabs = serde_json::from_value(old).unwrap();
        let restored = loaded.restored();
        assert_eq!(restored.open.len(), 1);
        assert_eq!(
            restored.at,
            Some(Key::Page("http://localhost:5173/".into()))
        );

        let old_pr = serde_json::json!({
            "open": [{"key": {"tool": "changes"}, "name": "Changes", "icon": "file-diff"}],
            "at": null,
            "pull_requests": [
                {"id": "acme/api#482", "name": "#482 Retry", "place": 0, "is_here": true}
            ]
        });
        let mut with_pr = serde_json::from_value::<Tabs>(old_pr.clone())
            .unwrap()
            .restored();
        let id = PrId::new("acme/api", 482).unwrap();
        assert_eq!(
            with_pr.restore_pull_request("Pull requests", |pr| *pr == id),
            Some(id.clone())
        );
        assert_eq!(with_pr.at, Some(Key::Tool(PULL_REQUEST_PANEL.to_owned())));
        assert_eq!(with_pr.current().unwrap().name, "Pull requests");

        let mut gone_pr = serde_json::from_value::<Tabs>(old_pr).unwrap().restored();
        assert_eq!(
            gone_pr.restore_pull_request("Pull requests", |_| false),
            None
        );
        assert_eq!(gone_pr.at, None);
        assert!(gone_pr.open.is_empty());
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
                resource: None,
            },
        )
    }

    fn listed(things: &[ShownItem]) -> Vec<String> {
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
        fn listed(mut self, newest: &[ShownItem], screens: &[ScreenRef]) -> Listed {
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
    fn news_lists_unseen_things_screens_and_trial_in_one_place() {
        let on = OnScreen {
            by: "browser".into(),
            id: "a".into(),
            title: "Docs preview".into(),
            icon: String::new(),
            ..OnScreen::default()
        };
        let all = things(&[
            page(2, DOCS, "Docs"),
            drawing(3, "Chart"),
            page(4, DOCS, "Docs v2"),
        ]);
        let mut listed = Bench::new().listed(&all, &[on.which()]);
        let kind = EventKind::Trying {
            folder: Some("coverage".into()),
            agreed: None,
        };
        listed.happens(vec![kind], 1);
        let since = listed.summary.trying.as_ref().unwrap().since;
        let tried: BeingTried = serde_json::from_value(serde_json::json!({
            "extension": "own:coverage",
            "since": since,
            "tab": {"name": "Coverage", "icon": "percent"}
        }))
        .unwrap();

        let items = news(&listed, std::slice::from_ref(&on), Some(&tried), |_| {
            "globe".into()
        });
        assert_eq!(
            items.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["Chart", "Docs v2", "Docs preview", "Coverage"]
        );
        assert_eq!(items[2].icon, "globe");

        listed.sees(&items[1].key.new_in(&listed, Some(&tried)).unwrap());
        let after = news(&listed, std::slice::from_ref(&on), Some(&tried), |_| {
            "globe".into()
        });
        assert_eq!(
            after.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["Chart", "Docs preview", "Coverage"]
        );

        listed.whats_new = None;
        assert!(news(&listed, &[on], Some(&tried), |_| "globe".into()).is_empty());
    }

    #[test]
    fn an_extension_that_is_tried_updates_only_if_currently_open() {
        let mut tabs = Tabs::default();
        let called = |name: &str| Tab {
            name: name.into(),
            ..tool("own:coverage")
        };
        tabs.tries(called("Coverage"), 7);
        assert!(tabs.open.is_empty());
        tabs.open(called("Coverage"));
        tabs.tries(called("Test coverage"), 7);
        assert_eq!(names(&tabs), ["Test coverage"]);
    }

    #[test]
    fn live_screen_updates_while_open_and_reports_closing() {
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
        assert_eq!(tabs.shows(&[on("a", "To-dos")]), vec![]);
        assert_eq!(names(&tabs), ["changes"]);

        tabs.open(Tab::screen(&on("a", "To-dos")));
        assert_eq!(tabs.shows(&[on("a", "2 to-dos")]), vec![]);
        assert_eq!(names(&tabs), ["2 to-dos"]);
        assert_eq!(tabs.shows(&[]), vec![key("a")]);

        tabs.open_split(Tab::screen(&on("b", "Docs")), SplitOpen::Pinned);
        assert_eq!(tabs.shows(&[on("b", "Docs v2")]), vec![key("a")]);
        assert_eq!(tabs.split[0].name, "Docs v2");
        assert_eq!(tabs.shows(&[]), vec![key("a"), key("b")]);
        assert!(
            tabs.has_split_key(&key("b")),
            "caller closes the tab so UI state and cards refresh together"
        );
    }

    #[test]
    fn layout_tabs_keeps_thread_active_and_drag_room() {
        let widths = [120., 140., 160., 150.];
        let fits = layout_tabs(900., 220., &widths, Some(1), 4., 72., 40.);
        assert_eq!(fits.visible, vec![0, 1, 2, 3]);
        assert!(fits.overflow.is_empty());

        let tight = layout_tabs(520., 220., &widths, Some(2), 4., 72., 40.);
        assert!(
            tight.visible.contains(&2),
            "active tab always stays visible"
        );
        assert!(!tight.overflow.is_empty(), "extra tabs move to N more");
        assert_eq!(tight.visible.len() + tight.overflow.len(), widths.len());
    }

    #[test]
    fn insert_index_maps_visible_slots_with_and_without_overflow() {
        assert_eq!(insert_index(&[1, 2], Some(0), 0, 3), 0);
        assert_eq!(insert_index(&[1, 2], Some(0), 1, 3), 1);
        assert_eq!(insert_index(&[1, 2], Some(0), 2, 3), 2);

        assert_eq!(insert_index(&[0, 1], Some(2), 0, 3), 0);
        assert_eq!(insert_index(&[0, 1], Some(2), 1, 3), 1);
        assert_eq!(insert_index(&[0, 1], Some(2), 2, 3), 2);

        assert_eq!(insert_index(&[0, 1], Some(3), 2, 4), 3);
        assert_eq!(
            insert_index(&[0], Some(2), 1, 3),
            2,
            "partial overflow keeps position when dropped in its own visible slot"
        );
        assert_eq!(
            insert_index(&[3], Some(0), 0, 4),
            0,
            "partial overflow keeps leading tab in place when dropped before a later visible tab"
        );
        assert_eq!(
            insert_index(&[], Some(2), 0, 3),
            2,
            "reordering when all other tabs overflowed keeps its position"
        );
        assert_eq!(insert_index(&[0, 1], None, 0, 2), 0);
        assert_eq!(insert_index(&[0, 1], None, 1, 2), 1);
        assert_eq!(insert_index(&[0, 1], None, 2, 2), 2);
        assert_eq!(insert_index(&[0, 1], None, 2, 4), 2);
        assert_eq!(insert_index(&[], None, 0, 0), 0);
        assert_eq!(insert_index(&[], None, 0, 2), 0);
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
        let thing = |seq| PanelItem::Thing(ShownItemRef { seq, index: 0 });
        let same = Key::Page("HTTP://localhost:5173".into());
        assert_eq!(same.new_in(&listed, None), Some(thing(3)), "the same page");
        let screen = Tab::screen(&on).key;
        assert_eq!(
            screen.new_in(&listed, None),
            Some(PanelItem::Screen(on.which()))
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
    fn what_the_agent_shows_does_not_switch_whats_open_but_replaces_an_open_version() {
        let mut tabs = Tabs::default();
        tabs.open(tool("changes"));
        let all = things(&[page(3, DOCS, "Docs"), drawing(5, "Tray icon")]);
        let again = tabs.arrive(&all, |_| false);
        assert_eq!(names(&tabs), ["changes"]);
        assert_eq!(tabs.at, Some(Key::Tool("changes".into())));
        assert_eq!(again, []);

        let picture = |seq, title| shown(seq, title, "image/png");
        let mut events = vec![picture(2, "Tray icon"), picture(3, "Logo")];
        let mut tabs = Tabs::default();
        tabs.open(Tab::thing(&things(&events)[1]));
        tabs.arrive(&things(&events), |_| false);
        events.push(picture(7, "Tray icon"));
        let again = tabs.arrive(&things(&events), |_| false);
        assert_eq!(names(&tabs), ["Tray icon"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 7, index: 0 }));
        assert_eq!(again, [Key::Block { seq: 2, index: 0 }]);
    }

    #[test]
    fn a_page_in_use_stays_when_the_agent_shows_a_new_version() {
        let mut events = vec![drawing(2, "Plan")];
        let old = Tab::thing(&things(&events)[0]);
        let mut tabs = Tabs::default();
        tabs.open_split(old.clone(), SplitOpen::Pinned);
        tabs.open_split(Tab::page(DOCS), SplitOpen::Pinned);
        tabs.arrive(&things(&events), |_| false);
        events.extend([drawing(7, "Plan"), page(8, DOCS, "Docs")]);
        let mut unused = tabs.clone();
        let is_old = |key: &Key| *key == old.key;
        assert_eq!(tabs.arrive(&things(&events), is_old), []);
        let open = |tabs: &Tabs| tabs.all().map(|tab| tab.key.clone()).collect::<Vec<_>>();
        assert_eq!(open(&tabs), [old.key.clone(), Key::Page(DOCS.into())]);

        let replaced = unused.arrive(&things(&events), |_| false);
        assert_eq!(replaced, [old.key]);
        let new = Key::Block { seq: 7, index: 0 };
        assert_eq!(open(&unused), [new, Key::Page(DOCS.into())]);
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
    fn a_picture_with_a_drawings_name_keeps_its_view_while_same_kind_replaces_it() {
        let mut tabs = Tabs::default();
        let mut events = vec![shown(2, "Logo", "image/png")];
        tabs.open(Tab::thing(&things(&events)[0]));
        tabs.arrive(&things(&events), |_| false);
        events.push(drawing(4, "Logo"));
        tabs.arrive(&things(&events), |_| false);
        assert_eq!(names(&tabs), ["Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 2, index: 0 }));

        events.push(shown(6, "Logo", "image/png"));
        let again = tabs.arrive(&things(&events), |_| false);
        assert_eq!(tabs.at, Some(Key::Block { seq: 6, index: 0 }));
        assert_eq!(again, [Key::Block { seq: 2, index: 0 }]);

        let mut page_tabs = Tabs::default();
        page_tabs.open(Tab::page("http://localhost:5173"));
        let again = page_tabs.arrive(
            &things(&[page(3, "http://localhost:5173/", "Docs")]),
            |_| false,
        );
        assert_eq!(
            page_tabs.at,
            Some(Key::Page("http://localhost:5173".into())),
            "equivalent URL keeps its cached preview key"
        );
        assert_eq!(page_tabs.current().unwrap().name, "Docs");
        assert_eq!(again, []);
    }

    #[test]
    fn a_picture_opened_from_its_card_is_replaced_in_place() {
        let mut tabs = Tabs::default();
        let mut events = vec![shown(2, "Logo", "image/png")];
        let EventKind::Shown { content, .. } = &events[0].kind else {
            unreachable!()
        };
        tabs.open(Tab::block(2, 0, &content[0]));
        events.push(shown(4, "Logo", "image/png"));
        tabs.arrive(&things(&events), |_| false);
        assert_eq!(names(&tabs), ["Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 4, index: 0 }));
    }

    #[test]
    fn the_whole_list_isnt_open_after_a_restart() {
        let mut tabs = Tabs::default();
        tabs.open(Tab::new(Key::Things, "From Claude", "list"));
        let kept = tabs.kept();
        assert!(kept.open.is_empty());
        assert_eq!(kept.at, None);
    }

    #[test]
    fn tables_and_words_wait_on_the_overview() {
        let mut tabs = Tabs::default();
        let all = things(&[
            shown(1, "Costs", "text/csv"),
            shown(2, "Plan", "text/markdown"),
        ]);
        tabs.arrive(&all, |_| false);
        assert!(tabs.open.is_empty());
        assert_eq!(listed(&all), ["Plan", "Costs"]);
    }

    #[test]
    fn drawings_without_a_title_are_not_the_same_one() {
        let all = things(&[drawing(1, "untitled"), drawing(2, "untitled")]);
        assert_eq!(listed(&all), ["Drawing", "Drawing"]);
    }

    #[test]
    fn a_page_that_goes_somewhere_else_updates_the_open_view() {
        let mut tabs = Tabs::default();
        tabs.open(Tab::page(DOCS));
        tabs.went(
            &Key::Page(DOCS.into()),
            Tab::page("http://localhost:5173/a/"),
        );
        assert_eq!(names(&tabs), ["localhost:5173/a"]);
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
        tabs.open(Tab::gallery(items.clone()));
        let kept = tabs.kept();
        assert!(kept.open.is_empty());
        assert_eq!(kept.at, None);
        let json = serde_json::to_string(&kept).unwrap();
        let again: Tabs = serde_json::from_str(&json).unwrap();
        let restored = again.restored();
        assert_eq!(restored, tabs);

        let mut file_tabs = Tabs::default();
        file_tabs.open(Tab::file(
            "/tmp/model.bin",
            CardKind::Model,
            Some("model/gltf-binary".into()),
        ));
        let restored_file =
            serde_json::from_str::<Tabs>(&serde_json::to_string(&file_tabs.kept()).unwrap())
                .unwrap()
                .restored();
        assert_eq!(restored_file, file_tabs);
        assert_eq!(
            restored_file.open[0].mime.as_deref(),
            Some("model/gltf-binary")
        );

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

    #[test]
    fn absorb_legacy_side_migrates_old_side_tab_into_split() {
        let mut tabs = Tabs::default();
        let changes = tool("changes");
        tabs.open(changes.clone());
        assert!(tabs.absorb_legacy_side());
        assert_eq!(tabs.at, None);
        assert!(tabs.open.is_empty());
        assert_eq!(tabs.split.len(), 1);
        assert_eq!(tabs.split_at, Some(changes.key));
    }

    #[test]
    fn restore_pull_request_before_absorb_handles_removed_and_duplicate_legacy_prs() {
        let id = PrId::new("acme/api", 482).unwrap();
        let old_pr = serde_json::json!({
            "open": [{"key": {"tool": "changes"}, "name": "Changes", "icon": "file-diff"}],
            "at": null,
            "pull_requests": [
                {"id": "acme/api#482", "name": "#482 Retry", "place": 0, "is_here": true}
            ]
        });
        let mut removed = serde_json::from_value::<Tabs>(old_pr.clone())
            .unwrap()
            .restored();
        assert_eq!(
            removed.restore_pull_request("Pull request", |_| false),
            None
        );
        assert!(!removed.absorb_legacy_side());
        assert!(removed.split.is_empty());

        let mut kept = serde_json::from_value::<Tabs>(old_pr).unwrap().restored();
        assert_eq!(
            kept.restore_pull_request("Pull request", |pr| *pr == id),
            Some(id.clone())
        );
        assert!(kept.absorb_legacy_side());
        assert_eq!(kept.split.len(), 1);
        assert_eq!(kept.split[0].key, Key::Tool(PULL_REQUEST_PANEL.to_owned()));

        let with_existing = serde_json::json!({
            "main": [tool(PULL_REQUEST_PANEL), tool("files")],
            "main_at": {"tool": "files"},
            "pull_requests": [
                {"id": "acme/api#482", "name": "#482 Retry", "place": 0, "is_here": true}
            ]
        });
        let mut dedup = serde_json::from_value::<Tabs>(with_existing)
            .unwrap()
            .restored();
        assert_eq!(
            dedup.restore_pull_request("Pull request", |pr| *pr == id),
            Some(id)
        );
        assert!(!dedup.absorb_legacy_side());
        assert_eq!(dedup.main.len(), 2);
        assert!(!dedup.has_split());
        assert_eq!(
            dedup.main_active_key(),
            Some(&Key::Tool("files".into())),
            "what was open in the main pane stays open there"
        );
    }

    fn split_keys(tabs: &Tabs) -> Vec<Key> {
        tabs.split.iter().map(|tab| tab.key.clone()).collect()
    }

    fn saved_and_restored(tabs: &Tabs) -> Tabs {
        let saved = serde_json::to_value(tabs.kept()).unwrap();
        serde_json::from_value::<Tabs>(saved).unwrap().restored()
    }

    #[test]
    fn split_tabs_open_once_step_close_and_zoom() {
        let mut tabs = Tabs::default();
        let (a, b, c) = (tool("a"), tool("b"), tool("c"));
        assert!(!tabs.zoom_split(true), "nothing to zoom");

        tabs.open_split(a.clone(), SplitOpen::Pinned);
        tabs.open_split(b.clone(), SplitOpen::Pinned);
        tabs.open_split(c.clone(), SplitOpen::Pinned);
        tabs.open_split(a.clone(), SplitOpen::Pinned);
        assert_eq!(
            split_keys(&tabs),
            vec![a.key.clone(), b.key.clone(), c.key.clone()]
        );
        assert_eq!(tabs.split_active_key(), Some(&a.key));

        assert!(tabs.step_split(false));
        assert_eq!(tabs.split_active_key(), Some(&c.key), "wraps around");
        assert!(tabs.step_split(true));
        assert_eq!(tabs.split_active_key(), Some(&a.key));

        assert!(tabs.zoom_split(true));
        assert!(!tabs.zoom_split(true));
        tabs.open_split(b.clone(), SplitOpen::Pinned);
        assert!(tabs.is_split_zoomed(), "opening another keeps the width");

        assert_eq!(tabs.close_tab(&b.key), Some(b.key.clone()));
        assert_eq!(tabs.split_active_key(), Some(&a.key));
        assert_eq!(tabs.close_tab(&a.key), Some(a.key));
        assert_eq!(tabs.split_active_key(), Some(&c.key));
        assert_eq!(tabs.close_tab(&c.key), Some(c.key));
        assert!(!tabs.has_split() && !tabs.is_split_shown());
        assert_eq!(tabs.close_tab(&b.key), None);
    }

    #[test]
    fn a_hidden_split_keeps_its_tabs_and_comes_back_when_one_opens() {
        let mut tabs = Tabs::default();
        let (a, b) = (tool("a"), tool("b"));
        assert!(!tabs.is_split_shown());
        tabs.open_split(a.clone(), SplitOpen::Pinned);
        assert!(tabs.is_split_shown());
        tabs.zoom_split(true);
        assert!(tabs.show_split(false));
        assert!(!tabs.is_split_shown() && !tabs.is_split_zoomed());
        let restored = saved_and_restored(&tabs);
        assert!(!restored.is_split_shown() && restored.has_split_key(&a.key));

        assert!(tabs.select_split(&a.key), "it shows again");
        assert!(tabs.is_split_shown() && !tabs.is_split_zoomed());
        tabs.show_split(false);
        tabs.open_split(b.clone(), SplitOpen::Pinned);
        assert!(tabs.is_split_shown());
        assert_eq!(tabs.split_active_key(), Some(&b.key));
    }

    #[test]
    fn split_tabs_move_and_insert_without_duplicating() {
        let mut tabs = Tabs::default();
        let (a, b, c) = (tool("a"), tool("b"), tool("c"));
        for tab in [&a, &b] {
            tabs.open_split(tab.clone(), SplitOpen::Pinned);
        }
        assert!(tabs.move_split(&b.key, 0));
        assert!(!tabs.move_split(&b.key, 0), "same slot reports unchanged");
        assert_eq!(split_keys(&tabs), vec![b.key.clone(), a.key.clone()]);
        assert_eq!(tabs.open_split_at(c.clone(), 1), c.key);
        assert_eq!(tabs.open_split_at(b.clone(), 99), b.key);
        assert_eq!(split_keys(&tabs), vec![c.key, a.key, b.key.clone()]);
        assert_eq!(tabs.split_active_key(), Some(&b.key));
        assert_eq!(split_keys(&saved_and_restored(&tabs)), split_keys(&tabs));
    }

    #[test]
    fn a_preview_is_replaced_until_it_is_pinned() {
        let mut tabs = Tabs::default();
        let a = Tab::file("a.rs", CardKind::Code, None);
        let b = Tab::file("b.rs", CardKind::Code, None);
        assert!(is_passive_preview(&a.key));
        assert!(!is_passive_preview(&tool("changes").key));
        assert!(!is_passive_preview(&Key::Overview));

        tabs.open_split(a.clone(), SplitOpen::Preview);
        tabs.open_split(b.clone(), SplitOpen::Preview);
        assert_eq!(split_keys(&tabs), vec![b.key.clone()]);
        assert!(tabs.is_preview(&b.key));
        assert!(saved_and_restored(&tabs).is_preview(&b.key));

        tabs.open_split(b.clone(), SplitOpen::Pinned);
        assert!(!tabs.is_preview(&b.key));
        tabs.open_split(a.clone(), SplitOpen::Preview);
        assert_eq!(split_keys(&tabs), vec![b.key, a.key]);
    }

    #[test]
    fn navigating_a_tab_to_an_open_one_shows_that_one() {
        let mut tabs = Tabs::default();
        let a = Tab::page("http://localhost:5173/a");
        let b = Tab::page("http://localhost:5173/b");
        tabs.open_split(b.clone(), SplitOpen::Pinned);
        tabs.open_split(a.clone(), SplitOpen::Pinned);
        tabs.went(&a.key, b.clone());
        assert_eq!(split_keys(&tabs), vec![b.key.clone()]);
        assert_eq!(tabs.split_active_key(), Some(&b.key));
    }

    #[test]
    fn threads_share_a_row_and_a_narrow_window_lists_the_rest() {
        let mut bench = Bench::new();
        let root = bench.thread("Fix banner", |_| {});
        let sub_a = bench.thread("Write tests", |s| s.parent = Some(root));
        let sub_b = bench.thread("Check sign-in", |s| s.parent = Some(root));
        let grand = bench.thread("Safari check", |s| s.parent = Some(sub_a));
        for id in [root, sub_a, grand] {
            assert_eq!(root_of(&bench.index, id), root);
        }

        let mut tabs = Tabs::default();
        assert!(tabs.open_subthread(sub_a));
        assert!(!tabs.open_subthread(sub_a), "opens once");
        assert!(tabs.open_subthread(sub_b));
        assert!(tabs.open_subthread(grand));
        assert!(tabs.move_subthread(sub_b, 0));

        let row = thread_row_entries(root, &tabs, |_| true);
        assert_eq!(row, vec![root, sub_b, sub_a, grand]);
        assert_eq!(
            thread_row_entries(root, &tabs, |id| id != sub_a),
            vec![root, sub_b, grand]
        );

        assert_eq!(saved_and_restored(&tabs).subthreads, tabs.subthreads);
        bench.index.threads.remove(&root);
        assert_eq!(root_of(&bench.index, sub_b), sub_b, "its own root");
    }

    #[test]
    fn open_subthreads_are_bounded_and_the_active_one_must_be_open() {
        let ids: Vec<_> = (1..=MOST_OPEN as u64 + 2).map(ThreadId::made_at).collect();
        let mut tabs = Tabs::default();
        for &id in &ids {
            assert!(tabs.open_subthread(id));
        }
        assert_eq!(tabs.subthreads.len(), MOST_OPEN);
        assert!(!tabs.has_subthread(ids[1]) && tabs.has_subthread(ids[2]));

        let (root, sub) = (ThreadId::made_at(99), ids[2]);
        assert!(!tabs.set_active_subthread(Some(ids[0])), "must be open");
        assert!(tabs.set_active_subthread(Some(sub)));
        let restored = saved_and_restored(&tabs);
        assert_eq!(restored.active_subthread_in(root, |_| true), Some(sub));
        assert_eq!(restored.active_subthread_in(root, |_| false), None);

        let mut closed = restored.clone();
        assert!(closed.close_subthread(sub));
        assert_eq!(closed.active_subthread, None);
        let mut pruned = restored;
        assert!(pruned.prune_subthreads(|_| false));
        assert_eq!(pruned.active_subthread, None);
    }

    #[test]
    fn overview_and_space_tabs_are_kept_where_an_older_app_doesnt_look() {
        let mut tabs = Tabs::default();
        let changes = tool("changes");
        tabs.open_split(Tab::overview(), SplitOpen::Pinned);
        tabs.open_split(changes.clone(), SplitOpen::Pinned);
        tabs.open_split(Tab::space(SpacePanel::Brief), SplitOpen::Pinned);
        tabs.zoom_split(true);
        let saved = serde_json::to_value(tabs.kept()).unwrap();
        assert_eq!(saved["split"].as_array().unwrap().len(), 1);
        let restored = serde_json::from_value::<Tabs>(saved).unwrap().restored();
        assert_eq!(split_keys(&restored), split_keys(&tabs));
        assert_eq!(
            restored.split_active_key(),
            Some(&Key::Space(SpacePanel::Brief))
        );
        assert!(restored.is_split_zoomed());

        let mut at_overview = tabs;
        at_overview.select_split(&Key::Overview);
        let restored = saved_and_restored(&at_overview);
        assert_eq!(restored.split_active_key(), Some(&Key::Overview));
    }

    #[test]
    fn the_last_of_several_subthreads_is_still_active_after_a_restart() {
        let (first, second) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let mut tabs = Tabs::default();
        tabs.open_subthread(first);
        tabs.open_subthread(second);
        tabs.set_active_subthread(Some(second));
        assert_eq!(saved_and_restored(&tabs).active_subthread, Some(second));
    }

    #[test]
    fn tabs_opened_or_closed_in_another_window_leave_something_to_show() {
        let mut theirs = Tabs::default();
        theirs.open_split(tool("changes"), SplitOpen::Pinned);
        theirs.open_split(tool("files"), SplitOpen::Pinned);
        let mut ours = Tabs::default();
        assert!(ours.take_from_another_window(theirs.clone()));
        assert_eq!(ours.split_active_key(), Some(&tool("files").key));
        assert!(ours.is_split_shown());

        ours.select_split(&tool("changes").key);
        assert!(!ours.take_from_another_window(theirs.clone()));
        assert_eq!(ours.split_active_key(), Some(&tool("changes").key));

        ours.zoom_split(true);
        theirs.close_tab(&tool("changes").key);
        assert!(ours.take_from_another_window(theirs));
        assert_eq!(ours.split_active_key(), Some(&tool("files").key));
        assert!(ours.is_split_zoomed());

        assert!(ours.take_from_another_window(Tabs::default()));
        ours.open_split(tool("files"), SplitOpen::Pinned);
        assert!(!ours.is_split_zoomed(), "it opens beside the thread again");
    }

    fn main_keys(tabs: &Tabs) -> Vec<Key> {
        tabs.main.iter().map(|tab| tab.key.clone()).collect()
    }

    #[test]
    fn tabs_of_the_main_pane_from_an_older_app_stay_there() {
        let shot = Key::File("/tmp/shot.png".into());
        let old = serde_json::json!({
            "main": [
                {"key": {"picture": "/tmp/shot.png"}, "name": "shot.png", "icon": "image"},
                tool("files"),
            ],
            "main_at": {"picture": "/tmp/shot.png"},
            "split": [tool("changes"), tool("files")],
            "split_at": {"tool": "changes"},
            "space_tabs": [{"panel": "brief", "place": 1, "is_here": false}],
        });
        let moved = serde_json::from_value::<Tabs>(old.clone()).unwrap();
        let moved = moved.restored();
        assert_eq!(split_keys(&moved), vec![tool("changes").key]);
        let brief = Key::Space(SpacePanel::Brief);
        let in_one_pane = vec![shot.clone(), brief, tool("files").key];
        assert_eq!(main_keys(&moved), in_one_pane);
        assert_eq!(moved.main_active_key(), Some(&shot));
        assert_eq!(moved.split_active_key(), Some(&tool("changes").key));
        let unopened = serde_json::from_value::<Tabs>(old).unwrap();
        let kept = serde_json::to_value(&unopened).unwrap();
        let kept = serde_json::from_value::<Tabs>(kept).unwrap();
        assert_eq!(kept, unopened, "a thread nobody opened keeps them too");
        assert_eq!(saved_and_restored(&moved), moved);

        let at_overview = serde_json::json!({ "split": [tool("changes"), tool("files")] });
        let moved = serde_json::from_value::<Tabs>(at_overview).unwrap();
        let mut moved = moved.restored();
        assert!(!moved.is_split_shown(), "no tab was open beside the thread");
        assert!(moved.show_split(true));
        assert_eq!(moved.split_active_key(), Some(&Key::Overview));
        let all = [Key::Overview, tool("changes").key, tool("files").key];
        assert_eq!(split_keys(&moved), all);
        let at_overview = serde_json::json!({ "split": [tool("changes")] });
        let open = serde_json::from_value::<Tabs>(at_overview).unwrap();
        let open = open.restored_from(true);
        assert!(open.is_split_shown(), "the panel was open at Overview");
        assert_eq!(open.split_active_key(), Some(&Key::Overview));

        let missing = serde_json::json!({ "main": [tool("files")], "main_at": {"tool": "gone"} });
        let missing = serde_json::from_value::<Tabs>(missing).unwrap().restored();
        assert_eq!(missing.main_active_key(), None);
    }

    #[test]
    fn a_tab_is_in_one_pane_and_moves_between_them() {
        let (changes, files, terminal) = (tool("changes"), tool("files"), tool("terminal"));
        let mut tabs = Tabs::default();
        tabs.open_split(changes.clone(), SplitOpen::Pinned);
        tabs.open_split(files.clone(), SplitOpen::Preview);

        assert_eq!(tabs.open_main_at(files.clone(), 9), files.key);
        assert_eq!(main_keys(&tabs), vec![files.key.clone()]);
        assert_eq!(split_keys(&tabs), vec![changes.key.clone()]);
        assert!(!tabs.is_preview(&files.key), "a moved tab stays open");
        assert_eq!(tabs.main_active_key(), Some(&files.key));
        assert_eq!(tabs.split_active_key(), Some(&changes.key));
        assert!(tabs.is_split_shown(), "both panes show a tab");

        tabs.open_split(terminal.clone(), SplitOpen::Pinned);
        assert_eq!(
            tabs.main_active_key(),
            Some(&files.key),
            "opening one at the right leaves the main pane alone"
        );
        tabs.show_conversation();
        tabs.open_split(files.clone(), SplitOpen::Pinned);
        assert_eq!(tabs.main_active_key(), Some(&files.key));
        assert!(!tabs.has_split_key(&files.key), "it's never open twice");

        tabs.open_main_at(terminal.clone(), 0);
        assert!(tabs.move_main(&files.key, 0));
        assert!(!tabs.move_main(&files.key, 0));
        assert_eq!(
            main_keys(&tabs),
            vec![files.key.clone(), terminal.key.clone()]
        );
        assert_eq!(saved_and_restored(&tabs), tabs);

        tabs.zoom_split(true);
        assert!(tabs.select_main(&terminal.key));
        assert!(!tabs.is_split_zoomed());
        tabs.open_split_at(terminal.clone(), 0);
        assert_eq!(
            split_keys(&tabs),
            vec![terminal.key.clone(), changes.key.clone()]
        );
        assert_eq!(tabs.main_active_key(), None, "the conversation is back");
        tabs.select_main(&files.key);
        assert_eq!(tabs.close_tab(&files.key), Some(files.key));
        assert_eq!(tabs.main_active_key(), None);
        assert!(!tabs.show_conversation(), "it already shows");
    }

    #[test]
    fn overview_is_there_by_itself_only_while_nothing_else_is() {
        let mut tabs = Tabs::default();
        assert!(!tabs.sync_default_overview(false));
        assert!(tabs.sync_default_overview(true));
        assert!(!tabs.sync_default_overview(true));
        assert_eq!(tabs.split_active_key(), Some(&Key::Overview));
        assert_eq!(tabs.kept(), Tabs::default(), "nobody opened it");
        assert!(tabs.sync_default_overview(false));
        assert!(!tabs.has_split());

        tabs.sync_default_overview(true);
        tabs.open_split(tool("changes"), SplitOpen::Pinned);
        assert!(
            !tabs.sync_default_overview(false),
            "it stays beside Changes"
        );
        assert_eq!(
            split_keys(&saved_and_restored(&tabs)),
            vec![Key::Overview, tool("changes").key]
        );
        tabs.close_tab(&tool("changes").key);
        assert!(!tabs.sync_default_overview(false));
        assert_eq!(tabs.split_active_key(), Some(&Key::Overview));

        tabs.open_main_at(Tab::overview(), 0);
        assert!(!tabs.sync_default_overview(true), "it's in the main pane");
        let restored = saved_and_restored(&tabs);
        assert_eq!(restored.main_active_key(), Some(&Key::Overview));
        assert!(!restored.has_split());

        let mut tabs = Tabs::default();
        tabs.open_main_at(tool("files"), 0);
        tabs.sync_default_overview(true);
        assert!(tabs.show_split(false));
        let mut back = saved_and_restored(&tabs);
        assert!(!back.sync_default_overview(true), "it was hidden");
        assert!(!back.is_split_shown());
    }

    #[test]
    fn a_thread_beside_another_is_kept_where_an_older_app_doesnt_look() {
        let (one, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let mut tabs = Tabs::default();
        tabs.open_subthread(one);
        tabs.open_subthread(other);
        tabs.open_split(tool("git"), SplitOpen::Pinned);
        tabs.open_beside(one, "Fix the tests", 0);
        assert!(!tabs.has_subthread(one), "it's in one place only");
        assert_eq!(tabs.thread_beside(), Some(one));
        let kept = tabs.kept();
        assert_eq!(split_keys(&kept), [Key::Tool("git".into())]);
        let mut back = saved_and_restored(&tabs);
        assert_eq!(
            split_keys(&back),
            [Key::Subthread(one), Key::Tool("git".into())]
        );
        assert_eq!(back.thread_beside(), Some(one));
        assert!(back.prune_subthreads(|thread| thread == other));
        assert_eq!(split_keys(&back), [Key::Tool("git".into())]);
        assert!(back.has_subthread(other));

        back.open_beside(one, "Fix the tests", 0);
        assert!(back.open_subthread(one));
        assert!(!back.has_threads_beside(), "opened as a tab of its own");
    }
}
