mod agent;

use crate::{
    app_state::AppState,
    settings::Unfolded,
    setup::{Setup, Step, handoff::Handoff, listen, new_field, next_id},
    shell::{At, Shell},
    theme::look,
    ui::{self, Hangs as _, Tile, Weight, busy, failed, field, rows::CORNER, text},
    ui_inspector,
};
use agent::{SetsUp, could_sign_in_on};
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    billing_options::{self, KeyFrom},
    client_state::ClientState,
    formatting,
    harness::{BillingKind, CHATGPT, agent_icon, shown},
    link::Link,
    now_ms,
    oauth_callback::OAuthCallbackServer,
    provider_keys::{
        KEPT_BY_THE_GATEWAY, Provider, WHAT_MODELS_ARE_FOR, how_many_listed_on, how_many_on,
    },
    query::LiveQuery,
    sidebar::Page,
    sign_ins,
};
use meh_desktop::setup;
use meh_link::{
    api::{
        Hidden,
        agents::{InstallAgent, Presence},
        profiles::{
            AddProfile, AgentSignInIs, FinishChatGptSignIn, GetAccounts, ProfileSource,
            SignedInAccount, StartChatGptSignIn,
        },
        provider_keys::{
            EndProviderSignIn, FinishProviderSignIn, ProviderSignInIs, StartProviderSignIn,
        },
        sign_ins::SignInTo,
        todos::What,
    },
    placement,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, KeyId, ProfileId},
    profile::{Account, Harness},
};
use std::collections::{BTreeMap, BTreeSet};

const EVERYWHERE: &str = "global";
const NOWHERE: &str = "None of your devices are online, so there's nowhere to sign in.";

pub struct Adding {
    worker: DeviceId,
    harness: Harness,
    how: How,
    here: LiveQuery<GetAccounts>,
    new: ProfileId,
    again: Option<ProfileId>,
    then: Vec<DeviceId>,
    sets_up: Option<SetsUp>,
    tried: Option<Tried>,
    stage: Stage,
    at: u64,
}

struct Tried {
    whose: String,
    key: String,
    id: ProfileId,
}

#[derive(Clone, PartialEq)]
enum How {
    Here(SignedInAccount),
    Signing(BillingKind),
}

#[derive(Clone)]
struct ItsKey {
    its: Provider,
    name: Entity<InputState>,
    agents: BTreeSet<Harness>,
}

impl ItsKey {
    fn name(&self, cx: &App) -> Option<String> {
        let name = self.name.read(cx).value().trim().to_owned();
        Some(name).filter(|name| !name.is_empty())
    }

    fn lacks(&self, key: &str, cx: &App) -> Option<&'static str> {
        if self.its.has_one_already && self.name(cx).is_none() {
            return Some("Enter a name");
        }
        if key.is_empty() {
            return Some("Enter the key");
        }
        self.agents.is_empty().then_some("Pick an agent")
    }
}

struct ProviderOAuthFlow {
    its: Provider,
    key: Option<KeyId>,
    name: Entity<InputState>,
    agents: BTreeSet<Harness>,
    run: Option<u64>,
    url: Option<String>,
    code: Option<String>,
    stage: ProviderSignInIs,
    starting: bool,
    opened_browser: bool,
    seen_in_index: bool,
    waiting: Option<Task<()>>,
}

impl ProviderOAuthFlow {
    fn new(
        its: Provider,
        key: Option<KeyId>,
        name: Entity<InputState>,
        agents: BTreeSet<Harness>,
    ) -> Self {
        Self {
            its,
            key,
            name,
            agents,
            run: None,
            url: None,
            code: None,
            stage: ProviderSignInIs::Waiting,
            starting: false,
            opened_browser: false,
            seen_in_index: false,
            waiting: None,
        }
    }

    fn resets(&mut self) {
        self.run = None;
        self.url = None;
        self.code = None;
        self.stage = ProviderSignInIs::Waiting;
        self.starting = false;
        self.opened_browser = false;
        self.seen_in_index = false;
        self.waiting = None;
    }

    fn comes_back_to_redirect(&self) -> bool {
        self.run.is_some() && self.code.as_ref().is_some_and(String::is_empty)
    }

    fn name(&self, cx: &App) -> Option<String> {
        let name = self.name.read(cx).value().trim().to_owned();
        Some(name).filter(|name| !name.is_empty())
    }

    fn lacks(&self, cx: &App) -> Option<&'static str> {
        if self.key.is_some() {
            return None;
        }
        if self.its.has_one_already && self.name(cx).is_none() {
            return Some("Enter a name");
        }
        self.agents.is_empty().then_some("Pick an agent")
    }
}

enum Stage {
    SetUp,
    Devices,
    Kind,
    Keys,
    Provider(ItsKey),
    ProviderOAuth(ProviderOAuthFlow),
    Models(ProfileId),
    Installing,
    Key,
    AgentPlatform {
        location: Entity<InputState>,
    },
    Browser {
        url: Option<String>,
        _waiting: Task<()>,
    },
    Handoff(Handoff),
    Checking,
}

fn open_again(url: String, cx: &mut Context<Shell>) -> AnyElement {
    ui::button("open-page", "Open the page again", Weight::Quiet, cx)
        .hangs_left()
        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        .into_any_element()
}

