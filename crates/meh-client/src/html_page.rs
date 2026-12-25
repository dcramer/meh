#[cfg(test)]
mod tests;

use crate::{
    acts::Ended,
    addresses::{Addresses, LEFT},
    board::Board,
    conversation::{Framed, View},
    crashes::Crashes,
    fence::Gates,
    look::Look,
    read_extension_page, read_link,
    said::opens_outside,
    tabs::local_port,
    views::{SharedDid, is_being_tried, place},
};
use meh_link::{
    api::views::{
        ActionResult, Clicked, HtmlPage, Inside, PageFiles, PageOf, PageScope, ReadThreadDetails,
    },
    document::{Document, DocumentOptions},
};
use meh_proto::{
    id::{DeviceId, ProjectId, ThreadId},
    ui::html_page::{
        MAX_PENDING_REQUESTS, NO_ACTIONS, NO_THREADS, OpenTarget, PageEvent, PageRequest, Theme,
        UNKNOWN_THREAD,
    },
};
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, PoisonError},
};

pub const CONTINUE: &str = "Continue";
pub const PAGE_IS_GONE: &str = "That page isn't open any more";
pub const GATEWAY_IS_AWAY: &str = "The gateway is away";
const MAX_SAVED_STATES: usize = 64;
const MAX_RELOADS: u8 = 1;
const KEEPS_CRASHING: &str = "It keeps crashing";
const KEEPS_LEAVING: &str = "It went to another address, so meh closed it";
const INVALID_THREAD: &str = "There's no such thread";
const INVALID_LINK: &str = "That isn't an address meh opens";
const TOO_MANY_PENDING: &str = "It already waits for too much";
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
    pub from: String,
    pub location: PageLocation,
    pub hash: String,
}

