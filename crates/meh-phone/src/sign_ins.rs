use crate::profiles;
use meh_client::{
    actions::{Ended, SignsIn},
    agent_sign_in::AgentSignIn,
    client_state::ClientState,
    oauth_callback::OAuthCallbackServer,
    sign_ins,
};
use meh_link::{
    api::{
        Hidden, Index,
        profiles::{
            EndAgentSignIn, FinishChatGptSignIn, GetAccounts, SendAgentSignInCode, SignInToAgent,
            StartChatGptSignIn,
        },
        provider_keys::{
            EndProviderSignIn, FinishProviderSignIn, ProviderSignInIs, ProviderSignInStarted,
            StartProviderSignIn,
        },
        sign_ins::SignInTo,
    },
    client::ClientError,
    habitat::HabitatKind,
    shared::{State, ToolOwner},
};
use meh_proto::{
    id::{DeviceId, KeyId, ProfileId},
    profile::{Account, Harness},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};
use tokio::{runtime::Handle, task::JoinSet, time::timeout};

const WAITS_FOR_THE_BROWSER: Duration = Duration::from_secs(10 * 60);

pub const ISNT_OPEN: &str = "That sign-in isn't open any more";

struct ActiveProviderSignIn {
    provider: String,
    profile: ProfileId,
    run: Option<u64>,
    seen_in_index: bool,
    last: Option<Value>,
    callback_server: Option<OAuthCallbackServer>,
    page: Option<String>,
    waiting: JoinSet<()>,
}

#[derive(Default)]
pub struct SignIns {
    waits: Option<SignInTo>,
    in_browser: Option<ToolOwner>,
    agent: Option<AgentSignIn>,
    provider: Option<ActiveProviderSignIn>,
}

impl SignIns {
    pub fn waits_for_the_list(&mut self, to: SignInTo) {
        self.waits = Some(to);
    }

    pub fn waited(&mut self) -> Option<SignInTo> {
        self.waits.take()
    }

    pub fn in_browser(&self) -> Option<ToolOwner> {
        self.in_browser
    }

    pub fn opens_its_page(
        &mut self,
        board: &mut ClientState,
        connector: ToolOwner,
    ) -> Option<Value> {
        board.stops(|its: &SignsIn| its.connector != connector);
        let is_it = |its: &SignsIn| its.connector == connector;
        let url = board.page_of(is_it).map(str::to_owned);
        let name = None;
        drop(board.does(SignsIn { connector, name }));
        self.in_browser = Some(connector);
        url.map(|url| json!({"heard": "sign_in_page", "url": url}))
    }

    pub fn follows_the_browser(&mut self, board: &ClientState) -> Option<Value> {
        let connector = self.in_browser?;
        if board.is_doing(|its: &SignsIn| its.connector == connector) {
            return None;
        }
        self.in_browser = None;
        Some(json!({"heard": "sign_in_page", "url": null}))
    }

    pub fn stops(&mut self, board: &mut ClientState) {
        self.in_browser = None;
        board.stops(|_: &SignsIn| true);
    }

    pub fn stop_connector(
        &mut self,
        board: &mut ClientState,
        connector: ToolOwner,
    ) -> Option<Value> {
        board.stops(|its: &SignsIn| its.connector == connector);
        if self.in_browser == Some(connector) {
            self.in_browser = None;
            return Some(json!({"heard": "sign_in_page", "url": null}));
        }
        None
    }

    pub fn starts(&mut self, state: &State, asked: &SignInToAgent) -> Option<Value> {
        self.agent = Some(AgentSignIn::new(asked.profile, asked.harness));
        self.said(state)
    }

    pub fn began(
        &mut self,
        board: &mut ClientState,
        profile: ProfileId,
        began: Option<Ended<u64>>,
    ) -> Option<Value> {
        let Some(its) = self.of(profile) else {
            if let Some(Ok(run)) = began {
                board.ends_agent_sign_in(EndAgentSignIn { profile, run: *run });
            }
            return None;
        };
        match began {
            Some(Ok(run)) => {
                its.has_begun(*run);
                return self.follow(&board.index);
            }
            Some(Err(why)) => its.fails(why.words()),
            None => its.fails(ISNT_OPEN.to_owned()),
        }
        self.said(&board.index.state)
    }

    pub fn is_cut_off(&mut self) {
        if let Some(its) = &mut self.agent {
            its.is_cut_off();
        }
        if let Some(its) = &mut self.provider {
            its.seen_in_index = true;
        }
    }

