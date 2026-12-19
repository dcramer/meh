use super::{
    Gateway, Keep, Result,
    base::secrets::SecretId,
    chatgpt::{self, Session},
    components::agents::is_set_up_again,
    lending::BY_YOU,
    save::While,
};
use crate::{
    harness::{AlsoTakes, one_that_takes},
    secrets::{account_name, chatgpt_name, is_chatgpt},
};
use meh_link::api::{ChatGptStarted, FinishChatGpt, Lent, StartChatGpt, order};
use meh_proto::{id::DeviceId, profile::Account};
use serde_json::Value;

impl Gateway {
    pub async fn begin_chatgpt(
        &self,
        device: DeviceId,
        start: StartChatGpt,
    ) -> Result<ChatGptStarted> {
        let again = {
            let mut core = self.core();
            self.audit(&mut core, device, "started signing in to ChatGPT", false);
            let profile = start
                .again
                .and_then(|id| core.index.state.profiles.get(&id));
            let kept = profile
                .and_then(account_name)
                .filter(|name| is_chatgpt(name));
            kept.and_then(|name| Session::read(core.secrets.called(&name)?.reveal()))
        };
        let host = self.0.key.public().thumbprint();
        let begun = self.0.openai.begin(start.redirect, &host, again).await?;
        let (url, attempt) = begun;
        self.core().chatgpts.insert(device, attempt);
        Ok(ChatGptStarted { url })
    }

    pub async fn finish_chatgpt(&self, device: DeviceId, finish: FinishChatGpt) -> Result<Value> {
        let attempt = self.core().chatgpts.remove(&device).ok_or_else(|| {
            chatgpt::Error::Refused("that sign-in isn't open any more. Start again".to_owned())
        })?;
        let session = self.0.openai.finish(attempt, &finish.back).await?;
        let name = chatgpt_name(&session.id);
        let lent = session.access().map(|token| (name, token.to_owned()));
        let what = order::TryChatGpt {
            account: Account::ChatGpt {
                id: session.id.clone(),
                email: session.email.clone(),
            },
            lent: Lent(lent.into_iter().collect()),
        };
        {
            let _one = self.0.renewing.lock().await;
            let mut core = self.changing()?;
            let id = SecretId::ChatGpt {
                account: session.id.clone(),
            };
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                let secrets = step.secrets();
                secrets.set_once_its_named(&id, session.kept(), BY_YOU)?;
                is_set_up_again(step, finish.worker, one_that_takes(AlsoTakes::ChatGptPlan))
            })?;
        }
        self.relay(finish.worker, device, what).await
    }

    #[doc(hidden)]
    pub fn end_chatgpts_soon(&self) {
        let mut core = self.core();
        for (name, kept) in core.secrets.chatgpts() {
            if let Some(mut session) = Session::read(kept.reveal()) {
                session.end_soon();
                let _ = core.renewed(&name, session.kept());
            }
        }
    }

    pub async fn renew_chatgpts(&self) {
        let _one = self.0.renewing.lock().await;
        let Ok(kept) = self.changing().map(|core| core.secrets.chatgpts()) else {
            return;
        };
        for (name, kept) in kept {
            let Some(mut session) = Session::read(kept.reveal()).filter(Session::needs_renewing)
            else {
                continue;
            };
            match self.0.openai.renew(&mut session).await {
                Ok(()) => {}
                Err(chatgpt::Error::Over) => session.end(),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't renew a ChatGPT sign-in");
                    continue;
                }
            }
            let mut core = self.core();
            if core.secrets.called(&name).is_none() {
                self.revoke(session);
                continue;
            }
            if let Err(error) = core.renewed(&name, session.kept()) {
                meh_telemetry::report!(error, "couldn't save a ChatGPT sign-in");
            }
        }
    }

    pub(super) fn revoke(&self, session: Session) {
        let gateway = self.clone();
        tokio::spawn(async move {
            if let Err(error) = gateway.0.openai.revoke(&session).await {
                tracing::warn!("exception.message" = %error, "couldn't end a ChatGPT sign-in");
            }
        });
    }
}
