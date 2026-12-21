use crate::{connectors, extensions};
use meh_link::{
    api::{
        Index,
        sign_ins::{SignInTo, WantedSignIn},
    },
    place,
    shared::Whose,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Logo {
    Agent(Harness),
    Extension(String),
    Site(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub to: SignInTo,
    pub name: String,
    pub logo: Logo,
}

impl Row {
    pub fn words(&self) -> String {
        format!("Sign in to {}", self.name)
    }
}

fn on_which(index: &Index, profile: ProfileId, on: Option<DeviceId>) -> String {
    let mut could = index.workers.keys();
    let has_others =
        could.any(|id| Some(*id) != on && place::could_use(&index.state, *id, profile));
    match on.filter(|_| has_others) {
        Some(on) => format!(" on {}", index.state.device_name(on)),
        None => String::new(),
    }
}

pub fn row(index: &Index, to: SignInTo) -> Option<Row> {
    let (name, logo) = match to {
        SignInTo::Profile { profile, on } => {
            let its = index.state.profiles.get(&profile)?;
            let name = format!("{}{}", its.name, on_which(index, profile, on));
            (name, Logo::Agent(its.harness))
        }
        SignInTo::Connector { connector } => {
            let its = connectors::row_of(index, connector)?;
            let logo = match connector {
                Whose::Extension(id) => Logo::Extension(extensions::icon_of(&index.state, id)),
                Whose::Connector(_) => Logo::Site(its.site),
            };
            (its.name, logo)
        }
    };
    Some(Row { to, name, logo })
}

fn open(index: &Index) -> impl Iterator<Item = &WantedSignIn> {
    let all = index.wanted_sign_ins.iter();
    all.filter(|its| !its.is_put_off)
}

pub fn rows(index: &Index) -> Vec<Row> {
    open(index).filter_map(|its| row(index, its.to)).collect()
}

pub fn line(rows: &[Row]) -> Option<String> {
    match rows {
        [] => None,
        [only] => Some(only.words()),
        several => Some(format!("Sign in to {} accounts", several.len())),
    }
}

pub fn newest_ms(index: &Index) -> Option<u64> {
    open(index).map(|its| its.since_ms).max()
}

pub fn of_profile(index: &Index, id: ProfileId) -> Vec<SignInTo> {
    let all = index.wanted_sign_ins.iter().map(|its| its.to);
    let its = all.filter(|to| matches!(to, SignInTo::Profile { profile, .. } if *profile == id));
    its.collect()
}

pub fn not_signed_in(index: &Index, to: SignInTo) -> String {
    match to {
        SignInTo::Profile { profile, on } => {
            format!("Not signed in{}", on_which(index, profile, on))
        }
        SignInTo::Connector { .. } => "Not signed in".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::news;
    use meh_link::{
        api::{WorkerInfo, connectors::ConnectorState},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Connector, Device, For, McpServer, Profile},
    };
    use meh_proto::{id::ConnectorId, profile::Account, thread::State};

    fn device(index: &mut Index, at: u64, name: &str) -> DeviceId {
        let id = DeviceId::made_at(at);
        let key = DeviceKey::generate().public();
        let its = Device::new(name.into(), DeviceKind::Computer, key);
        index.state.devices.insert(id, its);
        index.workers.insert(id, WorkerInfo::default());
        id
    }

    #[test]
    fn one_line_says_which_account_and_where_only_if_that_isnt_clear() {
        let mut index = Index::default();
        let profile = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
        };
        let claude = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        };
        index.state.profiles.insert(profile, claude);
        let on = Some(device(&mut index, 1, "atlas"));
        let wants = |to| WantedSignIn {
            to,
            since_ms: 5,
            is_put_off: false,
            runs_nothing: false,
        };
        assert_eq!((line(&rows(&index)), news(&index)), (None, None));
        index.wanted_sign_ins = vec![wants(SignInTo::Profile { profile, on })];
        let says = |index: &Index| line(&rows(index)).unwrap();
        assert_eq!(says(&index), "Sign in to Claude");
        device(&mut index, 2, "forge");
        assert_eq!(says(&index), "Sign in to Claude on atlas");
        assert_eq!(news(&index), Some(State::NeedsYou));
        index.notifications.seen_ms = 5;
        assert_eq!(news(&index), None, "the bell was opened since");

        let id = ConnectorId::made_at(1);
        let linear = Connector {
            name: "Linear".into(),
            server: McpServer::Http {
                url: "https://mcp.linear.app/mcp".into(),
                secrets: [].into(),
                sign_in: true,
            },
            is_for: For::Every,
        };
        index.state.connectors.insert(id, linear);
        index.connectors.insert(id, ConnectorState::default());
        let connector = id.into();
        index
            .wanted_sign_ins
            .push(wants(SignInTo::Connector { connector }));
        assert_eq!(says(&index), "Sign in to 2 accounts");
        index.wanted_sign_ins[0].is_put_off = true;
        assert_eq!(says(&index), "Sign in to Linear");
    }
}
