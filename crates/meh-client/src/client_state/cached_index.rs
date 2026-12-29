use crate::local::{LocalStore, Packed, collections::TheList};
use meh_link::api::Index;

pub(super) fn get(local: &LocalStore) -> Option<(u64, Index)> {
    let Packed((heard_ms, mut index)) = local.items::<TheList>().get(&())?;
    index.state.only_facts();
    Some((heard_ms, index))
}

pub(super) fn put(local: &LocalStore, heard_ms: u64, index: &Index) {
    let mut index = index.clone();
    index.threads.retain(|_, listed| listed.summary.seq > 0);
    index.agent_sign_ins.clear();
    index.slow_move = None;
    local.items::<TheList>().put(&(), Packed((heard_ms, index)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{
        Listed,
        profiles::{AgentSignIn, AgentSignInIs},
    };
    use meh_proto::{
        extension::InstalledExtension,
        id::{DeviceId, ProfileId, ProjectId, ThreadId},
        profile::Harness,
    };
    use meh_testing::thread_summary;

    #[test]
    fn what_an_older_app_kept_is_read_without_its_manifests() {
        let mut index = Index::default();
        let kept = InstalledExtension::without_files(&meh_bundle::package("sentry"));
        index.state.extensions.insert("sentry".to_owned(), kept);
        let expected = index.state.clone().with_facts().extension_facts;
        let local = LocalStore::memory();
        put(&local, 1, &index);
        let (_, kept) = get(&local).expect("it was kept");
        assert!(kept.state.extensions.is_empty());
        assert_eq!(kept.state.extension_facts, expected);
    }

    #[test]
    fn a_sign_ins_code_isnt_kept() {
        let mut index = Index::default();
        let summary = thread_summary("a", ProfileId::made_at(1), 1);
        let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
        index.threads.insert(ThreadId::made_at(1), listed);
        let its = AgentSignIn {
            run: 7,
            device: DeviceId::made_at(2),
            harness: Harness::IN_MEH[0],
            terminal: None,
            is: AgentSignInIs::Open {
                url: "https://claude.ai/oauth".into(),
                code: Some("K7Q4".into()),
                codes_refused: 0,
            },
        };
        index.agent_sign_ins.insert(ProfileId::made_at(5), its);
        let local = LocalStore::memory();
        put(&local, 1, &index);
        let (_, kept) = get(&local).expect("it was kept");
        assert!(kept.agent_sign_ins.is_empty());
        assert_eq!(kept.threads.len(), index.threads.len());
    }
}