impl Adding {
    pub fn handoff(&mut self) -> Option<&mut Handoff> {
        match &mut self.stage {
            Stage::Handoff(handoff) => Some(handoff),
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
        let is_choosing = matches!(
            self.stage,
            Stage::Kind | Stage::Keys | Stage::SetUp | Stage::Devices
        );
        is_choosing && self.again.is_none()
    }

    pub fn is_getting_a_page(&self) -> bool {
        match &self.stage {
            Stage::Handoff(its) => {
                matches!(
                    its.is(),
                    AgentSignInIs::Installing | AgentSignInIs::Starting
                )
            }
            _ => false,
        }
    }

    pub fn has_its_agent(&self, hub: &AppState) -> bool {
        let its = hub.index.device(self.worker);
        matches!(self.stage, Stage::Installing) && its.presence(self.harness) == Presence::Here
    }

    pub fn is_new(&self) -> bool {
        self.again.is_none()
    }

    pub fn has_added_it(&self) -> bool {
        matches!(self.stage, Stage::Models(_)) && self.sets_up.is_none()
    }

    fn new(board: &ClientState, worker: DeviceId, harness: Harness) -> Self {
        Self {
            worker,
            harness,
            how: How::Signing(BillingKind::Subscription),
            here: board.shows(GetAccounts { device: worker }),
            new: ProfileId::made_at(now_ms()),
            again: None,
            then: vec![],
            sets_up: None,
            tried: None,
            stage: Stage::Kind,
            at: next_id(),
        }
    }

    fn goes_to(&mut self, stage: Stage) {
        (self.stage, self.at) = (stage, next_id());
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

    pub fn add_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let is_online = |id: &DeviceId, hub: &AppState| hub.index.device(*id).is_online();
        let hub = self.hub.read(cx);
        let here = match (self.at, &self.composer.start().on) {
            (At::New(Some(project)), Some(on)) => placement::sign_in_at(&hub.index, project, on),
            _ => self.worker(cx),
        };
        let runs_one = |id: &DeviceId| {
            let mut all = hub.index.state.agents();
            is_online(id, hub) && all.any(|agent| placement::runs_agent(&hub.index, *id, agent))
        };
        let all = || hub.index.workers.keys().copied();
        let worker = here.or(gateway).filter(runs_one);
        let worker = worker
            .or_else(|| all().find(runs_one))
            .or_else(|| all().find(|id| is_online(id, hub)));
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
            At::New(Some(target)) => index.state.group_of(target).cloned().flatten(),
            _ => None,
        };
        let its = index.device(worker);
        let used = |harness: &Harness| its.presence(*harness) == Presence::Here;
        let on = index.state.agents();
        let on = on.filter(|agent| placement::runs_agent(index, worker, *agent));
        let on: Vec<_> = on.collect();
        let first = on.iter().copied().find(used);
        let Some(first) = first.or_else(|| on.first().copied()) else {
            return self.go(At::Settings(Page::Extensions), window, cx);
        };
        let adding = Adding::new(&self.hub.read(cx).board, worker, first);
        self.setup = Some(Setup::profile(adding, group, window, cx));
        self.leave_over(window, cx);
        self.let_go_of_page(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn sign_in_to(&mut self, profile: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let its = index.state.profiles.get(&profile).cloned();
        if let Some(its) = its.as_ref()
            && its.account.is_oauth_provider()
        {
            return self.sign_in_to_oauth_provider(profile, its, window, cx);
        }
        if its.is_some_and(|its| its.account.provider_key().is_some()) {
            return self.ask_for_another_key(profile, window, cx);
        }
        let could = |id: &DeviceId| {
            placement::could_run(index, *id, profile) && index.device(*id).is_online()
        };
        let gateway = self.link(cx).map(|link| link.paired().gateway);
        let worker = self
            .worker(cx)
            .filter(could)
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
        if shared.account.is_oauth_provider() {
            return self.sign_in_to_oauth_provider(profile, &shared, window, cx);
        }
        if shared.account.provider_key().is_some() {
            return self.ask_for_another_key(profile, window, cx);
        }
        let Some(how) = BillingKind::of(&shared.account) else {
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
                Ok(found) if sign_ins::is_set_up(id, &found) => {
                    return shell.done_unseen(format!("{on} can use {}", profile.name), cx);
                }
                Ok(_) => sign_ins::not_set_up(&shell.hub.read(cx).index, &profile, worker),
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
        let has_it = !is_known || hub.index.device(worker).presence(harness) == Presence::Here;
        let Some(adding) = self.adding() else { return };
        if !has_it && adding.how != How::Signing(BillingKind::Subscription) {
            return self.install_agent(window, cx);
        }
        if let How::Here(account) = adding.how.clone() {
            self.found_account(account, window, cx);
            return cx.notify();
        }
        if adding.how == How::Signing(BillingKind::Plan) {
            return self.continue_with_chatgpt(window, cx);
        }
        if adding.how == How::Signing(BillingKind::AgentPlatform) {
            return self.ask_for_a_cloud(window, cx);
        }
        if adding.how == How::Signing(BillingKind::Key) {
            adding.goes_to(Stage::Key);
            let starts = shown(&self.hub.read(cx).index.state, harness).key.starts;
            let field = secret_field(starts, window, cx);
            field.update(cx, |field, cx| field.focus(window, cx));
            if let Some(setup) = &mut self.setup {
                setup.field = field;
            }
            return cx.notify();
        }
        let profile = adding.profile();
        adding.goes_to(Stage::Handoff(Handoff::new(profile, harness)));
        let field = new_field("", window, cx);
        let group = self.setup.as_mut().and_then(|setup| {
            (setup.field, setup.trouble) = (field, None);
            setup.group.clone()
        });
        self.hand_off((profile, harness), worker, group, window, cx);
        cx.notify();
    }

    pub fn handoff_ended(
        &mut self,
        ended: Result<ProfileId, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ended {
            Ok(profile) => self.use_profile(profile, window, cx),
            Err(why) => self.goes_back_to(Stage::Kind, Some(why), cx),
        }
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
            adding.goes_to(Stage::AgentPlatform { location });
        }
        cx.notify();
    }

    fn tries(
        &mut self,
        from: ProfileSource,
        back: Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(adding) = self.adding() else { return };
        let (id, at) = (adding.id_for(&from), adding.at);
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let adds = AddProfile { id, group, from };
        self.does_then(adds, window, cx, move |shell, added, window, cx| {
            if !shell.is_still_at(at) {
                return added.map_or(Ok(()), |added| added.map(drop));
            }
            match added {
                Some(Ok(id)) if matches!(back, Stage::Provider(_)) => {
                    shell.picks_models(*id, window, cx);
                }
                Some(Ok(id)) => shell.use_profile(*id, window, cx),
                Some(Err(why)) => shell.goes_back_to(back, Some(why.words()), cx),
                None => shell.goes_back_to(back, None, cx),
            }
            Ok(())
        });
    }

    fn is_still_at(&mut self, at: u64) -> bool {
        self.adding().is_some_and(|adding| adding.at == at)
    }

    fn install_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(adding) = self.adding() else { return };
        adding.goes_to(Stage::Installing);
        let (device, harness, at) = (adding.worker, adding.harness, adding.at);
        let installs = InstallAgent {
            device,
            harness,
            again: false,
        };
        self.does_then(installs, window, cx, move |shell, asked, _, cx| {
            let is_waiting = shell.is_still_at(at);
            match asked {
                None if is_waiting => shell.goes_back_to(Stage::Kind, None, cx),
                None => {}
                Some(Err(why)) if is_waiting && !why.may_have_arrived => {
                    shell.goes_back_to(Stage::Kind, Some(why.words()), cx);
                }
                Some(asked) => return asked.map(drop),
            }
            Ok(())
        });
    }

    pub fn agent_installed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(adding) = self.adding() {
            adding.goes_to(Stage::Checking);
        }
        self.begin(window, cx);
    }

