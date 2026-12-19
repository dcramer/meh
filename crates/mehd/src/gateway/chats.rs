use super::{Core, Gateway, Result, save::While};
use crate::now_ms;
use meh_link::shared::{Op, State};
use meh_proto::id::ProjectId;
use std::collections::BTreeSet;

fn missing(state: &State) -> Vec<Op> {
    let groups: BTreeSet<_> = state.profiles.values().map(|it| &it.group).collect();
    let has_one =
        |group: &Option<String>| state.chats().any(|id| state.projects[&id].group == *group);
    let without = groups.into_iter().filter(|group| !has_one(group));
    let new = without.flat_map(|group| {
        let id = ProjectId::made_at(now_ms());
        let name = match group {
            Some(group) => format!("Chats in {group}"),
            None => "Chats".to_owned(),
        };
        let within = group.clone().map(|group| Op::ProjectGroup {
            id,
            group: Some(group),
        });
        [Op::Project { id, name }, Op::ProjectForChats { id }]
            .into_iter()
            .chain(within)
    });
    new.collect()
}

pub(super) fn is_fixed(op: &Op, state: &State) -> bool {
    match op {
        Op::ProjectForChats { .. } => true,
        Op::Project { id, .. }
        | Op::ProjectGone { id }
        | Op::ProjectRemote { id, .. }
        | Op::ProjectGroup { id, .. }
        | Op::ProjectSetup { id, .. }
        | Op::ProjectLimits { id, .. }
        | Op::ProjectServer { id, .. } => state.is_for_chats(*id),
        _ => false,
    }
}

impl Gateway {
    pub(super) fn make_room_for_chats(&self, core: &mut Core, during: While) -> Result<()> {
        let missing = missing(core.shared.state());
        match missing.is_empty() {
            true => Ok(()),
            false => self.add(core, during, missing).map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::Profile;
    use meh_proto::{
        id::ProfileId,
        profile::{Account, Harness},
    };

    fn with_a_profile_in(groups: &[Option<&str>]) -> State {
        let mut state = State::default();
        for (at, group) in groups.iter().enumerate() {
            let profile = Profile {
                name: "Codex".to_owned(),
                harness: Harness::Codex,
                account: Account::key("sk-1234"),
                group: group.map(str::to_owned),
            };
            state
                .profiles
                .insert(ProfileId::made_at(at as u64), profile);
        }
        state
    }

    #[test]
    fn each_group_a_profile_is_in_gets_one_place_for_chats() {
        let mut state = with_a_profile_in(&[None, None, Some("Work")]);
        for op in missing(&state) {
            state.apply(op);
        }
        let chats = state.chats().map(|id| &state.projects[&id]);
        let chats: BTreeSet<_> = chats.map(|it| (&*it.name, it.group.as_deref())).collect();
        assert_eq!(
            chats,
            BTreeSet::from([("Chats", None), ("Chats in Work", Some("Work"))])
        );
        assert_eq!(missing(&state), []);
        assert_eq!(state.real_projects().count(), 0);
        for (id, profile) in &state.profiles {
            let chats = state.chats_of(*id).unwrap();
            assert_eq!(state.projects[&chats].group, profile.group);
        }
        assert_eq!(missing(&State::default()), []);
    }
}
