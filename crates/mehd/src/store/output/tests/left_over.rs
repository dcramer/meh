use super::*;

fn put(store: &Store, thread: ThreadId) {
    let printed = store.output.change(|tx| {
        put_printed(tx, thread, 1, b"printed")?;
        put_printed(tx, thread, 2, b"printed")
    });
    printed.unwrap();
}

fn with_output(store: &Store) -> Vec<ThreadId> {
    store.output.threads().unwrap()
}

#[test]
fn what_a_thread_printed_goes_once_nothing_knows_the_thread() {
    let old = Kept::old();
    let mut store = old.open();
    moves_all(&mut store);
    let unknown = ThreadId::made_at(77);
    put(&store, unknown);
    assert_eq!(with_output(&store).len(), 2);

    store.forget_what_has_no_thread().unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    assert_eq!(with_output(&store), [old.thread]);
}

#[test]
fn a_deleted_thread_whose_output_cant_be_deleted_doesnt_hold_up_the_others() {
    let old = Kept::old();
    let mut store = old.open();
    moves_all(&mut store);
    let [stuck, next] = [77, 78].map(ThreadId::made_at);
    put(&store, stuck);
    put(&store, next);
    let fails = format!(
        "CREATE TRIGGER fails BEFORE DELETE ON printed WHEN old.thread = '{stuck}'
         BEGIN SELECT RAISE(ABORT, 'damaged'); END"
    );
    store.output.db().unwrap().execute_batch(&fails).unwrap();

    store.forget_what_has_no_thread().unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    assert!(!with_output(&store).contains(&next));
    assert!(with_output(&store).contains(&stuck));

    let works = "DROP TRIGGER fails";
    store.output.db().unwrap().execute_batch(works).unwrap();
    drop(store);
    let mut again = old.open();
    again.settles().unwrap();
    while again.forget_some_of_deleted().unwrap() {}
    assert_eq!(with_output(&again), [old.thread], "tried again later");
}
