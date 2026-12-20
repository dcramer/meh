use super::{service::Session, was_removed};
use crate::gateway::{GatewayError, Result};
use meh_link::shared::{McpServer, State, Whose};
use meh_proto::extension::{Account, ours_in};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Place {
    Server(String),
    Account(Box<Account>),
    Nowhere,
}

impl Place {
    pub(super) fn of(settings: &State, whose: Whose) -> Result<Self> {
        let removed = || was_removed(whose);
        Ok(match whose {
            Whose::Connector(id) => {
                let its = settings.connectors.get(&id).ok_or_else(removed)?;
                match &its.server {
                    McpServer::Http { url, .. } => Self::Server(url.clone()),
                    McpServer::Command { .. } => Self::Nowhere,
                }
            }
            Whose::Extension(id) => {
                let kept = settings.extensions.get(id.as_str()).ok_or_else(removed)?;
                let ours =
                    ours_in(&kept.manifest).map_err(|why| GatewayError::Worker(why.into()))?;
                let account = ours.account.map(Box::new);
                account.map_or(Self::Nowhere, Self::Account)
            }
        })
    }

    pub(super) fn is_of(&self, session: &Session) -> bool {
        match (self, &session.made_for) {
            (Self::Server(url), None) => *url == session.server,
            (Self::Account(its), Some(then)) => its.is_what_was_signed_in_to(then),
            _ => false,
        }
    }
}