    pub fn follow(&mut self, index: &Index) -> Option<Value> {
        let its = self.agent.as_mut()?;
        its.moves_on(index).then(|| self.said(&index.state))?
    }

    pub fn sends(&mut self, code: String) -> Option<SendAgentSignInCode> {
        self.agent.as_mut()?.sends(code)
    }

    pub fn couldnt_send(&mut self, state: &State, profile: ProfileId) -> Option<Value> {
        self.of(profile)?.couldnt_send();
        self.said(state)
    }

    pub fn ends(&mut self, board: &mut ClientState) {
        if let Some(ending) = self.agent.take().and_then(|its| its.ends()) {
            board.ends_agent_sign_in(ending);
        }
    }

    fn of(&mut self, profile: ProfileId) -> Option<&mut AgentSignIn> {
        let its = self.agent.as_mut();
        its.filter(|its| its.profile == profile)
    }

    pub fn said(&mut self, state: &State) -> Option<Value> {
        let its = self.agent.as_ref()?;
        let refused = its.refused_the_code(state);
        let refused = refused.map(|why| format!("{why} Open the page again to get a new one."));
        let mut said = json!(its.is());
        (said["heard"], said["refused"]) = (json!("agent_sign_in"), json!(refused));
        if its.is().is_over() {
            self.agent = None;
        }
        Some(said)
    }

    pub fn starts_provider(&mut self, asked: &StartProviderSignIn) -> Value {
        let said = json!({
            "heard": "provider_sign_in",
            "provider": asked.provider,
            "stage": "starting",
        });
        self.provider = Some(ActiveProviderSignIn {
            provider: asked.provider.clone(),
            profile: asked.profile,
            run: None,
            seen_in_index: false,
            last: Some(said.clone()),
            callback_server: None,
            page: None,
            waiting: JoinSet::new(),
        });
        said
    }

    pub fn with_redirect(
        &mut self,
        asked: StartProviderSignIn,
        server: Option<OAuthCallbackServer>,
    ) -> Option<StartProviderSignIn> {
        let its = self.provider.as_mut()?;
        if its.provider != asked.provider || its.profile != asked.profile {
            return None;
        }
        let redirect = server.as_ref().map(OAuthCallbackServer::redirect);
        its.callback_server = server;
        Some(StartProviderSignIn { redirect, ..asked })
    }

    pub fn waits_for_callback(
        &mut self,
        runtime: &Handle,
        hears: impl FnOnce(u64, String) + Send + 'static,
    ) {
        let Some(its) = &mut self.provider else {
            return;
        };
        let server = its.callback_server.take();
        let Some(((server, page), run)) = server.zip(its.page.take()).zip(its.run) else {
            return;
        };
        let waits = async move {
            let back = timeout(WAITS_FOR_THE_BROWSER, server.answer_to(&page));
            if let Ok(Ok(back)) = back.await {
                hears(run, back);
            }
        };
        its.waiting.spawn_on(waits, runtime);
    }

    pub fn finishes_provider(&self, back: String) -> Option<FinishProviderSignIn> {
        let its = self.provider.as_ref()?;
        Some(FinishProviderSignIn {
            provider: its.provider.clone(),
            run: its.run?,
            back: Hidden(back),
        })
    }

    pub fn couldnt_finish_provider(
        &mut self,
        board: &mut ClientState,
        run: u64,
        why: String,
    ) -> Option<Value> {
        let its = self.provider.as_ref()?;
        if its.run != Some(run) {
            return None;
        }
        let said = json!({
            "heard": "provider_sign_in",
            "provider": its.provider,
            "run": run,
            "stage": "failed",
            "why": why,
        });
        self.ends_provider(board);
        Some(said)
    }

