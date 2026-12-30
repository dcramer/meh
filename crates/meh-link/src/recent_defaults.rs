use crate::{
    api::{Index, Listed},
    placement,
    shared::Where,
};
use meh_proto::{
    event::ModelChoice,
    id::{ChatId, DeviceId, ProfileId},
    thread::ThreadTarget,
};

fn is_an_empty_space(listed: &Listed) -> bool {
    listed.target.space().is_some() && listed.summary.seq == 0
}

fn yours(index: &Index) -> impl Iterator<Item = &Listed> {
    let newest_first = index.threads.iter().rev().map(|(_, listed)| listed);
    newest_first.filter(|its| {
        its.summary.parent.is_none() && !is_an_empty_space(its) && !its.is_hidden_automation()
    })
}

fn in_target(index: &Index, target: ThreadTarget) -> impl Iterator<Item = &Listed> {
    let its = yours(index).filter(move |listed| listed.target == target);
    let is_chat = target.is_chat();
    let chats = yours(index).filter(move |its| is_chat && its.target.is_chat());
    let any = yours(index).filter(move |_| is_chat);
    its.chain(chats).chain(any)
}

pub fn device(index: &Index, target: impl Into<ThreadTarget>) -> Option<DeviceId> {
    in_target(index, target.into())
        .next()
        .map(|listed| listed.worker)
}

pub fn profile(index: &Index, target: impl Into<ThreadTarget>) -> Option<ProfileId> {
    let target = target.into();
    let mut profiles = in_target(index, target).map(|listed| listed.summary.profile);
    profiles.find(|profile| placement::suits(&index.state, target, *profile))
}

fn profile_for_chats(index: &Index) -> Option<ProfileId> {
    let state = &index.state;
    let chats = yours(index).filter(|listed| listed.target.is_chat());
    let mut profiles = chats.chain(yours(index)).map(|its| its.summary.profile);
    profiles.find(|id| state.chat_of(*id).is_some() && state.is_on(*id))
}

pub fn chats(index: &Index, picked: Option<ProfileId>) -> Option<ChatId> {
    let state = &index.state;
    if let Some(its) = picked.and_then(|profile| state.chat_of(profile)) {
        return Some(its);
    }
    let first = *state.chats.keys().next()?;
    let last = profile_for_chats(index);
    let last = last.and_then(|profile| state.chat_of(profile));
    let ready = || {
        let mut profiles = state.profiles.keys();
        let ready = profiles.find(|id| {
            let chats = state.chat_of(**id);
            chats.is_some_and(|its| {
                placement::pick(index, its, **id, None, &Where::Anywhere).is_ok()
            })
        });
        state.chat_of(*ready?)
    };
    let any_with_profile = || state.profiles_on().find_map(|(id, _)| state.chat_of(*id));
    last.or_else(ready)
        .or_else(any_with_profile)
        .or(Some(first))
}

pub fn each<T: PartialEq>(index: &Index, of: impl Fn(&Listed) -> T) -> Vec<T> {
    let mut used = vec![];
    for one in yours(index).map(of) {
        if !used.contains(&one) {
            used.push(one);
        }
    }
    used
}

pub fn choice_of_profile(index: &Index, profile: ProfileId) -> Option<ModelChoice> {
    let last = yours(index).find(|listed| listed.summary.profile == profile)?;
    Some(last.summary.choice.clone())
}

