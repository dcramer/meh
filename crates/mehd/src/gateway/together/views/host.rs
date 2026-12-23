use crate::gateway::{
    Gateway, GatewayError, Result,
    shared::{
        access::Caller,
        account,
        api::{tells, where_it_runs},
    },
};
use meh_extensions::{Ask, OfAccount, ThreadInList};
use meh_link::{
    answer::read,
    api::{extensions::ReadAccount, for_thread, order, views::mark_of},
};
use meh_proto::{
    extension::ExtensionId,
    folder::{Found, Look, Seen, Watched},
    id::ThreadId,
};
use serde_json::{Value, json};
use std::{sync::Mutex, time::Duration};

const LOOKS_WITHIN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub extension: ExtensionId,
    pub drawn_for: String,
}

#[derive(Default)]
pub struct Trail {
    pub watched: Vec<Watched>,
    pub read: Vec<String>,
    pub is_gone: bool,
    pub lost: Option<GatewayError>,
}

pub fn is_lost(error: &GatewayError) -> bool {
    error.is_off() || matches!(error, GatewayError::TooSlow(_))
}

pub struct Host {
    pub gateway: Gateway,
    pub caller: Caller,
    pub thread: Option<ThreadId>,
    pub listed: Vec<ThreadInList>,
    pub signed_in: Option<SignedIn>,
    pub trail: Mutex<Trail>,
}

impl Host {
    pub async fn answer(&self, ask: Ask) -> std::result::Result<Value, String> {
        match ask {
            Ask::Look(look) => {
                let seen = self.looks(look.clone()).await;
                let seen = seen.map_err(|error| self.lost(error))?;
                let mut trail = self.trail.lock().unwrap();
                trail.watched.retain(|it| it.look != look);
                let stamp = seen.stamp;
                trail.watched.push(Watched { look, stamp });
                trail.is_gone |= matches!(seen.found, Found::Gone);
                seen.found.answer()
            }
            Ask::List(_) => Ok(json!(self.listed)),
            Ask::Account(OfAccount::Get {
                url,
                most_requests,
                within_ms,
            }) => {
                let SignedIn {
                    extension,
                    drawn_for,
                } = self.signed_in.clone().ok_or("sign in first")?;
                let asked = ReadAccount {
                    extension,
                    drawn_for,
                    url,
                    most_requests,
                    within_ms,
                };
                let answer = account::read(&self.gateway, asked).await;
                let answer = answer.map(|answer| json!(answer));
                let answer = answer.map_err(|error| error.to_string());
                self.trail.lock().unwrap().read.push(mark_of(&answer));
                answer
            }
            Ask::Say(_) | Ask::Account(_) => Err("only a click can do that".to_owned()),
        }
    }

    fn lost(&self, error: GatewayError) -> String {
        let says = error.to_string();
        if is_lost(&error) {
            self.trail.lock().unwrap().lost = Some(error);
        }
        says
    }

    async fn looks(&self, look: Look) -> Result<Seen> {
        let thread = self
            .thread
            .ok_or_else(|| account::refused("a page has no files"))?;
        let device = self
            .gateway
            .with(|core| where_it_runs(&core.view(), thread))?;
        let what = order::Thread::new(thread, for_thread::LookInFolder { look }).into();
        let told = tells(&self.gateway, &self.caller, device, what, LOOKS_WITHIN);
        Ok(read::<for_thread::LookInFolder>(told.await?)?)
    }

    pub fn left(&self) -> Trail {
        std::mem::take(&mut self.trail.lock().unwrap())
    }
}
