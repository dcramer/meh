use super::*;
use crate::{
    habitat::{Worktree, checked_out},
    repository::fixture::words_in,
    store::Change,
};

impl Bench {
    fn tree(&self, thread: ThreadId) -> Worktree {
        let tree = self.worker.local(thread).unwrap().worktree;
        let checked_out = checked_out(&tree).unwrap();
        assert_eq!(checked_out.as_deref(), Some(tree.branch.as_str()));
        tree
    }

    async fn agent_calls_it(&self, title: &str) {
        self.fake.durable(DurableOutput::Title(title.into()));
        self.is_settled().await;
    }
}

#[tokio::test]
async fn a_threads_first_title_names_its_branch_while_the_agent_works() {
    let mut bench = Bench::new();
    let thread = bench.thread("I wonder if it races").await;
    bench.started().await;
    let before = bench.tree(thread);
    assert_eq!(words_in(&before.branch), "i-wonder-if-it-races");

    let mut updates = bench.worker.updates();
    bench.agent_calls_it("Fix the race").await;
    let after = bench.tree(thread);
    assert_eq!(words_in(&after.branch), "fix-the-race");
    assert_eq!(
        (after.folder(), &after.base),
        (before.folder(), &before.base)
    );
    let is_told = |update| matches!(update, Update::BranchNamed { .. });
    assert!(std::iter::from_fn(|| updates.try_recv().ok()).any(is_told));

    bench
        .worker
        .rename(thread, "Something else".into())
        .await
        .unwrap();
    bench.is_settled().await;
    assert_eq!(words_in(&bench.tree(thread).branch), "fix-the-race");
    bench.finish().await;
    assert_eq!(bench.fake.heard(), ["send I wonder if it races"]);
}

#[tokio::test]
async fn a_title_from_a_person_names_the_branch_if_its_the_first() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.worker.rename(thread, "Mine".into()).await.unwrap();
    bench.agent_calls_it("Theirs").await;
    assert_eq!(words_in(&bench.tree(thread).branch), "mine");
}

#[tokio::test]
async fn a_branch_other_threads_were_told_of_keeps_its_name() {
    let mut bench = Bench::new();
    let parent = bench.thread("parent").await;
    bench.started().await;
    let started = EventKind::SubthreadStarted {
        thread: ThreadId::made_at(9),
        title: "Part".into(),
        files: vec![],
    };
    bench.worker.record(parent, started).await.unwrap();
    bench.agent_calls_it("Better").await;
    assert_eq!(words_in(&bench.tree(parent).branch), "parent");
    bench.finish().await;

    let new = NewThread {
        parent: Some(parent),
        ..bench.new_thread("child")
    };
    let child = bench.worker.create(new).await.unwrap();
    bench.started().await;
    bench.agent_calls_it("Better").await;
    assert_eq!(words_in(&bench.tree(child).branch), "child");
}

#[tokio::test]
async fn a_branch_named_just_before_meh_stopped_isnt_lost() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let mut before = bench.worker.local(thread).unwrap();
    bench.agent_calls_it("Fix the race").await;
    bench.finish().await;
    bench.is_settled().await;

    before.names_its_branch = true;
    let forgets = Change {
        local: Some(before),
        ..Change::default()
    };
    let store = &bench.worker.shared.store;
    store
        .with(|store| store.commit(thread, now_ms(), &forgets))
        .unwrap();
    bench.restart();
    bench.is_settled().await;
    assert_eq!(words_in(&bench.tree(thread).branch), "fix-the-race");
}
