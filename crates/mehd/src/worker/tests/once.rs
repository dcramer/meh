use super::*;
use crate::store::StoreError;
use meh_proto::content::Looks;

const ID: u64 = 11;

fn the<T: std::str::FromStr<Err: std::fmt::Debug>>(number: u64) -> T {
    format!("{number:026}").parse().unwrap()
}

fn message(id: u64, text: &str) -> Said {
    Said {
        id: Some(the(id)),
        ..Said::new(vec![Block::text(text)], Some(the(1)))
    }
}

fn first_message(bench: &Bench, thread: ThreadId) -> MessageId {
    let log = bench.worker.after(thread, 0, 100).unwrap();
    let id = log.iter().find_map(|event| match event.kind {
        EventKind::UserMessage { id, .. } => Some(id),
        _ => None,
    });
    id.unwrap()
}

fn is_full(bench: &Bench) {
    let store = &bench.worker.shared.store;
    store.with(|store| store.breaks_when(Box::new(|| Some(StoreError::Full))));
}

fn has_room(bench: &Bench) {
    let store = &bench.worker.shared.store;
    store.with(|store| store.breaks_when(Box::new(|| None)));
}

async fn idle() -> (Bench, ThreadId) {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    (bench, thread)
}

async fn busy() -> (Bench, ThreadId) {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    (bench, thread)
}

#[tokio::test]
async fn a_message_that_couldnt_be_saved_arrives_when_its_sent_again() {
    let (mut bench, thread) = idle().await;
    let before = bench.worker.after(thread, 0, 100).unwrap();
    is_full(&bench);
    let refused = bench.worker.hear(thread, message(ID, "two")).await;
    assert!(refused.is_err());
    has_room(&bench);
    assert_eq!(bench.worker.after(thread, 0, 100).unwrap(), before);
    bench.worker.hear(thread, message(ID, "two")).await.unwrap();
    bench.started().await;
    assert_eq!(people_said(&bench, thread), ["one", "two"]);
}

#[tokio::test]
async fn an_agents_message_is_heard_once_also_after_a_restart() {
    let (mut bench, thread) = idle().await;
    let from = Sender {
        thread: ThreadId::made_at(9),
        title: "Release".into(),
    };
    let said = || Said {
        device: None,
        from: Some(from.clone()),
        ..message(ID, "two")
    };
    bench.worker.hear(thread, said()).await.unwrap();
    bench.started().await;
    bench.finish().await;
    bench.restart();
    bench.worker.hear(thread, said()).await.unwrap();
    assert_eq!(people_said(&bench, thread), ["one", "two"]);
}

#[tokio::test]
async fn a_message_taken_back_before_it_came_does_nothing_later() {
    let (mut bench, thread) = idle().await;
    let id: MessageId = the(ID);
    let before = bench.worker.after(thread, 0, 100).unwrap();
    is_full(&bench);
    assert!(bench.worker.remove(thread, id).await.is_err());
    has_room(&bench);
    bench.worker.remove(thread, id).await.unwrap();
    bench.worker.remove(thread, id).await.unwrap();
    bench.restart();
    bench.worker.remove(thread, id).await.unwrap();
    bench.worker.hear(thread, message(ID, "two")).await.unwrap();
    bench.worker.settled().await;
    assert_eq!(bench.worker.after(thread, 0, 100).unwrap(), before);
    assert_eq!(bench.fake.0.lock().unwrap().heard.len(), 1);
}

#[tokio::test]
async fn taking_a_message_back_again_answers_as_the_first_time() {
    let (bench, thread) = busy().await;
    let id: MessageId = the(ID);
    bench.worker.hear(thread, message(ID, "two")).await.unwrap();
    bench.worker.remove(thread, id).await.unwrap();
    let after = bench.worker.after(thread, 0, 100).unwrap();
    bench.worker.remove(thread, id).await.unwrap();
    bench.worker.hear(thread, message(ID, "two")).await.unwrap();
    assert_eq!(bench.worker.after(thread, 0, 100).unwrap(), after);
}

