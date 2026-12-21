use crate::{
    hub::Hub,
    look::look,
    rows::{Row, group, segment, segments},
    setup::{Setup, Step, handoff::Handoff, listen},
    shell::{At, Shell},
    ui::{self, Hangs as _, Weight, busy, failed, field, text},
};
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    harness::{By, CHATGPT, about},
    link::Asked,
    now_ms, words,
};
use meh_desktop::{browser::Door, setup};
use meh_link::{
    api::{
        Hidden,
        agents::{InstallAgent, Presence},
        profiles::{
            AddProfile, FinishAgentSignIn, FinishChatGptSignIn, GetAccounts, ProfileSource,
            SignedInAccount, StartChatGptSignIn,
        },
        sign_ins::SignInTo,
        todos::What,
    },
    place,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Account, Harness},
};

const EVERYWHERE: &str = "global";
const NOWHERE: &str = "None of your devices are online, so there's nowhere to sign in.";

pub struct Adding {
    worker: DeviceId,
    harness: Harness,
    how: How,
    here: Vec<SignedInAccount>,
    new: ProfileId,
    again: Option<ProfileId>,
    then: Vec<DeviceId>,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Here(usize),
    Signing(By),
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
        let its = hub.index.device(self.worker);
        matches!(self.stage, Stage::Installing) && its.presence(self.harness) == Presence::Here
    }

    fn new(worker: DeviceId, harness: Harness) -> Self {
        Self {
            worker,
            harness,
            how: How::Signing(By::Subscription),
            here: vec![],
            new: ProfileId::made_at(now_ms()),
            again: None,
            then: vec![],
            stage: Stage::Kind,
        }
    }

    fn profile(&self) -> ProfileId {
        self.again.unwrap_or(self.new)
    }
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
        let is_online = |id: &DeviceId, hub: &Hub| hub.index.device(*id).is_online();
        let hub = self.hub.read(cx);
        let here = match (self.at, &self.composer.start().on) {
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
            None => self.cant(NOWHERE, cx),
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
        let its = index.device(worker);
        let mut all = Harness::ALL.into_iter();
        let used = all.find(|harness| its.presence(*harness) == Presence::Here);
        let adding = Adding::new(worker, used.unwrap_or(Harness::ALL[0]));
        self.setup = Some(Setup::profile(adding, group, window, cx));
        self.over = None;
        self.let_go_of_page(cx);
        self.focus.focus(window, cx);
        cx.notify();
        let Some(link) = self.link(cx) else { return };
        let asked = link.ask(GetAccounts { device: worker });
        self.ask_either(asked, window, cx, move |shell, found, _, cx| {
            let mut found = found.unwrap_or_default();
            found.retain(|account| account.profiles.is_empty());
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
            place::could_use(&index.state, *id, profile) && index.device(*id).is_online()
        };
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let worker = self
            .worker(cx)
            .or(gateway.filter(could))
            .or_else(|| index.workers.keys().copied().find(could));
        match worker {
            Some(worker) => self.sign_in_on(worker, profile, window, cx),
            None => self.cant(NOWHERE, cx),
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
        let Some(how) = By::of(&shared.account) else {
            return self.look_on_device(worker, (profile, shared), window, cx);
        };
        self.add_profile_on(worker, window, cx);
        if let Some(adding) = self.adding() {
            adding.harness = shared.harness;
            (adding.how, adding.again) = (How::Signing(how), Some(profile));
        }
        self.begin(window, cx);
    }

    fn look_on_device(
        &mut self,
        worker: DeviceId,
        (id, profile): (ProfileId, Profile),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let on = self.hub.read(cx).device_name(worker);
        let asked = link.ask(GetAccounts { device: worker });
        self.ask_either(asked, window, cx, move |shell, found, _, cx| {
            let why = match found {
                Ok(found) if found.iter().any(|its| its.profiles.contains(&id)) => {
                    return shell.done_unseen(format!("{on} can use {}", profile.name), cx);
                }
                Ok(_) => {
                    let way = words::account(profile.harness, &profile.account);
                    let agent = profile.harness.name();
                    format!(
                        "{agent} on {on} isn't set up for {way}. Do that there, then try again."
                    )
                }
                Err(error) => error,
            };
            shell.failed(format!("{on} can't use {} yet", profile.name), &why, cx);
        });
    }

    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(adding) = self.adding() else { return };
        let (worker, harness) = (adding.worker, adding.harness);
        let hub = self.hub.read(cx);
        let is_known = hub.index.workers.contains_key(&worker);
        if is_known && hub.index.device(worker).presence(harness) != Presence::Here {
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
        if adding.how == How::Signing(By::Plan) {
            return self.continue_with_chatgpt(window, cx);
        }
        if adding.how == How::Signing(By::AgentPlatform) {
            return self.ask_for_a_cloud(window, cx);
        }
        if adding.how == How::Signing(By::Key) {
            adding.stage = Stage::Key;
            let starts = about(harness).key.starts;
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
            harness,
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

    fn asks_for_profile(
        &mut self,
        asked: Asked<ProfileId>,
        back: Stage,
        complaint: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, profile, window, cx| match profile {
                Ok(id) => shell.use_profile(id, window, cx),
                Err(error) => shell.profile_failed(back, complaint.unwrap_or(error), cx),
            },
        );
        cx.notify();
    }

    fn tries(
        &mut self,
        from: ProfileSource,
        back: Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let Some(id) = self.adding().map(|adding| adding.profile()) else {
            return;
        };
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let asked = link.ask(AddProfile { id, group, from });
        self.asks_for_profile(asked, back, None, window, cx);
    }

    fn install_agent(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Installing;
        let (worker, harness) = (adding.worker, adding.harness);
        let asked = link.ask(InstallAgent {
            device: worker,
            harness,
        });
        self.hub.update(cx, |hub, cx| {
            hub.report(asked, format!("Couldn't install {}", harness.name()), cx)
        });
        cx.notify();
    }

    pub fn agent_installed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Checking;
        let (worker, harness, again) = (adding.worker, adding.harness, adding.again);
        if adding.how != How::Signing(By::Subscription) {
            return self.begin(window, cx);
        }
        let asked = link.ask(GetAccounts { device: worker });
        self.ask_either(asked, window, cx, move |shell, found, window, cx| {
            let mut found = found.unwrap_or_default();
            if let Some(id) = again {
                if found.iter().any(|its| its.profiles.contains(&id)) {
                    return shell.use_profile(id, window, cx);
                }
                return shell.begin(window, cx);
            }
            found.retain(|account| account.profiles.is_empty());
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
                let started = link.ask(StartChatGptSignIn {
                    redirect: door.redirect(),
                    profile: again,
                });
                let started = started.await;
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
        let is_first = !setup::uses_chatgpt(&self.hub.read(cx).index.state);
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let Some(adding) = self.adding() else { return };
        adding.stage = Stage::Checking;
        let asked = link.ask(FinishChatGptSignIn {
            back: Hidden(back),
            device: adding.worker,
            profile: adding.profile(),
            group,
        });
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, profile, window, cx| match profile {
                Ok(id) => {
                    shell.use_profile(id, window, cx);
                    if is_first {
                        shell.say_chatgpt_pays(window, cx);
                    }
                }
                Err(error) => shell.profile_failed(Stage::Kind, error, cx),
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
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let Some(adding) = self.adding() else { return };
        let was_refused = adding
            .handoff()
            .is_some_and(|handoff| handoff.sent_a_code())
            && complaint
                .as_ref()
                .is_some_and(|words| words.contains("code"));
        adding.stage = Stage::Checking;
        let harness = adding.harness;
        let finish = FinishAgentSignIn {
            device: adding.worker,
            harness,
            profile: adding.profile(),
            group,
        };
        if was_refused {
            self.begin(window, cx);
            if let Some(setup) = &mut self.setup {
                let who = about(harness).site.name;
                setup.trouble = Some(format!(
                    "{who} refused that code. Use the one from the page that just opened."
                ));
            }
            return;
        }
        let asked = link.ask(finish);
        self.asks_for_profile(asked, Stage::Kind, complaint, window, cx);
    }

    fn found_account(
        &mut self,
        found: SignedInAccount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(adding) = self.adding() {
            adding.stage = Stage::Checking;
        }
        let SignedInAccount {
            harness, account, ..
        } = found;
        let from = ProfileSource::Found { harness, account };
        self.tries(from, Stage::Kind, window, cx);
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
            ("Manage usage", CHATGPT.page),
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
        if self.link(cx).is_none() {
            return;
        }
        let Some(adding) = self.adding() else { return };
        match &adding.stage {
            Stage::Kind if adding.again.is_none() => {}
            Stage::Kind => self.begin(window, cx),
            Stage::Browser { .. } if !typed.is_empty() => self.back_from_chatgpt(typed, window, cx),
            Stage::Key if typed.is_empty() => {}
            Stage::Key => {
                let from = ProfileSource::Key {
                    device: adding.worker,
                    harness: adding.harness,
                    key: Hidden(typed),
                };
                self.waits_for_an_answer();
                self.tries(from, Stage::Key, window, cx);
            }
            Stage::AgentPlatform { .. } if typed.is_empty() => {}
            Stage::AgentPlatform { location } => {
                let (worker, location) = (adding.worker, location.clone());
                let place = location.read(cx).value().trim().to_owned();
                let place = Some(place).filter(|place| !place.is_empty());
                let from = ProfileSource::Cloud {
                    device: worker,
                    project: typed,
                    location: place.unwrap_or_else(|| EVERYWHERE.to_owned()),
                };
                self.waits_for_an_answer();
                self.tries(from, Stage::AgentPlatform { location }, window, cx);
            }
            Stage::Handoff(_) => self.send_code(&typed, cx),
            Stage::Browser { .. } | Stage::Checking | Stage::Installing => {}
        }
        cx.notify();
    }

    fn waits_for_an_answer(&mut self) {
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
    }

    fn use_profile(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let adding = self.adding();
        let is_new = adding.as_ref().is_some_and(|adding| adding.again.is_none());
        let then = adding.map(|adding| std::mem::take(&mut adding.then));
        self.close_setup(window, cx);
        if self.signs_in_on_the_next(id, then.unwrap_or_default(), window, cx) {
            return;
        }
        match self.at {
            At::New(_) => self.pick_profile(id, window, cx),
            at if is_new && at.page().is_some() => {
                self.go(At::Profile(id), window, cx);
            }
            _ => {}
        }
    }

    pub fn then_signs_in_on(&mut self, devices: Vec<DeviceId>) {
        if let Some(adding) = self.adding() {
            adding.then = devices;
        }
    }

    fn signs_in_on_the_next(
        &mut self,
        profile: ProfileId,
        mut left: Vec<DeviceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let index = &self.hub.read(cx).index;
        let is_wanted = |id: DeviceId| {
            let to = SignInTo::Profile {
                profile,
                on: Some(id),
            };
            index.todos.iter().any(|its| its.what == What::SignIn(to))
        };
        left.retain(|id| is_wanted(*id) && index.device(*id).is_online());
        if left.is_empty() {
            return false;
        }
        let next = left.remove(0);
        self.sign_in_on(next, profile, window, cx);
        self.then_signs_in_on(left);
        true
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
                let its = self.hub.read(cx).index.device(adding.worker);
                let why = its.agent(adding.harness).map(|its| its.problems.clone());
                let why = why.into_iter().flatten();
                let mut content: Vec<_> = why.map(|why| failed(why, cx)).collect();
                content.push(busy("This can take a minute", cx));
                content.push(self.foot(None, vec![], cx));
                (format!("Installing {agent} on {device}"), content)
            }
            Stage::Key => {
                let kept = "Your gateway keeps it for all your devices. It can't be read back.";
                let label = if *waiting { "Checking it" } else { "Add" };
                let next = self.next_button(label, ready, cx);
                let content = vec![
                    field("API key", typed, cx),
                    ui::quiet(kept, cx).mt(px(-10.)).into_any_element(),
                    self.foot(None, vec![next], cx),
                ];
                (about(adding.harness).key.title.to_owned(), content)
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
                    .hangs_left()
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
                    .into_any_element();
                let words = "Sign in on the page that just opened in your browser. meh takes it from there.";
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
            Stage::Checking if adding.how == How::Signing(By::Plan) => {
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
        ways.extend(about(now).ways.iter().map(|way| {
            let (name, detail) = (way.name.to_owned(), way.detail.to_owned());
            (How::Signing(way.by), name, detail)
        }));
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
