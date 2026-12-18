use crate::{
    Back, CloseWindow, Confirm, Dismiss, Down, Forward, GoIn, GoOut, Jump, NewThread, NextThread,
    NextWaiting, OpenSettings, Pick, PreviousThread, ShowKeys, Talk as TalkAction, ToggleSidebar,
    ToggleTerminal, Up,
    archiving::Archiving,
    composer::Composer,
    decode,
    edge::Held,
    escape::Escape,
    hub::{Hub, HubEvent, Problem, Status, hub},
    leaving, logos,
    look::{SLAB, look},
    motion::{News, pace},
    names,
    opening::Launching,
    over::{Answer, Kind, Over, Wait, then},
    page::{self, HeldThread, PageEvent, Said, Subthreads, ThreadsPr, Waiting},
    panel::{Agreed, Loaded, Region, Side},
    peek::Peek,
    places::Places,
    settings::Fields,
    setup::{Settling, Setup, add_device::Added, first_run::own_name},
    speech::{Talk, TalkKey},
    tips::Tips,
    toasts::Toasts,
    ui::{self, Holes, Spots, Weight, heading, sentence},
    zoom,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose, frames, holds,
    link::{Asked, Link},
    notes,
    pleasantries::{Moment, say},
    sidebar::{self, Page, Showing, State},
    subthreads,
    tabs::local_port,
};
use meh_desktop::prefs::{self, Look};
use meh_link::api::{Index, ThreadCommand, UsageReport, for_thread};
use meh_proto::{
    content::{Block, Data},
    event::EventKind,
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    pr::PrId,
    profile::Model,
};
use serde_json::json;
use std::{cell::Cell, collections::BTreeMap, rc::Rc, time::Duration};

const SPACE_BELOW_TO_ABOVE: f32 = 1.4;
const PAUSE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Nothing,
    Thread(ThreadId),
    New(Option<ProjectId>),
    Settings(Page),
    Profile(ProfileId),
    Connector(ConnectorId),
    Device(DeviceId),
    Project(ProjectId),
    Archived,
    Credits,
    Licenses,
}

impl At {
    pub fn thread(self) -> Option<ThreadId> {
        match self {
            Self::Thread(thread) => Some(thread),
            _ => None,
        }
    }

    pub fn page(self) -> Option<Page> {
        match self {
            Self::Settings(page) => Some(page),
            Self::Profile(_) => Some(Page::Profiles),
            Self::Project(_) => Some(Page::Projects),
            Self::Connector(_) => Some(Page::Connectors),
            Self::Device(_) => Some(Page::Devices),
            Self::Credits | Self::Licenses => Some(Page::General),
            _ => None,
        }
    }

    fn is_in(self, index: &Index) -> bool {
        let state = &index.state;
        match self {
            Self::Thread(thread) => index.threads.contains_key(&thread),
            Self::New(Some(id)) | Self::Project(id) => state.projects.contains_key(&id),
            Self::Profile(id) => state.profiles.contains_key(&id),
            Self::Connector(id) => state.connectors.contains_key(&id),
            Self::Device(id) => state.devices.contains_key(&id),
            _ => true,
        }
    }
}

pub const GAP: f32 = 8.;

pub struct Shell {
    pub hub: Entity<Hub>,
    pub page: Option<Entity<page::Page>>,
    page_failed: Option<String>,
    pub holes: Holes,
    pub spots: Spots,
    pub room: Rc<Cell<Pixels>>,
    away: Rc<Cell<bool>>,
    pub at: At,
    was_there: bool,
    back: Vec<At>,
    forward: Vec<At>,
    pub composer: Composer,
    pub peek: Option<Entity<Peek>>,
    pub tips: Entity<Tips>,
    pub over: Option<Over>,
    pub archiving: Archiving,
    pub opened: usize,
    pub news: News,
    pub places: Places,
    pub toasts: Toasts,
    pub side: Side,
    pub agreed: Agreed,
    pub loaded: Loaded,
    pub held: Option<WeakEntity<Held>>,
    pub setup: Option<Setup>,
    pub adding: Vec<Added>,
    pub settling: Option<Settling>,
    pub fields: Fields,
    pub showing: Showing,
    pub models: BTreeMap<ProfileId, Vec<Model>>,
    pub kept: prefs::Window,
    pub focus: FocusHandle,
    pub list_focus: FocusHandle,
    region: Region,
    under: Rc<Cell<Pixels>>,
    pub can_join: bool,
    pub chips: Rc<Cell<Bounds<Pixels>>>,
    pub past: Vec<UsageReport>,
    wanted: Option<At>,
    pub shows_trouble: bool,
    left_unread: Option<ThreadId>,
    _watching: Vec<Subscription>,
    _ticking: Task<()>,
    taking_keys: Task<()>,
    pub escape: Escape,
    pub talk: Option<Talk>,
    pub talk_key: TalkKey,
    launching: Option<Launching>,
}

struct Opening;
impl Global for Opening {}

pub struct Launch(pub Option<Launching>);
impl Global for Launch {}

