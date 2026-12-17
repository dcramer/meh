use crate::{
    bring::Bring,
    face::Face,
    handoff::{Handoff, Site},
    hub::{Hub, Status},
    look::look,
    motion,
    names::{self, Named as _},
    profile::Adding,
    reach::{Reaching, SwitchTo},
    rows::{Row, group},
    shell::{At, Shell, sentence},
    terminal::Terminal,
    ui::{self, Ring as _, Weight, mono},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    *,
};
use meh_client::{
    compose::{self, Presence},
    setup::{self, Offer},
    ssh, words, wsl,
};
use meh_link::{
    api::{
        CloneFolders, DEFAULT_PORT, FoundAccount, FoundRepository, Index, NewCode, WorkerCommand,
        WorkerInfo,
    },
    client::{self, Client, ClientError, Paired},
    keys::DeviceKey,
    pairing::{Code, DeviceKind},
    shared::{Op, Profile, Where},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::Harness,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Here,
    Wsl(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Name,
    Command,
    App,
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
    },
    Project {
        worker: Option<DeviceId>,
        found: Option<Vec<FoundRepository>>,
        chosen: Option<Offer>,
    },
    Computer {
        code: Option<NewCode>,
        known: BTreeSet<DeviceId>,
        ssh: Option<String>,
        way: Way,
        is_stuck: bool,
    },
    Joined {
        worker: DeviceId,
        agents: Agents,
    },
    Profile(Adding),
    Connector,
    GitHub {
        worker: DeviceId,
        handoff: Option<Handoff>,
    },
}

#[derive(Default)]
pub struct Agents {
    found: Option<Vec<FoundAccount>>,
    asked: Option<Vec<String>>,
    made: Vec<(ProfileId, Harness)>,
}

impl Agents {
    fn asks(&mut self, info: Option<&WorkerInfo>) -> bool {
        let Some(info) = info.filter(|info| info.online) else {
            return false;
        };
        let some = !info.agents.is_empty() || compose::has_its_agents(info);
        if !some || self.asked.as_ref() == Some(&info.agents) {
            return false;
        }
        self.asked = Some(info.agents.clone());
        true
    }
}

pub struct Settling {
    gateway: DeviceId,
    agents: Agents,
}

pub struct Setup {
    pub step: Step,
    pub face: Option<Entity<Face>>,
    pub picked: Option<Pick>,
    pub systems: Option<Vec<wsl::System>>,
    pub shares: Option<bool>,
    is_paired: bool,
    pub field: Entity<InputState>,
    pub second: Entity<InputState>,
    pub waiting: bool,
    pub trouble: Option<String>,
    pub group: Option<String>,
    pub leaving: Option<String>,
    pub reaching: Option<Reaching>,
    pub switch_to: Option<SwitchTo>,
    pub cant_reach: Option<String>,
}

