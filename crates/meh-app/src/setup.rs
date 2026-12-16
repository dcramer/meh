//! Everything that adds something: the first run, a computer, a project. One step at a
//! time, each with one thing to do, and back to where you were at the end.

use crate::{
    handoff::{Handoff, Site},
    hub::{Hub, Status},
    look::look,
    motion,
    names::{self, Named as _},
    profile::Adding,
    shell::{At, Shell, heading, sentence},
    terminal::Terminal,
    tunnel,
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
    setup, words, wsl,
};
use meh_link::{
    api::{FoundAccount, FoundRepository, NewCode, WorkerCommand, WorkerInfo},
    client::{self, ClientError},
    pairing::Code,
    shared::{Op, Profile, Where},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use std::collections::BTreeSet;

/// Where agents will run.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Here,
    /// A WSL system on this PC, by name.
    Wsl(String),
    Another,
}

pub enum Step {
    Choose(Pick),
    /// A command to run on the computer that will be the gateway, and a place for the
    /// link it prints.
    Command {
        code: Code,
    },
    /// Another app is already paired with a gateway.
    Existing,
    SettingUp(Agents),
    Project {
        worker: Option<DeviceId>,
        found: Option<Vec<FoundRepository>>,
        chosen: Option<String>,
        clone: bool,
    },
    Computer {
        code: Option<NewCode>,
        known: BTreeSet<DeviceId>,
        ssh: Option<String>,
    },
    Joined {
        worker: DeviceId,
        agents: Agents,
    },
    Profile(Adding),
    GitHub {
        worker: DeviceId,
        handoff: Option<Handoff>,
    },
}

/// Which agents a new computer has, and who's signed in to them.
#[derive(Default)]
pub struct Agents {
    found: Option<Vec<FoundAccount>>,
    /// The agents that were there when it was last asked who's signed in.
    asked: Option<Vec<String>>,
    /// Profiles made for what was found, which go again if you don't want that agent.
    made: Vec<(ProfileId, Harness)>,
}

impl Agents {
    /// Whether to ask who's signed in, because there are other agents now.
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

pub struct Setup {
    pub step: Step,
    /// There's nothing behind it to go back to.
    first: bool,
    /// Part of the first run even once it's paired.
    running_first: bool,
    /// The WSL systems on this PC. `None` while it's still looking.
    systems: Option<Vec<wsl::System>>,
    pub field: Entity<InputState>,
    pub second: Entity<InputState>,
    pub waiting: bool,
    pub trouble: Option<String>,
}

/// What the window should do now that something changed elsewhere.
pub enum Moved {
    No,
    /// There's nothing left to set up.
    Done,
    AskAccounts(DeviceId),
    /// The agent you're adding a profile for is installed.
    Installed,
    AskRepositories(DeviceId),
    Joined(DeviceId),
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

/// Enter goes on to the next step.
pub fn listen(field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Shell>) {
    cx.subscribe_in(field, window, |shell, _, event, window, cx| match event {
        InputEvent::PressEnter { .. } => shell.setup_next(window, cx),
        InputEvent::Change => {
            if let Some(setup) = &mut shell.setup {
                setup.trouble = None;
                if let Step::Project { chosen, .. } = &mut setup.step {
                    *chosen = None;
                }
            }
            cx.notify();
        }
        _ => {}
    })
    .detach();
}

impl Setup {
    /// Back to a gateway this app was removed from, or whose key changed.
    pub fn again(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let setup = Self {
            step: Step::Existing,
            ..Self::first(window, cx)
        };
        setup.field.update(cx, |field, cx| field.focus(window, cx));
        setup
    }

    fn new(
        step: Step,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        Self {
            step,
            first: false,
            running_first: false,
            systems: Some(vec![]),
            field: new_field(placeholder, window, cx),
            second: new_field("ABC234", window, cx),
            waiting: false,
            trouble: None,
        }
    }

    /// The same box, asking for something else.
    fn start_typing(&self, like: &'static str, window: &mut Window, cx: &mut Context<Shell>) {
        self.field.update(cx, |field, cx| {
            field.set_placeholder(like, window, cx);
            field.set_value("", window, cx);
            field.focus(window, cx);
        });
    }

    pub fn first(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        // mehd doesn't run on Windows, so there it's in WSL or on another computer (A2).
        let pick = if cfg!(windows) {
            Pick::Another
        } else {
            Pick::Here
        };
        if cfg!(windows) {
            let systems = cx.background_spawn(async { wsl::systems() });
            cx.spawn(async move |shell, cx| {
                let systems = systems.await;
                let _ = shell.update(cx, |shell, cx| shell.found_systems(systems, cx));
            })
            .detach();
        }
        Self {
            first: true,
            running_first: true,
            systems: (!cfg!(windows)).then(Vec::new),
            ..Self::new(Step::Choose(pick), "https://…", window, cx)
        }
    }

