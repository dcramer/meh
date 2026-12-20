use super::*;

const NOW: u64 = 1_797_307_202_000;

fn ids() -> (MessageId, [EditId; 2]) {
    let edits = [NOW, NOW + 1].map(EditId::made_at);
    (MessageId::made_at(NOW), edits)
}

#[test]
fn a_message_is_paused_until_the_last_edit_of_it_ends() {
    let (message, [phone, desk]) = ids();
    let mut edits = Edits::default();
    edits.begin(message, phone);
    edits.begin(message, desk);
    edits.leave(message, phone, false);
    assert!(edits.pause(message));
    edits.leave(message, desk, false);
    assert!(!edits.pause(message));
}

#[test]
fn an_edit_that_ended_never_begins_again_also_when_its_end_came_first() {
    let (message, [one, other]) = ids();
    let mut edits = Edits::default();
    edits.leave(message, one, false);
    edits.send(message, Some(other));
    edits.begin(message, one);
    edits.begin(message, other);
    assert!(!edits.pause(message));
}

#[test]
fn sending_ends_a_pause_that_someone_left_behind() {
    let (message, [left_behind, now]) = ids();
    let mut edits = Edits::default();
    edits.begin(message, left_behind);
    edits.begin(message, now);
    edits.leave(message, now, false);
    assert!(edits.pause(message), "it was paused before");
    edits.send(message, None);
    assert!(!edits.pause(message));
    edits.begin(message, left_behind);
    assert!(edits.pause(message), "that one is still being edited");
}

#[test]
fn leaving_one_that_would_only_lie_there_keeps_it_paused() {
    let (message, [one, other]) = ids();
    let mut edits = Edits::default();
    edits.begin(message, one);
    edits.leave(message, one, true);
    edits.begin(message, other);
    edits.leave(message, other, false);
    assert!(edits.pause(message));
}
