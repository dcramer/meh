use crate::{connectors, formatting, harness::shown};
use meh_link::{
    api::{Index, profiles::SignedInAccount, sign_ins::SignInTo},
    habitat::{HabitatKind, is_signed_in_on, validate_device_habitat},
    placement,
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Account,
};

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
    let has_others = could.any(|id| Some(*id) != on && placement::could_run(index, *id, profile));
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

fn whose_key(index: &Index, profile: ProfileId) -> Option<String> {
    let its = index.state.profiles.get(&profile)?;
    match &its.account {
        Account::ApiKey { .. } => Some(shown(&index.state, its.harness).key.from),
        Account::Provider {
            account: Some(_), ..
        } => None,
        account => Some(index.state.provider_name(account.provider()?)),
    }
}

pub fn key_refused(index: &Index, profile: ProfileId) -> Option<String> {
    let whose = whose_key(index, profile)?;
    Some(format!("{whose} rejected this API key"))
}

pub fn has_key(account: &Account) -> bool {
    matches!(
        account,
        Account::ApiKey { .. } | Account::Provider { account: None, .. }
    )
}

pub fn button(account: &Account) -> &'static str {
    match has_key(account) {
        true => "Replace key",
        false => "Sign in",
    }
}

pub fn not_signed_in(index: &Index, to: SignInTo) -> String {
    match to {
        SignInTo::Profile { profile, .. } if let Some(why) = key_refused(index, profile) => why,
        SignInTo::Profile { profile, on } => {
            let what = match on.map(|on| index.missing_sign_in_habitat(on, profile)) {
                Some(HabitatKind::Sandbox) => " for sandboxes",
                _ => "",
            };
            format!("Not signed in{what}{}", on_which(index, profile, on))
        }
        SignInTo::Connector { .. } => "Not signed in".to_owned(),
    }
}

pub fn is_set_up(profile: ProfileId, found: &[SignedInAccount]) -> bool {
    found.iter().any(|its| its.profiles.contains(&profile))
}

pub fn not_set_up(index: &Index, its: &Profile, on: DeviceId) -> String {
    let (agent, on) = (its.harness.name(), index.state.device_name(on));
    let way = formatting::account(&index.state, its.harness, &its.account);
    format!("{agent} on {on} isn't set up for {way}. Set it up on that device, then try again.")
}

pub fn lacks(
    index: &Index,
    kind: HabitatKind,
    device: DeviceId,
    profile: ProfileId,
) -> Option<HabitatKind> {
    validate_device_habitat(index, kind, device).ok()?;
    (!is_signed_in_on(index, kind, device, profile)).then_some(kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::WorkerInfo, habitat::SandboxAvailability, keys::DeviceKey, pairing::DeviceKind,
        shared::Device,
    };
    use meh_proto::profile::Harness;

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
                organization: None,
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

        let on = devices[0];
        let to = SignInTo::Profile {
            profile,
            on: Some(on),
        };
        assert_eq!(not_signed_in(&index, to), "Not signed in on atlas");
        index.state.habitat = HabitatKind::Sandbox;
        let info = index.workers.get_mut(&on).unwrap();
        info.habitats.sandboxes = Some(SandboxAvailability::Ready);
        info.agents.profiles.insert(profile);
        let words = not_signed_in(&index, to);
        assert_eq!(words, "Not signed in for sandboxes on atlas");
    }
}
