use crate::connectors;
use meh_link::{
    api::{Index, sign_ins::SignInTo},
    place,
};
use meh_proto::id::{DeviceId, ProfileId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub to: SignInTo,
    pub name: String,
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
    let name = match to {
        SignInTo::Profile { profile, on } => {
            let its = index.state.profiles.get(&profile)?;
            format!("{}{}", its.name, on_which(index, profile, on))
        }
        SignInTo::Connector { connector } => connectors::row_of(index, connector)?.name,
    };
    Some(Row { to, name })
}

pub fn wanted(index: &Index) -> impl Iterator<Item = SignInTo> {
    let open = index.todos.iter().filter(|its| !its.is_put_off);
    open.filter_map(|its| its.what.sign_in())
}

pub fn of_profile(index: &Index, id: ProfileId) -> Vec<SignInTo> {
    let all = index.todos.iter().filter_map(|its| its.what.sign_in());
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
    use meh_link::{
        api::WorkerInfo,
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile},
    };
    use meh_proto::profile::{Account, Harness};

    #[test]
    fn it_says_which_account_and_where_only_if_that_isnt_clear() {
        let mut index = Index::default();
        let profile = ProfileId::made_at(1);
        let claude = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
            },
            group: None,
        };
        index.state.profiles.insert(profile, claude);
        let mut devices = vec![];
        let mut adds = |name: &str| {
            let id = DeviceId::made_at(1);
            let key = DeviceKey::generate().public();
            let its = Device::new(name.into(), DeviceKind::Computer, key);
            index.state.devices.insert(id, its);
            index.workers.insert(id, WorkerInfo::default());
            devices.push(id);
            let on = Some(devices[0]);
            let to = SignInTo::Profile { profile, on };
            row(&index, to).unwrap().words()
        };
        assert_eq!(adds("atlas"), "Sign in to Claude");
        assert_eq!(adds("forge"), "Sign in to Claude on atlas");
    }
}