pub fn choice(
    index: &Index,
    target: impl Into<ThreadTarget>,
    profile: ProfileId,
) -> Option<ModelChoice> {
    let target = target.into();
    let with_it = || yours(index).filter(|listed| listed.summary.profile == profile);
    let here = with_it().find(|listed| listed.target == target);
    let last = here.or_else(|| with_it().next())?;
    Some(last.summary.choice.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::{Profile, Project};
    use meh_proto::{
        event::{Event, EventKind},
        id::{ProjectId, SpaceId, ThreadId},
        profile::{Account, Harness},
        thread::Summary,
    };

    struct Bench {
        index: Index,
        next: u64,
    }

    impl Bench {
        fn thread(
            &mut self,
            project: ProjectId,
            profile: ProfileId,
            model: &str,
            parent: Option<ThreadId>,
        ) -> ThreadId {
            self.next += 1;
            let kind = EventKind::Created {
                title: "t".into(),
                profile,
                choice: ModelChoice {
                    model: model.into(),
                    effort: None,
                },
                parent,
                is_sandboxed: false,
            };
            let (seq, at_ms) = (1, 1);
            let summary = Summary::start(&Event { seq, at_ms, kind }).unwrap();
            let (id, worker) = (ThreadId::made_at(self.next), DeviceId::made_at(self.next));
            let listed = Listed::new(worker, project, summary);
            self.index.threads.insert(id, listed);
            id
        }

        fn profile(&mut self, n: u64) -> ProfileId {
            let profile = Profile {
                name: "Codex".into(),
                harness: Harness::Codex,
                account: Account::key("sk-1234"),
                group: None,
            };
            let id = ProfileId::made_at(n);
            self.index.state.profiles.insert(id, profile);
            id
        }
    }

    #[test]
    fn a_project_starts_with_what_you_used_there_last() {
        let (index, next) = (Index::default(), 0);
        let mut bench = Bench { index, next };
        let [api, web] = [1, 2].map(ProjectId::made_at);
        for project in [api, web] {
            let projects = &mut bench.index.state.projects;
            projects.insert(project, Project::default());
        }
        let (a, b) = (bench.profile(1), bench.profile(2));
        assert_eq!(profile(&bench.index, api), None);

        bench.thread(api, a, "small", None);
        let mine = bench.thread(api, b, "big", None);
        bench.thread(web, a, "other", None);
        bench.thread(api, a, "agents-own", Some(mine));
        let of = |choice: Option<ModelChoice>| choice.map(|choice| choice.model);
        assert_eq!(
            profile(&bench.index, api),
            Some(b),
            "not what an agent used"
        );
        assert_eq!(
            device(&bench.index, api),
            Some(bench.index.threads[&mine].worker)
        );
        assert_eq!(of(choice(&bench.index, api, a)).as_deref(), Some("small"));
        assert_eq!(of(choice(&bench.index, web, b)).as_deref(), Some("big"));
        let space = bench.thread(api, a, "unsent", None);
        let listed = bench.index.threads.get_mut(&space).unwrap();
        listed.target = SpaceId::made_at(1).into();
        listed.changes(|its| its.seq = 0);
        assert_eq!(
            of(choice_of_profile(&bench.index, a)).as_deref(),
            Some("other"),
            "an empty space used nothing yet"
        );
        let used = each(&bench.index, |its| its.summary.profile);
        assert_eq!(used, [a, b], "each once, the last one first");
        assert_eq!(
            each(&bench.index, |its| its.target),
            [web, api].map(Into::into)
        );

        let its = bench.index.state.profiles.get_mut(&b).unwrap();
        its.group = Some("Work".into());
        assert_eq!(
            profile(&bench.index, api),
            Some(a),
            "that one is for others now"
        );
    }

    #[test]
    fn chats_prefers_a_room_that_has_a_profile_over_a_space_only_group_room() {
        let mut bench = Bench {
            index: Index::default(),
            next: 0,
        };
        let space_only = ChatId::made_at(1);
        let default_chat = ChatId::made_at(2);
        bench.index.state.chats.insert(
            space_only,
            crate::shared::ChatRoom {
                group: Some("Personal".into()),
                ..Default::default()
            },
        );
        bench
            .index
            .state
            .chats
            .insert(default_chat, crate::shared::ChatRoom::default());
        bench.profile(1);
        assert_eq!(chats(&bench.index, None), Some(default_chat));
    }
}
