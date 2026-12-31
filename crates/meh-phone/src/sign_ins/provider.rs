use super::{ISNT_OPEN, SignIns, WAITS_FOR_THE_BROWSER};
use crate::profiles;
use meh_client::{
    actions::{Ended, NotDone},
    client_state::ClientState,
    oauth_callback::OAuthCallbackServer,
};
use meh_link::api::{
    Hidden, Index,
    provider_keys::{
        EndProviderSignIn, FinishProviderSignIn, ProviderSignInIs, ProviderSignInStarted,
        StartProviderSignIn,
    },
};
use meh_proto::{
    id::{KeyId, ProfileId},
    profile::Harness,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tokio::{runtime::Handle, task::JoinSet, time::timeout};

pub(super) struct ActiveProviderSignIn {
    provider: String,
    attempt: u64,
    run: Option<u64>,
    pub(super) seen_in_index: bool,
    last: Option<Value>,
    callback_server: Option<OAuthCallbackServer>,
    page: Option<String>,
    answer: Option<String>,
    waiting: JoinSet<()>,
}

impl SignIns {
    pub fn starts_provider(&mut self, asked: &StartProviderSignIn) -> (u64, Value) {
        let said = json!({
            "heard": "provider_sign_in",
            "provider": asked.provider,
            "stage": "starting",
        });
        self.provider_attempts += 1;
        let attempt = self.provider_attempts;
        self.provider = Some(ActiveProviderSignIn {
            provider: asked.provider.clone(),
            attempt,
            run: None,
            seen_in_index: false,
            last: Some(said.clone()),
            callback_server: None,
            page: None,
            answer: None,
            waiting: JoinSet::new(),
        });
        (attempt, said)
    }

    pub fn with_redirect(
        &mut self,
        attempt: u64,
        asked: StartProviderSignIn,
        server: Option<OAuthCallbackServer>,
    ) -> Option<StartProviderSignIn> {
        let its = self.provider.as_mut();
        let its = its.filter(|its| its.attempt == attempt)?;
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
        let Some((page, run)) = its.page.clone().zip(its.run) else {
            return;
        };
        let Some(server) = its.callback_server.take() else {
            return;
        };
        let waits = async move {
            let back = timeout(WAITS_FOR_THE_BROWSER, server.answer_or_refusal_to(&page));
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

    pub fn provider_came_back(&mut self, run: u64, back: String) -> Option<FinishProviderSignIn> {
        let its = self.provider.as_mut()?;
        if its.run != Some(run) {
            return None;
        }
        its.answer = Some(back);
        self.finishes_provider_again()
    }

    pub fn finishes_provider_again(&self) -> Option<FinishProviderSignIn> {
        let answer = self.provider.as_ref()?.answer.clone()?;
        self.finishes_provider(answer)
    }

    pub fn has_finished_provider(&mut self, run: u64) {
        if let Some(its) = &mut self.provider
            && its.run == Some(run)
        {
            its.answer = None;
        }
    }

    pub fn couldnt_finish_provider(
        &mut self,
        board: &mut ClientState,
        run: u64,
        why: &NotDone,
        is_online: bool,
    ) -> Option<Value> {
        let its = self.provider.as_ref()?;
        if its.run != Some(run) || !(is_online || why.is_refused()) {
            return None;
        }
        let said = json!({
            "heard": "provider_sign_in",
            "provider": its.provider,
            "run": run,
            "stage": "failed",
            "why": why.words(),
        });
        self.ends_provider(board);
        Some(said)
    }

    pub fn provider_began(
        &mut self,
        board: &mut ClientState,
        attempt: u64,
        provider: String,
        began: Option<Ended<ProviderSignInStarted>>,
    ) -> Option<Value> {
        let its = self.provider.as_ref();
        let matches = its.is_some_and(|its| its.attempt == attempt);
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
                    if its.page.is_none() {
                        its.callback_server = None;
                    }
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
        let url = active.page.as_ref().unwrap_or(&its.url);
        let said = match &its.is {
            ProviderSignInIs::Waiting => json!({
                "heard": "provider_sign_in",
                "provider": its.provider,
                "run": its.run,
                "url": url,
                "code": shown_code(&its.code),
                "stage": "waiting",
            }),
            ProviderSignInIs::Checking => json!({
                "heard": "provider_sign_in",
                "provider": its.provider,
                "run": its.run,
                "url": url,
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