    /// What's chosen until you say otherwise.
    fn usual(&self) -> Pick {
        let system = self.systems.iter().flatten().next();
        match system {
            Some(system) => Pick::Wsl(system.name.clone()),
            None if cfg!(windows) => Pick::Another,
            None => Pick::Here,
        }
    }

    /// For the top bar.
    pub fn title(&self) -> &'static str {
        match self.step {
            _ if self.running_first => "Set up",
            Step::Project { .. } => "Add a project",
            Step::Computer { .. } | Step::Joined { .. } => "Add a computer",
            Step::Profile(_) => "Add a profile",
            Step::GitHub { .. } => "Sign in to GitHub",
            _ => "Set up",
        }
    }

    /// The computer it's happening on, once there's one.
    pub fn worker(&self) -> Option<DeviceId> {
        match &self.step {
            Step::Profile(adding) => adding.signing_in_on(),
            Step::GitHub { worker, .. } | Step::Joined { worker, .. } => Some(*worker),
            _ => None,
        }
    }

    /// Whether you can leave it here.
    pub fn closable(&self) -> bool {
        let over = matches!(self.step, Step::SettingUp(_) | Step::Joined { .. });
        !self.first && !over && !self.running_first
    }

    pub fn profile(adding: Adding, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self::new(Step::Profile(adding), "", window, cx)
    }

