use super::{Adding, Stage, open_again};
use crate::{
    setup::{Setup, new_field},
    shell::Shell,
    theme::look,
    ui::{self, Hangs as _, Weight, busy, field, text},
};
use gpui_kit::{component::input::InputState, *};
use meh_client::{
    billing_options::KeyFrom, link::Link, oauth_callback::OAuthCallbackServer,
    provider_keys::Provider,
};
use meh_link::{
    api::{
        Hidden,
        provider_keys::{
            EndProviderSignIn, FinishProviderSignIn, ProviderSignInIs, StartProviderSignIn,
        },
    },
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, KeyId, ProfileId},
    profile::Harness,
};
use std::collections::BTreeSet;

pub(super) struct ProviderOAuthFlow {
    pub(super) its: Provider,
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

impl Shell {
    pub(super) fn sign_in_to_oauth_provider(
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

    pub(super) fn asks_for_provider_oauth(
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

    pub(super) fn continue_with_provider_oauth(
        &mut self,
        typed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(adding) = self.adding() else { return };
        let Stage::ProviderOAuth(flow) = &adding.stage else {
            return;
        };
        if flow.comes_back_to_redirect() && !typed.is_empty() {
            return self.back_from_provider(typed, window, cx);
        }
        if flow.run.is_some() || flow.starting || flow.lacks(cx).is_some() {
            return;
        }
        self.start_provider_oauth(window, cx);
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

    pub(super) fn render_provider_oauth(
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
}
