use crate::{
    actions::SignsIn,
    addresses::{self, Addresses},
    automations::{self, AutomationFindingRow},
    blocks::{self, decode},
    client_state::{Changed, ClientState, Ended},
    conversation_status::{AwaitedThread, OnPage, OutOfReach},
    crashes::Crashes,
    display_names::Names,
    domain_proxy::Gates,
    drafts::{Of, Written, Wrote},
    file_download,
    files::Linked,
    hold_reason::{self, Held},
    html_frames,
    link::{Asked, Following, Link, Since},
    load_trace::{LoadTrace, Screen},
    local::collections::Picture,
    local_host::LocalHost,
    now_ms,
    outbox::is_starting,
    pending_messages::{ReadBlob, Sending},
    permissions::{self, AwaitedSignInKind, AwaitedSignInRow, PermissionRow, PermissionStage},
    read_link,
    send_trace::SendTrace,
    subthreads,
    task_output::Printed,
    theme::ThemePalette,
    thread_cache::{Copy, Mark, Now, OLDER_TURNS, Saves, ThreadCache, Which},
    unavailable::{self, Absent},
    webview_inbound::{
        self, About, BlockRef, Finding, FrameOf, GalleryItem, Heard, MediaIs, Opens, Place,
        WebviewCall,
    },
    webview_outbound::{
        Answering, AppReply, BesideBlock, Comes, ConversationView, GalleryEntry, Host, Platform,
        WebviewMessage,
    },
    workflow::WorkflowProgress,
};
use meh_link::{
    api::{
        ErrorCode, Index, Listed, ScreenRef, StartThread, ThreadNews, TurnPage,
        threads::{
            AnswerQuestion, CallInlineApp, EventList, FindInThread, FoundInThread, GiveSecret,
            ListEvents, ListTurns, ReadTurn,
        },
    },
    client::ClientError,
    habitat::HabitatKind,
};
use meh_proto::{
    cards::{self, Kind},
    compact_events::Turn,
    content::{
        Block, Data, Looks,
        frame::{Hosts, policy},
    },
    event::{Awaited, Event, EventKind, Live, Step},
    id::{
        AutomationId, AutomationRunId, DeviceId, EditId, MessageId, PermissionId, QuestionId,
        SecretRequestId, ThreadId,
    },
    pr_card_view::PrCardView,
    thread::Does,
    widget::Widget,
};
use rand::RngExt as _;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    convert::Infallible,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::Span;

fn step_at(mut events: EventList, seq: u64) -> Option<(Step, Option<Widget>)> {
    let widget = events.widgets.remove(&seq);
    let step = events
        .items
        .into_iter()
        .find_map(|event| match event.kind {
            EventKind::Step(step) if event.seq == seq => Some(step),
            _ => None,
        })?;
    Some((step, widget))
}

fn away_since_ms(index: &Index, listed: &Listed) -> Option<u64> {
    let gone = || index.device(listed.worker).seen_ms;
    let is_away = listed.status.is_away;
    is_away.then(|| gone().unwrap_or(listed.summary.last_active_ms))
}

mod files;
mod media;

fn decode_reply_snapshot(encoded: &str) -> Option<Vec<u8>> {
    const MAX_SNAPSHOT_BYTES: usize = 512 * 1024;
    let raw = encoded
        .split_once(";base64,")
        .map_or(encoded, |(_, rest)| rest)
        .trim();
    if raw.is_empty() || raw.len() > (MAX_SNAPSHOT_BYTES * 4 / 3) + 16 {
        return None;
    }
    let bytes = crate::blocks::decode(raw)?;
    (!bytes.is_empty() && bytes.len() <= MAX_SNAPSHOT_BYTES).then_some(bytes)
}

#[cfg(test)]
mod tests;

use files::{FileMeta, FileUpdate, LinkedFiles, check_for_update, file_uri, shown_path, wait_for};
pub use media::ServedMedia;

const DRAW: &str = "draw";
const GONE: &str = "it isn't there anymore";
const ONLY_WHATS_LOADED: &str = "Only loaded messages were searched.";
const KEEPS_CRASHING: &str = "it keeps crashing";
const OLDER_AGAIN_AFTER: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(60),
];

const STALLS_AFTER: Duration = Duration::from_secs(5);
const MOST_SECONDS: f64 = 3600.;
const TELLS_EVERY: Duration = Duration::from_millis(100);
const BRINGS_AT_ONCE: usize = 8;

pub trait View {
    fn run(&self, script: &str);
    fn reload(&self);
}

pub struct Own {
    pub host: Host,
    pub frames: String,
    pub gates: Gates,
    pub this_device: &'static str,
    pub traces: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Around {
    pub look: ThemePalette,
    pub pace: f32,
    pub workers_here: BTreeSet<DeviceId>,
}

struct Setup {
    look: ThemePalette,
    pace: f32,
    names: Names,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    No,
    Loading,
    Offline,
    Gone,
    Crashed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wants {
    Unsent(Changed),
    Answers {
        question: QuestionId,
        typed: String,
    },
    ReviewPermission(PermissionId),
    ConnectAwaited(meh_link::shared::ToolOwner, AwaitedSignInKind),
    CancelAwaited(meh_link::shared::ToolOwner),
    DiscussAutomationFinding(AutomationRunId),
    DismissAutomationFinding(AutomationRunId),
    PauseAutomation(AutomationId),
    EditAutomation(AutomationId),
    Thread(ThreadId),
    ThreadThing {
        thread: ThreadId,
        at: BlockRef,
        title: String,
        kind: meh_proto::shown_item::Kind,
        in_tab: bool,
    },
    Link(String),
    LinkOutside(String),
    Panel(Opens, String, bool),
    Gallery {
        items: Vec<GalleryItem>,
        at: usize,
        in_tab: bool,
    },
    Screen(ScreenRef, bool),
    SignIn,
    TurnOn,
    ChangeLimit,
    Copy(String),
    ReplyTo(meh_proto::event::ReplyTo, Option<Vec<u8>>),
    GalleryAt(usize),
    CopyBlock(BlockRef),
    SaveBlock(BlockRef),
    CopyFile(String),
    SaveFile(String),
    Place(Option<Place>),
    Key {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    Released(String),
    Closable,
    Queues,
    System {
        less_motion: bool,
    },
    Pressed,
    Entered,
    Refresh,
    Finding(Finding),
    SearchThreads(String),
}

pub struct Came {
    opened: u64,
    subscription: u64,
    what: What,
}

enum What {
    News(ThreadNews),
    Older(Box<TurnPage>),
    OlderLocal(Vec<Event>),
    Step(u64, Option<(Step, Option<Widget>)>),
    Turn(u64, Option<Turn>),
    TurnLocal(u64, Turn),
    Matches(FindInThread, Option<FoundInThread>),
    Media(String, Comes),
    FileRefreshed {
        path: String,
        result: Result<FileUpdate, ClientError>,
    },
    Only(BlockRef, Result<EventList, ClientError>),
    Gallery(Vec<GalleryItem>, usize, Result<Vec<Event>, ClientError>),
    AppAnswered(AppCall, Result<Value, ClientError>),
    SecretTold(SecretRequestId, Result<(), ClientError>),
    Settled(Option<(About, Option<MessageId>)>, Ended, Option<EditId>),
}

#[derive(Clone, Copy, PartialEq)]
struct AppCall {
    page: u64,
    id: u64,
}

struct Mail {
    opened: u64,
    subscription: u64,
    comes: UnboundedSender<Came>,
}

impl Mail {
    fn send(&self, what: What) -> bool {
        let came = Came {
            opened: self.opened,
            subscription: self.subscription,
            what,
        };
        self.comes.send(came).is_ok()
    }
}

struct Open {
    addresses: Addresses<FrameOf>,
    files: LinkedFiles,
    link: Option<Link>,
    thread: Option<ThreadId>,
    copy: Option<Copy>,
    only: Vec<Event>,
    sending: Sending,
}

impl Open {
    fn events(&self) -> &[Event] {
        if !self.only.is_empty() {
            &self.only
        } else if let Some(copy) = &self.copy {
            &copy.events
        } else {
            &[]
        }
    }
}

#[derive(Clone)]
pub struct Serves {
    open: Arc<Mutex<Open>>,
    copies: ThreadCache,
}

pub struct Framed {
    pub policy: String,
    pub html: Vec<u8>,
}

const NOT_HERE: &str = "Page not found";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotShown {
    Cleared,
    NoPreview,
    RangeNotSatisfiable,
    NotNow,
}

impl NotShown {
    pub fn status(&self) -> u16 {
        match self {
            Self::Cleared => 410,
            Self::NoPreview => 422,
            Self::RangeNotSatisfiable => 416,
            Self::NotNow => 404,
        }
    }
}

impl From<ClientError> for NotShown {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Refused {
                code: ErrorCode::Gone,
                ..
            } => Self::Cleared,
            ClientError::Refused {
                code: ErrorCode::NoPreview | ErrorCode::DeviceTooOld | ErrorCode::UnknownRequest,
                ..
            } => Self::NoPreview,
            _ => Self::NotNow,
        }
    }
}

impl Serves {
    fn lock(&self) -> MutexGuard<'_, Open> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn media(
        &self,
        path: &str,
        then: impl FnOnce(Result<(String, Vec<u8>), NotShown>) + Send + 'static,
    ) {
        self.media_range(path, None, move |found| {
            then(found.map(|served| (served.mime, served.bytes)))
        });
    }