    pub fn provider_began(
        &mut self,
        board: &mut ClientState,
        provider: String,
        profile: ProfileId,
        began: Option<Ended<ProviderSignInStarted>>,
    ) -> Option<Value> {
        let matches = self
            .provider
            .as_ref()
            .is_some_and(|its| its.provider == provider && its.profile == profile);
        if !matches {
            if let Some(Ok(started)) = began {
                board.ends_provider_sign_in(EndProviderSignIn {
                    provider,
                    run: started.run,
                });
            }
            return None;
        }
        match began {
            Some(Ok(started)) => {
                if let Some(its) = self.provider.as_mut() {
                    its.run = Some(started.run);
                    its.page = started
                        .comes_back_to_redirect()
                        .then(|| started.url.clone());
                }
                if let Some(followed) = self.follow_provider(&board.index) {
                    return Some(followed);
                }
                let said = json!({
                    "heard": "provider_sign_in",
                    "provider": provider,
                    "run": started.run,
                    "url": started.url,
                    "code": shown_code(&started.code),
                    "stage": "waiting",
                });
                if let Some(its) = self.provider.as_mut() {
                    its.last = Some(said.clone());
                }
                Some(said)
            }
            Some(Err(why)) => {
                self.provider = None;
                Some(json!({
                    "heard": "provider_sign_in",
                    "provider": provider,
                    "stage": "failed",
                    "why": why.words(),
                }))
            }
            None => {
                self.provider = None;
                Some(json!({
                    "heard": "provider_sign_in",
                    "provider": provider,
                    "stage": "failed",
                    "why": ISNT_OPEN,
                }))
            }
        }
    }

    pub fn follow_provider(&mut self, index: &Index) -> Option<Value> {
        let active = self.provider.as_mut()?;
        let run = active.run?;
        let Some(its) = meh_client::provider_keys::provider_sign_in(index, run) else {
            if active.seen_in_index {
                let provider = active.provider.clone();
                self.provider = None;
                return Some(json!({
                    "heard": "provider_sign_in",
                    "provider": provider,
                    "run": run,
                    "stage": "failed",
                    "why": ISNT_OPEN,
                }));
            }
            return None;
        };
        active.seen_in_index = true;
        let said = match &its.is {
            ProviderSignInIs::Waiting => json!({
                "heard": "provider_sign_in",
                "provider": its.provider,
                "run": its.run,
                "url": its.url,
                "code": shown_code(&its.code),
                "stage": "waiting",
            }),
            ProviderSignInIs::Checking => json!({
                "heard": "provider_sign_in",
                "provider": its.provider,
                "run": its.run,
                "url": its.url,
                "code": shown_code(&its.code),
                "stage": "checking",
            }),
            ProviderSignInIs::Done { profile, .. } => json!({
                "heard": "provider_sign_in",
                "provider": its.provider,
                "run": its.run,
                "stage": "done",
                "profile": profile,
            }),
            ProviderSignInIs::Failed { why } => json!({
                "heard": "provider_sign_in",
                "provider": its.provider,
                "run": its.run,
                "stage": "failed",
                "why": why,
            }),
            ProviderSignInIs::Unknown => return None,
        };
        if active.last.as_ref() == Some(&said) {
            return None;
        }
        active.last = Some(said.clone());
        if its.is.is_over() {
            self.provider = None;
        }
        Some(said)
    }

    pub fn ends_provider(&mut self, board: &mut ClientState) {
        if let Some(active) = self.provider.take()
            && let Some(run) = active.run
        {
            board.ends_provider_sign_in(EndProviderSignIn {
                provider: active.provider,
                run,
            });
        }
    }
}

fn shown_code(code: &str) -> Option<&str> {
    (!code.is_empty()).then_some(code)
}

#[derive(Debug, Deserialize)]
pub struct ToAProvider {
    provider: String,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    key: Option<KeyId>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    agents: BTreeSet<String>,
}

