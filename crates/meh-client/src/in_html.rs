#[cfg(test)]
mod tests;

use crate::{
    acts::Ended,
    addresses::{Addresses, LEFT},
    board::Board,
    conversation::{Framed, View},
    fence::Gates,
    look::Look,
    read_extension_page, read_link,
    said::opens_outside,
    tabs::local_port,
    views::{Told, is_being_tried, place},
};
use meh_link::{
    api::views::{Clicked, Did, InHtml, Inside, LookAtThread, PageFiles, PageOf, PageWithThreads},
    document::{Document, Starts},
};
use meh_proto::{
    id::{DeviceId, ProjectId, ThreadId},
    ui::in_html::{
        Leads, MOST_CALLS, NO_ACTIONS, NO_THREADS, NOT_OURS, Theme, ViewHears, ViewSays,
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
const MOST_KEPT: usize = 64;
const COMES_BACK: u8 = 1;
const NO_THREAD: &str = "There's no such thread";
const NO_LINK: &str = "That isn't an address meh opens";
const TOO_MANY: &str = "It already waits for too much";
const NOT_CONFIRMED: &str = "It wasn't confirmed";
const NOBODY: &str = "Nobody is there to do it any more";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Thread(ThreadId),
    Project(ProjectId),
    Account,
}

impl From<PageOf> for On {
    fn from(of: PageOf) -> Self {
        match of {
            PageOf::Project { project } => Self::Project(project),
            PageOf::Account => Self::Account,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub gateway: DeviceId,
    pub extension: String,
    pub from: String,
    pub on: On,
    pub hash: String,
}

impl Key {
    pub fn is_there(&self, board: &Board) -> bool {
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let is_from = |inside| {
            let its = place(&board.index, &self.extension, inside);
            its.is_some_and(|its| its.from == self.from)
        };
        let is_there = match self.on {
            On::Thread(thread) => {
                is_being_tried(&board.index, thread, &self.extension) || is_from(Inside::Thread)
            }
            On::Project(_) => is_from(Inside::Project),
            On::Account => is_from(Inside::Account),
        };
        is_there && gateway == Some(self.gateway)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    number: u64,
    id: u64,
}

#[derive(Debug, PartialEq)]
pub enum Wants {
    Open {
        at: Value,
        replace: bool,
    },
    Thread(ThreadId),
    Link(String),
    Act {
        call: Call,
        does: String,
        action: Value,
        confirm: Option<String>,
    },
    Details {
        call: Call,
        asks: LookAtThread,
    },
    Key {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    Released(String),
    Pressed,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "tell", rename_all = "snake_case")]
pub enum FrameHears<'a> {
    Start {
        token: &'a str,
    },
    Looks {
        theme: Theme,
        ground: String,
    },
    Shows {
        #[cfg_attr(test, ts(type = "number"))]
        number: u64,
        at: String,
        title: &'a str,
    },
    Passes {
        #[cfg_attr(test, ts(type = "number"))]
        number: u64,
        said: String,
    },
    Focuses,
    Leaves,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum FrameSays {
    Began {
        #[cfg_attr(test, ts(type = "number"))]
        number: u64,
    },
    Said {
        #[cfg_attr(test, ts(type = "number"))]
        number: u64,
        said: String,
    },
    Left {
        #[cfg_attr(test, ts(type = "number"))]
        number: u64,
    },
}

pub fn acts(message: &Value) -> bool {
    let said = message["said"].as_str().map(ViewSays::read);
    matches!(said, Some(Ok(ViewSays::Act { .. })))
}

static KEPT: Mutex<Vec<(Key, Value)>> = Mutex::new(vec![]);

fn kept(key: &Key) -> Option<Value> {
    let all = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let its = all.iter().find(|(its, _)| its == key);
    its.map(|(_, value)| value.clone())
}

fn keep(key: &Key, value: Option<Value>) {
    let mut all = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|(its, _)| its != key);
    if let Some(value) = value {
        all.insert(0, (key.clone(), value));
        all.truncate(MOST_KEPT);
    }
}

#[derive(Clone)]
pub struct ServesPages(Arc<Mutex<Addresses<Document>>>);

impl ServesPages {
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
    pub key: Key,
    pub title: String,
    pub at: Option<Value>,
    pub files: PageFiles,
    pub data: Value,
    pub threads: Option<Value>,
}

impl Page {
    pub fn of(
        (gateway, extension, on): (DeviceId, &str, On),
        (from, page): (&str, &InHtml),
        title: &str,
        at: Option<&Value>,
    ) -> Option<Self> {
        Some(Self {
            key: Key {
                gateway,
                extension: extension.to_owned(),
                from: from.to_owned(),
                on,
                hash: page.hash.clone(),
            },
            title: title.to_owned(),
            at: at.filter(|at| !at.is_null()).cloned(),
            files: page.files.clone()?,
            data: page.data.clone(),
            threads: page.threads.clone(),
        })
    }

    fn draws(&self) -> ViewHears {
        ViewHears::Draws {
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

struct Shown {
    page: Page,
    number: u64,
    has_begun: bool,
    loads: u8,
    opens: Option<(u64, Option<Value>)>,
    waits: BTreeSet<u64>,
}

pub struct Html<V> {
    view: V,
    before: &'static str,
    frames: String,
    serves: ServesPages,
    token: String,
    is_ready: bool,
    look: Option<Look>,
    shown: Option<Shown>,
    last: u64,
}

impl<V: View> Html<V> {
    pub fn new(view: V, frames: String, before: &'static str) -> Self {
        Self {
            view,
            before,
            frames,
            serves: ServesPages(Arc::new(Mutex::new(Addresses::new(Gates::default())))),
            token: format!("{:032x}", rand::rng().random::<u128>()),
            is_ready: false,
            look: None,
            shown: None,
            last: 0,
        }
    }

    pub fn view(&self) -> &V {
        &self.view
    }

    pub fn serves(&self) -> &ServesPages {
        &self.serves
    }

    pub fn is_shown(&self) -> bool {
        self.is_ready && self.shown.is_some()
    }

    pub fn shows_in(&self) -> Option<&Key> {
        self.shown.as_ref().map(|its| &its.page.key)
    }

    fn tell(&self, hears: &FrameHears) {
        if self.is_ready {
            let told = json!(hears);
            self.view.run(&format!("meh.hear({told})"));
        }
    }

    fn pass(&self, hears: &ViewHears) {
        if let Some(shown) = self.shown.as_ref().filter(|its| its.has_begun) {
            self.tell(&FrameHears::Passes {
                number: shown.number,
                said: json!(hears).to_string(),
            });
        }
    }

    pub fn looks(&mut self, look: &Look) {
        if self.look.as_ref() == Some(look) {
            return;
        }
        self.look = Some(*look);
        self.tells_looks();
        self.pass(&ViewHears::Looks {
            theme: look.theme_of_a_page(),
            style: look.style_of_a_page(),
        });
        if self.shown.as_ref().is_some_and(|its| its.number == 0) {
            self.loads();
        }
    }

    fn tells_looks(&self) {
        if let Some(look) = &self.look {
            self.tell(&FrameHears::Looks {
                theme: look.theme_of_a_page(),
                ground: look.colours.ink.to_string(),
            });
        }
    }

    pub fn shows(&mut self, page: Page) {
        match &mut self.shown {
            Some(shown) if shown.page.key == page.key => {
                let opened = shown.opens.take_if(|(_, at)| *at == page.at);
                let is_new = shown.page != page;
                shown.page = page;
                if is_new {
                    let draws = shown.page.draws();
                    self.pass(&draws);
                }
                if let Some((id, _)) = opened {
                    self.pass(&ViewHears::Answers { id, result: None });
                }
            }
            _ => {
                self.leaves();
                self.shown = Some(Shown {
                    page,
                    number: 0,
                    has_begun: false,
                    loads: 0,
                    opens: None,
                    waits: BTreeSet::new(),
                });
                self.loads();
            }
        }
    }

    fn loads(&mut self) {
        let (Some(shown), Some(look), true) = (&mut self.shown, &self.look, self.is_ready) else {
            return;
        };
        self.last += 1;
        shown.number = self.last;
        shown.loads += 1;
        shown.has_begun = false;
        shown.opens = None;
        shown.waits.clear();
        let document = shown.page.files.document(&Starts {
            before: self.before,
            theme: look.theme_of_a_page(),
            style: &look.style_of_a_page(),
            kept: kept(&shown.page.key).as_ref(),
        });
        let mut addresses = self.serves.0.lock().unwrap_or_else(PoisonError::into_inner);
        addresses.clear();
        let path = addresses.make(shown.number, document);
        drop(addresses);
        let (number, title) = (shown.number, shown.page.title.clone());
        self.tell(&FrameHears::Shows {
            number,
            at: format!("{}{path}", self.frames),
            title: &title,
        });
    }

    pub fn leaves(&mut self) {
        if self.shown.take().is_some() {
            let mut addresses = self.serves.0.lock().unwrap_or_else(PoisonError::into_inner);
            addresses.clear();
            drop(addresses);
            self.tell(&FrameHears::Leaves);
        }
    }

    pub fn focuses(&self) {
        self.tell(&FrameHears::Focuses);
    }

    pub fn couldnt_open(&mut self, at: Option<&Value>, why: &str) -> bool {
        let shown = self.shown.as_mut();
        let opens = shown.and_then(|its| its.opens.take_if(|(_, its)| its.as_ref() == at));
        if let Some((id, _)) = opens {
            let why = why.to_owned();
            self.pass(&ViewHears::Fails { id, why });
        }
        opens.is_some()
    }

    pub fn heard(&mut self, message: &Value) -> Option<Wants> {
        if message["call"] == "ready" {
            self.is_ready = true;
            self.tell(&FrameHears::Start { token: &self.token });
            self.tells_looks();
            self.loads();
            return None;
        }
        if message["token"] != *self.token {
            return None;
        }
        let says = FrameSays::deserialize(message).ok()?;
        let shown = self.shown.as_mut()?;
        match says {
            FrameSays::Began { number } if number == shown.number => {
                shown.has_begun = true;
                let draws = shown.page.draws();
                let look = self.look?;
                self.pass(&ViewHears::Looks {
                    theme: look.theme_of_a_page(),
                    style: look.style_of_a_page(),
                });
                self.pass(&draws);
                None
            }
            FrameSays::Left { number } if number == shown.number => {
                if shown.loads > COMES_BACK {
                    self.tell(&FrameHears::Leaves);
                } else {
                    self.loads();
                }
                None
            }
            FrameSays::Said { number, said } if number == shown.number => self.said(&said),
            _ => None,
        }
    }

    fn said(&mut self, said: &str) -> Option<Wants> {
        let says = match ViewSays::read(said) {
            Ok(says) => says,
            Err(why) => {
                let id = ViewSays::id_of(said)?;
                self.pass(&ViewHears::Fails { id, why });
                return None;
            }
        };
        match self.wants(says) {
            Ok(wants) => wants,
            Err((id, why)) => {
                let why = why.to_owned();
                self.pass(&ViewHears::Fails { id, why });
                None
            }
        }
    }

    fn wants(&mut self, says: ViewSays) -> Result<Option<Wants>, (u64, &'static str)> {
        let Some(shown) = &mut self.shown else {
            return Ok(None);
        };
        let number = shown.number;
        let is_full = shown.waits.len() >= MOST_CALLS;
        Ok(Some(match says {
            ViewSays::Open { id, leads } => return self.opens(id, leads).map_err(|why| (id, why)),
            ViewSays::Act {
                id,
                does,
                about,
                confirm,
            } => {
                if !matches!(shown.page.key.on, On::Thread(_)) {
                    return Err((id, NO_ACTIONS));
                }
                if is_full {
                    return Err((id, TOO_MANY));
                }
                shown.waits.insert(id);
                let mut action = json!({"does": does});
                if let Some(about) = about {
                    action["about"] = about;
                }
                Wants::Act {
                    call: Call { number, id },
                    does,
                    action,
                    confirm: confirm.filter(|its| !its.trim().is_empty()),
                }
            }
            ViewSays::Details { id, thread } => {
                let key = &shown.page.key;
                let on = match key.on {
                    On::Thread(thread) => PageWithThreads::Thread { thread },
                    On::Project(project) => PageWithThreads::Project { project },
                    On::Account => return Err((id, NO_THREADS)),
                };
                if shown.page.threads.is_none() {
                    return Err((id, NO_THREADS));
                }
                let its = thread.parse().ok().filter(|_| shown.page.has(&thread));
                let thread = its.ok_or((id, NOT_OURS))?;
                if is_full {
                    return Err((id, TOO_MANY));
                }
                shown.waits.insert(id);
                Wants::Details {
                    call: Call { number, id },
                    asks: LookAtThread {
                        extension: key.extension.clone(),
                        thread,
                        on,
                        from: key.from.clone(),
                    },
                }
            }
            ViewSays::Keep { value } => {
                keep(&shown.page.key, value);
                return Ok(None);
            }
            ViewSays::Key {
                key,
                ctrl,
                meta,
                alt,
                shift,
            } => Wants::Key {
                key,
                ctrl,
                meta,
                alt,
                shift,
            },
            ViewSays::Released { key } => Wants::Released(key),
            ViewSays::Pressed => Wants::Pressed,
        }))
    }

    fn opens(&mut self, id: u64, leads: Leads) -> Result<Option<Wants>, &'static str> {
        let wants = match leads {
            Leads::Thread { thread } => Wants::Thread(thread.parse().map_err(|_| NO_THREAD)?),
            Leads::Link { link } => {
                let is_mehs = read_link(&link).is_some() || read_extension_page(&link).is_some();
                if !is_mehs && local_port(&link).is_none() && !opens_outside(&link) {
                    return Err(NO_LINK);
                }
                Wants::Link(link)
            }
            Leads::At { at, replace } => {
                let Some(shown) = &mut self.shown else {
                    return Ok(None);
                };
                let to = Some(at.clone()).filter(|at| !at.is_null());
                let is_here = shown.page.at == to && shown.opens.is_none();
                let before = shown.opens.replace((id, to));
                if let Some((id, _)) = before {
                    self.pass(&ViewHears::Answers { id, result: None });
                }
                if is_here {
                    self.answers_the_open();
                    return Ok(None);
                }
                return Ok(Some(Wants::Open { at, replace }));
            }
        };
        self.pass(&ViewHears::Answers { id, result: None });
        Ok(Some(wants))
    }

    fn answers_the_open(&mut self) {
        let opens = self.shown.as_mut().and_then(|its| its.opens.take());
        if let Some((id, _)) = opens {
            self.pass(&ViewHears::Answers { id, result: None });
        }
    }

    pub fn answers(&mut self, call: Call, answer: Result<Value, String>) -> bool {
        let shown = self.shown.as_mut();
        let its = shown.filter(|its| its.number == call.number);
        if !its.is_some_and(|its| its.waits.remove(&call.id)) {
            return false;
        }
        let id = call.id;
        self.pass(&match answer {
            Ok(result) => ViewHears::Answers {
                id,
                result: Some(result),
            },
            Err(why) => ViewHears::Fails { id, why },
        });
        true
    }

    pub fn wasnt_confirmed(&mut self, call: Call) {
        self.answers(call, Err(NOT_CONFIRMED.to_owned()));
    }

    pub fn did(&mut self, call: Call, told: &Told, ended: Option<&Ended<Clicked>>) -> bool {
        let answer = match (told.get(), ended) {
            (Some(did), _) => Ok(json!(did)),
            (None, Some(Err(not_done))) if not_done.may_have_arrived => {
                let why = not_done.why.clone();
                Ok(json!(Did::MayHaveWorked { why }))
            }
            (None, Some(Err(not_done))) => Err(not_done.why.clone()),
            (None, _) => Err(NOBODY.to_owned()),
        };
        self.answers(call, answer)
    }
}
