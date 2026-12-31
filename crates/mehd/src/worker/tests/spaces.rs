use super::*;
use meh_proto::id::SpaceId;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

struct Inputs {
    rev: AtomicU64,
    are_overridden: AtomicBool,
    is_missing: AtomicBool,
}

impl Bench {
    fn prepares_spaces(&self, inputs: &Arc<Inputs>) {
        let inputs = inputs.clone();
        self.worker.prepare_spaces_with(Arc::new(move |_| {
            if inputs.is_missing.load(Ordering::SeqCst) {
                return Err("the folder of this space isn't on this device".to_owned());
            }
            Ok(PreparedSpace {
                inputs_rev: inputs.rev.load(Ordering::SeqCst),
                are_overridden: inputs.are_overridden.load(Ordering::SeqCst),
            })
        }));
    }

    async fn space(&mut self) -> (ThreadId, Arc<Inputs>) {
        let inputs = Arc::new(Inputs {
            rev: 1.into(),
            are_overridden: false.into(),
            is_missing: false.into(),
        });
        self.prepares_spaces(&inputs);
        let folder = self.dir.join("space");
        std::fs::create_dir(&folder).unwrap();
        let new = NewThread {
            target: SpaceId::made_at(1).into(),
            opens: Some(HabitatLocation::Space),
            repo: folder,
            root: PathBuf::new(),
            from: String::new(),
            ..self.new_thread("one")
        };
        let thread = self.worker.create(new).await.unwrap();
        self.started().await;
        (thread, inputs)
    }
}

#[tokio::test]
async fn an_agent_hears_once_that_space_settings_changed() {
    let mut bench = Bench::new();
    let (thread, inputs) = bench.space().await;
    assert!(bench.worker.is_space(thread) && bench.worker.is_plain_folder(thread));
    assert_eq!(bench.last_heard(), "send one", "it reads that anyway");
    bench.finish().await;
    inputs.rev.store(2, Ordering::SeqCst);
    bench.tell(thread, "two").await;
    bench.started().await;
    let heard = bench.last_heard();
    assert!(
        heard.contains("Space settings changed")
            && heard.contains("AGENTS.md")
            && heard.contains("two"),
        "{heard}"
    );
    assert!(!heard.contains("the person"), "{heard}");
    bench.finish().await;
    bench.restart();
    bench.prepares_spaces(&inputs);
    bench.tell(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.last_heard(), "send three");
}

#[tokio::test]
async fn a_coordinator_skips_the_change_notice_for_its_own_update() {
    let mut bench = Bench::new();
    let (thread, inputs) = bench.space().await;
    bench
        .worker
        .note_space_inputs_seen(thread, 2)
        .await
        .unwrap();
    inputs.rev.store(2, Ordering::SeqCst);
    bench.finish().await;
    bench.tell(thread, "two").await;
    bench.started().await;
    assert_eq!(bench.last_heard(), "send two");

    bench
        .worker
        .note_space_inputs_seen(thread, 4)
        .await
        .unwrap();
    inputs.rev.store(4, Ordering::SeqCst);
    bench.finish().await;
    bench.tell(thread, "three").await;
    bench.started().await;
    let heard = bench.last_heard();
    assert!(
        heard.contains("Space settings changed") && heard.contains("three"),
        "{heard}"
    );
}

#[tokio::test]
async fn a_session_that_starts_over_doesnt_need_to_hear_it() {
    let mut bench = Bench::new();
    let (thread, inputs) = bench.space().await;
    bench.finish().await;
    inputs.rev.store(2, Ordering::SeqCst);
    let session = bench.fake.0.lock().unwrap().session.clone();
    bench.fake.0.lock().unwrap().gone.push(session);
    bench.restart();
    bench.prepares_spaces(&inputs);
    bench.tell(thread, "two").await;
    bench.started().await;
    assert!(!bench.last_heard().contains("linked projects"));
}

#[tokio::test]
async fn a_space_without_its_folder_says_so_and_goes_on_once_its_back() {
    let mut bench = Bench::new();
    let (thread, inputs) = bench.space().await;
    bench.finish().await;
    inputs.is_missing.store(true, Ordering::SeqCst);
    bench.tell(thread, "two").await;
    bench.is_settled().await;
    assert_eq!(bench.last_heard(), "send one");
    let events = bench.worker.after(thread, 0, 100).unwrap();
    let says = |event: &Event| format!("{:?}", event.kind).contains("isn't on this device");
    assert!(events.iter().any(says), "{events:#?}");
    inputs.is_missing.store(false, Ordering::SeqCst);
    bench.tell(thread, "three").await;
    bench.started().await;
    let heard = bench.last_heard();
    assert!(heard.contains("two") && heard.contains("three"), "{heard}");
}

#[tokio::test]
async fn you_hear_once_that_something_overrides_the_brief() {
    let mut bench = Bench::new();
    let (thread, inputs) = bench.space().await;
    let warned = |bench: &Bench| {
        let is_it = |kind: &EventKind| matches!(kind, EventKind::Note { text, .. } if text.contains("AGENTS.override.md"));
        bench.times(thread, is_it)
    };
    bench.finish().await;
    assert_eq!(warned(&bench), 0);
    inputs.are_overridden.store(true, Ordering::SeqCst);
    for text in ["two", "three"] {
        bench.tell(thread, text).await;
        bench.started().await;
        bench.finish().await;
    }
    assert_eq!(warned(&bench), 1);
}

#[tokio::test]
async fn a_space_keeps_its_folder_when_its_archived_or_deleted() {
    let mut bench = Bench::new();
    let (thread, _) = bench.space().await;
    bench.finish().await;
    let folder = bench.dir.join("space");
    std::fs::write(folder.join("MEMORY.md"), "Fridays").unwrap();
    let archives = bench.worker.archive(thread, Archived::ByHand);
    archives.await.unwrap();
    let cleaned = bench
        .worker
        .clean(thread, None, UnsavedPolicy::SaveAll)
        .await;
    cleaned.ok();
    assert!(folder.join("MEMORY.md").exists());
    bench.worker.delete(thread).await.unwrap();
    assert!(
        folder.join("MEMORY.md").exists(),
        "deleting the space does it"
    );
}

#[tokio::test]
async fn a_new_session_in_a_space_hears_its_folder_has_no_branch() {
    let mut bench = Bench::new();
    let (thread, _) = bench.space().await;
    bench.finish().await;
    bench.lose_the_session();
    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let heard = bench.fake.heard().pop().unwrap();
    let brief = so_far(&heard);
    assert!(
        brief.contains("Your work is in this Space's folder, which has no branch."),
        "{brief}"
    );
    assert!(!brief.contains("worktree"), "{brief}");
    assert!(!brief.contains("The files right now"), "{brief}");
}