impl ToAProvider {
    pub fn asks(self) -> Result<StartProviderSignIn, String> {
        let agents = self
            .agents
            .iter()
            .map(|slug| profiles::agent(slug))
            .collect::<Result<BTreeSet<Harness>, _>>()?;
        let profile = profiles::or_a_new_one(self.profile);
        Ok(StartProviderSignIn {
            provider: self.provider,
            profile,
            key: self.key,
            group: self.group,
            name: self.name,
            agents,
            redirect: None,
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct ToAnAgent {
    device: DeviceId,
    harness: String,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    habitat: Option<HabitatKind>,
}

impl ToAnAgent {
    pub fn asks(self, index: &Index) -> Result<SignInToAgent, String> {
        let harness = profiles::agent(&self.harness)?;
        let profile = profiles::or_a_new_one(self.profile);
        let lacks = |kind| sign_ins::lacks(index, kind, self.device, profile);
        Ok(SignInToAgent {
            profile,
            device: self.device,
            harness,
            group: self.group,
            habitat: self.habitat.and_then(lacks),
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct BackFromChatGpt {
    back: String,
    device: DeviceId,
    #[serde(default)]
    profile: Option<ProfileId>,
    #[serde(default)]
    group: Option<String>,
}

impl BackFromChatGpt {
    pub fn finishes(self) -> FinishChatGptSignIn {
        FinishChatGptSignIn {
            back: Hidden(self.back),
            device: self.device,
            profile: profiles::or_a_new_one(self.profile),
            group: self.group,
        }
    }
}

pub fn to_chatgpt(
    board: &mut ClientState,
    profile: Option<ProfileId>,
    door: OAuthCallbackServer,
    replies: impl Fn(Result<Value, String>) + Send + 'static,
    tells: impl Fn(Value) + Send + 'static,
) -> impl Future<Output = ()> + Send + 'static {
    let is_it = |its: &StartChatGptSignIn| its.profile == profile;
    let (doing, door) = match board.doing(is_it) {
        Some(doing) => (doing, None),
        None => {
            let redirect = door.redirect();
            let starts = StartChatGptSignIn { redirect, profile };
            (board.does(starts), Some(door))
        }
    };
    async move {
        let started = doing.ended().await;
        doing.is_heard();
        let page = match started {
            Some(Ok(started)) => started.url.clone(),
            Some(Err(why)) => return replies(Err(why.words())),
            None => return replies(Err(ISNT_OPEN.to_owned())),
        };
        replies(Ok(json!({"url": page})));
        let Some(door) = door else { return };
        let back = timeout(WAITS_FOR_THE_BROWSER, door.answer_to(&page));
        if let Ok(Ok(back)) = back.await {
            tells(json!({"heard": "chatgpt_callback", "back": back}));
        }
    }
}

pub fn on_the_sheet(
    index: &Index,
    profile: ProfileId,
    device: Option<DeviceId>,
    habitat: Option<HabitatKind>,
) -> Value {
    json!({
        "heard": "sign_in",
        "profile": profiles::listed_as(&index.state, profile),
        "device": device,
        "habitat": habitat,
    })
}

type LooksThere = Result<Option<String>, ClientError>;

pub fn looks_where_its_set_up(
    board: &ClientState,
    profile: ProfileId,
    device: Option<DeviceId>,
) -> Option<impl Future<Output = LooksThere> + Send + 'static> {
    let index = &board.index;
    let its = index.state.profiles.get(&profile);
    let its = its.filter(|its| matches!(its.account, Account::OnDevice { .. }));
    let (its, device) = its.zip(device)?;
    let link = board.link.as_ref();
    let asked = link.map(|link| link.ask(GetAccounts { device }));
    let not_yet = sign_ins::not_set_up(index, its, device);
    Some(async move {
        let Some(asked) = asked else { return Ok(None) };
        let found = asked.await?;
        Ok((!sign_ins::is_set_up(profile, &found)).then_some(not_yet))
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Goes {
    Asks {
        profile: ProfileId,
        device: Option<DeviceId>,
    },
    ToItsPage(ToolOwner),
}

pub fn goes(index: &Index, to: SignInTo) -> Option<Goes> {
    let is_wanted = sign_ins::wanted(index).any(|its| its == to);
    is_wanted.then(|| match to {
        SignInTo::Connector { connector } => Goes::ToItsPage(connector),
        SignInTo::Profile { profile, on } => Goes::Asks {
            profile,
            device: on.or_else(|| profiles::signs_in_where(index, profile)),
        },
    })
}

pub fn id(to: SignInTo) -> String {
    json!(to).to_string()
}

pub fn named(id: &str) -> Option<SignInTo> {
    serde_json::from_str(id).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client_mock::{Mock, Pacing, Scenario};

    async fn index() -> Index {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        link.index().await.unwrap()
    }

    #[tokio::test]
    async fn each_account_leads_to_its_own_sign_in() {
        let mut index = index().await;
        let all: Vec<_> = sign_ins::wanted(&index).collect();
        let [
            SignInTo::Profile { profile, on },
            SignInTo::Connector { connector },
        ] = all[..]
        else {
            panic!("a profile and a connector: {all:?}");
        };
        let asks = Goes::Asks {
            profile,
            device: on,
        };
        assert_eq!(goes(&index, all[0]), Some(asks));
        assert_eq!(goes(&index, all[1]), Some(Goes::ToItsPage(connector)));
        index.todos.clear();
        assert_eq!(goes(&index, all[0]), None, "it's signed in already");
    }
}
