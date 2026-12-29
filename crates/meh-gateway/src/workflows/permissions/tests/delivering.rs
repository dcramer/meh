use super::*;
use crate::workflows::permissions::delivering::{NOTED_WITHIN, outcome};
use meh_link::rpc::RpcErrorKind;
use std::time::Duration;

impl Office {
    pub(super) async fn hears_outcome(&mut self) -> (u64, thread_rpc::PermissionOver) {
        loop {
            let its = self.worker.next_order().await;
            if let GatewayRequest::Thread(gateway_rpc::Thread {
                command: ThreadRequest::PermissionOver(over),
                ..
            }) = its.what
            {
                return (its.id, over);
            }
        }
    }

    pub(super) fn has_noted(&self, order: u64, is_noted: bool) {
        let receipt = OutcomeReceipt { is_noted };
        self.worker.answers(&self.gateway, order, &receipt);
    }

    fn kept(&self) -> bool {
        let row = |db: &_| by_call(db, self.thread, "1");
        self.gateway
            .with(|core| core.view().read(row))
            .unwrap()
            .is_some()
    }
}

async fn declined(office: &Office) -> PermissionId {
    let id = office.asked("1", "Den").await;
    office.says_no(id).unwrap();
    id
}

#[tokio::test]
async fn an_outcome_waits_for_a_device_thats_away() {
    let mut office = Office::that_works();
    let id = office.asked("1", "Den").await;
    office.is_off();
    office.says_no(id).unwrap();
    assert_eq!(office.state(id), Some(PermissionState::Declined));
    office.comes_back();
    let (order, over) = office.hears_outcome().await;
    assert_eq!(over.permission, id);
    office.has_noted(order, true);
    office.until(id, None).await;
}

#[tokio::test]
async fn an_outcome_nobody_answered_goes_again() {
    let mut office = Office::that_works();
    let id = declined(&office).await;
    let (_, first) = office.hears_outcome().await;
    office.is_off();
    office.comes_back();
    let (order, second) = office.hears_outcome().await;
    assert_eq!(first, second);
    office.has_noted(order, true);
    office.until(id, None).await;
    assert!(office.kept());
}

#[tokio::test]
async fn an_older_device_hears_it_once_its_updated() {
    let mut office = Office::that_works();
    let id = declined(&office).await;
    let (order, _) = office.hears_outcome().await;
    let too_old = RpcError::new(RpcErrorKind::TooOld, "Update meh.");
    office.worker.refuses(&office.gateway, order, too_old);
    office.is_off();
    office.comes_back();
    let (order, _) = office.hears_outcome().await;
    office.has_noted(order, true);
    office.until(id, None).await;
}

#[tokio::test]
async fn a_thread_that_isnt_there_is_forgotten_with_its_request() {
    let mut office = Office::that_works();
    let id = declined(&office).await;
    let (order, _) = office.hears_outcome().await;
    let missing = RpcError::new(RpcErrorKind::NoThread, "No such thread.");
    office.worker.refuses(&office.gateway, order, missing);
    office.until(id, None).await;
    assert!(!office.kept());
}

#[tokio::test]
async fn a_device_knows_the_new_settings_before_its_agent_starts_anew() {
    let mut office = Office::that_works();
    let id = office.asked("1", "Den").await;
    office.says_yes(id);
    let mut is_renamed = false;
    loop {
        match office.worker.next_order().await.what {
            GatewayRequest::State(gateway_rpc::State { state }) => {
                is_renamed |= state.devices[&office.worker.id].name == "Den";
            }
            GatewayRequest::Thread(gateway_rpc::Thread {
                command: ThreadRequest::PermissionOver(over),
                ..
            }) => {
                assert!(over.outcome.renews_agent);
                assert!(is_renamed, "the settings come first");
                return;
            }
            _ => {}
        }
    }
}

impl Office {
    fn names(&self, id: PermissionId, seq: u64) {
        let mut summary = its();
        (summary.seq, summary.permission) = (seq, Some(id));
        self.lists(self.thread, summary);
    }

    fn says_done(&self, seq: u64) {
        let mut summary = its();
        (summary.seq, summary.unread) = (seq, Some(seq));
        summary.unread_because = Some("It ended.".to_owned());
        self.lists(self.thread, summary);
    }

    async fn is_told(&mut self) -> PermissionId {
        let id = self.asked("1", "Den").await;
        self.names(id, 8);
        self.says_no(id).unwrap();
        let (order, _) = self.hears_outcome().await;
        self.has_noted(order, false);
        let told = async || {
            let row = |db: &_| by_call(db, self.thread, "1");
            let row = self.gateway.with(|core| core.view().read(row)).unwrap();
            row.unwrap().told_ms()
        };
        meh_testing::until(told, Option::is_some).await;
        id
    }
}

