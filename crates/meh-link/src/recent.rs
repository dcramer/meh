use crate::{
    api::{Index, Listed},
    place,
};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId},
};

fn yours(index: &Index) -> impl Iterator<Item = &Listed> {
    let newest_first = index.threads.iter().rev().map(|(_, listed)| listed);
    newest_first.filter(|listed| listed.summary.parent.is_none())
}

pub fn device(index: &Index, project: ProjectId) -> Option<DeviceId> {
    let mut threads = yours(index).filter(|listed| listed.project == project);
    threads.next().map(|listed| listed.worker)
}

pub fn profile(index: &Index, project: ProjectId) -> Option<ProfileId> {
    let threads = yours(index).filter(|listed| listed.project == project);
    let mut profiles = threads.map(|listed| listed.summary.profile);
    profiles.find(|profile| place::allows(&index.state, project, *profile))
}

pub fn choice(index: &Index, project: ProjectId, profile: ProfileId) -> Option<ModelChoice> {
    let with_it = || yours(index).filter(|listed| listed.summary.profile == profile);
    let here = with_it().find(|listed| listed.project == project);
    let last = here.or_else(|| with_it().next())?;
    Some(last.summary.choice.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::{Profile, Project};
    use meh_proto::{
        event::{Event, EventKind},
        id::ThreadId,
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
            };
            let (seq, at_ms) = (1, 1);
            let summary = Summary::start(&Event { seq, at_ms, kind }).unwrap();
            let (id, worker) = (ThreadId::made_at(self.next), DeviceId::made_at(self.next));
            let listed = Listed {
                worker,
                project,
                summary,
                pr: None,
            };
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

        let its = bench.index.state.profiles.get_mut(&b).unwrap();
        its.group = Some("Work".into());
        assert_eq!(
            profile(&bench.index, api),
            Some(a),
            "that one is for others now"
        );
    }
}
