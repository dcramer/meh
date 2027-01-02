use super::context::{Given, Of};
use crate::{
    Gateway, Keep, Result,
    components::{
        artifacts,
        views::{self, Receipt},
    },
    shared::{
        access::Caller,
        extension_http::{Bundles, ExtensionHttp},
    },
};
use meh_extensions::{ActionFeedback, HttpAsk};
use meh_link::api::views::Did;
use meh_proto::{
    extension::fits,
    id::{ArtifactId, ClickId},
    ui::html_page::NO_USER_ACTIVATION,
};
use serde_json::Value;
use std::sync::Mutex;

const STOPPED: &str = "it was stopped before the result was confirmed";

type Said<T> = std::result::Result<T, String>;

#[derive(Default)]
struct SoFar {
    has_sent_http: bool,
    has_done_one: bool,
    may_have: Option<String>,
    saved: Option<Option<Value>>,
}

pub struct InArtifact {
    pub gateway: Gateway,
    pub caller: Caller,
    pub artifact: ArtifactId,
    pub extension: String,
    pub http: ExtensionHttp,
    pub click: ClickId,
    pub receipt: Receipt,
    pub user_activation: bool,
    so_far: Mutex<SoFar>,
}

impl InArtifact {
    pub fn new(
        (gateway, caller): (Gateway, Caller),
        (artifact, extension): (ArtifactId, String),
        (hosts, drawn_for): (Vec<String>, Option<String>),
        (click, receipt, user_activation): (ClickId, Receipt, bool),
    ) -> Self {
        let http = ExtensionHttp::new(gateway.clone(), extension.clone(), hosts, drawn_for);
        Self {
            gateway,
            caller,
            artifact,
            extension,
            http,
            click,
            receipt,
            user_activation,
            so_far: Mutex::default(),
        }
    }

    pub fn save(&self, keep: Value) -> Said<Value> {
        let next = (!keep.is_null()).then_some(keep);
        if let Some(ref val) = next
            && !fits(val)
        {
            return Err("that's more than an extension can keep about an artifact".to_owned());
        }
        let mut so_far = self.so_far.lock().unwrap();
        so_far.saved = Some(next);
        so_far.has_done_one = true;
        Ok(Value::Null)
    }

    pub fn take_saved(&self) -> Option<Option<Value>> {
        self.so_far.lock().unwrap().saved.take()
    }

    fn persist_pending_receipt(&self) -> Said<()> {
        {
            let mut so_far = self.so_far.lock().unwrap();
            if so_far.has_sent_http {
                so_far.may_have = Some(STOPPED.to_owned());
                return Ok(());
            }
        }
        let its = self.receipt.clone();
        let kept = self.gateway.with(|core| {
            core.act(&self.caller, Keep::ForSure, |step| {
                views::keeps(step, self.click, its)
            })
        });
        kept.map_err(|error| error.to_string())?;
        let mut so_far = self.so_far.lock().unwrap();
        so_far.has_sent_http = true;
        so_far.may_have = Some(STOPPED.to_owned());
        Ok(())
    }

    pub async fn http(&self, ask: HttpAsk, bundles: &Bundles) -> Said<Value> {
        if !self.user_activation {
            return Err(NO_USER_ACTIVATION.to_owned());
        }
        let prepared = self.http.prepare(ask, bundles).await?;
        let host = prepared.host().to_owned();
        let is_write = prepared.is_write();
        if is_write {
            self.persist_pending_receipt()?;
        }
        let sent = self.http.send(prepared).await;
        let mut so_far = self.so_far.lock().unwrap();
        match sent {
            Ok(answered) => {
                so_far.may_have = None;
                so_far.has_done_one |= is_write && (200..300).contains(&answered.status);
                Ok(answered.response)
            }
            Err(failure) => {
                let why = failure.words(&host);
                if is_write {
                    so_far.may_have = (!failure.did_nothing()).then(|| why.clone());
                }
                Err(why)
            }
        }
    }

    pub fn finalize(&self, given: &Given, ran: Said<ActionFeedback>) -> Result<Did> {
        let saved = self.take_saved();
        let (may_have, has_done_one) = {
            let so_far = self.so_far.lock().unwrap();
            (so_far.may_have.clone(), so_far.has_done_one)
        };
        let is_still = || {
            self.gateway
                .with(|core| given.is_still(&core.view(), Of::Artifact(self.artifact)))
        };
        let did = match (may_have, ran) {
            (Some(why), _) => Did::MayHaveWorked { why },
            (None, _) if !has_done_one && !is_still() => Did::Changed,
            (None, Ok(feedback))
                if has_done_one || feedback.copy.is_some() || feedback.toast.is_some() =>
            {
                Did::Done {
                    thread: None,
                    says: feedback.toast,
                    copy: feedback.copy,
                    but: None,
                    nothing: false,
                }
            }
            (None, Ok(_)) => Did::DID_NOTHING,
            (None, Err(why)) if has_done_one => Did::Done {
                thread: None,
                says: None,
                copy: None,
                but: Some(why),
                nothing: false,
            },
            (None, Err(why)) => Did::Refused { why },
        };

        if let Some(note) = saved {
            self.gateway.with(|core| {
                core.act(&self.caller, Keep::ForSure, |step| {
                    artifacts::save_extension_note(
                        step,
                        self.artifact,
                        &self.extension,
                        note.as_ref(),
                    )
                })
            })?;
        }
        Ok(did)
    }
}
