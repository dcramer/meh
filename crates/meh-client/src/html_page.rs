#[cfg(test)]
mod tests;

use crate::{
    actions::Ended,
    addresses::{Addresses, LEFT},
    client_state::ClientState,
    conversation::{Framed, View},
    crashes::Crashes,
    domain_proxy::Gates,
    read_extension_page, read_link,
    tabs::local_port,
    theme::ThemePalette,
    views::{SharedDid, is_being_tried, place},
    webview_inbound::opens_outside,
};
use meh_link::{
    api::views::{
        ActionResult, Clicked, HtmlPage, Inside, PageFiles, PageOf, PageScope, ReadThreadDetails,
    },
    document::{Document, DocumentOptions},
};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::{DeviceId, ProjectId, ThreadId},
    ui::html_page::{
        MAX_MESSAGE_BYTES, MAX_PENDING_REQUESTS, NO_ACTIONS, NO_THREADS, NO_USER_ACTIVATION,
        OpenTarget, PageEvent, PageRequest, Platform, Theme, UNKNOWN_THREAD, sanitize_prompt,
    },
};
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub const CONTINUE: &str = "Continue";
pub const PAGE_IS_GONE: &str = "That page isn't open any more";
pub const PAGE_IS_COVERED: &str = "Something is open over the page";
pub const GATEWAY_IS_AWAY: &str = "The gateway is away";
const MAX_SAVED_STATES: usize = 64;
const MAX_RELOADS: u8 = 1;
const PRIVILEGED_BURST_LIMIT: usize = 8;
const PRIVILEGED_BURST_WINDOW: Duration = Duration::from_secs(5);
const KEEPS_CRASHING: &str = "It keeps crashing";
const KEEPS_LEAVING: &str = "It went to another address, so meh closed it";
const INVALID_THREAD: &str = "There's no such thread";
const INVALID_LINK: &str = "That isn't an address meh opens";
const EMPTY_PROMPT: &str = "the prompt can't be empty";
const TOO_MANY_PENDING: &str = "It already waits for too much";
const NOT_SHOWN: &str = "The page isn't shown";
const NOT_CONFIRMED: &str = "It wasn't confirmed";
const ABANDONED: &str = "Nobody is there to do it any more";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageLocation {
    Thread(ThreadId),
    Project(ProjectId),
    Account,
}

