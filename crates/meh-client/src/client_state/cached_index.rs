use crate::local::{LocalStore, Packed, collections::TheList};
use meh_link::api::Index;

pub(super) fn get(local: &LocalStore) -> Option<(u64, Index)> {
    let Packed((heard_ms, mut index)) = local.items::<TheList>().get(&())?;
    index.state.only_facts();
    index.projects_to_chats();
    Some((heard_ms, index))
}

pub(super) fn put(local: &LocalStore, heard_ms: u64, index: &Index) {
    let mut index = index.clone();
    index.threads.retain(|_, listed| listed.summary.seq > 0);
    index.agent_sign_ins.clear();
    index.slow_move = None;
    if !index.knows_chats {
        index.chats_to_projects();
    }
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

    #[tokio::test]
    async fn an_old_index_and_offline_start_are_chats_before_reconnecting() {
        use crate::{
            client_state::{ClientState, Stores},
            outbox::To,
            sidebar::tests::Bench,
        };
        use meh_proto::id::ThreadId;
        use serde_json::json;
        let mut bench = Bench::new();
        let chat = bench.chats_in(None);
        let previous = bench.chat(chat, "Before");
        bench.index.knows_chats = false;
        let thread = ThreadId::made_at(4);
        let start = serde_json::from_value(json!({
            "id":thread, "project":chat, "profile":bench.index.threads[&previous].summary.profile,
            "on":{"on":"computer","id":bench.worker},"choice":{"model":"m"}, "content":[]
        }))
        .unwrap();
        let mut stores = Stores::memory();
        put(&stores.local, 2, &bench.index);
        let Packed((_, saved)) = stores.local.items::<TheList>().get(&()).unwrap();
        assert!(saved.state.projects[&chat.as_project()].is_for_chats);
        assert_eq!(saved.threads[&previous].target, chat.as_project().into());
        let link = std::sync::Arc::<crate::link::stub_gateway::Says>::default().link();
        let id = stores.outbox.start(link.paired().gateway, start, vec![], 4);
        let (mut board, _) = ClientState::new(stores);
        board.recalls();
        assert!(!board.index.knows_chats);
        assert!(!board.index.state.projects.contains_key(&chat.as_project()));
        assert_eq!(board.index.threads[&previous].target, chat.into());
        assert_eq!(board.index.threads[&thread].target, chat.into());
        board.connects(link);
        let To::NewThread(start) = &board.outbox().get(id).unwrap().to else {
            panic!()
        };
        assert_eq!(start.target, chat.into());
    }

    #[test]
    fn a_kept_list_is_as_old_as_when_the_app_stopped_listening() {
        use crate::client_state::{ClientState, Stores};
        let (mut board, _happened) = ClientState::new(Stores::memory());
        (board.has_the_list, board.is_listening, board.heard_ms) = (true, true, 2);
        put(&board.local, 2, &Index::default());
        board.stop_listening();
        let (heard_ms, _) = get(&board.local).expect("it was kept");
        assert!(heard_ms > 2, "{heard_ms}");
        assert_eq!(heard_ms, board.heard_ms);
    }
}