    pub fn media_range(
        &self,
        path: &str,
        range: Option<&str>,
        then: impl FnOnce(Result<ServedMedia, NotShown>) + Send + 'static,
    ) {
        let range = range.map(str::to_owned);
        let Some(route) = media::parse_route(path) else {
            return then(Err(NotShown::NotNow));
        };
        let (which, is_preview) = match route {
            media::MediaRoute::Video(req) => {
                let asked = {
                    let open = self.lock();
                    match req {
                        media::VideoRequest::File { linked, part } => {
                            let is_its = open.thread == Some(linked.thread);
                            open.link.clone().filter(|_| is_its).map(|link| {
                                (
                                    link,
                                    linked.thread,
                                    meh_link::api::files::VideoSource::Linked { link: linked.path },
                                    part,
                                )
                            })
                        }
                        media::VideoRequest::Blob { thread, blob, part } => {
                            if let Some(source) = open.sending.blob(blob) {
                                let mime = source.mime().to_owned();
                                drop(open);
                                if part == "info.json" {
                                    let info = meh_proto::media::VideoInfo::range_only(0, mime);
                                    let bytes = serde_json::to_vec(&info).unwrap_or_default();
                                    return then(Ok(ServedMedia::ok(
                                        "application/json".to_owned(),
                                        bytes,
                                    )));
                                }
                                return then(Err(NotShown::NoPreview));
                            }
                            let is_its = open.thread == Some(thread);
                            let source = match open.files.by_id(blob) {
                                Some(linked) => {
                                    meh_link::api::files::VideoSource::Linked { link: linked.path }
                                }
                                None => meh_link::api::files::VideoSource::Attached { blob },
                            };
                            open.link
                                .clone()
                                .filter(|_| is_its)
                                .map(|link| (link, thread, source, part))
                        }
                    }
                };
                let Some((link, thread, source, part)) = asked else {
                    return then(Err(NotShown::NotNow));
                };
                link.clone().spawn(async move {
                    then(media::fetch_video_part(&link, thread, source, part, range).await);
                });
                return;
            }
            media::MediaRoute::File(linked) => {
                if let Some(range) = range {
                    let asked = {
                        let open = self.lock();
                        let is_its = open.thread == Some(linked.thread);
                        open.link.clone().filter(|_| is_its)
                    };
                    let Some(link) = asked else {
                        return then(Err(NotShown::NotNow));
                    };
                    link.clone().spawn(async move {
                        then(media::fetch_file_range(&link, linked, &range).await);
                    });
                    return;
                }
                let asked = {
                    let mut open = self.lock();
                    let is_its = open.thread == Some(linked.thread);
                    let link = open.link.clone().filter(|_| is_its);
                    link.map(|link| {
                        let rx = open.files.hold(&link, linked, false);
                        (link, rx)
                    })
                };
                let Some((link, rx)) = asked else {
                    return then(Err(NotShown::NotNow));
                };
                link.spawn(async move {
                    let asked = wait_for(rx)
                        .await
                        .map(|it| ServedMedia::ok(it.mime, it.bytes));
                    then(asked.map_err(NotShown::from));
                });
                return;
            }
            media::MediaRoute::Icon(sum) => {
                if let Some(bytes) = self.copies.cached_icon(&sum) {
                    return then(Ok(ServedMedia::ok("image/png".to_owned(), bytes)));
                }
                let Some(link) = self.lock().link.clone() else {
                    return then(Err(NotShown::NotNow));
                };
                let asked = self.copies.icon(&link, sum);
                link.spawn(async move {
                    let served = asked
                        .await
                        .map(|bytes| ServedMedia::ok("image/png".to_owned(), bytes))
                        .map_err(NotShown::from);
                    then(served);
                });
                return;
            }
            media::MediaRoute::Preview(which) => (which, true),
            media::MediaRoute::Light(which) | media::MediaRoute::Blob(which) => (which, false),
        };
        enum AskedMedia {
            Blob(Link, Asked<Picture>),
            BlobRange(Link, ThreadId, meh_proto::id::BlobId, String),
            File(Link, tokio::sync::watch::Receiver<Now>),
            FileRange(Link, Linked, String),
        }
        let asked = {
            let mut open = self.lock();
            if let Some(source) = open.sending.blob(which.blob) {
                let is_there = !is_preview || Kind::of_type(source.mime()) == Kind::Picture;
                if !is_there {
                    drop(open);
                    return then(Err(NotShown::NoPreview));
                }
                if let Some((mime, bytes)) = source.in_memory() {
                    drop(open);
                    return then(media::slice_bytes(mime, bytes, range.as_deref()));
                }
                let is_its = open.thread == Some(which.thread);
                let link = open.link.clone().filter(|_| is_its);
                let serves = self.clone();
                drop(open);
                let read = move || match source.read() {
                    ReadBlob::Bytes(mime, bytes) => Ok((mime, bytes)),
                    ReadBlob::NotFound => {
                        let again = serves.lock().sending.blob(which.blob);
                        match again.map(|again| again.read()) {
                            Some(ReadBlob::Bytes(mime, bytes)) => Ok((mime, bytes)),
                            _ => Err(None),
                        }
                    }
                    ReadBlob::Missing => Err(Some(NotShown::NotNow)),
                };
                if let Some(link) = link {
                    let serves_fallback = self.clone();
                    let fetch_link = link.clone();
                    link.spawn(async move {
                        match meh_telemetry::blocking(read).await {
                            Ok(Ok((mime, bytes))) => {
                                then(media::slice_bytes(mime, bytes, range.as_deref()))
                            }
                            Ok(Err(Some(err))) => then(Err(err)),
                            Ok(Err(None)) | Err(_) if which.mark.is_some() => {
                                if !is_preview && let Some(range) = range {
                                    then(
                                        media::fetch_blob_range(
                                            &fetch_link,
                                            which.thread,
                                            which.blob,
                                            &range,
                                        )
                                        .await,
                                    );
                                } else {
                                    let asked = match is_preview {
                                        true => serves_fallback.copies.preview(&fetch_link, which),
                                        false => serves_fallback.copies.whole(&fetch_link, which),
                                    };
                                    let asked =
                                        asked.await.map(|it| ServedMedia::ok(it.mime, it.bytes));
                                    then(asked.map_err(NotShown::from));
                                }
                            }
                            Ok(Err(None)) | Err(_) => then(Err(NotShown::NotNow)),
                        }
                    });
                } else {
                    std::thread::spawn(move || match read() {
                        Ok((mime, bytes)) => {
                            then(media::slice_bytes(mime, bytes, range.as_deref()))
                        }
                        Err(Some(err)) => then(Err(err)),
                        Err(None) => then(Err(NotShown::NotNow)),
                    });
                }
                return;
            }
            let is_its = open.thread == Some(which.thread);
            let link = open.link.clone().filter(|_| is_its);
            if let Some(linked) = open.files.by_id(which.blob) {
                if is_preview {
                    let known = open.files.mime_of(which.blob);
                    let mime = known
                        .as_deref()
                        .or_else(|| cards::mime_of(&linked.path))
                        .unwrap_or("");
                    if Kind::of_type(mime) != Kind::Picture {
                        drop(open);
                        return then(Err(NotShown::NoPreview));
                    }
                }
                link.map(|link| match range {
                    Some(range) if !is_preview => AskedMedia::FileRange(link, linked, range),
                    _ => {
                        let rx = open.files.hold(&link, linked, false);
                        AskedMedia::File(link, rx)
                    }
                })
            } else {
                link.map(|link| match range {
                    Some(range) if !is_preview => {
                        AskedMedia::BlobRange(link, which.thread, which.blob, range)
                    }
                    _ => {
                        let asked = match is_preview {
                            true => self.copies.preview(&link, which),
                            false => self.copies.whole(&link, which),
                        };
                        AskedMedia::Blob(link, asked)
                    }
                })
            }
        };
        match asked {
            None => then(Err(NotShown::NotNow)),
            Some(AskedMedia::Blob(link, asked)) => {
                link.spawn(async move {
                    let asked = asked.await.map(|it| ServedMedia::ok(it.mime, it.bytes));
                    then(asked.map_err(NotShown::from));
                });
            }
            Some(AskedMedia::BlobRange(link, thread, blob, range)) => {
                link.clone().spawn(async move {
                    then(media::fetch_blob_range(&link, thread, blob, &range).await);
                });
            }
            Some(AskedMedia::File(link, rx)) => {
                link.spawn(async move {
                    let asked = wait_for(rx)
                        .await
                        .map(|it| ServedMedia::ok(it.mime, it.bytes));
                    then(asked.map_err(NotShown::from));
                });
            }
            Some(AskedMedia::FileRange(link, linked, range)) => {
                link.clone().spawn(async move {
                    then(media::fetch_file_range(&link, linked, &range).await);
                });
            }
        }
    }