    fn continue_with_chatgpt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let hub = self.hub.clone();
        let Some(adding) = self.adding() else { return };
        let again = adding.again;
        let waiting = cx.spawn_in(window, async move |shell, cx| {
            let say = |error: meh_link::client::ClientError| error.to_string();
            let lost = |error: std::io::Error| format!("couldn't wait for your browser: {error}");
            let work = async {
                let door = link
                    .run(async { Ok(OAuthCallbackServer::open().await) })
                    .await;
                let door = door.map_err(say)?.map_err(lost)?;
                let starts = StartChatGptSignIn {
                    redirect: door.redirect(),
                    profile: again,
                };
                let doing = hub.update(cx, |hub, cx| hub.does(starts, cx));
                let started = doing.ended().await;
                doing.is_heard();
                let Some(started) = started else {
                    return Ok(None);
                };
                let page = started.map_err(|why| why.words())?.url.clone();
                let asked = page.clone();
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
                let back = link.run(async move { Ok(door.answer_to(&asked).await) });
                let back = back.while_its_wanted().await;
                back.map_err(say)?.map(Some).map_err(lost)
            };
            let back = work.await;
            let _ = shell.update_in(cx, |shell, window, cx| match back {
                Ok(Some(back)) => shell.back_from_chatgpt(back, window, cx),
                Ok(None) => shell.goes_back_to(Stage::Kind, None, cx),
                Err(error) => shell.goes_back_to(Stage::Kind, Some(error), cx),
            });
        });
        adding.goes_to(Stage::Browser {
            url: None,
            _waiting: waiting,
        });
        let field = new_field("http://127.0.0.1:…", window, cx);
        if let Some(setup) = &mut self.setup {
            (setup.field, setup.trouble) = (field, None);
        }
        cx.notify();
    }

    fn back_from_chatgpt(&mut self, back: String, window: &mut Window, cx: &mut Context<Self>) {
        let is_first = !setup::uses_chatgpt(&self.hub.read(cx).index.state);
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let Some(adding) = self.adding() else { return };
        adding.goes_to(Stage::Checking);
        let at = adding.at;
        let finishes = FinishChatGptSignIn {
            back: Hidden(back),
            device: adding.worker,
            profile: adding.profile(),
            group,
        };
        self.does_then(finishes, window, cx, move |shell, profile, window, cx| {
            if !shell.is_still_at(at) {
                return profile.map_or(Ok(()), |profile| profile.map(drop));
            }
            match profile {
                None => shell.goes_back_to(Stage::Kind, None, cx),
                Some(Ok(id)) => {
                    shell.use_profile(*id, window, cx);
                    if is_first {
                        shell.say_chatgpt_pays(window, cx);
                    }
                }
                Some(Err(why)) => shell.goes_back_to(Stage::Kind, Some(why.words()), cx),
            }
            Ok(())
        });
    }

    pub(super) fn asks_which_again(&mut self, cx: &mut Context<Self>) {
        self.goes_back_to(Stage::Kind, None, cx);
    }

    fn goes_back_to(&mut self, back: Stage, trouble: Option<String>, cx: &mut Context<Self>) {
        if let Some(adding) = self.adding() {
            adding.goes_to(adding.first_of(back));
        }
        if let Some(setup) = &mut self.setup {
            (setup.waiting, setup.trouble) = (false, trouble);
        }
        cx.notify();
    }

    fn found_account(
        &mut self,
        found: SignedInAccount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(adding) = self.adding() {
            adding.goes_to(Stage::Checking);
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
        let may_leave_models = self.may_leave_models(cx);
        let Some(adding) = self.adding() else { return };
        match &adding.stage {
            Stage::Kind | Stage::Keys if adding.again.is_none() => {}
            Stage::Devices => {}
            Stage::SetUp => self.goes_on_with_its_keys(window, cx),
            Stage::Models(_) if !may_leave_models => {}
            Stage::Models(id) => {
                let id = *id;
                self.use_profile(id, window, cx);
            }
            Stage::Provider(asked) => {
                let asked = asked.clone();
                if asked.lacks(&typed, cx).is_some() {
                    return;
                }
                let from = ProfileSource::Provider {
                    provider: asked.its.id.clone(),
                    key: Hidden(typed),
                    name: asked.name(cx),
                    agents: asked.agents.clone(),
                };
                self.waits_for_an_answer();
                self.tries(from, Stage::Provider(asked), window, cx);
            }
            Stage::ProviderOAuth(flow) => {
                if flow.comes_back_to_redirect() && !typed.is_empty() {
                    return self.back_from_provider(typed, window, cx);
                }
                if flow.run.is_some() || flow.starting {
                    return;
                }
                if flow.lacks(cx).is_some() {
                    return;
                }
                self.start_provider_oauth(window, cx);
            }
            Stage::Kind | Stage::Keys => self.begin(window, cx),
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
            Stage::Handoff(_) => self.send_code(typed, window, cx),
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
        if self.agent_being_set_up().is_some() {
            return self.waits_for_devices(cx);
        }
        let adding = self.adding();
        let is_new = adding.as_ref().is_some_and(|adding| adding.again.is_none());
        let then = adding.map(|adding| std::mem::take(&mut adding.then));
        self.close_setup(window, cx);
        if self.signs_in_on_the_next(id, then.unwrap_or_default(), window, cx) {
            return;
        }
        match self.at {
            At::New(_) => self.starts_with_added(id, window, cx),
            At::Thread(_) if self.space_to_start(cx).is_some() => {
                self.pick_profile(id, window, cx);
            }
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
        self.end_handoff(cx);
        self.end_provider_oauth(cx);
        if let Some(adding) = self.adding() {
            adding.goes_to(adding.first_of(match adding.stage {
                Stage::Provider(_) | Stage::Key => Stage::Keys,
                _ => Stage::Kind,
            }));
        }
        if let Some(setup) = &mut self.setup {
            (setup.trouble, setup.waiting) = (None, false);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn render_add_profile(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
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
            Stage::SetUp => self.render_set_up_agent(window, cx),
            Stage::Devices => self.render_where_it_installs(cx),
            Stage::Kind | Stage::Keys if adding.again.is_some() => {
                let again = self.next_button("Try again", true, cx);
                (sign_in, vec![self.foot(None, vec![again], cx)])
            }
            Stage::Kind => ("Add a profile".into(), self.render_kind(adding, window, cx)),
            Stage::Keys => (
                "Add an API key".into(),
                self.render_keys(adding, window, cx),
            ),
            Stage::Provider(asked) => (
                KeyFrom::Provider(asked.its.clone()).title(),
                self.render_provider(asked, cx),
            ),
            Stage::ProviderOAuth(flow) => (
                format!("Sign in to {}", flow.its.name),
                self.render_provider_oauth(flow, cx),
            ),
            Stage::Models(_) => self.render_pick_models(cx),
            Stage::Handoff(its) if *its.is() == AgentSignInIs::Installing => {
                self.render_installing(adding, &device, cx)
            }
            Stage::Installing => self.render_installing(adding, &device, cx),
            Stage::Key => {
                let label = if *waiting { "Checking it" } else { "Add" };
                let next = self.next_button(label, ready, cx);
                let content = vec![
                    field("API key", typed, cx),
                    kept_by_the_gateway(cx),
                    self.foot(None, vec![next], cx),
                ];
                (
                    KeyFrom::maker(&self.hub.read(cx).index.state, adding.harness).title(),
                    content,
                )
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
                (title, self.render_browser_sign_in(url, typed, cx))
            }
            Stage::Handoff(handoff) => (sign_in, self.render_handoff(handoff, cx)),
            Stage::Checking if adding.how == How::Signing(BillingKind::Plan) => {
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

    fn render_browser_sign_in(
        &self,
        url: String,
        typed: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ready = !typed.read(cx).value().trim().is_empty();
        let open = open_again(url, cx);
        let words =
            "Sign in on the page that just opened in your browser. meh takes it from there.";
        let next = self.next_button("Continue", ready, cx);
        vec![
            text(words, cx).into_any_element(),
            field(
                "If the last page won't load, paste its address here",
                typed,
                cx,
            ),
            self.foot(Some(open), vec![next], cx),
        ]
    }

    fn render_installing(
        &self,
        adding: &Adding,
        device: &str,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let agent = adding.harness.name();
        let its = self.hub.read(cx).index.device(adding.worker);
        let why = its.agent(adding.harness).map(|its| its.problems.clone());
        let why = why.into_iter().flatten();
        let mut content: Vec<_> = why.map(|why| failed(why, cx)).collect();
        content.push(busy("This can take a minute", cx));
        content.push(self.foot(None, vec![], cx));
        (format!("Installing {agent} on {device}"), content)
    }

    pub fn back_to_accounts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Step::Profile(adding) = &self.setup.as_ref()?.step else {
            return None;
        };
        let is_first = matches!(adding.stage, Stage::Kind | Stage::SetUp | Stage::Devices);
        let can = adding.is_new() && !is_first && !adding.has_added_it();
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
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let on = self.agents_that_run(adding, cx);
        let agents: Vec<_> = on.keys().copied().collect();
        let state = &self.hub.read(cx).index.state;
        let oauth_providers = billing_options::oauth_providers(state);
        let keys = billing_options::keys(state, &agents);
        let mut tiles = self.billing_tiles(adding, &on, cx);
        for (at, provider) in oauth_providers.into_iter().enumerate() {
            let (icon, name) = (provider.icon.clone(), provider.name.clone());
            let runs = billing_options::names(&provider.agents);
            let open = cx.listener(move |shell, _, window, cx| {
                shell.asks_for_provider_oauth(provider.clone(), window, cx);
            });
            tiles.push(Tile::new(("oauth-provider", at), icon, name, open).detail(runs));
        }
        if !keys.is_empty() {
            let open = cx.listener(|shell, _, _, cx| shell.shows(Stage::Keys, cx));
            let whose = billing_options::whose_keys(&keys, 2);
            tiles.push(Tile::new("keys", "key", "API key", open).detail(whose));
        }
        let mut content = vec![ui::tiles(tiles, &self.holes, window, cx)];
        content.extend(self.group_of_new(cx));
        content.push(self.foot(None, vec![], cx));
        content
    }

    fn billing_tiles(
        &self,
        adding: &Adding,
        on: &BTreeMap<Harness, DeviceId>,
        cx: &mut Context<Self>,
    ) -> Vec<Tile> {
        let state = &self.hub.read(cx).index.state;
        let agents: Vec<_> = on.keys().copied().collect();
        let device = self.hub.read(cx).device_name(adding.here.of().device);
        let here = adding.here.now().here().cloned().unwrap_or_default();
        let here = here.iter().filter(|its| its.profiles.is_empty());
        let here = here.filter(|its| on.contains_key(&its.harness));
        let here = here.map(|its| {
            let who = formatting::account(state, its.harness, &its.account);
            let agent = its.harness.name();
            let detail = match adding.sets_up {
                Some(_) => format!("Already signed in on {device}"),
                None => format!("{agent}, already signed in on {device}"),
            };
            (How::Here(its.clone()), its.harness, who, detail)
        });
        let plans = billing_options::plans(state, &agents)
            .into_iter()
            .map(|(agent, by, way)| {
                let detail = match adding.sets_up {
                    Some(_) => way.detail,
                    None => agent.name().to_owned(),
                };
                (How::Signing(by), agent, way.name, detail)
            });
        let options = here.chain(plans).enumerate();
        let tiles = options.map(|(at, (how, agent, name, detail))| {
            let worker = on[&agent];
            let is_wide = adding.sets_up.is_some() || matches!(how, How::Here(_));
            let begin = cx.listener(move |shell, _, window, cx| {
                shell.asks_for_the_agent(cx);
                if let Some(adding) = shell.adding() {
                    (adding.how, adding.harness, adding.worker) = (how.clone(), agent, worker);
                }
                shell.trouble_is_over();
                shell.begin(window, cx);
            });
            Tile::new(("billing-option", at), agent_icon(agent), name, begin)
                .detail(detail)
                .wide(is_wide)
        });
        tiles.collect()
    }

    fn agents_that_run(&self, adding: &Adding, cx: &App) -> BTreeMap<Harness, DeviceId> {
        let index = &self.hub.read(cx).index;
        let only = adding.sets_up.map(|its| its.agent);
        let is_there = |id: &DeviceId| match only {
            Some(agent) => could_sign_in_on(index, *id, agent),
            None => index.device(*id).is_online(),
        };
        let first = std::iter::once(adding.worker);
        let devices = first.chain(index.workers.keys().copied());
        let devices: Vec<_> = devices.filter(is_there).collect();
        let all = index.state.agents();
        let all = all.filter(|agent| only.is_none_or(|only| only == *agent));
        let all = all.filter_map(|agent| {
            let mut devices = devices.iter().copied();
            let on = devices.find(|id| placement::runs_agent(index, *id, agent))?;
            Some((agent, on))
        });
        all.collect()
    }

    fn render_keys(
        &self,
        adding: &Adding,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let on = self.agents_that_run(adding, cx);
        let agents: Vec<_> = on.keys().copied().collect();
        let keys = billing_options::keys(&self.hub.read(cx).index.state, &agents);
        let tiles = keys.into_iter().map(|from| {
            let device = match &from {
                KeyFrom::Maker(agent, _) => on.get(agent).copied(),
                KeyFrom::Provider(_) => None,
            };
            let runs = billing_options::names(from.agents());
            self.key_tile(from, device, cx).detail(runs)
        });
        let tiles = tiles.collect();
        vec![
            ui::tiles(tiles, &self.holes, window, cx),
            self.foot(None, vec![], cx),
        ]
    }

    fn key_tile(&self, from: KeyFrom, device: Option<DeviceId>, cx: &mut Context<Self>) -> Tile {
        let id = SharedString::from(format!("key-of-{}", from.id()));
        let name = from.name().to_owned();
        let icon = match &from {
            KeyFrom::Maker(agent, _) => agent_icon(*agent),
            KeyFrom::Provider(its) => its.icon.clone(),
        };
        let open = cx.listener(move |shell, _, window, cx| {
            shell.asks_for_a_key(from.clone(), device, window, cx);
        });
        Tile::new(id, icon, name, open)
    }

    fn asks_for_a_key(
        &mut self,
        from: KeyFrom,
        device: Option<DeviceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trouble_is_over();
        self.asks_for_the_agent(cx);
        let only = self.lists_models_for();
        let Some(adding) = self.adding() else { return };
        let its = match from {
            KeyFrom::Maker(agent, _) => {
                (adding.how, adding.harness) = (How::Signing(BillingKind::Key), agent);
                adding.worker = device.unwrap_or(adding.worker);
                return self.begin(window, cx);
            }
            KeyFrom::Provider(its) => its,
        };
        let name = new_field("Such as Work", window, cx);
        let key = secret_field("", window, cx);
        let first = if its.has_one_already { &name } else { &key };
        first.update(cx, |field, cx| field.focus(window, cx));
        if let Some(setup) = &mut self.setup {
            setup.field = key;
        }
        let agents = its.agents.iter().copied();
        let agents = agents.filter(|agent| only.is_none_or(|only| only == *agent));
        let agents = agents.collect();
        self.shows(Stage::Provider(ItsKey { its, name, agents }), cx);
    }

    fn render_provider(&self, asked: &ItsKey, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(setup) = &self.setup else {
            return vec![];
        };
        let chips = asked.its.agents.iter().map(|agent| {
            let agent = *agent;
            let on = asked.agents.contains(&agent);
            ui::choice(agent.slug(), agent.name(), on, cx)
                .role(Role::CheckBox)
                .aria_selected(on)
                .flex_row_reverse()
                .gap(px(7.))
                .child(ui::agent(agent, &look(cx)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(Stage::Provider(asked)) = shell.adding().map(|it| &mut it.stage)
                        && !asked.agents.remove(&agent)
                    {
                        asked.agents.insert(agent);
                    }
                    cx.notify();
                }))
        });
        let chips = div().flex().flex_wrap().gap(px(4.)).children(chips);
        let agents = div().flex().flex_col().gap(px(6.));
        let agents = agents
            .child(ui::label("Agents that may use it", cx))
            .child(chips);
        let lacks = asked.lacks(setup.field.read(cx).value().trim(), cx);
        let label = if setup.waiting { "Checking it" } else { "Next" };
        let next = self.next_button(label, lacks.is_none(), cx);
        let lacks = lacks.map(|lacks| ui::quiet(lacks, cx).into_any_element());
        let name = asked.its.has_one_already;
        let name = name.then(|| field("Name", &asked.name, cx));
        let mut content: Vec<_> = name.into_iter().collect();
        content.push(field("API key", &setup.field, cx));
        content.push(kept_by_the_gateway(cx));
        content.extend(
            self.lists_models_for()
                .is_none()
                .then(|| agents.into_any_element()),
        );
        content.push(self.foot(lacks, vec![next], cx));
        content
    }

    fn sign_in_to_oauth_provider(
        &mut self,
        profile: ProfileId,
        shared: &Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(provider_id) = shared.account.provider() else {
            return;
        };
        let Some(key) = shared.account.provider_key() else {
            return;
        };
        let state = &self.hub.read(cx).index.state;
        let provider = meh_client::provider_keys::providers(state)
            .into_iter()
            .find(|p| p.id == provider_id)
            .unwrap_or_else(|| Provider {
                id: provider_id.to_owned(),
                name: state.provider_name(provider_id),
                icon: meh_client::provider_keys::provider_icon(state, provider_id),
                agents: vec![],
                has_one_already: true,
                has_oauth: true,
                allows_key: false,
            });
        let worker = self
            .worker(cx)
            .or_else(|| self.link(cx).map(|link| link.paired().gateway))
            .unwrap_or_else(|| DeviceId::made_at(1));
        let mut adding = Adding::new(&self.hub.read(cx).board, worker, shared.harness);
        adding.again = Some(profile);
        let name = new_field("", window, cx);
        adding.goes_to(Stage::ProviderOAuth(ProviderOAuthFlow::new(
            provider,
            Some(key),
            name,
            BTreeSet::new(),
        )));
        self.setup = Some(Setup::profile(adding, shared.group.clone(), window, cx));
        self.leave_over(window, cx);
        self.let_go_of_page(cx);
        self.start_provider_oauth(window, cx);
        cx.notify();
    }

    fn asks_for_provider_oauth(
        &mut self,
        its: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trouble_is_over();
        self.asks_for_the_agent(cx);
        let only = self.lists_models_for();
        let name = new_field("Such as Work", window, cx);
        if its.has_one_already {
            name.update(cx, |field, cx| field.focus(window, cx));
        }
        let agents = its
            .agents
            .iter()
            .copied()
            .filter(|agent| only.is_none_or(|only| only == *agent))
            .collect();
        self.shows(
            Stage::ProviderOAuth(ProviderOAuthFlow::new(its, None, name, agents)),
            cx,
        );
    }

    fn start_provider_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        self.trouble_is_over();
        let group = self.setup.as_ref().and_then(|setup| setup.group.clone());
        let (at, asked) = {
            let Some(adding) = self.adding() else {
                return;
            };
            let profile = adding.profile();
            let at = adding.at;
            let Stage::ProviderOAuth(flow) = &mut adding.stage else {
                return;
            };
            flow.resets();
            flow.starting = true;
            let asked = StartProviderSignIn {
                provider: flow.its.id.clone(),
                profile,
                key: flow.key,
                group,
                name: if flow.key.is_some() {
                    None
                } else {
                    flow.name(cx)
                },
                agents: if flow.key.is_some() {
                    BTreeSet::new()
                } else {
                    flow.agents.clone()
                },
                redirect: None,
            };
            (at, asked)
        };
        let provider = asked.provider.clone();
        let hub = self.hub.clone();
        cx.spawn_in(window, async move |shell, cx| {
            let server = link.run(async { Ok(OAuthCallbackServer::open().await) });
            let server = server.await.ok().and_then(Result::ok);
            let asked = StartProviderSignIn {
                redirect: server.as_ref().map(OAuthCallbackServer::redirect),
                ..asked
            };
            let doing = hub.update(cx, |hub, cx| hub.does(asked, cx));
            let started = doing.ended().await;
            doing.is_heard();
            let run = started
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map(|s| s.run);
            let kept = shell
                .update_in(cx, |shell, window, cx| {
                    if !shell.is_still_at(at) {
                        return false;
                    }
                    let Some(adding) = shell.adding() else {
                        return false;
                    };
                    let Stage::ProviderOAuth(flow) = &mut adding.stage else {
                        return false;
                    };
                    flow.starting = false;
                    match started {
                        Some(Ok(started)) => {
                            flow.run = Some(started.run);
                            flow.url = Some(started.url.clone());
                            flow.code = Some(started.code.clone());
                            flow.stage = ProviderSignInIs::Waiting;
                            flow.opened_browser = true;
                            let server = server.filter(|_| started.comes_back_to_redirect());
                            flow.waiting = server.map(|server| {
                                Self::waits_for_callback(link, server, &started.url, window, cx)
                            });
                            if let Some(setup) = &mut shell.setup {
                                setup.field = new_field("http://127.0.0.1:…", window, cx);
                            }
                            cx.open_url(&started.url);
                            shell.follow_provider_oauth(window, cx);
                            cx.notify();
                            true
                        }
                        Some(Err(why)) => {
                            if let Some(setup) = &mut shell.setup {
                                setup.trouble = Some(why.words());
                            }
                            cx.notify();
                            false
                        }
                        None => {
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if let Some(run) = run.filter(|_| !kept) {
                hub.update(cx, |hub, _| {
                    hub.board
                        .ends_provider_sign_in(EndProviderSignIn { provider, run })
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn waits_for_callback(
        link: Link,
        server: OAuthCallbackServer,
        page: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let page = page.to_owned();
        cx.spawn_in(window, async move |shell, cx| {
            let back = link.run(async move { Ok(server.answer_to(&page).await) });
            if let Ok(Ok(back)) = back.while_its_wanted().await {
                let _ = shell.update_in(cx, |shell, window, cx| {
                    shell.back_from_provider(back, window, cx);
                });
            }
        })
    }

    fn back_from_provider(&mut self, back: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Adding {
            stage: Stage::ProviderOAuth(flow),
            ..
        }) = self.adding()
        else {
            return;
        };
        let Some(run) = flow.run else { return };
        let finishes = FinishProviderSignIn {
            provider: flow.its.id.clone(),
            run,
            back: Hidden(back),
        };
        self.trouble_is_over();
        self.does_then(finishes, window, cx, move |shell, ended, _, _| {
            let is_open = matches!(
                shell.adding().map(|adding| &adding.stage),
                Some(Stage::ProviderOAuth(flow)) if flow.run == Some(run)
            );
            if let Some(Err(why)) = ended
                && is_open
                && let Some(setup) = &mut shell.setup
            {
                setup.trouble = Some(why.words());
            }
            Ok(())
        });
    }

    pub fn follow_provider_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.clone();
        let is_online = hub.read(cx).status == crate::app_state::Status::Online;
        let state = {
            let Some(adding) = self.adding() else {
                return;
            };
            let Stage::ProviderOAuth(flow) = &mut adding.stage else {
                return;
            };
            let Some(run) = flow.run else {
                return;
            };
            if !is_online {
                flow.seen_in_index = true;
                return;
            }
            let index = &hub.read(cx).index;
            let found = meh_client::provider_keys::provider_sign_in(index, run).cloned();
            if found.is_some() {
                flow.seen_in_index = true;
            }
            (found, flow.seen_in_index)
        };
        let (Some(its), _) = state else {
            if state.1 {
                if let Some(adding) = self.adding()
                    && let Stage::ProviderOAuth(flow) = &mut adding.stage
                {
                    flow.resets();
                }
                if let Some(setup) = &mut self.setup {
                    setup.trouble = Some("That sign-in isn't open any more".to_owned());
                }
                cx.notify();
            }
            return;
        };
        match its.is {
            ProviderSignInIs::Waiting => {
                if let Some(adding) = self.adding()
                    && let Stage::ProviderOAuth(flow) = &mut adding.stage
                {
                    flow.url = Some(its.url.clone());
                    flow.code = Some(its.code.clone());
                    flow.stage = ProviderSignInIs::Waiting;
                    if !flow.opened_browser {
                        flow.opened_browser = true;
                        cx.open_url(&its.url);
                    }
                }
            }
            ProviderSignInIs::Checking => {
                if let Some(adding) = self.adding()
                    && let Stage::ProviderOAuth(flow) = &mut adding.stage
                {
                    flow.stage = ProviderSignInIs::Checking;
                }
            }
            ProviderSignInIs::Done { profile, .. } => {
                let is_reauth = self
                    .adding()
                    .and_then(|adding| match &mut adding.stage {
                        Stage::ProviderOAuth(flow) => {
                            flow.run = None;
                            flow.stage = ProviderSignInIs::Done {
                                profile,
                                key: KeyId::made_at(1),
                            };
                            Some(flow.key.is_some())
                        }
                        _ => None,
                    })
                    .unwrap_or(false);
                if is_reauth {
                    self.use_profile(profile, window, cx);
                } else {
                    self.picks_models(profile, window, cx);
                }
                return;
            }
            ProviderSignInIs::Failed { why } => {
                if let Some(adding) = self.adding()
                    && let Stage::ProviderOAuth(flow) = &mut adding.stage
                {
                    flow.resets();
                }
                if let Some(setup) = &mut self.setup {
                    setup.trouble = Some(why);
                }
            }
            ProviderSignInIs::Unknown => {}
        }
        cx.notify();
    }

    pub fn end_provider_oauth(&mut self, cx: &mut Context<Self>) {
        let ending = self.adding().and_then(|adding| match &mut adding.stage {
            Stage::ProviderOAuth(flow) if !flow.stage.is_over() => {
                let run = flow.run.take()?;
                Some(EndProviderSignIn {
                    provider: flow.its.id.clone(),
                    run,
                })
            }
            _ => None,
        });
        if let Some(ending) = ending {
            self.hub
                .update(cx, |hub, _| hub.board.ends_provider_sign_in(ending));
        }
    }

    fn render_provider_oauth(
        &self,
        flow: &ProviderOAuthFlow,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if flow.starting {
            return vec![
                busy("Getting the page to sign in on", cx),
                self.foot(None, vec![], cx),
            ];
        }
        if flow.run.is_some() {
            match flow.stage {
                ProviderSignInIs::Checking => {
                    return vec![
                        busy("Checking who's signed in", cx),
                        self.foot(None, vec![], cx),
                    ];
                }
                ProviderSignInIs::Waiting if flow.comes_back_to_redirect() => {
                    let shown = flow.url.clone().zip(self.setup.as_ref());
                    return shown.map_or_else(Vec::new, |(url, setup)| {
                        self.render_browser_sign_in(url, &setup.field, cx)
                    });
                }
                ProviderSignInIs::Waiting => {
                    let mut content = vec![
                        text(
                            "Sign in on the page that just opened in your browser, and enter this code there.",
                            cx,
                        )
                        .into_any_element(),
                    ];
                    if let Some(code) = &flow.code {
                        content.push(self.command_box(code.clone(), cx));
                    }
                    content.push(busy("Waiting for you to finish there", cx));
                    let left = flow.url.clone().map(|url| open_again(url, cx));
                    content.push(self.foot(left, vec![], cx));
                    return content;
                }
                _ => {
                    return vec![busy("Finishing sign-in", cx), self.foot(None, vec![], cx)];
                }
            }
        }
        if flow.key.is_some() {
            let again = self.next_button("Try again", true, cx);
            return vec![self.foot(None, vec![again], cx)];
        }
        let chips = flow.its.agents.iter().map(|agent| {
            let agent = *agent;
            let on = flow.agents.contains(&agent);
            ui::choice(agent.slug(), agent.name(), on, cx)
                .role(Role::CheckBox)
                .aria_selected(on)
                .flex_row_reverse()
                .gap(px(7.))
                .child(ui::agent(agent, &look(cx)))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(Stage::ProviderOAuth(flow)) = shell.adding().map(|it| &mut it.stage)
                        && !flow.agents.remove(&agent)
                    {
                        flow.agents.insert(agent);
                    }
                    cx.notify();
                }))
        });
        let chips = div().flex().flex_wrap().gap(px(4.)).children(chips);
        let agents = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(ui::label("Agents that may use it", cx))
            .child(chips);
        let lacks = flow.lacks(cx);
        let next = self.next_button("Sign in", lacks.is_none(), cx);
        let left = match lacks {
            Some(lacks) => Some(ui::quiet(lacks, cx).into_any_element()),
            None if flow.its.allows_key => {
                let provider = flow.its.clone();
                Some(
                    ui::button("use-api-key", "Use an API key instead", Weight::Quiet, cx)
                        .hangs_left()
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.asks_for_a_key(
                                KeyFrom::Provider(provider.clone()),
                                None,
                                window,
                                cx,
                            );
                        }))
                        .into_any_element(),
                )
            }
            None => None,
        };
        let mut content: Vec<AnyElement> = flow
            .its
            .has_one_already
            .then(|| field("Name", &flow.name, cx))
            .into_iter()
            .collect();
        content.push(
            text(
                format!(
                    "Sign in to {} in your browser. Your gateway keeps the sign-in for all your devices.",
                    flow.its.name
                ),
                cx,
            )
            .into_any_element(),
        );
        content.extend(
            self.lists_models_for()
                .is_none()
                .then(|| agents.into_any_element()),
        );
        content.push(self.foot(left, vec![next], cx));
        content
    }

    fn picks_models(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let search = new_field("Search models", window, cx);
        if let Some(setup) = &mut self.setup {
            (setup.field, setup.waiting) = (search, false);
        }
        self.trouble_is_over();
        self.fields.models = Unfolded::default();
        self.shows(Stage::Models(id), cx);
        self.follow_whats_shown(cx);
    }

    pub fn key_being_added(&self, cx: &App) -> Option<KeyId> {
        let Step::Profile(adding) = &self.setup.as_ref()?.step else {
            return None;
        };
        let Stage::Models(id) = adding.stage else {
            return None;
        };
        let state = &self.hub.read(cx).index.state;
        state.profiles.get(&id)?.account.provider_key()
    }

    fn render_pick_models(&self, cx: &mut Context<Self>) -> (String, Vec<AnyElement>) {
        let Some(setup) = &self.setup else {
            return Default::default();
        };
        let hub = self.hub.read(cx);
        let key = self.key_being_added(cx);
        let on = key.map(|key| match self.lists_models_for() {
            Some(_) => how_many_listed_on(&hub.index.state, key, &self.models_of(key)),
            None => how_many_on(&hub.index.state, key),
        });
        let name = key.map(|key| hub.index.state.key_name(key));
        let typed = setup.field.read(cx).value().trim().to_owned();
        let models = match key {
            Some(key) => self.render_models_of(key, &typed, cx),
            None => busy("Getting its models", cx),
        };
        let models = div()
            .id("models-to-pick")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .rounded(CORNER)
            .child(models);
        let search = ui::input(&setup.field).cleanable();
        let search = ui_inspector::field("Search models", search.aria_label("Search models"));
        let on = on.map(|on| ui::quiet(on, cx).into_any_element());
        let done = match self.lists_models_for() {
            Some(_) => self.next_button("Next", self.may_leave_models(cx), cx),
            None => self.next_button("Done", true, cx),
        };
        let content = vec![
            ui::quiet(WHAT_MODELS_ARE_FOR, cx).into_any_element(),
            search.into_any_element(),
            models.into_any_element(),
            self.foot(on, vec![done], cx),
        ];
        (format!("Models in {}", name.unwrap_or_default()), content)
    }

    fn shows(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if let Some(adding) = self.adding() {
            adding.goes_to(stage);
        }
        cx.notify();
    }

    fn trouble_is_over(&mut self) {
        if let Some(setup) = &mut self.setup {
            setup.trouble = None;
        }
    }
}

fn kept_by_the_gateway(cx: &App) -> AnyElement {
    ui::quiet(KEPT_BY_THE_GATEWAY, cx)
        .mt(px(-10.))
        .into_any_element()
}

fn secret_field(
    starts: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Entity<InputState> {
    let field = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(starts));
    listen(&field, window, cx);
    field
}

#[cfg(test)]
mod tests {
    use super::{Adding, Stage};
    use meh_client::client_state::{ClientState, Stores};
    use meh_link::api::{Hidden, profiles::ProfileSource};
    use meh_proto::{id::DeviceId, profile::Harness};
    use std::collections::BTreeSet;

    fn adding() -> Adding {
        let board = ClientState::new(Stores::memory()).0;
        Adding::new(&board, DeviceId::made_at(1), Harness::Codex)
    }

    fn key_of(provider: &str, key: &str) -> ProfileSource {
        ProfileSource::Provider {
            provider: provider.to_owned(),
            key: Hidden(key.to_owned()),
            name: None,
            agents: BTreeSet::new(),
        }
    }

    #[test]
    fn an_answer_only_counts_at_the_step_that_asked() {
        let mut adding = adding();
        adding.goes_to(Stage::Key);
        let asked = adding.at;
        adding.goes_to(Stage::Keys);
        assert_ne!(adding.at, asked, "Back leaves the step");
        adding.goes_to(Stage::Key);
        assert_ne!(adding.at, asked, "it's another provider's key by now");
    }

    #[test]
    fn a_key_tried_again_is_the_same_profile_and_nothing_else_is() {
        let mut adding = adding();
        let its_own = adding.profile();
        let first = adding.id_for(&key_of("openrouter", "sk-1"));
        assert_eq!(adding.id_for(&key_of("openrouter", "sk-1")), first);
        assert_ne!(adding.id_for(&key_of("radius", "sk-1")), first);
        assert_ne!(adding.id_for(&key_of("openrouter", "sk-2")), first);
        assert_eq!(adding.profile(), its_own, "a sign-in is no key's profile");
        assert_ne!(its_own, first);
    }
}