    pub fn hub_changed(&mut self, hub: &Entity<Hub>, cx: &App) -> Moved {
        let hub = hub.read(cx);
        let info = |id: &DeviceId| hub.index.workers.get(id);
        match &mut self.step {
            // Another app has done all this.
            Step::SettingUp(Agents { asked: None, .. })
                if hub.status == Status::Online && !hub.index.state.projects.is_empty() =>
            {
                Moved::Done
            }
            Step::SettingUp(agents) if hub.status == Status::Online => {
                let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
                match gateway.filter(|gateway| agents.asks(info(gateway))) {
                    Some(worker) => Moved::AskAccounts(worker),
                    None => Moved::No,
                }
            }
            Step::Profile(adding) if adding.has_its_agent(hub) => Moved::Installed,
            Step::Computer { known, .. } => {
                let new = hub
                    .index
                    .workers
                    .iter()
                    .find(|(id, info)| info.online && !known.contains(id));
                new.map_or(Moved::No, |(id, _)| Moved::Joined(*id))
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

fn online(hub: &Hub) -> Vec<DeviceId> {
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
            Moved::Done => self.close_setup(window, cx),
            Moved::AskAccounts(worker) => self.find_accounts(worker, window, cx),
            Moved::Installed => self.agent_installed(window, cx),
            Moved::AskRepositories(worker) => self.find_repositories(worker, window, cx),
            Moved::Joined(worker) => {
                if let Some(setup) = &mut self.setup {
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

    fn new_agents(&mut self) -> Option<&mut Agents> {
        match &mut self.setup.as_mut()?.step {
            Step::SettingUp(agents) | Step::Joined { agents, .. } => Some(agents),
            _ => None,
        }
    }

    /// Have an agent on this computer, or don't. Without it, what was found there for it
    /// has no use either.
    fn use_agent(&mut self, worker: DeviceId, harness: Harness, on: bool, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask_worker::<()>(worker, WorkerCommand::UseAgent { harness, on });
        self.hub.update(cx, |hub, cx| hub.report(asked, cx));
        if !on && let Some(agents) = self.new_agents() {
            let made = std::mem::take(&mut agents.made);
            let (gone, kept): (Vec<_>, _) = made.into_iter().partition(|(_, of)| *of == harness);
            agents.made = kept;
            if let Some(found) = &mut agents.found {
                found.retain(|account| account.harness != harness);
            }
            // So that it asks again if you change your mind.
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

    /// Every account found signed in gets a profile, named for you.
    fn find_accounts(&mut self, worker: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let there = self.new_agents().and_then(|agents| agents.asked.clone());
        self.ask_who_on_github(&link, worker, window, cx);
        let asked = link.ask_worker::<Vec<FoundAccount>>(worker, WorkerCommand::FindAccounts);
        self.ask_either(asked, window, cx, move |shell, accounts, _, cx| {
            let accounts = accounts.unwrap_or_else(|error| {
                shell.toast(sentence(&error), None, cx);
                vec![]
            });
            let agents = shell.new_agents();
            if agents.as_ref().is_some_and(|agents| agents.asked != there) {
                // There are other agents by now, so another answer is coming.
                return;
            }
            let known = agents.and_then(|agents| agents.found.replace(accounts.clone()));
            let known = known.unwrap_or_default();
            let new: Vec<_> = accounts
                .into_iter()
                .filter(|account| !known.contains(account))
                .collect();
            let ops = setup::profiles_for(&new, &shell.hub.read(cx).index.state);
            if let Some(agents) = shell.new_agents() {
                agents.made.extend(ops.iter().filter_map(|op| match op {
                    Op::Profile { id, harness, .. } => Some((*id, *harness)),
                    _ => None,
                }));
            }
            if !ops.is_empty() {
                shell.hub.update(cx, |hub, cx| hub.change(ops, cx));
            }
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
            clone: false,
        };
        Setup::new(step, "Filter", window, cx)
    }

    pub fn add_computer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let known = self.hub.read(cx).index.workers.keys().copied().collect();
        let step = Step::Computer {
            code: None,
            known,
            ssh: None,
        };
        self.setup = Some(Setup::new(step, "Code it shows", window, cx));
        self.fresh_code(window, cx);
        self.setup_shown(window, cx);
    }

    fn setup_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.over = None;
        self.let_go_of_page(cx);
        if let Some(setup) = &mut self.setup {
            let moved = setup.hub_changed(&self.hub.clone(), cx);
            setup.field.update(cx, |field, cx| field.focus(window, cx));
            self.setup_moved(moved, window, cx);
        }
        cx.notify();
    }

    fn fresh_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        // Or it would wait on that computer for a code that never comes.
        if let Some(handoff) = self.handoff() {
            handoff.close(cx);
        }
        self.setup = None;
        if self.at == At::Nothing {
            self.new_thread(window, cx);
        }
        self.focus_main(window, cx);
        cx.notify();
    }

    /// The step's main button, and Enter.
    pub fn setup_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        if setup.waiting {
            return;
        }
        setup.trouble = None;
        let typed = setup.field.read(cx).value().trim().to_owned();
        match &setup.step {
            Step::Choose(_) if setup.systems.is_none() => {}
            Step::Choose(Pick::Here) => self.set_up_here(None, cx),
            Step::Choose(Pick::Wsl(system)) => {
                let system = system.clone();
                self.set_up_here(Some(system), cx);
            }
            Step::Choose(Pick::Another) => {
                setup.step = Step::Command {
                    code: Code::generate(),
                }
            }
            Step::Command { code } => {
                let code = code.clone();
                self.pair(typed, code, cx);
            }
            Step::Existing => {
                let beside = setup.second.read(cx).value().trim().parse().ok();
                match client::read_invitation(&typed) {
                    None => {
                        setup.trouble = Some("That isn't a link. It starts with https://".into())
                    }
                    Some((address, code)) => match code.or(beside) {
                        Some(code) => self.pair(address, code, cx),
                        None => {
                            setup.trouble =
                                Some("That isn't a code. It's 6 letters and numbers.".into())
                        }
                    },
                }
            }
            Step::SettingUp(_) => {
                if self.hub.read(cx).index.state.projects.is_empty() {
                    let next = Setup {
                        first: false,
                        running_first: true,
                        ..self.project_step(window, cx)
                    };
                    self.setup = Some(next);
                    self.setup_shown(window, cx);
                } else {
                    self.close_setup(window, cx);
                }
            }
            Step::Project { .. } => self.add_chosen_project(typed, window, cx),
            Step::Computer { .. } if !typed.is_empty() => self.accept_code(typed, window, cx),
            Step::Computer { .. } => {}
            Step::Joined { worker, .. } => {
                let worker = *worker;
                self.close_setup(window, cx);
                // Back where you were, with the new computer chosen.
                if matches!(self.at, At::New(_)) {
                    self.composer.start.on = Some(Where::Computer { id: worker });
                    self.ask_for_models(window, cx);
                }
                let name = self.hub.read(cx).device_name(worker);
                self.toast(format!("{name} added"), None, cx);
            }
            Step::Profile(_) => self.profile_next(window, cx),
            Step::GitHub { worker, handoff } => {
                if handoff.is_none() && setup.trouble.is_some() {
                    let worker = *worker;
                    self.sign_in_to_github(worker, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn found_systems(&mut self, systems: Vec<wsl::System>, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            setup.systems = Some(systems);
            if matches!(setup.step, Step::Choose(_)) {
                setup.step = Step::Choose(setup.usual());
            }
        }
        cx.notify();
    }

    /// On this computer, or in a WSL system on it.
    fn set_up_here(&mut self, system: Option<String>, cx: &mut Context<Self>) {
        let code = Code::generate();
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let within = system.clone();
        let started = cx.background_spawn(async move {
            match within {
                Some(system) => wsl::set_up(&system, &code),
                None => setup::set_up_here(&code).map(|link| (link, code)),
            }
        });
        cx.spawn(async move |shell, cx| {
            let started = started.await;
            let _ = shell.update(cx, |shell, cx| match started {
                Ok((link, code)) => shell.pair_in(system, link, code, cx),
                Err(error) => shell.setup_failed(error.to_string(), cx),
            });
        })
        .detach();
    }

    fn setup_failed(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(setup) = &mut self.setup {
            (setup.waiting, setup.trouble) = (false, Some(error));
        }
        cx.notify();
    }

    fn pair(&mut self, address: String, code: Code, cx: &mut Context<Self>) {
        self.pair_in(None, address, code, cx);
    }

    /// Pair with the gateway at `address`, which is in this WSL system if there's one.
    fn pair_in(
        &mut self,
        system: Option<String>,
        address: String,
        code: Code,
        cx: &mut Context<Self>,
    ) {
        if address.is_empty() {
            return self.setup_failed("Paste the link first. It starts with https://".into(), cx);
        }
        let (device, key) = match self.hub.update(cx, |hub, _| hub.renew()) {
            Ok(renewed) => renewed,
            Err(error) => {
                return self.setup_failed(format!("Couldn't make a new key: {error}"), cx);
            }
        };
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let runtime = self.hub.read(cx).runtime();
        let port = setup::port_of(&address);
        // WSL's localhost first: its other address is a new one each time it starts.
        let local = system.as_ref().map(|_| format!("127.0.0.1:{port}"));
        let pairing = runtime.spawn(async move {
            let pair = |address: String| {
                let (code, key) = (&code, &key);
                async move { setup::pair(&address, code, device, key, setup::own_name()).await }
            };
            if let Some(local) = local
                && let Ok(paired) = pair(local).await
            {
                return Ok(paired);
            }
            pair(address).await.map_err(|error| match error {
                ClientError::Unreachable { address } => format!(
                    "Couldn't reach {address}. Check that the computer is on, that this one is on the same network or VPN, and that no firewall there blocks port {port}."
                ),
                error => error.to_string(),
            })
        });
        cx.spawn(async move |shell, cx| {
            let paired = pairing.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = shell.update(cx, |shell, cx| match paired {
                Ok(paired) => {
                    let wsl = system.map(|system| wsl::InWsl {
                        gateway: paired.gateway,
                        system,
                        port,
                    });
                    shell.hub.update(cx, |hub, cx| {
                        hub.prefs.wsl = wsl;
                        hub.pair(paired, cx);
                    });
                    if let Some(setup) = &mut shell.setup {
                        (setup.waiting, setup.first) = (false, false);
                        setup.step = Step::SettingUp(Agents::default());
                    }
                    shell.hub.update(cx, |_, cx| cx.notify());
                }
                Err(error) => shell.setup_failed(error, cx),
            });
        })
        .detach();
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
            "Which computer? As you'd type it after ssh.",
            "",
            "Connect",
            |shell, host, _, cx| {
                if !tunnel::is_host(&host) {
                    return shell.toast("That isn't a host ssh can use.", None, cx);
                }
                shell.hub.update(cx, |hub, cx| {
                    let host = host.clone();
                    hub.remember(cx, |prefs| {
                        if !prefs.tunnels.contains(&host) {
                            prefs.tunnels.push(host);
                        }
                    });
                    hub.keep_tunnels();
                });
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

    fn add_chosen_project(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Setup {
            step:
                Step::Project {
                    worker,
                    found,
                    chosen,
                    clone,
                },
            ..
        }) = &self.setup
        else {
            return;
        };
        let state = &self.hub.read(cx).index.state;
        if *clone {
            let Some((name, remote)) = setup::read_repository(&typed) else {
                return self.setup_failed("Type it as owner/name, or paste its URL.".into(), cx);
            };
            let (project, ops) = setup::project_for(&name, Some(&remote), state);
            return self.finish_project(project, ops, None, window, cx);
        }
        let found = found.as_deref().unwrap_or_default();
        let listed = setup::addable(found, state, &typed);
        // With one left after filtering, Enter means that one.
        let one = match chosen {
            Some(path) => listed.iter().find(|repository| repository.path == *path),
            None if listed.len() == 1 => listed.first(),
            None => None,
        };
        let (Some(repository), Some(worker)) = (one, *worker) else {
            return;
        };
        let (project, ops) =
            setup::project_for(&repository.name, repository.remote.as_deref(), state);
        let checkout = WorkerCommand::Checkout {
            project,
            path: repository.path.clone(),
        };
        self.finish_project(project, ops, Some((worker, checkout)), window, cx);
    }

    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_for(
            "Which folder? Its full path on that computer.",
            "~/",
            "Add this folder",
            |shell, path, window, cx| {
                let Some(Setup {
                    step:
                        Step::Project {
                            worker: Some(worker),
                            ..
                        },
                    ..
                }) = &shell.setup
                else {
                    return;
                };
                let worker = *worker;
                let name = path
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(&path)
                    .to_owned();
                let (project, ops) =
                    setup::project_for(&name, None, &shell.hub.read(cx).index.state);
                let checkout = WorkerCommand::Checkout { project, path };
                shell.finish_project(project, ops, Some((worker, checkout)), window, cx);
            },
            window,
            cx,
        );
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
        // The folder first: with a bad one, there should be no project left behind.
        // The worker keeps it for a project it hasn't heard of yet.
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
                Err(error) => shell.setup_failed(error, cx),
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
            |shell, complaint, window, cx| match complaint {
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
                None => shell.close_setup(window, cx),
            },
        );
    }

    pub fn render_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let Some(setup) = &self.setup else {
            return div().into_any_element();
        };
        let trouble = setup.trouble.clone();
        let content = match &setup.step {
            Step::Choose(pick) => self.render_choose(pick, cx),
            Step::Command { code } => self.render_command(code, cx),
            Step::Existing => self.render_existing(cx),
            Step::SettingUp(agents) => self.render_setting_up(agents, cx),
            Step::Project { .. } => self.render_add_project(cx),
            Step::Computer { .. } => self.render_add_computer(cx),
            Step::Joined { worker, agents } => self.render_joined(*worker, agents, cx),
            Step::Profile(_) => self.render_add_profile(window, cx),
            Step::GitHub { worker, handoff } => self.render_github(*worker, handoff.as_ref(), cx),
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
            // A fifth of the way down, so a title keeps its place from step to step. A step
            // that needs the room moves up, and only then scrolls.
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
                    .children(trouble.map(|trouble| {
                        div()
                            .id("trouble")
                            .flex()
                            .gap(px(8.))
                            .items_start()
                            .text_size(px(13.5))
                            .role(Role::Alert)
                            .child(
                                div()
                                    .pt(px(2.))
                                    .child(ui::icon("x").text_color(look.failed)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .line_height(relative(1.5))
                                    .child(crate::shell::sentence(&trouble)),
                            )
                    })),
            )
            .into_any_element()
    }

    /// What a step ends with: a few words, a way out, and what comes next.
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
        div()
            .pt(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().pr(px(12.)).children(words))
            .children(cancel)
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

    fn render_choose(&self, on: &Pick, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let own = if cfg!(target_os = "macos") {
            "This Mac"
        } else {
            "This computer"
        };
        let mut picks = vec![];
        if !cfg!(windows) {
            let detail = "Simplest. Threads stop when it sleeps.";
            picks.push((Pick::Here, own.to_owned(), detail));
        }
        for system in setup.systems.iter().flatten() {
            let detail = if system.gateway {
                "Your gateway is already here. This app will connect to it."
            } else {
                "Simplest. It's on this PC, so threads stop when the PC sleeps."
            };
            picks.push((
                Pick::Wsl(system.name.clone()),
                format!("{}, in WSL", system.name),
                detail,
            ));
        }
        picks.push((
            Pick::Another,
            "Another computer".into(),
            "One that stays on: a server, a desktop, a cloud machine. It becomes your gateway: the one computer your apps connect to.",
        ));
        let looking = setup.systems.is_none();
        let choices = picks
            .into_iter()
            .enumerate()
            .map(|(at, (pick, title, detail))| {
                let on = *on == pick;
                option(("where", at), &title, detail, on, cx).on_click(cx.listener(
                    move |shell, event, window, cx| {
                        if again(on, event) {
                            return shell.setup_next(window, cx);
                        }
                        shell.pick(pick.clone(), cx);
                    },
                ))
            });
        let choices = if looking {
            text("Looking for WSL on this PC", cx).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(choices)
                .into_any_element()
        };
        let label = if setup.waiting {
            "Setting it up"
        } else {
            "Continue"
        };
        let no_wsl = cfg!(windows) && setup.systems.as_ref().is_some_and(Vec::is_empty);
        let mut content = vec![
            heading("Where should your agents run?").into_any_element(),
            choices,
        ];
        if no_wsl {
            content.push(
                text("To run agents on this PC, install WSL first: open a terminal, run wsl --install, then open meh again.", cx)
                    .into_any_element(),
            );
        }
        content.push(
            self.foot(
                Some(
                    div()
                        .flex()
                        .ml(px(-4.))
                        .child(
                            ui::button("existing", "I already have a gateway", Weight::Quiet, cx)
                                .text_color(look(cx).quiet)
                                .on_click(cx.listener(|shell, _, window, cx| {
                                    if let Some(setup) = &mut shell.setup {
                                        setup.step = Step::Existing;
                                        setup.field.update(cx, |field, cx| field.focus(window, cx));
                                    }
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                ),
                vec![self.next_button(label, !looking, cx)],
                cx,
            ),
        );
        content
    }

    fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        if let Some(Setup {
            step: Step::Choose(on),
            waiting: false,
            ..
        }) = &mut self.setup
        {
            *on = pick;
        }
        cx.notify();
    }

    fn render_command(&self, code: &Code, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let ready = !setup.field.read(cx).value().trim().is_empty();
        vec![
            heading("Set up your gateway").into_any_element(),
            text("Run this on that computer, in any terminal:", cx).into_any_element(),
            self.command_box(setup::gateway_command(code), cx),
            text("Works once, for 10 minutes. The two computers need to reach each other, on the same network or a VPN like Tailscale.", cx)
                .into_any_element(),
            field("Then paste the link it prints", &setup.field, cx),
            self.foot(
                None,
                vec![
                    self.back_to_choose(cx),
                    self.next_button(connect(setup.waiting), ready, cx),
                ],
                cx,
            ),
        ]
    }

    fn back_to_choose(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::button("start-over", "Back", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, _, cx| {
                if let Some(setup) = &mut shell.setup {
                    setup.step = Step::Choose(Pick::Another);
                    setup.trouble = None;
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_existing(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let typed = setup.field.read(cx).value();
        let read = client::read_invitation(&typed);
        let lacks_code = read.as_ref().is_some_and(|(_, code)| code.is_none());
        let ready = read.is_some() && (!lacks_code || !setup.second.read(cx).value().is_empty());
        let way = |title: &'static str, how: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(text(how, cx))
        };
        let mut content = vec![
            heading("Connect to your gateway").into_any_element(),
            text("That's the computer you set meh up on first. It gives you a link, and there are two ways to get it.", cx)
                .into_any_element(),
            way(
                "From meh, on a device that's connected",
                "Open Settings, then Devices. Under Add another app, choose Show a link.",
            )
            .into_any_element(),
            way("On the gateway itself", "Run this in any terminal:")
                .child(div().mt(px(6.)).child(self.command_box("meh code".into(), cx)))
                .into_any_element(),
            field("Paste the link here", &setup.field, cx),
        ];
        // Typed by hand, or from an older version.
        if lacks_code {
            content.push(field("And the code that goes with it", &setup.second, cx));
        }
        content.push(self.foot(
            None,
            vec![
                self.back_to_choose(cx),
                self.next_button(connect(setup.waiting), ready, cx),
            ],
            cx,
        ));
        content
    }

    fn render_setting_up(&self, agents: &Agents, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let Some(gateway) = hub.link.as_ref().map(|link| link.paired().clone()) else {
            return vec![];
        };
        let name = hub.gateway_name();
        // The one that means something to other computers, if there is one.
        let known = &gateway.addresses;
        let address = known.iter().find(|known| !known.starts_with("127."));
        let address = address.or(known.first()).cloned().unwrap_or_default();
        let address = address.strip_suffix(":7433").unwrap_or(&address).to_owned();
        let info = hub
            .index
            .workers
            .get(&gateway.gateway)
            .cloned()
            .unwrap_or_default();
        let mut lines = vec![done(format!("Connected to {name} at {address}"), cx)];
        let nobody =
            agents.found.as_ref().is_some_and(Vec::is_empty) && hub.index.state.profiles.is_empty();
        lines.extend(self.agent_lines(gateway.gateway, &info, agents, false, cx));
        let ready = agents.found.is_some() && compose::has_its_agents(&info);
        // Nothing can run without an account, so it's worth asking now. It can wait.
        let buttons = if ready && nobody {
            let worker = gateway.gateway;
            vec![
                ui::button("skip-sign-in", "Skip for now", Weight::Quiet, cx)
                    .h(px(28.))
                    .px(px(10.))
                    .text_color(look(cx).quiet)
                    .on_click(cx.listener(|shell, _, window, cx| shell.setup_next(window, cx)))
                    .into_any_element(),
                ui::button("first-sign-in", "Sign in to an agent", Weight::Main, cx)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.add_profile_on(worker, window, cx)
                    }))
                    .into_any_element(),
            ]
        } else {
            vec![self.next_button("Continue", ready, cx)]
        };
        vec![
            heading(format!("Setting up {name}")).into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(in_turn(lines, cx))
                .into_any_element(),
            text(
                format!(
                    "Agents on {name} can do anything your user can there. There's no sandbox yet."
                ),
                cx,
            )
            .into_any_element(),
            self.foot(None, buttons, cx),
        ]
    }

    /// Which agents are there and who's signed in, as it becomes known. You can leave one
    /// out, or add one that nobody has signed in to.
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
        // What the gateway keeps needs nothing from this computer.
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
                let who = match &found.account {
                    Account::Subscription {
                        email: Some(email), ..
                    } => email.clone(),
                    other => words::account(harness, other),
                };
                let mut profiles = index.state.profiles.values().filter(its);
                match profiles.find(|profile| profile.account.is(&found.account)) {
                    Some(profile) => {
                        format!(
                            "Signed in as {who}. Its profile is called {}.",
                            profile.name
                        )
                    }
                    None => format!("Signed in as {who}."),
                }
            })
            .collect();
        match lent {
            _ if !mine.is_empty() => mine.join(" "),
            Some((_, profile)) => format!("{} works here, through your gateway.", profile.name),
            None => "Nobody's signed in here. It asks the first time you use it.".into(),
        }
    }

    fn render_add_project(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let Step::Project {
            worker,
            found,
            chosen,
            clone,
        } = &setup.step
        else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let clone = *clone;
        let mut places: Vec<_> = online(hub)
            .into_iter()
            .enumerate()
            .map(|(at, id)| {
                ui::choice(
                    ("place", at),
                    format!("On {}", hub.device_name(id)),
                    !clone && *worker == Some(id),
                    cx,
                )
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if let Some(setup) = &mut shell.setup {
                        setup.step = Step::Project {
                            worker: Some(id),
                            found: None,
                            chosen: None,
                            clone: false,
                        };
                        setup.start_typing("Filter", window, cx);
                    }
                    shell.find_repositories(id, window, cx);
                    cx.notify();
                }))
            })
            .collect();
        places.push(
            ui::choice("clone", "Clone from GitHub", clone, cx).on_click(cx.listener(
                |shell, _, window, cx| {
                    if let Some(setup) = &mut shell.setup
                        && let Step::Project { clone, .. } = &mut setup.step
                    {
                        *clone = true;
                        setup.start_typing("acme/api", window, cx);
                    }
                    cx.notify();
                },
            )),
        );
        let mut content = vec![
            heading("Add a project").into_any_element(),
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(places)
                .into_any_element(),
        ];
        let typed = setup.field.read(cx).value().to_string();
        if clone {
            content.push(
                text(
                    "Which repository? Its first thread clones it on the computer it runs on.",
                    cx,
                )
                .into_any_element(),
            );
            content.push(field("owner/name, or a URL", &setup.field, cx));
            let next = self.next_button("Add this repository", !typed.trim().is_empty(), cx);
            content.push(self.foot(None, vec![next], cx));
            return content;
        }
        content.push(
            names::field("Filter", Input::new(&setup.field).aria_label("Filter"))
                .into_any_element(),
        );
        let Some(found) = found else {
            content.push(busy("Looking for git repositories", cx));
            content.push(self.foot(None, vec![], cx));
            return content;
        };
        let listed = setup::addable(found, &hub.index.state, &typed);
        let now = meh_client::now_ms();
        let mut picked = chosen
            .as_ref()
            .and_then(|path| listed.iter().find(|r| r.path == *path))
            .copied();
        if picked.is_none() && listed.len() == 1 {
            picked = listed.first().copied();
        }
        let rows = listed.iter().enumerate().map(|(at, repository)| {
            let path = repository.path.clone();
            ui::item(
                ("repository", at),
                picked.is_some_and(|p| p.path == path),
                cx,
            )
            .named(repository.name.clone())
            .child(div().flex_none().child(repository.name.clone()))
            .child(
                mono(repository.path.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(look.faint),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(look.quiet)
                    .text_size(px(12.5))
                    .child(if repository.touched_ms > 0 {
                        words::ago(repository.touched_ms, now)
                    } else {
                        String::new()
                    }),
            )
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                if let Some(Setup {
                    step: Step::Project { chosen, .. },
                    ..
                }) = &mut shell.setup
                {
                    *chosen = Some(path.clone());
                }
                if event.click_count() > 1 {
                    shell.setup_next(window, cx);
                }
                cx.notify();
            }))
        });
        content.push(
            div()
                .id("repositories")
                .max_h(px(330.))
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element(),
        );
        if listed.is_empty() {
            let words = if typed.is_empty() {
                "No git repositories found in the home folder there."
            } else {
                "None by that name."
            };
            content.push(text(words, cx).into_any_element());
        }
        let label = picked.map_or_else(
            || "Add".to_owned(),
            |repository| format!("Add {}", repository.name),
        );
        let folder = ui::button("folder", "Choose another folder", Weight::Quiet, cx)
            .text_color(look.quiet)
            .on_click(cx.listener(|shell, _, window, cx| shell.choose_folder(window, cx)));
        let folder = div().flex().ml(px(-4.)).child(folder).into_any_element();
        let next = self.next_button(label, picked.is_some(), cx);
        content.push(self.foot(Some(folder), vec![next], cx));
        content
    }

    fn render_add_computer(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let Step::Computer { code, ssh, .. } = &setup.step else {
            return vec![];
        };
        let gateway = self.hub.read(cx).gateway_name();
        let command = code.as_ref().map(|code| {
            // Through SSH, the gateway is at the other end of a port on that computer.
            let address = if ssh.is_some() {
                "127.0.0.1".into()
            } else {
                code.addresses.first().cloned().unwrap_or_default()
            };
            setup::join_command(&address, &code.code)
        });
        let expired = code
            .as_ref()
            .is_some_and(|code| code.expires_ms <= meh_client::now_ms());
        let mut content = vec![
            heading("Add a computer").into_any_element(),
            text(
                format!("Run this on it, in any terminal. It joins {gateway}, your gateway."),
                cx,
            )
            .into_any_element(),
        ];
        match command {
            Some(command) if !expired => content.push(self.command_box(command, cx)),
            Some(_) => content.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(text("That code expired.", cx))
                    .child(
                        ui::button("fresh", "Show a new command", Weight::Plain, cx).on_click(
                            cx.listener(|shell, _, window, cx| shell.fresh_code(window, cx)),
                        ),
                    )
                    .into_any_element(),
            ),
            None => {}
        }
        content.push(text("Works once, for 10 minutes.", cx).into_any_element());
        content.push(busy("Waiting for it to join", cx));
        content.push(match ssh {
            Some(host) => text(
                format!("Its link goes through ssh to {host}, while this computer is awake. It uses your own keys, without asking for a password."),
                cx,
            )
            .into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .child(text(format!("It needs to reach {gateway}, on the same network or a VPN like Tailscale."), cx))
                .child(
                    ui::button("ssh", "It can't, so connect it through SSH", Weight::Quiet, cx)
                        .ml(px(-4.))
                        .on_click(cx.listener(|shell, _, window, cx| shell.connect_through_ssh(window, cx))),
                )
                .into_any_element(),
        });
        content.push(
            div()
                .pt(px(12.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(text(
                    "If you installed it by hand, it shows a code. Type that here instead.",
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(180.))
                                .child(Input::new(&setup.field).aria_label("Code it shows"))
                                .children(names::spot("Code it shows")),
                        )
                        .child(
                            ui::button("accept", "Let it join", Weight::Plain, cx).on_click(
                                cx.listener(|shell, _, window, cx| shell.setup_next(window, cx)),
                            ),
                        ),
                )
                .into_any_element(),
        );
        content.push(self.foot(None, vec![], cx));
        content
    }

    fn render_joined(
        &self,
        worker: DeviceId,
        agents: &Agents,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let name = hub.device_name(worker);
        let info = hub.index.workers.get(&worker).cloned().unwrap_or_default();
        vec![
            heading(format!("{name} joined")).into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(self.agent_lines(worker, &info, agents, true, cx))
                .into_any_element(),
            self.foot(None, vec![self.next_button("Done", true, cx)], cx),
        ]
    }

    fn render_github(
        &self,
        worker: DeviceId,
        handoff: Option<&Handoff>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let name = self.hub.read(cx).device_name(worker);
        let mut content = vec![heading(format!("Sign in to GitHub on {name}")).into_any_element()];
        let failed = self.setup.as_ref().is_some_and(|s| s.trouble.is_some());
        if handoff.is_none() && failed {
            let again = self.next_button("Try again", true, cx);
            content.push(self.foot(None, vec![again], cx));
        } else {
            content.extend(self.render_handoff(handoff, cx));
        }
        content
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
            // Word by word, because it would break "--code" in the middle.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_wrap()
                    .min_w_0()
                    .gap_x(px(7.5))
                    .line_height(relative(1.5))
                    .children(command.split(' ').map(|word| mono(word.to_owned()))),
            )
            .child(
                ui::button("copy-command", "Copy", Weight::Plain, cx).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        shell.toast("Copied", None, cx);
                    },
                )),
            )
            .into_any_element()
    }
}