impl PageKey {
    pub fn is_available(&self, board: &Board) -> bool {
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let is_from = |inside| {
            let its = place(&board.index, &self.extension, inside);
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

#[derive(Debug, PartialEq)]
pub enum PageAction {
    OpenStep {
        at: Value,
        replace: bool,
    },
    OpenThread(ThreadId),
    OpenLink(String),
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
    KeyDown {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    KeyUp(String),
    PointerDown,
    Loaded,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FrameCommand<'a> {
    Start {
        token: &'a str,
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
    },
    Post {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
        message: String,
    },
    Focus,
    Unload,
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
    },
    NavigatedAway {
        #[cfg_attr(test, ts(type = "number"))]
        document: u64,
    },
}

pub fn runs_an_action(message: &Value) -> bool {
    let request = message["message"].as_str().map(PageRequest::parse);
    matches!(request, Some(Ok(PageRequest::RunAction { .. })))
}

static SAVED_STATES: Mutex<Vec<(PageKey, Value)>> = Mutex::new(vec![]);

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
        (gateway, extension, location): (DeviceId, &str, PageLocation),
        (from, page): (&str, &HtmlPage),
        title: &str,
        at: Option<&Value>,
    ) -> Option<Self> {
        Some(Self {
            key: PageKey {
                gateway,
                extension: extension.to_owned(),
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
    pending: BTreeSet<u64>,
}

pub struct PageHost<V> {
    view: V,
    head: &'static str,
    origin: String,
    server: PageServer,
    token: String,
    is_ready: bool,
    look: Option<Look>,
    loaded: Option<LoadedPage>,
    closed: Option<(PageKey, &'static str)>,
    crashes: Crashes,
    last_document: u64,
}

impl<V: View> PageHost<V> {
    pub fn new(view: V, origin: String, head: &'static str) -> Self {
        Self {
            view,
            head,
            origin,
            server: PageServer(Arc::new(Mutex::new(Addresses::new(Gates::default())))),
            token: format!("{:032x}", rand::rng().random::<u128>()),
            is_ready: false,
            look: None,
            loaded: None,
            closed: None,
            crashes: Crashes::default(),
            last_document: 0,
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

    fn post(&self, event: &PageEvent) {
        if let Some(loaded) = self.loaded.as_ref().filter(|its| its.has_loaded) {
            self.send(&FrameCommand::Post {
                document: loaded.document,
                message: json!(event).to_string(),
            });
        }
    }

    pub fn set_look(&mut self, look: &Look) {
        if self.look.as_ref() == Some(look) {
            return;
        }
        self.look = Some(*look);
        self.send_theme();
        self.post(&PageEvent::ThemeChanged {
            theme: look.page_theme(),
            style: look.page_style(),
        });
        if self.loaded.as_ref().is_some_and(|its| its.document == 0) {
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
                let is_new = loaded.page != page;
                loaded.page = page;
                if is_new {
                    let render = loaded.page.render_event();
                    self.post(&render);
                }
                if let Some((id, _)) = opened {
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
                    pending: BTreeSet::new(),
                });
                self.load();
            }
        }
    }

    fn load(&mut self) {
        let (Some(loaded), Some(look), true) = (&mut self.loaded, &self.look, self.is_ready) else {
            return;
        };
        self.last_document += 1;
        loaded.document = self.last_document;
        loaded.loads += 1;
        loaded.has_loaded = false;
        loaded.opening = None;
        loaded.pending.clear();
        let document = loaded.page.files.document(&DocumentOptions {
            head: self.head,
            theme: look.page_theme(),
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
        if self.loaded.take().is_some() {
            let mut addresses = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
            addresses.clear();
            drop(addresses);
            self.send(&FrameCommand::Unload);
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

    pub fn handle_message(&mut self, message: &Value) -> Option<PageAction> {
        if message["type"] == "ready" {
            self.is_ready = true;
            self.send(&FrameCommand::Start { token: &self.token });
            self.send_theme();
            self.load();
            return None;
        }
        if message["token"] != *self.token {
            return None;
        }
        let event = FrameEvent::deserialize(message).ok()?;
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
            FrameEvent::Message { document, message } if document == loaded.document => {
                self.handle_request(&message)
            }
            _ => None,
        }
    }

    fn handle_request(&mut self, message: &str) -> Option<PageAction> {
        let request = match PageRequest::parse(message) {
            Ok(request) => request,
            Err(reason) => {
                let id = PageRequest::id_of(message)?;
                self.post(&PageEvent::Rejected { id, reason });
                return None;
            }
        };
        match self.action_for(request) {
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
    ) -> Result<Option<PageAction>, (u64, &'static str)> {
        let Some(loaded) = &mut self.loaded else {
            return Ok(None);
        };
        let document = loaded.document;
        let is_full = loaded.pending.len() >= MAX_PENDING_REQUESTS;
        Ok(Some(match request {
            PageRequest::Open { id, target } => {
                return self.open(id, target).map_err(|reason| (id, reason));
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
                if is_full {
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
                    user_activation,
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
                        thread,
                        scope,
                        from: key.from.clone(),
                    },
                }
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

    fn open(&mut self, id: u64, target: OpenTarget) -> Result<Option<PageAction>, &'static str> {
        let action = match target {
            OpenTarget::Thread { thread } => {
                PageAction::OpenThread(thread.parse().map_err(|_| INVALID_THREAD)?)
            }
            OpenTarget::Link { link } => {
                let is_mehs = read_link(&link).is_some() || read_extension_page(&link).is_some();
                if !is_mehs && local_port(&link).is_none() && !opens_outside(&link) {
                    return Err(INVALID_LINK);
                }
                PageAction::OpenLink(link)
            }
            OpenTarget::At { at, replace } => {
                let Some(loaded) = &mut self.loaded else {
                    return Ok(None);
                };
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
        self.post(&PageEvent::Resolved { id, result: None });
        Ok(Some(action))
    }

    fn resolve_opening(&mut self) {
        let opening = self.loaded.as_mut().and_then(|its| its.opening.take());
        if let Some((id, _)) = opening {
            self.post(&PageEvent::Resolved { id, result: None });
        }
    }

    pub fn settle(&mut self, request: RequestRef, answer: Result<Value, String>) -> bool {
        let loaded = self.loaded.as_mut();
        let its = loaded.filter(|its| its.document == request.document);
        if !its.is_some_and(|its| its.pending.remove(&request.id)) {
            return false;
        }
        let id = request.id;
        self.post(&match answer {
            Ok(result) => PageEvent::Resolved {
                id,
                result: Some(result),
            },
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
