use crate::{
    handoff::{Handoff, Site},
    hub::Hub,
    look::look,
    names::Named as _,
    over::Line,
    setup::{Setup, Step, again, busy, failed, field, listen, option, text},
    shell::{At, Shell, agent_name, heading},
    ui::{self, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    browser::Door,
    compose::{self, Presence, presence},
    link::Asked,
    setup, words,
};
use meh_link::{
    api::{FoundAccount, WorkerCommand},
    place,
    shared::{Op, Profile, State, Where},
};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use std::collections::BTreeSet;

const EVERYWHERE: &str = "global";

pub struct Adding {
    worker: DeviceId,
    from: Option<ProjectId>,
    harness: Harness,
    how: How,
    picked: bool,
    here: Vec<FoundAccount>,
    again: Option<ProfileId>,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Here(usize),
    Plan,
    Subscription,
    Key,
    AgentPlatform,
}

enum Stage {
    Kind,
    Installing,
    Key,
    AgentPlatform {
        location: Entity<InputState>,
    },
    Browser {
        url: Option<String>,
        _waiting: Task<()>,
    },
    Handoff(Option<Handoff>),
    Checking,
    Where {
        account: FoundAccount,
        allowed: BTreeSet<ProjectId>,
        runs_on: Option<String>,
        choice: Option<ModelChoice>,
        name: String,
    },
}

impl Adding {
    pub fn handoff(&mut self) -> Option<&mut Handoff> {
        match &mut self.stage {
            Stage::Handoff(handoff) => handoff.as_mut(),
            _ => None,
        }
    }

    pub fn signing_in_on(&self) -> Option<DeviceId> {
        let busy = matches!(
            self.stage,
            Stage::Handoff(_)
                | Stage::Key
                | Stage::AgentPlatform { .. }
                | Stage::Checking
                | Stage::Installing
        );
        busy.then_some(self.worker)
    }

    pub fn has_its_agent(&self, hub: &Hub) -> bool {
        let info = hub.index.workers.get(&self.worker);
        matches!(self.stage, Stage::Installing)
            && info.is_some_and(|info| presence(info, self.harness) == Presence::Here)
    }

    fn suggest(&mut self) {
        if self.picked {
            return;
        }
        if self.harness == Harness::Codex {
            self.how = How::Plan;
        } else {
            let own = |account: &FoundAccount| account.harness == self.harness;
            let is_safe_anywhere = self.harness != Harness::Antigravity;
            let usual = if is_safe_anywhere {
                How::Subscription
            } else {
                How::Key
            };
            self.how = self.here.iter().position(own).map_or(usual, How::Here);
        }
    }

    fn new(worker: DeviceId, from: Option<ProjectId>, harness: Harness) -> Self {
        Self {
            worker,
            from,
            harness,
            how: How::Subscription,
            picked: false,
            here: vec![],
            again: None,
            stage: Stage::Kind,
        }
    }
}

fn is_new(account: &FoundAccount, state: &State) -> bool {
    let known = |p: &Profile| p.harness == account.harness && p.account.is(&account.account);
    !state.profiles.values().any(known)
}

impl Shell {
    fn adding(&mut self) -> Option<&mut Adding> {
        match &mut self.setup {
            Some(Setup {
                step: Step::Profile(adding),
                ..
            }) => Some(adding),
            _ => None,
        }
    }

    pub fn signing_in_again(&mut self) -> Option<ProfileId> {
        self.adding().and_then(|adding| adding.again)
    }

    pub fn add_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let is_online =
            |id: &DeviceId, hub: &Hub| hub.index.workers.get(id).is_some_and(|info| info.online);
        let hub = self.hub.read(cx);
        let here = match (self.at, &self.composer.start.on) {
            (At::New(project), Some(on)) => place::sign_in_at(&hub.index, Some(project), None, on),
            _ => self.worker(cx),
        };
        let worker = here.or(gateway).filter(|id| is_online(id, hub));
        let worker = worker.or_else(|| {
            hub.index
                .workers
                .keys()
                .copied()
                .find(|id| is_online(id, hub))
        });
        match worker {
            Some(worker) => self.add_profile_on(worker, window, cx),
            None => self.toast(
                "None of your devices is online, so there's nowhere to sign in.",
                None,
                cx,
            ),
        }
    }

    pub fn add_profile_on(
        &mut self,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = match self.at {
            At::New(project) | At::Project(project) => Some(project),
            _ => None,
        };
        let info = self.hub.read(cx).index.workers.get(&worker);
        let used = info.and_then(|info| {
            Harness::ALL
                .into_iter()
                .find(|harness| presence(info, *harness) == Presence::Here)
        });
        let adding = Adding::new(worker, from, used.unwrap_or(Harness::ClaudeCode));
        self.setup = Some(Setup::profile(adding, window, cx));
        self.over = None;
        self.let_go_of_page(cx);
        self.focus.focus(window, cx);
        cx.notify();
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask_worker::<Vec<FoundAccount>>(worker, WorkerCommand::FindAccounts);
        self.ask_either(asked, window, cx, move |shell, found, _, cx| {
            let mut found = found.unwrap_or_default();
            let state = &shell.hub.read(cx).index.state;
            found.retain(|account| is_new(account, state));
            if let Some(adding) = shell.adding()
                && adding.worker == worker
            {
                adding.here = found;
                adding.suggest();
            }
            cx.notify();
        });
    }

    pub fn is_choosing_account(&self) -> bool {
        self.setup.as_ref().is_some_and(|setup| match &setup.step {
            Step::Profile(adding) => matches!(adding.stage, Stage::Kind),
            _ => false,
        })
    }

    pub fn sign_in_to(&mut self, profile: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(worker) = self.worker(cx) else {
            return;
        };
        let Some(shared) = self
            .hub
            .read(cx)
            .index
            .state
            .profiles
            .get(&profile)
            .cloned()
        else {
            return;
        };
        let how = match shared.account {
            Account::ApiKey { .. } => How::Key,
            Account::ChatGpt { .. } => How::Plan,
            Account::Subscription { .. } => How::Subscription,
            Account::AgentPlatform { .. } => How::AgentPlatform,
        };
        self.add_profile_on(worker, window, cx);
        if let Some(adding) = self.adding() {
            adding.harness = shared.harness;
            adding.how = how;
            (adding.picked, adding.again) = (true, Some(profile));
        }
        self.begin(window, cx);
    }

    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(adding) = self.adding() else { return };
        let (worker, harness) = (adding.worker, adding.harness);
        let hub = self.hub.read(cx);
        let info = hub.index.workers.get(&worker);
        if info.is_some_and(|info| presence(info, harness) != Presence::Here) {
            return self.install_agent(cx);
        }
        let Some(adding) = self.adding() else { return };
        if let How::Here(at) = adding.how {
            if let Some(account) = adding.here.get(at).cloned() {
                self.found_account(account, window, cx);
                cx.notify();
            }
            return;
        }
        if adding.how == How::Plan {
            return self.continue_with_chatgpt(window, cx);
        }
        if adding.how == How::AgentPlatform {
            return self.ask_for_a_cloud(window, cx);
        }
        if adding.how == How::Key {
            adding.stage = Stage::Key;
            let starts = match harness {
                Harness::ClaudeCode | Harness::Codex => "sk-…",
                Harness::Antigravity => "AIza…",
            };
            let field = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(starts));
            listen(&field, window, cx);
            field.update(cx, |field, cx| field.focus(window, cx));
            if let Some(setup) = &mut self.setup {
                setup.field = field;
            }
            return cx.notify();
        }
        adding.stage = Stage::Handoff(None);
        let field = cx.new(|cx| InputState::new(window, cx));
        listen(&field, window, cx);
        if let Some(setup) = &mut self.setup {
            (setup.field, setup.trouble) = (field, None);
        }
        self.hand_off(
            Site::of(harness),
            worker,
            window,
            cx,
            |shell, handoff, cx| match (handoff, shell.adding()) {
                (Ok(handoff), Some(adding)) => adding.stage = Stage::Handoff(Some(handoff)),
                (Ok(handoff), None) => handoff.close(cx),
                (Err(error), _) => shell.profile_failed(Stage::Kind, error, cx),
            },
            |shell, complaint, window, cx| shell.look_who(complaint, window, cx),
        );
    }

    fn ask_for_a_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.adding().and_then(|adding| adding.again);
        let state = &self.hub.read(cx).index.state;
        let before = again.and_then(|id| state.profiles.get(&id));
        let (project, location) = match before.map(|profile| &profile.account) {
            Some(Account::AgentPlatform { project, location }) => {
                (project.clone(), location.clone())
            }
            _ => Default::default(),
        };
        let mut ask = |usual: &'static str, value: String| {
            let field = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(usual)
                    .default_value(value)
            });
            listen(&field, window, cx);
            field
        };
        let (project, location) = (ask("my-project", project), ask(EVERYWHERE, location));
        project.update(cx, |field, cx| field.focus(window, cx));
        if let Some(setup) = &mut self.setup {
            (setup.field, setup.trouble) = (project, None);
        }
        if let Some(adding) = self.adding() {
            adding.stage = Stage::AgentPlatform { location };
        }
        cx.notify();
    }

    fn try_account(
        &mut self,
        asked: Asked<FoundAccount>,
        back: Stage,
        another: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let again = self.adding().and_then(|adding| adding.again);
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, account, window, cx| match (account, again) {
                (Err(error), _) => shell.profile_failed(back, error, cx),
                (Ok(account), Some(id)) => {
                    let profile = shell.hub.read(cx).index.state.profiles.get(&id).cloned();
                    let right = profile
                        .as_ref()
                        .is_some_and(|p| p.account.is(&account.account));
                    let name = profile.map(|profile| profile.name).unwrap_or_default();
                    if right {
                        shell.use_profile(Some(id), format!("Signed in to {name}"), window, cx);
                    } else {
                        let error = format!("That's another {another}, not the one {name} uses.");
                        shell.profile_failed(back, error, cx);
                    }
                }
                (Ok(account), None) => shell.found_account(account, window, cx),
            },
        );
    }

    fn install_agent(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Installing;
        let (worker, harness) = (adding.worker, adding.harness);
        let asked = link.ask_worker::<()>(worker, WorkerCommand::UseAgent { harness, on: true });
        self.hub.update(cx, |hub, cx| hub.report(asked, cx));
        cx.notify();
    }

    pub fn agent_installed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Checking;
        let (worker, harness, again) = (adding.worker, adding.harness, adding.again);
        if adding.how != How::Subscription {
            return self.begin(window, cx);
        }
        let asked = link.ask_worker::<Vec<FoundAccount>>(worker, WorkerCommand::FindAccounts);
        self.ask_either(asked, window, cx, move |shell, found, window, cx| {
            let mut found = found.unwrap_or_default();
            let state = &shell.hub.read(cx).index.state;
            if let Some(profile) = again.and_then(|id| state.profiles.get(&id)) {
                let is_it = |found: &FoundAccount| {
                    found.harness == harness && found.account.is(&profile.account)
                };
                if found.iter().any(is_it) {
                    let said = format!("Signed in to {}", profile.name);
                    return shell.use_profile(again, said, window, cx);
                }
                return shell.begin(window, cx);
            }
            found.retain(|account| is_new(account, state));
            let Some(adding) = shell.adding() else { return };
            let own = found.iter().position(|account| account.harness == harness);
            adding.here = found;
            match own {
                Some(at) => {
                    (adding.how, adding.stage) = (How::Here(at), Stage::Kind);
                }
                None => shell.begin(window, cx),
            }
        });
        cx.notify();
    }

    fn continue_with_chatgpt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        let again = adding.again;
        let waiting = cx.spawn_in(window, async move |shell, cx| {
            let say = |error: meh_link::client::ClientError| error.to_string();
            let lost = |error: std::io::Error| format!("couldn't wait for your browser: {error}");
            let work = async {
                let door = link.run(async { Ok(Door::open().await) }).await;
                let door = door.map_err(say)?.map_err(lost)?;
                let started = link.begin_chatgpt(door.redirect(), again).await;
                let page = started.map_err(say)?.url;
                let _ = shell.update_in(cx, |shell, _, cx| {
                    cx.open_url(&page);
                    if let Some(Adding {
                        stage: Stage::Browser { url, .. },
                        ..
                    }) = shell.adding()
                    {
                        *url = Some(page);
                    }
                    cx.notify();
                });
                let back = link.run(async { Ok(door.wait().await) }).await;
                back.map_err(say)?.map_err(lost)
            };
            let back = work.await;
            let _ = shell.update_in(cx, |shell, window, cx| match back {
                Ok(back) => shell.back_from_chatgpt(back, window, cx),
                Err(error) => shell.profile_failed(Stage::Kind, error, cx),
            });
        });
        adding.stage = Stage::Browser {
            url: None,
            _waiting: waiting,
        };
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:…"));
        listen(&field, window, cx);
        if let Some(setup) = &mut self.setup {
            (setup.field, setup.trouble) = (field, None);
        }
        cx.notify();
    }

    fn back_from_chatgpt(&mut self, back: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Checking;
        let (worker, again) = (adding.worker, adding.again);
        let asked = link.finish_chatgpt(back, worker);
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, account, window, cx| match (account, again) {
                (Err(error), _) => shell.profile_failed(Stage::Kind, error, cx),
                (Ok(_), Some(id)) => {
                    let profile = shell.hub.read(cx).index.state.profiles.get(&id);
                    let name = profile.map(|profile| profile.name.clone());
                    let said = format!("Signed in to {}", name.unwrap_or_default());
                    shell.use_profile(Some(id), said, window, cx);
                }
                (Ok(account), None) => shell.found_account(account, window, cx),
            },
        );
        cx.notify();
    }

    fn profile_failed(&mut self, back: Stage, error: String, cx: &mut Context<Self>) {
        if let Some(adding) = self.adding() {
            adding.stage = back;
        }
        if let Some(setup) = &mut self.setup {
            (setup.waiting, setup.trouble) = (false, Some(error));
        }
        cx.notify();
    }

    fn look_who(&mut self, complaint: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Checking;
        let (worker, harness, again) = (adding.worker, adding.harness, adding.again);
        let asked = link.ask_worker::<Vec<FoundAccount>>(worker, WorkerCommand::FindAccounts);
        self.ask_either(asked, window, cx, move |shell, found, window, cx| {
            let found = match found {
                Ok(found) => found,
                Err(error) => return shell.profile_failed(Stage::Kind, error, cx),
            };
            let state = &shell.hub.read(cx).index.state;
            let mut mine = found.into_iter().filter(|account| account.harness == harness);
            if let Some(profile) = again.and_then(|id| state.profiles.get(&id)) {
                let (wanted, name) = (profile.account.clone(), profile.name.clone());
                return if mine.any(|account| account.account.is(&wanted)) {
                    shell.use_profile(again, format!("Signed in to {name}"), window, cx);
                } else if let Some(complaint) = complaint {
                    shell.profile_failed(Stage::Kind, complaint, cx);
                } else {
                    let who = words::account(harness, &wanted);
                    shell.profile_failed(Stage::Kind, format!("That didn't sign in as {who}, which is the account {name} uses."), cx);
                };
            }
            let known = |account: &FoundAccount| {
                state.profiles.values().any(|p| p.harness == harness && p.account.is(&account.account))
            };
            match mine.find(|account| !known(account)) {
                Some(account) => shell.found_account(account, window, cx),
                None => shell.profile_failed(
                    Stage::Kind,
                    complaint.unwrap_or_else(|| "No new account signed in. If it was one you already have, there's a profile for it.".into()),
                    cx,
                ),
            }
        });
        cx.notify();
    }

    fn found_account(
        &mut self,
        account: FoundAccount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let name = setup::name_for(account.harness, &account.account, state);
        let device = self.setup.as_ref().and_then(|setup| match &setup.step {
            Step::Profile(adding) => state.devices.get(&adding.worker),
            _ => None,
        });
        let runs_on = device.filter(|device| device.reserved).and_then(|device| {
            let asked = match &self.composer.start.on {
                Some(Where::Tag { tag }) if device.tags.contains(tag) => Some(tag),
                _ => None,
            };
            asked.or(device.tags.first()).cloned()
        });
        let choice = account.models.iter().find(|model| model.is_default);
        let choice = choice.map(|model| ModelChoice {
            model: model.id.clone(),
            effort: model.default_effort.clone(),
        });
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(name.clone()));
        listen(&field, window, cx);
        if let Some(setup) = &mut self.setup {
            (setup.field, setup.waiting) = (field, false);
        }
        if let Some(adding) = self.adding() {
            let allowed = adding.from.into_iter().collect();
            adding.stage = Stage::Where {
                account,
                allowed,
                runs_on,
                choice,
                name,
            };
        }
    }

    pub fn profile_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self
            .setup
            .as_ref()
            .map(|setup| setup.field.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        match &adding.stage {
            Stage::Kind => self.begin(window, cx),
            Stage::Browser { .. } if !typed.is_empty() => self.back_from_chatgpt(typed, window, cx),
            Stage::Key if typed.is_empty() => {}
            Stage::Key => {
                let (worker, harness) = (adding.worker, adding.harness);
                let key = WorkerCommand::SetKey {
                    harness,
                    key: typed,
                };
                let asked = link.ask_worker::<FoundAccount>(worker, key);
                self.try_account(asked, Stage::Key, "key", window, cx);
            }
            Stage::AgentPlatform { .. } if typed.is_empty() => {}
            Stage::AgentPlatform { location } => {
                let (worker, location) = (adding.worker, location.clone());
                let place = location.read(cx).value().trim().to_owned();
                let place = Some(place).filter(|place| !place.is_empty());
                let cloud = WorkerCommand::UseAgentPlatform {
                    project: typed,
                    location: place.unwrap_or_else(|| EVERYWHERE.to_owned()),
                };
                let asked = link.ask_worker::<FoundAccount>(worker, cloud);
                let back = Stage::AgentPlatform { location };
                self.try_account(asked, back, "project", window, cx);
            }
            Stage::Where {
                account,
                allowed,
                runs_on,
                choice,
                name,
            } => {
                let (account, allowed, runs_on, choice) = (
                    account.clone(),
                    allowed.clone(),
                    runs_on.clone(),
                    choice.clone(),
                );
                let name = if typed.is_empty() {
                    name.clone()
                } else {
                    typed.clone()
                };
                let state = &self.hub.read(cx).index.state;
                let (id, mut ops) = setup::profile_for(&account, state);
                if !typed.is_empty() {
                    ops.push(Op::ProfileName {
                        id,
                        name: typed.clone(),
                    });
                }
                if runs_on.is_some() {
                    ops.push(Op::ProfileRunsOn { id, tag: runs_on });
                }
                if choice.is_some() {
                    ops.push(Op::ProfileChoice { id, choice });
                }
                let lists = |project: &ProjectId| {
                    state
                        .projects
                        .get(project)
                        .is_some_and(|p| !p.allowed.is_empty())
                };
                ops.extend(
                    allowed
                        .into_iter()
                        .filter(lists)
                        .map(|project| Op::ProjectAllows {
                            id: project,
                            profile: id,
                            allowed: true,
                        }),
                );
                self.know_models(id, account.models, cx);
                let asked = link.change(ops);
                self.ask(asked, window, cx, move |shell, (), window, cx| {
                    shell.use_profile(Some(id), format!("Added {name}"), window, cx);
                });
            }
            Stage::Handoff(_) => self.send_code(&typed, cx),
            Stage::Browser { .. } | Stage::Checking | Stage::Installing => {}
        }
        cx.notify();
    }

    fn use_profile(
        &mut self,
        id: Option<ProfileId>,
        said: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_setup(window, cx);
        if matches!(self.at, At::New(_)) && id.is_some() {
            self.composer.start.profile = id;
            self.composer.choice = None;
        }
        self.toast(said, None, cx);
    }

    pub fn render_add_profile(&self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(Setup {
            step: Step::Profile(adding),
            field: typed,
            waiting,
            ..
        }) = &self.setup
        else {
            return vec![];
        };
        let name = self.hub.read(cx).device_name(adding.worker);
        let agent = agent_name(adding.harness);
        match &adding.stage {
            Stage::Kind => self.render_kind(adding, &name, cx),
            Stage::Installing => {
                let agent = adding.harness.name();
                let info = self.hub.read(cx).index.workers.get(&adding.worker);
                let why = info.into_iter().flat_map(|info| &info.problems);
                let why = why.filter(|why| why.starts_with(agent));
                let mut content =
                    vec![heading(format!("Installing {agent} on {name}")).into_any_element()];
                content.extend(why.map(|why| failed(why.clone(), cx)));
                content.push(busy("meh only installs agents you use. This can take a minute.", cx));
                content.push(self.foot(None, vec![], cx));
                content
            }
            Stage::Key => vec![
                heading(format!("Add an API key for {agent}")).into_any_element(),
                field("API key", typed, cx),
                text(format!("{name} checks that it works. Your gateway keeps it for all your devices, and it can't be read back."), cx)
                    .into_any_element(),
                self.foot(
                    None,
                    vec![self.next_button(
                        if *waiting { "Checking it" } else { "Add this key" },
                        !typed.read(cx).value().is_empty(),
                        cx,
                    )],
                    cx,
                ),
            ],
            Stage::AgentPlatform { location } => vec![
                heading("Use Agent Platform").into_any_element(),
                field("Google Cloud project", typed, cx),
                field("Location", location, cx),
                text(format!("{name} signs in with the login gcloud keeps on it. Google bills the project for what you use."), cx)
                    .into_any_element(),
                self.foot(
                    None,
                    vec![self.next_button(
                        if *waiting { "Checking it" } else { "Continue" },
                        !typed.read(cx).value().is_empty(),
                        cx,
                    )],
                    cx,
                ),
            ],
            Stage::Browser { url, .. } => {
                let mut content = vec![heading("Continue with ChatGPT").into_any_element()];
                let Some(url) = url.clone() else {
                    content.push(busy("Opening your browser", cx));
                    content.push(self.foot(None, vec![], cx));
                    return content;
                };
                content.push(
                    text("Sign in on the page that just opened in your browser. meh carries on by itself when you're done.", cx)
                        .into_any_element(),
                );
                content.push(field(
                    "If the last page won't load, paste its address here",
                    typed,
                    cx,
                ));
                let open = ui::button("open-chatgpt", "Open it again", Weight::Plain, cx)
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                    .into_any_element();
                let ready = !typed.read(cx).value().trim().is_empty();
                let next = self.next_button("Continue", ready, cx);
                content.push(self.foot(None, vec![open, next], cx));
                content
            }
            Stage::Handoff(handoff) => {
                let mut content =
                    vec![heading(format!("Sign in to {agent} on {name}")).into_any_element()];
                content.extend(self.render_handoff(handoff.as_ref(), cx));
                content
            }
            Stage::Checking if adding.how == How::Plan => vec![
                heading("Continue with ChatGPT").into_any_element(),
                busy("Checking what your plan has", cx),
                self.foot(None, vec![], cx),
            ],
            Stage::Checking => vec![
                heading(format!("Sign in to {agent} on {name}")).into_any_element(),
                busy("Checking who's signed in", cx),
                self.foot(None, vec![], cx),
            ],
            Stage::Where {
                account,
                allowed,
                runs_on,
                choice,
                ..
            } => self.render_where(account, allowed, runs_on.as_ref(), choice.as_ref(), typed, cx),
        }
    }

    fn render_kind(&self, adding: &Adding, name: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let agents = Harness::ALL.map(|harness| {
            let on = adding.harness == harness;
            let agent = harness.name();
            div()
                .id(words::tile(harness))
                .role(Role::RadioButton)
                .named(agent)
                .tab_index(0)
                .flex()
                .flex_col()
                .gap(px(10.))
                .w(px(148.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(if on { look.text } else { look.line })
                .cursor_pointer()
                .hover(|style| style.bg(look.raise))
                .focus_visible(|style| style.border_color(look.focus))
                .child(
                    ui::tile(harness, &look)
                        .size(px(28.))
                        .rounded(px(6.))
                        .text_size(px(12.)),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if on { look.text } else { look.quiet })
                        .child(agent),
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(adding) = shell.adding() {
                        adding.picked &= !matches!(adding.how, How::Here(_));
                        adding.harness = harness;
                        adding.suggest();
                    }
                    cx.notify();
                }))
        });
        let (plans, keys) = match adding.harness {
            Harness::ClaudeCode => (
                "Pro, Max, Team or Enterprise. Signs in with Claude.",
                "For every device. Billed per use to your Console account.",
            ),
            Harness::Codex => (
                "One device at a time. Shows how much of your plan is left.",
                "For every device. Billed per use to your OpenAI account.",
            ),
            Harness::Antigravity => (
                "Google has said that using one outside its own apps risks a suspension. The other two don't.",
                "For every device. Billed per use by Google.",
            ),
        };
        let choose = |how: How| {
            cx.listener(
                move |shell: &mut Self,
                      event: &ClickEvent,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
                    let Some(adding) = shell.adding() else { return };
                    if again(adding.how == how, event) {
                        return shell.setup_next(window, cx);
                    }
                    (adding.how, adding.picked) = (how, true);
                    cx.notify();
                },
            )
        };
        let here = adding.here.iter().enumerate();
        let mut kinds: Vec<_> = here
            .filter(|(_, account)| account.harness == adding.harness)
            .map(|(at, account)| {
                let how = How::Here(at);
                option(
                    ("signed-in", at),
                    &words::account(account.harness, &account.account),
                    &format!("Already signed in on {name}."),
                    adding.how == how,
                    cx,
                )
                .on_click(choose(how))
            })
            .collect();
        let codex = adding.harness == Harness::Codex;
        let another = match (adding.harness, kinds.is_empty()) {
            (Harness::Codex, _) => "Codex's own sign-in",
            (Harness::ClaudeCode, true) => "A subscription",
            (Harness::ClaudeCode, false) => "Another subscription",
            (Harness::Antigravity, _) => "A Google account",
        };
        if codex {
            let plan = option(
                "chatgpt",
                "Your ChatGPT plan",
                "Sign in once, for every device. ChatGPT doesn't tell meh how much is left.",
                adding.how == How::Plan,
                cx,
            );
            kinds.insert(0, plan.on_click(choose(How::Plan)));
        }
        kinds.push(
            option(
                "subscription",
                another,
                plans,
                adding.how == How::Subscription,
                cx,
            )
            .on_click(choose(How::Subscription)),
        );
        let google = adding.harness == Harness::Antigravity;
        let key = if google {
            "A Gemini API key"
        } else {
            "An API key"
        };
        kinds.push(
            option("api-key", key, keys, adding.how == How::Key, cx).on_click(choose(How::Key)),
        );
        if google {
            let cloud = option(
                "agent-platform",
                "Agent Platform",
                "Billed to a Google Cloud project, on devices gcloud is signed in on.",
                adding.how == How::AgentPlatform,
                cx,
            );
            kinds.push(cloud.on_click(choose(How::AgentPlatform)));
        }
        let why = match (self.at, &self.composer.start.on) {
            (At::New(_), Some(Where::Computer { .. })) => ", where this thread will run".to_owned(),
            (At::New(_), Some(Where::Tag { tag })) => {
                format!(", the {tag} device this thread would get")
            }
            (At::New(_), Some(Where::Anywhere)) => ", the device this thread would get".to_owned(),
            _ => String::new(),
        };
        let (about, next) = match adding.how {
            How::Here(_) => (format!("Uses the sign-in on {name}{why}."), "Continue"),
            How::Plan => (
                "Your gateway keeps the sign-in. Other devices only borrow it.".to_owned(),
                "Continue with ChatGPT",
            ),
            How::Subscription if google => (
                format!("A device has one Google account at a time. This signs in on {name}{why}."),
                "Sign in",
            ),
            How::AgentPlatform => (
                format!("Uses the Google Cloud login on {name}{why}."),
                "Continue",
            ),
            How::Subscription => (
                format!(
                    "Signs in on {name}{why}. Other devices sign in when you first use it there."
                ),
                "Sign in",
            ),
            How::Key => (
                "You type it once. Every device can use it.".to_owned(),
                "Continue",
            ),
        };
        vec![
            heading("Add a profile").into_any_element(),
            div().flex().gap(px(8.)).children(agents).into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(kinds)
                .into_any_element(),
            self.foot(
                Some(ui::quiet(about, cx).into_any_element()),
                vec![self.next_button(next, true, cx)],
                cx,
            ),
        ]
    }

    fn render_where(
        &self,
        account: &FoundAccount,
        allowed: &BTreeSet<ProjectId>,
        runs_on: Option<&String>,
        choice: Option<&ModelChoice>,
        name: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = look(cx);
        let state = &self.hub.read(cx).index.state;
        let from = self.setup.as_ref().and_then(|setup| match &setup.step {
            Step::Profile(adding) => adding.from,
            _ => None,
        });
        let models = words::count(account.models.len() as u64, "model");
        let (title, about) = match &account.account {
            Account::ApiKey { ends, organization } => (
                format!("The key ending in {ends} works"),
                match organization {
                    Some(name) => format!("It's {name}'s. {models} available."),
                    None => format!("{models} available."),
                },
            ),
            Account::ChatGpt { email, .. } => (
                match email {
                    Some(email) => format!("Signed in as {email}"),
                    None => "Signed in with ChatGPT".to_owned(),
                },
                format!(
                    "You're using your ChatGPT plan. What Codex uses on any of your devices counts \
                     towards it, and you can manage that in ChatGPT's settings. {models} available."
                ),
            ),
            Account::AgentPlatform { project, location } => (
                "Agent Platform works".to_owned(),
                format!("Google bills {project}, in {location}. {models} available."),
            ),
            Account::Subscription { email: None, plan }
                if account.harness == Harness::Antigravity =>
            {
                let plan = plan.as_ref().map(|plan| format!("{plan}. "));
                let about = format!("{}{models} available.", plan.unwrap_or_default());
                ("Signed in with Google".to_owned(), about)
            }
            Account::Subscription { email, plan } => {
                let only = |email: Option<String>| Account::Subscription {
                    email,
                    plan: plan.clone(),
                };
                let who = words::account(account.harness, &account.account);
                (
                    format!("Signed in as {}", email.clone().unwrap_or(who)),
                    match (plan, account.harness) {
                        (None, _) => format!("{models} available."),
                        (Some(_), harness) => {
                            let plan = words::account(harness, &only(None));
                            let maker = match harness {
                                Harness::ClaudeCode => "Claude ",
                                Harness::Codex | Harness::Antigravity => "",
                            };
                            format!("{maker}{plan}. {models} available.")
                        }
                    },
                )
            }
        };
        let rows = state
            .projects
            .iter()
            .enumerate()
            .map(|(at, (&id, project))| {
                let open = project.allowed.is_empty();
                let on = open || allowed.contains(&id);
                let detail = if Some(id) == from {
                    "where you started"
                } else if open {
                    "allows every profile"
                } else {
                    ""
                };
                div()
                    .id(("allow-row", at))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(30.))
                    .cursor_pointer()
                    .child(
                        ui::checkbox(("allow", at), format!("Allow in {}", project.name), on, cx)
                            .when(open, |box_| box_.opacity(0.5)),
                    )
                    .child(project.name.clone())
                    .child(
                        div()
                            .ml(px(-4.))
                            .text_color(look.faint)
                            .text_size(px(13.))
                            .child(detail),
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(Adding {
                            stage: Stage::Where { allowed, .. },
                            ..
                        }) = shell.adding()
                            && !allowed.remove(&id)
                        {
                            allowed.insert(id);
                        }
                        cx.notify();
                    }))
            });
        let labelled = |words: &'static str, control: Stateful<Div>| {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(ui::label(words, cx))
                .child(control)
                .into_any_element()
        };
        let place = runs_on.map_or_else(
            || "Any device".to_owned(),
            |tag| format!("Only {tag} devices"),
        );
        let place = ui::wide_select("profile-runs-on", place, &self.spots, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.show_where_menu(window, cx)));
        let model = choice.map(|choice| {
            let words = words::choice(choice, &account.models);
            ui::wide_select("profile-model", words, &self.spots, cx).on_click(
                cx.listener(|shell, _, window, cx| shell.show_first_model_menu(window, cx)),
            )
        });
        let mut content = vec![
            heading(title).into_any_element(),
            text(about, cx).mt(px(-8.)).into_any_element(),
            field("Name, only if you want one", name, cx),
            labelled("Runs on", place),
        ];
        content.extend(model.map(|model| labelled("Default model", model)));
        if !state.projects.is_empty() {
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(ui::label("Allowed in", cx))
                    .children(rows)
                    .into_any_element(),
            );
        }
        let next = self.next_button("Add profile", true, cx);
        content.push(self.foot(None, vec![next], cx));
        content
    }

    fn show_where_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tags = compose::all_tags(&self.hub.read(cx).index);
        let Some(Adding {
            stage: Stage::Where { runs_on: now, .. },
            ..
        }) = self.adding()
        else {
            return;
        };
        let now = now.clone();
        let line = |tag: Option<String>, words: String| Line {
            on: now == tag,
            ..Line::new(words, move |shell, _, _| {
                if let Some(Adding {
                    stage: Stage::Where { runs_on, .. },
                    ..
                }) = shell.adding()
                {
                    runs_on.clone_from(&tag);
                }
            })
        };
        let mut lines = vec![line(None, "Any device".into())];
        lines.extend(
            tags.into_iter()
                .map(|tag| line(Some(tag.clone()), format!("Only {tag} devices"))),
        );
        let at = self.spots.under("profile-runs-on");
        self.show_menu(at, lines, window, cx);
    }

    fn show_first_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Adding {
            stage:
                Stage::Where {
                    account,
                    choice: Some(now),
                    ..
                },
            ..
        }) = self.adding()
        else {
            return;
        };
        let (models, now) = (account.models.clone(), now.clone());
        let line = |new: ModelChoice, words: String, on: bool| Line {
            on,
            ..Line::new(words, move |shell, _, _| {
                if let Some(Adding {
                    stage: Stage::Where { choice, .. },
                    ..
                }) = shell.adding()
                {
                    *choice = Some(new.clone());
                }
            })
        };
        let mut lines = vec![];
        for model in &models {
            let new = ModelChoice {
                model: model.id.clone(),
                effort: model.effort(now.effort.as_deref()),
            };
            lines.push(line(new, model.name.clone(), model.id == now.model));
        }
        let efforts = models
            .iter()
            .find(|model| model.id == now.model)
            .map(|model| model.efforts.clone())
            .unwrap_or_default();
        if !efforts.is_empty() {
            lines.push(Line::default());
            lines.push(Line::heading("Effort"));
        }
        for effort in efforts {
            let on = now.effort.as_ref() == Some(&effort);
            let words = words::effort_name(&effort);
            let new = ModelChoice {
                model: now.model.clone(),
                effort: Some(effort),
            };
            lines.push(line(new, words, on));
        }
        let at = self.spots.under("profile-model");
        self.show_menu(at, lines, window, cx);
    }
}