    pub fn frame(&self, path: &str, then: impl FnOnce(Result<Framed, String>) + Send + 'static) {
        let ours = |html: &str| Framed {
            policy: policy(&Hosts::default()),
            html: html.into(),
        };
        let mut open = self.lock();
        let at = match open.addresses.take(path) {
            Some(FrameOf::Card { at }) => at,
            Some(FrameOf::Mermaid) => {
                drop(open);
                return then(Ok(Framed {
                    policy: meh_pages::mermaid_policy(),
                    html: meh_pages::mermaid_viewer().to_vec(),
                }));
            }
            other => {
                drop(open);
                let html = other.map_or(addresses::LEFT, |_| meh_pages::MODEL_VIEWER);
                return then(Ok(ours(html)));
            }
        };
        enum FrameBytes {
            Ready(Vec<u8>),
            Blob(Asked<Picture>),
            File(tokio::sync::watch::Receiver<Now>),
        }
        let found = {
            let from = open.link.clone().zip(open.thread);
            from.and_then(|(link, thread)| {
                let (hosts, before, data) = {
                    let frame = html_frames::at(at, open.events())?;
                    let before = match frame.is_shown {
                        true => meh_pages::BEFORE_A_SHOWN_PAGE,
                        false => "",
                    };
                    (
                        frame.hosts,
                        before,
                        (frame.data.clone(), frame.mark.map(str::to_owned)),
                    )
                };
                let (data, mark) = data;
                let data = match data {
                    Data::Text(text) => FrameBytes::Ready(text.into_bytes()),
                    Data::Base64(text) => FrameBytes::Ready(decode(&text)?),
                    Data::Blob { id, .. } => match open.files.by_id(id) {
                        Some(linked) => FrameBytes::File(open.files.hold(&link, linked, false)),
                        None => {
                            let which = Which {
                                thread,
                                blob: id,
                                mark: mark.as_deref().and_then(Mark::read),
                                is_light: false,
                            };
                            FrameBytes::Blob(self.copies.whole(&link, which))
                        }
                    },
                };
                Some((link, hosts, before, data))
            })
        };
        let Some((link, hosts, before, data)) = found else {
            return then(Err(NOT_HERE.into()));
        };
        drop(open);
        let (serves, path) = (self.clone(), path.to_owned());
        let framed = move |data: Vec<u8>| {
            serves.lock().addresses.reaches(&path, hosts.all());
            Framed {
                policy: policy(&hosts),
                html: [before.as_bytes(), &data].concat(),
            }
        };
        match data {
            FrameBytes::Ready(data) => then(Ok(framed(data))),
            FrameBytes::Blob(asked) => link.spawn(async move {
                let data = asked.await.map_err(|error| error.to_string());
                then(data.map(|its| framed(its.bytes)));
            }),
            FrameBytes::File(rx) => link.spawn(async move {
                let data = wait_for(rx).await.map_err(|error| error.to_string());
                then(data.map(|its| framed(its.bytes)));
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Computer {
    name: Option<String>,
    is_offline: bool,
    local_host: Option<String>,
    opens_ports: bool,
}

impl<V> Drop for Conversation<V> {
    fn drop(&mut self) {
        self.serves.lock().addresses.clear();
    }
}

pub struct Conversation<V> {
    view: V,
    own: Own,
    token: String,
    ready: bool,
    crashes: Crashes,
    page_generation: u64,
    serves: Serves,
    shown: bool,
    waiting: Waiting,
    place: Option<Place>,
    finds: Option<(u64, Vec<String>)>,
    saves: Option<Saves>,
    starts: bool,
    started: Option<ThreadId>,
    listed: Option<Listed>,
    away_since_ms: Option<u64>,
    cut_off: Option<OutOfReach>,
    told: Option<OnPage>,
    opened: u64,
    subscription: u64,
    comes: UnboundedSender<Came>,
    following: Option<Following<()>>,
    asked_before: Option<(u64, Option<u64>)>,
    brings_older: Option<Following<()>>,
    brings_matches: Option<(FindInThread, Following<()>)>,
    partly_found: Option<FindInThread>,
    find_query: Option<String>,
    brings_media: VecDeque<(String, Following<()>)>,
    refresh_files: BTreeMap<String, Following<()>>,
    refresh_again: BTreeMap<String, bool>,
    setup: Option<Setup>,
    workers_here: BTreeSet<DeviceId>,
    inset: (f32, bool),
    strip: bool,
    strip_height: f32,
    conversation_view: ConversationView,
    number: Option<usize>,
    closable: bool,
    queues: bool,
    computer: Option<Computer>,
    made: Option<(ThreadId, Vec<PrCardView>)>,
    screens: Option<(ThreadId, Vec<ScreenRef>)>,
    subthreads: Option<(ThreadId, BTreeMap<ThreadId, subthreads::Now>)>,
    awaited_threads: BTreeMap<ThreadId, AwaitedThread>,
    held: Option<(ThreadId, Option<Held>)>,
    permissions: Option<(ThreadId, Vec<PermissionRow>)>,
    awaited_sign_ins: Option<(ThreadId, Vec<AwaitedSignInRow>)>,
    automation_findings: Option<(ThreadId, Vec<AutomationFindingRow>)>,
    absent: Option<(ThreadId, Option<Absent>)>,
    only: Option<(BlockRef, Block)>,
    only_file: Option<String>,
    gallery: Option<(Vec<GalleryEntry>, usize)>,
    has_expired: bool,
    cant_show: Option<String>,
    answering: Option<Answering>,
    opening: Option<LoadTrace>,
    starting_view: Option<Span>,
    drawing: Option<Span>,
    asking: Option<SendTrace>,
    printed: BTreeMap<String, Printed>,
    workflows: BTreeMap<String, WorkflowProgress>,
    live_status: Option<Live>,
    edits: BTreeMap<MessageId, EditId>,
    opened_artifact: Option<(ThreadId, meh_proto::id::ArtifactId)>,
}

fn comes(now: &Now, (bytes, of): (u64, u64), is_stalled: bool) -> Option<Comes> {
    let (part, words) = (
        file_download::part(bytes, of),
        file_download::so_far(bytes, of),
    );
    Some(match now {
        Now::Asked | Now::Comes { .. } if is_stalled => Comes::Stalled {
            part,
            words: match of {
                0 => crate::formatting::bytes(bytes),
                _ => words,
            },
        },
        Now::Asked => return None,
        Now::Comes { .. } => Comes::Coming { part, words },
        Now::Here(_) => Comes::Here,
        Now::Failed(error) => match NotShown::from((**error).clone()) {
            NotShown::Cleared => Comes::Cleared,
            _ => Comes::Failed,
        },
    })
}

async fn asks_until_it_answers(link: Link, older: ListTurns) -> Option<TurnPage> {
    let mut rests = OLDER_AGAIN_AFTER.into_iter();
    let mut rest = Duration::ZERO;
    loop {
        match link.ask(older).while_its_wanted().await {
            Ok(page) => return Some(page),
            Err(error) if !error.is_no_answer() => return None,
            Err(_) => {
                rest = rests.next().unwrap_or(rest);
                tokio::time::sleep(rest).await;
            }
        }
    }
}

fn resume_from(copy: Option<&Copy>) -> Since {
    let after = copy.map_or(0, Copy::goes_on_from);
    let widgets_after = copy
        .filter(|_| after > 0)
        .map(|copy| copy.widgets_through.min(after));
    Since::Newest {
        after,
        widgets_after,
    }
}

impl<V: View> Conversation<V> {
    pub fn new(view: V, own: Own, copies: ThreadCache) -> (Self, UnboundedReceiver<Came>) {
        let (comes, came) = unbounded_channel();
        let open = Open {
            addresses: Addresses::new(own.gates.clone()),
            files: LinkedFiles::default(),
            link: None,
            thread: None,
            copy: None,
            only: vec![],
            sending: Sending::default(),
        };
        let serves = Serves {
            open: Arc::new(Mutex::new(open)),
            copies,
        };
        let conversation = Self {
            view,
            own,
            token: format!("{:032x}", rand::rng().random::<u128>()),
            ready: false,
            crashes: Crashes::default(),
            page_generation: 0,
            serves,
            shown: false,
            waiting: Waiting::No,
            place: None,
            finds: None,
            saves: None,
            starts: false,
            started: None,
            listed: None,
            away_since_ms: None,
            cut_off: None,
            told: None,
            opened: 0,
            subscription: 0,
            comes,
            following: None,
            asked_before: None,
            brings_older: None,
            brings_matches: None,
            partly_found: None,
            find_query: None,
            brings_media: VecDeque::new(),
            refresh_files: BTreeMap::new(),
            refresh_again: BTreeMap::new(),
            setup: None,
            workers_here: BTreeSet::new(),
            inset: (0., false),
            strip: false,
            strip_height: 0.,
            conversation_view: ConversationView::Summary,
            number: None,
            closable: false,
            queues: false,
            computer: None,
            made: None,
            screens: None,
            subthreads: None,
            awaited_threads: BTreeMap::new(),
            held: None,
            permissions: None,
            awaited_sign_ins: None,
            automation_findings: None,
            absent: None,
            only: None,
            only_file: None,
            gallery: None,
            has_expired: false,
            cant_show: None,
            answering: None,
            opening: None,
            starting_view: None,
            drawing: None,
            asking: None,
            printed: BTreeMap::new(),
            workflows: BTreeMap::new(),
            live_status: None,
            edits: BTreeMap::new(),
            opened_artifact: None,
        };
        (conversation, came)
    }

    pub fn view(&self) -> &V {
        &self.view
    }

    pub fn serves(&self) -> &Serves {
        &self.serves
    }

    fn lock(&self) -> MutexGuard<'_, Open> {
        self.serves.lock()
    }

    pub fn thread(&self) -> Option<ThreadId> {
        self.lock().thread
    }

    pub fn waiting(&self) -> Waiting {
        match self.keeps_crashing() {
            true => Waiting::Crashed,
            false => self.waiting,
        }
    }

    pub fn crashed(&mut self) {
        self.ready = false;
        self.reset_page_state();
        self.opening_failed("the page crashed");
        self.crashes.add();
        if !self.keeps_crashing() {
            self.view.reload();
        }
    }

    fn keeps_crashing(&self) -> bool {
        self.crashes.are_too_many()
    }

    fn reset_crashes(&mut self) {
        let gave_up = self.keeps_crashing();
        self.crashes.clear();
        if gave_up {
            self.view.reload();
        }
    }

    pub fn is_shown(&self) -> bool {
        self.ready && self.shown
    }

    pub fn shown_seq(&self) -> Option<u64> {
        let open = self.lock();
        open.copy
            .as_ref()
            .filter(|_| self.is_shown())
            .map(Copy::seq)
    }

    pub fn has_something_open(&self) -> bool {
        self.is_shown() && self.closable
    }

    pub fn has_a_queue(&self) -> bool {
        self.is_shown() && self.queues
    }

    pub fn strip_height(&self) -> f32 {
        if self.is_shown() && self.strip {
            self.strip_height
        } else {
            0.
        }
    }

    pub fn set_strip(&mut self, on: bool) {
        if self.strip != on {
            self.strip = on;
            if !on {
                self.strip_height = 0.;
            }
            self.tell_strip();
        }
    }

    pub fn conversation_view(&self) -> ConversationView {
        self.conversation_view
    }

    pub fn set_conversation_view(&mut self, view: ConversationView) {
        if self.conversation_view == view {
            return;
        }
        self.conversation_view = view;
        if self.shown && self.only.is_none() && self.gallery.is_none() {
            self.tell(&WebviewMessage::ViewMode { view });
        }
    }

    fn tell(&self, tells: &WebviewMessage) {
        if self.ready {
            self.run(tells.script());
        }
    }

    fn run(&self, script: Option<String>) {
        if let Some(script) = script {
            self.view.run(&script);
        }
    }

    pub fn set_up(&mut self, board: &ClientState, around: Around) {
        let own = board.link.as_ref().map(|link| link.paired().device);
        let own = own.map(|own| (own, self.own.this_device));
        let names = Names::of(&board.index, own);
        let Around { look, pace, .. } = around;
        self.workers_here = around.workers_here;
        let has_new_names = self.setup.as_ref().is_some_and(|was| was.names != names);
        match self.setup.replace(Setup { look, pace, names }) {
            None => self.begin(),
            Some(was) if was.look != look => self.tell(&WebviewMessage::Look { look: &look }),
            Some(_) => {}
        }
        if let Some(Setup { names, .. }) = self.setup.as_ref().filter(|_| has_new_names) {
            self.tell(&WebviewMessage::Names { names });
        }
        self.names_the_computer(board);
        let listed = self.thread().and_then(|id| board.index.threads.get(&id));
        let has_expired = listed.is_some_and(|listed| listed.summary.has_expired());
        if std::mem::replace(&mut self.has_expired, has_expired) != has_expired
            && self.shows_only_one()
        {
            self.load();
        }
    }

    pub fn cannot_run_pages(&mut self) {
        self.own.host.runs_pages = false;
    }

    fn begin(&self) {
        let Some(Setup { look, pace, names }) = &self.setup else {
            return;
        };
        self.tell(&WebviewMessage::Start {
            token: &self.token,
            host: &self.own.host,
            look,
            pace: *pace,
            names,
        });
        self.tell_inset();
        if self.strip {
            self.tell_strip();
        }
        self.tell_computer();
        self.tell_number();
        self.tell_made();
        self.tell_screens();
        self.tell_subthreads();
        self.tell_held();
        self.tell_permissions();
        self.tell_awaited_sign_ins();
        self.tell_automation_findings();
        self.tell_absent();
        self.tell_answering();
    }

    pub fn set_inset(&mut self, bottom: f32, can_join: bool) {
        let inset = (bottom.round(), can_join);
        if self.inset != inset {
            self.inset = inset;
            self.tell_inset();
        }
    }

    fn tell_inset(&self) {
        let (bottom, joined) = self.inset;
        self.tell(&WebviewMessage::Inset { bottom, joined });
    }

    fn tell_strip(&self) {
        self.tell(&WebviewMessage::Strip { on: self.strip });
    }

    fn names_the_computer(&mut self, board: &ClientState) {
        let thread = self.thread();
        let listed = thread.and_then(|thread| board.index.threads.get(&thread));
        let worker = listed.map(|listed| listed.worker);
        let away = worker.filter(|worker| !self.workers_here.contains(worker));
        let device = away.and_then(|worker| board.index.state.devices.get(&worker));
        let is_there = away.is_some_and(|worker| board.index.device(worker).is_there());
        let local_host = worker.and_then(|worker| LocalHost::of(&board.index.state, worker));
        let is_sandboxed = thread.is_some_and(|thread| {
            board.index.thread_habitat(thread) != Some(HabitatKind::Worktree)
        });
        let is_desktop = self.own.host.platform == Platform::Desktop;
        let computer = worker.map(|_| Computer {
            name: device.map(|device| device.name.clone()),
            is_offline: device.is_some() && !is_there,
            local_host: local_host.map(|host| host.name()),
            opens_ports: is_desktop && (away.is_none() || !is_sandboxed),
        });
        if self.computer != computer {
            self.computer = computer;
            self.tell_computer();
        }
    }

    fn tell_computer(&self) {
        let computer = self.computer.as_ref();
        self.tell(&WebviewMessage::Computer {
            name: computer.and_then(|its| its.name.as_deref()),
            is_offline: computer.is_some_and(|its| its.is_offline),
            local_host: computer.and_then(|its| its.local_host.as_deref()),
            opens_ports: computer.is_some_and(|its| its.opens_ports),
        });
    }

    pub fn set_number(&mut self, number: Option<usize>) {
        if self.number != number {
            self.number = number;
            self.tell_number();
        }
    }

    fn tell_number(&self) {
        let number = self.number;
        self.tell(&WebviewMessage::Choose { number });
    }

    fn tell_made(&self) {
        if let Some((thread, made)) = &self.made {
            self.tell(&WebviewMessage::Made {
                thread: *thread,
                made,
            });
        }
    }

    pub fn has_open(&mut self, thread: ThreadId, screens: Vec<ScreenRef>) {
        let screens = Some((thread, screens));
        if self.screens != screens {
            self.screens = screens;
            self.tell_screens();
        }
    }

    pub fn shows_a_screen(&self) -> bool {
        let is_one = |event: &Event| matches!(event.kind, EventKind::ScreenUsed { .. });
        self.read(|copy| copy.events.iter().any(is_one))
            .unwrap_or(false)
    }

    fn tell_screens(&self) {
        if let Some((thread, open)) = &self.screens {
            let thread = *thread;
            self.tell(&WebviewMessage::Screens { thread, open });
        }
    }

    fn tell_subthreads(&self) {
        if let Some((thread, now)) = &self.subthreads {
            let thread = *thread;
            self.tell(&WebviewMessage::Subthreads { thread, now });
        }
    }

    fn tell_held(&self) {
        if let Some((thread, held)) = &self.held {
            self.tell(&WebviewMessage::Held {
                thread: *thread,
                held: held.as_ref(),
            });
        }
    }

    fn tell_permissions(&self) {
        if let Some((thread, rows)) = &self.permissions {
            let thread = *thread;
            self.tell(&WebviewMessage::Permissions { thread, rows });
        }
    }

    fn tell_awaited_sign_ins(&self) {
        if let Some((thread, rows)) = &self.awaited_sign_ins {
            let thread = *thread;
            self.tell(&WebviewMessage::AwaitedSignIns { thread, rows });
        }
    }

    fn tell_automation_findings(&self) {
        if let Some((thread, rows)) = &self.automation_findings {
            let thread = *thread;
            self.tell(&WebviewMessage::AutomationFindings { thread, rows });
        }
    }

    fn tell_absent(&self) {
        if let Some((thread, absent)) = &self.absent {
            self.tell(&WebviewMessage::Absent {
                thread: *thread,
                absent: absent.as_ref(),
            });
        }
    }

    pub fn has_started(&mut self) -> Option<ThreadId> {
        self.started.take()
    }

    pub fn stands_still(&mut self, cut_off: Option<OutOfReach>) {
        if self.cut_off != cut_off {
            self.cut_off = cut_off;
            self.tell_summary();
        }
    }

    pub fn shows(&mut self, board: &ClientState) {
        self.names_the_computer(board);
        let Some(thread) = self.thread().filter(|_| self.only.is_none()) else {
            return;
        };
        let index = &board.index;
        let listed = index.threads.get(&thread);
        let all = listed.into_iter();
        let all = all.flat_map(|listed| listed.summary.pull_requests());
        let made = all.filter_map(|pr| PrCardView::by(pr, index.card_of(pr)));
        let made = Some((thread, made.collect()));
        if self.made != made {
            self.made = made;
            self.tell_made();
        }
        let subthreads = Some((thread, subthreads::of(index, thread)));
        if self.subthreads != subthreads {
            self.subthreads = subthreads;
            self.tell_subthreads();
        }
        let mut awaited_threads = BTreeMap::new();
        let mut collect = |waits: &[meh_proto::event::Wait]| {
            for wait in waits {
                let Awaited::Threads { threads } = &wait.what else {
                    continue;
                };
                for &id in threads {
                    if let Some(its) = index.threads.get(&id) {
                        awaited_threads.insert(
                            id,
                            AwaitedThread {
                                title: its.summary.title.clone(),
                                is_child: its.summary.parent == Some(thread),
                                is_over: its.status.is_over() || its.summary.archived.is_some(),
                            },
                        );
                    }
                }
            }
        };
        if let Some(listed) = listed {
            collect(&listed.summary.waits);
        }
        self.read(|copy| collect(&copy.summary.waits));
        let awaited_changed = self.awaited_threads != awaited_threads;
        if awaited_changed {
            self.awaited_threads = awaited_threads;
        }
        let held = Some((thread, hold_reason::of(index, thread)));
        if self.held != held {
            self.held = held;
            self.tell_held();
        }
        let rows = permissions::rows(index, board.this_app(), thread);
        let permissions = Some((thread, rows));
        if self.permissions != permissions {
            self.permissions = permissions;
            self.tell_permissions();
        }
        let awaited_rows = permissions::awaited_rows(index, board.this_app(), thread, |owner| {
            board
                .is_doing(|its: &SignsIn| its.connector == owner)
                .then(|| "Finish in your browser".to_owned())
        });
        let awaited_sign_ins = Some((thread, awaited_rows));
        if self.awaited_sign_ins != awaited_sign_ins {
            self.awaited_sign_ins = awaited_sign_ins;
            self.tell_awaited_sign_ins();
        }
        let finding_rows = automations::findings_for_thread(index, board.this_app(), thread);
        let automation_findings = Some((thread, finding_rows));
        if self.automation_findings != automation_findings {
            self.automation_findings = automation_findings;
            self.tell_automation_findings();
        }
        let absent = Some((thread, unavailable::of(board, thread)));
        if self.absent != absent {
            self.absent = absent;
            self.tell_absent();
        }
        self.show_unsent(thread, board);
        self.show_answering(thread, board);
        match listed {
            Some(listed) if is_starting(listed) => {}
            Some(listed) => {
                self.listed = Some(listed.clone());
                self.away_since_ms = away_since_ms(index, listed);
                self.goes_by_the_list();
                self.shows_permission_while_offline();
                self.tell_summary();
                self.keep_at_rest();
                self.starts_now(thread);
            }
            None if self.starts => self.waiting = Waiting::Gone,
            None => {}
        }
    }

    fn show_answering(&mut self, thread: ThreadId, board: &ClientState) {
        let answering = board.answering(thread);
        let asks = self.read(|copy| copy.summary.question).flatten();
        let is_still_here = self
            .answering
            .as_ref()
            .is_some_and(|it| asks == Some(it.question));
        let listed = board.index.threads.get(&thread);
        let is_over = listed.is_none_or(|listed| listed.summary.question != asks);
        if answering.is_none() && is_still_here && is_over {
            return;
        }
        if self.answering != answering {
            self.answering = answering;
            self.tell_answering();
        }
    }

    fn tell_answering(&self) {
        let answer = self.answering.as_ref();
        self.tell(&WebviewMessage::Answering { answer });
    }

    fn show_unsent(&mut self, thread: ThreadId, board: &ClientState) {
        let rows = board.unsent(thread);
        let isnt_going = |asking: &mut SendTrace| rows.iter().any(|row| asking.waits_as(row));
        if let Some(asking) = self.asking.take_if(isnt_going) {
            asking.failed("not_sent");
        }
        let is_new = self
            .lock()
            .sending
            .update(thread, rows, board.outbox(), &board.index);
        if is_new && self.shown {
            self.tell_sending(thread);
        }
    }

    fn tell_sending(&self, thread: ThreadId) {
        if self.ready {
            let script = {
                let open = self.lock();
                let messages = &open.sending.items(thread);
                WebviewMessage::Sending { messages }.script()
            };
            self.run(script);
        }
    }

    fn starts_now(&mut self, thread: ThreadId) {
        if std::mem::take(&mut self.starts) {
            self.waiting = Waiting::No;
            self.started = Some(thread);
            self.follow(thread, Since::Start);
        }
    }

    fn shows_permission_while_offline(&mut self) {
        let asks = self.permissions.as_ref().is_some_and(|(thread, rows)| {
            let mut waiting = rows.iter().map(|row| row.stage);
            self.thread() == Some(*thread) && waiting.any(|it| it == PermissionStage::Waiting)
        });
        let awaits = self
            .awaited_sign_ins
            .as_ref()
            .is_some_and(|(thread, rows)| self.thread() == Some(*thread) && !rows.is_empty());
        if (!asks && !awaits) || self.shown || self.waiting != Waiting::Offline {
            return;
        }
        let Some(listed) = &self.listed else { return };
        let mut summary = listed.summary.clone();
        summary.seq = 0;
        self.lock().copy = Some(Copy::starting(summary));
        self.load();
    }

    fn goes_by_the_list(&mut self) {
        if let Some(listed) = &self.listed {
            self.change(|copy| {
                if copy.summary.seq == listed.summary.seq {
                    copy.summary = listed.summary.clone();
                }
            });
        }
    }

    fn tell_summary(&mut self) {
        let now = self.on_page();
        if self.shown && self.told != now {
            if let Some(summary) = &now {
                self.tell(&WebviewMessage::Summary { summary });
            }
            self.told = now;
        }
    }

    pub fn open(&mut self, board: &ClientState, thread: ThreadId, place: Option<Place>) {
        let Some(link) = board
            .link
            .as_ref()
            .filter(|_| self.thread() != Some(thread))
        else {
            return;
        };
        let asking = self.asking.take().filter(|it| it.is_in(thread));
        self.close();
        self.reset_crashes();
        self.asking = asking;
        let listed = board.index.threads.get(&thread);
        let starting = listed.filter(|listed| is_starting(listed));
        if let Some(listed) = starting {
            self.saves = Some(self.serves.copies.saves(thread));
            self.starts = true;
            let copy = Copy::starting(listed.summary.clone());
            self.serve(link, thread, Some(copy));
            self.place = None;
            self.shows(board);
            return self.load();
        }
        self.opens(|| LoadTrace::of_thread(thread));
        let reading = self
            .opening
            .as_ref()
            .map(|opening| opening.step("read copy"));
        let (kept, saves) = self.serves.copies.open(thread);
        drop(reading);
        self.saves = Some(saves);
        let since = resume_from(kept.as_ref());
        let was_here = kept.is_some();
        self.serve(link, thread, kept);
        self.waiting = Waiting::Loading;
        self.place = place;
        if let Some(opening) = &mut self.opening {
            opening.was_here(was_here);
        }
        self.shows(board);
        if was_here {
            self.load();
        }
        self.follow(thread, since);
    }

    pub fn finish_refresh(&self) {
        self.tell(&WebviewMessage::Refreshed);
    }

    pub fn resubscribe(&mut self) {
        let is_followed = self.following.is_some() && self.waiting != Waiting::Gone;
        let Some(thread) = self.thread().filter(|_| is_followed) else {
            return;
        };
        let since = resume_from(self.lock().copy.as_ref());
        self.waiting = Waiting::Loading;
        self.follow(thread, since);
    }

    fn serve(&self, link: &Link, thread: ThreadId, copy: Option<Copy>) {
        let mut open = self.lock();
        open.addresses.clear();
        open.files.clear();
        open.only.clear();
        open.link = Some(link.clone());
        open.thread = Some(thread);
        open.copy = copy;
    }

    fn link(&self) -> Option<Link> {
        self.lock().link.clone()
    }

    fn mail(&self) -> Mail {
        Mail {
            opened: self.opened,
            subscription: self.subscription,
            comes: self.comes.clone(),
        }
    }

    fn follow(&mut self, thread: ThreadId, since: Since) {
        let Some(link) = self.link() else { return };
        let ask = || link.follow_thread(thread, since);
        let following = match &self.opening {
            Some(opening) => opening.within(ask),
            None => ask(),
        };
        self.subscription += 1;
        let mail = self.mail();
        self.following = Some(link.relay(following, move |news| mail.send(What::News(news))));
    }

    pub fn open_only(&mut self, link: &Link, thread: ThreadId, at: BlockRef, known: Option<Event>) {
        self.only = None;
        self.only_file = None;
        self.gallery = None;
        self.refresh_files.clear();
        self.refresh_again.clear();
        self.serve(link, thread, None);
        self.opens(|| LoadTrace::of(Screen::Block));
        if let Some(event) = known {
            return self.shows_only(at, event);
        }
        let asked = link.ask(ListEvents {
            thread,
            after: at.seq.saturating_sub(1),
            limit: None,
            whole: true,
            widgets: false,
        });
        self.bring(asked, move |events| What::Only(at, events));
    }

    pub fn open_file(
        &mut self,
        link: &Link,
        thread: ThreadId,
        path: String,
        mime: String,
        size: u64,
    ) {
        self.only = None;
        self.only_file = None;
        self.gallery = None;
        self.refresh_files.clear();
        self.refresh_again.clear();
        self.serve(link, thread, None);
        self.opens(|| LoadTrace::of(Screen::Block));
        let linked = Linked {
            thread,
            path: path.clone(),
        };
        let id = self.lock().files.register(linked, Some(mime.clone()));
        let kind = Kind::of_file(&mime, &path, false);
        let text = kind.is_text();
        let is_streamed = kind.is_streamed();
        let block = Block::Resource {
            uri: file_uri(&path),
            mime,
            data: Data::Blob {
                id,
                bytes: size,
                text,
            },
            looks: Looks::default(),
            card: None,
        };
        let at = BlockRef { seq: 0, index: 0 };
        let event = Event {
            seq: 0,
            at_ms: 0,
            kind: EventKind::Shown {
                by: String::new(),
                content: vec![block.clone()],
                title: None,
            },
        };
        self.lock().only = vec![event];
        self.only = Some((at, block));
        self.only_file = Some(path.clone());
        self.load();
        if is_streamed {
            self.refresh_one(path, true);
        }
    }

    pub fn open_gallery(
        &mut self,
        link: &Link,
        thread: ThreadId,
        items: Vec<GalleryItem>,
        at: usize,
        known_events: Vec<Event>,
    ) {
        self.only = None;
        self.only_file = None;
        self.gallery = None;
        self.refresh_files.clear();
        self.refresh_again.clear();
        self.serve(link, thread, None);
        self.opens(|| LoadTrace::of(Screen::Block));
        let mut missing: Vec<u64> = items
            .iter()
            .filter_map(|item| match item {
                GalleryItem::Block { at }
                    if known_events.iter().all(|event| event.seq != at.seq) =>
                {
                    Some(at.seq)
                }
                _ => None,
            })
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if missing.is_empty() {
            return self.shows_gallery(items, at, known_events);
        }
        let link = link.clone();
        let asked = link.clone().run(async move {
            let mut events = known_events;
            for seq in missing {
                let got = link
                    .ask(ListEvents {
                        thread,
                        after: seq.saturating_sub(1),
                        limit: Some(1),
                        whole: true,
                        widgets: false,
                    })
                    .await?;
                if let Some(event) = got.items.into_iter().find(|event| event.seq == seq) {
                    events.push(event);
                }
            }
            Ok(events)
        });
        self.bring(asked, move |events| What::Gallery(items, at, events));
    }

    fn shows_gallery(&mut self, items: Vec<GalleryItem>, at: usize, mut events: Vec<Event>) {
        let Some(thread) = self.thread() else { return };
        events.sort_by_key(|event| event.seq);
        events.dedup_by_key(|event| event.seq);
        let mut pictures = Vec::with_capacity(items.len());
        let mut open = self.lock();
        for item in items {
            match item {
                GalleryItem::Block { at } => {
                    let block = events
                        .iter()
                        .find(|event| event.seq == at.seq)
                        .and_then(|event| event.kind.content().get(at.index))
                        .cloned();
                    if let Some(block) = block {
                        pictures.push(GalleryEntry {
                            at,
                            block,
                            path: None,
                        });
                    }
                }
                GalleryItem::File { path, mime, bytes } => {
                    let mime = mime
                        .or_else(|| cards::mime_of(&path).map(str::to_owned))
                        .unwrap_or_else(|| "image/png".to_owned());
                    let id = open.files.register(
                        Linked {
                            thread,
                            path: path.clone(),
                        },
                        Some(mime.clone()),
                    );
                    let block = Block::Resource {
                        uri: file_uri(&path),
                        mime,
                        data: Data::Blob {
                            id,
                            bytes: bytes.unwrap_or(0),
                            text: false,
                        },
                        looks: Looks::default(),
                        card: None,
                    };
                    pictures.push(GalleryEntry {
                        at: BlockRef { seq: 0, index: 0 },
                        block,
                        path: Some(path),
                    });
                }
            }
        }
        open.only = events;
        drop(open);
        if pictures.is_empty() {
            self.cant_show = Some(GONE.to_owned());
            return;
        }
        let at = at.min(pictures.len() - 1);
        self.gallery = Some((pictures, at));
        self.load();
    }

    pub fn show_at(&mut self, at: usize) {
        let shown = if let Some((pictures, current)) = &mut self.gallery
            && !pictures.is_empty()
        {
            let at = at.min(pictures.len() - 1);
            *current = at;
            let next_file = pictures.get(at).and_then(|entry| entry.path.clone());
            Some((at, next_file))
        } else {
            None
        };
        if let Some((at, next_file)) = shown {
            self.tell(&WebviewMessage::ShowAt { at });
            if let Some(path) = next_file {
                self.refresh_one(path, false);
            }
        }
    }

    pub fn gallery_at(&self) -> Option<usize> {
        self.gallery.as_ref().map(|(_, at)| *at)
    }

    pub fn current_gallery_entry(&self) -> Option<&GalleryEntry> {
        let (pictures, at) = self.gallery.as_ref()?;
        pictures.get(*at)
    }

    pub fn look_at_file(&self, path: String, mime: String, size: u64) {
        if let Some(thread) = self.thread() {
            self.lock().files.invalidate(&Linked {
                thread,
                path: path.clone(),
            });
        }
        let block = Block::ResourceLink {
            uri: file_uri(&path),
            name: crate::files::name_of(&path),
            mime: Some(mime),
            bytes: Some(size),
            resource: None,
        };
        let entry = GalleryEntry {
            at: BlockRef { seq: 0, index: 0 },
            block,
            path: Some(path),
        };
        self.tell(&WebviewMessage::ViewPictures {
            pictures: &[entry],
            at: 0,
        });
    }

    fn shows_only(&mut self, at: BlockRef, event: Event) {
        let block = Some(&event).filter(|event| event.seq == at.seq);
        let block = block.and_then(|event| event.kind.content().get(at.index));
        let Some(block) = block.cloned() else {
            self.cant_show = Some(GONE.to_owned());
            return;
        };
        self.lock().only = vec![event];
        self.only = Some((at, block));
        self.load();
    }

    pub fn refresh_file(&mut self) {
        if let Some(path) = self.only_file.clone() {
            let mime = self
                .known_file_mime(&path)
                .or_else(|| cards::mime_of(&path).map(str::to_owned))
                .unwrap_or_else(|| "application/octet-stream".to_owned());
            let is_streamed = Kind::of_file(&mime, &path, false).is_streamed();
            self.refresh_one(path, is_streamed);
        } else if let Some((pictures, at)) = &self.gallery
            && let Some(path) = pictures.get(*at).and_then(|entry| entry.path.clone())
        {
            self.refresh_one(path, false);
        }
    }

    fn refresh_one(&mut self, path: String, is_streamed: bool) {
        let Some((link, thread)) = self.link().zip(self.thread()) else {
            return;
        };
        if self.refresh_files.contains_key(&path) {
            self.refresh_again.insert(path, is_streamed);
            return;
        }
        let linked = Linked {
            thread,
            path: path.clone(),
        };
        let (in_flight, prev, is_failed) = {
            let open = self.lock();
            (
                open.files.in_flight(&linked),
                open.files.meta_of(&linked),
                open.files.is_failed(&linked),
            )
        };
        if !is_streamed && in_flight.is_none() && prev.is_none() && !is_failed {
            return;
        }
        let serves = self.serves.clone();
        let mail = self.mail();
        let asked = link.clone();
        let checked_path = path.clone();
        let work = link.following(|_| async move {
            let prev = match in_flight {
                Some(rx) => {
                    let _ = wait_for(rx).await;
                    serves.lock().files.meta_of(&linked)
                }
                None => prev,
            };
            let result = check_for_update(&asked, &linked, prev.as_ref(), is_streamed).await;
            mail.send(What::FileRefreshed {
                path: checked_path,
                result,
            });
        });
        self.refresh_files.insert(path, work);
    }

    fn apply_file_refresh(&mut self, path: String, result: Result<FileUpdate, ClientError>) {
        self.refresh_files.remove(&path);
        let run_again = self.refresh_again.remove(&path);
        let Ok(update) = result else {
            if let Some(is_streamed) = run_again {
                self.refresh_one(path, is_streamed);
            }
            return;
        };
        let Some(thread) = self.thread() else {
            return;
        };
        let linked = Linked {
            thread,
            path: path.clone(),
        };
        match update {
            FileUpdate::Unchanged { mark, meta } => {
                let mut open = self.lock();
                if let Some(meta) = meta {
                    open.files.set_known_meta(&linked, meta);
                } else if let Some(mark) = mark {
                    open.files.update_mark(&linked, mark);
                }
            }
            FileUpdate::Changed {
                mime,
                size,
                mark,
                content_hash,
                bytes,
            } => {
                let is_only = self.only_file.as_deref() == Some(path.as_str());
                let in_gallery = self.gallery.as_ref().is_some_and(|(pictures, _)| {
                    pictures
                        .iter()
                        .any(|entry| entry.path.as_deref() == Some(path.as_str()))
                });
                if !is_only && !in_gallery {
                    return;
                }
                let mut open = self.lock();
                match bytes {
                    Some(bytes) => {
                        open.files
                            .replace(linked.clone(), mime.clone(), bytes, mark, content_hash);
                    }
                    None => {
                        open.files.invalidate(&linked);
                        open.files.set_known_meta(
                            &linked,
                            FileMeta {
                                mark,
                                size,
                                content_hash,
                            },
                        );
                    }
                }
                let id = open.files.fresh_id(linked, Some(mime.clone()));
                if is_only {
                    let text = Kind::of_file(&mime, &path, false).is_text();
                    let block = Block::Resource {
                        uri: file_uri(&path),
                        mime,
                        data: Data::Blob {
                            id,
                            bytes: size,
                            text,
                        },
                        looks: Looks::default(),
                        card: None,
                    };
                    let at = BlockRef { seq: 0, index: 0 };
                    let event = Event {
                        seq: 0,
                        at_ms: 0,
                        kind: EventKind::Shown {
                            by: String::new(),
                            content: vec![block.clone()],
                            title: None,
                        },
                    };
                    open.only = vec![event];
                    drop(open);
                    self.only = Some((at, block));
                    self.load();
                } else {
                    drop(open);
                    if let Some((pictures, _)) = &mut self.gallery {
                        for entry in pictures
                            .iter_mut()
                            .filter(|entry| entry.path.as_deref() == Some(path.as_str()))
                        {
                            entry.block = Block::Resource {
                                uri: file_uri(&path),
                                mime: mime.clone(),
                                data: Data::Blob {
                                    id,
                                    bytes: size,
                                    text: false,
                                },
                                looks: Looks::default(),
                                card: None,
                            };
                        }
                        self.load();
                    }
                }
            }
        }
        if let Some(is_streamed) = run_again {
            self.refresh_one(path, is_streamed);
        }
    }

    fn shows_a_thread(&self) -> bool {
        self.lock().copy.is_some() && !self.shows_only_one()
    }

    pub fn shows_only_one(&self) -> bool {
        self.only.is_some() || self.gallery.is_some()
    }

    pub fn only(&self) -> Option<&Block> {
        self.only.as_ref().map(|(_, block)| block)
    }

    pub fn only_file(&self) -> Option<&str> {
        self.only_file.as_deref()
    }

    pub fn only_ref(&self) -> Option<BlockRef> {
        self.only.as_ref().map(|(at, _)| *at)
    }

    pub fn is_gallery(&self) -> bool {
        self.gallery.is_some()
    }

    pub fn went_with_its_thread(&self) -> bool {
        self.has_expired && !self.only().is_some_and(blocks::is_pasted)
    }

    pub fn cant_show(&self) -> Option<&str> {
        let crashes = self.keeps_crashing().then_some(KEEPS_CRASHING);
        crashes.or(self.cant_show.as_deref())
    }

    pub fn event_at(&self, seq: u64) -> Option<Event> {
        self.read(|copy| {
            let at = copy.events.binary_search_by_key(&seq, |event| event.seq);
            at.ok().map(|at| copy.events[at].clone())
        })
        .flatten()
        .or_else(|| {
            let open = self.lock();
            open.only.iter().find(|event| event.seq == seq).cloned()
        })
        .or_else(|| {
            self.thread()
                .and_then(|thread| self.serves.copies.event_at(thread, seq))
        })
    }

    fn beside_blocks(&self, seq: u64) -> Vec<BesideBlock> {
        let open = self.lock();
        let Some(event) = open.only.iter().find(|event| event.seq == seq) else {
            return vec![];
        };
        let EventKind::Shown { content, .. } = &event.kind else {
            return vec![];
        };
        content
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                let path = shown_path(block)?;
                Some(BesideBlock {
                    path,
                    at: BlockRef { seq, index },
                })
            })
            .collect()
    }

    fn opens(&mut self, opening: impl FnOnce() -> LoadTrace) {
        if !self.own.traces {
            return;
        }
        let opening = opening();
        self.starting_view = (!self.ready).then(|| opening.step("start web view"));
        self.opening = Some(opening);
    }

    fn stops_opening(&mut self) -> Option<LoadTrace> {
        (self.starting_view, self.drawing) = (None, None);
        self.opening.take()
    }

    fn opening_failed(&mut self, why: &str) {
        if let Some(opening) = self.stops_opening() {
            opening.failed(why);
        }
    }

    fn drawn(&mut self, script_ms: f64) {
        let Some(drawing) = self.drawing.take() else {
            return;
        };
        drawing.record("meh.script_ms", script_ms);
        drop(drawing);
        if let Some(opening) = self.stops_opening() {
            opening.shown();
        }
    }

    pub fn find(&mut self, thread: ThreadId, seq: u64, words: Vec<String>) {
        if self.thread() == Some(thread) {
            self.finds = Some((seq, words));
            if self.is_shown() {
                self.tell_what_to_find();
            }
        }
    }

    fn tell_what_to_find(&mut self) {
        let keep = self.waiting == Waiting::Loading;
        let found = if keep {
            self.finds.clone()
        } else {
            self.finds.take()
        };
        if let Some((seq, words)) = found {
            let words = &words;
            self.tell(&WebviewMessage::Find { seq, words });
        }
    }

    pub fn close(&mut self) {
        self.opened += 1;
        (self.following, self.asking, self.answering) = (None, None, None);
        drop(self.stops_opening());
        (self.finds, self.asked_before, self.brings_older) = (None, None, None);
        (self.brings_matches, self.partly_found, self.find_query) = (None, None, None);
        self.brings_media.clear();
        self.refresh_files.clear();
        self.refresh_again.clear();
        (self.listed, self.away_since_ms, self.told) = (None, None, None);
        self.cut_off = None;
        self.shown = false;
        self.waiting = Waiting::No;
        self.printed.clear();
        self.workflows.clear();
        self.live_status = None;
        self.opened_artifact = None;
        self.awaited_threads.clear();
        (self.closable, self.queues, self.starts) = (false, false, false);
        self.strip_height = 0.;
        let copy = {
            let mut open = self.lock();
            open.addresses.clear();
            open.files.clear();
            open.link = None;
            open.thread = None;
            open.copy.take()
        };
        if let Some(saves) = self.saves.take() {
            saves.closes(copy);
        }
    }

    fn load(&mut self) {
        let step = |name| {
            let opening = self.opening.as_ref().filter(|_| self.ready);
            opening.map(|opening| opening.step(name))
        };
        if let (Some((at, block)), Some(thread)) = (&self.only, self.thread()) {
            let at = *at;
            let has_expired = self.has_expired;
            let beside = match self.only_file.is_some() {
                true => vec![],
                false => self.beside_blocks(at.seq),
            };
            let path = self.only_file.as_deref();
            let beside = (!beside.is_empty()).then_some(beside.as_slice());
            self.tell(&WebviewMessage::Only {
                thread,
                has_expired,
                at,
                block,
                path,
                beside,
            });
            self.drawing = step(DRAW);
            return;
        }
        if let (Some((pictures, at)), Some(thread)) = (&self.gallery, self.thread()) {
            let has_expired = self.has_expired;
            self.tell(&WebviewMessage::Gallery {
                thread,
                has_expired,
                pictures,
                at: *at,
            });
            self.drawing = step(DRAW);
            return;
        }
        let Some(summary) = self.on_page() else {
            return;
        };
        let handing_over = step("hand over");
        let here = self
            .thread()
            .map(|thread| self.serves.copies.pictures_here(thread))
            .unwrap_or_default();
        let handed_over = {
            let open = self.lock();
            let (Some(thread), Some(copy)) = (open.thread, &open.copy) else {
                return;
            };
            let load = WebviewMessage::Load {
                thread,
                summary: &summary,
                events: &copy.events,
                place: self.place.as_ref(),
                sending: &open.sending.items(thread),
                pictures_here: &here,
                widgets: &copy.widgets,
                view: self.conversation_view,
            };
            let script = self.ready.then(|| load.script()).flatten();
            (script, copy.events.len())
        };
        let (script, count) = handed_over;
        if let (Some(handing_over), Some(script)) = (&handing_over, &script) {
            handing_over.record("meh.bytes", script.len());
        }
        self.run(script);
        drop(handing_over);
        let drawing = step(DRAW);
        if let Some(opening) = &self.opening {
            opening.has_events(count);
        }
        self.drawing = drawing;
        self.told = Some(summary);
        for task in self.printed.keys() {
            self.tell_printed(task);
        }
        for task in self.workflows.keys() {
            self.tell_workflow(task);
        }
        if let Some(live) = &self.live_status {
            self.tell(&WebviewMessage::Live { live });
        }
        if self.ready {
            if let words @ Some(_) = self.find_query.as_deref() {
                self.tell(&WebviewMessage::FindWords { words });
            }
            self.tell_what_to_find();
        }
        self.shown = true;
    }

    pub fn came(&mut self, came: Came, board: &ClientState) {
        let Came {
            opened,
            subscription,
            what,
        } = came;
        let is_superseded = matches!(what, What::News(_)) && subscription != self.subscription;
        if opened != self.opened || is_superseded {
            return;
        }
        match what {
            What::News(news) => {
                if matches!(news, ThreadNews::CaughtUp) {
                    self.saves_again(board);
                }
                self.news(news);
            }
            What::Older(page) => self.take_older(*page),
            What::Matches(asked, found) => {
                self.brings_matches.take_if(|(latest, _)| *latest == asked);
                self.take_matches(&asked, found);
            }
            What::OlderLocal(events) => self.take_older_events(events, false),
            What::Step(seq, loaded) => {
                if let Some((_, Some(widget))) = &loaded {
                    self.change(|copy| {
                        copy.widgets.insert(seq, widget.clone());
                    });
                    if let Some(saves) = &self.saves {
                        saves.merge_widgets(
                            &BTreeMap::from([(seq, widget.clone())]),
                            false,
                            None,
                            None,
                        );
                    }
                }
                let (step, widget) = match &loaded {
                    Some((step, widget)) => (Some(step), widget.as_ref()),
                    None => (None, None),
                };
                self.tell(&WebviewMessage::Step { seq, step, widget });
            }
            What::Turn(seq, turn) => {
                let whole = turn.and_then(|turn| self.change(|copy| copy.put_turn(turn)));
                self.adds(whole.clone().unwrap_or_default());
                let events = whole.as_deref();
                self.tell(&WebviewMessage::Turn { seq, events });
            }
            What::TurnLocal(seq, turn) => {
                let whole = self.change(|copy| copy.put_turn(turn));
                let events = whole.as_deref();
                self.tell(&WebviewMessage::Turn { seq, events });
            }
            What::Only(at, events) => match events {
                Ok(events) => match events.items.into_iter().next() {
                    Some(event) => self.shows_only(at, event),
                    None => self.cant_show = Some(GONE.to_owned()),
                },
                Err(error) => self.cant_show = Some(board.why(&error)),
            },
            What::Gallery(items, at, events) => match events {
                Ok(events) => self.shows_gallery(items, at, events),
                Err(error) => self.cant_show = Some(board.why(&error)),
            },
            What::Media(file, comes) => {
                let (file, comes) = (&file, &comes);
                self.tell(&WebviewMessage::Media { file, comes });
            }
            What::FileRefreshed { path, result } => {
                self.apply_file_refresh(path, result);
            }
            What::Settled(about, ended, edit) => {
                self.keeps_edit(about, ended, edit);
                self.settled(about, ended);
            }
            What::SecretTold(request, told) => {
                let error = told.err().map(|error| board.why(&error));
                self.tell(&WebviewMessage::SecretTold { request, error });
            }
            What::AppAnswered(call, _) if call.page != self.page_generation => {}
            What::AppAnswered(AppCall { id, .. }, answer) => {
                let reply = &match answer {
                    Ok(result) => AppReply::Result(result),
                    Err(error) => AppReply::Error(board.why(&error)),
                };
                self.tell(&WebviewMessage::AppReply { id, reply });
            }
        }
    }

    fn news(&mut self, news: ThreadNews) {
        self.asking = self.asking.take().and_then(|asking| asking.hears(&news));
        match news {
            ThreadNews::Turns { page } => {
                self.live_status = None;
                self.awaited_threads.clear();
                self.asked_before = None;
                self.brings_older = None;
                let complete = page.widgets_complete;
                let range = crate::thread_cache::page_range(&page);
                let incoming = page.widgets.clone();
                let saved = self
                    .saves
                    .as_ref()
                    .map(Saves::saved_widgets)
                    .unwrap_or_default();
                let mut preserved = saved.by_seq;
                let mut through = saved.through;
                if let Some((existing, prev_through)) =
                    self.read(|copy| (copy.widgets.clone(), copy.widgets_through))
                {
                    preserved.extend(existing);
                    through = through.max(prev_through);
                }
                if complete && let Some((first, last)) = range {
                    preserved.retain(|&seq, _| seq < first || seq > last);
                    through = through.max(last);
                }
                preserved.extend(incoming.clone());
                let mut next_copy = Copy::from(*page);
                next_copy.widgets = preserved;
                next_copy.widgets_through = next_copy.widgets_through.max(through);
                self.lock().copy = Some(next_copy);
                self.saves(Saves::starts_over);
                if let Some(saves) = &self.saves {
                    saves.merge_widgets(&incoming, complete, range, complete.then_some(through));
                }
                self.goes_by_the_list();
                if self.shown {
                    self.load();
                }
            }
            ThreadNews::Event { event } => self.event(event),
            ThreadNews::Widgets {
                widgets,
                complete,
                range,
            } => {
                let through = self
                    .change(|copy| {
                        if complete && let Some((first, last)) = range {
                            copy.widgets.retain(|&seq, _| seq < first || seq > last);
                            if first <= copy.widgets_through.saturating_add(1) {
                                copy.widgets_through = copy.widgets_through.max(last);
                            }
                        }
                        copy.widgets.extend(widgets.clone());
                        copy.widgets_through
                    })
                    .filter(|_| complete);
                if let Some(saves) = &self.saves {
                    saves.merge_widgets(&widgets, complete, range, through);
                }
                if self.shown && (!widgets.is_empty() || (complete && range.is_some())) {
                    self.tell(&WebviewMessage::Widgets {
                        widgets: &widgets,
                        complete,
                        range,
                    });
                }
            }
            ThreadNews::Live { live } => match live {
                Live::Background {
                    task,
                    command,
                    output,
                    last_output_ms,
                } => {
                    let title = self.read(|copy| {
                        let tasks = &copy.summary.background;
                        let listed = tasks.iter().find(|listed| listed.id == task);
                        listed.map(|listed| listed.subject.clone())
                    });
                    let title = title.flatten();
                    let printed = Printed::new(title.as_deref(), &command, &output, last_output_ms);
                    self.printed.insert(task.clone(), printed);
                    self.tell_printed(&task);
                }
                Live::Workflow { task, workflow } => {
                    let progress = WorkflowProgress::new(workflow);
                    self.workflows.insert(task.clone(), progress);
                    self.tell_workflow(&task);
                }
                live => {
                    if let Some(live) = live.apply_status(&mut self.live_status) {
                        self.tell(&WebviewMessage::Live { live: &live });
                    }
                }
            },
            ThreadNews::CaughtUp => {
                self.waiting = Waiting::No;
                let pending = self.asked_before.take();
                if !self.shown {
                    self.load();
                }
                self.finds.take_if(|_| self.ready);
                if let Some(asked) = self.partly_found.take() {
                    self.bring_matches(asked);
                }
                if let Some((_, until)) = pending {
                    self.bring_older(until);
                }
            }
            ThreadNews::Offline => {
                self.live_status = None;
                self.waiting = Waiting::Offline;
                if !self.shown && self.lock().copy.is_some() {
                    self.load();
                } else if !self.shown {
                    self.shows_permission_while_offline();
                }
                if !self.shown {
                    self.opening_failed("offline");
                }
                self.finds.take_if(|_| self.ready);
            }
            ThreadNews::Gone => {
                self.live_status = None;
                self.awaited_threads.clear();
                self.waiting = Waiting::Gone;
                self.opening_failed("gone");
                self.shown = false;
            }
        }
        self.keep_at_rest();
    }

    fn tell_printed(&self, task: &str) {
        if let Some(printed) = self.printed(task) {
            self.tell(&WebviewMessage::Printed { task, printed });
        }
    }

    fn tell_workflow(&self, task: &str) {
        if let Some(progress) = self.workflow(task) {
            self.tell(&WebviewMessage::Workflow { task, progress });
        }
    }

    pub fn workflow(&self, task: &str) -> Option<&WorkflowProgress> {
        self.workflows.get(task)
    }

    pub fn printed(&self, task: &str) -> Option<&Printed> {
        self.printed.get(task)
    }

    fn keep_at_rest(&self) {
        if self.waiting != Waiting::No {
            return;
        }
        let is_working = |listed: &Listed| listed.status.works();
        if self.listed.as_ref().is_none_or(is_working) {
            return;
        }
        self.saves(Saves::fills_what_lacks);
    }

    fn saves(&self, does: impl FnOnce(&Saves, &Copy)) {
        if let Some(saves) = &self.saves {
            self.read(|copy| does(saves, copy));
        }
    }

    fn saves_again(&mut self, board: &ClientState) {
        let (Some(link), Some(thread)) = (self.link(), self.thread()) else {
            return;
        };
        let gateway = |link: &Link| link.paired().gateway;
        let is_same = board.link.as_ref().map(gateway) == Some(gateway(&link));
        if is_same && self.saves.as_ref().is_some_and(Saves::are_past) {
            self.saves = Some(self.serves.copies.saves(thread));
            self.saves(Saves::starts_over);
        }
    }

    fn adds(&self, events: Vec<Event>) {
        self.saves(|saves, copy| saves.adds(copy, events));
    }

    fn save_event(&self, event: &Event) {
        self.saves(|saves, copy| match copy.events.as_slice() {
            [_] => saves.starts_over(copy),
            [.., last] if last.seq == event.seq => saves.adds(copy, vec![event.clone()]),
            _ => {}
        });
    }

    fn event(&mut self, event: Event) {
        event.kind.apply_to_live_status(&mut self.live_status);
        if let EventKind::Background { tasks } = &event.kind {
            let runs = |id: &String| tasks.iter().any(|task| task.id == *id);
            self.printed.retain(|id, _| runs(id));
            self.workflows.retain(|id, _| runs(id));
        }
        let is_mcp_step = matches!(
            &event.kind,
            EventKind::Step(step)
                if step.status != meh_proto::event::StepStatus::Running && step.mcp.is_some()
        );
        let added = {
            let copy = &mut self.lock().copy;
            match copy {
                Some(copy) => {
                    let added = copy.add(event.clone());
                    if added.is_ok()
                        && !is_mcp_step
                        && event.seq == copy.widgets_through.saturating_add(1)
                    {
                        copy.widgets_through = event.seq;
                    }
                    added
                }
                None => Copy::start(event.clone()).map(|mut started| {
                    if !is_mcp_step {
                        started.widgets_through = event.seq;
                    }
                    *copy = Some(started);
                }),
            }
        };
        if added.is_ok() {
            self.save_event(&event);
        }
        if added.is_ok()
            && self.waiting == Waiting::No
            && let EventKind::Shown { by, content, .. } = &event.kind
            && by == "artifact"
            && let Some(thread) = self.thread()
        {
            for block in content {
                if let Block::ResourceLink { uri, mime, .. } = block
                    && mime.as_deref().is_some_and(|m| m.starts_with("Opened · "))
                    && let Some(raw_id) = uri.strip_prefix("meh://artifact/")
                    && let Ok(id) = raw_id.parse::<meh_proto::id::ArtifactId>()
                {
                    self.opened_artifact = Some((thread, id));
                }
            }
        }
        self.goes_by_the_list();
        if added.is_ok() && self.shown {
            let now = self.on_page();
            if let Some(summary) = &now {
                let event = &event;
                self.tell(&WebviewMessage::Append { event, summary });
            }
            self.told = now;
        }
    }

    pub fn take_opened_artifact(&mut self) -> Option<(ThreadId, meh_proto::id::ArtifactId)> {
        self.opened_artifact.take()
    }

    fn read<T>(&self, read: impl FnOnce(&Copy) -> T) -> Option<T> {
        self.lock().copy.as_ref().map(read)
    }

    fn change<T>(&self, change: impl FnOnce(&mut Copy) -> T) -> Option<T> {
        self.lock().copy.as_mut().map(change)
    }

    fn on_page(&self) -> Option<OnPage> {
        let starts = |listed: &Listed| listed.status.does == Does::Starting;
        let is_about_to_start = self.listed.as_ref().is_some_and(starts);
        let expired = |listed: &Listed| listed.summary.has_expired();
        let listed_expired = self.listed.as_ref().is_some_and(expired);
        let leads_space =
            |listed: &Listed| listed.target.space().is_some() && listed.summary.parent.is_none();
        let in_space = self.listed.as_ref().is_some_and(leads_space);
        self.read(|copy| {
            let (away, cut_off) = (self.away_since_ms, self.cut_off.as_ref());
            let mut now = OnPage::new(
                &copy.summary,
                away,
                cut_off,
                is_about_to_start,
                &self.awaited_threads,
            );
            now.has_expired |= listed_expired;
            now.in_space = in_space;
            now
        })
    }

    fn bring_older(&mut self, until: Option<u64>) {
        let (Some(link), Some(thread)) = (self.link(), self.thread()) else {
            return;
        };
        let Some(before_seq) = self.read(Copy::before).flatten() else {
            return;
        };
        let request = (before_seq, until);
        if self.asked_before == Some(request) {
            return;
        }
        self.asked_before = Some(request);
        let older = ListTurns {
            thread,
            before: Some(before_seq),
            limit: Some(OLDER_TURNS),
            widgets: true,
        };
        let (copies, asks, mail) = (self.serves.copies.clone(), link.clone(), self.mail());
        self.brings_older = Some(link.following(|_| async move {
            let local = meh_telemetry::blocking(move || copies.older(thread, before_seq, until))
                .await
                .ok()
                .flatten();
            if let Some(events) = local {
                mail.send(What::OlderLocal(events));
                return;
            }
            if let Some(page) = asks_until_it_answers(asks, older).await {
                mail.send(What::Older(Box::new(page)));
            }
        }));
    }

    fn bring_matches(&mut self, asked: FindInThread) {
        let Some(link) = self.link() else {
            return self.take_matches(&asked, None);
        };
        self.partly_found = None;
        let (asks, mail) = (link.clone(), self.mail());
        let latest = asked.clone();
        let bringing = link.following(|_| async move {
            let found = asks.ask(asked.clone()).while_its_wanted().await.ok();
            mail.send(What::Matches(asked, found));
        });
        self.brings_matches = Some((latest, bringing));
    }

    fn take_matches(&mut self, asked: &FindInThread, found: Option<FoundInThread>) {
        let note = found.is_none().then_some(ONLY_WHATS_LOADED);
        if found.is_none() && self.brings_matches.is_none() {
            self.partly_found = Some(asked.clone());
        }
        let found = found.or_else(|| {
            self.read(|copy| {
                let newer = copy.events.iter().rev();
                let newer = newer.take_while(|event| event.seq > asked.after);
                let Ok(found) = FoundInThread::among(&asked.words, newer.map(Ok::<_, Infallible>));
                found
            })
        });
        let found = found.unwrap_or_default();
        self.tell(&WebviewMessage::Matches {
            words: &asked.words,
            after: asked.after,
            matches: &found.matches,
            through: found.through,
            is_cut: found.is_cut,
            note,
        });
    }

    pub fn open_find(&self) {
        self.tell(&WebviewMessage::OpenFind);
    }

    pub fn find_words(&mut self, words: Option<&str>) {
        self.find_query = words.map(str::to_owned);
        self.tell(&WebviewMessage::FindWords { words });
    }

    pub fn find_step(&self, older: bool) {
        self.tell(&WebviewMessage::FindStep { older });
    }

    fn take_older(&mut self, page: TurnPage) {
        let complete = page.widgets_complete;
        let range = crate::thread_cache::page_range(&page);
        let widgets = page.widgets.clone();
        let older = self.change(|copy| copy.put_older(page)).unwrap_or_default();
        self.finish_older(older, &widgets, true, complete, range);
    }

    fn take_older_events(&mut self, events: Vec<Event>, save: bool) {
        let older = self
            .change(|copy| copy.put_older_events(events))
            .unwrap_or_default();
        let widgets = older
            .first()
            .zip(older.last())
            .and_then(|(first, last)| {
                let (from, to) = (first.seq, last.last_seq());
                self.read(|copy| {
                    copy.widgets
                        .range(from..=to)
                        .map(|(&seq, widget)| (seq, widget.clone()))
                        .collect::<BTreeMap<_, _>>()
                })
            })
            .unwrap_or_default();
        self.finish_older(older, &widgets, save, false, None);
    }

    fn finish_older(
        &mut self,
        older: Vec<Event>,
        widgets: &BTreeMap<u64, Widget>,
        save: bool,
        complete: bool,
        range: Option<(u64, u64)>,
    ) {
        if older.is_empty() {
            return;
        }
        self.asked_before = None;
        if save {
            self.adds(older.clone());
            if let Some(saves) = &self.saves {
                saves.merge_widgets(widgets, complete, range, None);
            }
        }
        if self.shown {
            self.tell(&WebviewMessage::Older {
                events: &older,
                widgets,
                complete,
                range,
            });
        }
    }

    fn bring<T: Send + 'static>(
        &self,
        asked: Asked<T>,
        what: impl FnOnce(Result<T, ClientError>) -> What + Send + 'static,
    ) {
        if let Some(link) = self.link() {
            let mail = self.mail();
            link.spawn(async move {
                let _ = mail.send(what(asked.await));
            });
        }
    }

    pub fn heard(&mut self, message: Value, board: &mut ClientState) -> Option<Wants> {
        let thread = self.thread();
        let (from, said) = match webview_inbound::hear(message, &self.token, thread)? {
            Heard::Said(from, said) => (from, said),
            Heard::Ready => {
                self.is_ready();
                return None;
            }
        };
        (Some(from) == thread).then(|| self.said(from, said, board))?
    }

    fn gives_an_address(&self, id: u64, of: FrameOf) {
        let runs = self.own.host.runs_pages || matches!(of, FrameOf::Model | FrameOf::Mermaid);
        let path = runs.then(|| self.lock().addresses.make(id, of));
        let address = path.map(|path| format!("{}{path}", self.own.frames));
        self.tell(&WebviewMessage::Frame {
            id,
            address: address.as_deref(),
        });
    }

    fn is_ready(&mut self) {
        self.ready = true;
        self.starting_view = None;
        if self.keeps_crashing() {
            self.crashes.clear();
        }
        self.reset_page_state();
        self.begin();
        if self.waiting == Waiting::No || self.shown {
            self.load();
        }
    }

    fn reset_page_state(&mut self) {
        self.page_generation += 1;
        self.brings_media.clear();
        self.lock().addresses.clear();
        (self.closable, self.queues) = (false, false);
        self.strip_height = 0.;
    }

    fn said(
        &mut self,
        thread: ThreadId,
        said: WebviewCall,
        board: &mut ClientState,
    ) -> Option<Wants> {
        let edit = self.edit_of(&said);
        if let WebviewCall::BeginEdit { message } | WebviewCall::LeaveEdit { message } = &said
            && webview_inbound::has(self.lock().events(), *message)
        {
            board.has_arrived(*message);
        }
        if let Some(changed) = board.change_unsent(&said, edit) {
            self.shows(board);
            self.settled(said.about(), Ended::Done);
            return (changed != Changed::Stays).then_some(Wants::Unsent(changed));
        }
        let link = self.link()?;
        Some(match said {
            WebviewCall::Answer {
                question,
                text,
                typed,
            } => {
                let asked = AnswerQuestion {
                    thread,
                    question,
                    answer: text,
                };
                let its = typed
                    .clone()
                    .map(|text| Wrote::into(Of::Thread(thread), text));
                if !board.answer(asked, its) {
                    return None;
                }
                self.shows(board);
                Wants::Answers {
                    question,
                    typed: typed?,
                }
            }
            WebviewCall::DontResume
            | WebviewCall::Interrupt { .. }
            | WebviewCall::EditMessage { .. }
            | WebviewCall::RemoveMessage { .. }
            | WebviewCall::BeginEdit { .. }
            | WebviewCall::LeaveEdit { .. }
            | WebviewCall::SendNow { .. }
            | WebviewCall::MoveMessage { .. }
            | WebviewCall::CancelWait { .. }
            | WebviewCall::EditGoal { .. }
            | WebviewCall::ResumeGoal { .. }
            | WebviewCall::ClearGoal { .. }
            | WebviewCall::DismissQuestion { .. }
            | WebviewCall::Suggestion { .. }
            | WebviewCall::StopTask { .. } => {
                self.asks_for(thread, &said, edit, board);
                return None;
            }
            WebviewCall::Resume | WebviewCall::AskToFix { .. } => {
                let content = said.message(self.lock().events());
                self.write(board, thread, content?);
                return None;
            }
            WebviewCall::ReviewPermission { .. }
            | WebviewCall::DeclinePermission { .. }
            | WebviewCall::ConnectAwaited { .. }
            | WebviewCall::CancelAwaited { .. }
                if !self.shows_a_thread() =>
            {
                return None;
            }
            WebviewCall::ReviewPermission { permission } => {
                let its = permissions::rows(&board.index, board.this_app(), thread);
                let mut can_review = its.iter().filter(|row| row.can_review);
                can_review.find(|row| row.id == permission)?;
                Wants::ReviewPermission(permission)
            }
            WebviewCall::DeclinePermission { permission } => {
                let its = board.index.permissions.get(&permission);
                if its.is_some_and(|its| its.thread == thread)
                    && board.decline_permission(permission)
                {
                    self.shows(board);
                }
                return None;
            }
            WebviewCall::ConnectAwaited { owner } => {
                let rows =
                    permissions::awaited_rows(&board.index, board.this_app(), thread, |its| {
                        board
                            .is_doing(|doing: &SignsIn| doing.connector == its)
                            .then(|| "Finish in your browser".to_owned())
                    });
                let row = rows
                    .into_iter()
                    .find(|row| row.id == owner && row.can_act)?;
                Wants::ConnectAwaited(owner, row.kind)
            }
            WebviewCall::CancelAwaited { owner } => {
                let rows =
                    permissions::awaited_rows(&board.index, board.this_app(), thread, |its| {
                        board
                            .is_doing(|doing: &SignsIn| doing.connector == its)
                            .then(|| "Finish in your browser".to_owned())
                    });
                rows.into_iter()
                    .find(|row| row.id == owner && row.in_progress.is_some())?;
                Wants::CancelAwaited(owner)
            }
            WebviewCall::OpenAutomationRun { run_thread } => Wants::Thread(run_thread),
            WebviewCall::DiscussAutomationFinding { run } => Wants::DiscussAutomationFinding(run),
            WebviewCall::DismissAutomationFinding { run } => Wants::DismissAutomationFinding(run),
            WebviewCall::PauseAutomation { automation } => Wants::PauseAutomation(automation),
            WebviewCall::EditAutomation { automation } => Wants::EditAutomation(automation),
            WebviewCall::NeedEvents { after } => {
                let is_missing = |event: &&Event| event.seq > after;
                let missed = |copy: &Copy| {
                    let events: Vec<_> = copy.events.iter().filter(is_missing).cloned().collect();
                    let widgets: BTreeMap<_, _> = copy
                        .widgets
                        .range((after.saturating_add(1))..)
                        .map(|(&seq, widget)| (seq, widget.clone()))
                        .collect();
                    (events, widgets)
                };
                let summary = &self.on_page()?;
                let (events, widgets) = self.read(missed)?;
                for event in &events {
                    self.tell(&WebviewMessage::Append { event, summary });
                }
                if !widgets.is_empty() {
                    self.tell(&WebviewMessage::Widgets {
                        widgets: &widgets,
                        complete: false,
                        range: None,
                    });
                }
                return None;
            }
            WebviewCall::NeedOlder { before, until } => {
                if self.read(Copy::before).flatten() == Some(before) {
                    self.bring_older(until);
                }
                return None;
            }
            WebviewCall::NeedStep { seq } => {
                let asked = link.ask(ListEvents {
                    thread,
                    after: seq.saturating_sub(1),
                    limit: None,
                    whole: true,
                    widgets: true,
                });
                self.bring(asked, move |events| {
                    What::Step(seq, events.ok().and_then(|events| step_at(events, seq)))
                });
                return None;
            }
            WebviewCall::NeedTurn { seq } => {
                let (copies, asks, mail) = (self.serves.copies.clone(), link.clone(), self.mail());
                link.spawn(async move {
                    let local = meh_telemetry::blocking(move || copies.turn_at(thread, seq))
                        .await
                        .ok()
                        .flatten();
                    if let Some(turn) = local {
                        let _ = mail.send(What::TurnLocal(seq, turn));
                        return;
                    }
                    let turn = asks.ask(ReadTurn { thread, seq }).await.ok();
                    let _ = mail.send(What::Turn(seq, turn));
                });
                return None;
            }
            WebviewCall::NeedMatches { words, after } => {
                self.bring_matches(FindInThread {
                    thread,
                    words,
                    after,
                });
                return None;
            }
            WebviewCall::Finding { finding } => Wants::Finding(finding),
            WebviewCall::SearchThreads { words } => Wants::SearchThreads(words),
            WebviewCall::Frame { id, of } => {
                self.gives_an_address(id, of);
                return None;
            }
            WebviewCall::LeaveFrame { id } => {
                self.lock().addresses.leave(id);
                return None;
            }
            WebviewCall::App {
                id,
                block,
                method,
                params,
            } => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "the program in the message waits for its answer"
                )]
                let asked = link.tell(CallInlineApp {
                    thread,
                    seq: block.seq,
                    index: block.index,
                    method,
                    params,
                });
                let call = AppCall {
                    page: self.page_generation,
                    id,
                };
                self.bring(asked, move |answer| What::AppAnswered(call, answer));
                return None;
            }
            WebviewCall::GiveSecret { request, value } => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "a secret is never kept in a queue"
                )]
                let asked = link.tell(GiveSecret {
                    thread,
                    request,
                    value,
                });
                self.bring(asked, move |told| What::SecretTold(request, told));
                return None;
            }
            WebviewCall::BringMedia { file, bytes, again } => {
                self.brings_media(&link, thread, file, bytes, again);
                return None;
            }
            WebviewCall::LeaveMedia { file } => {
                self.brings_media.retain(|(its, _)| *its != file);
                return None;
            }
            WebviewCall::MediaDrawn { what, ms, was_here } => {
                let was_here = if was_here { "yes" } else { "no" };
                let what = match what {
                    MediaIs::Preview => "preview",
                    MediaIs::Original => "original",
                    MediaIs::Light => "light",
                };
                let took = Duration::from_secs_f64((ms / 1000.).clamp(0., MOST_SECONDS));
                let about = [("meh.media", what), ("meh.was_here", was_here)];
                meh_telemetry::timed("meh.ui.media.duration", took, &about);
                return None;
            }
            WebviewCall::Drawn { script } => {
                self.drawn(script);
                return None;
            }
            WebviewCall::Broke { kind, error, stack } => {
                webview_inbound::broke(&kind, &error, &stack);
                return None;
            }
            WebviewCall::TakeBack { .. } => return None,
            WebviewCall::Place { place } => {
                self.place.clone_from(&place);
                Wants::Place(place)
            }
            WebviewCall::Closable { on } => {
                self.closable = on;
                Wants::Closable
            }
            WebviewCall::Queues { on } => {
                self.queues = on;
                Wants::Queues
            }
            WebviewCall::Strip { height } => {
                if self.thread() == Some(thread) {
                    self.strip_height = if height.is_finite() {
                        height.max(0.)
                    } else {
                        0.
                    };
                }
                return None;
            }
            WebviewCall::OpenLink { url, outside: true } => Wants::LinkOutside(url),
            WebviewCall::OpenLink { url, .. } => match read_link(&url) {
                Some(thread) => Wants::Thread(thread),
                None => Wants::Link(url),
            },
            WebviewCall::OpenPanel {
                name,
                detail,
                in_tab,
            } => match name {
                Opens::Thread => Wants::Thread(detail.parse().ok()?),
                name => Wants::Panel(name, detail, in_tab.unwrap_or(false)),
            },
            WebviewCall::OpenSubthreadThing {
                subthread,
                at,
                title,
                kind,
                in_tab,
            } => Wants::ThreadThing {
                thread: subthread,
                at,
                title,
                kind,
                in_tab: in_tab.unwrap_or(false),
            },
            WebviewCall::OpenGallery { items, at, in_tab } => Wants::Gallery {
                items,
                at,
                in_tab: in_tab.unwrap_or(false),
            },
            WebviewCall::OpenScreen { screen, in_tab } => {
                Wants::Screen(screen, in_tab.unwrap_or(false))
            }
            WebviewCall::SignIn => Wants::SignIn,
            WebviewCall::TurnOn => Wants::TurnOn,
            WebviewCall::ChangeLimit => Wants::ChangeLimit,
            WebviewCall::Copy { text } => Wants::Copy(text),
            WebviewCall::ReplyTo { reply_to, snapshot } => {
                let bytes = snapshot.as_deref().and_then(decode_reply_snapshot);
                Wants::ReplyTo(reply_to, bytes)
            }
            WebviewCall::GalleryAt { at } => {
                let next_file = if let Some((pictures, current)) = &mut self.gallery
                    && at < pictures.len()
                    && *current != at
                {
                    *current = at;
                    pictures.get(at).and_then(|entry| entry.path.clone())
                } else {
                    None
                };
                if let Some(path) = next_file {
                    self.refresh_one(path, false);
                }
                Wants::GalleryAt(at)
            }
            WebviewCall::CopyBlock { block } => Wants::CopyBlock(block),
            WebviewCall::SaveBlock { block } => Wants::SaveBlock(block),
            WebviewCall::CopyFile { path } => Wants::CopyFile(path),
            WebviewCall::SaveFile { path } => Wants::SaveFile(path),
            WebviewCall::Key {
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
            WebviewCall::Released { key } => Wants::Released(key),
            WebviewCall::System { less_motion } => Wants::System { less_motion },
            WebviewCall::Pressed => Wants::Pressed,
            WebviewCall::Entered => Wants::Entered,
            WebviewCall::Refresh => Wants::Refresh,
        })
    }

    fn brings_media(&mut self, link: &Link, of: ThreadId, file: String, size: u64, again: bool) {
        self.brings_media.retain(|(its, _)| *its != file);
        enum MediaFeed {
            Blob(crate::thread_cache::Holds),
            File(tokio::sync::watch::Receiver<Now>),
        }
        let feed = match media::parse_route(&file) {
            Some(media::MediaRoute::File(linked)) if linked.thread == of => {
                MediaFeed::File(self.lock().files.hold(link, linked, again))
            }
            Some(media::MediaRoute::Light(which) | media::MediaRoute::Blob(which))
                if which.thread == of =>
            {
                if self.lock().sending.blob(which.blob).is_some() {
                    let (file, comes) = (&file, &Comes::Here);
                    return self.tell(&WebviewMessage::Media { file, comes });
                }
                let linked = self.lock().files.by_id(which.blob);
                match linked {
                    Some(linked) => MediaFeed::File(self.lock().files.hold(link, linked, again)),
                    None => MediaFeed::Blob(match again {
                        true => self.serves.copies.holds_again(link, which),
                        false => self.serves.copies.hold(link, which),
                    }),
                }
            }
            _ => {
                let (file, comes) = (&file, &Comes::Failed);
                return self.tell(&WebviewMessage::Media { file, comes });
            }
        };
        let mail = self.mail();
        let its = file.clone();
        let follows = link.following(|_| async move {
            let mut feed = feed;
            let is_over = |now: &Now| matches!(now, Now::Here(_) | Now::Failed(_));
            let (mut so_far, mut is_stalled) = ((0, size), false);
            loop {
                let now = match &mut feed {
                    MediaFeed::Blob(held) => held.now.borrow_and_update().clone(),
                    MediaFeed::File(rx) => rx.borrow_and_update().clone(),
                };
                if let Now::Comes { bytes, of } = now {
                    so_far = (bytes, if of == 0 { size } else { of });
                }
                let comes = comes(&now, so_far, is_stalled);
                let was_told = comes.is_some();
                if let Some(comes) = comes {
                    mail.send(What::Media(its.clone(), comes));
                }
                if is_over(&now) {
                    return std::future::pending().await;
                }
                let changed = match (&mut feed, is_stalled) {
                    (MediaFeed::Blob(held), true) => Ok(held.now.changed().await),
                    (MediaFeed::File(rx), true) => Ok(rx.changed().await),
                    (MediaFeed::Blob(held), false) => {
                        tokio::time::timeout(STALLS_AFTER, held.now.changed()).await
                    }
                    (MediaFeed::File(rx), false) => {
                        tokio::time::timeout(STALLS_AFTER, rx.changed()).await
                    }
                };
                if matches!(changed, Ok(Err(_))) {
                    mail.send(What::Media(its.clone(), Comes::Failed));
                    return std::future::pending().await;
                }
                is_stalled = changed.is_err();
                if was_told && !is_stalled {
                    let _ = match &mut feed {
                        MediaFeed::Blob(held) => {
                            tokio::time::timeout(TELLS_EVERY, held.now.wait_for(is_over)).await
                        }
                        MediaFeed::File(rx) => {
                            tokio::time::timeout(TELLS_EVERY, rx.wait_for(is_over)).await
                        }
                    };
                }
            }
        });
        self.brings_media.push_back((file, follows));
        if self.brings_media.len() > BRINGS_AT_ONCE
            && let Some((file, _)) = self.brings_media.pop_front()
        {
            let (file, comes) = (&file, &Comes::Failed);
            self.tell(&WebviewMessage::Media { file, comes });
        }
    }

    fn edit_of(&mut self, said: &WebviewCall) -> Option<EditId> {
        let new = || EditId::made_at(now_ms());
        match said {
            WebviewCall::BeginEdit { message } => {
                Some(*self.edits.entry(*message).or_insert_with(new))
            }
            WebviewCall::LeaveEdit { message }
            | WebviewCall::EditMessage { message, .. }
            | WebviewCall::SendNow { message }
            | WebviewCall::RemoveMessage { message } => self.edits.remove(message),
            _ => None,
        }
    }

    fn asks_for(
        &mut self,
        thread: ThreadId,
        said: &WebviewCall,
        edit: Option<EditId>,
        board: &mut ClientState,
    ) {
        let about = said.about();
        let held = board
            .index
            .held_messages
            .get(&thread)
            .map_or(&[][..], Vec::as_slice);
        let told = said.tells(thread, self.lock().events(), held, edit);
        let Some((told, link)) = told.zip(self.link()) else {
            self.keeps_edit(about, Ended::Refused, edit);
            return self.settled(about, Ended::Refused);
        };
        let ended = board.tell_and_hear(told);
        let mail = self.mail();
        link.spawn(async move {
            let ended = ended.await.unwrap_or(Ended::Refused);
            let _ = mail.send(What::Settled(about, ended, edit));
        });
        self.shows(board);
    }

    fn keeps_edit(
        &mut self,
        about: Option<(About, Option<MessageId>)>,
        ended: Ended,
        edit: Option<EditId>,
    ) {
        let message = about.and_then(|(_, message)| message);
        if ended == Ended::Refused
            && let Some((message, edit)) = message.zip(edit)
        {
            self.edits.entry(message).or_insert(edit);
        }
    }

    fn settled(&self, about: Option<(About, Option<MessageId>)>, ended: Ended) {
        if let Some((about, message)) = about {
            self.tell(&WebviewMessage::Settled {
                about,
                message,
                ended,
            });
        }
    }

    pub fn write(
        &mut self,
        board: &mut ClientState,
        thread: ThreadId,
        written: impl Into<Written>,
    ) -> Option<MessageId> {
        self.write_with_scroll(board, thread, written, true)
    }

    pub fn write_without_scrolling(
        &mut self,
        board: &mut ClientState,
        thread: ThreadId,
        written: impl Into<Written>,
    ) -> Option<MessageId> {
        self.write_with_scroll(board, thread, written, false)
    }

    fn write_with_scroll(
        &mut self,
        board: &mut ClientState,
        thread: ThreadId,
        written: impl Into<Written>,
        scroll: bool,
    ) -> Option<MessageId> {
        let id = board.write(thread, written)?;
        self.sends(board, id, || SendTrace::message(thread, id));
        if self.thread() == Some(thread) {
            self.shows(board);
            if scroll {
                self.latest();
            }
        }
        Some(id)
    }

    pub fn write_artifact_message(
        &mut self,
        board: &mut ClientState,
        thread: ThreadId,
        artifact: meh_proto::artifact::ArtifactMessageOrigin,
        text: impl Into<String>,
        origin: Option<crate::drafts::Origin>,
        scroll: bool,
    ) -> Option<MessageId> {
        let id = board.write_artifact_message(thread, artifact, text, origin)?;
        self.sends(board, id, || SendTrace::message(thread, id));
        if self.thread() == Some(thread) {
            self.shows(board);
            if scroll {
                self.latest();
            }
        }
        Some(id)
    }

    pub fn start(
        &mut self,
        board: &mut ClientState,
        start: StartThread,
        written: impl Into<Written>,
    ) -> Option<MessageId> {
        let thread = start.id;
        let id = board.start(start, written)?;
        self.sends(board, id, || SendTrace::thread(thread));
        Some(id)
    }

    fn sends(
        &mut self,
        board: &mut ClientState,
        id: MessageId,
        asking: impl FnOnce() -> SendTrace,
    ) {
        if !self.own.traces {
            return board.send_what_waits();
        }
        let asking = asking();
        asking.within(|| board.send_what_waits());
        let is_active =
            board.outbox().is_going(id) || (board.is_online() && board.outbox().is_preparing(id));
        if is_active {
            self.asking = Some(asking);
        } else {
            asking.failed("waits");
        }
    }

    pub fn reply(&self, board: &ClientState, text: &str) -> Result<(), String> {
        let asked = self.thread().and_then(|thread| {
            let listed = board.index.threads.get(&thread)?;
            listed.summary.question
        });
        let is_here = self.read(|copy| copy.summary.question).flatten();
        let Some(question) = asked.filter(|it| self.is_shown() && is_here == Some(*it)) else {
            return Err("This thread is still loading. Try again in a moment".into());
        };
        if board.answers().is_going(question) {
            return Err("Sending your answer".into());
        }
        self.tell(&WebviewMessage::Reply { text });
        Ok(())
    }

    pub fn copy_message(&self) {
        self.tell(&WebviewMessage::CopyMessage);
    }

    pub fn reply_to_message(&self) {
        self.tell(&WebviewMessage::ReplyToMessage);
    }

    pub fn latest(&self) {
        self.tell(&WebviewMessage::Latest);
    }

    pub fn dismiss(&self) {
        self.tell(&WebviewMessage::Dismiss);
    }

    pub fn choice(&self, question: QuestionId, number: usize) -> Option<String> {
        let chosen = |event: &Event| match &event.kind {
            EventKind::Asked { id, choices, .. } if *id == question => {
                choices.get(number.checked_sub(1)?).cloned()
            }
            _ => None,
        };
        self.read(|copy| copy.events.iter().rev().find_map(chosen))
            .flatten()
    }

    pub fn block(&self, at: BlockRef) -> Option<Block> {
        html_frames::block(self.lock().events(), at.seq, at.index).cloned()
    }

    pub fn copies_block(&self, at: BlockRef) -> Option<(Block, Asked<Vec<u8>>)> {
        let block = self.block(at)?;
        let asked = self.bytes(blocks::copied(&block))?;
        Some((block, asked))
    }

    pub fn saves_block(&self, at: BlockRef) -> Option<(String, Asked<Vec<u8>>)> {
        let block = self.block(at)?;
        let asked = self.bytes(blocks::saved(&block)?)?;
        Some((html_frames::file_name(&block), asked))
    }

    pub fn copies_file(&self, path: String) -> Option<(Block, Asked<Vec<u8>>)> {
        let (link, thread) = (self.link()?, self.thread()?);
        let mime = self
            .known_file_mime(&path)
            .or_else(|| cards::mime_of(&path).map(str::to_owned))
            .unwrap_or_else(|| "application/octet-stream".to_owned());
        let text = Kind::of_file(&mime, &path, false).is_text();
        let rx = self.lock().files.hold(
            &link,
            Linked {
                thread,
                path: path.clone(),
            },
            false,
        );
        let block = Block::Resource {
            uri: file_uri(&path),
            mime,
            data: Data::Blob {
                id: meh_proto::id::BlobId::made_at(0),
                bytes: 0,
                text,
            },
            looks: Looks::default(),
            card: None,
        };
        let asked = link.run(async move { Ok(wait_for(rx).await?.bytes) });
        Some((block, asked))
    }

    fn known_file_mime(&self, path: &str) -> Option<String> {
        let mime_of = |block: &Block| match block {
            Block::Resource { mime, .. } | Block::Image { mime, .. } => Some(mime.clone()),
            Block::ResourceLink { mime, .. } => mime.clone(),
            _ => None,
        };
        if self.only_file.as_deref() == Some(path)
            && let Some((_, block)) = &self.only
        {
            return mime_of(block);
        }
        self.gallery.as_ref().and_then(|(pictures, _)| {
            pictures
                .iter()
                .find(|entry| entry.path.as_deref() == Some(path))
                .and_then(|entry| mime_of(&entry.block))
        })
    }

    pub fn events_for_gallery(&self, items: &[GalleryItem]) -> Vec<Event> {
        items
            .iter()
            .filter_map(|item| match item {
                GalleryItem::Block { at } => self.event_at(at.seq),
                GalleryItem::File { .. } => None,
            })
            .collect()
    }

    fn bytes(&self, whole: blocks::Whole) -> Option<Asked<Vec<u8>>> {
        let (link, thread) = (self.link()?, self.thread()?);
        if let Some(linked) = whole.blob_id().and_then(|id| self.lock().files.by_id(id)) {
            let rx = self.lock().files.hold(&link, linked, false);
            return Some(link.run(async move { Ok(wait_for(rx).await?.bytes) }));
        }
        Some(blocks::bytes(whole, &self.serves.copies, &link, thread))
    }
}