fn connect(waiting: bool) -> &'static str {
    if waiting { "Connecting" } else { "Connect" }
}

/// A sign-in's terminal.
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
        .text_size(px(14.))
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

/// One of a few answers, with what it means.
pub fn option(
    id: impl Into<ElementId>,
    title: &str,
    detail: &str,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    let dot = div()
        .flex_none()
        .mt(px(3.))
        .size(px(15.))
        .rounded_full()
        .border_1()
        .border_color(if on { look.text } else { look.faint })
        .flex()
        .items_center()
        .justify_center()
        .when(on, |ring| {
            ring.child(div().size(px(7.)).rounded_full().bg(look.text))
        });
    answer(id, dot, title, detail, cx)
        .role(Role::RadioButton)
        .when(on, |row| row.bg(look.raise))
}

/// One of a few things to have or not, with what it means.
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
                        .text_size(px(13.5))
                        .line_height(relative(1.45))
                        .child(detail.to_owned()),
                ),
        )
}

/// Whether this is Enter on an answer that's already chosen, which means "go on".
pub fn again(on: bool, event: &ClickEvent) -> bool {
    on && matches!(event, ClickEvent::Keyboard(_))
}

/// What's becoming known, a line at a time. A line that changes stays where it is.
fn in_turn(lines: Vec<AnyElement>, cx: &App) -> impl Iterator<Item = AnyElement> {
    let turn = |(at, line)| motion::arrive_in_turn(div().child(line), ("line", at), at, cx);
    lines.into_iter().enumerate().map(turn)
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