pub fn come_back(to: Option<ThreadId>, cx: &mut App) {
    if cx.windows().is_empty() {
        if let Some(thread) = to {
            hub(cx).update(cx, |hub, cx| {
                hub.remember(cx, |prefs| prefs.thread = Some(thread));
            });
        }
        if !cx.has_global::<Opening>() {
            Shell::open(None, cx);
        }
        return cx.activate(true);
    }
    if let Some(thread) = to {
        return hub(cx).update(cx, |_, cx| cx.emit(HubEvent::Open(thread)));
    }
    let in_front = cx.window_stack().and_then(|all| all.first().copied());
    let window = in_front.or_else(|| cx.windows().first().copied());
    if let Some(window) = window {
        let _ = window.update(cx, |_, window, _| window.activate_window());
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Shell {
    pub fn open(at: Option<At>, cx: &mut App) {
        let kept = hub(cx).read(cx).prefs.window.clone();
        let bounds = match kept.bounds {
            Some([x, y, width, height]) if at.is_none() => Bounds {
                origin: point(px(x), px(y)),
                size: size(px(width), px(height)),
            },
            _ => Bounds::centered(None, size(px(1180.), px(780.)), cx),
        };
        let titlebar = TitlebarOptions {
            title: Some("meh".into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: Some(zoom::lights(cx)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(titlebar),
            window_min_size: Some(size(px(560.), px(420.))),
            app_id: Some("meh".into()),
            window_decorations: Some(WindowDecorations::Server),
            ..Default::default()
        };
        let build =
            move |window: &mut Window, cx: &mut App| cx.new(|cx| Self::new(at, kept, window, cx));
        let is_main = at.is_none();
        let opened = gpui_kit::open_window(options, cx, build);
        if is_main {
            cx.set_global(Opening);
        }
        cx.spawn(async move |cx| {
            let opened = opened.await;
            if is_main {
                cx.update(|cx| cx.remove_global::<Opening>());
            }
            opened.map(drop)
        })
        .detach_and_log_err(cx);
    }

    fn new(
        at: Option<At>,
        kept: prefs::Window,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hub = hub(cx);
        let mut watching = vec![
            cx.observe_in(&hub, window, |shell, _, window, cx| {
                shell.hub_changed(window, cx)
            }),
            cx.subscribe_in(
                &hub,
                window,
                |shell, _, event: &HubEvent, window, cx| match event {
                    HubEvent::Problem(problem) => {
                        if shell.is_the_last_used(window, cx) {
                            let Problem { what, why, again } = problem;
                            let again = again.clone().map(|change| {
                                then(move |shell, _, cx| {
                                    let hub = shell.hub.clone();
                                    hub.update(cx, |hub, cx| hub.try_again(change.clone(), cx));
                                })
                            });
                            shell.failed_for_now(what.clone(), why, again, cx);
                        }
                    }
                    HubEvent::Moved(name) => {
                        shell.reopen(cx);
                        if shell.is_the_last_used(window, cx) {
                            shell.done_unseen(format!("{name} is your gateway now"), cx);
                        }
                    }
                    HubEvent::Unsent(thread, why) => {
                        if shell.is_the_last_used(window, cx) {
                            shell.say_it_wasnt_sent(*thread, why, cx);
                        }
                    }
                    HubEvent::Open(thread) => {
                        window.activate_window();
                        shell.go(At::Thread(*thread), window, cx);
                    }
                },
            ),
            cx.on_focus_lost(window, |shell, window, cx| {
                let next = window
                    .focus_lost_restore_target(cx)
                    .unwrap_or_else(|| shell.focus.clone());
                next.focus(window, cx);
            }),
            cx.observe(&hub.read(cx).speech.clone(), |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |shell, window, cx| {
                if !window.is_window_active() {
                    shell.talk_key_lifted(cx);
                } else if let Some(link) = &shell.hub.read(cx).link {
                    link.look_again();
                }
                shell.see_if_its_front(window, cx);
                shell.read_open(window, cx);
            }),
            cx.observe_window_appearance(window, |shell, _, cx| {
                if shell.hub.read(cx).prefs.look == Look::System {
                    crate::look::apply(Look::System, cx);
                }
            }),
        ];
        if at.is_none() {
            watching.push(cx.observe_window_bounds(window, |shell, window, cx| {
                let WindowBounds::Windowed(at) = window.window_bounds() else {
                    return;
                };
                let bounds =
                    [at.origin.x, at.origin.y, at.size.width, at.size.height].map(f32::from);
                shell.keep(cx, |kept| kept.bounds = Some(bounds));
            }));
        }
        window.on_window_should_close(cx, |_, cx| leaving::may_close(cx));
        let page = page::Page::new(hub.read(cx).copies.clone(), window, cx);
        watching.push(cx.observe_in(&page, window, |shell, _, window, cx| {
            shell.things_changed(window, cx);
            cx.notify();
        }));
        watching.push(cx.subscribe_in(
            &page,
            window,
            |shell, page, event, window, cx| match event {
                PageEvent::Said(thread, said) => {
                    shell.page_said(page, *thread, said, window, cx);
                }
                PageEvent::Failed(why) => {
                    (shell.page, shell.page_failed) = (None, Some(why.clone()));
                    cx.notify();
                }
            },
        ));
        let paired = hub.read(cx).link.is_some();
        let last = hub.read(cx).prefs.thread.map(At::Thread);
        let ticking = cx.spawn(async |shell, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
                if shell.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        let composer = Composer::new(window, cx);
        let models = hub.read(cx).prefs.models.clone();
        let mut shell = Self {
            hub,
            page: Some(page),
            page_failed: None,
            holes: Holes::default(),
            spots: Spots::default(),
            room: Rc::default(),
            away: Rc::default(),
            at: At::Nothing,
            was_there: false,
            back: vec![],
            forward: vec![],
            composer,
            peek: None,
            tips: cx.new(|_| Tips::new()),
            over: None,
            archiving: Archiving::default(),
            opened: 0,
            news: News::default(),
            places: Places::default(),
            toasts: Toasts::default(),
            side: Side::default(),
            agreed: Agreed::default(),
            loaded: Loaded::default(),
            held: None,
            setup: None,
            adding: vec![],
            settling: None,
            fields: Fields::default(),
            showing: Showing {
                folded: kept.folded.clone(),
                folded_threads: kept.folded_threads.clone(),
                ..Showing::default()
            },
            models,
            kept,
            focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            region: Rc::default(),
            under: Rc::default(),
            can_join: false,
            chips: Rc::default(),
            past: vec![],
            wanted: at.or(last),
            shows_trouble: false,
            left_unread: None,
            _watching: watching,
            _ticking: ticking,
            taking_keys: Task::ready(()),
            escape: Escape::default(),
            talk: None,
            talk_key: TalkKey::default(),
            launching: None,
        };
        if at.is_none() {
            shell.launches(paired, window, cx);
        }
        if !paired {
            shell.setup = Some(Setup::first(&shell.hub, window, cx));
            shell.use_the_gateway_here(cx);
        } else if !shell.hub.read(cx).prefs.welcomed {
            shell.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| prefs.welcomed = true)
            });
        }
        shell.focus.focus(window, cx);
        shell.see_if_its_front(window, cx);
        shell.hub_changed(window, cx);
        shell
    }

    fn launches(&mut self, is_paired: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<Launch>() {
            return;
        }
        self.launching = cx.remove_global::<Launch>().0;
        if let Some(launching) = self.launching.as_mut().filter(|_| is_paired) {
            let has_kept = !self.hub.read(cx).index.threads.is_empty();
            launching.connects(has_kept);
        }
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |shell, _, _| {
                shell.launching = shell.launching.take().and_then(Launching::drawn);
            });
        });
    }

    fn follow_launch(&mut self, cx: &App) {
        let Some(launching) = self.launching.take() else {
            return;
        };
        match &self.hub.read(cx).status {
            Status::Connecting => self.launching = Some(launching),
            Status::Online => self.launching = launching.connected(),
            Status::Offline(_) => launching.couldnt_connect("offline"),
            Status::Refused(_) => launching.couldnt_connect("refused"),
            Status::Suspended => launching.couldnt_connect("suspended"),
            Status::TooOld => launching.couldnt_connect("too_old"),
        }
    }

    fn see_if_its_front(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.toasts.is_front = window.is_window_active();
        if self.toasts.is_front {
            let id = window.window_handle().window_id();
            self.hub.update(cx, |hub, _| hub.last_used = Some(id));
        }
    }

    fn is_the_last_used(&self, window: &Window, cx: &App) -> bool {
        let last = self.hub.read(cx).last_used;
        let open: Vec<_> = cx
            .windows()
            .iter()
            .map(AnyWindowHandle::window_id)
            .collect();
        let last = last.filter(|last| open.contains(last));
        last.or(open.first().copied()) == Some(window.window_handle().window_id())
    }

    pub fn link(&self, cx: &App) -> Option<Link> {
        self.hub.read(cx).link.clone()
    }

    pub fn tell(&self, thread: ThreadId, command: ThreadCommand, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| hub.tell(thread, command, cx));
    }

    pub fn put_away(
        &mut self,
        thread: ThreadId,
        command: ThreadCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let left = match self.at {
            At::Thread(open) => sidebar::project_left(index, open, thread),
            _ => None,
        };
        self.tell(thread, command, cx);
        if let Some(project) = left {
            self.go(At::New(Some(project)), window, cx);
        }
    }

    pub fn ask<T: Send + 'static>(
        &self,
        asked: Asked<T>,
        what: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, answer, window, cx| match answer {
                Ok(answer) => then(shell, answer, window, cx),
                Err(error) => shell.failed(what, &error, cx),
            },
        );
    }

    pub fn ask_either<T: Send + 'static>(
        &self,
        asked: Asked<T>,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |shell, cx| {
            let answer = asked.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                let answer = answer.map_err(|error| shell.hub.read(cx).why(&error));
                then(shell, answer, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn keep(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut prefs::Window)) {
        change(&mut self.kept);
        let kept = self.kept.clone();
        self.hub
            .update(cx, |hub, cx| hub.remember(cx, |prefs| prefs.window = kept));
        cx.notify();
    }

    fn hub_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_launch(cx);
        self.see_if_it_started(window, cx);
        let hub = self.hub.read(cx);
        if hub.status == Status::Online {
            self.shows_trouble = false;
        }
        let known = match hub.status {
            Status::Refused(_) | Status::Suspended | Status::TooOld => false,
            Status::Online => true,
            Status::Connecting | Status::Offline(_) => !hub.index.state.devices.is_empty(),
        };
        if known && self.setup.is_none() && self.at == At::Nothing {
            let exists = |at: &At| match at {
                At::Thread(thread) => hub.index.threads.contains_key(thread),
                _ => true,
            };
            match self.wanted.take().filter(exists) {
                Some(at) => self.go(at, window, cx),
                None => self.new_thread(window, cx),
            }
        }
        if let At::Thread(thread) = self.at
            && self.hub.read(cx).status == Status::Online
            && !self.hub.read(cx).index.threads.contains_key(&thread)
        {
            self.at = At::Nothing;
            self.new_thread(window, cx);
        }
        self.leave_if_removed_elsewhere(window, cx);
        if let Some(setup) = &mut self.setup {
            let step = setup.hub_changed(&self.hub, cx);
            self.setup_moved(step, window, cx);
        }
        self.read_open(window, cx);
        self.settle(window, cx);
        self.show_leaving(window, cx);
        self.complete_start(window, cx);
        self.tell_page_names(cx);
        self.side_changed(window, cx);
        cx.notify();
    }

    fn read_open(&mut self, window: &Window, cx: &mut Context<Self>) {
        let held = self.showing.held;
        if window.is_window_active() && self.read_shown(cx) {
            self.showing.held = held.or(self.at.thread().map(|thread| (thread, State::Working)));
        }
    }

    fn read_shown(&mut self, cx: &mut Context<Self>) -> bool {
        let At::Thread(thread) = self.at else {
            return false;
        };
        let is_hidden = self.shows_trouble || self.is_covered();
        !is_hidden && self.left_unread != Some(thread) && self.read(thread, cx)
    }

    pub fn read(&mut self, thread: ThreadId, cx: &mut Context<Self>) -> bool {
        let was = self.hub.update(cx, |hub, cx| hub.read(thread, cx));
        if let Some(was) = was.filter(|_| self.at == At::Thread(thread)) {
            self.showing.held = Some((thread, was));
            cx.notify();
        }
        was.is_some()
    }

    fn is_used(&self, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, _| hub.is_used());
    }

    pub fn leave_unread(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.left_unread = Some(thread);
        self.tell(thread, ThreadCommand::Unread, cx);
    }

    pub fn tell_page_names(&self, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let state = &hub.index.state;
        let devices: BTreeMap<_, _> = state
            .devices
            .iter()
            .map(|(id, device)| {
                (
                    *id,
                    if *id == hub.device {
                        "this device".into()
                    } else {
                        device.name.clone()
                    },
                )
            })
            .collect();
        let profiles: BTreeMap<_, _> = state
            .profiles
            .iter()
            .map(|(id, p)| {
                (
                    *id,
                    json!({"agent": p.harness.short_name(), "name": p.name}),
                )
            })
            .collect();
        let models: BTreeMap<_, _> = self
            .models
            .values()
            .flatten()
            .map(|model| (model.id.clone(), model.name.clone()))
            .collect();
        let names = json!({"devices": devices, "profiles": profiles, "models": models});
        let theme = if look(cx).dark { "dark" } else { "light" };
        let pace = pace(cx);
        let hub = self.hub.read(cx);
        let elsewhere = self
            .worker(cx)
            .filter(|worker| !hub.is_here(*worker))
            .map(|worker| hub.device_name(worker));
        for page in self.page.iter().chain(self.side.blocks()) {
            page.update(cx, |page, _| {
                page.set_up(theme, pace, names.clone());
                page.set_elsewhere(elsewhere.clone());
            });
        }
        if let Some(page) = &self.page {
            let pr = self.threads_pr(cx);
            let subthreads = self.subthreads(cx);
            let held = self.held_thread(cx);
            page.update(cx, |page, _| {
                page.set_pr(pr);
                page.set_subthreads(subthreads);
                page.set_held(held);
            });
        }
        self.tell_unsent(cx);
    }

    fn threads_pr(&self, cx: &App) -> Option<ThreadsPr> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let index = &self.hub.read(cx).index;
        let pr = index.threads.get(&thread)?.summary.pr.as_ref();
        let id = pr.and_then(|pr| PrId::of_url(&pr.url));
        let card = id.and_then(|id| index.prs.get(&id).cloned());
        Some(ThreadsPr { thread, card })
    }

    fn held_thread(&self, cx: &App) -> Option<HeldThread> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let index = &self.hub.read(cx).index;
        let held = holds::of(index, thread, meh_client::now_ms());
        Some(HeldThread { thread, held })
    }

    fn subthreads(&self, cx: &App) -> Option<Subthreads> {
        let At::Thread(of) = self.at else {
            return None;
        };
        let now = subthreads::of(&self.hub.read(cx).index, of);
        Some(Subthreads { of, now })
    }

    pub fn go(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.shows_trouble) {
            cx.notify();
        }
        if self.at == at {
            return self.focus_main(window, cx);
        }
        if let (At::New(_), At::New(Some(project))) = (self.at, at) {
            return self.change_project(project, window, cx);
        }
        if self.hub.read(cx).link.is_none() {
            return;
        }
        if self.at != At::Nothing {
            self.back.push(self.at);
        }
        self.forward.clear();
        self.arrive(at, window, cx);
    }

    pub fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let exists = |project| hub.index.state.projects.contains_key(&project);
        let there = self.back.iter().rev().copied().find(|at| match at {
            At::Thread(thread) => hub.index.threads.contains_key(thread),
            At::New(project) => project.is_none_or(exists),
            _ => false,
        });
        match there {
            Some(at) => self.go(at, window, cx),
            None => self.new_thread(window, cx),
        }
    }

    fn step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (from, to) = if back {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        let index = &self.hub.read(cx).index;
        let next = std::iter::from_fn(|| from.pop()).find(|at| at.is_in(index));
        if let Some(at) = next {
            to.push(self.at);
            self.arrive(at, window, cx);
        }
    }

    fn is_there(&self, at: At, cx: &App) -> bool {
        at.is_in(&self.hub.read(cx).index)
    }

    fn leave_if_removed_elsewhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.at.page() else { return };
        let is_there = self.is_there(self.at, cx);
        if self.was_there && !is_there && self.hub.read(cx).status == Status::Online {
            return self.leave_removed(page, window, cx);
        }
        self.was_there |= is_there;
    }

    pub fn leave_removed(&mut self, to: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.arrive(At::Settings(to), window, cx);
    }

    pub fn leave_everything(&mut self, cx: &mut Context<Self>) {
        self.at = At::Nothing;
        (self.back, self.forward) = (vec![], vec![]);
        (self.wanted, self.shows_trouble) = (None, false);
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.close());
        }
    }

    pub fn is_covered(&self) -> bool {
        self.page_of_setup().is_some()
    }

    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        let At::Thread(thread) = self.at else { return };
        let place = self.hub.read(cx).prefs.places.get(&thread).cloned();
        if let (Some(page), Some(link)) = (&self.page, self.link(cx)) {
            let starting = self.starting(thread, cx);
            page.update(cx, |page, cx| {
                page.close();
                page.open(&link, thread, starting, place, cx);
            });
        }
        self.side_lost();
    }

    pub fn go_back_to(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        self.back.pop_if(|last| *last == at);
        self.arrive(at, window, cx);
    }

    fn arrive(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_talking(cx);
        self.at = at;
        self.was_there = self.is_there(at, cx);
        (self.showing.held, self.left_unread) = (None, None);
        let is_new = matches!(at, At::New(_));
        self.peek = is_new.then(|| cx.new(Peek::new));
        self.tips.update(cx, |tips, cx| match is_new {
            true => tips.show(cx),
            false => tips.hide(),
        });
        self.shows_trouble = false;
        self.over = None;
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| match at {
                At::Thread(thread) => prefs.thread = Some(thread),
                At::New(Some(project)) => prefs.last_project = Some(project),
                _ => {}
            });
        });
        let place = match at {
            At::Thread(thread) => self.hub.read(cx).prefs.places.get(&thread).cloned(),
            _ => None,
        };
        self.tell_unsent(cx);
        if let (Some(page), Some(link)) = (&self.page, self.link(cx)) {
            let starting = at.thread().and_then(|thread| self.starting(thread, cx));
            let pr = self.threads_pr(cx);
            let subthreads = self.subthreads(cx);
            let held = self.held_thread(cx);
            page.update(cx, |page, cx| match at {
                At::Thread(thread) => {
                    page.set_pr(pr);
                    page.set_subthreads(subthreads);
                    page.set_held(held);
                    page.open(&link, thread, starting, place, cx);
                }
                _ => page.close(),
            });
        }
        self.fill_composer(window, cx);
        self.fields = std::mem::take(&mut self.fields).start_over();
        self.arrive_at_settings(window, cx);
        self.read_shown(cx);
        self.side_opened(window, cx);
        self.tell_page_names(cx);
        self.focus_main(window, cx);
        let title = match at {
            At::Thread(thread) => {
                meh_client::path(&self.hub.read(cx).index, thread).map(|(_, title)| title)
            }
            _ => None,
        };
        window.set_window_title(&title.unwrap_or_else(|| "meh".into()));
        cx.notify();
    }

    pub fn new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.at, At::New(_)) {
            return self.go(self.at, window, cx);
        }
        let hub = self.hub.read(cx);
        let projects = &hub.index.state.projects;
        if projects.is_empty() {
            self.arrive(At::Nothing, window, cx);
            return self.focus.focus(window, cx);
        }
        let project = compose::likely_project(projects.keys().copied(), hub.prefs.last_project);
        self.go(At::New(project), window, cx);
    }

    pub fn focus_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.let_go_of_page(cx);
        self.point_main(window, cx);
    }

    fn point_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.fields.licenses.clone() {
            return list.update(cx, |list, cx| list.focus(window, cx));
        }
        match self.at {
            At::Archived => self.focus_archive(window, cx),
            At::Thread(_) | At::New(_) if self.setup.is_none() && !self.shows_trouble => {
                self.composer.focus(window, cx)
            }
            _ => self.focus.focus(window, cx),
        }
    }

    pub fn point_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.over {
            None => return self.point_main(window, cx),
            Some(Over::List(list)) => list.field.clone(),
            Some(Over::Dialog(dialog)) => dialog.field.clone(),
            Some(Over::Leaving { .. }) => None,
        };
        match field {
            Some(field) => field.update(cx, |field, cx| field.focus(window, cx)),
            None => self.list_focus.focus(window, cx),
        }
    }

    pub fn let_go_of_page(&self, cx: &App) {
        if let Some(page) = &self.page {
            page.read(cx).web().let_go();
        }
        self.side.let_go(cx);
    }

    fn next_thread(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.is_some() {
            return;
        }
        self.showing.unsent = self.hub.read(cx).outbox().not_sent();
        let sections = sidebar::sections(&self.hub.read(cx).index, &self.showing);
        let threads: Vec<_> = sections
            .into_iter()
            .flat_map(|section| section.rows)
            .map(|row| row.thread)
            .collect();
        let here = threads
            .iter()
            .position(|thread| self.at == At::Thread(*thread));
        let next = match here {
            Some(at) => (at as isize + by).rem_euclid(threads.len() as isize) as usize,
            None if by > 0 => 0,
            None => threads.len().saturating_sub(1),
        };
        if let Some(thread) = threads.get(next) {
            self.go(At::Thread(*thread), window, cx);
        }
    }

    fn next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let mut waiting = sidebar::waiting(index);
        waiting.extend(sidebar::unread(index));
        let here = waiting
            .iter()
            .position(|thread| self.at == At::Thread(*thread));
        let next = waiting.get(here.map_or(0, |at| (at + 1) % waiting.len()));
        match next {
            Some(thread) => self.go(At::Thread(*thread), window, cx),
            None => self.cant(say(Moment::AllQuiet, meh_client::now_ms()), cx),
        }
    }

    pub fn page_said(
        &mut self,
        page: &Entity<page::Page>,
        thread: ThreadId,
        said: &Said,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            said,
            Said::Pressed | Said::Entered | Said::Place { .. } | Said::Key { .. }
        ) {
            self.is_used(cx);
        }
        if self.change_unsent(thread, said, window, cx) {
            return;
        }
        match said {
            Said::SendNow { .. } | Said::TakeBack { .. } => {}
            Said::Answer { question, text } => {
                self.tell(
                    thread,
                    ThreadCommand::Answer {
                        question: *question,
                        answer: text.clone(),
                    },
                    cx,
                );
            }
            Said::State { .. } | Said::Queues { .. } => cx.notify(),
            Said::OpenPanel { name, detail } => self.open_from_page(name, detail, window, cx),
            Said::OpenLink { url } => self.open_link(url, window, cx),
            Said::StartAnyway => self.tell(thread, ThreadCommand::StartAnyway, cx),
            Said::DontResume => self.tell(thread, ThreadCommand::DontResume, cx),
            Said::Resume => self.carry_on(thread, cx),
            Said::SignIn => {
                let threads = &self.hub.read(cx).index.threads;
                if let Some(profile) = threads.get(&thread).map(|it| it.summary.profile) {
                    self.sign_in_to(profile, window, cx);
                }
            }
            Said::EditMessage { message, text } => {
                let content = page.read(cx).reworded(*message, text);
                let command = match content {
                    None => return,
                    Some(content) if content.is_empty() => {
                        ThreadCommand::Remove { message: *message }
                    }
                    Some(content) => ThreadCommand::Edit {
                        message: *message,
                        content,
                    },
                };
                self.tell(thread, command, cx);
            }
            Said::RemoveMessage { message } => {
                self.tell(thread, ThreadCommand::Remove { message: *message }, cx)
            }
            Said::MoveMessage { message, before } => {
                let (message, before) = (*message, *before);
                self.tell(thread, ThreadCommand::Move { message, before }, cx)
            }
            Said::StopAndSend => self.tell(thread, ThreadCommand::Interrupt, cx),
            Said::CancelWait { wait } => {
                self.tell(thread, ThreadCommand::CancelWait { wait: *wait }, cx)
            }
            Said::Suggestion { suggestion, act } => {
                let (suggestion, act) = (*suggestion, *act);
                self.tell(thread, ThreadCommand::Suggestion { suggestion, act }, cx)
            }
            Said::UpdateNow => {
                let threads = &self.hub.read(cx).index.threads;
                if let Some(worker) = threads.get(&thread).map(|it| it.worker) {
                    self.update_devices(vec![worker], window, cx);
                }
            }
            Said::ChangeLimit => {
                let threads = &self.hub.read(cx).index.threads;
                if let Some(worker) = threads.get(&thread).map(|it| it.worker) {
                    self.go(At::Device(worker), window, cx);
                }
            }
            Said::StopTask { task } => {
                self.tell(thread, ThreadCommand::StopTask { task: task.clone() }, cx)
            }
            Said::Broke { kind, error, stack } => tracing::error!(
                "exception.type" = kind,
                "exception.message" = error,
                "exception.stacktrace" = stack,
                "the conversation page broke"
            ),
            Said::AskToFix { seq } => self.ask_to_fix(thread, *seq, cx),
            Said::Copy { text } => {
                #[expect(clippy::disallowed_methods, reason = "the page shows it was copied")]
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
            Said::CopyBlock { block } => self.with_block(*block, window, cx, Self::copy_block),
            Said::SaveBlock { block } => self.with_block(*block, window, cx, Self::save_block),
            Said::Place { place } => {
                let place = place.clone();
                self.hub.update(cx, |hub, cx| {
                    hub.remember(cx, |prefs| match place {
                        Some(place) => drop(prefs.places.insert(thread, place)),
                        None => drop(prefs.places.remove(&thread)),
                    });
                });
            }
            Said::Key {
                key,
                ctrl,
                meta,
                alt,
                shift,
            } => {
                self.key_from_page(
                    key,
                    Modifiers {
                        control: *ctrl,
                        alt: *alt,
                        shift: *shift,
                        platform: *meta,
                        function: false,
                    },
                    window,
                    cx,
                );
            }
            Said::Released { key } => self.a_key_was_released(&key.to_lowercase(), cx),
            Said::System { less_motion } => {
                let less = *less_motion;
                self.hub.update(cx, |hub, cx| hub.set_less_motion(less, cx));
            }
            Said::Pressed => {
                if self.over.is_some() {
                    self.over = None;
                    cx.notify();
                }
            }
            Said::Dragged => {}
            Said::Entered => window.defer(cx, |window, cx| {
                let gone = MouseMoveEvent {
                    position: point(px(-1.), px(-1.)),
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                };
                window.dispatch_event(PlatformInput::MouseMove(gone), cx);
            }),
            Said::App {
                id,
                block,
                method,
                params,
            } => {
                let call = for_thread::App {
                    seq: block.seq,
                    index: block.index,
                    method: method.clone(),
                    params: params.clone(),
                };
                self.app_called(page.clone(), thread, *id, call, window, cx);
            }
            Said::Closable { .. } => {
                self.escape.forget_to_ask();
                cx.notify();
            }
            Said::NeedEvents { .. }
            | Said::NeedStep { .. }
            | Said::NeedTurn { .. }
            | Said::Drawn { .. } => {}
        }
    }

    fn key_from_page(
        &mut self,
        key: &str,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.point_top(window, cx);
        self.taking_keys = cx.spawn_in(window, async move |shell, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = shell.update(cx, |shell, cx| shell.let_go_of_page(cx));
        });
        if key == "Escape" && !modifiers.modified() {
            return self.escape("page", window, cx);
        }
        let name = match key {
            " " => "space".into(),
            key => key.trim_start_matches("Arrow").to_lowercase(),
        };
        let typed = (key.chars().count() == 1 && !modifiers.control && !modifiers.platform)
            .then(|| key.to_owned());
        let keystroke = Keystroke {
            modifiers,
            key: name,
            key_char: typed,
        };
        window.on_next_frame(move |window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
        cx.notify();
    }

    pub fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = meh_client::read_link(url) {
            return self.go(At::Thread(thread), window, cx);
        }
        if local_port(url).is_some() && self.side.has_a_thread() {
            return self.open_page(url, window, cx);
        }
        if ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| url.starts_with(scheme))
        {
            cx.open_url(url);
        }
    }

    fn ask_to_fix(&mut self, thread: ThreadId, seq: u64, cx: &mut Context<Self>) {
        let event = self
            .page
            .as_ref()
            .and_then(|page| page.read(cx).event_at(seq));
        let Some(EventKind::PrChanged { pr, note }) = event.map(|event| event.kind) else {
            return;
        };
        let text = format!(
            "{note}\n\nPlease look at pull request #{} and fix this. Fix only what this pull request caused, and never skip a check.",
            pr.number
        );
        self.say_to(thread, vec![Block::text(text)], cx);
    }

    fn with_block(
        &mut self,
        at: page::BlockRef,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: fn(&mut Self, Block, Vec<u8>, &mut Window, &mut Context<Self>),
    ) {
        let Some(page) = &self.page else { return };
        let page = page.read(cx);
        let (Some(block), Some(thread), Some(link)) =
            (page.block(at), page.thread(), self.link(cx))
        else {
            return;
        };
        let data = match &block {
            Block::Image { data, .. }
            | Block::Audio { data, .. }
            | Block::Resource { data, .. } => data.clone(),
            Block::App { html, .. } => html.clone(),
            Block::Text { text } => Data::Text(text.clone()),
            Block::Structured { value } => Data::Text(format!("{value:#}")),
            Block::ResourceLink { uri, .. } => Data::Text(uri.clone()),
        };
        match data {
            Data::Text(text) => then(self, block, text.into_bytes(), window, cx),
            Data::Base64(text) => then(self, block, decode(&text).unwrap_or_default(), window, cx),
            Data::Blob { id, .. } => self.ask(
                self.hub.read(cx).copies.blob(&link, thread, id),
                "Couldn't get that",
                window,
                cx,
                move |shell, (_, bytes), window, cx| {
                    then(shell, block, bytes, window, cx);
                },
            ),
        }
    }

    #[expect(clippy::disallowed_methods, reason = "the page shows it was copied")]
    fn copy_block(&mut self, block: Block, bytes: Vec<u8>, _: &mut Window, cx: &mut Context<Self>) {
        let image = match &block {
            Block::Image { mime, .. } => ImageFormat::from_mime_type(mime),
            _ => None,
        };
        let item = match image {
            Some(format) => ClipboardItem::new_image(&Image::from_bytes(format, bytes)),
            None => ClipboardItem::new_string(String::from_utf8_lossy(&bytes).into_owned()),
        };
        cx.write_to_clipboard(item);
    }

    fn save_block(
        &mut self,
        block: Block,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = std::env::home_dir().unwrap_or_default();
        let downloads = folder.join("Downloads");
        let folder = if downloads.is_dir() {
            downloads
        } else {
            folder
        };
        let asked = cx.prompt_for_new_path(&folder, Some(&frames::file_name(&block)));
        cx.spawn_in(window, async move |shell, cx| {
            let Ok(Ok(Some(path))) = asked.await else {
                return;
            };
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let saved = cx
                .background_spawn(async move { std::fs::write(path, bytes) })
                .await;
            let _ = shell.update(cx, |shell, cx| match saved {
                Ok(()) => shell.done_unseen(format!("Saved {name}"), cx),
                Err(error) => shell.failed(format!("Couldn't save {name}"), &error.to_string(), cx),
            });
        })
        .detach();
    }

    fn app_called(
        &mut self,
        page: Entity<page::Page>,
        thread: ThreadId,
        id: u64,
        call: for_thread::App,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        self.ask_either(
            link.app(thread, call),
            window,
            cx,
            move |_, answer, _, cx| {
                page.read(cx).app_reply(id, &answer);
            },
        );
    }

    pub fn trouble(&self, cx: &App) -> Option<String> {
        let hub = self.hub.read(cx);
        let name = hub.gateway_name();
        matches!(hub.status, Status::Offline(_)).then(|| match hub.is_gateway_updating() {
            true => format!("Updating {name}"),
            false => format!("Can't reach {name}"),
        })
    }

    pub fn show_trouble(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shows_trouble = true;
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn render_sidebar_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = if self.kept.sidebar_hidden {
            "Show the sidebar"
        } else {
            "Hide the sidebar"
        };
        ui::icon_button("sidebar", "panel-left", name, &self.holes, cx)
            .on_click(cx.listener(|shell, _, _, cx| {
                shell.keep(cx, |kept| kept.sidebar_hidden = !kept.sidebar_hidden);
            }))
            .into_any_element()
    }

    fn render_setup_top(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let look = look(cx);
        let setup = self.setup.as_ref();
        let worker = setup
            .and_then(Setup::worker)
            .map(|worker| self.hub.read(cx).device_name(worker));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(48.))
            .pl(zoom::room_for_lights(window, px(16.), cx))
            .pr(px(16.))
            .child(wordmark())
            .child(div().flex_1())
            .children(worker.map(|name| {
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(look.quiet)
                    .child(name)
            }))
            .children(
                self.trouble(cx)
                    .map(|words| div().text_size(px(12.)).text_color(look.quiet).child(words)),
            )
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look(cx);
        let hidden = self.kept.sidebar_hidden;
        let thread = match self.at {
            At::Thread(thread) if !self.shows_trouble => Some(thread),
            _ => None,
        };
        if thread.is_none() && !hidden {
            return None;
        }
        let index = &self.hub.read(cx).index;
        let (project, title) = thread
            .and_then(|thread| meh_client::path(index, thread))
            .unwrap_or_default();
        let state = self
            .page
            .as_ref()
            .map(|page| page.read(cx).state().to_owned());
        let state = state.filter(|_| thread.is_some()).unwrap_or_default();
        let hub = self.hub.read(cx);
        let on = self
            .worker(cx)
            .filter(|_| index.workers.len() > 1 && thread.is_some())
            .map(|worker| {
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(5.))
                    .child(
                        ui::icon(logos::device(hub, worker))
                            .size(px(12.))
                            .text_color(look.quiet),
                    )
                    .child(div().min_w_0().truncate().child(hub.device_name(worker)))
            });
        let state = (!state.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .child(div().w(px(1.)).h(px(10.)).bg(look.faint))
                .child(state)
        });
        let unread = || {
            let unread = sidebar::unread(index);
            let others = unread.iter().filter(|it| Some(**it) != thread).count();
            (others > 0).then(|| (State::Unread, format!("{others} unread")))
        };
        let waits = sidebar::need_you(index, thread).map(|words| (State::NeedsYou, words));
        let waits = waits.or_else(unread).filter(|_| hidden);
        let waits = waits.map(|(state, words)| {
            ui::button("waiting", words, Weight::Quiet, cx)
                .flex_row_reverse()
                .child(ui::mark(state, false, &look, cx))
                .on_click(cx.listener(|shell, _, window, cx| shell.next_waiting(window, cx)))
        });
        let left = if hidden { px(10.) } else { px(20.) };
        Some(
            div()
                .id("thread-header")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(48.))
                .pl(if hidden {
                    zoom::room_for_lights(window, left, cx)
                } else {
                    left
                })
                .pr(px(10.))
                .children(hidden.then(|| self.render_sidebar_toggle(cx)))
                .children(self.at.page().map(|_| {
                    ui::button("threads-again", "Back to threads", Weight::Quiet, cx)
                        .text_color(look.quiet)
                        .on_click(
                            cx.listener(|shell, _, window, cx| shell.leave_settings(window, cx)),
                        )
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(15.))
                                .line_height(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(look.quiet)
                                .child(div().min_w_0().truncate().child(project))
                                .children(on)
                                .children(state),
                        ),
                )
                .children(self.trouble(cx).filter(|_| hidden).map(|words| {
                    ui::button("trouble", words, Weight::Quiet, cx)
                        .text_color(look.quiet)
                        .on_click(
                            cx.listener(|shell, _, window, cx| shell.show_trouble(window, cx)),
                        )
                }))
                .children(waits)
                .children(self.render_side_buttons(cx))
                .into_any_element(),
        )
    }

    fn render_note(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let note = notes::current(
            &hub.index,
            hub.prefs.seen_note.as_deref(),
            meh_client::now_ms(),
        )?;
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(38.))
            .px(px(16.))
            .bg(look.pick)
            .text_size(px(13.))
            .text_color(look.quiet)
            .child(div().min_w_0().truncate().child(note.text().to_owned()));
        for (at, (label, commands)) in note.choices().into_iter().enumerate() {
            row = row.child(ui::button(("note", at), label, Weight::Quiet, cx).on_click(
                cx.listener(move |shell, _, window, cx| {
                    for (thread, command) in commands.clone() {
                        match command {
                            ThreadCommand::Archive { .. } => {
                                shell.archive_or_ask(thread, window, cx);
                            }
                            _ => shell.tell(thread, command, cx),
                        }
                    }
                }),
            ));
        }
        if let notes::Note::Restarting { device, .. } = note {
            let now = ui::button("restart-now", "Update now", Weight::Quiet, cx);
            row = row.child(match hub.updates.is_asked(device) {
                true => ui::busy("Updating", cx),
                false => now
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.update_devices(vec![device], window, cx);
                    }))
                    .into_any_element(),
            });
        }
        if let notes::Note::Archived { day, .. } = note {
            row = row.child(div().flex_1()).child(
                ui::icon_button("dismiss-note", "x", "Dismiss", &self.holes, cx).on_click(
                    cx.listener(move |shell, _, _, cx| {
                        let day = day.clone();
                        shell.hub.update(cx, |hub, cx| {
                            hub.remember(cx, |prefs| prefs.seen_note = Some(day))
                        });
                    }),
                ),
            );
        }
        Some(row)
    }

    fn is_page_shown(&self, cx: &App) -> bool {
        matches!(self.at, At::Thread(_))
            && self
                .page
                .as_ref()
                .is_some_and(|page| page.read(cx).is_shown())
    }

    fn render_thread(&self, thread: ThreadId, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let page = self.page.as_ref().map(|page| page.read(cx));
        if let Some(page) = &page
            && page.is_shown()
        {
            let region = self.region.clone();
            return canvas(
                move |bounds, _, _| region.set(Some(bounds)),
                |_, (), _, _| {},
            )
            .size_full()
            .into_any_element();
        }
        let listed = hub.index.threads.get(&thread);
        let name = listed
            .map(|listed| hub.device_name(listed.worker))
            .unwrap_or_default();
        let words = match (&self.page_failed, page.map(|page| page.waiting)) {
            (Some(why), _) => format!("The conversation can't be shown: {why}."),
            (_, Some(Waiting::Offline)) => {
                format!(
                    "{name} is offline, and this conversation lives there. It'll open once {name} is back."
                )
            }
            (_, Some(Waiting::Gone)) => "This thread was deleted.".into(),
            (_, Some(Waiting::Loading)) if matches!(hub.status, Status::Offline(_)) => {
                let gateway = hub.gateway_name();
                format!(
                    "This conversation isn't on this device yet. It'll open once {gateway} is back."
                )
            }
            _ => String::new(),
        };
        let is_away = matches!(page.map(|page| page.waiting), Some(Waiting::Offline));
        let way_back = listed
            .filter(|_| is_away && self.page_failed.is_none())
            .map(|listed| self.way_back(listed.worker, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(748.))
                    .px(px(24.))
                    .pt(px(28.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(12.))
                    .child(div().text_color(look.quiet).text_size(px(13.)).child(words))
                    .children(way_back),
            )
            .into_any_element()
    }

    pub fn cant_reach(&self, why: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let own = own_name();
        let words = match &hub.start_failed {
            Some(error) => {
                format!(
                    "It didn't start on this {own}: {}.",
                    error.trim_end_matches('.')
                )
            }
            None if hub.hosted_here => {
                format!("It runs on this {own}, and it may have stopped.")
            }
            None => format!(
                "{} This app reconnects as soon as it's back.",
                sentence(why)
            ),
        };
        let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
        let waiting = match gateway.map_or(0, |id| hub.outbox().waiting(id)) {
            0 => None,
            1 => Some("A message is waiting to be sent.".to_owned()),
            many => Some(format!("{many} messages are waiting to be sent.")),
        };
        let start =
            hub.hosted_here.then(|| {
                ui::button("start-gateway", "Start it", Weight::Main, cx).on_click(cx.listener(
                    |shell, _, _, cx| shell.hub.update(cx, |hub, cx| hub.start_gateway(cx)),
                ))
            });
        let title = heading(format!("Can't reach {}", hub.gateway_name()));
        let can_have_moved = !hub.hosted_here && hub.link.is_some();
        let change = can_have_moved.then(|| {
            ui::button("change-address", "Change address", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.change_address(window, cx)))
        });
        let words = ui::quiet(words, cx).pt(px(6.)).line_height(relative(1.5));
        let another = self.another_gateway_button(cx);
        let waiting = waiting.map(|words| ui::quiet(words, cx).pt(px(6.)));
        vec![
            div()
                .child(title)
                .child(words)
                .children(waiting)
                .into_any_element(),
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(start)
                .children(change)
                .child(another)
                .into_any_element(),
        ]
    }

    fn connect_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.hub.read(cx).gateway_here();
        self.setup = Some(match here {
            Some(_) => Setup::another_gateway(&self.hub, window, cx),
            None => Setup::again(&self.hub, window, cx),
        });
        self.setup_shown(window, cx);
        if let Some(here) = here {
            self.set_up_here(here, cx);
        }
    }

    fn change_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let title = format!("What's {}'s address now?", hub.gateway_name());
        let last = hub.link.as_ref().and_then(Link::address);
        self.ask_for(
            title,
            &last.unwrap_or_default(),
            "Connect",
            |shell, typed, _, cx| {
                let Some(link) = shell.link(cx).filter(|_| !typed.trim().is_empty()) else {
                    return Answer::Done;
                };
                Answer::Waits(Wait {
                    on: link.find_at(typed),
                    to: "connect".into(),
                    then: then(|shell, _, cx| {
                        shell.hub.update(cx, |hub, cx| hub.keep_addresses(cx));
                    }),
                })
            },
            window,
            cx,
        );
    }

    fn another_gateway_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::button("another-gateway", "Use another gateway", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.use_another_gateway(window, cx)))
    }

    fn render_unreachable(&self, why: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(24.))
            .child(
                div()
                    .w_full()
                    .max_w(px(400.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(self.cant_reach(why, cx)),
            )
            .into_any_element()
    }

    fn render_nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let hub = self.hub.read(cx);
        if let Status::Offline(why) = &hub.status {
            return self.render_unreachable(&why.clone(), cx);
        }
        let words = match &hub.status {
            Status::Connecting if hub.starting => "Starting meh on this device.".into(),
            Status::Connecting => format!("Connecting to {}.", hub.gateway_name()),
            Status::Offline(_) => String::new(),
            Status::Refused(why) => format!("{} won't let this app in: {why}.", hub.gateway_name()),
            Status::Suspended => format!(
                "This app is suspended. Resume it in another app, or on {} with meh device resume.",
                hub.gateway_name()
            ),
            Status::TooOld => format!("{} needs a newer version of this app.", hub.gateway_name()),
            Status::Online => "Add a project to start a thread in it.".into(),
        };
        let refused = matches!(hub.status, Status::Refused(_) | Status::Suspended);
        let online = hub.status == Status::Online;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .text_color(look.quiet)
            .child(div().max_w(px(460.)).text_center().child(words))
            .when(online, |here| {
                here.child(
                    ui::button("add-first", "Add a project", Weight::Main, cx).on_click(
                        cx.listener(|shell, _, window, cx| shell.add_project(window, cx)),
                    ),
                )
            })
            .when(hub.status == Status::TooOld, |here| {
                here.child(self.render_app_update(cx))
                    .child(self.another_gateway_button(cx))
            })
            .when(refused, |here| {
                here.child(
                    ui::button("set-up-again", "Connect again", Weight::Main, cx).on_click(
                        cx.listener(|shell, _, window, cx| shell.connect_again(window, cx)),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let refused = matches!(
            self.hub.read(cx).status,
            Status::Refused(_) | Status::Suspended | Status::TooOld
        );
        let (content, composer) = match self.at {
            _ if refused || self.shows_trouble => (self.render_nothing(cx), false),
            At::Thread(thread) => (self.render_thread(thread, cx), true),
            At::New(_) => (div().into_any_element(), true),
            At::Licenses => (self.render_licenses(), false),
            At::Archived => (self.render_archive(), false),
            _ if self.at.page().is_some() => (self.render_settings(window, cx), false),
            _ => (self.render_nothing(cx), false),
        };
        let room = self.room.clone();
        let is_centred = composer && matches!(self.at, At::New(_));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .child(
                canvas(
                    move |bounds, _, _| room.set(bounds.size.width),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .bg(look(cx).ink)
            .rounded(px(10.))
            .overflow_hidden()
            .children(self.render_header(window, cx))
            .children(self.render_note(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().w_full().child(content))
                    .when(composer, |main| {
                        let floats = self.is_page_shown(cx);
                        let composer = self.render_composer(window, cx);
                        let under = self.under.clone();
                        main.child(
                            div()
                                .flex()
                                .flex_col()
                                .min_h_0()
                                .when(!is_centred, |bottom| bottom.flex_none())
                                .w_full()
                                .when(floats, |over| over.absolute().left_0().bottom_0())
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            under.set(if floats {
                                                bounds.size.height
                                            } else {
                                                px(0.)
                                            })
                                        },
                                        |_, (), _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(composer),
                        )
                    })
                    .when(is_centred, |main| {
                        main.child(
                            div()
                                .flex_grow(SPACE_BELOW_TO_ABOVE)
                                .flex_basis(px(0.))
                                .min_h_0()
                                .child(only_if_it_fits(self.render_tip())),
                        )
                    }),
            )
            .into_any_element()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look(cx);
        self.holes.0.borrow_mut().clear();
        names::forget();
        self.holes.1.set(self.over.is_some() || self.away.get());
        self.region.set(None);
        self.places.next();
        for (_, bounds) in self.side.webs(cx) {
            bounds.set(None);
        }
        let alone = self.is_side_alone(window);
        let is_first_run = self.page_of_setup().is_some_and(Setup::is_first_run);
        let body = if self.is_covered() {
            self.render_setup(window, cx)
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .py(px(GAP))
                .pr(px(GAP))
                .on_drag_move(
                    cx.listener(|shell, event, window, cx| shell.drag_edge(event, window, cx)),
                )
                .when(self.kept.sidebar_hidden, |row| row.pl(px(GAP)))
                .when(!self.kept.sidebar_hidden, |row| {
                    row.child(self.render_sidebar(window, cx))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap(px(GAP))
                        .when(!alone, |area| area.child(self.render_main(window, cx)))
                        .children(self.render_side(window, cx)),
                )
                .into_any_element()
        };
        let place = {
            let (region, holes) = (self.region.clone(), self.holes.clone());
            let (page, under) = (self.page.clone(), self.under.clone());
            let can_join = self.can_join;
            let side = self.side.webs(cx);
            move |_: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                window.defer(cx, move |window, cx| {
                    let holes = holes.0.borrow();
                    let (scale, zoom) = (window.scale_factor(), zoom::zoom(cx));
                    if let Some(page) = page {
                        page.update(cx, |page, _| {
                            page.set_inset(under.get(), can_join);
                        });
                        let web = page.read(cx).web();
                        web.place(region.get(), &holes, scale, zoom);
                    }
                    for (web, bounds) in side {
                        web.place(bounds.get(), &holes, scale, zoom);
                    }
                });
            }
        };
        let watch = {
            let (away, shell) = (self.away.clone(), cx.entity_id());
            let page_at = self.region.clone();
            move |_: Bounds<Pixels>, (): (), window: &mut Window, cx: &mut App| {
                names::tell(window, page_at.get(), cx);
                window.on_mouse_event({
                    let away = away.clone();
                    move |_: &MouseExitEvent, _, _, cx| {
                        if !away.replace(true) {
                            cx.notify(shell);
                        }
                    }
                });
                window.on_mouse_event(move |_: &MouseMoveEvent, _, _, cx| {
                    if away.replace(false) {
                        cx.notify(shell);
                    }
                });
            }
        };
        div()
            .id("shell")
            .key_context("Shell")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.rail)
            .text_color(look.text)
            .font_family(crate::look::SANS)
            .text_size(px(13.))
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                let enter = event.keystroke.key == "enter" && !event.keystroke.modifiers.modified();
                if enter
                    && shell.over.is_none()
                    && shell.is_welcoming()
                    && shell.focus.is_focused(window)
                {
                    shell.setup_next(window, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &NewThread, window, cx| {
                if shell.setup.is_none() {
                    shell.new_thread(window, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &Jump, window, cx| shell.show_jump(window, cx)))
            .on_action(cx.listener(|shell, _: &OpenSettings, window, cx| {
                if shell.setup.is_none() {
                    shell.go(At::Settings(Page::General), window, cx);
                }
            }))
            .on_action(cx.listener(|shell, _: &ToggleSidebar, _, cx| {
                shell.keep(cx, |kept| kept.sidebar_hidden = !kept.sidebar_hidden);
            }))
            .on_action(cx.listener(|shell, _: &Back, window, cx| shell.step(true, window, cx)))
            .on_action(cx.listener(|shell, _: &Forward, window, cx| shell.step(false, window, cx)))
            .on_action(
                cx.listener(|shell, _: &NextWaiting, window, cx| shell.next_waiting(window, cx)),
            )
            .on_action(
                cx.listener(|shell, _: &NextThread, window, cx| shell.next_thread(1, window, cx)),
            )
            .on_action(cx.listener(|shell, _: &PreviousThread, window, cx| {
                shell.next_thread(-1, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ToggleTerminal, window, cx| {
                shell.toggle_terminal(window, cx)
            }))
            .on_action(cx.listener(|shell, _: &ShowKeys, window, cx| shell.show_keys(window, cx)))
            .on_action(cx.listener(|_, _: &CloseWindow, window, cx| {
                if leaving::may_close(cx) {
                    window.remove_window();
                }
            }))
            .on_action(
                cx.listener(|shell, _: &Dismiss, window, cx| shell.escape("window", window, cx)),
            )
            .on_action(
                cx.listener(|shell, _: &TalkAction, window, cx| shell.talk_key_pressed(window, cx)),
            )
            .capture_key_up(cx.listener(|shell, event: &KeyUpEvent, _, cx| {
                shell.a_key_was_released(&event.keystroke.key, cx);
            }))
            .on_modifiers_changed(cx.listener(|shell, event: &ModifiersChangedEvent, _, cx| {
                shell.modifiers_were_released(event.modifiers, cx);
            }))
            .capture_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                shell.is_used(cx);
                if shell.takes_while_talking(&event.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|shell, _: &Up, _, cx| shell.move_choice(-1, cx)))
            .on_action(cx.listener(|shell, _: &Down, _, cx| shell.move_choice(1, cx)))
            .on_action(cx.listener(|shell, _: &GoIn, _, cx| shell.go_in(cx)))
            .on_action(cx.listener(|shell, _: &GoOut, _, cx| shell.go_out(cx)))
            .on_action(cx.listener(|shell, Pick(key): &Pick, window, cx| {
                shell.pick_by_key(*key, window, cx)
            }))
            .on_action(cx.listener(|shell, _: &Confirm, window, cx| shell.take_choice(window, cx)))
            .capture_any_mouse_down(cx.listener(|shell, _, _, cx| {
                shell.is_used(cx);
                shell.let_go_of_page(cx);
            }))
            .on_mouse_move(cx.listener(|shell, _, _, cx| shell.is_used(cx)))
            .on_scroll(cx.listener(|shell, _, _, cx| shell.is_used(cx)))
            .when(self.is_covered() && !is_first_run, |shell| {
                shell.child(self.render_setup_top(window, cx))
            })
            .child(body)
            .children(self.render_setup_dialog(window, cx))
            .children(self.render_over(window, cx))
            .children(self.render_toasts(cx))
            .child(deferred(canvas(place, watch).absolute().size_0()).with_priority(100))
    }
}

fn only_if_it_fits(what: Div) -> Div {
    let first_column = div().w_full().h(px(0.));
    div()
        .size_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .flex_wrap()
        .content_start()
        .child(first_column)
        .child(what.w_full().flex_none())
}

pub fn wordmark() -> Div {
    div()
        .flex_none()
        .font_family(SLAB)
        .text_size(px(18.))
        .font_weight(FontWeight::EXTRA_BOLD)
        .child("meh")
}

impl Shell {
    pub fn show_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.is_none() {
            self.show_list(Kind::Jump, window, cx);
        }
    }

    pub fn show_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.is_none() {
            self.show_list(Kind::Keys, window, cx);
        }
    }
}
