use crate::{Gateway, View};
use meh_daemon_common::{
    mcp::Hidden,
    packs::{
        copy::Copy,
        listed::{Listed, Version},
    },
};
use meh_link::{rpc::RpcError, shared::ToolOwner};
use std::{fmt, pin::Pin, sync::Arc};

pub enum Unhad {
    IsAnother(String),
    ForNow(RpcError),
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
    pub all: fn(&View) -> Vec<ToolOwner>,
    pub says: fn(&View, ToolOwner) -> Option<Says>,
    pub secrets: fn(&View, ToolOwner) -> Hidden,
    pub fetch: fn(Gateway, ToolOwner, String, Version) -> Fetching,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            all: |_| vec![],
            says: |_, _| None,
            secrets: |_, _| Hidden::default(),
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
