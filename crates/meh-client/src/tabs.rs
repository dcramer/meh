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
            | Self::Automation(_) => None,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowTab {
    Thread(ThreadId),
    Item { owner: ThreadId, key: Key },
}

pub fn is_same_row_tab(one: &RowTab, other: &RowTab) -> bool {
    match (one, other) {
        (RowTab::Thread(a), RowTab::Thread(b)) => a == b,
        (RowTab::Item { owner: o1, key: k1 }, RowTab::Item { owner: o2, key: k2 }) => {
            o1 == o2 && is_same_key(k1, k2)
        }
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootUnit {
    Tab(Key),
    Subthread(ThreadId),
}

pub fn is_same_root_unit(one: &RootUnit, other: &RootUnit) -> bool {
    match (one, other) {
        (RootUnit::Tab(a), RootUnit::Tab(b)) => is_same_key(a, b),
        (RootUnit::Subthread(a), RootUnit::Subthread(b)) => a == b,
        _ => false,
    }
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

pub fn row_entries<'a>(
    root: ThreadId,
    root_tabs: &Tabs,
    tabs_of: impl Fn(ThreadId) -> Option<&'a Tabs>,
    valid_subthread: impl Fn(ThreadId) -> bool,
) -> Vec<RowTab> {
    let mut entries = vec![RowTab::Thread(root)];
    for tab in &root_tabs.main {
        entries.push(RowTab::Item {
            owner: root,
            key: tab.key.clone(),
        });
    }
    for sub in &root_tabs.subthreads {
        if sub.thread != root && valid_subthread(sub.thread) {
            entries.push(RowTab::Thread(sub.thread));
            if let Some(sub_tabs) = tabs_of(sub.thread) {
                for tab in &sub_tabs.main {
                    entries.push(RowTab::Item {
                        owner: sub.thread,
                        key: tab.key.clone(),
                    });
                }
            }
        }
    }
    entries
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NarrowTab {
    Thread(ThreadId),
    Overview,
    SplitItem(Key),
    MainItem(Key),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NarrowRow {
    pub tabs: Vec<NarrowTab>,
    pub other_threads: Vec<ThreadId>,
}

pub fn narrow_row_entries(
    root: ThreadId,
    current: ThreadId,
    root_tabs: &Tabs,
    current_tabs: &Tabs,
    valid_subthread: impl Fn(ThreadId) -> bool,
) -> NarrowRow {
    let mut tabs = vec![NarrowTab::Thread(current), NarrowTab::Overview];
    for tab in &current_tabs.split {
        tabs.push(NarrowTab::SplitItem(tab.key.clone()));
    }
    for tab in &current_tabs.main {
        if !current_tabs
            .split
            .iter()
            .any(|s| is_same_key(&s.key, &tab.key))
        {
            tabs.push(NarrowTab::MainItem(tab.key.clone()));
        }
    }
    let mut other_threads = vec![];
    if root != current {
        other_threads.push(root);
    }
    for sub in &root_tabs.subthreads {
        if sub.thread != root
            && sub.thread != current
            && valid_subthread(sub.thread)
            && !other_threads.contains(&sub.thread)
        {
            other_threads.push(sub.thread);
        }
    }
    NarrowRow {
        tabs,
        other_threads,
    }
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

pub fn step_row(entries: &[RowTab], current: &RowTab, forward: bool) -> Option<RowTab> {
    if entries.len() <= 1 {
        return None;
    }
    let pos = entries
        .iter()
        .position(|entry| is_same_row_tab(entry, current))
        .unwrap_or(0);
    let next = if forward {
        (pos + 1) % entries.len()
    } else {
        (pos + entries.len() - 1) % entries.len()
    };
    entries.get(next).cloned()
}

pub const PANE_TAB_MAX: f32 = 160.0;
pub const PANE_TAB_MIN: f32 = 84.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PaneNode {
    Leaf {
        id: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tabs: Vec<Tab>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active: Option<Key>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview: Option<Key>,
    },
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitOpen {
    Preview,
    Pinned,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenedIn {
    Split(Key),
    Main(Key),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneTabLayout {
    pub visible: Vec<usize>,
    pub overflow: Vec<usize>,
    pub shrunk_width: Option<f32>,
}

pub fn layout_pane_tabs(
    available: f32,
    ideal_widths: &[f32],
    active: Option<usize>,
    gap: f32,
    overflow_width: f32,
) -> PaneTabLayout {
    let count = ideal_widths.len();
    if count == 0 {
        return PaneTabLayout {
            visible: vec![],
            overflow: vec![],
            shrunk_width: None,
        };
    }
    let total_gaps = gap * count.saturating_sub(1) as f32;
    let ideal_sum: f32 = ideal_widths
        .iter()
        .map(|w| w.clamp(PANE_TAB_MIN, PANE_TAB_MAX))
        .sum();
    if ideal_sum + total_gaps <= available {
        return PaneTabLayout {
            visible: (0..count).collect(),
            overflow: vec![],
            shrunk_width: None,
        };
    }
    let min_all = count as f32 * PANE_TAB_MIN + total_gaps;
    if min_all <= available {
        let each = ((available - total_gaps) / count as f32).clamp(PANE_TAB_MIN, PANE_TAB_MAX);
        return PaneTabLayout {
            visible: (0..count).collect(),
            overflow: vec![],
            shrunk_width: Some(each),
        };
    }
    let budget = (available - overflow_width - gap).max(0.0);
    let max_fit = (((budget + gap) / (PANE_TAB_MIN + gap)).floor() as usize)
        .max(1)
        .min(count);
    let active = active.filter(|&idx| idx < count);
    let mut visible = Vec::with_capacity(max_fit);
    if let Some(idx) = active {
        visible.push(idx);
    }
    for idx in 0..count {
        if visible.len() >= max_fit {
            break;
        }
        if active != Some(idx) {
            visible.push(idx);
        }
    }
    visible.sort_unstable();
    let overflow: Vec<usize> = (0..count).filter(|idx| !visible.contains(idx)).collect();
    let vis_gaps = gap * visible.len().saturating_sub(1) as f32;
    let each = ((budget - vis_gaps) / visible.len() as f32).clamp(PANE_TAB_MIN, PANE_TAB_MAX);
    PaneTabLayout {
        visible,
        overflow,
        shrunk_width: Some(each),
    }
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub main: Vec<Tab>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split: Vec<Tab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_at: Option<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Key>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub split_zoomed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subthreads: Vec<OpenSubthread>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_at: Option<Key>,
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

    pub fn main_current(&self) -> Option<&Tab> {
        let at = self.main_at.as_ref()?;
        self.main.iter().find(|tab| is_same_key(&tab.key, at))
    }

    pub fn has_main(&self, key: &Key) -> bool {
        self.main.iter().any(|tab| is_same_key(&tab.key, key))
    }

    pub fn has_split_key(&self, key: &Key) -> bool {
        self.split.iter().any(|tab| is_same_key(&tab.key, key))
    }

    pub fn has_any(&self, key: &Key) -> bool {
        self.has_main(key) || self.has_split_key(key)
    }

    pub fn has_split(&self) -> bool {
        !self.split.is_empty()
    }

    pub fn split_active(&self) -> Option<&Tab> {
        let at = self.split_at.as_ref()?;
        self.split.iter().find(|tab| is_same_key(&tab.key, at))
    }

    pub fn split_active_key(&self) -> Option<&Key> {
        self.split_active().map(|tab| &tab.key)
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

    pub fn open_split(&mut self, tab: Tab, mode: SplitOpen) -> OpenedIn {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key)) {
            self.go_home();
        }
        if let Some(existing) = self.main.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            let key = existing.key.clone();
            self.main_at = Some(key.clone());
            self.active_subthread = None;
            return OpenedIn::Main(key);
        }
        if let Some(existing) = self.split.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            let key = existing.key.clone();
            if mode == SplitOpen::Pinned && self.is_preview(&key) {
                self.preview = None;
            }
            self.split_at = Some(key.clone());
            self.main_at = None;
            self.active_subthread = None;
            return OpenedIn::Split(key);
        }
        let key = tab.key.clone();
        match mode {
            SplitOpen::Preview => {
                if let Some(prev) = self.preview.clone()
                    && let Some(pos) = self.split.iter().position(|t| is_same_key(&t.key, &prev))
                {
                    self.split[pos] = tab;
                } else {
                    self.split.push(tab);
                }
                self.preview = Some(key.clone());
            }
            SplitOpen::Pinned => {
                self.split.push(tab);
            }
        }
        self.split_at = Some(key.clone());
        self.main_at = None;
        self.active_subthread = None;
        OpenedIn::Split(key)
    }

    pub fn open_split_at(&mut self, tab: Tab, at: usize) -> Key {
        if self
            .at
            .as_ref()
            .is_some_and(|cur| is_same_key(cur, &tab.key))
        {
            self.go_home();
        }
        if let Some(pos) = self.main.iter().position(|t| is_same_key(&t.key, &tab.key)) {
            self.remove_main_at(pos);
            if self
                .main_at
                .as_ref()
                .is_some_and(|cur| is_same_key(cur, &tab.key))
            {
                self.main_at = None;
            }
        }
        if let Some(pos) = self
            .split
            .iter()
            .position(|t| is_same_key(&t.key, &tab.key))
        {
            let existing = self.split.remove(pos);
            let key = existing.key.clone();
            let dest = at.min(self.split.len());
            self.split.insert(dest, existing);
            self.pin_preview(&key);
            self.split_at = Some(key.clone());
            self.main_at = None;
            self.active_subthread = None;
            return key;
        }
        let key = tab.key.clone();
        let dest = at.min(self.split.len());
        self.split.insert(dest, tab);
        self.pin_preview(&key);
        self.split_at = Some(key.clone());
        self.main_at = None;
        self.active_subthread = None;
        key
    }

    pub fn open_in_split(&mut self, tab: Tab) -> Key {
        if let Some(pos) = self.main.iter().position(|t| is_same_key(&t.key, &tab.key)) {
            self.remove_main_at(pos);
            if self
                .main_at
                .as_ref()
                .is_some_and(|cur| is_same_key(cur, &tab.key))
            {
                self.main_at = None;
            }
        }
        if let Some(existing) = self.split.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            let key = existing.key.clone();
            if self.at.as_ref().is_some_and(|cur| is_same_key(cur, &key)) {
                self.go_home();
            }
            self.pin_preview(&key);
            self.split_at = Some(key.clone());
            self.main_at = None;
            self.active_subthread = None;
            return key;
        }
        let end = self.split.len();
        self.open_split_at(tab, end)
    }

    pub fn move_split(&mut self, key: &Key, to: usize) -> bool {
        let Some(from) = self.split.iter().position(|t| is_same_key(&t.key, key)) else {
            return false;
        };
        let tab = self.split.remove(from);
        let dest = to.min(self.split.len());
        self.split.insert(dest, tab);
        self.pin_preview(key);
        dest != from
    }

    pub fn select_split(&mut self, key: Option<&Key>) -> bool {
        match key {
            None => {
                let changed = self.split_at.take().is_some();
                let main_changed = self.main_at.take().is_some();
                self.active_subthread = None;
                changed || main_changed
            }
            Some(key) => {
                let Some(found) = self.split.iter().find(|t| is_same_key(&t.key, key)) else {
                    return false;
                };
                let next = Some(found.key.clone());
                let changed = self.split_at != next;
                let main_changed = self.main_at.take().is_some();
                self.split_at = next;
                self.active_subthread = None;
                changed || main_changed
            }
        }
    }

    pub fn close_split(&mut self, key: &Key) -> Option<Key> {
        let pos = self.split.iter().position(|t| is_same_key(&t.key, key))?;
        let removed = self.split.remove(pos);
        if self.is_preview(&removed.key) {
            self.preview = None;
        }
        if self
            .split_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, &removed.key))
        {
            self.split_at = pos
                .checked_sub(1)
                .and_then(|prev| self.split.get(prev))
                .or_else(|| self.split.first())
                .map(|tab| tab.key.clone());
        }
        Some(removed.key)
    }

    pub fn move_split_to_main(&mut self, key: &Key) -> Option<Key> {
        let pos = self.split.iter().position(|t| is_same_key(&t.key, key))?;
        let tab = self.split.remove(pos);
        if self.is_preview(&tab.key) {
            self.preview = None;
        }
        if self
            .split_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, &tab.key))
        {
            self.split_at = pos
                .checked_sub(1)
                .and_then(|prev| self.split.get(prev))
                .or_else(|| self.split.first())
                .map(|t| t.key.clone());
        }
        Some(self.open_in_main(tab))
    }

    pub fn move_main_to_split(&mut self, key: &Key, at: Option<usize>) -> Option<Key> {
        let pos = self.main.iter().position(|t| is_same_key(&t.key, key))?;
        let tab = self.remove_main_at(pos);
        if self
            .main_at
            .as_ref()
            .is_some_and(|cur| is_same_key(cur, &tab.key))
        {
            self.main_at = None;
        }
        let dest = at.unwrap_or(self.split.len());
        Some(self.open_split_at(tab, dest))
    }

    pub fn step_split(&mut self, forward: bool) -> bool {
        if self.split.is_empty() {
            return false;
        }
        let total = 1 + self.split.len();
        let current = self
            .split_at
            .as_ref()
            .and_then(|at| self.split.iter().position(|t| is_same_key(&t.key, at)))
            .map_or(0, |idx| idx + 1);
        let next = if forward {
            (current + 1) % total
        } else {
            (current + total - 1) % total
        };
        self.split_at = next.checked_sub(1).map(|idx| self.split[idx].key.clone());
        self.main_at = None;
        self.active_subthread = None;
        true
    }

    pub fn pane_tree(&self, ratio: f32) -> PaneNode {
        let conversation = PaneNode::Leaf {
            id: 0,
            tabs: vec![],
            active: None,
            preview: None,
        };
        if self.main_at.is_some() {
            return PaneNode::Leaf {
                id: 2,
                tabs: self.main.clone(),
                active: self.main_at.clone(),
                preview: None,
            };
        }
        if self.split.is_empty() {
            return conversation;
        }
        let split = PaneNode::Leaf {
            id: 1,
            tabs: self.split.clone(),
            active: self.split_active_key().cloned(),
            preview: self.preview.clone(),
        };
        PaneNode::Split {
            axis: SplitAxis::Horizontal,
            ratio,
            first: Box::new(conversation),
            second: Box::new(split),
        }
    }

    pub fn absorb_legacy_side(&mut self) -> bool {
        let Some(tab) = self.current().cloned() else {
            return false;
        };
        self.go_home();
        if self.has_main(&tab.key) {
            return true;
        }
        if let Some(existing) = self.split.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            if self.split_at.is_none() {
                self.split_at = Some(existing.key.clone());
            }
            return true;
        }
        let key = tab.key.clone();
        self.split.push(tab);
        if self.split_at.is_none() {
            self.split_at = Some(key);
        }
        true
    }

    pub fn open(&mut self, tab: Tab) {
        if let Some(existing) = self.main.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            self.main_at = Some(existing.key.clone());
            self.active_subthread = None;
            return;
        }
        if let Some(existing) = self.split.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            self.split_at = Some(existing.key.clone());
            self.main_at = None;
            self.active_subthread = None;
            return;
        }
        self.at = Some(tab.key.clone());
        self.open = vec![tab];
    }

    pub fn opens_in_main(&self, in_tab: bool, has_room_for_both: bool) -> bool {
        in_tab || !has_room_for_both || self.main_at.is_some()
    }

    pub fn open_in_main(&mut self, tab: Tab) -> Key {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key)) {
            self.go_home();
        }
        if let Some(pos) = self
            .split
            .iter()
            .position(|t| is_same_key(&t.key, &tab.key))
        {
            self.split.remove(pos);
            if self.is_preview(&tab.key) {
                self.preview = None;
            }
            if self
                .split_at
                .as_ref()
                .is_some_and(|cur| is_same_key(cur, &tab.key))
            {
                self.split_at = pos
                    .checked_sub(1)
                    .and_then(|prev| self.split.get(prev))
                    .or_else(|| self.split.first())
                    .map(|t| t.key.clone());
            }
        }
        if let Some(existing) = self.main.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            let key = existing.key.clone();
            self.main_at = Some(key.clone());
            self.active_subthread = None;
            return key;
        }
        let end = self.main.len();
        self.open_in_main_at(tab, end)
    }

    pub fn open_in_main_at(&mut self, tab: Tab, at: usize) -> Key {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key)) {
            self.go_home();
        }
        if let Some(pos) = self
            .split
            .iter()
            .position(|t| is_same_key(&t.key, &tab.key))
        {
            self.split.remove(pos);
            if self.is_preview(&tab.key) {
                self.preview = None;
            }
            if self
                .split_at
                .as_ref()
                .is_some_and(|cur| is_same_key(cur, &tab.key))
            {
                self.split_at = pos
                    .checked_sub(1)
                    .and_then(|prev| self.split.get(prev))
                    .or_else(|| self.split.first())
                    .map(|t| t.key.clone());
            }
        }
        if let Some(pos) = self.main.iter().position(|t| is_same_key(&t.key, &tab.key)) {
            let existing = self.remove_main_at(pos);
            let key = existing.key.clone();
            let dest = at.min(self.main.len());
            self.insert_main_at(dest, existing);
            self.main_at = Some(key.clone());
            self.active_subthread = None;
            return key;
        }
        let key = tab.key.clone();
        let dest = at.min(self.main.len());
        self.insert_main_at(dest, tab);
        self.main_at = Some(key.clone());
        self.active_subthread = None;
        key
    }

    pub fn move_main(&mut self, key: &Key, to: usize) -> bool {
        let Some(from) = self.main.iter().position(|t| is_same_key(&t.key, key)) else {
            return false;
        };
        let tab = self.remove_main_at(from);
        let dest = to.min(self.main.len());
        self.insert_main_at(dest, tab);
        dest != from
    }

    fn insert_main_at(&mut self, dest: usize, tab: Tab) {
        for sub in &mut self.subthreads {
            if sub.place > dest {
                sub.place += 1;
            }
        }
        self.main.insert(dest, tab);
    }

    fn remove_main_at(&mut self, pos: usize) -> Tab {
        let removed = self.main.remove(pos);
        for sub in &mut self.subthreads {
            if sub.place > pos {
                sub.place -= 1;
            }
        }
        removed
    }

    pub fn has_subthread(&self, thread: ThreadId) -> bool {
        self.subthreads.iter().any(|sub| sub.thread == thread)
    }

    pub fn open_subthread(&mut self, thread: ThreadId) -> bool {
        if self.has_subthread(thread) {
            return false;
        }
        self.subthreads.push(OpenSubthread {
            thread,
            place: self.main.len(),
        });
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
        let place = self.main.len();
        for sub in &mut self.subthreads {
            sub.place = place;
        }
        dest != from
    }

    pub fn prune_subthreads(&mut self, keep: impl Fn(ThreadId) -> bool) -> bool {
        let before = self.subthreads.len();
        self.subthreads.retain(|sub| keep(sub.thread));
        let cleared = self.clear_missing_active_subthread();
        self.subthreads.len() != before || cleared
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

    pub fn root_units(&self) -> Vec<RootUnit> {
        let len = self.main.len();
        let mut units = Vec::with_capacity(len + self.subthreads.len());
        for i in 0..=len {
            for sub in &self.subthreads {
                if sub.place.min(len) == i {
                    units.push(RootUnit::Subthread(sub.thread));
                }
            }
            if let Some(tab) = self.main.get(i) {
                units.push(RootUnit::Tab(tab.key.clone()));
            }
        }
        units
    }

    fn apply_root_units(&mut self, units: &[RootUnit]) {
        let mut old_main = std::mem::take(&mut self.main);
        let mut new_main = Vec::with_capacity(old_main.len());
        let mut new_subs = Vec::with_capacity(self.subthreads.len());
        for unit in units {
            match unit {
                RootUnit::Tab(key) => {
                    if let Some(pos) = old_main.iter().position(|t| is_same_key(&t.key, key)) {
                        new_main.push(old_main.remove(pos));
                    }
                }
                RootUnit::Subthread(thread) => {
                    new_subs.push(OpenSubthread {
                        thread: *thread,
                        place: new_main.len(),
                    });
                }
            }
        }
        new_main.extend(old_main);
        self.main = new_main;
        self.subthreads = new_subs;
    }

    pub fn move_root_unit(&mut self, unit: &RootUnit, to: usize) -> bool {
        let mut units = self.root_units();
        let Some(from) = units.iter().position(|it| is_same_root_unit(it, unit)) else {
            return false;
        };
        let item = units.remove(from);
        let dest = to.min(units.len());
        units.insert(dest, item);
        self.apply_root_units(&units);
        dest != from
    }

    pub fn open_in_main_at_unit(&mut self, tab: Tab, unit_pos: usize) -> Key {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key)) {
            self.go_home();
        }
        if let Some(pos) = self
            .split
            .iter()
            .position(|t| is_same_key(&t.key, &tab.key))
        {
            self.split.remove(pos);
            if self.is_preview(&tab.key) {
                self.preview = None;
            }
            if self
                .split_at
                .as_ref()
                .is_some_and(|cur| is_same_key(cur, &tab.key))
            {
                self.split_at = pos
                    .checked_sub(1)
                    .and_then(|prev| self.split.get(prev))
                    .or_else(|| self.split.first())
                    .map(|t| t.key.clone());
            }
        }
        let mut units = self.root_units();
        let key = if let Some(existing) = self.main.iter().find(|t| is_same_key(&t.key, &tab.key)) {
            let key = existing.key.clone();
            units.retain(|it| !is_same_root_unit(it, &RootUnit::Tab(key.clone())));
            key
        } else {
            let key = tab.key.clone();
            self.main.push(tab);
            key
        };
        let dest = unit_pos.min(units.len());
        units.insert(dest, RootUnit::Tab(key.clone()));
        self.apply_root_units(&units);
        self.main_at = Some(key.clone());
        self.active_subthread = None;
        key
    }

    pub fn move_side_to_main(&mut self) -> Option<Key> {
        let tab = self.current()?.clone();
        self.go_home();
        Some(self.open_in_main(tab))
    }

    pub fn move_main_to_side(&mut self, key: &Key) -> Option<Tab> {
        let pos = self.main.iter().position(|t| is_same_key(&t.key, key))?;
        let tab = self.remove_main_at(pos);
        self.at = Some(tab.key.clone());
        self.open = vec![tab.clone()];
        self.main_at = None;
        self.active_subthread = None;
        Some(tab)
    }

    pub fn select_main(&mut self, key: Option<Key>) -> bool {
        match key {
            None => {
                let main_changed = self.main_at.take().is_some();
                let sub_changed = self.active_subthread.take().is_some();
                main_changed || sub_changed
            }
            Some(key) => {
                let Some(found) = self.main.iter().find(|t| is_same_key(&t.key, &key)) else {
                    return false;
                };
                let next = Some(found.key.clone());
                let main_changed = self.main_at != next;
                let sub_changed = self.active_subthread.take().is_some();
                self.main_at = next;
                main_changed || sub_changed
            }
        }
    }

    pub fn close_main(&mut self, key: &Key) -> Option<Key> {
        if let Some(pos) = self.main.iter().position(|t| is_same_key(&t.key, key)) {
            let removed = self.remove_main_at(pos);
            if self
                .main_at
                .as_ref()
                .is_some_and(|at| is_same_key(at, &removed.key))
            {
                self.main_at = None;
            }
            return Some(removed.key);
        }
        None
    }

    pub fn step_main(&mut self, forward: bool) -> bool {
        if self.main.is_empty() {
            return false;
        }
        let total = 1 + self.main.len();
        let current = self
            .main_at
            .as_ref()
            .and_then(|at| self.main.iter().position(|t| is_same_key(&t.key, at)))
            .map_or(0, |idx| idx + 1);
        let next = if forward {
            (current + 1) % total
        } else {
            (current + total - 1) % total
        };
        self.main_at = next.checked_sub(1).map(|idx| self.main[idx].key.clone());
        self.active_subthread = None;
        true
    }

    pub fn go_home(&mut self) {
        self.at = None;
        self.open.clear();
    }

    pub fn went(&mut self, from: &Key, to: Tab) {
        if self.at.as_ref().is_some_and(|at| is_same_key(at, from)) {
            if let Some(existing) = self
                .main
                .iter()
                .find(|t| is_same_key(&t.key, &to.key))
                .map(|t| t.key.clone())
            {
                self.go_home();
                self.main_at = Some(existing);
                self.active_subthread = None;
            } else {
                self.at = Some(to.key.clone());
                self.open = vec![to];
            }
            return;
        }
        if let Some(pos) = self.split.iter().position(|t| is_same_key(&t.key, from)) {
            if self.at.as_ref().is_some_and(|at| is_same_key(at, &to.key)) {
                self.go_home();
            }
            let was_active = self
                .split_at
                .as_ref()
                .is_some_and(|at| is_same_key(at, from));
            if let Some(existing) = self.main.iter().find(|t| is_same_key(&t.key, &to.key)) {
                let keep = existing.key.clone();
                if self.is_preview(from) {
                    self.preview = None;
                }
                self.split.remove(pos);
                if was_active {
                    self.split_at = pos
                        .checked_sub(1)
                        .and_then(|p| self.split.get(p))
                        .or_else(|| self.split.first())
                        .map(|t| t.key.clone());
                    self.main_at = Some(keep);
                    self.active_subthread = None;
                }
                return;
            }
            if let Some(other) = self
                .split
                .iter()
                .position(|t| is_same_key(&t.key, &to.key))
                .filter(|other| *other != pos)
            {
                let keep = self.split[other].key.clone();
                if self.is_preview(from) {
                    self.preview = None;
                }
                self.split.remove(pos);
                if was_active {
                    self.split_at = Some(keep);
                    self.active_subthread = None;
                }
            } else {
                let new_key = to.key.clone();
                if self.is_preview(from) {
                    self.preview = Some(new_key.clone());
                }
                self.split[pos] = to;
                if was_active {
                    self.split_at = Some(new_key);
                    self.active_subthread = None;
                }
            }
            return;
        }
        let Some(pos) = self.main.iter().position(|t| is_same_key(&t.key, from)) else {
            return;
        };
        if self.at.as_ref().is_some_and(|at| is_same_key(at, &to.key)) {
            self.go_home();
        }
        let was_active = self
            .main_at
            .as_ref()
            .is_some_and(|at| is_same_key(at, from));
        if let Some(other) = self
            .main
            .iter()
            .position(|t| is_same_key(&t.key, &to.key))
            .filter(|other| *other != pos)
        {
            let keep = self.main[other].key.clone();
            self.remove_main_at(pos);
            if was_active {
                self.main_at = Some(keep);
                self.active_subthread = None;
            }
        } else {
            let new_key = to.key.clone();
            self.main[pos] = to;
            if was_active {
                self.main_at = Some(new_key);
                self.active_subthread = None;
            }
        }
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
            if self.has_any(&key) {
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

    pub fn arrive(&mut self, newest_first: &[ShownItem]) -> Vec<Key> {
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
        let mut again = vec![];
        for tab in new {
            let mut matched = false;
            if let Some(current) = self.open.first_mut()
                && self.at.as_ref() == Some(&current.key)
                && current.is_an_earlier(&tab)
            {
                let old = current.key.clone();
                if matches!(current.key, Key::Page(_)) {
                    (current.name, current.icon) = (tab.name.clone(), tab.icon.clone());
                } else {
                    self.at = Some(tab.key.clone());
                    *current = tab.clone();
                }
                again.push(old);
                matched = true;
            }
            if !matched
                && let Some(pos) = self.split.iter().position(|open| open.is_an_earlier(&tab))
            {
                let old = self.split[pos].key.clone();
                if matches!(old, Key::Page(_)) {
                    (self.split[pos].name, self.split[pos].icon) =
                        (tab.name.clone(), tab.icon.clone());
                } else {
                    let already_elsewhere = self
                        .split
                        .iter()
                        .enumerate()
                        .any(|(i, t)| i != pos && is_same_key(&t.key, &tab.key))
                        || self.main.iter().any(|t| is_same_key(&t.key, &tab.key));
                    if already_elsewhere {
                        self.split.remove(pos);
                        if self.split_at.as_ref() == Some(&old) {
                            self.split_at = self.split.first().map(|t| t.key.clone());
                        }
                        if self.preview.as_ref().is_some_and(|p| is_same_key(p, &old)) {
                            self.preview = None;
                        }
                    } else {
                        if self.split_at.as_ref() == Some(&old) {
                            self.split_at = Some(tab.key.clone());
                        }
                        if self.preview.as_ref().is_some_and(|p| is_same_key(p, &old)) {
                            self.preview = Some(tab.key.clone());
                        }
                        self.split[pos] = tab.clone();
                    }
                }
                again.push(old);
                matched = true;
            }
            if !matched
                && let Some(pos) = self.main.iter().position(|open| open.is_an_earlier(&tab))
            {
                let old = self.main[pos].key.clone();
                if matches!(old, Key::Page(_)) {
                    (self.main[pos].name, self.main[pos].icon) =
                        (tab.name.clone(), tab.icon.clone());
                } else {
                    let already_elsewhere = self
                        .main
                        .iter()
                        .enumerate()
                        .any(|(i, t)| i != pos && is_same_key(&t.key, &tab.key))
                        || self.split.iter().any(|t| is_same_key(&t.key, &tab.key));
                    if already_elsewhere {
                        self.remove_main_at(pos);
                        if self.main_at.as_ref() == Some(&old) {
                            self.main_at = self
                                .main
                                .iter()
                                .find(|t| is_same_key(&t.key, &tab.key))
                                .map(|t| t.key.clone());
                        }
                    } else {
                        if self.main_at.as_ref() == Some(&old) {
                            self.main_at = Some(tab.key.clone());
                        }
                        self.main[pos] = tab.clone();
                    }
                }
                again.push(old);
                matched = true;
            }
            if !matched && matches!(tab.key, Key::Page(_)) {
                again.push(tab.key);
            }
        }
        again
    }

    pub fn kept(&self) -> Self {
        let mut main = Vec::with_capacity(self.main.len());
        let mut split = Vec::with_capacity(self.split.len());
        let mut subthreads = Vec::with_capacity(self.subthreads.len());
        let mut space_tabs = vec![];
        let mut artifact_tabs = vec![];
        let mut automation_tabs = vec![];
        for (idx, tab) in self.split.iter().enumerate() {
            match tab.key {
                Key::Things => {}
                Key::Space(panel) => {
                    space_tabs.push(KeptSpaceTab {
                        panel,
                        place: Some(idx),
                        is_here: self.split_at == Some(Key::Space(panel)),
                        is_preview: self.is_preview(&Key::Space(panel)),
                        in_split: true,
                    });
                }
                Key::Artifact(id) => {
                    artifact_tabs.push(KeptArtifactTab {
                        id,
                        name: tab.name.clone(),
                        icon: tab.icon.clone(),
                        place: Some(idx),
                        is_here: self.split_at == Some(Key::Artifact(id)),
                        is_preview: self.is_preview(&Key::Artifact(id)),
                        in_split: true,
                    });
                }
                Key::Automation(id) => {
                    automation_tabs.push(KeptAutomationTab {
                        id,
                        name: tab.name.clone(),
                        place: Some(idx),
                        is_here: self.split_at == Some(Key::Automation(id)),
                        is_preview: self.is_preview(&Key::Automation(id)),
                        in_split: true,
                    });
                }
                _ => split.push(tab.clone()),
            }
        }
        for unit in self.root_units() {
            match unit {
                RootUnit::Tab(Key::Space(panel)) => {
                    let place = Some(
                        main.len()
                            + subthreads.len()
                            + space_tabs.iter().filter(|it| !it.in_split).count()
                            + artifact_tabs.iter().filter(|it| !it.in_split).count()
                            + automation_tabs.iter().filter(|it| !it.in_split).count(),
                    );
                    let is_here = self.main_at == Some(Key::Space(panel));
                    space_tabs.push(KeptSpaceTab {
                        panel,
                        place,
                        is_here,
                        is_preview: false,
                        in_split: false,
                    });
                }
                RootUnit::Tab(Key::Artifact(id)) => {
                    let place = Some(
                        main.len()
                            + subthreads.len()
                            + space_tabs.iter().filter(|it| !it.in_split).count()
                            + artifact_tabs.iter().filter(|it| !it.in_split).count()
                            + automation_tabs.iter().filter(|it| !it.in_split).count(),
                    );
                    let is_here = self.main_at == Some(Key::Artifact(id));
                    if let Some(tab) = self.main.iter().find(|t| t.key == Key::Artifact(id)) {
                        artifact_tabs.push(KeptArtifactTab {
                            id,
                            name: tab.name.clone(),
                            icon: tab.icon.clone(),
                            place,
                            is_here,
                            is_preview: false,
                            in_split: false,
                        });
                    }
                }
                RootUnit::Tab(Key::Automation(id)) => {
                    let place = Some(
                        main.len()
                            + subthreads.len()
                            + space_tabs.iter().filter(|it| !it.in_split).count()
                            + artifact_tabs.iter().filter(|it| !it.in_split).count()
                            + automation_tabs.iter().filter(|it| !it.in_split).count(),
                    );
                    let is_here = self.main_at == Some(Key::Automation(id));
                    if let Some(tab) = self.main.iter().find(|t| t.key == Key::Automation(id)) {
                        automation_tabs.push(KeptAutomationTab {
                            id,
                            name: tab.name.clone(),
                            place,
                            is_here,
                            is_preview: false,
                            in_split: false,
                        });
                    }
                }
                RootUnit::Tab(key) => {
                    if key != Key::Things
                        && let Some(tab) = self.main.iter().find(|t| is_same_key(&t.key, &key))
                    {
                        main.push(tab.clone());
                    }
                }
                RootUnit::Subthread(thread) => {
                    subthreads.push(OpenSubthread {
                        thread,
                        place: main.len(),
                    });
                }
            }
        }
        let active_subthread = self
            .active_subthread
            .filter(|sub| subthreads.iter().any(|open| open.thread == *sub));
        let main_at = self.main_at.as_ref().and_then(|at| {
            main.iter()
                .find(|t| is_same_key(&t.key, at))
                .map(|t| t.key.clone())
        });
        let split_at = self.split_at.as_ref().and_then(|at| {
            split
                .iter()
                .find(|t| is_same_key(&t.key, at))
                .map(|t| t.key.clone())
        });
        let preview = self.preview.as_ref().and_then(|key| {
            split
                .iter()
                .find(|t| is_same_key(&t.key, key))
                .map(|t| t.key.clone())
        });
        let mut kept = Self {
            looked: self.looked,
            tried: self.tried,
            met: self.met.clone(),
            main,
            split,
            split_at,
            preview,
            split_zoomed: false,
            subthreads,
            main_at,
            active_subthread,
            space_tabs,
            artifact_tabs,
            automation_tabs,
            ..Self::default()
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

    pub fn restored(mut self) -> Self {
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
        let old_main = std::mem::take(&mut self.main);
        let old_subs = std::mem::take(&mut self.subthreads);
        let old_len = old_main.len();
        let mut main = vec![];
        let mut subthreads: Vec<OpenSubthread> = vec![];
        for i in 0..=old_len {
            for sub in &old_subs {
                if sub.place.min(old_len) == i
                    && !subthreads.iter().any(|kept| kept.thread == sub.thread)
                {
                    subthreads.push(OpenSubthread {
                        thread: sub.thread,
                        place: main.len(),
                    });
                }
            }
            if let Some(mut tab) = old_main.get(i).cloned() {
                if let Key::Picture(path) = &tab.key {
                    tab.key = Key::File(path.clone());
                }
                if tab.key == Key::Things {
                    continue;
                }
                if self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key)) {
                    continue;
                }
                if !main
                    .iter()
                    .any(|kept: &Tab| is_same_key(&kept.key, &tab.key))
                {
                    main.push(tab);
                }
            }
        }
        let mut split = vec![];
        for mut tab in std::mem::take(&mut self.split) {
            if let Key::Picture(path) = &tab.key {
                tab.key = Key::File(path.clone());
            }
            if tab.key == Key::Things {
                continue;
            }
            if self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key))
                || main.iter().any(|kept| is_same_key(&kept.key, &tab.key))
                || split
                    .iter()
                    .any(|kept: &Tab| is_same_key(&kept.key, &tab.key))
            {
                continue;
            }
            split.push(tab);
        }
        self.main = main;
        self.split = split;
        self.subthreads = subthreads;
        let (mut main_at, mut split_at, active_subthread) = (
            self.main_at.take(),
            self.split_at.take(),
            self.active_subthread,
        );
        let mut preview = self.preview.take();
        let space_tabs = std::mem::take(&mut self.space_tabs);
        let mut split_spaces: Vec<KeptSpaceTab> = space_tabs
            .iter()
            .filter(|its| its.in_split)
            .cloned()
            .collect();
        split_spaces.sort_by_key(|its| its.place.unwrap_or(usize::MAX));
        for its in split_spaces {
            let tab = Tab::space(its.panel);
            if self.has_any(&tab.key)
                || self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key))
            {
                continue;
            }
            let key = tab.key.clone();
            let dest = its.place.unwrap_or(self.split.len()).min(self.split.len());
            self.split.insert(dest, tab);
            if its.is_here {
                split_at = Some(key.clone());
            }
            if its.is_preview {
                preview = Some(key);
            }
        }
        for its in space_tabs.into_iter().filter(|its| !its.in_split) {
            let tab = Tab::space(its.panel);
            match its.place {
                Some(place) => {
                    let key = self.open_in_main_at_unit(tab, place);
                    if its.is_here {
                        main_at = Some(key.clone());
                    }
                }
                None if !self.has_any(&tab.key) => self.open(tab),
                None => {}
            }
        }
        let artifact_tabs = std::mem::take(&mut self.artifact_tabs);
        let mut split_artifacts: Vec<KeptArtifactTab> = artifact_tabs
            .iter()
            .filter(|its| its.in_split)
            .cloned()
            .collect();
        split_artifacts.sort_by_key(|its| its.place.unwrap_or(usize::MAX));
        for its in split_artifacts {
            let tab = Tab::new(Key::Artifact(its.id), its.name, its.icon);
            if self.has_any(&tab.key)
                || self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key))
            {
                continue;
            }
            let key = tab.key.clone();
            let dest = its.place.unwrap_or(self.split.len()).min(self.split.len());
            self.split.insert(dest, tab);
            if its.is_here {
                split_at = Some(key.clone());
            }
            if its.is_preview {
                preview = Some(key);
            }
        }
        for its in artifact_tabs.into_iter().filter(|its| !its.in_split) {
            let tab = Tab::new(Key::Artifact(its.id), its.name, its.icon);
            match its.place {
                Some(place) => {
                    let key = self.open_in_main_at_unit(tab, place);
                    if its.is_here {
                        main_at = Some(key.clone());
                    }
                }
                None if !self.has_any(&tab.key) => self.open(tab),
                None => {}
            }
        }
        let automation_tabs = std::mem::take(&mut self.automation_tabs);
        let mut split_automations: Vec<KeptAutomationTab> = automation_tabs
            .iter()
            .filter(|its| its.in_split)
            .cloned()
            .collect();
        split_automations.sort_by_key(|its| its.place.unwrap_or(usize::MAX));
        for its in split_automations {
            let tab = Tab::new(Key::Automation(its.id), its.name, "clock");
            if self.has_any(&tab.key)
                || self.at.as_ref().is_some_and(|at| is_same_key(at, &tab.key))
            {
                continue;
            }
            let key = tab.key.clone();
            let dest = its.place.unwrap_or(self.split.len()).min(self.split.len());
            self.split.insert(dest, tab);
            if its.is_here {
                split_at = Some(key.clone());
            }
            if its.is_preview {
                preview = Some(key);
            }
        }
        for its in automation_tabs.into_iter().filter(|its| !its.in_split) {
            let tab = Tab::new(Key::Automation(its.id), its.name, "clock");
            match its.place {
                Some(place) => {
                    let key = self.open_in_main_at_unit(tab, place);
                    if its.is_here {
                        main_at = Some(key.clone());
                    }
                }
                None if !self.has_any(&tab.key) => self.open(tab),
                None => {}
            }
        }
        self.split_zoomed = false;
        self.active_subthread =
            active_subthread.filter(|sub| self.subthreads.iter().any(|open| open.thread == *sub));
        self.main_at = main_at.as_ref().and_then(|at| {
            self.main
                .iter()
                .find(|tab| is_same_key(&tab.key, at))
                .map(|tab| tab.key.clone())
        });
        self.split_at = split_at.as_ref().and_then(|at| {
            self.split
                .iter()
                .find(|tab| is_same_key(&tab.key, at))
                .map(|tab| tab.key.clone())
        });
        self.preview = preview.and_then(|key| {
            self.split
                .iter()
                .find(|tab| is_same_key(&tab.key, &key))
                .map(|tab| tab.key.clone())
        });
        self
    }

    pub fn tries(&mut self, tab: Tab, since: u64) {
        if let Some(open) = self.open.first_mut()
            && open.key == tab.key
        {
            (open.name, open.icon) = (tab.name.clone(), tab.icon.clone());
        }
        if let Some(open) = self.split.iter_mut().find(|open| open.key == tab.key) {
            (open.name, open.icon) = (tab.name.clone(), tab.icon.clone());
        }
        if let Some(open) = self.main.iter_mut().find(|open| open.key == tab.key) {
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
        for tab in self.split.iter_mut().chain(self.main.iter_mut()) {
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
    fn a_spaces_own_tabs_are_kept_where_an_older_app_doesnt_look() {
        let mut tabs = Tabs::default();
        tabs.open_in_main(Tab::space(SpacePanel::Brief));
        tabs.open_subthread(ThreadId::made_at(1));
        tabs.open_in_main(Tab::page("http://localhost:3000/"));
        tabs.open_in_main(Tab::space(SpacePanel::Settings));
        tabs.select_main(None);
        tabs.open(Tab::space(SpacePanel::Memory));
        let kept = serde_json::to_value(tabs.kept()).unwrap();
        let known = |of: &str| kept[of].to_string();
        for of in ["open", "main", "at", "main_at", "kept_tabs"] {
            assert!(!known(of).contains("space"), "{of}: {}", known(of));
        }
        let read: Tabs = serde_json::from_value(kept).unwrap();
        let restored = read.restored();
        assert_eq!(restored.root_units(), tabs.root_units());
        assert_eq!(restored.at, Some(Key::Space(SpacePanel::Memory)));
        assert_eq!(restored.main_at, None);

        tabs.select_main(Some(Key::Space(SpacePanel::Brief)));
        let kept = serde_json::to_value(tabs.kept()).unwrap();
        assert!(kept.get("main_at").is_none(), "{kept}");
        let read: Tabs = serde_json::from_value(kept).unwrap();
        let restored = read.restored();
        assert_eq!(restored.main_at, Some(Key::Space(SpacePanel::Brief)));
    }

    #[test]
    fn artifact_tabs_restore_without_breaking_older_clients() {
        let id_split = ArtifactId::made_at(10);
        let id_main = ArtifactId::made_at(11);
        let mut tabs = Tabs::default();
        tabs.open_in_main(Tab::new(Key::Artifact(id_main), "City Map", "map"));
        tabs.open_in_split(Tab::new(
            Key::Artifact(id_split),
            "Resources",
            "layout-grid",
        ));
        tabs.select_main(Some(Key::Artifact(id_main)));
        let kept = serde_json::to_value(tabs.kept()).unwrap();
        let known = |of: &str| kept[of].to_string();
        for of in [
            "open",
            "main",
            "split",
            "at",
            "main_at",
            "split_at",
            "preview",
            "kept_tabs",
        ] {
            assert!(!known(of).contains("artifact"), "{of}: {}", known(of));
        }
        let restored = serde_json::from_value::<Tabs>(kept).unwrap().restored();
        assert_eq!(restored.main_at, Some(Key::Artifact(id_main)));
        assert_eq!(restored.split_at, Some(Key::Artifact(id_split)));
        assert!(restored.has_split_key(&Key::Artifact(id_split)));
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
        assert!(tabs.main.is_empty());

        tabs.open_in_main(Tab::new(Key::Artifact(art), "City Map", "map"));
        assert!(tabs.split.is_empty());
        assert_eq!(tabs.main.len(), 1);

        assert_eq!(
            tabs.open_split(
                Tab::new(Key::Artifact(art), "City Map", "map"),
                SplitOpen::Pinned
            ),
            OpenedIn::Main(Key::Artifact(art))
        );
        assert!(tabs.split.is_empty());
        assert_eq!(tabs.main.len(), 1);

        tabs.open_in_split(Tab::new(Key::Artifact(art), "City Map", "map"));
        assert!(tabs.main.is_empty());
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
        file_tabs.open_in_main(Tab::file("maps/build-map.html", CardKind::Code, None));
        assert!(file_tabs.split.is_empty());
        assert_eq!(file_tabs.main.len(), 1);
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

        tabs.open_in_main(Tab::screen(&on("b", "Docs")));
        assert_eq!(tabs.shows(&[on("b", "Docs v2")]), vec![key("a")]);
        assert_eq!(tabs.main[0].name, "Docs v2");
        assert_eq!(tabs.shows(&[]), vec![key("a"), key("b")]);
        assert!(
            tabs.has_main(&key("b")),
            "caller closes the tab so UI state and cards refresh together"
        );
    }

    #[test]
    fn a_thing_opens_at_the_side_only_from_the_conversation() {
        let mut tabs = Tabs::default();
        assert!(!tabs.opens_in_main(false, true));
        assert!(tabs.opens_in_main(true, true), "a new tab was asked for");
        assert!(tabs.opens_in_main(false, false), "no room for a side panel");

        tabs.open_in_main(tool("changes"));
        assert!(tabs.opens_in_main(false, true), "a tab has no side panel");
        tabs.select_main(None);
        assert!(!tabs.opens_in_main(false, true));
    }

    #[test]
    fn main_tabs_enforce_single_location_cycle_close_and_persist() {
        let mut tabs = Tabs::default();
        let changes = tool("changes");
        let files = tool("files");
        let term = tool("terminal");

        tabs.open(changes.clone());
        assert_eq!(tabs.at, Some(changes.key.clone()));
        assert!(tabs.main.is_empty());

        let moved = tabs.move_side_to_main();
        assert_eq!(moved, Some(changes.key.clone()));
        assert_eq!(tabs.at, None, "side panel went back to overview");
        assert_eq!(tabs.main_at, Some(changes.key.clone()));

        tabs.open(changes.clone());
        assert_eq!(
            tabs.at, None,
            "clicking an open main tab focuses it, never duplicates at side"
        );
        assert_eq!(tabs.main_at, Some(changes.key.clone()));

        tabs.open(files.clone());
        assert_eq!(tabs.at, Some(files.key.clone()));
        tabs.open_in_main(term.clone());
        assert_eq!(tabs.main.len(), 2);
        assert_eq!(tabs.main_at, Some(term.key.clone()));

        assert!(tabs.step_main(true));
        assert_eq!(tabs.main_at, None, "wraps to conversation");
        assert!(tabs.step_main(true));
        assert_eq!(tabs.main_at, Some(changes.key.clone()));
        assert!(tabs.step_main(false));
        assert_eq!(tabs.main_at, None);

        tabs.select_main(Some(term.key.clone()));
        assert_eq!(tabs.close_main(&term.key), Some(term.key.clone()));
        assert_eq!(
            tabs.main_at, None,
            "closing a full-width top tab returns to its owning thread"
        );
        assert_eq!(tabs.close_main(&changes.key), Some(changes.key.clone()));
        assert_eq!(tabs.main_at, None);

        tabs.open_in_main(term.clone());
        let saved = serde_json::to_value(tabs.kept()).unwrap();
        let restored = serde_json::from_value::<Tabs>(saved).unwrap().restored();
        assert_eq!(restored.main.len(), 1);
        assert_eq!(restored.main[0].key, term.key);
        assert_eq!(
            restored.main_at,
            Some(term.key),
            "reopening a thread restores its active tab"
        );
        assert_eq!(restored.at, Some(files.key));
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
    fn move_insert_and_return_tabs_keep_order_and_single_location() {
        let mut tabs = Tabs::default();
        let changes = tool("changes");
        let files = tool("files");
        let term = tool("terminal");
        let page = Tab::page("http://localhost:5173");

        tabs.open_in_main(changes.clone());
        tabs.open_in_main(files.clone());
        tabs.open_in_main(term.clone());
        tabs.select_main(None);

        let keys =
            |tabs: &Tabs| -> Vec<Key> { tabs.main.iter().map(|tab| tab.key.clone()).collect() };

        assert!(tabs.move_main(&term.key, 0));
        assert_eq!(
            keys(&tabs),
            vec![term.key.clone(), changes.key.clone(), files.key.clone()]
        );
        assert_eq!(
            tabs.main_at, None,
            "reordering keeps current tab selection unchanged"
        );

        assert!(!tabs.move_main(&term.key, 0), "same slot reports unchanged");
        assert!(tabs.move_main(&term.key, 99), "clamps to end");
        assert_eq!(
            keys(&tabs),
            vec![changes.key.clone(), files.key.clone(), term.key.clone()]
        );

        tabs.open(page.clone());
        assert_eq!(tabs.at, Some(page.key.clone()));
        assert_eq!(tabs.open_in_main_at(page.clone(), 1), page.key);
        assert_eq!(tabs.at, None, "leaves side panel when dragged to tabs");
        assert_eq!(tabs.main_at, Some(page.key.clone()));
        assert_eq!(
            keys(&tabs),
            vec![
                changes.key.clone(),
                page.key.clone(),
                files.key.clone(),
                term.key.clone()
            ]
        );

        assert_eq!(
            tabs.open_in_main_at(term.clone(), 0),
            term.key,
            "dragging an already-open tab from overview moves and selects it without duplicating"
        );
        assert_eq!(
            keys(&tabs),
            vec![
                term.key.clone(),
                changes.key.clone(),
                page.key.clone(),
                files.key.clone()
            ]
        );
        assert_eq!(tabs.main_at, Some(term.key.clone()));

        let moved = tabs.move_main_to_side(&page.key);
        assert_eq!(moved.map(|tab| tab.key), Some(page.key.clone()));
        assert_eq!(tabs.at, Some(page.key.clone()));
        assert_eq!(tabs.main_at, None);
        assert_eq!(
            keys(&tabs),
            vec![term.key.clone(), changes.key.clone(), files.key.clone()]
        );

        let saved = serde_json::to_value(tabs.kept()).unwrap();
        let restored = serde_json::from_value::<Tabs>(saved).unwrap().restored();
        assert_eq!(
            keys(&restored),
            vec![term.key.clone(), changes.key.clone(), files.key.clone()],
            "reordered tab order persists"
        );
        assert_eq!(restored.at, Some(page.key));
    }

    #[test]
    fn open_in_main_keeps_existing_position_when_already_open() {
        let mut tabs = Tabs::default();
        let a = tool("a");
        let b = tool("b");
        tabs.open_in_main(a.clone());
        tabs.open_in_main(b.clone());
        tabs.open_in_main(a.clone());
        assert_eq!(
            tabs.main.iter().map(|t| t.key.clone()).collect::<Vec<_>>(),
            vec![a.key.clone(), b.key.clone()]
        );
        assert_eq!(tabs.main_at, Some(a.key));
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
    fn subthread_tabs_interleave_move_step_and_stay_compatible_with_old_prefs() {
        let mut bench = Bench::new();
        let main_id = bench.thread("Fix banner", |_| {});
        let sub_a = bench.thread("Write tests", |s| s.parent = Some(main_id));
        let sub_b = bench.thread("Check sign-in", |s| s.parent = Some(main_id));
        let grand = bench.thread("Safari check", |s| s.parent = Some(sub_a));

        assert_eq!(root_of(&bench.index, main_id), main_id);
        assert_eq!(root_of(&bench.index, sub_a), main_id);
        assert_eq!(root_of(&bench.index, grand), main_id);

        let mut root_tabs = Tabs::default();
        let changes = tool("changes");
        let files = tool("files");
        root_tabs.open_in_main(changes.clone());
        assert!(root_tabs.open_subthread(sub_a));
        assert!(!root_tabs.open_subthread(sub_a), "opens once");
        root_tabs.open_in_main(files.clone());
        assert!(root_tabs.open_subthread(sub_b));
        assert!(root_tabs.open_subthread(grand));

        let mut sub_a_tabs = Tabs::default();
        let sub_file = tool("terminal");
        sub_a_tabs.open_in_main(sub_file.clone());

        let entries = row_entries(
            main_id,
            &root_tabs,
            |id| (id == sub_a).then_some(&sub_a_tabs),
            |id| bench.index.threads.contains_key(&id) && root_of(&bench.index, id) == main_id,
        );
        assert_eq!(
            entries,
            vec![
                RowTab::Thread(main_id),
                RowTab::Item {
                    owner: main_id,
                    key: changes.key.clone(),
                },
                RowTab::Item {
                    owner: main_id,
                    key: files.key.clone(),
                },
                RowTab::Thread(sub_a),
                RowTab::Item {
                    owner: sub_a,
                    key: sub_file.key.clone(),
                },
                RowTab::Thread(sub_b),
                RowTab::Thread(grand),
            ]
        );

        assert_eq!(
            step_row(&entries, &RowTab::Thread(sub_a), true),
            Some(RowTab::Item {
                owner: sub_a,
                key: sub_file.key.clone(),
            })
        );
        assert_eq!(
            step_row(&entries, &RowTab::Thread(main_id), false),
            Some(RowTab::Thread(grand))
        );

        assert!(root_tabs.move_root_unit(&RootUnit::Subthread(sub_b), 0));
        let after_move = row_entries(
            main_id,
            &root_tabs,
            |id| (id == sub_a).then_some(&sub_a_tabs),
            |id| bench.index.threads.contains_key(&id) && root_of(&bench.index, id) == main_id,
        );
        assert_eq!(
            after_move,
            vec![
                RowTab::Thread(main_id),
                RowTab::Item {
                    owner: main_id,
                    key: changes.key.clone(),
                },
                RowTab::Item {
                    owner: main_id,
                    key: files.key.clone(),
                },
                RowTab::Thread(sub_b),
                RowTab::Thread(sub_a),
                RowTab::Item {
                    owner: sub_a,
                    key: sub_file.key.clone(),
                },
                RowTab::Thread(grand),
            ],
            "each thread's full-width tabs stay contiguously grouped right after it"
        );

        assert!(root_tabs.close_subthread(sub_a));
        let after_close = row_entries(
            main_id,
            &root_tabs,
            |id| (id == sub_a).then_some(&sub_a_tabs),
            |id| bench.index.threads.contains_key(&id) && root_of(&bench.index, id) == main_id,
        );
        assert!(!after_close.contains(&RowTab::Thread(sub_a)));
        assert!(!after_close.contains(&RowTab::Item {
            owner: sub_a,
            key: sub_file.key,
        }));

        bench.index.threads.remove(&main_id);
        assert_eq!(
            root_of(&bench.index, sub_b),
            sub_b,
            "orphaned subthread becomes its own root tab"
        );

        let saved_json = serde_json::to_value(root_tabs.kept()).unwrap();
        let restored = serde_json::from_value::<Tabs>(saved_json.clone())
            .unwrap()
            .restored();
        assert_eq!(restored.subthreads, root_tabs.subthreads);

        let old_json = serde_json::json!({
            "open": [],
            "at": null,
            "main": [changes]
        });
        let from_old = serde_json::from_value::<Tabs>(old_json).unwrap();
        assert!(from_old.subthreads.is_empty());

        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct PreviousTabsShape {
            open: Vec<Tab>,
            at: Option<Key>,
            main: Vec<Tab>,
        }
        let read_by_older = serde_json::from_value::<PreviousTabsShape>(saved_json).unwrap();
        assert_eq!(read_by_older.main.len(), 2);
        assert!(read_by_older.open.is_empty());
        assert!(read_by_older.at.is_none());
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
        let again = tabs.arrive(&all);
        assert_eq!(names(&tabs), ["changes"]);
        assert_eq!(tabs.at, Some(Key::Tool("changes".into())));
        assert_eq!(again, [Key::Page(DOCS.into())]);

        let mut events = vec![drawing(2, "Tray icon"), drawing(3, "Logo")];
        let mut tabs = Tabs::default();
        tabs.open(Tab::thing(&things(&events)[1]));
        tabs.arrive(&things(&events));
        events.push(drawing(7, "Tray icon"));
        let again = tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Tray icon"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 7, index: 0 }));
        assert_eq!(again, [Key::Block { seq: 2, index: 0 }]);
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
        tabs.arrive(&things(&events));
        events.push(drawing(4, "Logo"));
        tabs.arrive(&things(&events));
        assert_eq!(names(&tabs), ["Logo"]);
        assert_eq!(tabs.at, Some(Key::Block { seq: 2, index: 0 }));

        events.push(shown(6, "Logo", "image/png"));
        let again = tabs.arrive(&things(&events));
        assert_eq!(tabs.at, Some(Key::Block { seq: 6, index: 0 }));
        assert_eq!(again, [Key::Block { seq: 2, index: 0 }]);

        let mut page_tabs = Tabs::default();
        page_tabs.open(Tab::page("http://localhost:5173"));
        let again = page_tabs.arrive(&things(&[page(3, "http://localhost:5173/", "Docs")]));
        assert_eq!(
            page_tabs.at,
            Some(Key::Page("http://localhost:5173".into())),
            "equivalent URL keeps its cached preview key"
        );
        assert_eq!(page_tabs.current().unwrap().name, "Docs");
        assert_eq!(again, [Key::Page("http://localhost:5173".into())]);
    }

    #[test]
    fn a_drawing_opened_from_its_card_is_redrawn_in_place() {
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
        tabs.arrive(&all);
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
    fn navigating_a_tab_to_an_existing_tab_focuses_the_destination_without_duplicating() {
        let mut tabs = Tabs::default();
        let a = Tab::page("http://localhost:5173/a");
        let b = Tab::page("http://localhost:5173/b");
        tabs.open_in_main(a.clone());
        tabs.open_in_main(b.clone());
        tabs.select_main(Some(a.key.clone()));

        tabs.went(&a.key, b.clone());
        assert_eq!(tabs.main.len(), 1);
        assert_eq!(tabs.main[0].key, b.key);
        assert_eq!(tabs.main_at, Some(b.key.clone()));

        let sub = ThreadId::made_at(42);
        let mut with_sub = Tabs::default();
        with_sub.open_in_main(a.clone());
        with_sub.open_subthread(sub);
        with_sub.open_in_main(b.clone());
        assert_eq!(
            with_sub.root_units(),
            vec![
                RootUnit::Tab(a.key.clone()),
                RootUnit::Subthread(sub),
                RootUnit::Tab(b.key.clone()),
            ]
        );
        with_sub.select_main(Some(a.key.clone()));
        with_sub.went(&a.key, b.clone());
        assert_eq!(
            with_sub.root_units(),
            vec![RootUnit::Subthread(sub), RootUnit::Tab(b.key)]
        );
    }

    #[test]
    fn open_subthread_caps_subthreads_at_most_open_without_evicting_for_item_tabs() {
        let mut tabs = Tabs::default();
        let ids: Vec<ThreadId> = (1..=(MOST_OPEN as u64 + 2))
            .map(ThreadId::made_at)
            .collect();
        for &id in &ids {
            assert!(tabs.open_subthread(id));
        }
        assert_eq!(tabs.subthreads.len(), MOST_OPEN);
        assert!(!tabs.has_subthread(ids[0]));
        assert!(!tabs.has_subthread(ids[1]));
        assert!(tabs.has_subthread(ids[2]));
        assert!(tabs.has_subthread(*ids.last().unwrap()));

        let mut mixed = Tabs::default();
        for i in 0..5 {
            mixed.open_in_main(Tab::new(
                Key::File(format!("f{i}.rs")),
                format!("f{i}.rs"),
                "file",
            ));
        }
        let mixed_ids: Vec<ThreadId> = (1..=(MOST_OPEN as u64)).map(ThreadId::made_at).collect();
        for &id in &mixed_ids {
            mixed.open_subthread(id);
        }
        assert_eq!(mixed.subthreads.len(), MOST_OPEN);
        assert!(mixed.has_subthread(mixed_ids[0]));
        assert!(mixed.has_subthread(*mixed_ids.last().unwrap()));
    }

    #[test]
    fn active_main_tab_and_subthread_persist_validate_and_stay_compatible() {
        let root = ThreadId::made_at(1);
        let sub_a = ThreadId::made_at(2);
        let sub_b = ThreadId::made_at(3);
        let changes = tool("changes");
        let files = tool("files");
        let things_tab = Tab::new(Key::Things, "From Claude", "list");

        let mut tabs = Tabs::default();
        tabs.open_in_main(changes.clone());
        tabs.open_in_main(things_tab);
        let kept = tabs.kept();
        assert_eq!(kept.main.len(), 1);
        assert_eq!(
            kept.main_at, None,
            "ephemeral Things tab is not kept as active"
        );

        assert!(tabs.select_main(Some(changes.key.clone())));
        assert!(tabs.open_subthread(sub_a));
        assert!(tabs.set_active_subthread(Some(sub_a)));
        assert_eq!(tabs.active_subthread, Some(sub_a));
        assert_eq!(
            tabs.main_at,
            Some(changes.key.clone()),
            "activating a subthread preserves the root thread's active split tab"
        );
        assert!(!tabs.set_active_subthread(Some(sub_b)), "must be open");

        let saved = serde_json::to_value(tabs.kept()).unwrap();
        let restored = serde_json::from_value::<Tabs>(saved.clone())
            .unwrap()
            .restored();
        assert_eq!(restored.active_subthread, Some(sub_a));
        assert_eq!(restored.main_at, Some(changes.key.clone()));
        assert_eq!(restored.active_subthread_in(root, |_| true), Some(sub_a));
        assert_eq!(restored.active_subthread_in(root, |_| false), None);

        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct PreviousTabsShape {
            open: Vec<Tab>,
            at: Option<Key>,
            main: Vec<Tab>,
            subthreads: Vec<OpenSubthread>,
        }
        let older = serde_json::from_value::<PreviousTabsShape>(saved).unwrap();
        assert_eq!(older.main.len(), 1);
        assert_eq!(older.subthreads.len(), 1);

        let mut cleared = restored.clone();
        assert!(cleared.select_main(None));
        assert_eq!(cleared.active_subthread, None);
        assert!(!cleared.select_main(None));

        let mut switched = restored.clone();
        assert!(switched.select_main(Some(changes.key.clone())));
        assert_eq!(switched.active_subthread, None);
        assert_eq!(switched.main_at, Some(changes.key.clone()));

        let mut closed = restored.clone();
        assert!(closed.close_subthread(sub_a));
        assert_eq!(closed.active_subthread, None);

        let mut pruned = restored.clone();
        assert!(pruned.prune_subthreads(|_| false));
        assert_eq!(pruned.active_subthread, None);

        let mut not_evicted = restored;
        for i in 0..MOST_OPEN {
            not_evicted.open_in_main(Tab::new(
                Key::File(format!("t{i}.rs")),
                format!("t{i}.rs"),
                "file",
            ));
        }
        assert!(
            not_evicted.has_subthread(sub_a),
            "opening item tabs never evicts open subthreads"
        );

        let stale = serde_json::json!({
            "main": [
                {"key": {"picture": "/tmp/shot.png"}, "name": "shot.png", "icon": "image"},
                {"key": {"tool": "files"}, "name": "files", "icon": ""}
            ],
            "main_at": {"picture": "/tmp/shot.png"}
        });
        let migrated = serde_json::from_value::<Tabs>(stale).unwrap().restored();
        assert_eq!(migrated.main_at, Some(Key::File("/tmp/shot.png".into())));

        let missing = serde_json::json!({
            "main": [files],
            "main_at": {"tool": "gone"}
        });
        let validated = serde_json::from_value::<Tabs>(missing).unwrap().restored();
        assert_eq!(validated.main_at, None);

        let both = serde_json::json!({
            "main": [changes],
            "subthreads": [{"thread": sub_a, "place": 0}],
            "main_at": {"tool": "changes"},
            "active_subthread": sub_a
        });
        let resolved = serde_json::from_value::<Tabs>(both).unwrap().restored();
        assert_eq!(resolved.active_subthread, Some(sub_a));
        assert_eq!(resolved.main_at, Some(Key::Tool("changes".into())));
    }

    #[test]
    fn restore_pull_request_keeps_active_main_tab_when_pr_is_already_in_main() {
        let id = PrId::new("acme/api", 482).unwrap();
        let pr_panel = tool(PULL_REQUEST_PANEL);
        let files = tool("files");
        let saved = serde_json::json!({
            "main": [pr_panel, files],
            "main_at": {"tool": "files"},
            "pull_requests": [
                {"id": "acme/api#482", "name": "#482 Retry", "place": 0, "is_here": true}
            ]
        });
        let mut tabs = serde_json::from_value::<Tabs>(saved).unwrap().restored();
        assert_eq!(
            tabs.restore_pull_request("Pull request", |pr| *pr == id),
            Some(id)
        );
        assert_eq!(tabs.at, None);
        assert_eq!(tabs.main_at, Some(Key::Tool("files".into())));
    }

    #[test]
    fn candidate_c_split_promote_dock_back_narrow_and_space_persistence() {
        let mut tabs = Tabs::default();
        let changes = tool("changes");
        let files = tool("files");
        let file_a = Tab::file("a.rs", CardKind::Code, None);
        let file_b = Tab::file("b.rs", CardKind::Code, None);

        assert!(!tabs.has_split());
        assert!(is_passive_preview(&file_a.key));
        assert!(!is_passive_preview(&changes.key));
        assert!(!is_passive_preview(&Key::Space(SpacePanel::Brief)));
        assert!(matches!(tabs.pane_tree(0.5), PaneNode::Leaf { id: 0, .. }));

        assert_eq!(
            tabs.open_split(file_a.clone(), SplitOpen::Preview),
            OpenedIn::Split(file_a.key.clone())
        );
        assert!(tabs.has_split());
        assert!(tabs.is_preview(&file_a.key));
        assert_eq!(tabs.split_active_key(), Some(&file_a.key));

        assert_eq!(
            tabs.open_split(file_b.clone(), SplitOpen::Preview),
            OpenedIn::Split(file_b.key.clone())
        );
        assert_eq!(tabs.split.len(), 1);
        assert_eq!(tabs.split[0].key, file_b.key);
        assert!(tabs.is_preview(&file_b.key));

        assert!(tabs.pin_preview(&file_b.key));
        assert!(!tabs.is_preview(&file_b.key));
        assert_eq!(
            tabs.open_split(changes.clone(), SplitOpen::Pinned),
            OpenedIn::Split(changes.key.clone())
        );
        assert_eq!(tabs.split.len(), 2);
        assert!(matches!(
            tabs.pane_tree(0.5),
            PaneNode::Split {
                axis: SplitAxis::Horizontal,
                ..
            }
        ));

        assert!(tabs.select_split(None));
        assert_eq!(tabs.split_active_key(), None, "Overview is active in split");

        assert_eq!(
            tabs.move_split_to_main(&changes.key),
            Some(changes.key.clone())
        );
        assert!(!tabs.has_split_key(&changes.key));
        assert!(tabs.has_main(&changes.key));
        assert_eq!(tabs.main_at, Some(changes.key.clone()));
        assert!(matches!(tabs.pane_tree(0.5), PaneNode::Leaf { id: 2, .. }));

        assert_eq!(
            tabs.open_split(changes.clone(), SplitOpen::Pinned),
            OpenedIn::Main(changes.key.clone()),
            "one item in one place: already in main focuses main instead of duplicating"
        );
        assert!(!tabs.has_split_key(&changes.key));

        assert_eq!(
            tabs.move_main_to_split(&changes.key, None),
            Some(changes.key.clone())
        );
        assert!(!tabs.has_main(&changes.key));
        assert!(tabs.has_split_key(&changes.key));
        assert_eq!(tabs.split_active_key(), Some(&changes.key));
        assert_eq!(tabs.main_at, None);

        tabs.open_split(Tab::space(SpacePanel::Brief), SplitOpen::Pinned);
        tabs.open_in_main(files.clone());
        let saved = serde_json::to_value(tabs.kept()).unwrap();
        assert!(!saved["split"].to_string().contains("space"));
        let restored = serde_json::from_value::<Tabs>(saved).unwrap().restored();
        assert!(restored.has_split_key(&Key::Space(SpacePanel::Brief)));
        assert_eq!(
            restored.split_active_key(),
            Some(&Key::Space(SpacePanel::Brief))
        );
        assert_eq!(restored.main_at, Some(files.key.clone()));

        let root = ThreadId::made_at(1);
        let sub = ThreadId::made_at(2);
        let mut root_tabs = restored;
        root_tabs.open_subthread(sub);
        let narrow = narrow_row_entries(root, root, &root_tabs, &root_tabs, |_| true);
        assert_eq!(narrow.tabs[0], NarrowTab::Thread(root));
        assert_eq!(narrow.tabs[1], NarrowTab::Overview);
        assert!(
            narrow
                .tabs
                .contains(&NarrowTab::SplitItem(changes.key.clone()))
        );
        assert!(
            narrow
                .tabs
                .contains(&NarrowTab::MainItem(files.key.clone()))
        );
        assert_eq!(narrow.other_threads, vec![sub]);

        root_tabs.close_split(&Key::Space(SpacePanel::Brief));
        root_tabs.close_split(&changes.key);
        root_tabs.close_split(&file_b.key);
        assert!(!root_tabs.has_split());
        assert_eq!(root_tabs.split_active_key(), None);
    }

    #[test]
    fn move_subthread_updates_place_and_persists_across_save_and_restore() {
        let sub_a = ThreadId::made_at(10);
        let sub_b = ThreadId::made_at(11);
        let mut tabs = Tabs::default();
        assert!(tabs.open_subthread(sub_a));
        tabs.open_in_main(tool("changes"));
        assert!(tabs.open_subthread(sub_b));
        assert!(tabs.move_subthread(sub_b, 0));
        let saved = serde_json::to_value(tabs.kept()).unwrap();
        let restored = serde_json::from_value::<Tabs>(saved).unwrap().restored();
        let order: Vec<ThreadId> = restored.subthreads.iter().map(|s| s.thread).collect();
        assert_eq!(order, vec![sub_b, sub_a]);
    }

    #[test]
    fn layout_pane_tabs_shrinks_evenly_before_overflowing_and_keeps_active_visible() {
        let wide = layout_pane_tabs(600., &[120., 140., 130.], Some(1), 4., 28.);
        assert_eq!(wide.visible, vec![0, 1, 2]);
        assert!(wide.overflow.is_empty());
        assert_eq!(wide.shrunk_width, None);

        let mid = layout_pane_tabs(320., &[120., 140., 130.], Some(1), 4., 28.);
        assert_eq!(mid.visible, vec![0, 1, 2]);
        assert!(mid.overflow.is_empty());
        let shrunk = mid.shrunk_width.unwrap();
        assert!((PANE_TAB_MIN..=PANE_TAB_MAX).contains(&shrunk));

        let tight = layout_pane_tabs(260., &[140., 140., 140., 140.], Some(3), 4., 28.);
        assert!(tight.visible.contains(&3));
        assert!(!tight.overflow.is_empty());
        assert_eq!(tight.visible.len() + tight.overflow.len(), 4);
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
        assert_eq!(dedup.main_at, Some(Key::Tool("files".into())));
    }

    #[test]
    fn open_in_split_moves_from_main_and_keeps_existing_split_position() {
        let mut tabs = Tabs::default();
        let files = tool("files");
        let changes = tool("changes");
        let terminal = tool("terminal");
        tabs.open_in_main_at(files.clone(), 0);
        tabs.open_split(changes.clone(), SplitOpen::Preview);
        tabs.open_split(terminal.clone(), SplitOpen::Pinned);

        let moved = tabs.open_in_split(files.clone());
        assert_eq!(moved, files.key);
        assert!(tabs.main.is_empty());
        assert_eq!(tabs.main_at, None);
        assert_eq!(
            tabs.split.iter().map(|t| t.key.clone()).collect::<Vec<_>>(),
            vec![changes.key.clone(), terminal.key.clone(), files.key.clone()]
        );
        assert_eq!(tabs.split_at, Some(files.key.clone()));

        let kept = tabs.open_in_split(changes.clone());
        assert_eq!(kept, changes.key);
        assert!(!tabs.is_preview(&changes.key));
        assert_eq!(
            tabs.split.iter().map(|t| t.key.clone()).collect::<Vec<_>>(),
            vec![changes.key.clone(), terminal.key, files.key]
        );
        assert_eq!(tabs.split_at, Some(changes.key));
    }
}