pub enum Moved {
    No,
    Done,
    Connected(DeviceId),
    AskAccounts(DeviceId),
    Installed,
    AskRepositories(DeviceId),
    Joined(DeviceId),
    AppJoined(String),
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
        }
    }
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
            step,
            face: None,
            picked: None,
            systems: Some(vec![]),
            shares: None,
            is_paired: false,
            field: new_field(placeholder, window, cx),
            second: new_field("ABC234", window, cx),
            waiting: false,
            trouble: None,
            group: None,
            leaving: None,
            reaching: None,
            switch_to: None,
            cant_reach: None,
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
        if cfg!(windows) {
            let systems = cx.background_spawn(async { wsl::systems() });
            cx.spawn(async move |shell, cx| {
                let systems = systems.await;
                let _ = shell.update(cx, |shell, cx| shell.found_systems(systems, cx));
            })
            .detach();
        }
        let answered = hub.read(cx).prefs.diagnostics.share.unwrap_or_default();
        Self {
            face: Some(cx.new(|_| Face::beside_questions())),
            systems: (!cfg!(windows)).then(Vec::new),
            shares: meh_telemetry::is_built_in().then_some(answered),
            ..Self::new(Step::Choose, "https://…", window, cx)
        }
    }

    pub fn worker(&self) -> Option<DeviceId> {
        match &self.step {
            Step::Profile(adding) => adding.signing_in_on(),
            Step::GitHub { worker, .. } | Step::Joined { worker, .. } => Some(*worker),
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
        Self::new(Step::Connector, "https://mcp.notion.com/mcp", window, cx)
    }

    pub fn hub_changed(&mut self, hub: &Entity<Hub>, cx: &App) -> Moved {
        let hub = hub.read(cx);
        let info = |id: &DeviceId| hub.index.workers.get(id);
        match &mut self.step {
            Step::Choose | Step::Another { .. } if self.is_paired => match &hub.status {
                Status::Online if !hub.index.state.projects.is_empty() => Moved::Done,
                Status::Online => {
                    let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
                    gateway.map_or(Moved::No, Moved::Connected)
                }
                Status::Offline(_) => {
                    let name = hub.gateway_name();
                    self.trouble = Some(format!("Can't reach {name}. Trying again."));
                    Moved::No
                }
                Status::Refused(why) => {
                    (self.is_paired, self.waiting) = (false, false);
                    self.trouble = Some(why.clone());
                    Moved::No
                }
                Status::Connecting | Status::TooOld => Moved::No,
            },
            Step::Profile(adding) if adding.has_its_agent(hub) => Moved::Installed,
            Step::Computer { known, .. } => {
                let new = hub
                    .index
                    .workers
                    .iter()
                    .find(|(id, info)| info.online && !known.contains(id));
                if let Some((id, _)) = new {
                    return Moved::Joined(*id);
                }
                let mut devices = hub.index.state.devices.iter();
                let app = devices
                    .find(|(id, device)| device.kind == DeviceKind::App && !known.contains(id));
                app.map_or(Moved::No, |(_, app)| Moved::AppJoined(app.name.clone()))
            }
            Step::Joined { worker, agents } => match agents.asks(info(worker)) {
                true => Moved::AskAccounts(*worker),
                false => Moved::No,
            },
            Step::Project {
                worker: worker @ None,
                ..
            } => {
                *worker = online(hub).first().copied();
                worker.map_or(Moved::No, Moved::AskRepositories)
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

impl Shell {
    pub fn setup_moved(&mut self, moved: Moved, window: &mut Window, cx: &mut Context<Self>) {
        match moved {
            Moved::No => {}
            Moved::Done => {
                self.say_it_shares_anyway(cx);
                self.close_setup(window, cx);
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
            Moved::AskRepositories(worker) => self.find_repositories(worker, window, cx),
            Moved::AppJoined(name) => {
                self.close_setup(window, cx);
                self.toast(format!("The app on {name} joined"), None, cx);
            }
            Moved::Joined(worker) => {
                let group = self.setup.as_mut().and_then(|setup| setup.group.take());
                if group.is_some() {
                    self.change(Op::DeviceGroup { id: worker, group }, cx);
                }
                if let Some(setup) = &mut self.setup {
                    (setup.waiting, setup.trouble) = (false, None);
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
            self.toast(words, None, cx);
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

    fn settling_problem(&self, cx: &App) -> Option<String> {
        let gateway = self.settling.as_ref()?.gateway;
        let info = self.hub.read(cx).index.workers.get(&gateway)?;
        compose::agent_problem(info).map(|problem| sentence(problem))
    }

    pub fn is_getting_agents_ready(&self, cx: &App) -> bool {
        self.settling.is_some() && self.settling_problem(cx).is_none()
    }

    pub fn why_no_agent_is_ready(&self, cx: &App) -> Option<String> {
        let is_first = self.hub.read(cx).index.state.profiles.is_empty();
        self.settling_problem(cx).filter(|_| is_first)
    }

    fn use_agent(&mut self, worker: DeviceId, harness: Harness, on: bool, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask_worker::<()>(worker, WorkerCommand::UseAgent { harness, on });
        self.hub.update(cx, |hub, cx| hub.report(asked, cx));
        if !on && let Some(agents) = self.new_agents(worker) {
            let made = std::mem::take(&mut agents.made);
            let (gone, kept): (Vec<_>, _) = made.into_iter().partition(|(_, of)| *of == harness);
            agents.made = kept;
            if let Some(found) = &mut agents.found {
                found.retain(|account| account.harness != harness);
            }
            agents.asked = Some(vec![]);
            let gone: Vec<_> = gone
                .into_iter()
                .map(|(id, _)| Op::ProfileGone { id })
                .collect();
            if !gone.is_empty() {
                self.hub.update(cx, |hub, cx| hub.change(gone, cx));
            }
        }
        cx.notify();
    }

    fn find_accounts(&mut self, worker: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let there = self
            .new_agents(worker)
            .and_then(|agents| agents.asked.clone());
        self.ask_who_on_github(&link, worker, window, cx);
        let asked = link.ask_worker::<Vec<FoundAccount>>(worker, WorkerCommand::FindAccounts);
        self.ask_either(asked, window, cx, move |shell, accounts, window, cx| {
            let accounts = accounts.unwrap_or_else(|error| {
                shell.toast(sentence(&error), None, cx);
                vec![]
            });
            let agents = shell.new_agents(worker);
            if agents.as_ref().is_some_and(|agents| agents.asked != there) {
                return;
            }
            let known = agents.and_then(|agents| agents.found.replace(accounts.clone()));
            let known = known.unwrap_or_default();
            let new: Vec<_> = accounts
                .into_iter()
                .filter(|account| !known.contains(account))
                .collect();
            let state = &shell.hub.read(cx).index.state;
            let ops = setup::profiles_for(&new, state);
            if let Some(agents) = shell.new_agents(worker) {
                agents.made.extend(ops.iter().filter_map(|op| match op {
                    Op::Profile { id, harness, .. } => Some((*id, *harness)),
                    _ => None,
                }));
            }
            if !ops.is_empty() {
                shell.hub.update(cx, |hub, cx| hub.change(ops, cx));
            }
            shell.settle(window, cx);
        });
    }

    fn find_repositories(&mut self, worker: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked =
            link.ask_worker::<Vec<FoundRepository>>(worker, WorkerCommand::FindRepositories);
        self.ask_either(asked, window, cx, move |shell, repositories, _, _| {
            let Some(setup) = &mut shell.setup else {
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

    pub fn add_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = Some(self.project_step(window, cx));
        self.setup_shown(window, cx);
    }

    fn project_step(&self, window: &mut Window, cx: &mut Context<Self>) -> Setup {
        let step = Step::Project {
            worker: None,
            found: None,
            chosen: None,
        };
        let like = "Search, or paste a GitHub URL or a folder's path";
        Setup::new(step, like, window, cx)
    }

    pub fn add_computer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let known = index.workers.keys().chain(index.state.devices.keys());
        let known = known.copied().collect();
        let step = Step::Computer {
            code: None,
            known,
            ssh: None,
            way: Way::Name,
            is_stuck: false,
        };
        self.setup = Some(Setup::new(step, "atlas", window, cx));
        self.setup_shown(window, cx);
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

    pub fn fresh_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        self.ask_either(link.new_code(), window, cx, |shell, new, _, _| {
            let Some(setup) = &mut shell.setup else {
                return;
            };
            if let Step::Computer { code, .. } = &mut setup.step {
                match new {
                    Ok(new) => *code = Some(new),
                    Err(error) => setup.trouble = Some(error),
                }
            }
        });
    }

    pub fn close_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handoff) = self.handoff() {
            handoff.close(cx);
        }
        self.leave_bring(cx);
        self.setup = None;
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
        (setup.trouble, setup.cant_reach) = (None, None);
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
            Step::Project { .. } => {
                let mut offers = self.project_offers(cx);
                if !offers.is_empty() && (!typed.is_empty() || offers.len() == 1) {
                    self.take_offer(offers.remove(0), window, cx);
                }
            }
            Step::Computer { .. } if typed.is_empty() => {}
            Step::Computer {
                way: Way::Command, ..
            } => self.accept_code(typed, window, cx),
            Step::Computer { .. } => self.add_typed(typed, window, cx),
            Step::Joined { worker, .. } => {
                let worker = *worker;
                self.close_setup(window, cx);
                if self.at.page().is_some() {
                    return self.go(At::Device(worker), window, cx);
                }
                if matches!(self.at, At::New(_)) {
                    self.composer.start.on = Some(Where::Computer { id: worker });
                    self.ask_for_models(window, cx);
                }
                let name = self.hub.read(cx).device_name(worker);
                self.toast(format!("{name} added"), None, cx);
            }
            Step::Profile(_) => self.profile_next(window, cx),
            Step::Connector => self.connector_next(&typed, window, cx),
            Step::GitHub { worker, handoff } => {
                if handoff.is_none() && setup.trouble.is_some() {
                    let worker = *worker;
                    self.sign_in_to_github(worker, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn setup_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(setup) = &mut self.setup else { return };
        if setup.waiting {
            return;
        }
        (setup.trouble, setup.cant_reach, setup.switch_to) = (None, None, None);
        match &mut setup.step {
            Step::Project { chosen, .. } => *chosen = None,
            Step::Another { typed, .. } => {
                let now = setup.field.read(cx).value();
                let is_pasted = now.len() > *typed + 1 && now.contains("https://");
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
            is_for_the_next_gateway = setup.leaving.is_some() && !setup.is_paired;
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
        match pick {
            Pick::Here => self.set_up_here(None, cx),
            Pick::Wsl(system) => self.set_up_here(Some(system), cx),
        }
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
        if let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) {
            (setup.trouble, setup.step) = (None, Step::Choose);
        }
        cx.notify();
    }

    fn found_systems(&mut self, systems: Vec<wsl::System>, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            setup.systems = Some(systems);
        }
        cx.notify();
    }

    fn set_up_here(&mut self, system: Option<String>, cx: &mut Context<Self>) {
        let code = Code::generate();
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let leaves = self.setup.as_ref().is_some_and(|it| it.leaving.is_some());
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
                Ok((link, code)) => {
                    let read = client::read_invitation(&link);
                    let addresses = read.map_or(vec![], |(addresses, _)| addresses);
                    shell.pair_in(system, addresses, code, cx)
                }
                Err(error) => shell.setup_failed(error.to_string(), cx),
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
        let (device, key) = (
            DeviceId::made_at(meh_client::now_ms()),
            DeviceKey::generate(),
        );
        let new_key = key.clone();
        let is_leaving = self.is_connected(cx);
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
            let index = async { Client::new(paired.clone(), its_key)?.get("/v1/index").await };
            let index: Index = index
                .await
                .map_err(|error: ClientError| error.to_string())?;
            Ok((paired, Some(index)))
        });
        cx.spawn(async move |shell, cx| {
            let paired = pairing.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = shell.update(cx, |shell, cx| match paired {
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
            setup.is_paired = true;
        }
        self.keep_diagnostics_answer(cx);
        self.hub.update(cx, |_, cx| cx.notify());
    }

    fn accept_code(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        self.ask_either(
            link.accept_code(typed),
            window,
            cx,
            |shell, accepted, window, cx| match accepted {
                Ok(()) => {
                    if let Some(setup) = &mut shell.setup {
                        setup.waiting = false;
                        setup
                            .field
                            .update(cx, |field, cx| field.set_value("", window, cx));
                    }
                    shell.toast("Code accepted. It joins in a moment.", None, cx);
                }
                Err(error) => shell.setup_failed(error, cx),
            },
        );
    }

    fn connect_through_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_for(
            "Which device? As you'd type it after ssh.",
            "",
            "Connect",
            |shell, host, _, cx| {
                if !ssh::is_host(&host) {
                    return shell.toast("That isn't a host ssh can use.", None, cx);
                }
                shell.carry_through(&host, cx);
                if let Some(Setup {
                    step: Step::Computer { ssh, .. },
                    ..
                }) = &mut shell.setup
                {
                    *ssh = Some(host);
                }
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub fn project_offers(&self, cx: &App) -> Vec<Offer> {
        let Some(Setup {
            step: Step::Project { found, .. },
            field,
            ..
        }) = &self.setup
        else {
            return vec![];
        };
        let state = &self.hub.read(cx).index.state;
        let found = found.as_deref().unwrap_or_default();
        setup::offers(found, state, &field.read(cx).value())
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
        let state = &self.hub.read(cx).index.state;
        let (name, remote, path) = match offer {
            Offer::Clone { name, remote } => (name, Some(remote), None),
            Offer::Folder { name, path } => (name, None, Some(path)),
            Offer::Found(repository) => (repository.name, repository.remote, Some(repository.path)),
        };
        let (project, ops) = setup::project_for(&name, remote.as_deref(), state);
        let checkout = match (path, worker) {
            (None, _) => None,
            (Some(path), Some(worker)) => Some((worker, WorkerCommand::Checkout { project, path })),
            (Some(_), None) => return,
        };
        self.finish_project(project, ops, checkout, window, cx);
    }

    pub fn look_for_projects_on(
        &mut self,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(setup) = &mut self.setup {
            setup.step = Step::Project {
                worker: Some(worker),
                found: None,
                chosen: None,
            };
            setup.field.update(cx, |field, cx| field.focus(window, cx));
        }
        self.find_repositories(worker, window, cx);
        cx.notify();
    }

    fn finish_project(
        &mut self,
        project: ProjectId,
        ops: Vec<meh_link::shared::Op>,
        checkout: Option<(DeviceId, WorkerCommand)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let done = {
            let link = link.clone();
            async move {
                if let Some((worker, command)) = checkout {
                    link.ask_worker::<serde_json::Value>(worker, command)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                if ops.is_empty() {
                    Ok(())
                } else {
                    link.change(ops).await.map_err(|e| e.to_string())
                }
            }
        };
        cx.spawn_in(window, async move |shell, cx| {
            let done: Result<(), String> = done.await;
            let _ = shell.update_in(cx, |shell, window, cx| match done {
                Ok(()) => {
                    shell.setup = None;
                    shell.go(At::New(project), window, cx);
                }
                Err(error) => {
                    shell.setup_failed(error, cx);
                    if let Some(setup) = &shell.setup {
                        setup.field.update(cx, |field, cx| field.focus(window, cx));
                    }
                }
            });
        })
        .detach();
    }

    pub fn sign_in_to_github(
        &mut self,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.setup = Some(Setup::new(
            Step::GitHub {
                worker,
                handoff: None,
            },
            "",
            window,
            cx,
        ));
        self.hand_off(
            Site::GitHub,
            worker,
            window,
            cx,
            |shell, handoff, cx| match (handoff, &mut shell.setup) {
                (
                    Ok(now),
                    Some(Setup {
                        step: Step::GitHub { handoff, .. },
                        ..
                    }),
                ) => *handoff = Some(now),
                (Ok(now), _) => now.close(cx),
                (Err(error), _) => shell.setup_failed(error, cx),
            },
            move |shell, complaint, window, cx| {
                let is_early = shell.handoff().is_some_and(|handoff| !handoff.has_page());
                let early =
                    is_early.then(|| "gh stopped before it gave a page to sign in on".to_owned());
                match complaint.or(early) {
                    Some(complaint) => {
                        if let Some(Setup {
                            step: Step::GitHub { handoff, .. },
                            ..
                        }) = &mut shell.setup
                        {
                            *handoff = None;
                        }
                        shell.setup_failed(complaint, cx);
                    }
                    None => {
                        shell.close_setup(window, cx);
                        if let Some(link) = shell.link(cx) {
                            shell.ask_who_on_github(&link, worker, window, cx);
                        }
                    }
                }
            },
        );
    }

    pub fn render_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let Some(setup) = &self.setup else {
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
            Step::Computer { .. } => self.render_add_computer(cx),
            Step::Joined { worker, agents } => self.render_joined(*worker, agents, cx),
            Step::GitHub { worker, handoff } => self.render_github(*worker, handoff.as_ref(), cx),
            Step::Bring(_) => self.render_bring(cx),
            Step::Clones { worker, folders } => self.render_clones(*worker, folders.as_ref(), cx),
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
        let waiting = self.setup.as_ref().is_some_and(|setup| setup.waiting);
        ui::button("next", label, Weight::Main, cx)
            .when(waiting || !ready, |button| button.opacity(0.5))
            .children(names::off(waiting || !ready))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if ready {
                    shell.setup_next(window, cx);
                }
            }))
            .into_any_element()
    }

    fn agent_lines(
        &self,
        worker: DeviceId,
        info: &WorkerInfo,
        agents: &Agents,
        joined: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut lines: Vec<_> = info
            .problems
            .iter()
            .map(|problem| failed(problem.clone(), cx))
            .collect();
        let github = self.fields.github.get(&worker);
        if let Some(Ok(who)) = github {
            lines.push(done(
                format!("GitHub is already signed in here, as {who}"),
                cx,
            ));
        }
        if info.installing.is_none() && info.agents.is_empty() {
            if info.problems.is_empty() {
                lines.push(busy("Looking for the agents you use", cx));
            }
            return lines;
        }
        let rows = Harness::ALL.map(|harness| {
            let presence = compose::presence(info, harness);
            let on = presence != Presence::Absent;
            let detail = self.agent_detail(worker, harness, &presence, agents, joined, cx);
            tick_row(harness.name(), harness.name(), &detail, on, cx)
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.use_agent(worker, harness, !on, cx)),
                )
                .into_any_element()
        });
        lines.push(
            div()
                .pt(px(6.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(ui::label("Agents to use here", cx))
                .children(rows)
                .into_any_element(),
        );
        if matches!(github, Some(Err(_))) {
            let words = "GitHub asks to sign in the first time you use it.";
            lines.push(text(words, cx).into_any_element());
        }
        lines
    }

    fn agent_detail(
        &self,
        worker: DeviceId,
        harness: Harness,
        presence: &Presence,
        agents: &Agents,
        joined: bool,
        cx: &App,
    ) -> String {
        match presence {
            Presence::Here => {}
            Presence::Coming | Presence::Unknown => {
                return "Installing it. This can take a minute.".into();
            }
            Presence::Failed => return "Not installed yet.".into(),
            Presence::Absent => return "Not installed. You can add it any time.".into(),
        }
        let index = &self.hub.read(cx).index;
        let its = |profile: &&Profile| profile.harness == harness;
        let lent = index.state.profiles.iter().find(|(id, profile)| {
            let is_lent = profile.account.is_shared() && compose::is_signed_in(index, worker, **id);
            joined && its(profile) && is_lent
        });
        let Some(found) = &agents.found else {
            return "Looking for who's signed in.".into();
        };
        let mine = found.iter().filter(|account| account.harness == harness);
        let mine: Vec<_> = mine
            .map(|found| {
                let how = words::signed_in(harness, &found.account);
                let mut profiles = index.state.profiles.values().filter(its);
                match profiles.find(|profile| profile.account.is(&found.account)) {
                    Some(profile) => {
                        format!("{how}. Its profile is called {}.", profile.name)
                    }
                    None => format!("{how}."),
                }
            })
            .collect();
        match lent {
            _ if !mine.is_empty() => mine.join(" "),
            Some((_, profile)) => format!("{} works here, through your gateway.", profile.name),
            None => "Nobody's signed in here. It asks the first time you use it.".into(),
        }
    }

    fn render_add_computer(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let title = match self.setup.as_ref().map(|setup| &setup.step) {
            Some(Step::Computer { way: Way::App, .. }) => "Use meh on another device",
            _ => "Add a device",
        };
        let title = title.to_owned();
        let Some(Setup {
            step:
                Step::Computer {
                    code,
                    ssh,
                    is_stuck,
                    way,
                    ..
                },
            ..
        }) = &self.setup
        else {
            return (title, vec![]);
        };
        if *way == Way::Name {
            return (title, self.render_add_by_name(cx));
        }
        let (is_app, is_stuck) = (*way == Way::App, *is_stuck);
        let mut content = vec![];
        if !is_app {
            content.extend(self.group_of_new(cx));
        }
        let is_over = |code: &NewCode| code.expires_ms <= meh_client::now_ms();
        match code {
            None => content.push(busy("Getting a code", cx)),
            Some(code) if is_over(code) => {
                let fresh = ui::button("fresh", "Get a new one", Weight::Plain, cx)
                    .on_click(cx.listener(|shell, _, window, cx| shell.fresh_code(window, cx)));
                let line = div().flex().items_center().gap(px(10.));
                let line = line.child(text("That code ran out.", cx)).child(fresh);
                content.push(line.into_any_element());
            }
            Some(code) => {
                let (what, command) = if is_app {
                    (
                        "In meh there, choose “Another device” and paste this",
                        client::invitation(&code.addresses, &code.code),
                    )
                } else {
                    let through = [format!("127.0.0.1:{DEFAULT_PORT}")];
                    let addresses = match ssh {
                        Some(_) => &through[..],
                        None => &code.addresses[..],
                    };
                    (
                        "Run this on it, in any terminal",
                        setup::join_command(addresses, &code.code),
                    )
                };
                content.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(ui::label(what, cx))
                        .child(self.command_box(command, cx))
                        .into_any_element(),
                );
                let waits = match is_app {
                    true => "Waiting for it to connect",
                    false => "Waiting for it to join",
                };
                content.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .gap(px(8.))
                        .child(busy(waits, cx))
                        .child(ui::quiet("Works once, for 10 minutes", cx))
                        .into_any_element(),
                );
            }
        }
        if !is_app && is_stuck {
            content.push(self.render_stuck(ssh.as_deref(), cx));
        }
        let stuck = (!is_app).then(|| {
            let words = if is_stuck {
                "Show less"
            } else {
                "It isn't joining"
            };
            ui::button("stuck", words, Weight::Quiet, cx)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.show_what_to_try(cx);
                }))
                .into_any_element()
        });
        let back = ui::button("by-name", "Back", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_by(Way::Name, window, cx)));
        content.push(self.foot(stuck, vec![back.into_any_element()], cx));
        (title, content)
    }

    fn show_what_to_try(&mut self, cx: &mut Context<Self>) {
        if let Some(Setup {
            step: Step::Computer { is_stuck, .. },
            trouble,
            ..
        }) = &mut self.setup
        {
            *is_stuck = !*is_stuck;
            *trouble = None;
        }
        cx.notify();
    }

    fn render_stuck(&self, ssh: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let gateway = self.hub.read(cx).gateway_name();
        let reach = Row::new(format!("It can't reach {gateway}"));
        let reach = match ssh {
            Some(host) => reach.detail(format!(
                "Connected through SSH to {host}. Run the command above again."
            )),
            None => reach
                .detail("Connect through SSH. That works while this computer is awake.")
                .control(ui::button("ssh", "Use SSH", Weight::Plain, cx).on_click(
                    cx.listener(|shell, _, window, cx| shell.connect_through_ssh(window, cx)),
                )),
        };
        let field = self.setup.as_ref().map(|setup| {
            div()
                .w(px(104.))
                .child(Input::new(&setup.field).aria_label("Code it shows"))
                .children(names::spot("Code it shows"))
        });
        let accept = ui::button("accept", "Let it join", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.setup_next(window, cx)));
        let shows = Row::new("It shows a code").show_some(field).control(accept);
        group([reach.render(cx), shows.render(cx)])
    }

    fn render_joined(
        &self,
        worker: DeviceId,
        agents: &Agents,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let hub = self.hub.read(cx);
        let name = hub.device_name(worker);
        let info = hub.index.workers.get(&worker).cloned().unwrap_or_default();
        let lines = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(self.agent_lines(worker, &info, agents, true, cx))
            .into_any_element();
        let foot = self.foot(None, vec![self.next_button("Done", true, cx)], cx);
        (format!("{name} joined"), vec![lines, foot])
    }

    fn render_github(
        &self,
        worker: DeviceId,
        handoff: Option<&Handoff>,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let name = self.hub.read(cx).device_name(worker);
        let failed = self.setup.as_ref().is_some_and(|s| s.trouble.is_some());
        let content = if handoff.is_none() && failed {
            let again = self.next_button("Try again", true, cx);
            vec![self.foot(None, vec![again], cx)]
        } else {
            self.render_handoff(handoff, cx)
        };
        (format!("Sign in to GitHub on {name}"), content)
    }

    pub fn command_box(&self, command: String, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let copy = command.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(look.deep)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_wrap()
                    .min_w_0()
                    .gap_x(px(7.5))
                    .line_height(relative(1.5))
                    .children(
                        command
                            .split(' ')
                            .map(|word| mono(word.to_owned()).max_w_full()),
                    ),
            )
            .child(
                ui::button(
                    SharedString::from(format!("copy {command}")),
                    "Copy",
                    Weight::Plain,
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    shell.toast("Copied", None, cx);
                })),
            )
            .into_any_element()
    }
}

pub fn trouble_line(trouble: &str, cx: &App) -> AnyElement {
    div()
        .id("trouble")
        .flex()
        .gap(px(8.))
        .items_start()
        .text_size(px(13.))
        .role(Role::Alert)
        .child(
            div()
                .pt(px(2.))
                .child(ui::icon("x").text_color(look(cx).failed)),
        )
        .child(
            div()
                .min_w_0()
                .line_height(relative(1.5))
                .child(sentence(trouble)),
        )
        .into_any_element()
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

pub fn text(words: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_color(look(cx).quiet)
        .text_size(px(13.))
        .line_height(relative(1.5))
        .child(words.into())
}

pub fn field(name: &'static str, state: &Entity<InputState>, cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(ui::label(name, cx))
        .child(names::field(name, Input::new(state).aria_label(name)))
        .into_any_element()
}

fn tick_row(id: &'static str, title: &str, detail: &str, on: bool, cx: &App) -> Stateful<Div> {
    let tick = ui::tick_box((ElementId::from(id), "box"), on, cx).mt(px(3.));
    answer(id, tick, title, detail, cx).role(Role::CheckBox)
}

fn answer(
    id: impl Into<ElementId>,
    mark: impl IntoElement,
    title: &str,
    detail: &str,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .named(title.to_owned())
        .tab_index(0)
        .flex()
        .gap(px(12.))
        .mx(px(-12.))
        .px(px(11.))
        .py(px(10.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|style| style.bg(look.raise))
        .ring(look.focus)
        .child(mark)
        .child(
            div()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .text_color(look.quiet)
                        .text_size(px(13.))
                        .line_height(relative(1.45))
                        .child(detail.to_owned()),
                ),
        )
}

fn sign(icon: AnyElement, words: impl Into<SharedString>) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .child(div().pt(px(3.)).child(icon))
        .child(
            div()
                .min_w_0()
                .line_height(relative(1.5))
                .child(words.into()),
        )
        .into_any_element()
}

pub fn done(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    let words = words.into();
    let tick = ui::icon("check").size(px(14.)).text_color(look(cx).quiet);
    sign(motion::pop(tick, words.clone(), cx), words)
}

pub fn failed(words: impl Into<SharedString>, cx: &App) -> AnyElement {
    sign(
        ui::icon("x")
            .size(px(14.))
            .text_color(look(cx).failed)
            .into_any_element(),
        words,
    )
}

pub fn busy(words: &'static str, cx: &App) -> AnyElement {
    let ring = ui::mark(meh_proto::thread::Mark::Running, words, &look(cx));
    sign(ring, words)
}
