pub mod add_device;
mod bring;
mod clones;
pub mod first_run;
mod github;
mod handoff;
mod installer;
mod let_in;
mod new_project;
mod profile;
mod reach;
mod stage;
mod welcome;

use crate::{
    face::Face,
    hub::{Hub, Status},
    look::look,
    names,
    over::Then,
    rows::{self, Row},
    shell::{At, Shell},
    terminal::Terminal,
    titlebar,
    ui::{self, Weight, busy, failed, mono, sentence, trouble_line, working},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{compose, now_ms, words};
use meh_desktop::{
    installer::Installer,
    setup::{self, Offer},
    ssh,
    standing::Standing,
    wsl,
};
use meh_link::{
    api::{
        CloneFolders, ErrorCode, FoundRepository, GitHub, GitHubRepository, Index, WorkerInfo,
        devices::GetIndex,
        for_worker,
        profiles::{AddProfile, GetAccounts, ProfileSource, SignedInAccount},
        projects::{AddProject, AddProjectFrom, AddedProject, StartProject},
    },
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    pairing::Code,
    place::{self, Presence},
    problem::Reason,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    known::Known,
    profile::Harness,
};
use std::{
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use {
    add_device::NewDevice,
    bring::Bring,
    github::SigningIn,
    let_in::LetIn,
    new_project::Making,
    profile::Adding,
    reach::{Reaching, SwitchTo},
    stage::Stage,
};

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Here,
    Wsl(String),
}

pub enum Step {
    Bring(Box<Bring>),
    Clones {
        worker: DeviceId,
        folders: Option<CloneFolders>,
    },
    Welcome,
    Choose,
    Another {
        code: Code,
        by_hand: bool,
        typed: usize,
        let_in: Option<LetIn>,
    },
    Project {
        worker: Option<DeviceId>,
        found: Option<Vec<FoundRepository>>,
        on_github: OnGitHub,
        chosen: Option<Offer>,
    },
    New(Making),
    Computer(Box<NewDevice>),
    Joined {
        worker: DeviceId,
        agents: Agents,
    },
    Profile(Adding),
    Connector,
    Skills,
    GitHub(SigningIn),
}

#[derive(Default)]
pub enum OnGitHub {
    #[default]
    NotAsked,
    Asked,
    Known(Known<Vec<GitHubRepository>>),
    Failed(String),
}

impl OnGitHub {
    fn asks(&mut self, github: &GitHub) -> bool {
        if !github.is_signed_in() {
            *self = Self::NotAsked;
        }
        let asks = github.is_signed_in() && matches!(self, Self::NotAsked);
        if asks {
            *self = Self::Asked;
        }
        asks
    }

    fn all(&self) -> &[GitHubRepository] {
        match self {
            Self::Known(known) => &known.is,
            Self::NotAsked | Self::Asked | Self::Failed(_) => &[],
        }
    }

    fn trouble(&self) -> Option<&str> {
        match self {
            Self::Known(known) => known.trouble.as_deref(),
            Self::Failed(why) => Some(why),
            Self::NotAsked | Self::Asked => None,
        }
    }
}

#[derive(Default)]
pub struct Agents {
    found: Option<Vec<SignedInAccount>>,
    asked: Option<Vec<String>>,
}

fn added(found: SignedInAccount) -> AddProfile {
    let SignedInAccount {
        harness, account, ..
    } = found;
    AddProfile {
        id: ProfileId::made_at(now_ms()),
        group: None,
        from: ProfileSource::Found { harness, account },
    }
}

impl Agents {
    fn asks(&mut self, info: Option<&WorkerInfo>) -> bool {
        let Some(info) = info.filter(|info| info.online) else {
            return false;
        };
        let some = !info.agents.installed.is_empty() || compose::has_its_agents(info);
        if !some || self.asked.as_ref() == Some(&info.agents.installed) {
            return false;
        }
        self.asked = Some(info.agents.installed.clone());
        true
    }
}

pub struct Settling {
    gateway: DeviceId,
    agents: Agents,
}

pub struct Setup {
    pub id: u64,
    pub step: Step,
    pub face: Option<Entity<Face>>,
    pub picked: Option<Pick>,
    pub here: Option<Standing>,
    pub systems: Option<Vec<wsl::System>>,
    pub shares: Option<bool>,
    pub stage: Stage,
    pub field: Entity<InputState>,
    pub second: Entity<InputState>,
    pub waiting: bool,
    pub trouble: Option<String>,
    pub group: Option<String>,
    pub leaving: Option<String>,
    pub reaching: Option<Reaching>,
    pub switch_to: Option<SwitchTo>,
    pub shows_every_system: bool,
    pub is_a_device: bool,
    pub is_a_copy: bool,
    pub is_back: bool,
    pub before: Option<Box<Setup>>,
    pub installer: Option<Result<Installer, String>>,
}

pub enum Moved {
    No,
    Done,
    Connected(DeviceId),
    AskAccounts(DeviceId),
    Installed,
    AskRepositories {
        worker: Option<DeviceId>,
        on_github: bool,
    },
    Joined(DeviceId),
    Paired(Vec<DeviceId>),
}

fn new_field(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Entity<InputState> {
    let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    listen(&field, window, cx);
    field
}

pub fn listen(field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Shell>) {
    cx.subscribe_in(field, window, |shell, _, event, window, cx| match event {
        InputEvent::PressEnter { .. } => shell.setup_next(window, cx),
        InputEvent::Change => shell.setup_typed(window, cx),
        _ => {}
    })
    .detach();
}

impl Step {
    pub fn another() -> Self {
        Self::Another {
            code: Code::generate(),
            by_hand: false,
            typed: 0,
            let_in: None,
        }
    }
}

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn standing_here() -> Option<Standing> {
    (!wsl::is_here()).then(setup::standing_here).flatten()
}

impl Setup {
    pub fn again(hub: &Entity<Hub>, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let mut setup = Self::another_gateway(hub, window, cx);
        setup.step = Step::another();
        setup.start_typing("atlas", window, cx);
        setup
    }

    pub fn another_gateway(
        hub: &Entity<Hub>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let leaving = Some(hub.read(cx).gateway_name());
        Self {
            leaving,
            ..Self::unpaired(hub, window, cx)
        }
    }

    pub fn new(
        step: Step,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        Self {
            id: next_id(),
            step,
            face: None,
            picked: None,
            here: None,
            systems: Some(vec![]),
            shares: None,
            stage: Stage::Asking,
            field: new_field(placeholder, window, cx),
            second: new_field("ABC234", window, cx),
            waiting: false,
            trouble: None,
            group: None,
            leaving: None,
            reaching: None,
            switch_to: None,
            shows_every_system: false,
            is_a_device: false,
            is_a_copy: false,
            is_back: false,
            before: None,
            installer: None,
        }
    }

    pub fn start_typing(&self, like: &'static str, window: &mut Window, cx: &mut Context<Shell>) {
        self.field.update(cx, |field, cx| {
            field.set_placeholder(like, window, cx);
            field.set_value("", window, cx);
            field.focus(window, cx);
        });
    }

    pub fn first(hub: &Entity<Hub>, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let mut setup = Self::unpaired(hub, window, cx);
        if !hub.read(cx).prefs.welcomed {
            setup.step = Step::Welcome;
            setup.face = Some(cx.new(|_| Face::new()));
        }
        setup
    }

    fn unpaired(hub: &Entity<Hub>, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        look_for_systems(cx);
        let answered = hub.read(cx).prefs.diagnostics.share.unwrap_or_default();
        Self {
            face: Some(cx.new(|_| Face::beside_questions())),
            here: standing_here(),
            systems: (!wsl::is_here()).then(Vec::new),
            shares: meh_telemetry::is_built_in().then_some(answered),
            ..Self::new(Step::Choose, "https://…", window, cx)
        }
    }

    pub fn worker(&self) -> Option<DeviceId> {
        match &self.step {
            Step::Profile(adding) => adding.signing_in_on(),
            Step::Joined { worker, .. } => Some(*worker),
            _ => None,
        }
    }

    pub fn is_dialog(&self) -> bool {
        !self.is_first_run() && !matches!(self.step, Step::Project { .. })
    }

    fn leaves_when_you_click_away(&self) -> bool {
        matches!(&self.step, Step::Profile(adding) if adding.is_choosing())
    }

    pub fn is_first_run(&self) -> bool {
        self.face.is_some()
    }

    pub fn closable(&self) -> bool {
        !self.is_first_run() && !matches!(self.step, Step::Joined { .. })
    }

    pub fn profile(
        adding: Adding,
        group: Option<String>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        Self {
            group,
            ..Self::new(Step::Profile(adding), "", window, cx)
        }
    }

    pub fn connector(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self::new(Step::Connector, "https://mcp.example.com", window, cx)
    }

    pub fn skills(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self::new(Step::Skills, "getsentry/skills", window, cx)
    }

    pub fn hub_changed(&mut self, hub: &Entity<Hub>, cx: &App) -> Moved {
        let hub = hub.read(cx);
        let info = |id: &DeviceId| hub.index.workers.get(id);
        let was_let_in = self.stage.is_let_in();
        self.stage = self.stage.with(&hub.status);
        match &mut self.step {
            Step::Choose | Step::Another { .. } if self.stage.is_let_in() => match &hub.status {
                Status::Online if hub.index.state.real_projects().next().is_some() => Moved::Done,
                Status::Online => {
                    let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
                    gateway.map_or(Moved::No, Moved::Connected)
                }
                Status::TooOld => Moved::Done,
                Status::Connecting
                | Status::Offline(_)
                | Status::Refused(_)
                | Status::Suspended => Moved::No,
            },
            Step::Choose | Step::Another { .. } if was_let_in => {
                self.waiting = false;
                if let Status::Refused(why) = &hub.status {
                    self.trouble = Some(why.clone());
                }
                Moved::No
            }
            Step::Profile(adding) if adding.has_its_agent(hub) => Moved::Installed,
            Step::Computer(new) => match new.has_paired(&hub.index.state.devices) {
                Some(devices) => Moved::Paired(devices),
                None => new
                    .has_joined(&hub.index.workers, self.reaching.is_some())
                    .map_or(Moved::No, Moved::Joined),
            },
            Step::New(making) => {
                making.worker = making.worker.or(online(hub).first().copied());
                Moved::No
            }
            Step::Joined { worker, agents } => match agents.asks(info(worker)) {
                true => Moved::AskAccounts(*worker),
                false => Moved::No,
            },
            Step::Project {
                worker, on_github, ..
            } => {
                let new = match worker {
                    Some(_) => None,
                    None => online(hub).first().copied(),
                };
                *worker = worker.or(new);
                Moved::AskRepositories {
                    worker: new,
                    on_github: on_github.asks(&hub.index.github),
                }
            }
            _ => Moved::No,
        }
    }
}

pub fn online(hub: &Hub) -> Vec<DeviceId> {
    hub.index
        .workers
        .iter()
        .filter(|(_, info)| info.online)
        .map(|(id, _)| *id)
        .collect()
}

fn look_for_systems(cx: &mut Context<Shell>) {
    if !wsl::is_here() {
        return;
    }
    let systems = cx.background_spawn(async { wsl::systems() });
    cx.spawn(async move |shell, cx| {
        let systems = systems.await;
        let _ = shell.update(cx, |shell, cx| shell.found_systems(systems, cx));
    })
    .detach();
}

impl Shell {
    pub fn setup_moved(&mut self, moved: Moved, window: &mut Window, cx: &mut Context<Self>) {
        match moved {
            Moved::No => {}
            Moved::Done => {
                self.say_it_shares_anyway(cx);
                self.close_setup(window, cx);
            }
            Moved::Paired(devices) => {
                self.close_setup(window, cx);
                if let [app] = devices[..] {
                    self.hub.update(cx, |hub, cx| hub.added_here(app, cx));
                    let name = self.hub.read(cx).device_name(app);
                    self.done_unseen(format!("{name} joined"), cx);
                }
            }
            Moved::Connected(gateway) => {
                self.say_it_shares_anyway(cx);
                self.settling = Some(Settling {
                    gateway,
                    agents: Agents::default(),
                });
                let face = self.setup.take().and_then(|setup| setup.face);
                let next = self.project_step(window, cx);
                self.setup = Some(Setup { face, ..next });
                self.setup_shown(window, cx);
                self.settle(window, cx);
            }
            Moved::AskAccounts(worker) => self.find_accounts(worker, window, cx),
            Moved::Installed => self.agent_installed(window, cx),
            Moved::AskRepositories { worker, on_github } => {
                if on_github {
                    self.list_github(window, cx);
                }
                if let Some(worker) = worker {
                    self.find_repositories(worker, window, cx);
                }
            }
            Moved::Joined(worker) => {
                self.hub.update(cx, |hub, cx| hub.added_here(worker, cx));
                if let Some(setup) = &mut self.setup {
                    (setup.waiting, setup.trouble, setup.reaching) = (false, None, None);
                    setup.is_back = matches!(&setup.step, Step::Computer(new) if new.knew(worker));
                    setup.step = Step::Joined {
                        worker,
                        agents: Agents::default(),
                    };
                    let step = setup.hub_changed(&self.hub.clone(), cx);
                    self.setup_moved(step, window, cx);
                }
            }
        }
    }

    fn new_agents(&mut self, on: DeviceId) -> Option<&mut Agents> {
        if let Some(Setup {
            step: Step::Joined { worker, agents },
            ..
        }) = &mut self.setup
            && *worker == on
        {
            return Some(agents);
        }
        let settling = self.settling.as_mut();
        let settling = settling.filter(|settling| settling.gateway == on)?;
        Some(&mut settling.agents)
    }

    fn say_it_shares_anyway(&mut self, cx: &mut Context<Self>) {
        let setup = self.setup.as_ref();
        if let Some(words) = setup.and_then(|setup| self.shares_anyway(setup, cx)) {
            self.cant(words, cx);
        }
    }

    pub fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let Some(Settling { gateway, agents }) = &mut self.settling else {
            return;
        };
        let (gateway, info) = (*gateway, hub.index.workers.get(gateway));
        if agents.asks(info) {
            return self.find_accounts(gateway, window, cx);
        }
        let has_a_profile = !hub.index.state.profiles.is_empty();
        let is_settled = agents.found.as_ref().is_some_and(|found| {
            info.is_some_and(compose::has_its_agents) && (found.is_empty() || has_a_profile)
        });
        if is_settled {
            self.settling = None;
        }
    }

    fn settles_on<'a>(&self, cx: &'a App) -> Option<&'a WorkerInfo> {
        let gateway = self.settling.as_ref()?.gateway;
        self.hub.read(cx).index.workers.get(&gateway)
    }

    pub fn is_getting_agents_ready(&self, cx: &App) -> bool {
        let info = self.settles_on(cx);
        self.settling.is_some() && !info.is_some_and(place::may_have_failed)
    }

    pub fn why_no_agent_is_ready(&self, cx: &App) -> Option<String> {
        let is_first = self.hub.read(cx).index.state.profiles.is_empty();
        let info = self.settles_on(cx).filter(|_| is_first)?;
        compose::why_its_agents_arent_ready(info).map(|why| sentence(&why))
    }

    fn find_accounts(&mut self, worker: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let there = self
            .new_agents(worker)
            .and_then(|agents| agents.asked.clone());
        let asked = link.ask(GetAccounts { device: worker });
        self.ask_either(asked, window, cx, move |shell, accounts, window, cx| {
            let accounts = accounts.unwrap_or_else(|error| {
                shell.failed("Couldn't look for your accounts", &error, cx);
                vec![]
            });
            let agents = shell.new_agents(worker);
            if agents.as_ref().is_some_and(|agents| agents.asked != there) {
                return;
            }
            let known = agents.and_then(|agents| agents.found.replace(accounts.clone()));
            let known = known.unwrap_or_default();
            let is_known = |its: &SignedInAccount| {
                let mut known = known.iter();
                known.any(|it| it.harness == its.harness && it.account.is(&its.account))
            };
            let new = accounts.into_iter();
            let new = new.filter(|its| its.profiles.is_empty() && !is_known(its));
            let new: Vec<_> = new.map(added).collect();
            if !new.is_empty() {
                shell.add_accounts(new, window, cx);
            }
            shell.settle(window, cx);
        });
    }

    fn add_accounts(&mut self, new: Vec<AddProfile>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask_each(new.clone());
        self.ask_either(asked, window, cx, |shell, added, _, cx| {
            if let Err(error) = added {
                shell.settling = None;
                let again: Then = Rc::new(move |shell: &mut Self, window, cx| {
                    shell.add_accounts(new.clone(), window, cx)
                });
                let what = "Couldn't add your accounts";
                shell.failed_for_now(what, &error, Some(again), cx);
            }
        });
    }

    fn find_repositories(&mut self, worker: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask_worker(worker, for_worker::KnownRepositories {});
        self.ask_either(asked, window, cx, move |shell, repositories, _, _| {
            let Some(setup) = shell.project_page() else {
                return;
            };
            if let Step::Project {
                worker: Some(now),
                found,
                ..
            } = &mut setup.step
                && *now == worker
            {
                match repositories {
                    Ok(repositories) => *found = Some(repositories),
                    Err(error) => {
                        *found = Some(vec![]);
                        setup.trouble = Some(error);
                    }
                }
            }
        });
    }

    fn project_page(&mut self) -> Option<&mut Setup> {
        let setup = self.setup.as_mut()?;
        match setup.step {
            Step::Project { .. } => Some(setup),
            _ => setup.before.as_deref_mut(),
        }
    }

    fn list_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked = link.repositories();
        self.ask_either(asked, window, cx, |shell, listed, _, _| {
            if let Some(page) = shell.project_page()
                && let Step::Project { on_github, .. } = &mut page.step
                && matches!(on_github, OnGitHub::Asked)
            {
                *on_github = listed.map_or_else(OnGitHub::Failed, OnGitHub::Known);
            }
        });
    }

    pub fn add_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = Some(self.project_step(window, cx));
        self.setup_shown(window, cx);
    }

    fn project_step(&self, window: &mut Window, cx: &mut Context<Self>) -> Setup {
        let step = Step::Project {
            worker: None,
            found: None,
            on_github: OnGitHub::default(),
            chosen: None,
        };
        let like = "Search, or paste a GitHub URL or a folder's path";
        Setup::new(step, like, window, cx)
    }

    pub fn page_of_setup(&self) -> Option<&Setup> {
        let setup = self.setup.as_ref()?;
        let all = [Some(setup), setup.before.as_deref()];
        all.into_iter().flatten().find(|setup| !setup.is_dialog())
    }

    pub fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.as_ref().is_some_and(|setup| !setup.waiting) {
            self.setup = None;
            self.focus_main(window, cx);
            self.hub.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    pub fn use_another_gateway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = Some(Setup::another_gateway(&self.hub, window, cx));
        self.setup_shown(window, cx);
    }

    pub fn setup_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.over = None;
        self.let_go_of_page(cx);
        if let Some(setup) = &mut self.setup {
            let moved = setup.hub_changed(&self.hub.clone(), cx);
            setup.field.update(cx, |field, cx| field.focus(window, cx));
            self.setup_moved(moved, window, cx);
        }
        cx.notify();
    }

    pub fn close_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handoff) = self.handoff() {
            handoff.close(cx);
        }
        self.leave_bring(cx);
        self.setup = self
            .setup
            .take()
            .and_then(|setup| setup.before)
            .map(|it| *it);
        if self.setup.is_some() {
            return self.setup_shown(window, cx);
        }
        if self.at == At::Nothing {
            self.new_thread(window, cx);
        }
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn start_without_a_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = None;
        self.leave_settings(window, cx);
        cx.notify();
    }

    pub fn setup_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        if setup.waiting {
            return;
        }
        setup.trouble = None;
        let typed = setup.field.read(cx).value().trim().to_owned();
        match &setup.step {
            Step::Welcome => {
                self.hub.update(cx, |hub, cx| {
                    hub.remember(cx, |prefs| prefs.welcomed = true)
                });
                setup.step = Step::Choose;
                if let Some(face) = &setup.face {
                    face.update(cx, |face, cx| face.step_aside(cx));
                }
                self.use_the_gateway_here(cx);
            }
            Step::Choose | Step::Bring(_) => {}
            Step::Clones { .. } if typed.is_empty() => {}
            Step::Clones { worker, .. } => {
                let worker = *worker;
                self.save_clones(worker, typed, window, cx)
            }
            Step::Another { .. } if ssh::is_host(&typed) && !setup::is_an_address(&typed) => {
                self.reach(typed, window, cx)
            }
            Step::Another { code, by_hand, .. } => {
                let own = by_hand.then(|| code.clone());
                let beside = setup.second.read(cx).value().trim().to_owned();
                match client::read_invitation(&typed) {
                    _ if typed.is_empty() => {}
                    _ if setup::is_a_command(&typed) => {
                        setup.trouble = Some(
                            "That's the command. Run it on the other device, then paste the link it prints"
                                .into(),
                        )
                    }
                    None => {
                        setup.trouble = Some("That isn't a device or a link.".into())
                    }
                    Some((addresses, code)) => match code.or_else(|| beside.parse().ok()).or(own) {
                        Some(code) => self.pair_in(None, addresses, code, cx),
                        None if beside.is_empty() => {}
                        None => {
                            setup.trouble =
                                Some("That isn't a code. It's 6 letters and numbers.".into())
                        }
                    },
                }
            }
            Step::Project { worker, .. } => {
                let worker = *worker;
                let mut offers = self.project_offers(cx);
                if !offers.is_empty() && (!typed.is_empty() || offers.len() == 1) {
                    self.take_offer(offers.remove(0), window, cx);
                } else if offers.is_empty() && StartProject::read_name(&typed).is_ok() {
                    self.ask_about_new(worker, &typed, None, window, cx);
                }
            }
            Step::New(_) => self.new_next(window, cx),
            Step::Computer(_) => self.new_device_next(typed, window, cx),
            Step::Joined { worker, .. } => {
                let worker = *worker;
                self.leave_joined(worker, window, cx);
            }
            Step::Profile(_) => self.profile_next(window, cx),
            Step::Connector => self.connector_next(&typed, window, cx),
            Step::Skills => self.skills_next(&typed, window, cx),
            Step::GitHub(SigningIn::Failed) => self.sign_in_to_github(window, cx),
            Step::GitHub(SigningIn::Browser { .. }) if !typed.is_empty() => {
                self.back_from_github(typed, window, cx);
            }
            Step::GitHub(_) => {}
        }
        cx.notify();
    }

    fn setup_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(setup) = &mut self.setup else { return };
        if setup.waiting {
            return;
        }
        (setup.trouble, setup.switch_to) = (None, None);
        match &mut setup.step {
            Step::Project { chosen, .. } => *chosen = None,
            Step::Another { typed, .. } => {
                let now = setup.field.read(cx).value();
                let is_pasted = now.len() > *typed + 1 && now.contains("://");
                *typed = now.len();
                if is_pasted {
                    self.setup_next(window, cx);
                }
            }
            _ => {}
        }
    }

    pub fn share_from_the_start(&mut self, share: bool, cx: &mut Context<Self>) {
        let mut is_for_the_next_gateway = false;
        if let Some(setup) = &mut self.setup {
            setup.shares = Some(share);
            is_for_the_next_gateway = setup.leaving.is_some() && !setup.stage.is_let_in();
        }
        if !is_for_the_next_gateway {
            self.hub
                .update(cx, |hub, cx| hub.answer_diagnostics(share, cx));
        }
        cx.notify();
    }

    fn keep_diagnostics_answer(&mut self, cx: &mut Context<Self>) {
        if let Some(share) = self.setup.as_ref().and_then(|setup| setup.shares) {
            self.share_from_the_start(share, cx);
        }
    }

    pub fn run_agents_on(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        (setup.trouble, setup.picked) = (None, Some(pick.clone()));
        self.keep_diagnostics_answer(cx);
        self.set_up_here(pick, cx);
        cx.notify();
    }

    pub fn run_agents_elsewhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        (setup.trouble, setup.picked) = (None, None);
        setup.step = Step::another();
        setup.start_typing("atlas", window, cx);
        self.keep_diagnostics_answer(cx);
        cx.notify();
    }

    pub fn back_to_choose(&mut self, cx: &mut Context<Self>) {
        if let Some(setup) = self.setup.as_mut().filter(|it| !it.stage.is_let_in()) {
            (setup.id, setup.waiting) = (next_id(), false);
            (setup.trouble, setup.step, setup.picked) = (None, Step::Choose, None);
            setup.here = standing_here();
        }
        cx.notify();
    }

    fn found_systems(&mut self, systems: Vec<wsl::System>, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            setup.systems = Some(systems);
        }
        self.use_the_gateway_here(cx);
        cx.notify();
    }

    pub fn set_up_here(&mut self, what: Pick, cx: &mut Context<Self>) {
        let leaves = self
            .setup
            .as_ref()
            .is_some_and(|setup| setup.leaving.is_some() || setup.belongs_to(&what).is_some());
        let system = match what {
            Pick::Here => None,
            Pick::Wsl(system) => Some(system),
        };
        let code = Code::generate();
        let id = self.setup.as_ref().map(|setup| setup.id);
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let within = system.clone();
        let started = cx.background_spawn(async move {
            match within {
                Some(system) => wsl::set_up(&system, &code, leaves),
                None => setup::set_up_here(&code, leaves).map(|link| (link, code)),
            }
        });
        cx.spawn(async move |shell, cx| {
            let started = started.await;
            let _ = shell.update(cx, |shell, cx| match started {
                _ if shell.setup.as_ref().map(|setup| setup.id) != id => {}
                Ok((link, code)) => {
                    let read = client::read_invitation(&link);
                    let addresses = read.map_or(vec![], |(addresses, _)| addresses);
                    shell.pair_in(system, addresses, code, cx)
                }
                Err(error) => {
                    let words = match error.reason() {
                        Some(Reason::HasAnotherGateway {
                            gateway,
                            answers: true,
                        }) => format!("It still belongs to {gateway}. Remove it there first."),
                        _ => error.to_string(),
                    };
                    shell.setup_failed(words, cx);
                    look_for_systems(cx);
                }
            });
        })
        .detach();
    }

    pub fn setup_failed(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            (setup.waiting, setup.trouble) = (false, Some(error));
        }
        cx.notify();
    }

    pub fn pair_in(
        &mut self,
        system: Option<String>,
        addresses: Vec<String>,
        code: Code,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = addresses.last().filter(|address| !address.is_empty()) else {
            return self.setup_failed("That isn't a device or a link.".into(), cx);
        };
        let (device, key) = (DeviceId::made_at(now_ms()), DeviceKey::generate());
        let new_key = key.clone();
        let is_leaving = self.is_connected(cx);
        let id = self.setup.as_ref().map(|setup| setup.id);
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let runtime = self.hub.read(cx).runtime();
        let port = setup::port_of(last);
        let local = system.as_ref().map(|_| format!("127.0.0.1:{port}"));
        let its_key = key.clone();
        let pairing = async move {
            let pair = |address: String| {
                let (code, key) = (&code, &key);
                async move { setup::pair(&address, code, device, key, setup::own_name()).await }
            };
            if let Some(local) = local
                && let Ok(paired) = pair(local).await
            {
                return Ok(paired);
            }
            let (mut unreachable, mut refused) = (vec![], None);
            for address in addresses {
                match pair(address).await {
                    Ok(paired) => return Ok(paired),
                    Err(ClientError::Unreachable { address }) => unreachable.push(address),
                    Err(error) => {
                        refused.get_or_insert(error.to_string());
                    }
                }
            }
            if let Some(refused) = refused {
                return Err(refused);
            }
            let tried = unreachable.join(" or ");
            Err(format!(
                "Can't reach {tried} from here. Put both devices on the same network, or on a VPN like Tailscale. If it has another address, put that in the link. A firewall there has to let port {port} in."
            ))
        };
        let pairing = runtime.spawn(async move {
            let paired = pairing.await?;
            if !is_leaving {
                return Ok((paired, None));
            }
            let index = async { Client::new(paired.clone(), its_key)?.ask(GetIndex {}).await };
            let index: Index = index
                .await
                .map_err(|error: ClientError| error.to_string())?;
            Ok((paired, Some(index)))
        });
        cx.spawn(async move |shell, cx| {
            let paired = pairing.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = shell.update(cx, |shell, cx| match paired {
                Ok((paired, _))
                    if shell.setup.as_ref().map(|setup| setup.id) != id
                        || shell
                            .setup
                            .as_ref()
                            .is_some_and(|setup| setup.stage.is_let_in()) =>
                {
                    shell.forget_there(paired, new_key, cx);
                }
                Err(_) if shell.setup.as_ref().map(|setup| setup.id) != id => {}
                Ok((paired, index)) => {
                    let wsl = system.map(|system| wsl::InWsl {
                        gateway: paired.gateway,
                        system,
                        port,
                    });
                    match index {
                        Some(index) => shell.ask_what_to_bring(paired, new_key, wsl, &index, cx),
                        None => shell.switch_to(paired, new_key, wsl, cx),
                    }
                }
                Err(error) => shell.setup_failed(error, cx),
            });
        })
        .detach();
    }

    pub fn switch_to(
        &mut self,
        paired: Paired,
        key: DeviceKey,
        wsl: Option<wsl::InWsl>,
        cx: &mut Context<Self>,
    ) {
        let switched = self
            .hub
            .update(cx, |hub, cx| hub.switch(paired, key, wsl, cx));
        if let Err(error) = switched {
            let error = format!("Couldn't save this app's key: {error}");
            return self.setup_failed(error, cx);
        }
        self.leave_everything(cx);
        if let Some(setup) = &mut self.setup {
            setup.stage = Stage::LetIn;
        }
        self.keep_diagnostics_answer(cx);
        self.hub.update(cx, |_, cx| cx.notify());
    }

    pub fn project_offers(&self, cx: &App) -> Vec<Offer> {
        let Some(Setup {
            step: Step::Project {
                found, on_github, ..
            },
            field,
            ..
        }) = self.page_of_setup()
        else {
            return vec![];
        };
        let state = &self.hub.read(cx).index.state;
        let found = found.as_deref().unwrap_or_default();
        setup::offers(found, on_github.all(), state, &field.read(cx).value())
    }

    pub fn take_offer(&mut self, offer: Offer, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        let Step::Project { worker, chosen, .. } = &mut setup.step else {
            return;
        };
        *chosen = Some(offer.clone());
        let worker = *worker;
        setup.trouble = None;
        let from = match (offer, worker) {
            (Offer::Clone { remote, .. }, _) => AddProjectFrom::Remote { remote },
            (Offer::GitHub(GitHubRepository { remote, .. }), _) => {
                AddProjectFrom::Remote { remote }
            }
            (Offer::Folder { path, .. }, Some(device)) => AddProjectFrom::Folder { device, path },
            (Offer::Found(FoundRepository { path, .. }), Some(device)) => {
                AddProjectFrom::Folder { device, path }
            }
            (Offer::Folder { .. } | Offer::Found(_), None) => {
                setup.trouble = Some("No device is online.".into());
                return cx.notify();
            }
        };
        self.finish_project(from, window, cx);
    }

    pub fn look_for_projects_on(
        &mut self,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(setup) = &mut self.setup
            && let Step::Project {
                worker: on,
                found,
                chosen,
                ..
            } = &mut setup.step
        {
            (*on, *found, *chosen) = (Some(worker), None, None);
            setup.trouble = None;
            setup.field.update(cx, |field, cx| field.focus(window, cx));
        }
        self.find_repositories(worker, window, cx);
        cx.notify();
    }

    fn finish_project(
        &mut self,
        from: AddProjectFrom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let folder = match &from {
            AddProjectFrom::Folder { device, path } => Some((*device, path.clone())),
            _ => None,
        };
        let project = ProjectId::made_at(now_ms());
        let asked = link.ask_again(AddProject { project, from });
        let asked = async move {
            match (asked.await, folder) {
                (
                    Err(ClientError::Refused {
                        code: ErrorCode::NotARepository,
                        message,
                    }),
                    Some((worker, path)),
                ) => Ok(Err((worker, path, message))),
                (added, _) => added.map(Ok),
            }
        };
        self.ask_either(asked, window, cx, |shell, added, window, cx| match added {
            Ok(Ok(AddedProject { project, .. })) => {
                shell.setup = None;
                shell.go(At::New(Some(project)), window, cx);
            }
            Ok(Err((worker, path, why))) => shell.look_for_new(worker, path, why, window, cx),
            Err(error) => {
                shell.setup_failed(error, cx);
                if let Some(setup) = &shell.setup {
                    setup.field.update(cx, |field, cx| field.focus(window, cx));
                }
            }
        });
    }

    pub fn render_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let Some(setup) = self.page_of_setup() else {
            return div().into_any_element();
        };
        let says_it_itself = matches!(setup.step, Step::Project { .. });
        let trouble = setup.trouble.clone().filter(|_| !says_it_itself);
        if let Some(face) = setup.face.clone() {
            return self.render_first_run(&face, window, cx);
        }
        let content = match &setup.step {
            Step::Project { .. } => {
                let mut content = self.render_which_project("Add a project", cx);
                content.push(self.foot(None, vec![], cx));
                content
            }
            _ => vec![],
        };
        div()
            .id("setup")
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(look.ink)
            .overflow_y_scrollbar()
            .id("setup")
            .flex()
            .flex_col()
            .items_center()
            .px(px(24.))
            .pb(px(44.))
            .child(
                div()
                    .flex_grow(1.)
                    .flex_shrink_0()
                    .min_h(px(44.))
                    .max_h((window.viewport_size().height * 0.2).max(px(44.))),
            )
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .max_w(px(620.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .children(content)
                    .children(trouble.map(|trouble| trouble_line(&trouble, cx))),
            )
            .into_any_element()
    }

    pub fn render_setup_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let setup = self.setup.as_ref().filter(|setup| setup.is_dialog())?;
        let is_too_soon = matches!(&setup.step, Step::Profile(it) if it.is_getting_a_page());
        let trouble = setup.trouble.as_ref().filter(|_| !is_too_soon);
        let trouble = trouble.map(|trouble| trouble_line(trouble, cx));
        let leaves = setup.leaves_when_you_click_away();
        let (title, mut content) = match &setup.step {
            Step::Connector => self.render_add_connector(setup, cx),
            Step::Skills => self.render_add_skills(setup, cx),
            Step::Computer(_) => self.render_add_device(cx),
            Step::Joined { worker, agents } => self.render_joined(*worker, agents, cx),
            Step::GitHub(signing_in) => self.render_github(signing_in, cx),
            Step::Bring(_) => self.render_bring(cx),
            Step::Clones { worker, folders } => self.render_clones(*worker, folders.as_ref(), cx),
            Step::New(making) => self.render_new_project(making, cx),
            _ => self.render_add_profile(cx),
        };
        let foot = content.pop();
        let size = window.viewport_size();
        let top = (size.height * 0.14).min(px(120.));
        let dialog = ui::popup(cx)
            .id("setup-dialog")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(px(520.).min(size.width - px(40.)))
            .max_h(size.height - top - px(24.))
            .overflow_y_scroll()
            .p(px(20.))
            .gap(px(18.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(content)
            .children(trouble)
            .children(foot)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let dialog = ui::float(dialog, "setup-dialog", &self.holes, cx);
        let shade = div()
            .id("shade")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(if look(cx).dark {
                0x0a0a_0c99
            } else {
                0x1b1c_1e40
            }))
            .flex()
            .justify_center()
            .items_start()
            .pt(top)
            .children(titlebar::drag_strip(window).map(Div::occlude))
            .when(leaves, |shade| {
                let leave = cx.listener(|shell, _: &MouseDownEvent, window, cx| {
                    shell.close_setup(window, cx)
                });
                shade.on_mouse_down(MouseButton::Left, leave)
            })
            .child(dialog);
        Some(deferred(shade).with_priority(5).into_any_element())
    }

    pub fn foot(
        &self,
        words: Option<AnyElement>,
        buttons: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let closable = self.setup.as_ref().is_some_and(Setup::closable);
        let cancel = closable.then(|| {
            ui::button("close-setup", "Cancel", Weight::Quiet, cx)
                .h(px(28.))
                .px(px(10.))
                .text_color(look(cx).quiet)
                .on_click(cx.listener(|shell, _, window, cx| shell.close_setup(window, cx)))
        });
        let is_dialog = self.setup.as_ref().is_some_and(Setup::is_dialog);
        let back = self.back_to_accounts(cx);
        let cancel = cancel.filter(|_| back.is_none());
        div()
            .when(!is_dialog, |foot| foot.pt(px(10.)))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().pr(px(12.)).children(words))
            .children(cancel)
            .children(back)
            .children(buttons)
            .into_any_element()
    }

    pub fn next_button(
        &self,
        label: impl Into<SharedString>,
        ready: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let setup = self.setup.as_ref();
        let waiting = setup.is_some_and(|setup| setup.waiting);
        let is_its_own = setup.is_some_and(|setup| setup.picked.is_none());
        ui::button("next", label, Weight::Main, cx)
            .when(waiting || !ready, |button| button.opacity(0.5))
            .children(names::off(waiting || !ready))
            .children(working(waiting && is_its_own, Weight::Main, cx))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if ready {
                    shell.setup_next(window, cx);
                }
            }))
            .into_any_element()
    }

    pub fn agent_lines(
        &self,
        worker: DeviceId,
        info: &WorkerInfo,
        agents: &Agents,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let problems = info.all_problems();
        let mut lines: Vec<_> = problems.map(|problem| failed(problem, cx)).collect();
        let is_looking = info.agents.installing.is_none() && info.agents.installed.is_empty();
        if is_looking {
            if lines.is_empty() {
                lines.push(busy("Looking for the agents you use", cx));
            }
            return lines;
        }
        let used = Harness::ALL
            .into_iter()
            .filter(|harness| place::presence(info, *harness) != Presence::Absent);
        let used: Vec<_> = used.collect();
        if used.is_empty() {
            let sign_in = ui::button("sign-in-here", "Sign in", Weight::Plain, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.add_profile_on(worker, window, cx)),
            );
            let nobody = Row::new("No agent is signed in here").control(sign_in);
            lines.push(rows::group([nobody.render(cx)]));
            return lines;
        }
        let rows = used.into_iter().filter_map(|harness| {
            let detail = self.agent_detail(worker, harness, info, agents, cx)?;
            let mark = ui::agent(harness, &look(cx));
            Some(
                Row::new(harness.name())
                    .lead(mark)
                    .detail(detail)
                    .render(cx),
            )
        });
        let rows: Vec<_> = rows.collect();
        if !rows.is_empty() {
            lines.push(rows::group(rows));
        }
        lines
    }

    fn agent_detail(
        &self,
        worker: DeviceId,
        harness: Harness,
        info: &WorkerInfo,
        agents: &Agents,
        cx: &App,
    ) -> Option<String> {
        match place::presence(info, harness) {
            Presence::Here => {}
            Presence::Coming | Presence::Unknown => return Some("Installing".into()),
            Presence::ComingOrFailed | Presence::Failed | Presence::Absent => return None,
        }
        let Some(found) = &agents.found else {
            return Some("Looking for who's signed in".into());
        };
        let mine = found.iter().filter(|account| account.harness == harness);
        let mine: Vec<_> = mine
            .map(|found| words::signed_in(harness, &found.account))
            .collect();
        if !mine.is_empty() {
            return Some(mine.join(". "));
        }
        let index = &self.hub.read(cx).index;
        let lent = index.state.profiles.iter().find(|(id, profile)| {
            profile.harness == harness
                && profile.account.is_shared()
                && compose::is_signed_in(index, worker, **id)
        });
        Some(match lent {
            Some((_, profile)) => format!("Uses {}, through your gateway", profile.name),
            None => "Not signed in".into(),
        })
    }

    pub fn command_box(&self, command: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(look.deep)
            .child(command_words(&command).flex_1())
            .child(self.copies(command, cx))
            .into_any_element()
    }

    pub fn long_command_box(
        &self,
        command: String,
        about: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let words = command_words(&command)
            .p(px(12.))
            .rounded(px(8.))
            .bg(look(cx).deep);
        let under = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(ui::quiet(about, cx).min_w_0())
            .child(self.copies(command, cx).flex_none());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(words)
            .child(under)
            .into_any_element()
    }

    fn copies(&self, command: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = format!("copy {command}");
        self.copy_button(id.clone(), "Copy", cx)
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.copy(id.clone(), command.clone(), cx);
            }))
    }
}

fn command_words(command: &str) -> Div {
    let pipes_stay_whole = command.replace("| ", "|\u{a0}");
    let words = pipes_stay_whole.split(' ');
    div()
        .flex()
        .flex_wrap()
        .min_w_0()
        .gap_x(px(7.5))
        .line_height(relative(1.5))
        .children(words.map(|word| mono(word.to_owned()).max_w_full()))
}

pub fn terminal_box(terminal: Entity<Terminal>) -> AnyElement {
    div()
        .w_full()
        .h(px(320.))
        .rounded(px(8.))
        .overflow_hidden()
        .child(terminal)
        .into_any_element()
}
