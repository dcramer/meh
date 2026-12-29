use super::{
    adding::{self, ByHand},
    keys::NewSecret,
    presets, requested,
};
use crate::{
    GatewayError, Result, Step, View,
    shared::{
        permissions::{Approval, GuardedAction, Look, Moot, NamesServer, Outcome, Prompt},
        sign_ins::ServerAccess,
    },
};
use meh_link::api::{
    Scope,
    connectors::{Needs, NewKey},
};
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};

const ISNT_PUBLIC: &str = "that address leads to this computer or the local network, so nothing \
     was added. The person can add it themselves, under Settings > Connectors";
const ONLY_IN_SETTINGS: &str = "that can only be added under Settings > Connectors";

#[derive(Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case", deny_unknown_fields)]
pub enum AddServer {
    Request {
        address: String,
        project: ProjectId,
    },
    #[serde(skip)]
    Hand(Box<ByHand>),
}

pub enum Prepared {
    Checked(ServerAccess),
    ByHand {
        keys: Vec<NewSecret>,
        key: Option<NewKey>,
    },
}

impl NamesServer for AddServer {
    fn address(&self) -> &str {
        match self {
            Self::Request { address, .. } => address,
            Self::Hand(_) => "",
        }
    }
}

impl GuardedAction for AddServer {
    const NAME: &'static str = "connector_add";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = Prepared;

    fn subject(&self) -> String {
        let address = self.address();
        let host = address.split('/').nth(2).unwrap_or_default();
        match requested::known_at(address) {
            Some(_) => address,
            None => host,
        }
        .to_owned()
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        Ok(match self {
            Self::Request { address, project } => requested::prompt(view, address, *project),
            Self::Hand(_) => Err(Moot::Gone(ONLY_IN_SETTINGS.to_owned())),
        })
    }

    async fn why_not(look: &Look, approval: &Approval<Self>) -> Result<Option<String>> {
        if requested::known_at(approval.action().address()).is_some() {
            return Ok(None);
        }
        let is_public = look.has_public_address(approval).await?;
        Ok((!is_public).then(|| ISNT_PUBLIC.to_owned()))
    }

    async fn prepare(look: &Look, approval: &Approval<Self>) -> Result<Prepared> {
        let known: Option<&presets::Popular> = requested::known_at(approval.action().address());
        Ok(Prepared::Checked(match known.map(|it| &it.needs) {
            Some(Needs::SignIn) => ServerAccess::NeedsSignIn,
            _ => look.check_access(approval).await,
        }))
    }

    fn apply(step: &mut Step, approval: Approval<Self>, prepared: Prepared) -> Result<Outcome> {
        match (approval.into_action(), prepared) {
            (Self::Request { address, project }, Prepared::Checked(access)) => {
                requested::save(step, &address, project, access)
            }
            (Self::Hand(its), Prepared::ByHand { keys, key }) => {
                adding::save(step, *its, keys, key.as_ref())
            }
            _ => Err(GatewayError::Worker(ONLY_IN_SETTINGS.into())),
        }
    }
}
