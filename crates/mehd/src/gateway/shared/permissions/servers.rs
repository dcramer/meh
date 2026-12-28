use super::{Approval, Look};
use crate::{
    gateway::{
        Result,
        shared::sign_ins::{self, ServerAccess},
    },
    internet::Unreached,
};
use meh_link::answer::Failure;
use std::time::Duration;
use tokio::time::timeout;
use url::Url;

const LOOKED_UP_WITHIN: Duration = Duration::from_secs(15);

pub trait NamesServer {
    fn address(&self) -> &str;
}

impl Look {
    pub async fn has_public_address<A: NamesServer>(&self, approval: &Approval<A>) -> Result<bool> {
        let Self { gateway } = self;
        let url = Url::parse(approval.action().address()).ok();
        let Some(host) = url.as_ref().and_then(Url::host_str) else {
            return Ok(false);
        };
        let internet = gateway.with(|core| sign_ins::internet(&core.view()).clone());
        let checked = timeout(LOOKED_UP_WITHIN, internet.is_public(host)).await;
        match checked {
            Ok(Ok(is_public)) => Ok(is_public),
            Ok(Err(why @ Unreached::BehindAProxy)) => Err(Failure::from(why.to_string()).into()),
            Ok(Err(_)) | Err(_) => {
                Err(Failure::from(format!("the address of {host} couldn't be looked up")).into())
            }
        }
    }

    pub async fn check_access<A: NamesServer>(&self, approval: &Approval<A>) -> ServerAccess {
        let Self { gateway } = self;
        sign_ins::check_public_access(gateway, approval.action().address()).await
    }
}
