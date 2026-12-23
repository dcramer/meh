use crate::gateway::{
    Gateway, Keep, Result,
    components::{
        exports::{end_destination, remove_export, send_threads_to},
        views::{self, Receipt},
    },
    shared::{access::Caller, account},
};
use meh_extensions::Destination;
use meh_link::api::{
    exports::{EndDestination, RemoveExport, SendThreadsTo},
    extensions::{WriteToAccount, Written},
    views::{Did, SettingsIn},
};
use meh_proto::{extension::ExtensionId, id::ClickId};
use serde_json::{Value, json};
use std::sync::Mutex;

const STOPPED: &str = "it was stopped before anyone knew";

type Said<T> = std::result::Result<T, String>;

#[derive(Default)]
struct SoFar {
    has_posted: bool,
    has_done_one: bool,
    may_have: Option<String>,
}

pub struct InSettings {
    pub gateway: Gateway,
    pub caller: Caller,
    pub extension: ExtensionId,
    pub drawn_for: String,
    pub mark: String,
    pub click: ClickId,
    pub inside: SettingsIn,
    pub receipt: Receipt,
    so_far: Mutex<SoFar>,
}

impl InSettings {
    pub fn new(
        (gateway, caller): (Gateway, Caller),
        (extension, drawn_for, mark): (ExtensionId, String, String),
        (click, inside, receipt): (ClickId, SettingsIn, Receipt),
    ) -> Self {
        Self {
            gateway,
            caller,
            extension,
            drawn_for,
            mark,
            click,
            inside,
            receipt,
            so_far: Mutex::default(),
        }
    }

    fn is_asked(&self) -> Said<()> {
        let its = self.receipt.clone();
        let kept = self.gateway.with(|core| {
            core.act(&self.caller, Keep::ForSure, |step| {
                views::keeps(step, self.click, its)
            })
        });
        kept.map_err(|error| error.to_string())?;
        self.so_far.lock().unwrap().may_have = Some(STOPPED.to_owned());
        Ok(())
    }

    pub async fn posts(&self, url: String, body: Value) -> Said<Value> {
        self.is_asked()?;
        let asked = WriteToAccount {
            extension: self.extension,
            drawn_for: self.drawn_for.clone(),
            mark: self.mark.clone(),
            click: self.click,
            url,
            body,
        };
        let answer = account::write(&self.gateway, asked).await;
        let mut so_far = self.so_far.lock().unwrap();
        so_far.has_posted = true;
        so_far.may_have = None;
        match answer {
            Ok(Written::Answered { status, json }) => {
                so_far.has_done_one |= (200..300).contains(&status);
                Ok(json!({"status": status, "json": json}))
            }
            Ok(Written::MayHaveWorked { why }) => {
                so_far.may_have = Some(why.clone());
                Err(why)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn chooses(&self, to: Option<Destination>) -> Result<()> {
        let (gateway, caller) = (self.gateway.clone(), self.caller.clone());
        let (extension, drawn_for) = (self.extension, self.drawn_for.clone());
        let has_posted = self.so_far.lock().unwrap().has_posted;
        let click = has_posted.then_some(self.click);
        match to {
            Some(to) => {
                let asked = SendThreadsTo {
                    extension,
                    drawn_for,
                    url: to.url,
                    pointer: to.pointer,
                    label: to.label,
                    value: to.value,
                    click,
                };
                send_threads_to(gateway, caller, asked).await
            }
            None if self.inside == SettingsIn::General => {
                remove_export(gateway, caller, RemoveExport { click }).await
            }
            None => {
                let asked = EndDestination {
                    extension,
                    drawn_for,
                    click,
                };
                end_destination(gateway, caller, asked).await
            }
        }
    }

    pub async fn sends_threads_to(&self, to: Option<Destination>) -> Said<Value> {
        let before = self.so_far.lock().unwrap().may_have.clone();
        self.is_asked()?;
        let answer = self.chooses(to).await;
        let mut so_far = self.so_far.lock().unwrap();
        so_far.may_have = before;
        so_far.has_done_one |= answer.is_ok();
        answer
            .map(|()| Value::Null)
            .map_err(|error| error.to_string())
    }

    pub fn did(&self, ran: Said<()>) -> Did {
        let so_far = self.so_far.lock().unwrap();
        match (so_far.may_have.clone(), ran) {
            (Some(why), _) => Did::MayHaveWorked { why },
            (None, Ok(())) => Did::DONE,
            (None, Err(why)) if so_far.has_done_one => Did::Done {
                thread: None,
                says: None,
                but: Some(why),
            },
            (None, Err(why)) => Did::Refused { why },
        }
    }
}