impl From<PageOf> for PageLocation {
    fn from(of: PageOf) -> Self {
        match of {
            PageOf::Project { project } => Self::Project(project),
            PageOf::Account => Self::Account,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageKey {
    pub gateway: DeviceId,
    pub extension: String,
    pub page: Option<PageId>,
    pub from: String,
    pub location: PageLocation,
    pub hash: String,
}

impl PageKey {
    pub fn is_available(&self, board: &ClientState) -> bool {
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let is_from = |inside| {
            let its = place(&board.index, &self.extension, self.page, inside);
            its.is_some_and(|its| its.from == self.from)
        };
        let is_there = match self.location {
            PageLocation::Thread(thread) => {
                is_being_tried(&board.index, thread, &self.extension) || is_from(Inside::Thread)
            }
            PageLocation::Project(_) => is_from(Inside::Project),
            PageLocation::Account => is_from(Inside::Account),
        };
        is_there && gateway == Some(self.gateway)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestRef {
    document: u64,
    id: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageAction {
    OpenStep {
        at: Value,
        replace: bool,
    },
    OpenThread(RequestRef, ThreadId),
    OpenLink(RequestRef, String),
    OpenPrompt {
        request: RequestRef,
        text: String,
        project: Option<ProjectId>,
        source: Option<(ExtensionId, String)>,
    },
    RunAction {
        request: RequestRef,
        action: Value,
        confirm: Option<String>,
        user_activation: bool,
    },
    ReadThreadDetails {
        request: RequestRef,
        read: ReadThreadDetails,
    },
    Copy(RequestRef, String),
    Refresh,
    KeyDown {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    KeyUp(String),
    PointerDown,
    CoverPressed,
    Loaded,
}

impl PageAction {
    pub fn refused_when_covered(&self) -> Option<RequestRef> {
        match self {
            Self::OpenThread(request, _)
            | Self::OpenLink(request, _)
            | Self::OpenPrompt { request, .. }
            | Self::RunAction { request, .. }
            | Self::Copy(request, _) => Some(*request),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FrameCommand<'a> {
    Start {
        token: &'a str,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional, type = "number"))]
        max_message_bytes: Option<usize>,
    },
    SetTheme {
        theme: Theme,
        background: String,
    },
    Load {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
        url: String,
        title: &'a str,
        #[serde(default)]
        swap: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
        allow_forms: bool,
    },
    Post {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
        message: String,
    },
    SetCovered {
        is_covered: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        scrim: Option<String>,
    },
    Focus,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FrameEvent {
    Loaded {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
    },
    Message {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
        message: String,
        #[serde(default)]
        user_activation: bool,
    },
    NavigatedAway {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
    },
    CoverPressed,
}

pub fn runs_an_action(message: &Value) -> bool {
    let request = message["message"].as_str().map(PageRequest::parse);
    matches!(
        request,
        Some(Ok(PageRequest::RunAction { .. }
            | PageRequest::Open {
                target: OpenTarget::Prompt { .. },
                ..
            }))
    )
}

fn is_input(request: &PageRequest) -> bool {
    match request {
        PageRequest::KeyDown { key, .. } => key != "Escape",
        PageRequest::PointerDown => true,
        _ => false,
    }
}

fn needs_activation(request: &PageRequest) -> Option<u64> {
    match request {
        PageRequest::Open {
            id,
            target: OpenTarget::Thread { .. } | OpenTarget::Link { .. } | OpenTarget::Prompt { .. },
        }
        | PageRequest::RunAction {
            id,
            confirm: Some(_),
            ..
        }
        | PageRequest::Copy { id, .. } => Some(*id),
        _ => None,
    }
}

fn refused_when_covered_id(request: &PageRequest) -> Option<u64> {
    match request {
        PageRequest::Open {
            id,
            target: OpenTarget::Thread { .. } | OpenTarget::Link { .. } | OpenTarget::Prompt { .. },
        }
        | PageRequest::RunAction { id, .. }
        | PageRequest::Copy { id, .. } => Some(*id),
        _ => None,
    }
}

fn admit_privileged_burst(burst: &mut VecDeque<Instant>) -> bool {
    let now = Instant::now();
    while burst
        .front()
        .is_some_and(|at| now.saturating_duration_since(*at) >= PRIVILEGED_BURST_WINDOW)
    {
        burst.pop_front();
    }
    if burst.len() >= PRIVILEGED_BURST_LIMIT {
        return false;
    }
    burst.push_back(now);
    true
}

static SAVED_STATES: Mutex<Vec<(PageKey, Value)>> = Mutex::new(vec![]);
static NEXT_DOCUMENT: AtomicU64 = AtomicU64::new(1);

fn saved_state(key: &PageKey) -> Option<Value> {
    let all = SAVED_STATES.lock().unwrap_or_else(PoisonError::into_inner);
    let its = all.iter().find(|(its, _)| its == key);
    its.map(|(_, value)| value.clone())
}

fn save_state(key: &PageKey, value: Option<Value>) {
    let mut all = SAVED_STATES.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|(its, _)| its != key);
    if let Some(value) = value {
        all.insert(0, (key.clone(), value));
        all.truncate(MAX_SAVED_STATES);
    }
}

#[derive(Clone)]
pub struct PageServer(Arc<Mutex<Addresses<Document>>>);

impl PageServer {
    pub fn frame(&self, path: &str) -> Framed {
        let mut addresses = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Document { policy, html } = addresses.take(path).unwrap_or_else(|| Document {
            policy: "default-src 'none'; script-src 'unsafe-inline'; sandbox allow-scripts".into(),
            html: LEFT.to_owned(),
        });
        Framed {
            policy,
            html: html.into_bytes(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub key: PageKey,
    pub title: String,
    pub at: Option<Value>,
    pub files: PageFiles,
    pub data: Value,
    pub threads: Option<Value>,
}

impl Page {
    pub fn of(
        (gateway, extension, page_id, location): (DeviceId, &str, Option<PageId>, PageLocation),
        (from, page): (&str, &HtmlPage),
        title: &str,
        at: Option<&Value>,
    ) -> Option<Self> {
        Some(Self {
            key: PageKey {
                gateway,
                extension: extension.to_owned(),
                page: page_id,
                from: from.to_owned(),
                location,
                hash: page.hash.clone(),
            },
            title: title.to_owned(),
            at: at.filter(|at| !at.is_null()).cloned(),
            files: page.files.clone()?,
            data: page.data.clone(),
            threads: page.threads.clone(),
        })
    }

    fn render_event(&self) -> PageEvent {
        PageEvent::Render {
            at: self.at.clone(),
            data: self.data.clone(),
            threads: self.threads.clone(),
        }
    }

    fn has(&self, thread: &str) -> bool {
        let items = self
            .threads
            .as_ref()
            .and_then(|its| its["items"].as_array());
        let mut items = items.into_iter().flatten();
        items.any(|its| its["thread"] == thread)
    }
}

struct LoadedPage {
    page: Page,
    document: u64,
    has_loaded: bool,
    loads: u8,
    opening: Option<(u64, Option<Value>)>,
    refreshing: Option<u64>,
    pending: BTreeSet<u64>,
    privileged_burst: VecDeque<Instant>,
}

pub struct PageHost<V> {
    view: V,
    head: &'static str,
    origin: String,
    platform: Platform,
    server: PageServer,
    token: String,
    is_ready: bool,
    look: Option<ThemePalette>,
    loaded: Option<LoadedPage>,
    closed: Option<(PageKey, &'static str)>,
    crashes: Crashes,
    paused: bool,
    is_covered: bool,
    cover_scrim: Option<String>,
    reload_pending: bool,
    look_dirty: bool,
    render_dirty: bool,
    queued_posts: Vec<(u64, String)>,
}

impl<V: View> PageHost<V> {
    pub fn new(view: V, origin: String, head: &'static str, platform: Platform) -> Self {
        Self {
            view,
            head,
            origin,
            platform,
            server: PageServer(Arc::new(Mutex::new(Addresses::new(Gates::default())))),
            token: format!("{:032x}", rand::rng().random::<u128>()),
            is_ready: false,
            look: None,
            loaded: None,
            closed: None,
            crashes: Crashes::default(),
            paused: false,
            is_covered: false,
            cover_scrim: None,
            reload_pending: false,
            look_dirty: false,
            render_dirty: false,
            queued_posts: vec![],
        }
    }

    pub fn view(&self) -> &V {
        &self.view
    }

    pub fn server(&self) -> &PageServer {
        &self.server
    }

    pub fn is_visible(&self) -> bool {
        self.is_ready && self.loaded.is_some()
    }

    pub fn problem(&self) -> Option<&'static str> {
        self.closed.as_ref().map(|(_, why)| *why)
    }

    pub fn key(&self) -> Option<&PageKey> {
        let loaded = self.loaded.as_ref().map(|its| &its.page.key);
        loaded.or(self.closed.as_ref().map(|(key, _)| key))
    }

    fn send(&self, command: &FrameCommand) {
        if self.is_ready {
            let message = json!(command);
            self.view.run(&format!("meh.receive({message})"));
        }
    }

    pub fn set_covered(&mut self, is_covered: bool) {
        self.set_covered_with_scrim(is_covered, None);
    }

    pub fn set_covered_with_scrim(&mut self, is_covered: bool, scrim: Option<String>) {
        let scrim = is_covered.then_some(scrim).flatten();
        if self.is_covered != is_covered || self.cover_scrim != scrim {
            self.is_covered = is_covered;
            self.cover_scrim = scrim.clone();
            self.send(&FrameCommand::SetCovered { is_covered, scrim });
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        if !self.paused {
            return;
        }
        self.paused = false;
        if std::mem::take(&mut self.look_dirty) {
            self.send_theme();
            if let Some(look) = self.look {
                self.post_now(&PageEvent::ThemeChanged {
                    theme: look.page_theme(),
                    style: look.page_style(),
                });
            }
        }
        if std::mem::take(&mut self.reload_pending)
            || self.loaded.as_ref().is_some_and(|its| its.document == 0)
        {
            self.load();
        }
        if std::mem::take(&mut self.render_dirty)
            && let Some(loaded) = &self.loaded
        {
            let render = loaded.page.render_event();
            self.post_now(&render);
        }
        let queued = std::mem::take(&mut self.queued_posts);
        if let Some(loaded) = self.loaded.as_ref().filter(|its| its.has_loaded) {
            for (document, message) in queued {
                if document == loaded.document {
                    self.send(&FrameCommand::Post { document, message });
                }
            }
        }
    }

    fn post_now(&self, event: &PageEvent) {
        if let Some(loaded) = self.loaded.as_ref().filter(|its| its.has_loaded) {
            self.send(&FrameCommand::Post {
                document: loaded.document,
                message: json!(event).to_string(),
            });
        }
    }

    fn post(&mut self, event: &PageEvent) {
        if self.paused {
            match event {
                PageEvent::Render { .. } => self.render_dirty = true,
                PageEvent::ThemeChanged { .. } => self.look_dirty = true,
                _ => {
                    if let Some(loaded) = self.loaded.as_ref().filter(|its| its.has_loaded) {
                        self.queued_posts
                            .push((loaded.document, json!(event).to_string()));
                    }
                }
            }
            return;
        }
        self.post_now(event);
    }

    pub fn set_look(&mut self, look: &ThemePalette) {
        if self.look.as_ref() == Some(look) {
            return;
        }
        self.look = Some(*look);
        if self.paused {
            self.look_dirty = true;
            return;
        }
        self.send_theme();
        self.post_now(&PageEvent::ThemeChanged {
            theme: look.page_theme(),
            style: look.page_style(),
        });
        if std::mem::take(&mut self.reload_pending)
            || self.loaded.as_ref().is_some_and(|its| its.document == 0)
        {
            self.load();
        }
    }

    fn send_theme(&self) {
        if let Some(look) = &self.look {
            self.send(&FrameCommand::SetTheme {
                theme: look.page_theme(),
                background: look.colours.ink.to_string(),
            });
        }
    }

    pub fn show(&mut self, page: Page) {
        self.show_fresh(page, true);
    }

    pub fn show_fresh(&mut self, page: Page, is_fresh: bool) {
        if self
            .closed
            .as_ref()
            .is_some_and(|(key, _)| *key == page.key)
        {
            return;
        }
        match &mut self.loaded {
            Some(loaded) if loaded.page.key == page.key => {
                let opened = loaded.opening.take_if(|(_, at)| *at == page.at);
                let refreshed = is_fresh.then(|| loaded.refreshing.take()).flatten();
                let is_new = loaded.page != page;
                loaded.page = page;
                if is_new {
                    let render = loaded.page.render_event();
                    self.post(&render);
                }
                for id in opened.map(|(id, _)| id).into_iter().chain(refreshed) {
                    self.post(&PageEvent::Resolved { id, result: None });
                }
            }
            _ => {
                self.unload();
                self.loaded = Some(LoadedPage {
                    page,
                    document: 0,
                    has_loaded: false,
                    loads: 0,
                    opening: None,
                    refreshing: None,
                    pending: BTreeSet::new(),
                    privileged_burst: VecDeque::new(),
                });
                self.load();
            }
        }
    }

    fn load(&mut self) {
        if self.paused {
            if self.loaded.is_some() {
                self.reload_pending = true;
            }
            return;
        }
        let (Some(loaded), Some(look), true) = (&mut self.loaded, &self.look, self.is_ready) else {
            return;
        };
        self.reload_pending = false;
        loaded.document = NEXT_DOCUMENT.fetch_add(1, Ordering::Relaxed);
        loaded.loads += 1;
        loaded.has_loaded = false;
        loaded.opening = None;
        loaded.refreshing = None;
        loaded.pending.clear();
        self.render_dirty = false;
        self.queued_posts.clear();
        let document = loaded.page.files.document(&DocumentOptions {
            head: self.head,
            theme: look.page_theme(),
            platform: self.platform,
            style: &look.page_style(),
            state: saved_state(&loaded.page.key).as_ref(),
        });
        let mut addresses = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
        addresses.clear();
        let path = addresses.make(loaded.document, document);
        drop(addresses);
        let (id, title) = (loaded.document, loaded.page.title.clone());
        self.send(&FrameCommand::Load {
            document: id,
            url: format!("{}{path}", self.origin),
            title: &title,
            swap: false,
            allow_forms: false,
        });
    }

    fn close(&mut self, why: &'static str) {
        let key = self.loaded.as_ref().map(|its| its.page.key.clone());
        self.unload();
        self.closed = key.map(|key| (key, why));
    }

    pub fn crashed(&mut self) {
        self.is_ready = false;
        self.crashes.add();
        if let Some(loaded) = &mut self.loaded {
            (loaded.has_loaded, loaded.loads) = (false, 0);
        }
        if self.crashes.are_too_many() {
            self.close(KEEPS_CRASHING);
        }
        self.view.reload();
    }

    pub fn unload(&mut self) {
        self.closed = None;
        self.crashes.clear();
        self.reload_pending = false;
        self.render_dirty = false;
        self.queued_posts.clear();
        let Some(loaded) = self.loaded.take() else {
            return;
        };
        let mut addresses = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
        addresses.clear();
        drop(addresses);
        if loaded.document != 0 && std::mem::take(&mut self.is_ready) {
            self.view.reload();
        }
    }

    pub fn focus(&self) {
        self.send(&FrameCommand::Focus);
    }

    pub fn open_failed(&mut self, at: Option<&Value>, reason: &str) -> bool {
        let loaded = self.loaded.as_mut();
        let opening = loaded.and_then(|its| its.opening.take_if(|(_, its)| its.as_ref() == at));
        if let Some((id, _)) = opening {
            let reason = reason.to_owned();
            self.post(&PageEvent::Rejected { id, reason });
        }
        opening.is_some()
    }

    pub fn refresh_failed(&mut self, reason: &str) -> bool {
        let refreshing = self.loaded.as_mut().and_then(|its| its.refreshing.take());
        if let Some(id) = refreshing {
            let reason = reason.to_owned();
            self.post(&PageEvent::Rejected { id, reason });
        }
        refreshing.is_some()
    }

    pub fn handle_message(&mut self, message: &Value) -> Option<PageAction> {
        if message["type"] == "ready" {
            self.is_ready = true;
            self.send(&FrameCommand::Start {
                token: &self.token,
                max_message_bytes: Some(MAX_MESSAGE_BYTES),
            });
            self.send_theme();
            if self.is_covered {
                self.send(&FrameCommand::SetCovered {
                    is_covered: true,
                    scrim: self.cover_scrim.clone(),
                });
            }
            self.load();
            return None;
        }
        if message["token"] != *self.token {
            return None;
        }
        let event = FrameEvent::deserialize(message).ok()?;
        if matches!(event, FrameEvent::CoverPressed) {
            return self.is_covered.then_some(PageAction::CoverPressed);
        }
        let loaded = self.loaded.as_mut()?;
        match event {
            FrameEvent::Loaded { document } if document == loaded.document => {
                loaded.has_loaded = true;
                let render = loaded.page.render_event();
                let look = self.look?;
                self.post(&PageEvent::ThemeChanged {
                    theme: look.page_theme(),
                    style: look.page_style(),
                });
                self.post(&render);
                Some(PageAction::Loaded)
            }
            FrameEvent::NavigatedAway { document } if document == loaded.document => {
                if loaded.loads > MAX_RELOADS {
                    self.close(KEEPS_LEAVING);
                } else {
                    self.load();
                }
                None
            }
            FrameEvent::Message {
                document,
                message,
                user_activation,
            } if document == loaded.document => match self.paused {
                true => self.handle_request_while_paused(&message),
                false => self.handle_request(&message, user_activation),
            },
            _ => None,
        }
    }

    fn handle_request_while_paused(&self, message: &str) -> Option<PageAction> {
        let loaded = self.loaded.as_ref()?;
        if let Ok(PageRequest::SetState { value }) = PageRequest::parse(message) {
            save_state(&loaded.page.key, value);
        } else if let Some(id) = PageRequest::id_of(message) {
            let reason = NOT_SHOWN.to_owned();
            self.post_now(&PageEvent::Rejected { id, reason });
        }
        None
    }

    fn handle_request(&mut self, message: &str, has_activation: bool) -> Option<PageAction> {
        let request = match PageRequest::parse(message) {
            Ok(request) => request,
            Err(reason) => {
                let id = PageRequest::id_of(message)?;
                self.post(&PageEvent::Rejected { id, reason });
                return None;
            }
        };
        match self.action_for(request, has_activation) {
            Ok(action) => action,
            Err((id, reason)) => {
                let reason = reason.to_owned();
                self.post(&PageEvent::Rejected { id, reason });
                None
            }
        }
    }

    fn action_for(
        &mut self,
        request: PageRequest,
        has_activation: bool,
    ) -> Result<Option<PageAction>, (u64, &'static str)> {
        if self.is_covered
            && let Some(id) = refused_when_covered_id(&request)
        {
            return Err((id, PAGE_IS_COVERED));
        }
        if let Some(id) = needs_activation(&request).filter(|_| !has_activation) {
            return Err((id, NO_USER_ACTIVATION));
        }
        if !has_activation && is_input(&request) {
            return Ok(None);
        }
        let Some(loaded) = &mut self.loaded else {
            return Ok(None);
        };
        let document = loaded.document;
        let is_full = loaded.pending.len() >= MAX_PENDING_REQUESTS;
        Ok(Some(match request {
            PageRequest::Open { id, target } => {
                return self
                    .open(id, target, has_activation)
                    .map_err(|reason| (id, reason));
            }
            PageRequest::RunAction {
                id,
                name,
                about,
                confirm,
                user_activation,
            } => {
                if !matches!(loaded.page.key.location, PageLocation::Thread(_)) {
                    return Err((id, NO_ACTIONS));
                }
                if is_full || !admit_privileged_burst(&mut loaded.privileged_burst) {
                    return Err((id, TOO_MANY_PENDING));
                }
                loaded.pending.insert(id);
                let mut action = json!({"does": name});
                if let Some(about) = about {
                    action["about"] = about;
                }
                PageAction::RunAction {
                    request: RequestRef { document, id },
                    action,
                    confirm: confirm.filter(|its| !its.trim().is_empty()),
                    user_activation: user_activation && has_activation,
                }
            }
            PageRequest::ThreadDetails { id, thread } => {
                let key = &loaded.page.key;
                let scope = match key.location {
                    PageLocation::Thread(thread) => PageScope::Thread { thread },
                    PageLocation::Project(project) => PageScope::Project { project },
                    PageLocation::Account => return Err((id, NO_THREADS)),
                };
                if loaded.page.threads.is_none() {
                    return Err((id, NO_THREADS));
                }
                let its = thread.parse().ok().filter(|_| loaded.page.has(&thread));
                let thread = its.ok_or((id, UNKNOWN_THREAD))?;
                if is_full {
                    return Err((id, TOO_MANY_PENDING));
                }
                loaded.pending.insert(id);
                PageAction::ReadThreadDetails {
                    request: RequestRef { document, id },
                    read: ReadThreadDetails {
                        extension: key.extension.clone(),
                        page: key.page,
                        thread,
                        scope,
                        from: key.from.clone(),
                    },
                }
            }
            PageRequest::Copy { id, text } => {
                if is_full || !admit_privileged_burst(&mut loaded.privileged_burst) {
                    return Err((id, TOO_MANY_PENDING));
                }
                loaded.pending.insert(id);
                PageAction::Copy(RequestRef { document, id }, text)
            }
            PageRequest::Refresh { id } => {
                if let Some(before) = loaded.refreshing.replace(id) {
                    self.post(&PageEvent::Resolved {
                        id: before,
                        result: None,
                    });
                }
                PageAction::Refresh
            }
            PageRequest::SetState { value } => {
                save_state(&loaded.page.key, value);
                return Ok(None);
            }
            PageRequest::KeyDown {
                key,
                ctrl,
                meta,
                alt,
                shift,
            } => PageAction::KeyDown {
                key,
                ctrl,
                meta,
                alt,
                shift,
            },
            PageRequest::KeyUp { key } => PageAction::KeyUp(key),
            PageRequest::PointerDown => PageAction::PointerDown,
        }))
    }

    fn open(
        &mut self,
        id: u64,
        target: OpenTarget,
        has_activation: bool,
    ) -> Result<Option<PageAction>, &'static str> {
        let Some(loaded) = &mut self.loaded else {
            return Ok(None);
        };
        let document = loaded.document;
        let request = RequestRef { document, id };
        let is_privileged = !matches!(target, OpenTarget::At { .. });
        if is_privileged
            && (loaded.pending.len() >= MAX_PENDING_REQUESTS
                || !admit_privileged_burst(&mut loaded.privileged_burst))
        {
            return Err(TOO_MANY_PENDING);
        }
        let action = match target {
            OpenTarget::Thread { thread } => {
                PageAction::OpenThread(request, thread.parse().map_err(|_| INVALID_THREAD)?)
            }
            OpenTarget::Link { link } => {
                let is_mehs = read_link(&link).is_some() || read_extension_page(&link).is_some();
                if !is_mehs && local_port(&link).is_none() && !opens_outside(&link) {
                    return Err(INVALID_LINK);
                }
                PageAction::OpenLink(request, link)
            }
            OpenTarget::Prompt {
                text,
                source,
                user_activation,
            } => {
                if !has_activation || !user_activation {
                    return Err(NO_USER_ACTIVATION);
                }
                let text = sanitize_prompt(&text);
                if text.trim().is_empty() {
                    return Err(EMPTY_PROMPT);
                }
                let (project, source) = match loaded.page.key.location {
                    PageLocation::Account => {
                        let source = source
                            .map(|source| source.trim().to_owned())
                            .filter(|source| !source.is_empty())
                            .and_then(|source| {
                                loaded
                                    .page
                                    .key
                                    .extension
                                    .parse::<ExtensionId>()
                                    .ok()
                                    .map(|extension| (extension, source))
                            });
                        (None, source)
                    }
                    PageLocation::Project(project) => (Some(project), None),
                    PageLocation::Thread(_) => (None, None),
                };
                PageAction::OpenPrompt {
                    request,
                    text,
                    project,
                    source,
                }
            }
            OpenTarget::At { at, replace } => {
                let to = Some(at.clone()).filter(|at| !at.is_null());
                let is_here = loaded.page.at == to && loaded.opening.is_none();
                let before = loaded.opening.replace((id, to));
                if let Some((id, _)) = before {
                    self.post(&PageEvent::Resolved { id, result: None });
                }
                if is_here {
                    self.resolve_opening();
                    return Ok(None);
                }
                return Ok(Some(PageAction::OpenStep { at, replace }));
            }
        };
        loaded.pending.insert(id);
        Ok(Some(action))
    }

    fn resolve_opening(&mut self) {
        let opening = self.loaded.as_mut().and_then(|its| its.opening.take());
        if let Some((id, _)) = opening {
            self.post(&PageEvent::Resolved { id, result: None });
        }
    }

    pub fn settle(&mut self, request: RequestRef, answer: Result<Value, String>) -> bool {
        self.answer(request, answer.map(Some))
    }

    pub fn accept(&mut self, request: RequestRef) {
        self.answer(request, Ok(None));
    }

    fn answer(&mut self, request: RequestRef, answer: Result<Option<Value>, String>) -> bool {
        let loaded = self.loaded.as_mut();
        let its = loaded.filter(|its| its.document == request.document);
        if !its.is_some_and(|its| its.pending.remove(&request.id)) {
            return false;
        }
        let id = request.id;
        self.post(&match answer {
            Ok(result) => PageEvent::Resolved { id, result },
            Err(reason) => PageEvent::Rejected { id, reason },
        });
        true
    }

    pub fn cancel(&mut self, request: RequestRef) {
        self.settle(request, Err(NOT_CONFIRMED.to_owned()));
    }

    pub fn finish_action(
        &mut self,
        request: RequestRef,
        told: &SharedDid,
        ended: Option<&Ended<Clicked>>,
    ) -> bool {
        let answer = match (told.get(), ended) {
            (Some(did), _) => Ok(json!(ActionResult::from(did))),
            (None, Some(Err(not_done))) if not_done.may_have_arrived => {
                let reason = not_done.why.clone();
                Ok(json!(ActionResult::Unknown { reason }))
            }
            (None, Some(Err(not_done))) => Err(not_done.why.clone()),
            (None, _) => Err(ABANDONED.to_owned()),
        };
        self.settle(request, answer)
    }
}
