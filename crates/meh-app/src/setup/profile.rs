use crate::{
    hub::Hub,
    look::look,
    rows::{Row, group, segment, segments},
    setup::{
        Setup, Step,
        handoff::{Handoff, Site},
        listen,
    },
    shell::{At, Shell},
    ui::{self, Weight, busy, failed, field, text},
};
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    browser::Door,
    compose::{Presence, presence},
    link::Asked,
    setup, words,
};
use meh_link::{
    api::{FoundAccount, Hidden, WorkerCommand},
    place,
    shared::{Op, Profile, State},
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};

const EVERYWHERE: &str = "global";
const NOWHERE: &str = "None of your devices is online, so there's nowhere to sign in.";

pub struct Adding {
    worker: DeviceId,
    harness: Harness,
    how: How,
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

    pub fn is_choosing(&self) -> bool {
        matches!(self.stage, Stage::Kind) && self.again.is_none()
    }

    pub fn is_getting_a_page(&self) -> bool {
        match &self.stage {
            Stage::Handoff(handoff) => !handoff.as_ref().is_some_and(Handoff::has_page),
            _ => false,
        }
    }

    pub fn has_its_agent(&self, hub: &Hub) -> bool {
        let info = hub.index.workers.get(&self.worker);
        matches!(self.stage, Stage::Installing)
            && info.is_some_and(|info| presence(info, self.harness) == Presence::Here)
    }

    fn new(worker: DeviceId, harness: Harness) -> Self {
        Self {
            worker,
            harness,
            how: How::Subscription,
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
            (At::New(Some(project)), Some(on)) => place::sign_in_at(&hub.index, project, on),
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
            None => self.toast(NOWHERE, None, cx),
        }
    }