#[tokio::test]
async fn a_request_stays_until_its_thread_has_the_outcomes_note() {
    let mut office = Office::that_works();
    let id = office.is_told().await;
    let mut named = its();
    (named.seq, named.permission, named.unread) = (9, Some(id), Some(9));
    named.unread_because = Some("It ended.".to_owned());
    office.lists(office.thread, named);
    assert_eq!(office.state(id), Some(PermissionState::Declined));
    let status = office.listed().status;
    assert_eq!(status.is, meh_proto::thread::State::Later);
    assert!(!status.is_unread);
    let unread = || office.gateway.index().notifications.unread;
    assert!(
        !unread().contains_key(&office.thread),
        "nothing rings meanwhile"
    );
    office.says_done(10);
    assert_eq!(office.state(id), None);
    assert_eq!(office.listed().status.is, meh_proto::thread::State::Unread);
    assert!(unread().contains_key(&office.thread));
}

#[tokio::test]
async fn an_archived_thread_waits_for_no_note() {
    let mut office = Office::that_works();
    let id = office.is_told().await;
    let mut away = its();
    (away.seq, away.archived) = (9, Some(meh_proto::event::Archived::ByHand));
    office.lists(office.thread, away);
    assert_eq!(office.state(id), None);
}

#[tokio::test]
async fn an_archived_thread_that_still_names_a_request_waits_for_no_note() {
    for is_told_first in [true, false] {
        let mut office = Office::that_works();
        let mut away = its();
        (away.seq, away.archived) = (9, Some(meh_proto::event::Archived::ByHand));
        let id = match is_told_first {
            true => office.is_told().await,
            false => declined(&office).await,
        };
        away.permission = Some(id);
        office.lists(office.thread, away);
        if !is_told_first {
            let (order, _) = office.hears_outcome().await;
            office.has_noted(order, false);
        }
        office.until(id, None).await;
    }
}

#[tokio::test]
async fn a_note_that_never_comes_isnt_waited_for_longer_because_its_device_came_back() {
    let mut office = Office::that_works();
    let id = office.is_told().await;
    let long_ago = crate::now_ms() - 12 * 60 * 1000;
    office.changes_row(id, |row| {
        row["progress"]["delivery"]["at_ms"] = json!(long_ago);
    });
    office.is_off();
    office.worker.comes_back(&office.gateway);
    let mut summary = its();
    (summary.seq, summary.permission) = (8, Some(id));
    office.says_hello(&[(office.thread, summary)]);
    office.until(id, None).await;
}

#[tokio::test]
async fn asking_for_a_receipt_ends_when_the_wait_for_it_does() {
    let office = Office::new();
    let id = declined(&office).await;
    let within = || outcome(&office.gateway, id).unwrap().unwrap().2;
    assert_eq!(within(), NOTED_WITHIN);
    let told_ms = crate::now_ms() - NOTED_WITHIN.as_millis() as u64 + 60_000;
    office.changes_row(id, |row| {
        row["progress"]["delivery"] = json!({"is": "told", "at_ms": told_ms});
    });
    assert!(within() <= Duration::from_secs(60));
    assert!(within() > Duration::from_secs(1));
}

#[tokio::test]
async fn an_outcome_stays_until_its_noted_and_nothing_else_asks_for_it_sooner() {
    let mut office = Office::that_works();
    let id = office.asked("1", "Den").await;
    office.says_yes(id);
    let (order, _) = office.hears_outcome().await;
    office.has_noted(order, false);
    let told = async || {
        let row = |db: &_| by_call(db, office.thread, "1");
        let row = office.gateway.with(|core| core.view().read(row)).unwrap();
        row.unwrap().told_ms()
    };
    meh_testing::until(told, Option::is_some).await;
    assert_eq!(office.state(id), Some(PermissionState::Done));
    office.says_done(9);
    office.renames("Shed");
    meh_testing::comes_to_rest().await;
    assert!(office.worker.wasnt_asked(is_outcome), "it waits 30 seconds");
    assert_eq!(office.state(id), Some(PermissionState::Done));
    office.is_off();
    office.comes_back();
    let (order, _) = office.hears_outcome().await;
    office.has_noted(order, true);
    office.until(id, None).await;
}

fn is_outcome(what: &GatewayRequest) -> bool {
    let GatewayRequest::Thread(its) = what else {
        return false;
    };
    matches!(its.command, ThreadRequest::PermissionOver(_))
}

#[tokio::test]
async fn an_outcome_isnt_told_while_an_update_can_be_taken_back() {
    let mut office = Office::that_works();
    let held = office.gateway.holds_what_cant_go_back();
    let id = declined(&office).await;
    let again = office.asks("1", "Den").await.unwrap();
    assert_eq!((again.permission, again.outcome), (Some(id), None));
    assert!(again.for_the_agent.contains("They've been asked"));
    meh_testing::comes_to_rest().await;
    assert!(office.worker.wasnt_asked(is_outcome));
    drop(held);
    let (order, over) = office.hears_outcome().await;
    assert_eq!(over.outcome.end, PermissionEnd::Declined);
    office.has_noted(order, true);
    office.until(id, None).await;
    let held = office.gateway.holds_what_cant_go_back();
    let again = office.asks("1", "Den").await.unwrap();
    assert_eq!(again.outcome, Some(over.outcome), "its device has it");
    drop(held);
}