#[tokio::test]
async fn new_words_for_a_message_are_taken_once_and_only_if_it_came() {
    let (mut bench, thread) = busy().await;
    let id: MessageId = the(ID);
    let words = |text: &str| vec![Block::text(text)];
    let edit =
        async |bench: &Bench, text: &str| bench.worker.edit(thread, id, words(text), None).await;
    let never_came = edit(&bench, "three").await;
    assert!(matches!(
        never_came,
        Err(WorkerError::Refuses(ThreadValidationError::NoMessage))
    ));

    bench.worker.hear(thread, message(ID, "two")).await.unwrap();
    edit(&bench, "three").await.unwrap();
    let after = bench.worker.after(thread, 0, 100).unwrap();
    edit(&bench, "three").await.unwrap();
    assert_eq!(bench.worker.after(thread, 0, 100).unwrap(), after);

    bench.finish().await;
    bench.started().await;
    edit(&bench, "three").await.unwrap();
    let too_late = edit(&bench, "four").await;
    assert!(matches!(too_late, Err(WorkerError::Taken)), "{too_late:?}");
}

#[tokio::test]
async fn new_words_with_a_big_picture_are_known_again() {
    let (bench, thread) = busy().await;
    let picture = Block::Image {
        mime: "image/png".into(),
        data: Data::Base64("A".repeat(400_000)),
        name: None,
        looks: Looks::default(),
    };
    let words = |text: &str| vec![picture.clone(), Block::text(text)];
    let said = Said {
        content: words("two"),
        ..message(ID, "")
    };
    bench.worker.hear(thread, said).await.unwrap();
    let after = bench.worker.after(thread, 0, 100).unwrap();
    let id: MessageId = the(ID);
    bench
        .worker
        .edit(thread, id, words("two"), None)
        .await
        .unwrap();
    assert_eq!(bench.worker.after(thread, 0, 100).unwrap(), after);
}

#[tokio::test]
async fn a_message_that_waited_is_refused_once_the_thread_went_on_without_it() {
    let (mut bench, thread) = idle().await;
    let seen = bench.worker.summary(thread).unwrap().seq;
    let waited = |id, seen| Said {
        seen: Some(ClientCursor {
            upto: seen,
            ..ClientCursor::default()
        }),
        ..message(id, "waited")
    };
    bench.worker.hear(thread, waited(1, seen)).await.unwrap();
    bench.started().await;
    bench.finish().await;

    let others = Said {
        device: Some(the(2)),
        ..message(2, "another")
    };
    bench.worker.hear(thread, others).await.unwrap();
    bench.started().await;
    bench.finish().await;
    let refused = bench.worker.hear(thread, waited(3, seen)).await;
    let why = |refused: Result<()>| match refused {
        Err(WorkerError::Refuses(ThreadValidationError::TooLate(why))) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(why(refused), StaleReason::MovedOn);
    let again = bench.worker.hear(thread, waited(1, seen)).await;
    again.expect("it had arrived");

    let seen = bench.worker.summary(thread).unwrap().seq;
    let archived = bench.worker.archive(thread, Archived::ByHand).await;
    archived.unwrap();
    let refused = bench.worker.hear(thread, waited(4, seen)).await;
    assert_eq!(why(refused), StaleReason::Archived);
    assert_eq!(
        people_said(&bench, thread),
        ["one", "waited", "another"],
        "what was refused left nothing"
    );
    let now = bench.worker.summary(thread).unwrap().seq;
    bench.worker.hear(thread, waited(4, now)).await.unwrap();
}

#[tokio::test]
async fn a_start_brings_the_id_of_its_first_message() {
    let mut bench = Bench::new();
    let id: MessageId = the(ID);
    let new = |bench: &Bench| NewThread {
        id: the(5),
        message: Some(id),
        ..bench.new_thread("one")
    };
    let thread = bench.worker.create(new(&bench)).await.unwrap();
    assert_eq!(first_message(&bench, thread), id);
    bench.started().await;
    bench.restart();
    bench.worker.create(new(&bench)).await.unwrap();
    bench.worker.hear(thread, message(ID, "one")).await.unwrap();
    assert_eq!(people_said(&bench, thread), ["one"]);
}

#[tokio::test]
async fn a_second_start_waits_until_its_known_how_the_first_went() {
    let bench = Bench::new();
    let new = bench.new_thread("one");
    let thread = new.id;
    let only = bench.worker.only_start(thread).await;
    let worker = bench.worker.clone();
    let second = tokio::spawn(async move {
        let _only = worker.only_start(thread).await;
        worker.has_begun(thread)
    });
    meh_testing::comes_to_rest().await;
    assert!(!second.is_finished());
    assert!(!bench.worker.has_begun(thread).unwrap());
    bench.worker.create_alone(new, &only).await.unwrap();
    drop(only);
    assert!(second.await.unwrap().unwrap());
}
