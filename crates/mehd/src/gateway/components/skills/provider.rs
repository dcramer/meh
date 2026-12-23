use crate::{
    gateway::{Gateway, View},
    packs::{
        copy::Copy,
        listed::{Listed, Version},
    },
};
use meh_link::{answer::Failure, shared::Whose};
use std::{fmt, pin::Pin, sync::Arc};

pub enum Unhad {
    IsAnother(String),
    ForNow(Failure),
}

pub type Fetching = Pin<Box<dyn Future<Output = Result<Copy, Unhad>> + Send>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Says {
    pub mark: Option<String>,
    pub leads_to: String,
    pub cant_send: Option<String>,
    pub listed: Option<Arc<Listed>>,
}

#[derive(Clone, Copy)]
pub struct Provider {
    pub all: fn(&View) -> Vec<Whose>,
    pub says: fn(&View, Whose) -> Option<Says>,
    pub without_secrets: fn(&View, Whose, &str) -> String,
    pub fetch: fn(Gateway, Whose, String, Version) -> Fetching,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            all: |_| vec![],
            says: |_, _| None,
            without_secrets: |_, _, text| text.to_owned(),
            fetch: |_, _, _, _| {
                let why = Unhad::IsAnother("its connector was removed".into());
                Box::pin(std::future::ready(Err(why)))
            },
        }
    }
}

impl fmt::Debug for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Provider")
    }
}

impl PartialEq for Provider {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
