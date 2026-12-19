use super::*;
use meh_link::api::ErrorCode;

fn updates(on: bool) -> Waiting {
    Waiting {
        wanted: Change::AutomaticUpdates { on }.into(),
        by: By::Someone,
        failed: "Couldn't change that".into(),
        shown: None,
    }
}

fn refused(code: ErrorCode) -> Result<(), ClientError> {
    let message = "no".into();
    Err(ClientError::Refused { code, message })
}

#[test]
fn the_next_one_goes_when_the_last_is_answered() {
    let mut queue = Queue::default();
    queue.add(updates(true));
    queue.add(updates(false));
    let (first, wanted) = queue.send_next().unwrap();
    assert_eq!(wanted, updates(true).wanted);
    assert_eq!(queue.send_next(), None, "one at a time");
    assert!(matches!(queue.went(first, Ok(())), Went::Saved(_)));
    let (second, wanted) = queue.send_next().unwrap();
    assert_eq!(wanted, updates(false).wanted);
    let went = queue.went(second, refused(ErrorCode::Gone));
    assert!(matches!(went, Went::Refused(..)));
    assert_eq!(queue.send_next(), None);
    assert!(!queue.is_waiting());
}

#[test]
fn what_got_no_answer_stays_first_and_goes_again_after_a_moment() {
    let mut queue = Queue::default();
    queue.add(updates(true));
    queue.add(updates(false));
    let offline = refused(ErrorCode::Offline);
    for lost in [Err(ClientError::Lost), refused(ErrorCode::Moving), offline] {
        let (number, wanted) = queue.send_next().unwrap();
        assert_eq!(wanted, updates(true).wanted);
        assert!(matches!(queue.went(number, lost), Went::Waits));
        assert_eq!(queue.send_next(), None, "it rests");
        assert!(queue.is_waiting());
        queue.goes_on();
    }
    let (number, _) = queue.send_next().unwrap();
    queue.went(number, Err(ClientError::Lost));
    queue.is_back();
    assert!(
        queue.send_next().is_some(),
        "at once when the gateway is back"
    );
}

#[test]
fn an_answer_for_another_gateway_settles_nothing() {
    let mut queue = Queue::default();
    queue.add(updates(true));
    let (before, _) = queue.send_next().unwrap();
    queue.start_over();
    queue.add(updates(false));
    let (number, _) = queue.send_next().unwrap();
    assert!(matches!(queue.went(before, Ok(())), Went::Waits));
    assert!(matches!(queue.went(number, Ok(())), Went::Saved(_)));
}

#[test]
fn an_older_gateway_is_only_asked_when_someone_asks() {
    let mut queue = Queue::default();
    assert!(queue.takes(By::Itself));
    queue.add(updates(true));
    let (number, _) = queue.send_next().unwrap();
    queue.went(number, refused(ErrorCode::UnknownRequest));
    assert!(!queue.takes(By::Itself));
    assert!(queue.takes(By::Someone));
    queue.is_back();
    assert!(queue.takes(By::Itself), "it may be a newer one now");
}