    pub fn add_profile_on(
        &mut self,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let group = match self.at {
            At::New(Some(project)) => index.state.projects.get(&project),
            _ => None,
        }
        .and_then(|project| project.group.clone());
        let info = index.workers.get(&worker);
        let used = info.and_then(|info| {
            Harness::ALL
                .into_iter()
                .find(|harness| presence(info, *harness) == Presence::Here)
        });
        let adding = Adding::new(worker, used.unwrap_or(Harness::ClaudeCode));
        self.setup = Some(Setup::profile(adding, group, window, cx));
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
            }
            cx.notify();
        });
    }

    pub fn sign_in_to(&mut self, profile: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let could = |id: &DeviceId| {
            place::could_use(&index.state, *id, profile)
                && index.workers.get(id).is_some_and(|info| info.online)
        };
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let worker = self
            .worker(cx)
            .or(gateway.filter(could))
            .or_else(|| index.workers.keys().copied().find(could));
        match worker {
            Some(worker) => self.sign_in_on(worker, profile, window, cx),
            None => self.toast(NOWHERE, None, cx),
        }
    }

    pub fn sign_in_on(
        &mut self,
        worker: DeviceId,
        profile: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            Account::OnDevice { .. } => return self.look_on_device(worker, shared, window, cx),
        };
        self.add_profile_on(worker, window, cx);
        if let Some(adding) = self.adding() {
            adding.harness = shared.harness;
            (adding.how, adding.again) = (how, Some(profile));
        }
        self.begin(window, cx);
    }

    fn look_on_device(
        &mut self,
        worker: DeviceId,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let on = self.hub.read(cx).device_name(worker);
        let asked = link.ask_worker::<Vec<FoundAccount>>(worker, WorkerCommand::FindAccounts);
        self.ask_either(asked, window, cx, move |shell, found, _, cx| {
            let is_it = |found: &FoundAccount| {
                found.harness == profile.harness && found.account.is(&profile.account)
            };
            let said = match found {
                Ok(found) if found.iter().any(is_it) => format!("{on} can use {}", profile.name),
                Ok(_) => {
                    let way = words::account(profile.harness, &profile.account);
                    let agent = profile.harness.name();
                    format!(
                        "{agent} on {on} isn't set up for {way}. Do that there, then try again."
                    )
                }
                Err(error) => error,
            };
            shell.toast(said, None, cx);
        });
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
                Harness::ClaudeCode => "sk-ant-…",
                Harness::Codex => "sk-…",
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
            let own = found.iter().find(|account| account.harness == harness);
            let own = own.cloned();
            adding.here = found;
            match own {
                Some(account) => shell.found_account(account, window, cx),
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
        let was_refused = adding
            .handoff()
            .is_some_and(|handoff| handoff.sent_a_code())
            && complaint
                .as_ref()
                .is_some_and(|words| words.contains("code"));
        adding.stage = Stage::Checking;
        let (worker, harness, again) = (adding.worker, adding.harness, adding.again);
        if was_refused {
            self.begin(window, cx);
            if let Some(setup) = &mut self.setup {
                let who = Site::of(harness).name();
                setup.trouble = Some(format!(
                    "{who} refused that code. Use the one from the page that just opened."
                ));
            }
            return;
        }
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
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let state = &self.hub.read(cx).index.state;
        let name = setup::name_for(account.harness, &account.account, state);
        let is_first_chatgpt = setup::is_first_chatgpt(&account.account, state);
        let (id, mut ops) = setup::profile_for(&account, state);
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
                Ok(()) => {
                    shell.use_profile(Some(id), format!("Added {name}"), window, cx);
                    if is_first_chatgpt {
                        shell.say_chatgpt_pays(window, cx);
                    }
                }
                Err(error) => shell.profile_failed(Stage::Kind, error, cx),
            },
        );
    }

    fn say_chatgpt_pays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hub.read(cx).prefs.knows_chatgpt_pays {
            return;
        }
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| prefs.knows_chatgpt_pays = true)
        });
        self.explain(
            "You're using your ChatGPT plan",
            "Threads with this profile use it. In ChatGPT's settings, you can see how much meh \
             has used and limit it.",
            ("Manage usage", words::CHATGPT_USAGE),
            window,
            cx,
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
            Stage::Kind if adding.again.is_none() => {}
            Stage::Kind => self.begin(window, cx),
            Stage::Browser { .. } if !typed.is_empty() => self.back_from_chatgpt(typed, window, cx),
            Stage::Key if typed.is_empty() => {}
            Stage::Key => {
                let (worker, harness) = (adding.worker, adding.harness);
                let key = WorkerCommand::SetKey {
                    harness,
                    key: Hidden(typed),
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
        let is_new = self.adding().is_some_and(|adding| adding.again.is_none());
        self.close_setup(window, cx);
        match (self.at, id) {
            (At::New(_), Some(_)) => {
                self.composer.start.profile = id;
                self.composer.choice = None;
            }
            (at, Some(id)) if is_new && at.page().is_some() => {
                return self.go(At::Profile(id), window, cx);
            }
            _ => {}
        }
        self.toast(said, None, cx);
    }

    fn pick_an_account_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handoff) = self.handoff() {
            handoff.close(cx);
        }
        if let Some(adding) = self.adding() {
            adding.stage = Stage::Kind;
        }
        if let Some(setup) = &mut self.setup {
            (setup.trouble, setup.waiting) = (None, false);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn render_add_profile(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let Some(Setup {
            step: Step::Profile(adding),
            field: typed,
            waiting,
            ..
        }) = &self.setup
        else {
            return Default::default();
        };
        let device = self.hub.read(cx).device_name(adding.worker);
        let agent = adding.harness.short_name();
        let ready = !typed.read(cx).value().trim().is_empty();
        let sign_in = format!("Sign in to {agent} on {device}");
        match &adding.stage {
            Stage::Kind if adding.again.is_some() => {
                let again = self.next_button("Try again", true, cx);
                (sign_in, vec![self.foot(None, vec![again], cx)])
            }
            Stage::Kind => (
                "Add a profile".into(),
                self.render_kind(adding, &device, cx),
            ),
            Stage::Installing => {
                let agent = adding.harness.name();
                let info = self.hub.read(cx).index.workers.get(&adding.worker);
                let why = info.into_iter().flat_map(|info| &info.problems);
                let why = why.filter(|why| why.starts_with(agent));
                let mut content: Vec<_> = why.map(|why| failed(why.clone(), cx)).collect();
                content.push(busy("This can take a minute", cx));
                content.push(self.foot(None, vec![], cx));
                (format!("Installing {agent} on {device}"), content)
            }
            Stage::Key => {
                let whose = match adding.harness {
                    Harness::ClaudeCode => "Claude",
                    Harness::Codex => "OpenAI",
                    Harness::Antigravity => "Gemini",
                };
                let article = if whose == "OpenAI" { "an" } else { "a" };
                let kept = "Your gateway keeps it for all your devices. It can't be read back.";
                let label = if *waiting { "Checking it" } else { "Add" };
                let next = self.next_button(label, ready, cx);
                let content = vec![
                    field("API key", typed, cx),
                    ui::quiet(kept, cx).mt(px(-10.)).into_any_element(),
                    self.foot(None, vec![next], cx),
                ];
                (format!("Add {article} {whose} API key"), content)
            }
            Stage::AgentPlatform { location } => {
                let how = format!("{device} signs in with the login gcloud keeps on it.");
                let label = if *waiting { "Checking it" } else { "Add" };
                let next = self.next_button(label, ready, cx);
                let content = vec![
                    field("Google Cloud project", typed, cx),
                    field("Location", location, cx),
                    ui::quiet(how, cx).mt(px(-10.)).into_any_element(),
                    self.foot(None, vec![next], cx),
                ];
                ("Use a Google Cloud project".into(), content)
            }
            Stage::Browser { url, .. } => {
                let title = "Sign in to ChatGPT".to_owned();
                let Some(url) = url.clone() else {
                    let opening = busy("Opening your browser", cx);
                    return (title, vec![opening, self.foot(None, vec![], cx)]);
                };
                let open = ui::button("open-chatgpt", "Open the page again", Weight::Quiet, cx)
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                    .into_any_element();
                let words = "Sign in on the page that just opened in your browser. meh carries on by itself when you're done.";
                let next = self.next_button("Continue", ready, cx);
                let content = vec![
                    text(words, cx).into_any_element(),
                    field(
                        "If the last page won't load, paste its address here",
                        typed,
                        cx,
                    ),
                    self.foot(Some(open), vec![next], cx),
                ];
                (title, content)
            }
            Stage::Handoff(handoff) => (sign_in, self.render_handoff(handoff.as_ref(), cx)),
            Stage::Checking if adding.how == How::Plan => {
                let checking = busy("Checking what your plan has", cx);
                (
                    "Sign in to ChatGPT".into(),
                    vec![checking, self.foot(None, vec![], cx)],
                )
            }
            Stage::Checking => {
                let checking = busy("Checking who's signed in", cx);
                (sign_in, vec![checking, self.foot(None, vec![], cx)])
            }
        }
    }

    pub fn back_to_accounts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Step::Profile(adding) = &self.setup.as_ref()?.step else {
            return None;
        };
        let can = adding.again.is_none() && !matches!(adding.stage, Stage::Kind);
        can.then(|| {
            ui::button("accounts", "Back", Weight::Quiet, cx)
                .h(px(28.))
                .px(px(10.))
                .on_click(
                    cx.listener(|shell, _, window, cx| shell.pick_an_account_again(window, cx)),
                )
                .into_any_element()
        })
    }

    fn render_kind(
        &self,
        adding: &Adding,
        device: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = adding.harness;
        let agents = Harness::ALL.map(|harness| {
            segment(harness.name(), harness.name(), now == harness, cx)
                .flex_row_reverse()
                .gap(px(8.))
                .child(ui::agent(harness, &look(cx)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(adding) = shell.adding() {
                        adding.harness = harness;
                    }
                    if let Some(setup) = &mut shell.setup {
                        setup.trouble = None;
                    }
                    cx.notify();
                }))
        });
        let mut ways: Vec<(How, String, String)> = vec![];
        for (at, account) in adding.here.iter().enumerate() {
            if account.harness == now {
                let who = words::account(now, &account.account);
                ways.push((How::Here(at), who, format!("Already signed in on {device}")));
            }
        }
        let mut offer = |how: How, name: &str, detail: &str| {
            ways.push((how, name.to_owned(), detail.to_owned()));
        };
        match now {
            Harness::ClaudeCode => {
                let plans = "Pro, Max, Team or Enterprise";
                offer(How::Subscription, "Claude subscription", plans);
                offer(How::Key, "API key", "Billed per use");
            }
            Harness::Codex => {
                offer(How::Plan, "ChatGPT plan", "");
                offer(How::Key, "API key", "Billed per use");
            }
            Harness::Antigravity => {
                let cloud = "Billed to the project, through gcloud";
                let risk = "Google may suspend accounts used outside its own apps";
                offer(How::Key, "Gemini API key", "Billed per use");
                offer(How::AgentPlatform, "Google Cloud project", cloud);
                offer(How::Subscription, "Google account", risk);
            }
        }
        let ways = ways
            .into_iter()
            .enumerate()
            .map(|(at, (how, name, detail))| {
                Row::new(name)
                    .detail(detail)
                    .opens(
                        ("way", at),
                        cx.listener(move |shell, _, window, cx| {
                            if let Some(adding) = shell.adding() {
                                adding.how = how;
                            }
                            if let Some(setup) = &mut shell.setup {
                                setup.trouble = None;
                            }
                            shell.begin(window, cx);
                        }),
                    )
                    .render(cx)
                    .min_h(px(52.))
            });
        let ways = group(ways.collect::<Vec<_>>());
        let mut content = vec![segments(agents, cx).self_start().into_any_element()];
        content.extend(self.group_of_new(cx));
        content.push(ways);
        content.push(self.foot(None, vec![], cx));
        content
    }
}
