use crate::{
    handoff::{Handoff, Site},
    hub::Hub,
    look::look,
    names::Named as _,
    setup::{Setup, Step, again, busy, failed, field, listen, option, text},
    shell::{At, Shell, agent_name, heading},
    ui::{self, Weight},
};
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    browser::Door,
    compose::{Presence, presence},
    link::Asked,
    setup, words,
};
use meh_link::{
    api::{FoundAccount, WorkerCommand},
    place,
    shared::{Op, Profile, State, Where},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
};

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
            (At::New(project), Some(on)) => place::sign_in_at(&hub.index, project, on),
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
        let Some(link) = self.link(cx) else { return };
        let from = self.adding().and_then(|adding| adding.from);
        let state = &self.hub.read(cx).index.state;
        let name = setup::name_for(account.harness, &account.account, state);
        let (id, mut ops) = setup::profile_for(&account, state);
        let group = from.and_then(|project| state.projects.get(&project)?.group.clone());
        if !ops.is_empty() && group.is_some() {
            ops.push(Op::ProfileGroup { id, group });
        }
        self.know_models(id, account.models, cx);
        if let Some(adding) = self.adding() {
            adding.stage = Stage::Checking;
        }
        let asked = link.change(ops);
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, added, window, cx| match added {
                Ok(()) => shell.use_profile(Some(id), format!("Added {name}"), window, cx),
                Err(error) => shell.profile_failed(Stage::Kind, error, cx),
            },
        );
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
}
