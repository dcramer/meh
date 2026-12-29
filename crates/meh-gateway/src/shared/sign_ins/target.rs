use super::{service::Session, was_removed};
use crate::{GatewayError, Result};
use meh_link::shared::{McpServer, State, ToolOwner};
use meh_proto::extension::{Account, is_own, ours_in};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Place {
    Server(String),
    Account(Box<Account>),
    Shipped(Box<Account>),
    Nowhere,
}

impl Place {
    pub(super) fn of(settings: &State, whose: ToolOwner) -> Result<Self> {
        let removed = || was_removed(whose);
        Ok(match whose {
            ToolOwner::Connector(id) => {
                let its = settings.connectors.get(&id).ok_or_else(removed)?;
                match &its.server {
                    McpServer::Http { url, .. } => Self::Server(url.clone()),
                    McpServer::Command { .. } => Self::Nowhere,
                }
            }
            ToolOwner::Extension(id) => {
                let kept = settings.extensions.get(id.as_str());
                let kept = kept.filter(|_| settings.has_on(id.as_str()));
                let kept = kept.ok_or_else(removed)?;
                let ours =
                    ours_in(&kept.manifest).map_err(|why| GatewayError::Worker(why.into()))?;
                let account = ours.account.map(Box::new);
                let place = match is_own(id.as_str()) {
                    true => Self::Account,
                    false => Self::Shipped,
                };
                account.map_or(Self::Nowhere, place)
            }
        })
    }

    pub(super) fn is_of(&self, session: &Session) -> bool {
        match (self, &session.made_for) {
            (Self::Server(url), None) => *url == session.server,
            (Self::Account(its), Some(then)) => its.is_what_was_signed_in_to(then),
            (Self::Shipped(its), Some(then)) => its.is_that_of_another_build(then),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{InstalledExtension, Package};
    use serde_json::json;

    #[test]
    fn another_build_of_meh_keeps_a_sign_in_and_another_file_of_yours_doesnt() {
        let place = |id: &str, client: &str| {
            let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
                "client": client, "hosts": {"acme.dev": "Bearer"}});
            let ours = json!({"api": 11, "account": account});
            let manifest = json!({"extensions": {"tools.meh": ours}}).to_string();
            let kept = InstalledExtension::without_files(&Package::new(manifest, ""));
            let mut settings = State::default();
            settings.extensions.insert(id.to_owned(), kept);
            Place::of(&settings, ToolOwner::Extension(id.parse().unwrap())).unwrap()
        };
        let session = |account: &Account| {
            let session = json!({"server": "https://acme.dev", "who": null, "made_for": account,
                "client": {"id": "c1", "secret": null, "sends_secret_in_body": false,
                    "token_endpoint": "https://acme.dev/t", "revocation_endpoint": null},
                "tokens": null});
            Session::read(&session.to_string()).unwrap()
        };
        let Place::Account(then) = place("own:acme", "c1") else {
            panic!("it's yours");
        };
        let session = session(&then);
        for (id, client, is_kept) in [
            ("acme", "", true),
            ("acme", "c2", true),
            ("own:acme", "c1", true),
            ("own:acme", "c2", false),
            ("own:acme", "", false),
        ] {
            assert_eq!(place(id, client).is_of(&session), is_kept, "{id} {client}");
        }
    }
}
